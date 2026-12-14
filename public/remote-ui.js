// 리모트 접속 설정, QR 기기 페어링, 신뢰된 기기 목록 및 맥 잠자기 방지 UI 컨트롤러입니다.
import { authUrl } from './api-client.js';

const providerNames = {
  cloudflared: 'Cloudflare Tunnel (추천 · 바로 QR)',
  tailscale: 'Tailscale (VPN)',
  ngrok: 'ngrok',
  custom: '직접 입력 (HTTPS 프록시)',
};

// A temporary whole-app session can be ended without revoking the paired
// device. Do not initialize tunnel, device or permission handlers in this tab.
function createStudioController({ $, node, button, openModal, togglePanel, statusText, api }) {
  const dialog = $('remote-dialog');
  const client = $('remote-client-section');
  const trigger = $('open-remote');
  const error = node('p', 'form-error');
  error.setAttribute('role', 'alert');
  $('remote-local-section').hidden = true;
  $('remote-pair-section').hidden = true;
  $('remote-devices-title').closest('section').hidden = true;
  client.hidden = false;
  statusText($('remote-title'), '원격 세션');
  statusText($('remote-title').nextElementSibling, '전체 화면은 승인 후 30분 동안 사용할 수 있습니다.');
  statusText($('remote-client-device-exp'), '세션을 종료하면 기기 화면으로 돌아갑니다. 기기 연결은 유지됩니다.');
  trigger.title = '원격 세션 확인 및 종료';
  trigger.setAttribute('aria-label', trigger.title);
  const close = button('secondary', '원격 세션 종료', async () => {
    if (close.disabled) return;
    close.disabled = true;
    statusText(error, '');
    try {
      await api('/api/studio/close', {});
      location.replace('/');
    } catch (failure) {
      statusText(error, failure.message || '세션을 종료하지 못했습니다. 다시 시도하세요.');
      close.disabled = false;
    }
  });
  client.append(close, error);
  const refresh = $('refresh-remote');
  async function refreshRemote() {
    if (refresh.disabled || close.disabled) return;
    refresh.disabled = true;
    statusText(error, '');
    try {
      const state = await api('/api/remote/status');
      if (!state.isRemoteClient || !state.enabled) {
        location.replace('/');
        return;
      }
      const name = state.device?.name || '이 기기';
      statusText($('remote-client-device-name'), name);
      statusText($('remote-status-badge'), '원격 접속 중');
      statusText($('remote-client-pill'), '원격 · ' + name);
      $('remote-client-pill').hidden = false;
    } catch (failure) {
      statusText(error, failure.message || '연결 상태를 확인하지 못했습니다.');
    } finally {
      refresh.disabled = false;
    }
  }
  function showRemote() {
    openModal(dialog);
    togglePanel(null);
    return refreshRemote();
  }
  trigger.addEventListener('click', showRemote);
  refresh.addEventListener('click', refreshRemote);
  dialog.addEventListener('close', () => (trigger.getClientRects().length ? trigger : $('toggle-rooms')).focus());
  return { refreshRemote, showRemote, isRemoteClient: () => true };
}

export function createRemoteController(options) {
  if (options.studioPage) return createStudioController(options);
  const { $, node, button, openModal, togglePanel, statusText, api, runDate, copyText, getRoom } = options;
  const native = window.quorumNativeClassic === true;
  let state = null;
  let busy = false;
  let opener = null;
  let currentPair = null;
  let pendingClearToken = false;
  let qrBlob = '';
  let expiryTimer;
  let restoreToggle;
  let allowQuestions;
  let clearCodes;
  let pendingInfo;
  let pairTimer;

  if (native) {
    $('remote-provider').value = 'tailscale';
    statusText($('remote-custom-proxy-note'), '프록시 대상을 http://127.0.0.1:4388로 설정하세요. 원래 Host 헤더를 유지하고 X-Forwarded-Proto에 https를 지정하세요.');
    statusText($('remote-cf-named-details').querySelector('code'), 'http://127.0.0.1:4388');
    statusText($('remote-cf-clear-token'), '저장된 토큰 삭제');
    $('remote-cf-named-details').append(node('p', 'field-hint', '고정 주소와 토큰은 이 Mac의 프로젝트 전용 설정 파일에 저장됩니다. 연결을 끈 후 토큰을 삭제할 수 있습니다.'));
    const askLabel = node('label', 'remote-sleep-toggle');
    allowQuestions = node('input');
    allowQuestions.type = 'checkbox';
    allowQuestions.autocomplete = 'off';
    askLabel.append(allowQuestions, node('span', '', '이 기기에서 에이전트에게 질문 허용'));
    $('remote-sleep-status').after(askLabel);
    askLabel.after(node('p', 'field-hint', '질문을 허용하면 이 Mac의 기본 계정으로 프로젝트 내용을 조회하고 사용량을 소모할 수 있습니다.'));
    pendingInfo = node('p', 'field-hint');
    clearCodes = button('quiet-button', '미사용 코드 모두 폐기', revokeCodes);
    $('remote-qr-box').after(pendingInfo, clearCodes);
    const restoreLabel = node('label', 'remote-sleep-toggle');
    restoreToggle = node('input');
    restoreToggle.type = 'checkbox';
    restoreToggle.autocomplete = 'off';
    restoreLabel.append(restoreToggle, node('span', '', '앱 재시작 시 터널 자동 연결'));
    $('remote-sleep-status').after(restoreLabel);
    restoreLabel.after(node('p', 'field-hint', '같은 주소로 다시 연결하면 등록된 기기 권한도 유지됩니다. 임시 주소가 바뀌면 새 코드가 필요합니다. 리모트를 끄면 자동 연결도 해제됩니다.'));
    statusText($('remote-title').nextElementSibling, '선택한 세션의 대화와 첨부 파일을 공유합니다. 승인한 예약은 공유 중에도 실행될 수 있습니다.');
    statusText($('remote-qr-box').querySelector('.remote-qr-guide'), '개인 기기에서 QR 코드를 스캔해 연결하세요. 기기 등록은 180일간 유지되며 접속 시 하루에 한 번 갱신됩니다.');
  }

  function confirmRoom(provider) {
    const room = getRoom?.();
    if (!room || room.demo) {
      statusText($('remote-error'), '공유할 세션을 먼저 여세요. 예시 세션은 공유할 수 없습니다.');
      return null;
    }
    const publicLink = provider !== 'tailscale';
    const scope = publicLink
      ? '기기 연결 화면이 인터넷에 공개됩니다. 터널 제공자가 연결 내용을 볼 수 있습니다.'
      : '같은 Tailscale 네트워크의 기기에서 연결할 수 있습니다.';
    const ask = allowQuestions.checked;
    const permission = ask ? '열람 및 질문을 허용할까요? 이 Mac의 기본 계정 사용량이 소모됩니다.' : '열람만 허용할까요?';
    const restore = !state?.enabled && state?.devices?.length ? '\n같은 주소에 등록된 기존 기기도 다시 접속할 수 있습니다.' : '';
    if (!window.confirm(scope + restore + '\n\n‘' + room.name + '’의 대화와 첨부 파일을 한 기기에 공유합니다. ' + permission)) return null;
    return { roomId: room.id, confirmed: true, publicConfirmed: publicLink, ask, label: $('remote-device-label').value.trim() };
  }

  function forgetPair() {
    clearTimeout(expiryTimer);
    if (qrBlob) URL.revokeObjectURL(qrBlob);
    qrBlob = '';
    currentPair = null;
  }

  async function makePair(data) {
    const pair = await api('/api/remote/pair-code', data);
    if (!native) return pair;
    forgetPair();
    state.pairId = pair.pairId;
    state.pending = pair.pending;
    $('remote-device-label').value = '';
    allowQuestions.checked = false;
    try {
      const { renderQrSvg } = await import('/qr-svg.js');
      const svg = renderQrSvg(pair.pairUrl);
      qrBlob = URL.createObjectURL(new Blob([svg], { type: 'image/svg+xml' }));
    } catch {
      statusText($('remote-error'), 'QR을 표시하지 못했습니다. 아래 링크를 복사해 내 기기에서 여세요.');
    }
    expiryTimer = setTimeout(() => { forgetPair(); renderQrBox(); }, Math.max(0, Date.parse(pair.expiresAt) - Date.now()));
    return { ...pair, qrUrl: qrBlob };
  }

  function setBusy(next) {
    busy = next;
    for (const id of [
      'refresh-remote', 'remote-toggle-btn', 'remote-prevent-sleep',
      'remote-create-qr', 'remote-revoke-all', 'remote-provider', 'remote-cf-clear-token',
    ]) {
      const el = $(id);
      if (el) el.disabled = next;
    }
    if (native) {
      const active = Boolean(state?.enabled || state?.autoRestore);
      $('remote-provider').disabled = next || active;
      restoreToggle.disabled = next || active;
      allowQuestions.disabled = clearCodes.disabled = next;
      for (const id of ['remote-custom-url', 'remote-cf-url', 'remote-cf-token', 'remote-cf-clear-token']) $(id).disabled = next || active;
    }
  }

  function updateProviderHint() {
    const provider = $('remote-provider')?.value || 'cloudflared';
    const customWrap = $('remote-custom-url-wrap');
    if (customWrap) {
      customWrap.hidden = provider !== 'custom' && provider !== 'ngrok';
      const customLabel = $('remote-custom-url-label');
      const customInput = $('remote-custom-url');
      if (provider === 'ngrok') {
        statusText(customLabel, 'ngrok 고정 도메인 (선택)');
        if (customInput) customInput.placeholder = '예: https://my-quorum.ngrok-free.app (비우면 임시 주소)';
      } else {
        statusText(customLabel, '외부 HTTPS 주소');
        if (customInput) customInput.placeholder = '예: https://quorum.example.com';
      }
      const proxyNote = $('remote-custom-proxy-note');
      if (proxyNote) proxyNote.hidden = provider !== 'custom';
      const proxyCheck = $('remote-custom-proxy-check');
      if (proxyCheck) {
        proxyCheck.hidden = !(provider === 'custom' && state?.enabled && state?.provider === 'custom' && state?.proxyCheck === 'unreachable');
      }
    }
    const cfNamed = $('remote-cf-named-details');
    if (cfNamed) {
      if (native && provider === 'cloudflared' && state?.hasCloudflaredToken) cfNamed.open = true;
      cfNamed.hidden = provider !== 'cloudflared';
    }
    const info = state?.providers?.[provider];
    const hint = $('remote-provider-hint');
    if (hint) {
      statusText(hint, native ? provider === 'tailscale'
        ? '이 Mac과 기기를 같은 Tailscale 네트워크에 연결하세요.'
        : '기기 연결 화면이 인터넷에 공개됩니다. 새 기기를 등록하려면 일회용 코드가 필요합니다.' : info?.hint || '');
    }
  }

  function renderQrBox() {
    const box = $('remote-qr-box');
    const img = $('remote-qr-img');
    const urlText = $('remote-pair-url');
    const expText = $('remote-qr-expiry');
    if (!box || !img) return;
    if (native) {
      const count = state?.pending?.length || 0;
      clearCodes.hidden = pendingInfo.hidden = !count;
      statusText(pendingInfo, count ? '미사용 코드 ' + count + '개 · 최대 20개까지 발급할 수 있으며 10분 후 만료됩니다.' : '');
    }
    if (!state?.enabled || !currentPair) {
      box.hidden = true;
      img.removeAttribute('src');
      statusText(urlText, '');
      statusText(expText, '');
      return;
    }
    box.hidden = false;
    if (currentPair.qrUrl) img.src = authUrl(currentPair.qrUrl);
    else img.removeAttribute('src');
    statusText(urlText, native ? currentPair.code.match(/.{1,4}/gu).join('-') : currentPair.pairUrl || '');
    statusText(expText, currentPair.expiresAt ? `${runDate(currentPair.expiresAt)}까지 1회 유효` : '');
  }

  function render() {
    const badge = $('remote-sidebar-badge');
    const clientPill = $('remote-client-pill');
    const isRemote = Boolean(state?.isRemoteClient);

    if (clientPill) {
      clientPill.hidden = !isRemote;
      statusText(clientPill, isRemote ? `원격 · ${state?.device?.name || '연결됨'}` : '');
    }
    if (badge) {
      const active = Boolean(state?.enabled);
      badge.hidden = !active;
      badge.className = 'sidebar-badge ' + (isRemote ? 'is-remote-client' : 'is-remote-on');
      statusText(badge, isRemote ? '원격' : active ? 'ON' : '');
    }
    const trigger = $('open-remote');
    if (trigger) {
      const label = isRemote ? '리모트 접속 · 원격 연결됨' : state?.enabled ? '리모트 접속 · 켜짐' : '리모트 접속';
      trigger.title = label;
      trigger.setAttribute('aria-label', label);
    }

    const localSection = $('remote-local-section');
    const clientSection = $('remote-client-section');
    if (localSection) localSection.hidden = isRemote;
    if (clientSection) clientSection.hidden = !isRemote;

    const statusBadge = $('remote-status-badge');
    if (statusBadge) {
      const enabled = Boolean(state?.enabled);
      statusBadge.className = 'tag storage-health ' + (enabled ? 'is-ok' : 'is-unknown');
      statusText(statusBadge, isRemote ? '원격 접속 중' : enabled ? '실행 중' : native && state?.autoRestore ? '자동 연결 대기' : '꺼짐');
    }

    if (isRemote) {
      statusText($('remote-client-device-name'), state?.device?.name || '이 기기');
      statusText($('remote-client-device-exp'), state?.device?.expiresAt ? `자동 연장 기한: ${runDate(state.device.expiresAt)}` : '앱 재실행 시 자동 유지됩니다.');
      return;
    }

    const providerSelect = $('remote-provider');
    if (providerSelect && state?.provider && (!busy || native)) {
      providerSelect.value = state.provider;
      for (const opt of providerSelect.options) {
        const pInfo = state.providers?.[opt.value];
        if (native) {
          const label = { cloudflared: 'Cloudflare · 인터넷 공개', tailscale: 'Tailscale · 비공개', ngrok: 'ngrok · 인터넷 공개', custom: '직접 입력 · HTTPS 프록시' };
          opt.textContent = label[opt.value] + (pInfo?.installed || state.enabled ? '' : ' · 미설치');
          continue;
        }
        const base = providerNames[opt.value] || opt.value;
        if (opt.value === 'tailscale') {
          opt.textContent = pInfo?.running && pInfo?.dnsName
            ? `${base} · 준비됨`
            : pInfo?.installed ? `${base} · 앱 연결 필요` : `${base} · 미설치`;
        } else if (opt.value === 'ngrok' || opt.value === 'cloudflared') {
          opt.textContent = pInfo?.installed ? `${base} · 설치됨` : `${base} · 미설치`;
        } else {
          opt.textContent = base;
        }
      }
    }

    const customInput = $('remote-custom-url');
    if (customInput && !customInput.matches(':focus') && typeof state?.customUrl === 'string' && !customInput.value && state.customUrl && state?.provider !== 'cloudflared') {
      customInput.value = state.customUrl;
    }
    const cfUrlInput = $('remote-cf-url');
    const cloudflareUrl = native ? state?.cloudflareUrl : state?.customUrl;
    if (cfUrlInput && !cfUrlInput.matches(':focus') && !cfUrlInput.value && cloudflareUrl && !pendingClearToken) {
      cfUrlInput.value = cloudflareUrl;
    }
    const hasSavedToken = Boolean(state?.hasCloudflaredToken && !pendingClearToken);
    const cfTokenRow = $('remote-cf-token-row');
    if (cfTokenRow) cfTokenRow.hidden = !hasSavedToken;
    const cfNamed = $('remote-cf-named-details');
    if (cfNamed && hasSavedToken && state?.provider === 'cloudflared') {
      cfNamed.open = true;
    }
    updateProviderHint();

    const enabled = Boolean(state?.enabled);
    const pending = native && state?.autoRestore && !enabled;
    if (native) {
      restoreToggle.checked = Boolean(state?.autoRestore);
      restoreToggle.disabled = Boolean(busy || enabled || pending);
    }
    const toggleBtn = $('remote-toggle-btn');
    if (toggleBtn) {
      toggleBtn.className = enabled ? 'secondary' : 'primary';
      statusText(toggleBtn, enabled ? '리모트 끄기' : pending ? '자동 연결 취소' : '리모트 켜기');
    }
    const sleepToggle = $('remote-prevent-sleep');
    if (sleepToggle) {
      sleepToggle.checked = Boolean(state?.preventSleep);
      if (native) sleepToggle.closest('label').hidden = !state?.sleepSupported;
    }
    statusText(
      $('remote-sleep-status'),
      !enabled
        ? '리모트가 켜져 있을 때만 동작합니다.'
        : state?.sleepActive
          ? '켜짐 · 맥이 유휴 잠자기에 들어가지 않습니다.'
          : state?.preventSleep ? '대기 중' : '꺼짐 · 맥이 잠들면 원격 연결이 끊깁니다.',
    );

    const urlRow = $('remote-url-row');
    if (urlRow) urlRow.hidden = !enabled || !state?.publicUrl;
    statusText($('remote-public-url'), state?.publicUrl || '');

    const pairSection = $('remote-pair-section');
    if (pairSection) pairSection.hidden = !enabled;
    if (!enabled || (native && currentPair && !state.pending?.some(p => p.id === currentPair.pairId))) forgetPair();
    renderQrBox();

    const errEl = $('remote-error');
    if (state?.sleepError) statusText(errEl, '연결은 켜졌지만 잠자기를 막지 못했습니다. 잠자기 방지 설정을 다시 켜세요.');
    if (state?.tunnelError && errEl && !errEl.textContent) {
      statusText(errEl, state.tunnelError);
    }

    const devices = Array.isArray(state?.devices) ? state.devices : [];
    statusText($('remote-device-count'), String(devices.length));
    const revokeAllBtn = $('remote-revoke-all');
    if (revokeAllBtn) revokeAllBtn.hidden = devices.length === 0;
    const emptyEl = $('remote-devices-empty');
    if (emptyEl) emptyEl.hidden = devices.length > 0;

    const listEl = $('remote-devices-list');
    if (listEl) {
      listEl.replaceChildren(...devices.map(dev => {
        const li = node('li', 'storage-backup-item remote-device-item');
        const meta = node('div', 'remote-device-meta');
        meta.append(
          node('strong', '', dev.name || '등록된 기기'),
          node('span', 'storage-backup-meta', native ? `${dev.roomName || '세션'} · ${dev.ask ? '질문 가능' : '열람 전용'} · ${dev.host} · ${runDate(dev.expiresAt)}까지` : `최근 접속 ${runDate(dev.lastSeenAt || dev.createdAt)}`),
        );
        const revokeBtn = button('quiet-button', '연결 해제', () => revokeDevice(dev.id));
        li.append(meta, revokeBtn);
        return li;
      }));
    }
  }

  async function refreshRemote(refresh = false) {
    if (busy) return;
    setBusy(true);
    statusText($('remote-error'), '');
    try {
      const room = native && getRoom?.();
      const params = new URLSearchParams();
      if (refresh) params.set('refresh', 'yes');
      if (room && !room.demo) params.set('roomId', room.id);
      state = await api('/api/remote/status' + (params.size ? '?' + params : ''));
      render();
    } catch (error) {
      statusText($('remote-error'), error.message || '리모트 상태를 불러오지 못했습니다.');
    } finally {
      setBusy(false);
    }
  }

  async function toggleRemote() {
    if (busy || state?.isRemoteClient) return;
    const turningOn = !state?.enabled && !(native && state?.autoRestore);
    const provider = $('remote-provider')?.value || 'cloudflared';
    if (native && turningOn && provider !== 'cloudflared' && !state?.providers?.[provider]?.installed) {
      statusText($('remote-error'), '선택한 연결 프로그램을 설치한 뒤 새로고침하세요.');
      return;
    }
    const grant = native && turningOn ? confirmRoom(provider) : {};
    if (!grant) return;
    if (native && turningOn && restoreToggle.checked) {
      const scope = provider === 'tailscale' ? 'Tailscale 네트워크에' : '인터넷에';
      const when = provider === 'cloudflared' ? '앱을 재시작하거나 연결이 끊기면' : '앱을 재시작하면';
      if (!window.confirm(when + ' ' + scope + ' 기기 연결 화면을 다시 열까요? 같은 주소를 사용하는 등록 기기도 다시 접속할 수 있습니다. 미사용 코드는 폐기됩니다.')) return;
      grant.autoRestore = true;
      grant.restoreConfirmed = true;
    }
    const installingCf = turningOn && provider === 'cloudflared' && !state?.providers?.cloudflared?.installed;
    if (native && installingCf) {
      if (!window.confirm('이 Mac에 Homebrew로 cloudflared를 설치한 뒤 인터넷 연결을 시작할까요? 설치에는 인터넷이 필요하며 터널을 꺼도 프로그램은 남습니다.')) return;
      grant.installCloudflared = true;
    }
    setBusy(true);
    statusText(
      $('remote-status'),
      !turningOn
        ? '리모트를 끄는 중입니다…'
        : native
          ? installingCf ? 'Homebrew로 cloudflared를 설치하고 있습니다…' : '원격 연결을 준비하고 있습니다…'
          : installingCf
          ? 'cloudflared 자동 설치 및 외부 접속(DNS) 확인 중입니다… (최초 1회 약 15~25초)'
          : provider === 'cloudflared'
            ? 'Cloudflare 터널 연결 및 외부 접속(DNS) 확인 중입니다… (약 5~15초)'
            : '리모트 터널을 연결하는 중입니다…',
    );
    statusText($('remote-error'), '');
    try {
      if (turningOn) {
        const customUrl = provider === 'cloudflared'
          ? ($('remote-cf-url')?.value?.trim() || '')
          : provider === 'tailscale' ? '' : ($('remote-custom-url')?.value?.trim() || '');
        const tunnelToken = provider === 'cloudflared' ? ($('remote-cf-token')?.value?.trim() || '') : '';
        const preventSleep = Boolean($('remote-prevent-sleep')?.checked);
        if (native && provider === 'custom' && !customUrl) throw Error('프록시에 연결된 HTTPS 주소를 입력하세요.');
        if (native && provider === 'cloudflared' && !pendingClearToken && Boolean(customUrl) !== Boolean(tunnelToken || state?.hasCloudflaredToken)) {
          throw Error('고정 터널을 사용하려면 HTTPS 주소와 토큰을 모두 입력하세요.');
        }
        const start = {
          provider,
          customUrl,
          ...(tunnelToken ? { tunnelToken } : {}),
          ...(pendingClearToken ? { clearTunnelToken: true } : {}),
          preventSleep,
          ...grant,
        };
        try {
          state = await api('/api/remote/enable', start);
        } catch (error) {
          const dialog = $('remote-dialog');
          if (!native || provider !== 'cloudflared' || error.status !== 429 || !dialog.open) throw error;
          statusText($('remote-status'), 'Cloudflare에서 연결 요청을 제한했습니다(429). 30초 후 한 번 더 시도합니다. 창을 닫으면 취소됩니다.');
          const retry = await new Promise(resolve => {
            const cancel = () => { clearTimeout(timer); resolve(false); };
            const timer = setTimeout(() => {
              dialog.removeEventListener('close', cancel);
              resolve(true);
            }, 30000);
            dialog.addEventListener('close', cancel, { once: true });
          });
          if (!retry || !dialog.open || getRoom?.()?.id !== grant.roomId) {
            statusText($('remote-status'), '연결 재시도를 취소했습니다.');
            return;
          }
          statusText($('remote-status'), 'Cloudflare에 다시 연결하고 있습니다…');
          delete start.installCloudflared;
          state = await api('/api/remote/enable', start);
        }
        pendingClearToken = false;
        if ($('remote-cf-token')) $('remote-cf-token').value = '';
        if (native) render();
        currentPair = await makePair(grant);
        statusText($('remote-status'), '리모트가 켜졌습니다. 아래 QR 코드를 폰으로 스캔하세요.');
      } else {
        state = await api('/api/remote/disable', native ? { roomId: getRoom?.()?.id } : {});
        forgetPair();
        statusText($('remote-status'), native ? '리모트를 껐습니다. 등록된 기기는 목록에서 해제할 수 있습니다.' : '리모트를 껐습니다.');
      }
      render();
    } catch (error) {
      statusText($('remote-status'), '');
      statusText($('remote-error'), error.message || '리모트 설정을 변경하지 못했습니다.');
    } finally {
      setBusy(false);
    }
  }

  async function revokeCodes() {
    if (busy || !state?.enabled || !window.confirm('아직 사용하지 않은 모든 연결 코드를 폐기할까요?')) return;
    setBusy(true);
    try {
      state = await api('/api/remote/codes/revoke', { confirmed: true });
      forgetPair();
      render();
      statusText($('remote-status'), '미사용 코드를 폐기했습니다.');
    } catch (error) {
      statusText($('remote-error'), error.message);
    } finally { setBusy(false); }
  }

  async function clearCloudflaredToken() {
    if (busy || state?.isRemoteClient) return;
    if (native) {
      if (state?.enabled || state?.autoRestore || !window.confirm('이 프로젝트에 저장된 Cloudflare 토큰을 삭제할까요?')) return;
      setBusy(true);
      try {
        state = await api('/api/remote/clear-token', { confirmed: true, roomId: getRoom?.()?.id });
        $('remote-cf-token').value = $('remote-cf-url').value = '';
        render();
        $('remote-provider').value = 'cloudflared';
        updateProviderHint();
        statusText($('remote-status'), '이 프로젝트에 저장된 토큰을 삭제했습니다.');
      } catch (error) {
        statusText($('remote-error'), error.message);
      } finally { setBusy(false); }
      return;
    }
    if ($('remote-cf-token')) $('remote-cf-token').value = '';
    if ($('remote-cf-url')) $('remote-cf-url').value = '';
    if (state?.enabled && state?.provider === 'cloudflared') {
      setBusy(true);
      statusText($('remote-status'), '임시 빠른 터널로 전환하는 중입니다…');
      statusText($('remote-error'), '');
      try {
        state = await api('/api/remote/enable', {
          provider: 'cloudflared',
          clearTunnelToken: true,
          preventSleep: Boolean($('remote-prevent-sleep')?.checked),
        });
        currentPair = await api('/api/remote/pair-code', {});
        pendingClearToken = false;
        statusText($('remote-status'), '고정 토큰을 지우고 임시 주소로 연결했습니다.');
        render();
      } catch (error) {
        statusText($('remote-status'), '');
        statusText($('remote-error'), error.message || '임시 터널 전환에 실패했습니다.');
      } finally {
        setBusy(false);
      }
      return;
    }
    pendingClearToken = true;
    if ($('remote-cf-token-row')) $('remote-cf-token-row').hidden = true;
    statusText($('remote-status'), '저장된 토큰을 지웠습니다. "리모트 켜기"를 누르면 임시 주소로 연결됩니다.');
  }

  async function createQrCode() {
    if (busy || !state?.enabled || state?.isRemoteClient) return;
    const grant = native ? confirmRoom(state.provider) : {};
    if (!grant) return;
    setBusy(true);
    statusText($('remote-error'), '');
    try {
      const label = $('remote-device-label')?.value?.trim() || '';
      currentPair = await makePair(native ? grant : { label });
      renderQrBox();
      statusText($('remote-status'), '새 1회용 QR 코드를 만들었습니다.');
    } catch (error) {
      statusText($('remote-error'), error.message || 'QR 코드를 생성하지 못했습니다.');
    } finally {
      setBusy(false);
    }
  }

  async function toggleSleep(checked) {
    if (busy || state?.isRemoteClient) return;
    if (!state?.enabled) {
      if (state) state.preventSleep = checked;
      render();
      return;
    }
    setBusy(true);
    statusText($('remote-error'), '');
    try {
      state = await api('/api/remote/sleep', { preventSleep: checked });
      render();
    } catch (error) {
      statusText($('remote-error'), error.message || '잠자기 방지 설정을 바꾸지 못했습니다.');
    } finally {
      setBusy(false);
    }
  }

  async function revokeDevice(id) {
    if (busy || state?.isRemoteClient) return;
    setBusy(true);
    statusText($('remote-error'), '');
    try {
      state = await api('/api/remote/devices/revoke', { id });
      statusText($('remote-status'), '기기 연결을 해제했습니다.');
      render();
    } catch (error) {
      statusText($('remote-error'), error.message || '기기 연결을 해제하지 못했습니다.');
    } finally {
      setBusy(false);
    }
  }

  async function revokeAll() {
    if (busy || state?.isRemoteClient) return;
    if (!window.confirm('등록된 모든 원격 기기의 연결을 해제할까요?')) return;
    setBusy(true);
    statusText($('remote-error'), '');
    try {
      state = await api('/api/remote/devices/revoke', { all: true });
      statusText($('remote-status'), '모든 원격 기기를 해제했습니다.');
      render();
    } catch (error) {
      statusText($('remote-error'), error.message || '기기 목록을 초기화하지 못했습니다.');
    } finally {
      setBusy(false);
    }
  }

  function showRemote(event) {
    opener = event?.currentTarget || $('open-remote');
    statusText($('remote-status'), '');
    statusText($('remote-error'), '');
    if (native) {
      allowQuestions.checked = false;
      $('remote-cf-token').value = $('remote-cf-url').value = $('remote-custom-url').value = $('remote-device-label').value = '';
      clearInterval(pairTimer);
      pairTimer = setInterval(() => {
        if (currentPair && !document.hidden && $('remote-dialog').open) void refreshRemote();
      }, 5000);
    }
    openModal($('remote-dialog'));
    togglePanel(null);
    refreshRemote(true);
  }

  $('open-remote')?.addEventListener('click', showRemote);
  $('refresh-remote')?.addEventListener('click', () => refreshRemote(true));
  $('remote-toggle-btn')?.addEventListener('click', toggleRemote);
  $('remote-create-qr')?.addEventListener('click', createQrCode);
  $('remote-revoke-all')?.addEventListener('click', revokeAll);
  $('remote-provider')?.addEventListener('change', updateProviderHint);
  $('remote-cf-clear-token')?.addEventListener('click', clearCloudflaredToken);
  $('remote-prevent-sleep')?.addEventListener('change', event => toggleSleep(Boolean(event.currentTarget.checked)));
  $('remote-copy-url')?.addEventListener('click', async () => {
    if (!state?.publicUrl) return;
    if (await copyText(state.publicUrl)) statusText($('remote-status'), '리모트 주소를 복사했습니다.');
  });
  $('remote-copy-pair-url')?.addEventListener('click', async () => {
    if (!currentPair?.pairUrl) return;
    if (await copyText(currentPair.pairUrl)) statusText($('remote-status'), '페어링 링크를 복사했습니다.');
  });
  $('remote-dialog')?.addEventListener('close', () => {
    if (native) {
      clearInterval(pairTimer);
      $('remote-cf-token').value = '';
      forgetPair();
      renderQrBox();
    }
    const target = opener?.getClientRects().length ? opener : $('toggle-rooms');
    target?.focus();
  });

  return {
    refreshRemote,
    showRemote,
    isRemoteClient: () => Boolean(state?.isRemoteClient),
  };
}
