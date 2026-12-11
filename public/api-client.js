// 화면의 모든 /api 요청이 거치는 공용 요청 함수입니다.
// 이 Mac의 화면은 연결할 때 받은 기기 토큰을 x-quorum-auth 헤더로 보내고, 헤더를 붙일 수 없는 GET(EventSource·이미지·내려받기)은
// authUrl()로 읽기 표(qa=)를 붙입니다. 토큰은 이 출처(주소+포트)의 localStorage에만 두어 다른 포트의 페이지가 읽지 못합니다.
const storageKey = 'quorum.localAuth.v1';
const authListeners = new Set();
let credentials = loadCredentials();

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
  credentials = { token, ticket };
  try { localStorage.setItem(storageKey, JSON.stringify(credentials)); } catch {}
}

export function clearLocalCredentials() {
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

export async function api(path, data, options = {}) {
  if (!path.startsWith('/api/local-auth/') && await needsLocalConnect()) {
    announceLocalAuth();
    throw localAuthError();
  }
  const method = options.method || (data === undefined ? 'GET' : 'POST');
  const hasBody = data !== undefined && data !== null;
  const headers = {};
  if (hasBody) headers['content-type'] = 'application/json';
  if (credentials?.token) headers['x-quorum-auth'] = credentials.token;
  const response = await fetch(path, {
    method,
    headers,
    ...(hasBody ? { body: JSON.stringify(data) } : {}),
  });
  const result = await response.json().catch(() => ({}));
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
  if (!response.ok) throw Object.assign(Error(result.error), { status: response.status, continuation: result.continuation });
  return result;
}
