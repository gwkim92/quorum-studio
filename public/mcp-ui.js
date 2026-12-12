// Quorum 공용 MCP 레지스트리(안티·클로·코덱 3사 통합 주입) UI 컨트롤러입니다.

const sourceNames = {
  antigravity: 'Antigravity',
  claude: 'Claude Code',
  codex: 'Codex',
  project: '프로젝트 .mcp.json',
};

function parsePairsText(text) {
  const map = {};
  for (const rawLine of String(text || '').split(/\r?\n/u)) {
    const line = rawLine.trim();
    if (!line || line.startsWith('#')) continue;
    const eq = line.indexOf('=');
    const colon = line.indexOf(':');
    const sep = eq > 0 ? eq : colon;
    if (sep <= 0) continue;
    const key = line.slice(0, sep).trim();
    const val = line.slice(sep + 1).trim();
    if (key) map[key] = val;
  }
  return map;
}

function formatPairsText(map) {
  if (!map || typeof map !== 'object') return '';
  return Object.entries(map).map(([k, v]) => `${k}=${v}`).join('\n');
}

export function createMcpController({ connectionLabel, $, node, button, openModal, togglePanel, statusText, api, getRoom }) {
  let servers = [];
  let presets = [];
  let discovered = [];
  let editingName = '';
  let busy = false;
  let opener = null;
  const checks = new Map();
  function renderCheck(meta, result) {
    const stages = { config: '설정', initialize: '서버 응답', tools: '도구 목록', addon: 'Blender 애드온', scene: '씬 조회' };
    const box = node('div', 'mcp-check');
    box.dataset.state = result.ok ? 'ok' : 'error';
    const parts = [result.ok ? '연결 확인' : stages[result.stage] || '검사 실패'];
    if (result.toolCount != null) parts.push('도구 ' + result.toolCount + '개');
    if (result.blenderVersion) parts.push('Blender ' + result.blenderVersion);
    if (result.blenderVersion && result.ok) parts.push('씬 조회 성공');
    if (result.editorTools != null) parts.push(result.editorTools ? 'Editor 도구 확인' : 'Editor 도구 없음');
    box.append(node('strong', '', parts.join(' · ')));
    if (result.message) box.append(node('span', '', result.message));
    const at = new Date(result.checkedAt).toLocaleTimeString('ko-KR');
    box.append(node('small', 'field-hint', [at, result.adapters?.length && '설정 지원 · ' + result.adapters.join(', ')].filter(Boolean).join(' · ')));
    meta.append(box);
  }

  async function probe(server) {
    if (busy) return;
    setBusy(true);
    statusText($('mcp-error'), '');
    statusText($('mcp-status'), server.name + ' 연결 확인 중…');
    renderServerList();
    renderPresets();
    try {
      const result = await api('/api/mcp/servers/' + encodeURIComponent(server.name) + '/probe', {});
      if (servers.includes(server)) checks.set(server.name, result);
      statusText($('mcp-status'), server.name + (result.ok ? ' 연결을 확인했습니다.' : ' 연결을 확인하지 못했습니다.'));
    } catch (error) {
      checks.delete(server.name);
      statusText($('mcp-error'), error.message);
      statusText($('mcp-status'), '');
    } finally {
      setBusy(false);
    }
  }

  function setBusy(next) {
    busy = next;
    if (!next) { renderServerList(); renderPresets(); renderDiscovered(); }
    for (const id of ['mcp-discover-btn', 'mcp-import-all-btn', 'mcp-save-btn', 'mcp-cancel-edit']) {
      const el = $(id);
      if (el) el.disabled = next;
    }
  }

  function updateBadge(enabledCount = servers.filter(item => item.enabled !== false).length) {
    const badge = $('mcp-sidebar-badge');
    if (badge) {
      badge.hidden = enabledCount <= 0;
      badge.classList.toggle('is-mcp-on', enabledCount > 0);
      statusText(badge, enabledCount > 0 ? String(enabledCount) : '');
    }
    const trigger = $('open-mcp');
    if (trigger) {
      const label = enabledCount > 0 ? `공용 MCP 설정 · ${enabledCount}개 활성` : '공용 MCP 설정';
      trigger.title = label;
      trigger.setAttribute('aria-label', label);
    }
  }

  function updateTransportFields() {
    const transport = $('mcp-transport')?.value || 'stdio';
    const stdioBox = $('mcp-stdio-fields');
    const httpBox = $('mcp-http-fields');
    if (stdioBox) stdioBox.hidden = transport !== 'stdio';
    if (httpBox) httpBox.hidden = transport === 'stdio';
  }

  function resetForm() {
    editingName = '';
    const form = $('mcp-server-form');
    if (!form) return;
    form.reset();
    if ($('mcp-name')) $('mcp-name').readOnly = false;
    if ($('mcp-transport')) $('mcp-transport').value = 'stdio';
    statusText($('mcp-save-btn'), '공용 MCP 추가');
    const cancel = $('mcp-cancel-edit');
    if (cancel) cancel.hidden = true;
    updateTransportFields();
  }

  function startEdit(server) {
    editingName = server.name;
    const form = $('mcp-server-form');
    if (!form) return;
    $('mcp-name').value = server.name;
    $('mcp-name').readOnly = true;
    $('mcp-transport').value = server.transport || 'stdio';
    updateTransportFields();
    if (server.transport === 'stdio') {
      $('mcp-command').value = server.command || '';
      $('mcp-args').value = (server.args || []).join(' ');
      $('mcp-env').value = formatPairsText(server.env);
    } else {
      $('mcp-url').value = server.url || '';
      $('mcp-headers').value = formatPairsText(server.headers);
    }
    statusText($('mcp-save-btn'), '수정 저장');
    const cancel = $('mcp-cancel-edit');
    if (cancel) cancel.hidden = false;
    statusText($('mcp-error'), '');
    $('mcp-transport')?.focus();
  }

  async function openPreview(roomId) {
    if (busy) return;
    setBusy(true);
    statusText($('mcp-error'), '');
    statusText($('mcp-status'), 'Blender 미리보기 확인 중…');
    try {
      const result = await api('/api/mcp/blender/preview', { roomId });
      const time = new Date(result.updatedAt).toLocaleTimeString('ko-KR');
      statusText($('mcp-status'), 'Blender의 Quorum 장면을 확인하세요. 마지막 갱신 ' + time);
    } catch (error) {
      statusText($('mcp-status'), '');
      statusText($('mcp-error'), error.message);
    } finally {
      setBusy(false);
    }
  }

  function renderServerList() {
    const list = $('mcp-server-list');
    const empty = $('mcp-server-empty');
    const count = $('mcp-server-count');
    if (!list) return;
    if (count) statusText(count, String(servers.length));
    if (empty) empty.hidden = servers.length > 0;
    const rows = [];
    for (const server of servers) {
      const li = node('li', 'storage-backup-item mcp-server-item');
      const meta = node('div', 'mcp-server-meta');
      const head = node('div', 'mcp-server-head');
      const nameEl = node('strong', 'mcp-server-name', server.name);
      const pill = node('span', 'tag mcp-transport-pill', server.transport.toUpperCase());
      const statePill = node('span', `tag ${server.enabled ? 'is-valid' : ''}`, server.enabled ? '설정 켜짐' : '꺼짐');
      head.append(nameEl, pill, statePill);
      const detailText = server.transport === 'stdio'
        ? [server.command, ...(server.args || [])].join(' ')
        : server.url || '';
      const detail = node('code', 'mcp-server-endpoint', detailText);
      meta.append(head, detail);
      const secretCount = (server.secretEnvKeys?.length || 0) + (server.secretHeaderKeys?.length || 0);
      if (secretCount > 0) {
        meta.append(node('span', 'field-hint', `비밀 키 ${secretCount}개 마스킹 보관됨`));
      }

      const actions = node('div', 'mcp-server-actions');
      if (server.enabled) {
        const result = checks.get(server.name);
        if (result) renderCheck(meta, result);
        else meta.append(node('span', 'field-hint', '연결 미확인'));
        const check = button('secondary', '연결 검사', () => probe(server));
        check.disabled = busy;
        check.title = '등록한 서버를 실행해 도구 목록을 조회합니다. Blender는 현재 씬도 확인합니다.';
        actions.append(check);
        const room = getRoom?.();
        if (room && !room.demo && server.name === 'blender' && presets.some(p =>
          p.name === 'blender' && p.preview && p.appInstalled && p.command === server.command)) {
          const preview = button('secondary', '3D 미리보기 열기', () => openPreview(room.id));
          preview.disabled = busy;
          meta.append(node('span', 'field-hint', '이 방의 조형 결과가 별도 Blender 창에 갱신됩니다. 미리보기 창에서 직접 편집한 내용은 유지되지 않습니다.'));
          actions.append(preview);
        }
      }
      const toggleBtn = button('quiet-button', server.enabled ? '끄기' : '켜기', () => toggleServer(server.name, !server.enabled));
      const editBtn = button('quiet-button', '수정', () => startEdit(server));
      const delBtn = button('quiet-button stop', '삭제', () => removeServer(server.name));
      toggleBtn.disabled = busy;
      editBtn.disabled = busy;
      delBtn.disabled = busy;
      actions.append(toggleBtn, editBtn, delBtn);

      li.append(meta, actions);
      rows.push(li);
    }
    list.replaceChildren(...rows);
  }

  function renderDiscovered() {
    const section = $('mcp-discover-section');
    const list = $('mcp-discover-list');
    if (!section || !list) return;
    const rows = [];
    for (const item of discovered) {
      const li = node('li', 'storage-backup-item mcp-discover-item');
      const meta = node('div', 'mcp-server-meta');
      const head = node('div', 'mcp-server-head');
      head.append(
        node('strong', 'mcp-server-name', item.name),
        node('span', 'tag mcp-transport-pill', item.transport.toUpperCase()),
        node('span', 'tag', sourceNames[item.source] || item.source),
      );
      const endpoint = item.transport === 'stdio' ? [item.command, ...(item.args || [])].join(' ') : item.url || '';
      meta.append(head, node('code', 'mcp-server-endpoint', endpoint));
      const already = servers.some(existing => existing.name === item.name);
      const actions = node('div', 'mcp-server-actions');
      const importBtn = button('secondary', already ? '덮어쓰기' : '불러오기', () => importServers([item.name]));
      importBtn.disabled = busy;
      actions.append(importBtn);
      li.append(meta, actions);
      rows.push(li);
    }
    list.replaceChildren(...rows);
  }

  function renderPresets() {
    const section = $('mcp-presets-section');
    const list = $('mcp-presets-list');
    if (!section || !list) return;
    section.hidden = !presets.length;
    if (!presets.length) {
      list.replaceChildren();
      return;
    }
    const rows = presets.map(preset => {
      const li = node('li', 'storage-backup-item mcp-server-item');
      const meta = node('div', 'mcp-server-meta');
      const head = node('div', 'mcp-server-head');
      head.append(
        node('strong', 'mcp-server-name', preset.label || preset.name),
        node('span', 'tag mcp-transport-pill', String(preset.transport || 'http').toUpperCase()),
      );
      if (preset.free) head.append(node('span', 'tag is-valid', '무료'));
      meta.append(head);
      if (preset.description) meta.append(node('span', 'field-hint', preset.description));
      if (preset.url) meta.append(node('code', 'mcp-server-endpoint', preset.url));

      const exists = servers.some(s => s.name === preset.name);
      const actions = node('div', 'mcp-server-actions');
      if (preset.available === false && !exists) {
        const help = node('details', 'mcp-install-help');
        help.append(node('summary', '', '설치 방법'));
        const link = node('a', '', preset.name === 'blender' ? 'Blender 다운로드' : 'Unity CLI 설치 안내');
        link.href = preset.name === 'blender' ? 'https://www.blender.org/download/' : 'https://docs.unity.com/en-us/unity-cli';
        link.target = '_blank';
        link.rel = 'noopener noreferrer';
        help.append(link);
        if (preset.name === 'blender') {
          help.append(node('p', '', 'Mac에서 Blender를 닫고 쿠우룸 폴더에서 실행하세요.'),
            node('code', 'mcp-server-endpoint', 'node scripts/setup-blender-mcp.mjs'));
        }
        help.append(node('p', '', '설치 후 이 창을 다시 열고 바로 추가를 누르세요.'));
        meta.append(help);
      }
      if (preset.name === 'blender' && !preset.appInstalled) meta.append(node('span', 'field-hint', '기본 경로에서 Blender 앱을 찾지 못했습니다.'));
      const addBtn = button(exists ? 'quiet-button' : 'secondary', exists ? '등록됨' : preset.available === false ? '설치 필요' : '바로 추가', () => installPreset(preset));
      addBtn.disabled = busy || exists || preset.available === false;
      actions.append(addBtn);
      li.append(meta, actions);
      return li;
    });
    list.replaceChildren(...rows);
  }

  async function installPreset(preset) {
    if (!preset || busy) return;
    setBusy(true);
    statusText($('mcp-error'), '');
    try {
      const payload = {
        name: preset.name,
        transport: preset.transport || 'http',
        ...(preset.transport === 'stdio' ? { command: preset.command, args: preset.args, env: preset.env } : { url: preset.url }),
        enabled: true,
      };
      const res = await api('/api/mcp/servers', payload);
      applyState(res);
      statusText($('mcp-status'), `'${preset.name}' 공용 MCP를 등록했습니다. 연결 검사로 응답을 확인하세요.`);
    } catch (error) {
      statusText($('mcp-error'), error.message);
    } finally {
      setBusy(false);
    }
  }

  function applyState(res) {
    checks.clear();
    servers = Array.isArray(res?.servers) ? res.servers : [];
    if (Array.isArray(res?.presets)) presets = res.presets;
    updateBadge(res?.enabledCount);
    renderPresets();
    renderServerList();
    if (!$('mcp-discover-section')?.hidden) renderDiscovered();
  }

  async function refreshMcp() {
    try {
      const res = await api('/api/mcp/servers');
      applyState(res);
    } catch (error) {
      if ($('mcp-dialog')?.open) statusText($('mcp-error'), error.message);
    }
  }

  async function discoverLocal() {
    setBusy(true);
    statusText($('mcp-error'), '');
    statusText($('mcp-status'), '로컬 CLI(안티·클로·코덱) 설정에서 MCP 목록을 찾는 중…');
    try {
      const res = await api('/api/mcp/discover');
      discovered = Array.isArray(res?.servers) ? res.servers : [];
      const sec = $('mcp-discover-section');
      if (sec) sec.hidden = false;
      renderDiscovered();
      if ($('mcp-discover-empty')) $('mcp-discover-empty').hidden = discovered.length > 0;
      if ($('mcp-import-all-btn')) $('mcp-import-all-btn').hidden = discovered.length === 0;
      statusText($('mcp-status'), discovered.length ? `로컬 CLI 설정에서 ${discovered.length}개의 MCP를 찾았습니다.` : '가져올 수 있는 로컬 CLI MCP가 없습니다.');
    } catch (error) {
      statusText($('mcp-error'), error.message);
      statusText($('mcp-status'), '');
    } finally {
      setBusy(false);
    }
  }

  async function importServers(names) {
    setBusy(true);
    statusText($('mcp-error'), '');
    try {
      const res = await api('/api/mcp/import', names ? { names } : {});
      applyState(res);
      statusText($('mcp-status'), `${res.imported || 0}개의 공용 MCP를 등록했습니다.`);
    } catch (error) {
      statusText($('mcp-error'), error.message);
    } finally {
      setBusy(false);
    }
  }

  async function toggleServer(name, enabled) {
    setBusy(true);
    statusText($('mcp-error'), '');
    try {
      const res = await api('/api/mcp/servers/' + encodeURIComponent(name) + '/toggle', { enabled });
      applyState(res);
      statusText($('mcp-status'), `'${name}' MCP를 ${enabled ? '켰습니다' : '껐습니다'}.`);
    } catch (error) {
      statusText($('mcp-error'), error.message);
    } finally {
      setBusy(false);
    }
  }

  async function removeServer(name) {
    setBusy(true);
    statusText($('mcp-error'), '');
    try {
      const res = await api('/api/mcp/servers/' + encodeURIComponent(name) + '/delete', {});
      applyState(res);
      if (editingName === name) resetForm();
      statusText($('mcp-status'), `'${name}' 공용 MCP를 삭제했습니다.`);
    } catch (error) {
      statusText($('mcp-error'), error.message);
    } finally {
      setBusy(false);
    }
  }

  async function submitForm(event) {
    event.preventDefault();
    if (busy) return;
    const name = ($('mcp-name')?.value || '').trim();
    const transport = $('mcp-transport')?.value || 'stdio';
    const existing = servers.find(item => item.name === name);
    const payload = {
      name,
      transport,
      enabled: existing ? existing.enabled !== false : true,
    };
    if (transport === 'stdio') {
      payload.command = ($('mcp-command')?.value || '').trim();
      const argsRaw = ($('mcp-args')?.value || '').trim();
      payload.args = argsRaw ? argsRaw.split(/\s+/u) : [];
      const env = parsePairsText($('mcp-env')?.value);
      if (Object.keys(env).length) payload.env = env;
    } else {
      payload.url = ($('mcp-url')?.value || '').trim();
      const headers = parsePairsText($('mcp-headers')?.value);
      if (Object.keys(headers).length) payload.headers = headers;
    }

    setBusy(true);
    statusText($('mcp-error'), '');
    try {
      const res = await api('/api/mcp/servers', payload);
      applyState(res);
      const savedMode = editingName ? '수정' : '추가';
      resetForm();
      statusText($('mcp-status'), `'${name}' 공용 MCP를 ${savedMode}했습니다.`);
    } catch (error) {
      statusText($('mcp-error'), error.message);
    } finally {
      setBusy(false);
    }
  }

  function renderAgentState() {
    const panel = $('mcp-agent-state');
    if (!panel || !connectionLabel) return;
    panel.replaceChildren(...[['codex', 'Codex'], ['claude', 'Claude'], ['anti', 'Antigravity']].map(([id, name]) => {
      const label = connectionLabel(id);
      const chip = node('span', 'tag', name + ' CLI · ' + label);
      chip.classList.toggle('is-valid', label === '연결됨');
      return chip;
    }));
  }

  function showMcp(event) {
    renderAgentState();
    opener = event?.currentTarget instanceof HTMLElement ? event.currentTarget : document.activeElement;
    statusText($('mcp-error'), '');
    statusText($('mcp-status'), '');
    if ($('mcp-discover-section')) $('mcp-discover-section').hidden = true;
    resetForm();
    openModal($('mcp-dialog'));
    togglePanel(null);
    refreshMcp();
  }

  $('open-mcp')?.addEventListener('click', showMcp);
  $('mcp-discover-btn')?.addEventListener('click', discoverLocal);
  $('mcp-import-all-btn')?.addEventListener('click', () => importServers());
  $('mcp-transport')?.addEventListener('change', updateTransportFields);
  $('mcp-cancel-edit')?.addEventListener('click', resetForm);
  $('mcp-server-form')?.addEventListener('submit', submitForm);
  $('mcp-dialog')?.addEventListener('close', () => {
    const target = opener?.getClientRects().length ? opener : $('toggle-rooms');
    target?.focus();
  });

  updateTransportFields();
  return { refreshMcp, showMcp, renderAgentState };
}
