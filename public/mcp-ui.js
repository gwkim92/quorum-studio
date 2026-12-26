// 설정의 연결(MCP) 화면입니다.
import { t } from './i18n.js';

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

// 저장하기 전에 고칠 칸과 이유를 알려 줍니다. 서버도 같은 규칙으로 다시 확인합니다.
export function serverProblem(server, native, stored) {
  const { name, transport, command, url } = server;
  if (!/^[a-zA-Z][a-zA-Z0-9_-]*$/u.test(name)) return ['mcp-name', '이름은 영문자로 시작하고 영문자, 숫자, -, _만 쓸 수 있습니다.'];
  if (transport !== 'stdio') return /^https?:\/\/./iu.test(url) ? hiddenProblem(server, native, stored) : ['mcp-url', 'http:// 또는 https://로 시작하는 주소를 입력하세요.'];
  if (command.startsWith('/')) return hiddenProblem(server, native, stored);
  if (native) return ['mcp-command', '실행 파일의 절대 경로를 입력하세요. 예: /opt/homebrew/bin/npx. 경로는 터미널에서 ‘which npx’로 찾을 수 있습니다. 옵션은 인자 칸에 적으세요.'];
  return command && !/\s/u.test(command) ? null : ['mcp-command', '실행할 명령만 입력하고 옵션은 인자 칸에 적으세요. 예: npx'];
}

// 저장해 둔 비밀 값은 ••••••••로만 보입니다. 설치된 앱의 서버는 그 값을 저장할 때의 명령이나 주소에만 쓰므로, 바꾼 곳에는 값을 다시 받습니다.
const hiddenValue = '••••••••';
function hiddenProblem(server, native, stored) {
  const local = server.transport === 'stdio';
  const kept = Object.entries((local ? server.env : server.headers) || {}).filter(([, value]) => value === hiddenValue).map(([key]) => key);
  const target = item => JSON.stringify([item.transport, local ? [item.command, item.args || []] : item.url]);
  if (!native || !kept.length || (stored && !stored.changed && target(server) === target(stored))) return null;
  return [local ? 'mcp-env' : 'mcp-headers', `저장해 둔 비밀 값은 저장할 때의 ${local ? '명령과 인자' : '주소'}에만 쓸 수 있습니다. ${kept.join(', ')} 값을 다시 입력하세요.`];
}

// 설치된 앱의 서버는 받지 않은 까닭을 코드로만 보냅니다.
const refusals = {
  CUSTOM_INPUT: '이 설정은 등록할 수 없습니다. 실행 파일이 그 경로에 있는지, 이름이 기본 도구와 겹치지 않는지 확인하세요. sh나 bash 같은 셸은 등록할 수 없고, node나 python은 첫 인자에 스크립트의 절대 경로를 적어야 합니다.',
  CUSTOM_URL: '이 주소는 등록할 수 없습니다. 계정 정보나 ?가 들어 있지 않은 https:// 주소, 또는 이 Mac의 http:// 주소를 입력하세요. 토큰은 HTTP 헤더에 적으세요.',
  CUSTOM_EXISTS: '이름이 같은 MCP가 이미 있습니다. 다른 이름을 입력하세요.',
};

export function createMcpController({ connectionLabel, $, node, button, openModal, togglePanel, statusText, api, getRoom }) {
  const native = window.quorumNativeClassic === true;
  let roomChoice = null;
  let editingKey = null;
  let editingArgs = null;
  let refreshRevision = 0;
  let servers = [];
  let listed = false; // 목록을 한 번도 받지 못했으면 등록한 것이 있는지 모릅니다.
  let presets = [];
  let discovered = [];
  let editingName = '';
  let busy = false;
  const checks = new Map();
  if (native) {
    statusText($('mcp-dialog-title').nextElementSibling, '이 세션에서 쓸 MCP를 고릅니다. /work, /team으로 요청하거나 계획을 승인한 실행에서 사용하며, 명령 없이 보낸 요청에는 연결하지 않습니다.');
    $('mcp-command').placeholder = '/Users/me/.local/bin/my-mcp';
    $('mcp-args').placeholder = '--stdio';
    for (const id of ['mcp-env', 'mcp-headers']) {
      $(id).setAttribute('autocomplete', 'off');
      $(id).placeholder = '한 줄에 KEY=VALUE 하나씩 입력하세요. 저장한 값은 ••••••••로 표시됩니다.';
    }
    statusText($('mcp-stdio-fields').querySelector('.field-hint'), '실행 파일의 절대 경로를 입력하세요. 암호나 토큰은 인자 대신 환경변수에 입력하세요. 저장한 값은 이 Mac의 설정 파일에 보관됩니다.');
  }
  // 양식은 아래에, 결과를 알리는 줄은 위에 있어 보이는 곳까지 올립니다.
  function announce(id, text) {
    statusText($(id), text);
    $(id).scrollIntoView({ block: 'nearest' });
  }
  function showError(error) {
    statusText($('mcp-status'), '');
    announce('mcp-error', refusals[error.code] || refusals[error.message] || error.message);
  }
  function describe(server) {
    const line = server.transport === 'stdio'
      ? [server.command, ...(server.args || [])].map(word => JSON.stringify(word)).join(' ')
      : server.url;
    const pairs = server.transport === 'stdio' ? server.env : server.headers;
    const keys = Array.isArray(pairs) ? pairs : Object.keys(pairs || {});
    return !keys.length ? line : line + '\n' + (server.transport === 'stdio' ? '환경변수 ' : '헤더 ') + keys.join(', ');
  }
  function roomEndpoint(room) {
    return '/api/rooms/' + encodeURIComponent(room.id) + '/project-mcp';
  }
  function selectedKeys() {
    return roomChoice?.selectedKeys || (roomChoice?.selectedKey ? [roomChoice.selectedKey] : []);
  }
  async function chooseServer(room, server, project = false) {
    if (busy || room.id !== getRoom?.()?.id || !roomChoice) return;
    const keys = new Set(selectedKeys());
    let projectHash = roomChoice.projectHash;
    let message;
    if (project) {
      if (projectHash === roomChoice.hash) {
        projectHash = null;
        message = '이 세션에서 프로젝트 MCP를 해제했습니다.';
      } else {
        const list = roomChoice.servers.map(item => item.name + ' · ' + describe(item)).join('\n');
        if (!window.confirm('‘' + room.name + '’의 편집 작업에 승인한 프로젝트 MCP를 추가할까요?\n\n' + list)) return;
        projectHash = roomChoice.hash;
        message = '이 세션에서 프로젝트 MCP를 함께 사용합니다.';
      }
    } else if (!server) {
      if (!window.confirm('이 세션의 MCP 선택을 모두 해제할까요? 프로젝트 전체의 승인 상태는 유지됩니다.')) return;
      keys.clear();
      projectHash = null;
      message = '이 세션에서 MCP 선택을 모두 해제했습니다.';
    } else if (keys.has(server.key)) {
      keys.delete(server.key);
      message = '이 세션에서 ‘' + server.name + '’ MCP를 해제했습니다.';
    } else {
      const action = server.transport === 'stdio' ? '연결하면 이 Mac에서 내 권한으로 명령이 실행됩니다.' : '연결하면 아래 주소로 요청을 보냅니다.';
      if (!window.confirm('‘' + room.name + '’의 편집 작업에 다음 서버를 추가할까요? ' + action + '\n도구별로 승인합니다. 계속 허용한 도구는 앱을 종료할 때까지 다시 묻지 않습니다.\n\n' + describe(server))) return;
      keys.add(server.key);
      message = '이 세션에서 ‘' + server.name + '’ MCP를 사용합니다.';
    }
    const fingerprints = Object.fromEntries(servers.filter(s => s.builtin && keys.has(s.key)).map(s => [s.key, s.fingerprint]));
    setBusy(true);
    statusText($('mcp-error'), '');
    try {
      const next = await api(roomEndpoint(room), { decision: 'select', keys: [...keys], projectHash, fingerprints,
        choiceHash: roomChoice.choiceHash, confirmed: true });
      if (room.id !== getRoom?.()?.id) return;
      roomChoice = next;
      statusText($('mcp-status'), message);
    } catch (error) {
      const duplicate = error.code === 'CUSTOM_EXISTS' || error.message === 'CUSTOM_EXISTS';
      statusText($('mcp-error'), duplicate ? '이름이 같은 MCP를 함께 사용할 수 없습니다. 등록한 MCP의 이름을 바꾸거나 선택을 해제하세요.' : error.message);
      if (error.status === 409) await refreshMcp();
    } finally {
      setBusy(false);
    }
  }
  function renderCheck(meta, result) {
    const stages = { config: '설정', initialize: '서버 응답', tools: '도구 목록', addon: 'Blender 애드온', scene: '씬 조회' };
    const box = node('div', 'mcp-check');
    box.dataset.state = result.ok ? 'ok' : 'error';
    const parts = [result.ok ? '연결 확인' : stages[result.stage] || '확인 실패'];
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
    if (native && !window.confirm('아래 서버에 연결해 도구 목록을 조회할까요? 로컬 명령은 이 Mac에서 내 권한으로 실행됩니다.\n\n' + describe(server))) return;
    setBusy(true);
    statusText($('mcp-error'), '');
    statusText($('mcp-status'), server.name + ' 연결 확인 중…');
    renderServerList();
    renderPresets();
    try {
      const result = await api('/api/mcp/servers/' + encodeURIComponent(server.name) + '/probe', native ? { key: server.key, confirmed: true } : {});
      if (servers.includes(server)) checks.set(server.name, result);
      statusText($('mcp-status'), server.name + (result.ok ? ' 연결을 확인했습니다.' : ' 연결을 확인하지 못했습니다.'));
    } catch (error) {
      checks.delete(server.name);
      showError(error);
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
    badge.hidden = enabledCount <= 0;
    statusText(badge, enabledCount > 0 ? enabledCount + '개' : '');
  }

  function updateTransportFields() {
    const transport = $('mcp-transport')?.value || 'stdio';
    const stdioBox = $('mcp-stdio-fields');
    const httpBox = $('mcp-http-fields');
    if (stdioBox) stdioBox.hidden = transport !== 'stdio';
    if (httpBox) httpBox.hidden = transport === 'stdio';
  }

  function resetForm() {
    editingKey = null;
    editingArgs = null;
    editingName = '';
    const form = $('mcp-server-form');
    if (!form) return;
    form.reset();
    if ($('mcp-name')) $('mcp-name').readOnly = false;
    if ($('mcp-transport')) $('mcp-transport').value = 'stdio';
    statusText($('mcp-save-btn'), 'MCP 추가');
    const cancel = $('mcp-cancel-edit');
    if (cancel) cancel.hidden = true;
    updateTransportFields();
  }

  function startEdit(server) {
    editingKey = server.key;
    editingArgs = native && server.transport === 'stdio' ? server.args : null;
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
    if (native && !window.confirm('이 세션에서 마지막으로 생성한 미리보기를 별도의 Blender 창에서 열까요?')) return;
    setBusy(true);
    statusText($('mcp-error'), '');
    statusText($('mcp-status'), 'Blender 미리보기 확인 중…');
    try {
      const result = await api('/api/mcp/blender/preview', native ? { roomId, confirmed: true } : { roomId });
      const time = new Date(result.updatedAt).toLocaleTimeString('ko-KR');
      statusText($('mcp-status'), 'Blender의 Quorum 장면을 확인하세요. 마지막 갱신 ' + time);
    } catch (error) {
      statusText($('mcp-status'), '');
      showError(error);
    } finally {
      setBusy(false);
    }
  }

  function renderServerList() {
    const list = $('mcp-server-list');
    const empty = $('mcp-server-empty');
    const count = $('mcp-server-count');
    if (!list) return;
    if (count) {
      count.hidden = !listed;
      statusText(count, String(servers.length));
    }
    const rows = [];
    const room = getRoom?.();
    const approved = roomChoice?.status === 'approved';
    const staleShared = selectedKeys().some(key => !servers.some(s => s.key === key && !s.changed && s.enabled
      && (!s.builtin || roomChoice?.fingerprints?.[key] === s.fingerprint)));
    const staleProject = roomChoice?.projectHash && (!approved || roomChoice.hash !== roomChoice.projectHash);
    const outdated = staleShared || staleProject;
    if (native && room?.workspace && !room.demo && roomChoice) {
      if (outdated) {
        const stale = node('li', 'storage-backup-item mcp-server-item');
        const reset = button('secondary', '선택 모두 해제', () => chooseServer(room, null));
        reset.disabled = busy;
        stale.append(node('span', 'field-hint', '사용할 수 없는 서버가 있어 실행을 중단했습니다. 선택을 해제한 뒤 현재 설정을 확인하세요.'), reset);
        rows.push(stale);
      }
      if (approved) {
        const included = roomChoice.projectHash === roomChoice.hash;
        const row = node('li', 'storage-backup-item mcp-server-item');
        const meta = node('div', 'mcp-server-meta');
        meta.append(node('strong', 'mcp-server-name', '승인한 프로젝트 MCP'),
          node('span', 'field-hint', roomChoice.servers.map(item => item.name).join(', ')));
        const choose = button('secondary', included ? '세션에서 해제' : '이 세션에서 사용', () => chooseServer(room, null, true));
        choose.disabled = busy || staleShared;
        row.append(meta, choose);
        rows.push(row);
      }
    }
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
        meta.append(node('span', 'field-hint', `비밀 값 ${secretCount}개는 가려서 보관합니다`));
      }

      const actions = node('div', 'mcp-server-actions');
      if (native && server.changed) meta.append(node('span', 'field-hint', '실행 파일이 바뀌었습니다. 경로와 인자를 확인하고 다시 저장하세요.'));
      if (server.enabled && !server.changed) {
        const result = checks.get(server.name);
        if (result) renderCheck(meta, result);
        else meta.append(node('span', 'field-hint', '아직 연결을 확인하지 않았습니다'));
        const check = button('secondary', '연결 확인', () => probe(server));
        check.disabled = busy;
        check.title = '등록한 서버를 실행해 도구 목록을 조회합니다. Blender는 현재 씬도 확인합니다.';
        actions.append(check);
        const room = getRoom?.();
        if (native && room?.workspace && !room.demo && roomChoice) {
          const chosen = selectedKeys().includes(server.key);
          const select = button('secondary', chosen ? '세션에서 해제' : '이 세션에서 사용', () => chooseServer(room, server));
          select.disabled = busy || Boolean(outdated);
          actions.append(select);
        }
        const previewEnabled = native ? server.preview && !outdated && selectedKeys().includes(server.key)
          : presets.some(p => p.name === 'blender' && p.preview && p.appInstalled && p.command === server.command);
        if (room && !room.demo && server.name === 'blender' && previewEnabled) {
          const preview = button('secondary', '3D 미리보기 열기', () => openPreview(room.id));
          preview.disabled = busy;
          meta.append(node('span', 'field-hint', native
            ? '이 세션에 저장된 미리보기가 있을 때 열 수 있습니다. 미리보기 창에서 편집한 내용은 유지되지 않습니다.'
            : '이 세션에서 만든 3D 결과가 별도의 Blender 창에 나타납니다. 미리보기 창에서 편집한 내용은 유지되지 않습니다.'));
          actions.append(preview);
        }
      }
      const toggleBtn = button('quiet-button', server.enabled ? '끄기' : '켜기', () => toggleServer(server.name, !server.enabled));
      const editBtn = button('quiet-button', '수정', () => startEdit(server));
      const delBtn = button('quiet-button stop', '삭제', () => removeServer(server.name));
      toggleBtn.disabled = busy;
      editBtn.disabled = busy;
      delBtn.disabled = busy;
      if (!native || !server.builtin) actions.append(toggleBtn, editBtn, delBtn);

      li.append(meta, actions);
      rows.push(li);
    }
    if (empty) empty.hidden = !listed || rows.length > 0;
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
          help.append(node('p', '', 'Mac에서 Blender를 닫고 Quorum 폴더에서 실행하세요.'),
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
      if (native) {
        if (!window.confirm('다음 MCP를 추가할까요?\n\n' + describe(payload))) return;
        payload.confirmed = true;
      }
      const res = await api('/api/mcp/servers', payload);
      applyState(res);
      statusText($('mcp-status'), `‘${preset.name}’ MCP를 추가했습니다. ‘연결 확인’을 눌러 응답을 확인하세요.`);
    } catch (error) {
      showError(error);
    } finally {
      setBusy(false);
    }
  }

  function applyState(res) {
    checks.clear();
    listed = true;
    servers = Array.isArray(res?.servers) ? res.servers : [];
    if (Array.isArray(res?.presets)) presets = res.presets;
    updateBadge(res?.enabledCount);
    renderPresets();
    renderServerList();
    if (!$('mcp-discover-section')?.hidden) renderDiscovered();
  }

  async function refreshMcp() {
    const revision = ++refreshRevision;
    const opening = native && $('mcp-dialog')?.open;
    if (opening) {
      setBusy(true);
      renderServerList();
      renderPresets();
    }
    try {
      const res = await api('/api/mcp/servers');
      if (native) {
        const room = getRoom?.();
        const choice = room?.workspace && !room.demo ? await api(roomEndpoint(room)) : null;
        if (revision !== refreshRevision || room?.id !== getRoom?.()?.id) return;
        roomChoice = choice;
        if (roomChoice?.status === 'invalid') {
          statusText($('mcp-error'), roomChoice.reason === 'MCP_LIMIT'
            ? '프로젝트의 .mcp.json에서 사용할 서버를 32개 이하로 줄이세요.'
            : '프로젝트의 .mcp.json을 확인하세요. 인증 정보가 없는 HTTP 또는 로컬 실행 파일을 사용할 수 있습니다.');
        }
      }
      applyState(res);
    } catch (error) {
      if (revision === refreshRevision && $('mcp-dialog')?.open) showError(error);
    } finally {
      if (opening && revision === refreshRevision) setBusy(false);
    }
  }

  async function discoverLocal() {
    setBusy(true);
    statusText($('mcp-error'), '');
    statusText($('mcp-status'), '안티·클로·코덱의 CLI 설정에서 MCP를 찾는 중입니다…');
    try {
      const res = await api('/api/mcp/discover');
      discovered = Array.isArray(res?.servers) ? res.servers : [];
      const sec = $('mcp-discover-section');
      if (sec) sec.hidden = false;
      renderDiscovered();
      if ($('mcp-discover-empty')) $('mcp-discover-empty').hidden = discovered.length > 0;
      if ($('mcp-import-all-btn')) $('mcp-import-all-btn').hidden = discovered.length === 0;
      statusText($('mcp-status'), discovered.length ? `CLI 설정에서 MCP ${discovered.length}개를 찾았습니다.` : 'CLI에서 가져올 MCP 설정을 찾지 못했습니다.');
    } catch (error) {
      showError(error);
      statusText($('mcp-status'), '');
    } finally {
      setBusy(false);
    }
  }

  async function importServers(names) {
    if (busy) return;
    let data = names ? { names } : {};
    if (native) {
      const items = discovered.filter(item => !names || names.includes(item.name));
      if (!items.length || !window.confirm('다음 MCP를 등록할까요? 이름이 같은 설정은 덮어씁니다.\n\n' + items.map(s => s.name + ' · ' + describe(s)).join('\n'))) return;
      const reviews = Object.fromEntries(items.map(item => [item.name, {
        fingerprint: item.fingerprint, key: servers.find(s => s.name === item.name)?.key,
      }]));
      data = { names: items.map(s => s.name), reviews, confirmed: true };
    }
    setBusy(true);
    statusText($('mcp-error'), '');
    try {
      const res = await api('/api/mcp/import', data);
      applyState(res);
      statusText($('mcp-status'), `MCP ${res.imported || 0}개를 등록했습니다.`);
    } catch (error) {
      showError(error);
    } finally {
      setBusy(false);
    }
  }

  async function toggleServer(name, enabled) {
    const server = servers.find(s => s.name === name);
    if (native && enabled && !window.confirm('다음 MCP를 다시 켤까요?\n\n' + describe(server))) return;
    setBusy(true);
    statusText($('mcp-error'), '');
    try {
      const res = await api('/api/mcp/servers/' + encodeURIComponent(name) + '/toggle', native ? { enabled, key: server.key, confirmed: enabled } : { enabled });
      applyState(res);
      statusText($('mcp-status'), `‘${name}’ MCP를 ${enabled ? '켰습니다' : '껐습니다'}.`);
    } catch (error) {
      showError(error);
    } finally {
      setBusy(false);
    }
  }

  async function removeServer(name) {
    const server = servers.find(s => s.name === name);
    const secret = Object.values({ ...server?.env, ...server?.headers }).includes(hiddenValue);
    if (!window.confirm(`‘${name}’ MCP를 삭제할까요? ${secret ? '저장한 비밀 값도 함께 삭제되며' : '삭제하면'} 되돌릴 수 없습니다.`)) return;
    setBusy(true);
    statusText($('mcp-error'), '');
    try {
      const res = await api('/api/mcp/servers/' + encodeURIComponent(name) + '/delete', native ? { key: server?.key } : {});
      applyState(res);
      if (editingName === name) resetForm();
      statusText($('mcp-status'), `‘${name}’ MCP를 삭제했습니다.`);
    } catch (error) {
      showError(error);
    } finally {
      setBusy(false);
    }
  }

  // 양식은 novalidate라서, 칸에 남은 이유가 다음 저장을 막지 않습니다.
  function showProblem(id, text) {
    const field = $(id);
    field.setCustomValidity(text);
    field.reportValidity();
    field.addEventListener('input', () => field.setCustomValidity(''), { once: true });
  }

  async function submitForm(event) {
    event.preventDefault();
    if (busy) return;
    statusText($('mcp-status'), '');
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
      payload.args = editingArgs && $('mcp-args').value === editingArgs.join(' ')
        ? editingArgs
        : argsRaw ? argsRaw.split(/\s+/u) : [];
      const env = parsePairsText($('mcp-env')?.value);
      if (Object.keys(env).length) payload.env = env;
    } else {
      payload.url = ($('mcp-url')?.value || '').trim();
      const headers = parsePairsText($('mcp-headers')?.value);
      if (Object.keys(headers).length) payload.headers = headers;
    }

    const problem = serverProblem(payload, native, servers.find(item => editingKey && item.key === editingKey));
    if (problem) return showProblem(...problem);
    if (native) {
      if (!window.confirm('다음 MCP를 저장할까요? 신뢰하는 서버만 등록하세요.\n\n' + describe(payload))) return;
      payload.key = editingKey;
      payload.confirmed = true;
    }
    setBusy(true);
    statusText($('mcp-error'), '');
    try {
      const res = await api('/api/mcp/servers', payload);
      applyState(res);
      const savedMode = editingName ? '수정' : '추가';
      resetForm();
      announce('mcp-status', `‘${name}’ MCP를 ${savedMode}했습니다.`);
    } catch (error) {
      showError(error);
    } finally {
      setBusy(false);
    }
  }

  function renderAgentState() {
    const panel = $('mcp-agent-state');
    if (!panel || !connectionLabel) return;
    panel.replaceChildren(...[['codex', 'Codex'], ['claude', 'Claude'], ['anti', 'Antigravity']].map(([id, name]) => {
      const label = connectionLabel(id);
      return node('span', ['연결됨', t('account.late'), t('account.lateUnchecked')].includes(label) ? '' : 'is-warn', name + ' ' + label);
    }));
  }

  function showMcp() {
    renderAgentState();
    statusText($('mcp-error'), '');
    statusText($('mcp-status'), '');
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
  // 설정의 다른 항목을 보고 돌아와도 쓰던 값이 남도록, 창을 닫을 때만 양식을 비웁니다.
  $('mcp-dialog')?.closest('dialog')?.addEventListener('close', () => {
    $('mcp-discover-section').hidden = true;
    resetForm();
  });

  updateTransportFields();
  return { refreshMcp, showMcp, renderAgentState };
}
