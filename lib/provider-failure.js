// A structured non-limit failure also counts as evidence. Never reclassify it
// from a diagnostic that quotes another request, a port or a file name.
const quotaCodes = new Set([
  'rate_limit', 'rate_limit_error', 'rate_limit_exceeded', 'usage_limit_reached',
  'usage_limit_exceeded', 'insufficient_quota', 'quota_exceeded', 'resource_exhausted',
]);
const authCodes = new Set(['authentication_failed', 'authentication_error', 'unauthorized', 'unauthenticated', 'invalid_api_key']);

export function structuredFailure(source) {
  const error = source?.error && typeof source.error === 'object' ? source.error : source;
  const info = error?.codexErrorInfo ?? error?.data?.codexErrorInfo;
  for (const status of [source?.api_error_status, error?.status, error?.statusCode, error?.httpStatusCode,
    error?.data?.httpStatusCode, error?.code, info?.httpConnectionFailed?.httpStatusCode]) {
    if (!['number', 'string'].includes(typeof status) || !/^[45]\d\d$/u.test(status)) continue;
    return Number(status) === 429 ? 'quota' : Number(status) === 401 ? 'auth' : 'other';
  }
  if (info && info !== 'other') return info === 'usageLimitExceeded' ? 'quota' : info === 'unauthorized' ? 'auth' : 'other';
  for (const code of [error?.code, error?.type, source?.error]) {
    if (typeof code !== 'string' || !/^[a-z_][\w-]*$/iu.test(code)) continue;
    const key = code.toLowerCase();
    if (['error', 'unknown', 'other', 'assistant', 'result'].includes(key)) continue;
    if (quotaCodes.has(key)) return 'quota';
    if (authCodes.has(key)) return 'auth';
    return 'other';
  }
  if ([-32700, -32600, -32601, -32602, -32603].includes(error?.code)) return 'other';
  return null;
}

// Older CLI versions only provide the error line. Accept their complete
// diagnostics, not a mention of "quota", "login" or a number in arbitrary prose.
export const QUOTA_LIMIT_PATTERN = new RegExp('^(?:' + [
  String.raw`(?:API Error: *|HTTP |(?:unexpected )?status(?: code)?:? )429(?: Too Many Requests)?(?:: .*| \{.*\})?`,
  String.raw`429 (?:Too Many Requests|usage limit)`,
  String.raw`(?:rate_limit_error|insufficient_quota|insufficient credits|credit balance is too low)`,
  String.raw`(?:(?:individual|account|usage) )?quota (?:reached|exceeded)(?: for this account)?`,
  String.raw`(?:you['’]ve hit your (?:\d+[- ](?:hour|hr|day|week) )?(?:usage )?limit|(?:Claude AI )?(?:rate|usage|5-hour|hourly|daily|weekly|session) limit (?:reached|exceeded|hit))(?: \(429\)|\|\d{10,13}| [·•∙-] resets? .+|[.,] (?:please )?try again .+)?`,
].join('|') + ')\\.?$', 'iu');
const authDiagnostic = /^(?:not logged in|not authenticated|unauthenticated|(?:login|sign in|authentication) required|invalid API key(?: · Please run \/login)?|(?:API Error: *|HTTP |(?:unexpected )?status(?: code)?:? )401(?: Unauthorized)?(?:: .*| \{.*\})?)\.?$/iu;

export function providerSignal(error) {
  const signal = error?.providerSignal ?? structuredFailure(error);
  if (signal) return signal;
  const line = String(error?.message || '').trim();
  if (QUOTA_LIMIT_PATTERN.test(line)) return 'quota';
  return authDiagnostic.test(line) ? 'auth' : null;
}

// ACP can end a successful prompt with a single provider notice. Do not
// interpret a quoted example inside a longer answer as an account failure.
export function antiFailure(text) {
  const notice = text.trim();
  if (/^⚠\uFE0F? *Individual quota reached\.(?: Please upgrade your subscription to increase your limits\.| Try later\.)?(?: Resets in [\dhms .]+)?$/iu.test(notice)) {
    return Object.assign(Error(notice), { providerSignal: 'quota' });
  }
  const status = /^⚠\uFE0F? *([A-Z_]+) \(code (\d+)\):.*$/u.exec(notice);
  if (!status) return null;
  const code = status[1] === 'RESOURCE_EXHAUSTED' && status[2] === '8' ? 429
    : status[1] === 'UNAUTHENTICATED' && status[2] === '16' ? 401 : Number(status[2]);
  return Object.assign(Error(notice), { code });
}
