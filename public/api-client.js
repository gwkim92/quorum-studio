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
  const response = await fetch('/api/local-auth/status', {
    headers: { 'x-quorum-auth': token, 'x-quorum-classic': '1' },
    credentials: 'omit', redirect: 'error',
  });
  if (!response.ok) throw Error('브라우저 연결 상태를 확인할 수 없습니다.');
  const result = await response.json();
  if (!result.authenticated || !result.ticket) return false;
  nativeSession = true;
  credentials = { token, ticket: result.ticket };
  probe = Promise.resolve(false);
  return true;
}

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
  const response = await fetch(path, {
    method,
    headers,
    ...(options.responseType === 'blob' ? { redirect: 'error', cache: 'no-store' } : {}),
    ...(studioPage ? { credentials: 'same-origin', redirect: 'error', cache: 'no-store' } : {}),
    ...(nativeSession || pairing ? { redirect: 'error', credentials: 'omit' } : {}),
    ...(hasBody ? { body: JSON.stringify(data) } : {}),
  }).catch(offline);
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
