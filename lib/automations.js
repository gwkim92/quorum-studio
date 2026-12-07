// Orca-inspired room schedule & webhook automation runner.
import { randomUUID } from 'node:crypto';

const MAX_AUTOMATIONS_PER_ROOM = 12;
const VALID_MODES = new Set(['auto', 'discuss', 'work', 'team', 'consensus']);

export function parseAutomationSchedule(spec) {
  const raw = String(spec || '').trim().toLowerCase();
  if (!raw || raw === 'manual') return { kind: 'manual', normalized: 'manual' };
  if (raw === 'hourly') return { kind: 'hourly', normalized: 'hourly' };
  const daily = /^(daily|weekdays):([01]\d|2[0-3]):([0-5]\d)$/u.exec(raw);
  if (daily) {
    return {
      kind: daily[1],
      hour: Number(daily[2]),
      minute: Number(daily[3]),
      normalized: `${daily[1]}:${daily[2]}:${daily[3]}`,
    };
  }
  const interval = /^interval:(\d+)m$/u.exec(raw);
  if (interval) {
    const minutes = Number(interval[1]);
    if (minutes >= 5 && minutes <= 1440) {
      return { kind: 'interval', minutes, normalized: `interval:${minutes}m` };
    }
  }
  throw Object.assign(Error('스케줄은 manual, hourly, daily:HH:MM, weekdays:HH:MM, interval:<5-1440>m 중 하나여야 합니다.'), { status: 400 });
}

export function computeScheduleSlot(spec, nowMs = Date.now()) {
  const parsed = typeof spec === 'string' ? parseAutomationSchedule(spec) : spec;
  if (!parsed || parsed.kind === 'manual') return null;
  const d = new Date(nowMs);
  const yyyy = d.getFullYear();
  const mm = String(d.getMonth() + 1).padStart(2, '0');
  const dd = String(d.getDate()).padStart(2, '0');
  const hh = String(d.getHours()).padStart(2, '0');
  const dayKey = `${yyyy}-${mm}-${dd}`;

  if (parsed.kind === 'hourly') {
    return d.getMinutes() === 0 ? `${dayKey}T${hh}` : null;
  }
  if (parsed.kind === 'daily') {
    return (d.getHours() === parsed.hour && d.getMinutes() === parsed.minute) ? dayKey : null;
  }
  if (parsed.kind === 'weekdays') {
    const dow = d.getDay();
    if (dow === 0 || dow === 6) return null;
    return (d.getHours() === parsed.hour && d.getMinutes() === parsed.minute) ? dayKey : null;
  }
  if (parsed.kind === 'interval') {
    const bucket = Math.floor(nowMs / (parsed.minutes * 60_000));
    return `int-${bucket}`;
  }
  return null;
}

export function normalizeAutomationInput(input) {
  const name = String(input?.name || '').trim().replace(/\s+/gu, ' ').slice(0, 60);
  const prompt = String(input?.prompt || '').trim().slice(0, 4000);
  if (!name) throw Object.assign(Error('자동화 이름을 입력하세요.'), { status: 400 });
  if (!prompt) throw Object.assign(Error('자동 실행할 프롬프트를 입력하세요.'), { status: 400 });
  const mode = VALID_MODES.has(input?.mode) ? input.mode : 'auto';
  const parsed = parseAutomationSchedule(input?.schedule || 'manual');
  return {
    id: randomUUID(),
    name,
    prompt,
    mode,
    schedule: parsed.normalized,
    enabled: input?.enabled !== false,
    createdAt: new Date().toISOString(),
    lastRunAt: '',
    lastRunSlot: '',
    lastStatus: '',
    runCount: 0,
  };
}

export function addRoomAutomation(room, input) {
  if (!room || room.demo) throw Object.assign(Error('데모 방에서는 자동화를 만들 수 없습니다.'), { status: 400 });
  const entry = normalizeAutomationInput(input);
  if (['work', 'team'].includes(entry.mode) && !room.workspace) {
    throw Object.assign(Error('작업·협업 자동화는 프로젝트 폴더가 지정된 방에서 등록하세요.'), { status: 400 });
  }
  const list = Array.isArray(room.automations) ? room.automations : (room.automations = []);
  if (list.length >= MAX_AUTOMATIONS_PER_ROOM) {
    throw Object.assign(Error(`자동화는 방당 최대 ${MAX_AUTOMATIONS_PER_ROOM}개까지 등록할 수 있습니다.`), { status: 409 });
  }
  list.push(entry);
  return entry;
}

export function toggleRoomAutomation(room, id, enabled) {
  const targetId = typeof id === 'string' ? id.trim() : '';
  if (!targetId) throw Object.assign(Error('대상 자동화 id를 입력하세요.'), { status: 400 });
  const list = Array.isArray(room?.automations) ? room.automations : [];
  const auto = list.find(item => item.id === targetId);
  if (!auto) throw Object.assign(Error('자동화 항목을 찾지 못했습니다.'), { status: 404 });
  auto.enabled = typeof enabled === 'boolean' ? enabled : !auto.enabled;
  return auto;
}

export function createAutomationScheduler({
  store,
  isRoomBusy = () => false,
  onTrigger,
  now = () => Date.now(),
  tickMs = 30_000,
} = {}) {
  let timer = null;
  let triggered = 0;

  async function tick() {
    const currentMs = now();
    const rooms = store?.data?.rooms || [];
    for (const room of rooms) {
      if (!room || room.demo || !Array.isArray(room.automations) || !room.automations.length) continue;
      for (const auto of room.automations) {
        if (!auto || !auto.enabled) continue;
        let slot = null;
        try {
          slot = computeScheduleSlot(auto.schedule, currentMs);
        } catch {
          continue;
        }
        if (!slot || auto.lastRunSlot === slot) continue;
        if (isRoomBusy(room.id)) continue;
        auto.lastRunSlot = slot;
        auto.lastRunAt = new Date(currentMs).toISOString();
        auto.runCount = Number(auto.runCount || 0) + 1;
        triggered += 1;
        store?.save?.();
        try {
          await onTrigger?.(room, auto);
          auto.lastStatus = 'triggered';
        } catch {
          auto.lastStatus = 'error';
        }
      }
    }
  }

  async function triggerNow(room, autoId) {
    const list = Array.isArray(room?.automations) ? room.automations : [];
    const auto = list.find(item => item.id === autoId);
    if (!auto) throw Object.assign(Error('자동화 항목을 찾지 못했습니다.'), { status: 404 });
    if (isRoomBusy(room.id)) throw Object.assign(Error('현재 이 방에서 다른 작업이 실행 중입니다.'), { status: 409 });
    auto.lastRunAt = new Date(now()).toISOString();
    auto.runCount = Number(auto.runCount || 0) + 1;
    triggered += 1;
    await onTrigger?.(room, auto);
    auto.lastStatus = 'triggered';
    store?.save?.();
    return auto;
  }

  function start() {
    if (timer) return;
    timer = setInterval(() => {
      tick().catch(() => {});
    }, tickMs);
    timer.unref?.();
  }

  function stop() {
    if (!timer) return;
    clearInterval(timer);
    timer = null;
  }

  function stats() {
    const rooms = store?.data?.rooms || [];
    let total = 0;
    let enabled = 0;
    for (const room of rooms) {
      for (const auto of room?.automations || []) {
        total += 1;
        if (auto?.enabled) enabled += 1;
      }
    }
    return { total, enabled, triggered, running: Boolean(timer) };
  }

  return { tick, triggerNow, start, stop, stats };
}
