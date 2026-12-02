const maximum = 12;
const positive = value => Number.isSafeInteger(value) && value > 0;
const scopes = new Set(['window', 'input', 'last']);

export function contextTokens(limit, used, scope = 'window', maxOutput) {
  if (!positive(limit) || !scopes.has(scope)) return null;
  return {
    limit, scope,
    ...(Number.isSafeInteger(used) && used >= 0 && { used }),
    ...(positive(maxOutput) && { maxOutput }),
  };
}

function percent(value) {
  return Number.isFinite(value) && value >= 0 && value <= 100 ? Math.round(value * 10) / 10 : null;
}

function resetTime(value) {
  const ms = typeof value === 'number' && value > 0 ? value * 1000 : typeof value === 'string' ? Date.parse(value) : NaN;
  return Number.isFinite(ms) && ms > 0 && ms <= 8.64e15 ? new Date(ms).toISOString() : undefined;
}

function quota(label, period, remaining, reset, disabled = false) {
  const value = percent(remaining);
  if (value === null && !disabled) return null;
  const resetAt = resetTime(reset);
  return { label, period, ...(value !== null && { remaining: value }), ...(resetAt && { resetAt }), ...(disabled && { disabled: true }) };
}

export function antigravityQuota(report) {
  if (typeof report !== 'string') return [];
  const windows = { 'Weekly Limit Remaining': '주간', 'Five Hour Limit Remaining': '5시간' };
  const groups = { 'Gemini Models': 'Gemini 모델', 'Claude and GPT models': 'Claude·GPT 모델' };
  return report.split(/\r?\n/u).map(line => {
    const [group, window, value, reset] = line.split('\t').map(part => part.trim());
    if (!Object.hasOwn(groups, group) || !Object.hasOwn(windows, window) || !value) return null;
    const remaining = /^\d+(?:\.\d+)?%$/u.test(value) ? Number(value.slice(0, -1)) : null;
    return quota(groups[group], windows[window], remaining, reset, value === 'disabled');
  }).filter(Boolean).slice(0, maximum);
}

const claudeWindows = {
  session: ['', '5시간'], five_hour: ['', '5시간'], weekly_all: ['전체 모델', '주간'], seven_day: ['전체 모델', '주간'],
  seven_day_sonnet: ['Sonnet', '주간'], seven_day_opus: ['Opus', '주간'], weekly_scoped: ['지정 모델', '주간'],
};

export function claudeQuota(report) {
  const limits = report?.rate_limits;
  if (!report?.rate_limits_available || !limits) return [];
  if (Array.isArray(limits.limits)) {
    const rows = limits.limits.map(row => {
      const window = Object.hasOwn(claudeWindows, row?.kind) ? claudeWindows[row.kind] : null;
      const used = percent(row?.percent_precise ?? row?.percent);
      return window && used !== null ? quota(...window, 100 - used, row.resets_at) : null;
    }).filter(Boolean);
    if (rows.length) return rows.slice(0, maximum);
  }
  return ['five_hour', 'seven_day', 'seven_day_sonnet', 'seven_day_opus'].map(key => {
    const value = limits[key];
    const used = percent(value?.utilization_precise ?? value?.utilization);
    return used !== null ? quota(...claudeWindows[key], 100 - used, value.resets_at) : null;
  }).filter(Boolean);
}

function codexWindow(minutes) {
  if (minutes === 10080) return '주간';
  if (minutes === 1440) return '일간';
  if (positive(minutes) && minutes % 60 === 0) return minutes / 60 + '시간';
  return positive(minutes) ? minutes + '분' : '사용량';
}

export function codexQuota(report) {
  const fallback = report?.rateLimits;
  const entries = Object.entries(report?.rateLimitsByLimitId || {});
  if (!entries.length && fallback) entries.push(['codex', fallback]);
  return entries.flatMap(([key, entry]) => {
    const id = entry?.limitId || key;
    if (typeof id !== 'string' || !/^[a-z0-9_.-]{1,60}$/iu.test(id)) return [];
    const group = id === 'codex' ? '' : id;
    return [entry?.primary, entry?.secondary].map(window => {
      const used = percent(window?.usedPercent);
      return used !== null ? quota(group, codexWindow(window.windowDurationMins), 100 - used, window.resetsAt) : null;
    }).filter(Boolean);
  }).slice(0, maximum);
}
