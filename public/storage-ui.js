// 데이터 저장 상태 배너·백업 다이얼로그 컨트롤러입니다.
import { authUrl } from './api-client.js';
import { renderDiagnosticsSummary } from './diagnostics-ui.js';
import { createRunMetricsController } from './metrics-ui.js';

export function storageWarnings(state) {
  const warnings = [];
  if (state.saveError) warnings.push({ title: '저장 실패', detail: state.saveError, error: true });
  else if (state.health === 'error') warnings.push({ title: '저장 실패', detail: '현재 저장 상태를 확인하세요.', error: true });
  if (state.recoveredAt) warnings.push({
    title: '백업에서 복구됨',
    detail: state.recoveredBackupAt ? state.runDate(state.recoveredBackupAt) + '에 만든 백업을 복구했습니다.' : '정상 백업을 열었습니다.',
  });
  if (state.backupError) warnings.push({ title: '백업 생성 실패', detail: state.backupError, error: true });
  return warnings;
}

export function createStorageController({ $, node, openModal, togglePanel, statusText, api, runDate, quantity }) {
  let storageState;
  let storageBusy = false;
  let storageOpener;
  const runMetrics = createRunMetricsController({ container: $('run-metrics'), api, node });
  // 같은 창 안에서 "데이터 백업"과 "실행 결과" 화면을 바꿉니다. 제목·설명도 화면에 맞춥니다.
  const storageHint = $('storage-title').nextElementSibling;
  const storageCopy = { title: $('storage-title').textContent, hint: storageHint?.textContent || '' };
  let storageView = 'storage';

  function setStorageView(view) {
    storageView = view === 'metrics' ? 'metrics' : 'storage';
    const metrics = storageView === 'metrics';
    $('storage-dialog').querySelector('.storage-content').hidden = metrics;
    $('run-metrics-view').hidden = !metrics;
    statusText($('storage-title'), metrics ? '실행 결과' : storageCopy.title);
    if (storageHint) statusText(storageHint, metrics ? '맡긴 실행을 얼마나 끝냈는지, 끝내지 못한 이유는 무엇인지 봅니다.' : storageCopy.hint);
    for (const tab of $('storage-dialog').querySelectorAll('[data-hub-target]')) {
      if (tab.dataset.hubTarget === storageView) tab.setAttribute('aria-current', 'page');
      else tab.removeAttribute('aria-current');
    }
  }

  function storageSize(bytes) {
    if (bytes >= 1024 * 1024) return quantity.format(bytes / (1024 * 1024)) + ' MiB';
    return quantity.format(bytes / 1024) + ' KiB';
  }

  function setStorageState(state) {
    storageState = state;
    const warnings = storageWarnings({ ...state, runDate });
    const warning = warnings[0];
    const banner = $('storage-banner');
    banner.hidden = !warning;
    banner.classList.toggle('is-error', Boolean(warning?.error));
    const badge = $('storage-sidebar-badge');
    badge.hidden = !warning;
    badge.classList.toggle('is-error', Boolean(warning?.error));
    badge.classList.toggle('is-recovered', Boolean(warning && !warning.error));
    statusText(badge, warning ? '!' : '');
    const trigger = $('open-storage');
    if (trigger) {
      const label = warning ? '데이터 백업 · 확인 필요' : '데이터 백업';
      trigger.title = label;
      trigger.setAttribute('aria-label', label);
    }
    statusText($('storage-banner-title'), warning?.title || '');
    statusText($('storage-banner-detail'), warning?.detail || '');

    const alerts = $('storage-alerts');
    alerts.hidden = !warnings.length;
    alerts.replaceChildren(...warnings.map(item => {
      const alert = node('div', 'storage-alert' + (item.error ? ' is-error' : ''));
      alert.append(node('strong', '', item.title), node('p', '', item.detail));
      return alert;
    }));
    const health = $('storage-health');
    const labels = { ok: '정상', recovered: '복구됨', error: '저장 실패' };
    statusText(health, labels[state.health] || '확인 필요');
    health.className = 'tag storage-health is-' + (Object.hasOwn(labels, state.health) ? state.health : 'unknown');
    const backups = state.backups || [];
    $('storage-meta').replaceChildren(...[
      ['마지막 저장', runDate(state.lastSavedAt) || '기록 없음'],
      ['마지막 백업', runDate(backups[0]?.createdAt) || '기록 없음'],
    ].map(([label, value]) => {
      const field = node('div');
      field.append(node('dt', '', label), node('dd', '', value));
      return field;
    }));
    statusText($('storage-backup-count'), String(backups.length));
    $('storage-backups-empty').hidden = backups.length > 0;
    $('storage-backups').replaceChildren(...backups.map(backup => {
      const item = node('li', 'storage-backup-item');
      const link = node('a', 'message-task', '내려받기');
      link.href = authUrl('/api/storage/backups/' + encodeURIComponent(backup.name));
      link.download = backup.name;
      link.setAttribute('aria-label', runDate(backup.createdAt) + ' 백업 내려받기');
      item.append(node('strong', '', runDate(backup.createdAt)), node('span', 'storage-backup-meta', storageSize(backup.bytes)), link);
      return item;
    }));
  }

  async function refreshStorage(create = false) {
    if (storageBusy) return;
    storageBusy = true;
    $('refresh-storage').disabled = $('create-backup').disabled = true;
    statusText($('storage-status'), create ? '백업을 만드는 중입니다…' : '');
    statusText($('storage-error'), '');
    if (!create && storageView === 'metrics' && $('storage-dialog').open) runMetrics.refresh();
    try {
      const previous = storageState?.backups?.[0]?.name;
      const diagContainer = $('runtime-diagnostics-meta');
      const diagBadge = $('runtime-diagnostics-status');
      const [state, diag] = await Promise.all([
        create ? api('/api/storage/backup', {}) : api('/api/storage'),
        diagContainer ? api('/api/diagnostics').catch(() => null) : Promise.resolve(null),
      ]);
      setStorageState(state);
      if (diagContainer) {
        renderDiagnosticsSummary({ container: diagContainer, badge: diagBadge, diag, node, statusText });
      }
      statusText($('storage-status'), create
        ? state.backups[0]?.name === previous ? '현재 저장본과 같은 백업이 있습니다.' : '백업을 만들었습니다.'
        : '');
    } catch (error) {
      statusText($('storage-status'), '');
      statusText($('storage-error'), error.message || '데이터 상태를 불러오지 못했습니다.');
    } finally {
      storageBusy = false;
      $('refresh-storage').disabled = $('create-backup').disabled = false;
    }
  }

  function showStorage(event, view = 'storage') {
    storageOpener = event?.currentTarget;
    setStorageView(view);
    openModal($('storage-dialog'));
    togglePanel(null);
    refreshStorage();
  }

  $('open-storage').onclick = showStorage;
  $('open-storage-banner').onclick = showStorage;
  $('refresh-storage').onclick = () => refreshStorage();
  // 설정 창들의 "실행 결과" 탭입니다. 다른 창에서 누르면 그 창을 닫고 이 창을 실행 결과 화면으로 엽니다.
  for (const tab of document.querySelectorAll('[data-hub-target="metrics"]')) {
    tab.addEventListener('click', event => {
      const current = tab.closest('dialog');
      if (current?.id === 'storage-dialog') {
        if (storageView === 'metrics') return;
        setStorageView('metrics');
        runMetrics.refresh();
        return;
      }
      current?.close();
      showStorage(event, 'metrics');
    });
  }
  $('storage-dialog').querySelector('[data-hub-target="storage"]')?.addEventListener('click', () => setStorageView('storage'));
  $('create-backup').onclick = () => refreshStorage(true);
  $('storage-dialog').addEventListener('close', () => {
    const opener = storageOpener?.getClientRects().length ? storageOpener : $('toggle-rooms');
    opener.focus();
  });

  return { setStorageState, refreshStorage, showStorage };
}
