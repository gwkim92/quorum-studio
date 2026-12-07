// macOS 네이티브 알림(osascript) 및 알림 환경설정 영속화 관리 모듈입니다.
import { execFile } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { promisify } from 'node:util';

const execFileAsync = promisify(execFile);
const validLocales = new Set(['auto', 'ko', 'en']);

function cleanField(value, limit = 140) {
  return String(value || '')
    .replace(/[\u0000-\u001f\u007f]/gu, ' ')
    .replace(/\s+/gu, ' ')
    .trim()
    .slice(0, limit);
}

export function buildNotificationPayload({ kind = 'done', roomName = '', agentName = '', detail = '', stage = '' } = {}) {
  const subtitle = cleanField(roomName || 'Quorum', 80);
  const agent = cleanField(agentName, 40);
  const cleanDetail = cleanField(detail, 120);
  const cleanStage = cleanField(stage, 120);

  if (kind === 'approval') {
    return {
      title: 'Quorum · 승인 필요',
      subtitle,
      body: cleanField(`${agent ? `${agent} · ` : ''}${cleanDetail || '도구 실행 승인을 기다립니다.'}`),
      sound: 'Ping',
    };
  }
  if (kind === 'question') {
    return {
      title: 'Quorum · 답변 대기',
      subtitle,
      body: cleanDetail || '진행자가 사용자 확인을 기다리고 있습니다.',
      sound: 'Glass',
    };
  }
  if (kind === 'error') {
    return {
      title: 'Quorum · 실행 실패',
      subtitle,
      body: cleanStage || cleanDetail || '요청 실행 중 오류가 발생했습니다.',
      sound: 'Basso',
    };
  }
  if (kind === 'partial') {
    return {
      title: 'Quorum · 확인 필요',
      subtitle,
      body: cleanStage || cleanDetail || '일부 작업이 보류되었거나 확인이 필요합니다.',
      sound: 'Ping',
    };
  }
  return {
    title: 'Quorum · 작업 완료',
    subtitle,
    body: cleanStage || cleanDetail || '요청이 완료되었습니다.',
    sound: 'Glass',
  };
}

export async function sendMacNotification(payload, { execFileImpl = execFileAsync } = {}) {
  if (process.platform !== 'darwin') return false;
  if (process.env.QUORUM_NO_OS_NOTIFY === '1' || process.env.NODE_ENV === 'test') return false;
  if (!payload?.body && !payload?.title) return false;
  try {
    await execFileImpl('osascript', [
      '-e', 'on run argv',
      '-e', 'display notification (item 1 of argv) with title (item 2 of argv) subtitle (item 3 of argv) sound name (item 4 of argv)',
      '-e', 'end run',
      '--',
      String(payload.body || ''),
      String(payload.title || 'Quorum'),
      String(payload.subtitle || ''),
      String(payload.sound || 'Glass'),
    ], { timeout: 3000 });
    return true;
  } catch {
    return false;
  }
}

export function createNotificationManager({
  dataDir,
  notifyImpl = sendMacNotification,
  enabledByDefault = true,
  suppressOs = false,
  dedupeMs = 3000,
} = {}) {
  const prefFile = dataDir ? join(dataDir, 'preferences.json') : '';
  const recent = new Map();
  let state = { osNotify: Boolean(enabledByDefault), locale: 'auto' };

  if (prefFile && existsSync(prefFile)) {
    try {
      const parsed = JSON.parse(readFileSync(prefFile, 'utf8'));
      if (parsed && typeof parsed.osNotify === 'boolean') {
        state.osNotify = parsed.osNotify;
      }
      if (parsed && validLocales.has(parsed.locale)) {
        state.locale = parsed.locale;
      }
    } catch {}
  }

  function save() {
    if (!prefFile) return;
    mkdirSync(dataDir, { recursive: true, mode: 0o700 });
    const part = `${prefFile}.part`;
    writeFileSync(part, JSON.stringify({ osNotify: state.osNotify, locale: state.locale }, null, 2) + '\n', { mode: 0o600 });
    renameSync(part, prefFile);
  }

  function getPreferences() {
    return {
      osNotify: state.osNotify,
      supported: process.platform === 'darwin',
    };
  }

  function setPreferences({ osNotify } = {}) {
    if (typeof osNotify === 'boolean') {
      state.osNotify = osNotify;
      save();
    }
    return getPreferences();
  }

  function getLocale() {
    return { locale: state.locale };
  }

  function setLocale(locale) {
    if (!validLocales.has(locale)) {
      throw Object.assign(Error('지원하지 않는 언어입니다. (auto, ko, en)'), { status: 400 });
    }
    state.locale = locale;
    save();
    return getLocale();
  }

  function notify(event = {}) {
    if (!state.osNotify || suppressOs || event?.demo) return false;
    const dedupeKey = `${event.roomId || ''}:${event.kind || 'done'}:${event.key || ''}`;
    const now = Date.now();
    const prevAt = recent.get(dedupeKey);
    if (prevAt && now - prevAt < dedupeMs) return false;
    recent.set(dedupeKey, now);
    if (recent.size > 100) {
      for (const [k, at] of recent) {
        if (now - at >= dedupeMs) recent.delete(k);
      }
    }
    const payload = buildNotificationPayload(event);
    Promise.resolve(notifyImpl(payload)).catch(() => {});
    return true;
  }

  return { getPreferences, setPreferences, getLocale, setLocale, notify };
}
