// 스튜디오 패널 '프리뷰' 탭 컨트롤러: 에이전트 실시간 브라우저 관전(Canvas 커서·리플) + localhost 직접 조작 뷰.
const defaultPorts = [3000, 4001, 5173, 8080];
const storagePrefix = 'quorum:preview-url:';
const autoOpenKey = 'quorum:preview-auto-open';
const allowedHosts = new Set(['localhost', '127.0.0.1', '[::1]']);

const agentColors = {
  anti: '#3b82f6',
  claude: '#ea580c',
  codex: '#8b5cf6',
};

const toolVerbs = {
  quorum_browser_open: '이동',
  quorum_browser_click: '클릭',
  quorum_browser_type: '입력',
  quorum_browser_inspect: '검사',
  quorum_browser_eval: '실행',
  quorum_capture_url: '캡처',
};

export function normalizeLocalPreviewUrl(raw) {
  const input = String(raw || '').trim();
  if (!input) return { ok: false, error: '미리 볼 로컬 URL 또는 포트를 입력하세요.' };

  let candidate = input;
  if (/^:?\d{2,5}$/u.test(candidate)) {
    const portNum = Number(candidate.replace(/^:/u, ''));
    if (portNum < 1 || portNum > 65535) return { ok: false, error: '유효한 포트 번호(1~65535)를 입력하세요.' };
    candidate = `http://localhost:${portNum}/`;
  } else if (/^(?:localhost|127\.0\.0\.1|\[::1\])(?::\d+)?(?:\/.*)?$/iu.test(candidate)) {
    candidate = `http://${candidate}`;
  } else if (!/^https?:\/\//iu.test(candidate)) {
    return { ok: false, key: 'preview.onlyLocal', error: '보안상 localhost 또는 127.0.0.1 로컬 서버만 미리 볼 수 있습니다.' };
  }

  let parsed;
  try {
    parsed = new URL(candidate);
  } catch {
    return { ok: false, error: '유효한 localhost 주소를 입력하세요.' };
  }
  if (!['http:', 'https:'].includes(parsed.protocol) || !allowedHosts.has(parsed.hostname.toLowerCase())) {
    return { ok: false, key: 'preview.onlyLocal', error: '보안상 localhost 또는 127.0.0.1 로컬 서버만 미리 볼 수 있습니다.' };
  }
  return { ok: true, url: parsed.toString() };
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
    try { return localStorage.getItem(autoOpenKey) !== '0'; } catch { return true; }
  })();

  let liveState = {
    agent: '',
    agentName: '',
    phase: 'idle',
    url: '',
    detail: '',
    point: null,
    pointAt: 0,
    imageUrl: '',
    image: null,
    width: 1280,
    height: 800,
    consoleErrorCount: 0,
    networkErrorCount: 0,
    trail: [],
  };
  let rippleRaf = 0;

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
    statusText($('preview-status'), t('preview.loaded', { url: activeUrl }));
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

    const pt = liveState.point;
    if (pt && Number.isFinite(pt.x) && Number.isFinite(pt.y)) {
      const elapsed = Date.now() - liveState.pointAt;
      const duration = 1400;
      const progress = Math.min(1, Math.max(0, elapsed / duration));
      const color = agentColors[liveState.agent] || '#10a37f';
      const sx = canvas.width / Math.max(1, liveState.width || canvas.width);
      const sy = canvas.height / Math.max(1, liveState.height || canvas.height);
      const px = pt.x * sx;
      const py = pt.y * sy;

      ctx.save();
      if (progress < 1) {
        const radius = 10 + progress * 34;
        ctx.beginPath();
        ctx.arc(px, py, radius, 0, Math.PI * 2);
        ctx.strokeStyle = color;
        ctx.globalAlpha = 1 - progress;
        ctx.lineWidth = 3;
        ctx.stroke();
      }
      ctx.globalAlpha = 0.95;
      ctx.beginPath();
      ctx.arc(px, py, 7, 0, Math.PI * 2);
      ctx.fillStyle = color;
      ctx.fill();
      ctx.lineWidth = 2;
      ctx.strokeStyle = '#ffffff';
      ctx.stroke();

      const badgeText = `${liveState.agentName || liveState.agent || 'Agent'} · ${pt.kind === 'type' ? '입력' : '클릭'}`;
      ctx.font = '600 12px system-ui, -apple-system, sans-serif';
      const textW = ctx.measureText(badgeText).width;
      const boxW = textW + 14;
      const boxH = 22;
      const bx = Math.min(Math.max(6, px + 10), Math.max(6, canvas.width - boxW - 6));
      const by = Math.max(6, py - 28);
      ctx.fillStyle = color;
      ctx.beginPath();
      ctx.roundRect?.(bx, by, boxW, boxH, 6);
      if (!ctx.roundRect) ctx.rect(bx, by, boxW, boxH);
      ctx.fill();
      ctx.fillStyle = '#ffffff';
      ctx.textBaseline = 'middle';
      ctx.fillText(badgeText, bx + 7, by + boxH / 2);
      ctx.restore();

      if (progress < 1 && !rippleRaf) {
        rippleRaf = requestAnimationFrame(() => {
          rippleRaf = 0;
          drawLiveCanvas();
        });
      }
    }
  }

  function renderLiveHud() {
    const banner = $('preview-live-banner');
    const dot = $('preview-live-dot');
    const action = $('preview-live-action');
    const errorsEl = $('preview-live-errors');
    const handoff = $('preview-live-handoff');
    const trailList = $('preview-live-trail');

    if (banner) banner.classList.toggle('is-acting', liveState.phase === 'acting');
    if (dot) {
      dot.className = 'preview-live-dot' + (liveState.agent ? ` is-${liveState.agent}` : '') + (liveState.phase === 'acting' ? ' is-pulsing' : '');
    }
    if (action) {
      if (liveState.phase === 'idle') {
        action.textContent = '에이전트 대기 중';
      } else {
        const verb = toolVerbs[liveState.tool] || (liveState.phase === 'closed' ? '완료' : '동작');
        const target = liveState.detail || liveState.url || '';
        action.textContent = `${liveState.agentName || liveState.agent || '에이전트'} · ${verb}${target ? ': ' + target : ''}`;
      }
    }
    if (errorsEl) {
      const totalErr = (liveState.consoleErrorCount || 0) + (liveState.networkErrorCount || 0);
      errorsEl.hidden = totalErr <= 0;
      if (totalErr > 0) errorsEl.textContent = `오류 ${totalErr}`;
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
    if (rippleRaf) { cancelAnimationFrame(rippleRaf); rippleRaf = 0; }
    liveState = {
      agent: '', agentName: '', phase: 'idle', url: '', detail: '',
      point: null, pointAt: 0, imageUrl: '', image: null,
      width: 1280, height: 800, consoleErrorCount: 0, networkErrorCount: 0, trail: [],
    };
    renderLiveHud();
  }

  function handleAgentBrowserEvent(payload) {
    if (!payload || typeof payload !== 'object') return;
    const prevImgUrl = liveState.imageUrl;
    liveState.agent = payload.agent || liveState.agent;
    liveState.agentName = payload.agentName || liveState.agentName;
    liveState.phase = payload.phase || liveState.phase;
    if (payload.url) liveState.url = payload.url;
    if (payload.detail) liveState.detail = payload.detail;
    if (payload.width) liveState.width = payload.width;
    if (payload.height) liveState.height = payload.height;
    if (typeof payload.consoleErrorCount === 'number') liveState.consoleErrorCount = payload.consoleErrorCount;
    if (typeof payload.networkErrorCount === 'number') liveState.networkErrorCount = payload.networkErrorCount;

    if (payload.point) {
      liveState.point = payload.point;
      liveState.pointAt = Date.now();
    } else if (payload.phase === 'acting') {
      liveState.point = null;
    }

    if (payload.phase === 'frame' || (payload.phase === 'acting' && payload.detail)) {
      const verb = toolVerbs[payload.tool] || '브라우저';
      const summary = `${verb}${payload.detail ? ' · ' + payload.detail : ''}`;
      if (liveState.trail[0]?.summary !== summary) {
        liveState.trail.unshift({ agent: liveState.agent, agentName: liveState.agentName, summary });
        if (liveState.trail.length > 5) liveState.trail.pop();
      }
    }

    if (payload.imageUrl && payload.imageUrl !== prevImgUrl) {
      liveState.imageUrl = payload.imageUrl;
      const img = new Image();
      img.onload = () => {
        if (liveState.imageUrl !== payload.imageUrl) return;
        liveState.image = img;
        drawLiveCanvas();
      };
      img.src = payload.imageUrl;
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
