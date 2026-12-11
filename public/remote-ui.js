// 리모트 접속 설정, QR 기기 페어링, 신뢰된 기기 목록 및 맥 잠자기 방지 UI 컨트롤러입니다.
import { authUrl } from './api-client.js';

const providerNames = {
  cloudflared: 'Cloudflare Tunnel (추천 · 바로 QR)',
  tailscale: 'Tailscale (VPN)',
  ngrok: 'ngrok',
  custom: '직접 입력 (HTTPS 프록시)',
};

export function createRemoteController({ $, node, button, openModal, togglePanel, statusText, api, runDate, copyText }) {
  let state = null;
  let busy = false;
  let opener = null;
  let currentPair = null;
  let pendingClearToken = false;

  function setBusy(next) {
    busy = next;
    for (const id of [
      'refresh-remote', 'remote-toggle-btn', 'remote-prevent-sleep',
      'remote-create-qr', 'remote-revoke-all', 'remote-provider', 'remote-cf-clear-token',
    ]) {
      const el = $(id);
      if (el) el.disabled = next;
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
      cfNamed.hidden = provider !== 'cloudflared';
    }
    const info = state?.providers?.[provider];
    const hint = $('remote-provider-hint');
    if (hint) {
      statusText(hint, info?.hint || '');
    }
  }

  function renderQrBox() {
    const box = $('remote-qr-box');
    const img = $('remote-qr-img');
    const urlText = $('remote-pair-url');
    const expText = $('remote-qr-expiry');
    if (!box || !img) return;
    if (!state?.enabled || !currentPair) {
      box.hidden = true;
      img.removeAttribute('src');
      statusText(urlText, '');
      statusText(expText, '');
      return;
    }
    box.hidden = false;
    img.src = authUrl(currentPair.qrUrl);
    statusText(urlText, currentPair.pairUrl || '');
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
      statusText(statusBadge, isRemote ? '원격 접속 중' : enabled ? '실행 중' : '꺼짐');
    }

    if (isRemote) {
      statusText($('remote-client-device-name'), state?.device?.name || '이 기기');
      statusText($('remote-client-device-exp'), state?.device?.expiresAt ? `자동 연장 기한: ${runDate(state.device.expiresAt)}` : '앱 재실행 시 자동 유지됩니다.');
      return;
    }

    const providerSelect = $('remote-provider');
    if (providerSelect && state?.provider && !busy) {
      providerSelect.value = state.provider;
      for (const opt of providerSelect.options) {
        const pInfo = state.providers?.[opt.value];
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
    if (cfUrlInput && !cfUrlInput.matches(':focus') && typeof state?.customUrl === 'string' && !cfUrlInput.value && state.customUrl && !pendingClearToken) {
      cfUrlInput.value = state.customUrl;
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
    const toggleBtn = $('remote-toggle-btn');
    if (toggleBtn) {
      toggleBtn.className = enabled ? 'secondary' : 'primary';
      statusText(toggleBtn, enabled ? '리모트 끄기' : '리모트 켜기');
    }
    const sleepToggle = $('remote-prevent-sleep');
    if (sleepToggle) {
      sleepToggle.checked = Boolean(state?.preventSleep);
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
    if (!enabled) currentPair = null;
    renderQrBox();

    const errEl = $('remote-error');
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
          node('span', 'storage-backup-meta', `최근 접속 ${runDate(dev.lastSeenAt || dev.createdAt)}`),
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
      state = await api('/api/remote/status' + (refresh ? '?refresh=yes' : ''));
      render();
    } catch (error) {
      statusText($('remote-error'), error.message || '리모트 상태를 불러오지 못했습니다.');
    } finally {
      setBusy(false);
    }
  }

  async function toggleRemote() {
    if (busy || state?.isRemoteClient) return;
    const turningOn = !state?.enabled;
    const provider = $('remote-provider')?.value || 'cloudflared';
    const installingCf = turningOn && provider === 'cloudflared' && !state?.providers?.cloudflared?.installed;
    setBusy(true);
    statusText(
      $('remote-status'),
      !turningOn
        ? '리모트를 끄는 중입니다…'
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
          : ($('remote-custom-url')?.value?.trim() || '');
        const tunnelToken = provider === 'cloudflared' ? ($('remote-cf-token')?.value?.trim() || '') : '';
        const preventSleep = Boolean($('remote-prevent-sleep')?.checked);
        state = await api('/api/remote/enable', {
          provider,
          customUrl,
          ...(tunnelToken ? { tunnelToken } : {}),
          ...(pendingClearToken ? { clearTunnelToken: true } : {}),
          preventSleep,
        });
        pendingClearToken = false;
        if ($('remote-cf-token')) $('remote-cf-token').value = '';
        currentPair = await api('/api/remote/pair-code', {});
        statusText($('remote-status'), '리모트가 켜졌습니다. 아래 QR 코드를 폰으로 스캔하세요.');
      } else {
        state = await api('/api/remote/disable', {});
        currentPair = null;
        statusText($('remote-status'), '리모트를 껐습니다.');
      }
      render();
    } catch (error) {
      statusText($('remote-status'), '');
      statusText($('remote-error'), error.message || '리모트 설정을 변경하지 못했습니다.');
    } finally {
      setBusy(false);
    }
  }

  async function clearCloudflaredToken() {
    if (busy || state?.isRemoteClient) return;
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
    setBusy(true);
    statusText($('remote-error'), '');
    try {
      const label = $('remote-device-label')?.value?.trim() || '';
      currentPair = await api('/api/remote/pair-code', { label });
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
    const target = opener?.getClientRects().length ? opener : $('toggle-rooms');
    target?.focus();
  });

  return {
    refreshRemote,
    showRemote,
    isRemoteClient: () => Boolean(state?.isRemoteClient),
  };
}
