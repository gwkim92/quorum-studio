// 프로젝트 폴더 .mcp.json 승인 카드입니다. 실제로 실행될 command와 인자를 그대로 보여 주고, 승인한 내용(해시)만 턴에 붙습니다.
function el(tag, className, text) {
  const item = document.createElement(tag);
  if (className) item.className = className;
  if (text !== undefined) item.textContent = text;
  return item;
}

// 공백·따옴표가 든 인자는 따옴표로 감싸 한 줄 명령으로 보여 줍니다. 값은 바꾸지 않습니다.
export function commandLine(command, args = []) {
  const quote = value => (/^[\w@%+=:,./-]+$/u.test(value) ? value : JSON.stringify(value));
  return [command, ...args].map(value => quote(String(value))).join(' ');
}

export function createProjectMcpController({ api, container, route }) {
  const current = { roomId: '' };

  function hide() {
    container.hidden = true;
    container.replaceChildren();
    container.dataset.signature = '';
  }

  function render(roomId, info) {
    if (!info || info.status !== 'pending' || !Array.isArray(info.servers) || !info.servers.length) {
      hide();
      return;
    }
    const signature = roomId + ':' + info.hash;
    if (container.dataset.signature === signature && !container.hidden) return;
    container.dataset.signature = signature;
    const card = el('div', 'mcp-permission project-mcp-card');
    const body = el('div', 'us-approval-body');
    const titleRow = el('div', 'mcp-permission-title-row');
    titleRow.append(el('span', 'mcp-badge', '승인 필요'), el('strong', '', info.changed ? '프로젝트 MCP 설정이 바뀌었습니다' : '이 프로젝트의 MCP 서버를 연결할까요?'));
    const lead = el('p', 'field-hint', '연결하면 에이전트가 실행될 때마다 아래 명령이 이 Mac에서 내 권한으로 실행됩니다. 승인하기 전에는 어떤 실행에도 붙지 않습니다.');
    const list = el('ul', 'project-mcp-list');
    for (const server of info.servers) {
      const item = el('li', 'project-mcp-item');
      item.append(el('strong', 'project-mcp-name', server.name));
      const pre = el('pre', 'project-mcp-command');
      pre.append(el('code', '', server.transport === 'stdio' ? commandLine(server.command, server.args) : server.url));
      if (server.transport !== 'stdio') item.append(el('span', 'field-hint', `원격 MCP 서버 주소 (${server.transport.toUpperCase()})`));
      item.append(pre);
      if (server.transport === 'stdio' && server.env?.length) {
        const env = el('pre', 'project-mcp-command project-mcp-env');
        env.append(el('code', '', server.env.join('\n')));
        item.append(el('span', 'field-hint', '환경 변수'), env);
      }
      if (server.transport !== 'stdio' && server.headers?.length) {
        item.append(el('span', 'field-hint', '보내는 헤더: ' + server.headers.join(', ')));
      }
      list.append(item);
    }
    const file = el('p', 'field-hint project-mcp-file');
    file.append('파일: ', el('code', '', info.file || '.mcp.json'));
    const error = el('p', 'form-error');
    error.setAttribute('role', 'alert');
    body.append(titleRow, lead, list, file, error);

    const actions = el('div', 'mcp-permission-actions');
    async function decide(decision) {
      for (const control of actions.children) control.disabled = true;
      error.textContent = '';
      try {
        const next = await api(route(roomId) + '/project-mcp', { decision, hash: info.hash });
        if (current.roomId === roomId) render(roomId, next);
      } catch (failure) {
        error.textContent = failure.message;
        for (const control of actions.children) control.disabled = false;
        if (failure.status === 409) refresh({ id: roomId, workspace: true });
      }
    }
    const reject = el('button', 'secondary', '연결하지 않기');
    reject.type = 'button';
    reject.addEventListener('click', () => decide('reject'));
    const approve = el('button', 'primary', '이 명령으로 연결');
    approve.type = 'button';
    approve.addEventListener('click', () => decide('approve'));
    actions.append(reject, approve);
    card.append(body, actions);
    container.replaceChildren(card);
    container.hidden = false;
  }

  // 방을 열 때, 실행이 끝났을 때, 폴더를 바꿨을 때 부릅니다. 데모 방과 폴더 없는 방은 보지 않습니다.
  async function refresh(room) {
    const roomId = room?.id || '';
    current.roomId = roomId;
    if (!roomId || room.demo || !room.workspace) {
      hide();
      return;
    }
    try {
      const info = await api(route(roomId) + '/project-mcp');
      if (current.roomId === roomId) render(roomId, info);
    } catch {
      if (current.roomId === roomId) hide();
    }
  }

  return { refresh, hide };
}
