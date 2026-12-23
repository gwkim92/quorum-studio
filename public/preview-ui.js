// 작업 패널의 '미리보기' 탭: 에이전트가 연 브라우저 화면과, 사용자가 직접 여는 개발 서버 화면입니다.
import { authUrl } from './api-client.js';
const defaultPorts = [3000, 4001, 5173, 8080];
const storagePrefix = 'quorum:preview-url:';
const autoOpenKey = 'quorum:preview-auto-open';
// 앱의 보안 정책(frame-src)이 허용하는 주소와 같습니다. 다른 주소는 넣어도 빈 화면만 나옵니다.
const framedHosts = new Set(['localhost', '127.0.0.1']);

const toolVerbs = {
  quorum_browser_open: '이동',
  quorum_browser_click: '클릭',
  quorum_browser_type: '입력',
  quorum_browser_inspect: '확인',
  quorum_browser_eval: '실행',
  quorum_capture_url: '캡처',
};

export function normalizeLocalPreviewUrl(raw) {
  const input = String(raw || '').trim();
  if (!input) return { ok: false, error: '미리 볼 주소나 포트 번호를 입력하세요.' };

  let candidate = input;
  if (/^:?\d{2,5}$/u.test(candidate)) {
    const portNum = Number(candidate.replace(/^:/u, ''));
    if (portNum < 1 || portNum > 65535) return { ok: false, error: '포트 번호는 1부터 65535까지 쓸 수 있습니다.' };
    candidate = `http://localhost:${portNum}/`;
  } else if (/^(?:localhost|127\.0\.0\.1)(?::\d+)?(?:\/.*)?$/iu.test(candidate)) {
    candidate = `http://${candidate}`;
  } else if (!/^https?:\/\//iu.test(candidate)) {
    return { ok: false, key: 'preview.onlyLocal' };
  }

  let parsed;
  try {
    parsed = new URL(candidate);
  } catch {
    return { ok: false, error: 'localhost 주소나 포트 번호를 입력하세요.' };
  }
  if (parsed.username || parsed.password || parsed.protocol !== 'http:' || !framedHosts.has(parsed.hostname)) {
    return { ok: false, key: 'preview.onlyLocal' };
  }
  return { ok: true, url: parsed.toString() };
}

// The live feed can cross reconnects. Keep URLs free of credentials,
// query parameters and fragments, and never display raw input arguments.
function liveRoute(value) {
  if (typeof value !== 'string' || !URL.canParse(value)) return '';
  const url = new URL(value);
  if (url.username || url.password || !/^https?:$/u.test(url.protocol) || !(framedHosts.has(url.hostname) || url.hostname === '[::1]')) return '';
  return url.origin + (url.pathname === '/' ? '' : url.pathname);
}

function actionPoint(item) {
  const { x, y, kind } = item.point || {};
  if (!['click', 'type'].includes(kind) || item.tool !== 'quorum_browser_' + kind
      || !Number.isInteger(x) || !Number.isInteger(y) || x < 0 || y < 0 || x >= 2560 || y >= 2000) return null;
  return { x, y, kind };
}

function actionLabel(item) {
  const point = actionPoint(item);
  const route = liveRoute(item.url);
  return [toolVerbs[item.tool] || '브라우저', point && `(${point.x}, ${point.y})`, route].filter(Boolean).join(' · ');
}

export function extractLocalPorts(daemons = []) {
  const found = [];
  const seen = new Set();
  const re = /(?:localhost|127\.0\.0\.1|0\.0\.0\.0):(\d{2,5})/giu;
  for (const d of Array.isArray(daemons) ? daemons : []) {
    if (d?.status && d.status !== 'running') continue;
    const text = [d?.command || '', ...(Array.isArray(d?.logsTail) ? d.logsTail : [])].join('\n');
    let match;
    while ((match = re.exec(text)) !== null) {
      const port = Number(match[1]);
      if (port >= 80 && port <= 65535 && !seen.has(port)) {
        seen.add(port);
        found.push(port);
      }
    }
  }
  return found;
}

export function createPreviewController({ $, node, button, statusText, api, route, getRoom, t, onAutoOpen }) {
  let mode = 'interactive';
  let activeUrl = '';
  let viewport = 'desktop';
  let detectedPorts = [];
  let currentTab = '';
  let autoOpen = (() => {
    try { return localStorage.getItem(autoOpenKey) === '1'; } catch { return false; }
  })();

  let liveState = {
    agent: '',
    agentName: '',
    phase: 'idle',
    url: '',
    detail: '',
    imageUrl: '',
    image: null,
    width: 1280,
    height: 800,
    consoleErrorCount: 0,
    networkErrorCount: 0,
    trail: [],
  };

  function savedUrlFor(roomId) {
    if (!roomId) return '';
    try { return localStorage.getItem(storagePrefix + roomId) || ''; } catch { return ''; }
  }

  function saveUrlFor(roomId, url) {
    if (!roomId) return;
    try {
      if (url) localStorage.setItem(storagePrefix + roomId, url);
      else localStorage.removeItem(storagePrefix + roomId);
    } catch {}
  }

  function setMode(nextMode) {
    mode = nextMode === 'live' ? 'live' : 'interactive';
    const liveView = $('preview-live-view');
    const interView = $('preview-interactive-view');
    if (liveView) liveView.hidden = mode !== 'live';
    if (interView) interView.hidden = mode !== 'interactive';
    for (const btn of document.querySelectorAll('#preview-mode-group .preview-mode-btn')) {
      const active = btn.dataset.previewMode === mode;
      btn.classList.toggle('is-active', active);
      btn.setAttribute('aria-pressed', String(active));
    }
    if (mode === 'live') drawLiveCanvas();
  }

  function renderAutoOpenBtn() {
    const btn = $('preview-auto-open');
    if (!btn) return;
    btn.classList.toggle('is-active', autoOpen);
    btn.setAttribute('aria-pressed', String(autoOpen));
  }

  function renderChips() {
    const box = $('preview-port-chips');
    if (!box) return;
    const liveSet = new Set(detectedPorts);
    const ordered = [...new Set([...detectedPorts, ...defaultPorts])];
    box.replaceChildren(...ordered.map(port => {
      const isLive = liveSet.has(port);
      const chip = button('preview-port-chip' + (isLive ? ' is-live' : ''), `:${port}`, () => {
        openUrl(`http://localhost:${port}/`);
      });
      if (isLive) chip.title = `${t('preview.activePorts')} http://localhost:${port}/`;
      return chip;
    }));
  }

  function renderViewport() {
    const stage = $('preview-stage');
    if (stage) stage.classList.toggle('is-mobile', viewport === 'mobile');
    for (const btn of document.querySelectorAll('#preview-viewport-group .preview-vp-btn')) {
      const active = btn.dataset.viewport === viewport;
      btn.classList.toggle('is-active', active);
      btn.setAttribute('aria-pressed', String(active));
    }
  }

  function setError(message = '') {
    const el = $('preview-error');
    if (el) el.textContent = message;
  }

  function openUrl(raw, { persist = true } = {}) {
    const res = normalizeLocalPreviewUrl(raw);
    if (!res.ok) {
      setError(res.key ? t(res.key) : res.error);
      return false;
    }
    setError('');
    activeUrl = res.url;
    const input = $('preview-url-input');
    if (input) input.value = activeUrl;
    const frame = $('preview-iframe');
    const empty = $('preview-empty');
    const ext = $('preview-external-link');
    const reload = $('preview-reload-btn');
    if (frame) {
      frame.hidden = false;
      frame.src = activeUrl;
    }
    if (empty) empty.hidden = true;
    if (ext) {
      ext.href = activeUrl;
      ext.hidden = false;
    }
    if (reload) reload.disabled = false;
    statusText($('preview-status'), t('preview.loading', { url: activeUrl }));
    const r = getRoom();
    if (persist && r?.id) saveUrlFor(r.id, activeUrl);
    return true;
  }

  function drawLiveCanvas() {
    const canvas = $('preview-live-canvas');
    const empty = $('preview-live-empty');
    if (!canvas) return;
    const img = liveState.image;
    if (!img || !img.complete || !img.naturalWidth) {
      canvas.hidden = true;
      if (empty) empty.hidden = false;
      return;
    }
    if (empty) empty.hidden = true;
    canvas.hidden = false;
    if (canvas.width !== img.naturalWidth || canvas.height !== img.naturalHeight) {
      canvas.width = img.naturalWidth;
      canvas.height = img.naturalHeight;
    }
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.clearRect(0, 0, canvas.width, canvas.height);
    ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
    const point = liveState.point;
    if (!point || point.x >= liveState.width || point.y >= liveState.height) return;
    const x = point.x * canvas.width / liveState.width;
    const y = point.y * canvas.height / liveState.height;
    ctx.save();
    ctx.beginPath();
    ctx.arc(x, y, 12, 0, Math.PI * 2);
    ctx.strokeStyle = 'white';
    ctx.lineWidth = 6;
    ctx.stroke();
    ctx.strokeStyle = getComputedStyle(canvas).getPropertyValue('--accent').trim() || 'black';
    ctx.lineWidth = 3;
    ctx.stroke();
    ctx.restore();
  }

  function renderLiveHud() {
    const banner = $('preview-live-banner');
    const dot = $('preview-live-dot');
    const action = $('preview-live-action');
    const errorsEl = $('preview-live-errors');
    const handoff = $('preview-live-handoff');
    const trailList = $('preview-live-trail');

    if (banner) {
      banner.hidden = liveState.phase === 'idle';
      banner.classList.toggle('is-acting', liveState.phase === 'acting');
    }
    if (dot) {
      dot.className = 'preview-live-dot' + (liveState.agent ? ` is-${liveState.agent}` : '') + (liveState.phase === 'acting' ? ' is-pulsing' : '');
    }
    if (action) {
      const verb = toolVerbs[liveState.tool] || (liveState.phase === 'closed' ? '완료' : '동작');
      const target = liveState.detail || liveState.url || '';
      action.textContent = `${liveState.agentName || liveState.agent || '에이전트'} · ${verb}${target ? ': ' + target : ''}`;
    }
    if (errorsEl) {
      const totalErr = (liveState.consoleErrorCount || 0) + (liveState.networkErrorCount || 0);
      errorsEl.hidden = totalErr <= 0;
      if (totalErr > 0) errorsEl.textContent = `콘솔 ${liveState.consoleErrorCount} · 네트워크 ${liveState.networkErrorCount}`;
    }
    if (handoff) {
      const localCheck = liveState.url ? normalizeLocalPreviewUrl(liveState.url) : { ok: false };
      handoff.hidden = !localCheck.ok;
    }
    if (trailList) {
      trailList.hidden = !liveState.trail.length;
      trailList.replaceChildren(...liveState.trail.map(item => {
        const li = node('li', 'preview-trail-item');
        li.append(node('span', 'preview-trail-agent', item.agentName || item.agent || ''), node('span', 'preview-trail-text', item.summary));
        return li;
      }));
    }
    drawLiveCanvas();
  }

  function resetLiveState() {
    const canvas = $('preview-live-canvas');
    if (canvas) canvas.width = 0;
    liveState = {
      agent: '', agentName: '', phase: 'idle', url: '', detail: '',
      imageUrl: '', image: null,
      width: 1280, height: 800, consoleErrorCount: 0, networkErrorCount: 0, trail: [],
    };
    renderLiveHud();
  }

  function handleAgentBrowserEvent(payload) {
    if (!payload || typeof payload !== 'object') return;
    if (payload.clear === true) {
      resetLiveState();
      if (payload.phase === 'closed') return;
    }
    if (payload.clearImage === true) {
      liveState.image = null;
      liveState.imageUrl = '';
    }
    const prevImgUrl = liveState.imageUrl;
    liveState.tool = payload.phase === 'closed' ? '' : payload.tool || liveState.tool;
    liveState.agent = payload.agent || liveState.agent;
    liveState.agentName = payload.agentName || liveState.agentName;
    liveState.phase = payload.phase || liveState.phase;
    if (payload.url) liveState.url = liveRoute(payload.url);
    liveState.point = actionPoint(payload);
    const point = liveState.point;
    liveState.detail = [point && `(${point.x}, ${point.y})`, liveState.url].filter(Boolean).join(' · ');
    if (payload.width) liveState.width = payload.width;
    if (payload.height) liveState.height = payload.height;
    if (typeof payload.consoleErrorCount === 'number') liveState.consoleErrorCount = payload.consoleErrorCount;
    if (typeof payload.networkErrorCount === 'number') liveState.networkErrorCount = payload.networkErrorCount;

    if (Array.isArray(payload.trail)) {
      const names = { claude: 'Claude', codex: 'Codex', anti: 'Antigravity' };
      liveState.trail = payload.trail.slice(0, 5).filter(item => item && Object.hasOwn(names, item.agent))
        .map(item => ({ agentName: names[item.agent], summary: actionLabel(item) }));
    } else if (payload.phase === 'frame') {
      const summary = actionLabel(payload);
      if (liveState.trail[0]?.summary !== summary) {
        liveState.trail.unshift({ agent: liveState.agent, agentName: liveState.agentName, summary });
        if (liveState.trail.length > 5) liveState.trail.pop();
      }
    }

    if (payload.imageUrl && payload.imageUrl !== prevImgUrl) {
      liveState.imageUrl = payload.imageUrl;
      liveState.image = null;
      const img = new Image();
      img.onload = () => {
        if (liveState.imageUrl !== payload.imageUrl) return;
        liveState.image = img;
        drawLiveCanvas();
      };
      img.src = authUrl(payload.imageUrl);
    }

    renderLiveHud();

    if (autoOpen && (payload.phase === 'acting' || payload.phase === 'frame')) {
      setMode('live');
      onAutoOpen?.('live');
    }
  }

  function clearView() {
    activeUrl = '';
    setError('');
    const input = $('preview-url-input');
    if (input) input.value = '';
    const frame = $('preview-iframe');
    const empty = $('preview-empty');
    const ext = $('preview-external-link');
    const reload = $('preview-reload-btn');
    if (frame) {
      frame.hidden = true;
      frame.removeAttribute('src');
    }
    if (empty) empty.hidden = false;
    if (ext) ext.hidden = true;
    if (reload) reload.disabled = true;
    statusText($('preview-status'), '');
  }

  function applyDetectedPorts(daemons, { autoOpenOnNewPort = false } = {}) {
    const nextPorts = extractLocalPorts(daemons);
    const added = nextPorts.find(p => !detectedPorts.includes(p));
    detectedPorts = nextPorts;
    renderChips();
    if (autoOpenOnNewPort && autoOpen && added && liveState.phase !== 'acting') {
      openUrl(`http://localhost:${added}/`, { persist: true });
      setMode('interactive');
      onAutoOpen?.('interactive');
    }
  }

  async function refreshDetectedPorts() {
    const r = getRoom();
    if (!r?.id || r.demo) {
      detectedPorts = [];
      renderChips();
      return;
    }
    try {
      const data = await api(route(r.id) + '/daemons');
      applyDetectedPorts(data?.daemons || [], { autoOpenOnNewPort: false });
    } catch {
      detectedPorts = [];
      renderChips();
    }
    if (!activeUrl && detectedPorts.length && mode === 'interactive') {
      openUrl(`http://localhost:${detectedPorts[0]}/`, { persist: false });
    }
  }

  function reloadIfInteractive() {
    if (currentTab !== 'preview' || mode !== 'interactive' || !activeUrl) return;
    const frame = $('preview-iframe');
    if (frame && !frame.hidden) frame.src = activeUrl;
  }

  function sync(tab) {
    currentTab = tab;
    renderAutoOpenBtn();
    renderViewport();
    renderChips();
    renderLiveHud();
    if (tab !== 'preview') return;
    refreshDetectedPorts();
    if (!activeUrl && mode === 'interactive') {
      const saved = savedUrlFor(getRoom()?.id);
      if (saved) openUrl(saved, { persist: false });
    }
  }

  function onRoomChanged(nextRoom) {
    detectedPorts = [];
    resetLiveState();
    const saved = savedUrlFor(nextRoom?.id);
    if (saved) openUrl(saved, { persist: false });
    else clearView();
  }

  for (const btn of document.querySelectorAll('#preview-mode-group .preview-mode-btn')) {
    btn.addEventListener('click', () => setMode(btn.dataset.previewMode));
  }

  $('preview-auto-open')?.addEventListener('click', () => {
    autoOpen = !autoOpen;
    try { localStorage.setItem(autoOpenKey, autoOpen ? '1' : '0'); } catch {}
    renderAutoOpenBtn();
  });

  $('preview-live-handoff')?.addEventListener('click', () => {
    if (!liveState.url) return;
    setMode('interactive');
    openUrl(liveState.url);
  });

  $('preview-url-form')?.addEventListener('submit', event => {
    event.preventDefault();
    setMode('interactive');
    openUrl($('preview-url-input')?.value || '');
  });

  // 다른 주소의 화면이라 안에서 무엇이 보이는지 알 수 없습니다(꺼진 서버의 오류 화면도 load를 보냅니다). 그래서 '표시 중'이라고 하지 않습니다.
  $('preview-iframe')?.addEventListener('load', () => {
    if (activeUrl) statusText($('preview-status'), t('preview.loaded', { url: activeUrl }));
  });

  $('preview-reload-btn')?.addEventListener('click', () => {
    const frame = $('preview-iframe');
    if (!frame || !activeUrl) return;
    frame.src = activeUrl;
  });

  for (const btn of document.querySelectorAll('#preview-viewport-group .preview-vp-btn')) {
    btn.addEventListener('click', () => {
      viewport = btn.dataset.viewport === 'mobile' ? 'mobile' : 'desktop';
      renderViewport();
    });
  }

  setMode('interactive');
  renderAutoOpenBtn();
  renderViewport();
  renderChips();

  return {
    sync,
    onRoomChanged,
    openUrl,
    clearView,
    setMode,
    handleAgentBrowserEvent,
    handleDaemonsUpdate: applyDetectedPorts,
    reloadIfInteractive,
  };
}
