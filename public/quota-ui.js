// 토큰·컨텍스트 요약, 에이전트 할당량 패널, 데스크톱 알림 도우미입니다.
import { createQuotaRing } from './uistacks-ui.js';
import { blockedLabel } from './ui-format.js';

export function formatTokens(value) {
  if (!Number.isFinite(value) || value < 0) return '';
  if (value >= 1_000_000) return (value / 1_000_000).toFixed(1).replace(/\.0$/, '') + 'M';
  if (value >= 1000) return (value / 1000).toFixed(value >= 100_000 ? 0 : 1).replace(/\.0$/, '') + 'K';
  return String(value);
}

export function contextSummary(ctx) {
  if (!ctx || !Number.isFinite(ctx.limit) || ctx.limit <= 0) return null;
  const hasUsed = Number.isFinite(ctx.used) && ctx.used >= 0;
  const percent = hasUsed ? Math.min(100, Math.round((ctx.used / ctx.limit) * 1000) / 10) : null;
  const level = percent === null ? 'normal' : percent >= 90 ? 'high' : percent >= 75 ? 'warn' : 'normal';
  const text = hasUsed
    ? `${formatTokens(ctx.used)} / ${formatTokens(ctx.limit)} (${Math.round(percent)}%)`
    : `한도 ${formatTokens(ctx.limit)}`;
  const scopeLabel = { window: '전체 창', input: '입력 기준', last: '최근 턴' }[ctx.scope] || '컨텍스트';
  const title = `${scopeLabel} · ${text}` + (ctx.maxOutput ? ` · 최대 출력 ${formatTokens(ctx.maxOutput)}` : '');
  return { text, percent, level, title };
}

export function formatRemaining(remaining, quantity) {
  return remaining > 0 && remaining < 0.1 ? '0.1% 미만' : quantity.format(remaining) + '%';
}

export function renderQuota(link, person, { checking, node, quantity, shortDate }) {
  const panels = node('div', 'quota-panels');
  const quotas = link?.quota || [];
  const periods = [...new Set(['5시간', '주간', ...quotas.map(item => item.period)])];
  for (const period of periods) {
    const section = node('section', 'quota');
    section.append(node('h3', 'quota-title', period));
    const matches = quotas.filter(item => item.period === period);
    if (!matches.length) {
      const state = checking ? '확인 중' : !link?.installed ? '연결 확인 필요'
        : link.loggedIn === false ? '로그인 필요' : quotas.length ? '제공된 값 없음' : '조회할 수 없음';
      section.append(node('p', 'field-hint quota-empty', state));
    } else {
      const items = node('ul', 'quota-list');
      for (const quota of matches) {
        const row = node('li', 'quota-row');
        const info = node('div', 'quota-line');
        const pct = Number(quota.remaining);
        const level = quota.disabled ? 'muted' : pct <= 15 ? 'danger' : pct <= 35 ? 'warn' : 'ok';
        const labelWrap = node('div', 'quota-label-wrap');
        if (!quota.disabled && Number.isFinite(pct)) {
          labelWrap.append(createQuotaRing(pct, { size: 28, stroke: 3, level }));
        }
        if (quota.label) labelWrap.append(node('span', '', quota.label));
        info.append(labelWrap);
        const state = quota.disabled ? '사용 불가' : formatRemaining(pct, quantity) + ' 남음';
        const stateEl = node('strong', 'quota-pct is-' + level, state);
        info.append(stateEl);
        row.append(info);
        if (!quota.disabled) {
          const meter = node('meter', 'quota-meter');
          meter.min = 0;
          meter.max = 100;
          meter.value = quota.remaining;
          meter.setAttribute('aria-label', [person.name, quota.label, period, '남은 이용량'].filter(Boolean).join(' '));
          row.append(meter);
        }
        if (quota.resetAt) row.append(node('span', 'quota-reset', '갱신 ' + shortDate.format(new Date(quota.resetAt))));
        items.append(row);
      }
      section.append(items);
    }
    panels.append(section);
  }
  return panels;
}

export function playNotifyChime(kind = 'done') {
  try {
    const AudioCtx = window.AudioContext || window.webkitAudioContext;
    if (!AudioCtx) return false;
    const ctx = new AudioCtx();
    const now = ctx.currentTime;
    const tones = kind === 'error'
      ? [[330, 0, 0.11], [261.63, 0.12, 0.16]]
      : kind === 'approval' || kind === 'question'
        ? [[440, 0, 0.1], [587.33, 0.11, 0.14]]
        : [[523.25, 0, 0.1], [659.25, 0.11, 0.16]];
    for (const [freq, offset, dur] of tones) {
      const osc = ctx.createOscillator();
      const gain = ctx.createGain();
      osc.type = 'sine';
      osc.frequency.setValueAtTime(freq, now + offset);
      gain.gain.setValueAtTime(0.001, now + offset);
      gain.gain.linearRampToValueAtTime(0.055, now + offset + 0.02);
      gain.gain.exponentialRampToValueAtTime(0.0001, now + offset + dur);
      osc.connect(gain);
      gain.connect(ctx.destination);
      osc.start(now + offset);
      osc.stop(now + offset + dur + 0.01);
    }
    setTimeout(() => ctx.close().catch(() => {}), 420);
    return true;
  } catch {
    return false;
  }
}

export function sendDesktopNotification(title, body, notifyEnabled) {
  if (!document.hidden || !notifyEnabled || typeof Notification !== 'function' || Notification.permission !== 'granted') return;
  try {
    const notice = new Notification(title, { body, tag: 'quorum-status' });
    notice.onclick = () => { window.focus(); notice.close(); };
  } catch {}
}

export function maybeNotify(previous, next, notifyEnabled, { onToast } = {}) {
  if (!previous || previous.id !== next.id) return;
  const oldPerms = new Set((previous.run?.mcpPermissions || []).map(item => item.id));
  const freshPerm = (next.run?.mcpPermissions || []).find(item => !oldPerms.has(item.id));
  if (freshPerm) {
    // 실행 중 권한 요청(kind: capability)에는 server·tool이 없으므로 요청한 권한 이름을 씁니다.
    const capabilityNames = { testShell: '테스트 명령 실행', fullAccess: '전체 권한', computerUse: '컴퓨터 사용' };
    const userAction = freshPerm.kind === 'capability' && freshPerm.capability === 'userAction';
    const title = userAction ? 'Quorum · 확인 요청' : 'Quorum · 승인 요청';
    const target = freshPerm.kind === 'capability' ? capabilityNames[freshPerm.capability] : freshPerm.tool || freshPerm.server;
    const body = userAction ? `${next.name}: 직접 해 주실 일이 있습니다.` : `${next.name}: ${target || '도구'} 승인을 기다리고 있습니다.`;
    sendDesktopNotification(title, body, notifyEnabled);
    onToast?.({ kind: 'approval', title, body, roomId: next.id, persistent: true });
    if (notifyEnabled) playNotifyChime('approval');
    return;
  }
  const wasRunning = ['running', 'stopping'].includes(previous.run?.status);
  const nowRunning = ['running', 'stopping'].includes(next.run?.status);
  if (previous.run?.id === next.run?.id && wasRunning && !nowRunning) {
    if (next.run?.status === 'stopped') return;
    const kind = next.run?.status === 'error' ? 'error' : ['blocked', 'partial'].includes(next.run?.status) ? 'partial' : 'done';
    const title = `Quorum · ${next.name}`;
    // 이번 실행에서 보류된 작업이 있으면 '완료'가 아니라 작업 카드·상태 줄과 같은 '보류'로 알립니다.
    const runTasks = (next.run.taskIds || []).map(id => (next.tasks || []).find(task => task.id === id)).filter(Boolean);
    const held = runTasks.filter(task => task.status === 'blocked' && task.blockedReason !== 'dependency');
    const needNames = { testShell: '테스트 명령 실행', fullAccess: '전체 권한', computerUse: '컴퓨터 사용' };
    const needs = [...new Set(held.map(task => task.blockedReason === 'permission' && needNames[task.blockedNeed]).filter(Boolean))];
    // 이 알림은 이번 실행의 작업만 셉니다(상태 줄과 같은 범위). 방 전체 수는 작업 패널이 보여 줍니다.
    const heldText = held.length ? `이번 실행: 작업 ${held.length}개 보류 · ${needs.length === 1 && needs.length === held.length ? needs[0] + ' 권한이 꺼져 있음' : '작업 탭에서 이유 확인'}` : '';
    const body = next.run.status === 'blocked' ? blockedLabel(next.run) + ' · 작업 탭에서 이유 확인'
      : heldText || next.run.stage || '요청이 끝났습니다.';
    sendDesktopNotification(title, body, notifyEnabled);
    // 앱 안 알림은 이미 Quorum 화면 안이므로 제목에 앱 이름을 붙이지 않고 세션 이름만 씁니다(데스크톱 알림은 그대로).
    onToast?.({ kind, title: next.name || title, body, roomId: next.id, held: held.length });
    if (notifyEnabled) playNotifyChime(kind);
    return;
  }
  if (next.run?.awaitingReply && !previous.run?.awaitingReply) {
    const title = `Quorum · ${next.name}`;
    const body = '진행자가 사용자 답변을 기다리고 있습니다.';
    sendDesktopNotification(title, body, notifyEnabled);
    onToast?.({ kind: 'question', title, body, roomId: next.id });
    if (notifyEnabled) playNotifyChime('question');
  }
}
