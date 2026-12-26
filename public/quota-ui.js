// 토큰·컨텍스트 요약과 에이전트 할당량 패널입니다.
import { t } from './i18n.js';
import { createQuotaRing } from './uistacks-ui.js';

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
        : link.late && !quotas.length ? t('account.late')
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
