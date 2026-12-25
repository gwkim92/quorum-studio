// 화면의 모든 /api 요청이 거치는 공용 요청 함수입니다.
// 이 Mac의 화면은 연결할 때 받은 기기 토큰을 x-quorum-auth 헤더로 보내고, 헤더를 붙일 수 없는 GET(EventSource·이미지·내려받기)은
// authUrl()로 읽기 표(qa=)를 붙입니다. 토큰은 이 출처(주소+포트)의 localStorage에만 두어 다른 포트의 페이지가 읽지 못합니다.
const storageKey = 'quorum.localAuth.v1';
const authListeners = new Set();
// A studio tab uses the remote host's HttpOnly cookie. Never load or mutate
// browser pairing credentials, even before its bootstrap module runs.
export const studioPage = globalThis.location?.pathname === '/studio';
let studioMarker = '';
let credentials = studioPage ? null : loadCredentials();
let nativeSession = false;

export function startStudioSession(deviceId) {
  if (!studioPage || studioMarker || typeof deviceId !== 'string' || !/^[a-f0-9]{32}$/u.test(deviceId)) {
    throw Error('원격 기기 정보를 확인할 수 없습니다.');
  }
  studioMarker = 'studio.' + deviceId;
}

// Installed Rust uses the same client but never replaces the legacy browser
// entry. Only requests with the full browser credential can obtain a read pass.
export async function startNativeSession(token) {
  if (studioPage) return false;
  let ticket = '';
  try {
    const response = await fetch('/api/local-auth/status', {
      headers: { 'x-quorum-auth': token, 'x-quorum-classic': '1' },
      credentials: 'omit', redirect: 'error',
    });
    if (!response.ok) throw Error('브라우저 연결 상태를 확인할 수 없습니다.');
    const result = await response.json();
    if (!result.authenticated || !result.ticket) return false;
    ticket = result.ticket;
  } catch (error) {
    // 전에 연결해 둔 브라우저면 확인하지 못해도 화면을 엽니다. 불러오지 못했다는 말과 단추는 화면이 보입니다.
    if (nativeSession || !storedToken(token)) throw error;
  }
  nativeSession = true;
  credentials = { token, ticket };
  probe = Promise.resolve(false);
  return true;
}

// browser-link.js와 이 파일이 저장해 둔 토큰인지 봅니다.
function storedToken(token) {
  try { return ['quorum.nativeBrowser.v1', storageKey].some(key => localStorage.getItem(key)?.includes(token)); } catch { return false; }
}

// 확인하지 못한 채로 연 화면이면 호스트가 답할 때 확인을 마칩니다. 연결이 풀린 브라우저면 false입니다.
export const confirmNativeSession = async () => !nativeSession || Boolean(credentials.ticket) || startNativeSession(credentials.token);

export async function refreshNativeSession() {
  if (studioPage) return (await api('/api/remote/status')).isRemoteClient === true;
  return nativeSession && startNativeSession(credentials.token);
}

function loadCredentials() {
  try {
    const saved = JSON.parse(localStorage.getItem(storageKey) || 'null');
    if (typeof saved?.token === 'string' && typeof saved?.ticket === 'string') return saved;
  } catch {}
  return null;
}

export function hasLocalCredentials() {
  return Boolean(credentials);
}

export function saveLocalCredentials({ token, ticket }) {
  if (studioPage) return;
  credentials = { token, ticket };
  try { localStorage.setItem(storageKey, JSON.stringify(credentials)); } catch {}
}

export function clearLocalCredentials() {
  if (studioPage) return;
  credentials = null;
  try { localStorage.removeItem(storageKey); } catch {}
}

export function onLocalAuthRequired(listener) {
  authListeners.add(listener);
  return () => authListeners.delete(listener);
}

function announceLocalAuth() {
  for (const listener of authListeners) {
    try { listener(); } catch {}
  }
}

// 같은 출처의 /api GET 주소에 읽기 표를 붙입니다. 다른 주소(data:, blob:, 외부)는 그대로 둡니다.
export function authUrl(path) {
  if (studioPage) {
    if (!studioMarker || typeof path !== 'string' || !path.startsWith('/api/')) return path;
    const url = new URL(path, location.origin);
    const media = /^\/api\/(?:captures\/.+|rooms\/[^/]+\/(?:events|(?:attachments|mail|captures|images|videos)\/.+))$/u;
    const preview = /^\/api\/rooms\/[^/]+\/mail$/u.test(url.pathname) && url.searchParams.has('preview');
    if (url.origin !== location.origin || !(media.test(url.pathname) || preview)) return path;
    url.searchParams.set('qa', studioMarker);
    return url.pathname + url.search + url.hash;
  }
  if (!credentials?.ticket || typeof path !== 'string' || !path.startsWith('/api/')) return path;
  return path + (path.includes('?') ? '&' : '?') + 'qa=' + encodeURIComponent(credentials.ticket);
}

// 페이지를 연 뒤 첫 요청 전에 한 번만 묻습니다. 저장된 토큰이 있으면 함께 보내 아직 유효한지 확인합니다.
// 이 Mac에서 연 화면이 연결되지 않았거나 토큰이 더는 유효하지 않으면 다른 요청을 보내지 않고 연결 창을 엽니다
// (여러 화면 부품이 동시에 401을 받아 콘솔 오류가 쌓이지 않게). 원격 기기에서는 이 경로가 로컬 응답을 주지 않으므로 그대로 진행합니다.
let probe = null;
function needsLocalConnect() {
  probe ||= fetch('/api/local-auth/status', { headers: credentials?.token ? { 'x-quorum-auth': credentials.token } : {} })
    .then(response => (response.ok ? response.json() : null))
    .then(result => {
      if (result?.authenticated !== false) return false;
      if (credentials) clearLocalCredentials();
      return true;
    })
    .catch(() => false);
  return probe;
}

function localAuthError() {
  return Object.assign(Error('이 창을 Quorum에 연결해야 합니다.'), { status: 401, localAuthRequired: true });
}

// The installed host grants a dedicated Chrome profile only to a direct
// /work in the main conversation. Never upgrade an automatic turn to a write.
export function nativeBrowserAvailable(room) {
  return Boolean(!studioPage && room?.nativeBrowserAvailable === true && room.nativeEditable === true
    && room.workspace && !room.demo);
}

export function nativeBrowserRequest(room, request) {
  // A request that carries anything besides its text and mode belongs to another scope.
  const direct = Object.keys(request).every(key => ['mode', 'text'].includes(key) || request[key] === undefined);
  return nativeBrowserAvailable(room) && room.computerUse === true && direct && request.mode === 'work'
    && typeof request.text === 'string' && request.text.trim() !== '' && !request.text.trimStart().startsWith('/');
}

// 서버가 문구 없이 오류 코드만 보내면 사람이 읽을 문장으로 바꿉니다. 코드는 error.code에 그대로 남습니다.
const codeTexts = { RETRY_GRANT: '허용된 권한으로는 이 단계를 이어갈 수 없습니다. 필요한 권한을 허용한 뒤 이어서 진행하세요.' };
const errorText = ({ error, code }) => (error && error !== code ? error
  : codeTexts[code] || '요청을 처리하지 못했습니다. 현재 상태를 확인한 뒤 다시 시도하세요.');

// 서버에 닿지 못하면 브라우저마다 다른 영어 문장이 옵니다. 오류의 종류(TypeError)는 그대로 두고 사람이 읽을 문장으로 바꿉니다.
// 보낸 뒤에 끊겼을 수도 있으므로 보내지 못했다고 하지 않습니다.
function offline(cause) {
  throw Object.assign(TypeError('연결이 끊겨 요청을 마치지 못했습니다. 다시 시도하세요.', { cause }), { code: 'OFFLINE' });
}

// 호스트에 닿는지 지켜봅니다. 요청과 연결(EventSource)의 답을 한곳에 모아, 닿지 못한 채 offlineAfter(ms)가 지나거나 요청이 두 번 이어서
// 닿지 못하면 끊긴 것으로 봅니다. 답이 하나라도 오면 이어진 것입니다. 느린 답과 끊긴 연결을 가르려고 그동안 버전을 따로 묻습니다(ask).
// 물은 것이 거절되지 않고 열려 있으면 느린 호스트일 수 있어 silence까지 기다립니다. 신호까지 멎었으면 그만큼 기다리지 않습니다.
// Mac이 잠들었다 깨면 그때부터 다시 셉니다. 잠든 시간을 세면 깨어나자마자 끊긴 것으로 보입니다.
export const watchTimes = {
  ping: 15_000, late: 1000, // 호스트가 연결마다 보내는 신호(ping)의 간격과 그보다 늦어도 기다리는 시간
  patience: 750, patienceMax: 8000, // 요청 하나의 답이 이만큼 늦으면 호스트에 따로 묻습니다. 그래도 답하면 느린 요청이므로 더 기다립니다.
  silence: 16_000, // 받기만 하고 답하지 않는 호스트를 기다리는 시간. 15초까지 걸리는 답은 느린 답입니다.
  ask: 1000, askSlow: 5000, slowAfter: 180_000, // 끊긴 동안 묻는 간격
  check: 250, idle: 2000, asleep: 5000, // 살피는 간격과, 그보다 오래 살피지 못했으면 잠들었던 것으로 보는 시간
};
export function createConnectionWatch({
  offlineAfter, ask, changed, revive,
  now = () => performance.now(), later = (fn, ms) => setTimeout(fn, ms), cancel = id => clearTimeout(id), hidden = () => document.hidden,
}) {
  const times = watchTimes;
  const waiting = new Set();
  const asking = new Set(); // 따로 물었지만 아직 답이 없는 것
  let last = now(); // 마지막으로 살핀 때
  let timer;
  let due = Infinity;
  let beatAt = null; // 연결의 마지막 신호. 연결이 없으면 null
  let heardAt = 0; // 요청이나 연결이 마지막으로 답한 때
  let doubt = null; // 답이 오지 않기 시작한 때
  let failures = 0;
  let stale = false; // 연결이 조용합니다. 호스트가 답하면 다시 이어야 합니다.
  let offline = false;
  let offlineAt = 0;
  let askAt = 0;

  function arm(ms = offline || doubt !== null || waiting.size ? times.check : times.idle) {
    if (due <= now() + ms) return;
    cancel(timer);
    due = now() + ms;
    timer = later(check, ms);
  }
  function lose() {
    if (offline || hidden()) return;
    offline = true;
    offlineAt = now();
    waiting.forEach(giveUp);
    changed(true);
  }
  function giveUp(entry) {
    if (entry.stop && waiting.delete(entry)) entry.stop();
  }
  // 잠들었거나 보이지 않던 동안은 세지 않습니다.
  function restart(at) {
    if (doubt !== null) doubt = at;
    if (beatAt !== null) beatAt = at;
  }
  function heard() {
    const at = now();
    const again = offline || stale;
    const wasOffline = offline;
    failures = 0;
    heardAt = at;
    doubt = null;
    offline = stale = false;
    for (const entry of waiting) {
      if (at - entry.at >= entry.patience) entry.patience = Math.min(entry.patience * 2, times.patienceMax);
      entry.at = at;
    }
    if (again && beatAt !== null) beatAt = at;
    if (wasOffline) changed(false);
    if (again) revive(wasOffline);
  }
  function askHost(at) {
    askAt = at + (offline && at - offlineAt > times.slowAfter ? times.askSlow : times.ask);
    // 하나는 느린 답을 끝까지 기다리고, 끊긴 동안 거듭 묻는 것은 짧게 기다립니다. 멈췄던 호스트가 돌아오면 새로 물은 것에 먼저 답합니다.
    const long = ![...asking].some(item => item.long);
    const stop = new AbortController();
    const question = { long, stop, until: at + (long ? times.silence : 2 * times.ask) };
    asking.add(question);
    return ask(stop.signal).finally(() => asking.delete(question));
  }
  function check() {
    due = Infinity;
    // 보이지 않는 화면은 세지도 묻지도 않습니다. 다시 보이면 wake가 이어갑니다.
    if (hidden()) return;
    const at = now();
    const slept = at - last > times.asleep;
    last = at;
    if (slept) {
      restart(at);
      revive(false);
    }
    for (const { stop, until } of asking) if (at >= until) stop.abort();
    if (offline) for (const entry of waiting) if (at - entry.at >= offlineAfter) giveUp(entry);
    const overdue = since => at - since - times.ping - times.late;
    if (beatAt !== null && overdue(beatAt) > 0) stale = true;
    if (stale || [...waiting].some(entry => at - entry.at >= entry.patience)) doubt ??= at;
    const silent = beatAt !== null && overdue(Math.max(beatAt, heardAt)) >= offlineAfter;
    if (doubt !== null && (silent || at - doubt >= (asking.size ? times.silence : offlineAfter))) lose();
    if ((offline || (doubt !== null && !asking.size)) && at >= askAt) askHost(at);
    arm();
  }
  return {
    offline: () => offline,
    // 요청 하나의 시작과 끝입니다. stop은 끊겼을 때 그만둘 수 있는 요청(읽기)만 줍니다. 답하지 않는 요청이 남으면 브라우저가 다음 요청을 보내지 못합니다.
    // 끊긴 동안 시작한 읽기는 offlineAfter까지만 기다립니다.
    asked(stop) {
      const entry = { at: now(), patience: times.patience, stop };
      waiting.add(entry);
      arm();
      return entry;
    },
    answered(entry) {
      waiting.delete(entry);
      heard();
    },
    failed(entry) {
      if (!waiting.delete(entry)) return;
      failures += 1;
      doubt ??= now();
      if (failures > 1) lose();
      arm();
    },
    // 연결을 시작할 때, 연결이 신호를 보낼 때, 연결이 끊길 때, 연결을 두지 않을 때입니다.
    open() {
      beatAt = now();
      arm();
    },
    beat() {
      beatAt = now();
      heard();
      arm();
    },
    lost() {
      doubt ??= now();
      arm();
    },
    rest() { beatAt = null; },
    // 화면이 다시 보입니다. 보이지 않던 동안 기다린 것은 세지 않습니다.
    wake() {
      last = now();
      restart(last);
      failures = askAt = 0;
      arm(0);
    },
    // 사용자가 다시 연결을 누르면 바로 묻습니다. 답이 왔으면 true로 끝납니다.
    retry: () => askHost(now()),
  };
}

let watch = null;
export function watchConnection(options) {
  watch = createConnectionWatch({ ...options, ask: signal => api('/api/version', undefined, { signal }).then(() => true, error => error.code !== 'OFFLINE') });
  return watch;
}
// 끊긴 동안에는 바꾸는 요청을 보내지 않습니다. 멈춰 있던 호스트가 나중에 한꺼번에 받아 실행하면 다시 보낸 것과 겹칩니다.
// 끊긴 동안의 요청은 모두 이 말로 실패하고, 연결되면 화면이 이 말을 지웁니다.
export const awayText = '연결이 끊겨 처리하지 못했습니다. 연결되면 다시 시도하세요.';
const unsent = cause => Object.assign(TypeError(awayText, { cause }), { code: 'OFFLINE', unsent: true });
// 앞단의 서버(Tailscale 등)가 호스트 대신 보낸 답입니다.
const notHost = new Set([502, 504]);

// 짝지은 기기에서 오면 Mac에 묻지 않고 거절하는 요청입니다(web/remote_policy.rs). 세션을 열거나 볼 때 화면이 스스로 보내는 것만 적습니다.
const macRoutes = /^\/api\/rooms\/[^/]+\/(?:project-mcp|project-cli|daemons|seen|settings)$/u;

export async function api(path, data, options = {}) {
  if (studioPage) {
    const url = new URL(path, location.origin);
    if (!studioMarker || !path.startsWith('/api/') || url.origin !== location.origin ||
        !url.pathname.startsWith('/api/') || url.pathname.startsWith('/api/local-auth/') || macRoutes.test(url.pathname)) {
      throw Object.assign(Error('원격 접속에서는 쓸 수 없는 기능입니다. Quorum을 실행 중인 Mac에서 사용하세요.'), { status: 403 });
    }
  } else if (!path.startsWith('/api/local-auth/') && await needsLocalConnect()) {
    announceLocalAuth();
    throw localAuthError();
  }
  const method = options.method || (data === undefined ? 'GET' : 'POST');
  if (method !== 'GET' && watch?.offline()) throw unsent();
  const hasBody = data !== undefined && data !== null;
  const headers = {};
  const pairing = globalThis.window?.quorumNativeClassic && /^\/api\/local-auth\/(request|redeem)$/u.test(path);
  if (studioPage) headers['x-quorum-auth'] = studioMarker;
  if (studioPage || nativeSession || pairing) {
    headers['x-quorum-classic'] = '1';
    if (nativeSession && method === 'POST' && path === '/api/preferences/notify'
        && data?.osNotify === true && options.nativeNotifyConsent === true) {
      data = { ...data, nativeNotifyConsent: true, nativeNotifyLocale: options.nativeNotifyLocale };
    }
    if (method === 'POST' && path.endsWith('/terminal') && data?.command) {
      if (!confirm('현재 프로젝트에서 다음 명령을 실행할까요?\n\n' + data.command)) {
        throw Object.assign(Error('명령 실행을 취소했습니다.'), { code: 'CANCELLED' });
      }
      data = { ...data, confirmed: true };
    }
  }
  if (hasBody) headers['content-type'] = 'application/json';
  if (!pairing && credentials?.token) headers['x-quorum-auth'] = credentials.token;
  // signal이 있는 것은 지켜보는 쪽이 따로 물은 것입니다. 캐시를 거치면 같은 주소로 먼저 물은 것이 끝날 때까지 보내지 않습니다.
  const reading = watch && method === 'GET' && !options.signal ? new AbortController() : null;
  const asked = options.signal ? null : watch?.asked(reading && (() => reading.abort()));
  const signal = options.signal || reading?.signal;
  const response = await fetch(path, {
    method,
    headers,
    ...(signal ? { signal } : {}),
    ...(options.signal ? { cache: 'no-store' } : {}),
    ...(options.responseType === 'blob' ? { redirect: 'error', cache: 'no-store' } : {}),
    ...(studioPage ? { credentials: 'same-origin', redirect: 'error', cache: 'no-store' } : {}),
    ...(nativeSession || pairing ? { redirect: 'error', credentials: 'omit' } : {}),
    ...(hasBody ? { body: JSON.stringify(data) } : {}),
  }).then(answer => (notHost.has(answer.status) ? Promise.reject(Error(String(answer.status))) : answer))
    .catch(cause => {
      watch?.failed(asked);
      if (method === 'GET' && watch?.offline()) throw unsent(cause);
      return offline(cause);
    });
  watch?.answered(asked);
  // 첨부 문서도 같은 헤더로 요청합니다. 인증 실패 등 오류 응답은 아래의 공통 JSON 처리를 거칩니다.
  if (response.ok && options.responseType === 'blob') return response.blob();
  const result = await response.json().catch(() => ({}));
  if (studioPage && (response.status === 401 || (response.status === 403 && result?.error === 'AUTH'))) {
    if (studioMarker) {
      studioMarker = '';
      location.replace('/');
    }
    throw Object.assign(Error('원격 접속이 끝났습니다.'), { status: 401 });
  }
  if (nativeSession && response.status === 401) {
    throw Object.assign(Error('브라우저 연결이 해제됐습니다. 새로고침한 뒤 다시 연결하세요.'), {status: 401});
  }
  if (response.status === 401 && result?.localAuthRequired) {
    clearLocalCredentials();
    probe = Promise.resolve(true);
    announceLocalAuth();
    throw localAuthError();
  }
  if (response.status === 401 && result?.authRequired) {
    location.reload();
    throw Object.assign(Error(result.error || '원격 기기 인증이 필요합니다.'), { status: 401 });
  }
  if (!response.ok) throw Object.assign(Error(errorText(result)), { status: response.status, code: result.code, continuation: result.continuation });
  return result;
}
