// 프로젝트 폴더 .mcp.json 승인 카드입니다. 실제로 실행될 command와 인자를 그대로 보여 주고, 승인한 내용(해시)만 턴에 붙습니다.
function el(tag, className, text) {
  const item = document.createElement(tag);
  if (className) item.className = className;
  if (text !== undefined) item.textContent = text;
  return item;
}

// 공백·따옴표가 든 인자는 따옴표로 감싸 한 줄 명령으로 보여 줍니다. 값은 바꾸지 않습니다.
const quoteArg = value => (/^[\w@%+=:,./-]+$/u.test(value) ? value : JSON.stringify(value));
export function commandLine(command, args = []) {
  return [command, ...args].map(value => quoteArg(String(value))).join(' ');
}

// 인자마다 span으로 나눠 인자 사이 공백에서만 줄을 바꿉니다. 긴 인자(경로)는 글자 단위로 끊어 하이픈이 줄 끝 기호처럼 보이지 않게 합니다.
// 복사하면 commandLine()과 같은 한 줄이 됩니다.
function commandCode(parts) {
  const code = el('code');
  parts.forEach((value, index) => {
    if (index) code.append(' ');
    code.append(el('span', value.length > 24 ? 'project-mcp-arg is-long' : 'project-mcp-arg', value));
  });
  return code;
}

// 127.0.0.1·localhost·::1 주소는 원격이 아니라 이 Mac의 서버입니다.
export function isLocalUrl(url) {
  try {
    const host = new URL(url).hostname.replace(/^\[|\]$/gu, '').toLowerCase();
    return host === 'localhost' || host === '::1' || /^127(?:\.\d{1,3}){3}$/u.test(host);
  } catch {
    return false;
  }
}

const addressLabel = server => (isLocalUrl(server.url) ? '이 Mac' : '원격');

// 서버 구성에 맞춰 설명과 승인 버튼 문구를 고릅니다. 명령 하나일 때만 "이 명령으로 연결"이라고 씁니다.
export function approvalShape(servers = []) {
  const local = servers.filter(server => server?.transport === 'stdio').length;
  const remote = servers.length - local;
  const lead = !remote
    ? '연결하면 에이전트가 실행될 때마다 아래 명령이 이 Mac에서 내 권한으로 실행됩니다.'
    : !local
      ? '연결하면 에이전트가 실행될 때마다 아래 주소의 MCP 서버로 요청을 보냅니다.'
      : '연결하면 에이전트가 실행될 때마다 아래 명령이 이 Mac에서 내 권한으로 실행되고, 아래 주소의 MCP 서버로 요청을 보냅니다.';
  return {
    lead: lead + ' 연결하기 전에는 어떤 실행에도 붙지 않습니다.',
    approve: servers.length === 1 && local === 1 ? '이 명령으로 연결' : '이 설정으로 연결',
  };
}

export function createProjectMcpController({ api, container, route }) {
  const current = { roomId: '', observer: null };

  function hide() {
    current.observer?.disconnect();
    current.observer = null;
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
    card.setAttribute('role', 'group');
    const shape = approvalShape(info.servers);

    // 제목·설명과 결정 버튼은 늘 보이고, 서버 목록만 카드 안에서 스크롤됩니다.
    const head = el('div', 'project-mcp-head');
    const titleRow = el('div', 'mcp-permission-title-row');
    const title = el('strong', 'project-mcp-title', info.changed ? '프로젝트 MCP 설정이 바뀌었습니다' : '이 프로젝트의 MCP 서버를 연결할까요?');
    title.id = 'project-mcp-title-' + roomId;
    card.setAttribute('aria-labelledby', title.id);
    titleRow.append(el('span', 'mcp-badge', '승인 필요'), title);
    head.append(titleRow);
    if (info.servers.length > 1) {
      const names = info.servers.map(server => (server.transport === 'stdio' ? server.name : `${server.name}(${addressLabel(server)} 주소)`)).join(', ');
      head.append(el('p', 'project-mcp-names', `서버 ${info.servers.length}개: ${names}`));
    }
    head.append(el('p', 'project-mcp-lead', shape.lead));
    if (info.changed) {
      head.append(el('p', 'project-mcp-changed', '이전 설정을 보관하지 않아 바뀐 부분을 따로 표시할 수 없습니다. 아래 전체를 확인하세요.'));
    }

    const scroll = el('div', 'project-mcp-scroll');
    const list = el('ul', 'project-mcp-list');
    for (const server of info.servers) {
      const item = el('li', 'project-mcp-item');
      item.append(el('strong', 'project-mcp-name', server.name));
      const pre = el('pre', 'project-mcp-command');
      pre.append(server.transport === 'stdio'
        ? commandCode([server.command, ...(server.args || [])].map(value => quoteArg(String(value))))
        : commandCode([server.url]));
      item.append(el('span', 'field-hint', server.transport === 'stdio' ? '실행할 명령' : `${addressLabel(server)} MCP 서버 주소 (${server.transport.toUpperCase()})`), pre);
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
    scroll.append(list, file);

    const foot = el('div', 'project-mcp-foot');
    const more = el('span', 'project-mcp-more', '목록이 아래에 더 있습니다. 스크롤해 모두 확인하세요.');
    more.hidden = true;
    const error = el('p', 'form-error');
    error.setAttribute('role', 'alert');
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
    const approve = el('button', 'primary', shape.approve);
    approve.type = 'button';
    approve.addEventListener('click', () => decide('approve'));
    actions.append(reject, approve);
    foot.append(more, error, actions);
    card.append(head, scroll, foot);
    container.replaceChildren(card);
    container.hidden = false;

    // 목록이 카드 안에서 잘리면 버튼 줄 왼쪽에 알립니다.
    const syncMore = () => { more.hidden = scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight <= 4; };
    scroll.addEventListener('scroll', syncMore, { passive: true });
    current.observer?.disconnect();
    current.observer = new ResizeObserver(syncMore);
    current.observer.observe(scroll);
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
