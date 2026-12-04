// 토큰·컨텍스트 요약, 에이전트 할당량 패널, 데스크톱 알림 도우미입니다.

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
        const row = node('li');
        const info = node('div', 'quota-line');
        if (quota.label) info.append(node('span', '', quota.label));
        const state = quota.disabled ? '사용 불가' : quantity.format(quota.remaining) + '% 남음';
        info.append(node('strong', '', state));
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

export function sendDesktopNotification(title, body, notifyEnabled) {
  if (!document.hidden || !notifyEnabled || typeof Notification !== 'function' || Notification.permission !== 'granted') return;
  try {
    const notice = new Notification(title, { body, tag: 'quorum-status' });
    notice.onclick = () => { window.focus(); notice.close(); };
  } catch {}
}

export function maybeNotify(previous, next, notifyEnabled) {
  if (!previous || previous.id !== next.id) return;
  const oldPerms = new Set((previous.run?.mcpPermissions || []).map(item => item.id));
  const freshPerm = (next.run?.mcpPermissions || []).find(item => !oldPerms.has(item.id));
  if (freshPerm) {
    sendDesktopNotification('Quorum · 승인 요청', `${next.name}: ${freshPerm.tool || freshPerm.server} 승인을 기다리고 있습니다.`, notifyEnabled);
    return;
  }
  const wasRunning = ['running', 'stopping'].includes(previous.run?.status);
  const nowRunning = ['running', 'stopping'].includes(next.run?.status);
  if (previous.run?.id === next.run?.id && wasRunning && !nowRunning) {
    sendDesktopNotification(`Quorum · ${next.name}`, next.run.stage || '요청이 끝났습니다.', notifyEnabled);
    return;
  }
  if (next.run?.awaitingReply && !previous.run?.awaitingReply) {
    sendDesktopNotification(`Quorum · ${next.name}`, '진행자가 사용자 답변을 기다리고 있습니다.', notifyEnabled);
  }
}
