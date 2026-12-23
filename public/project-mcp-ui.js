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

// 인자마다 span으로 나눠 인자 사이 공백에서만 줄을 바꿉니다. 긴 인자(경로)는 '/' 뒤에서 끊고, 그래도 넘칠 때만 글자 단위로 끊습니다.
// 복사하면 commandLine()과 같은 한 줄이 됩니다.
function commandCode(parts) {
  const code = el('code');
  parts.forEach((value, index) => {
    if (index) code.append(' ');
    const arg = el('span', value.length > 24 ? 'project-mcp-arg is-long' : 'project-mcp-arg');
    // 경로 조각은 끊지 않는 묶음으로 두어 하이픈 뒤에서 줄이 바뀌지 않게 합니다.
    value.split('/').forEach((part, partIndex) => {
      if (partIndex) arg.append('/', document.createElement('wbr'));
      if (part) arg.append(el('span', 'project-mcp-seg', part));
    });
    code.append(arg);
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

const leftOut = '명령 없이 보낸 요청에는 연결하지 않습니다.';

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
    lead: `${lead} ${leftOut} 연결하기 전에는 어떤 실행에도 붙지 않습니다.`,
    approve: servers.length === 1 && local === 1 ? '이 명령으로 연결' : '이 설정으로 연결',
  };
}

// 다시 승인을 묻는 까닭입니다. 서버는 바뀐 것이 .mcp.json인지(config), 실행할 작업 폴더 안 파일인지(files) 알려 줍니다.
export function changedMessage(part) {
  return part === 'files'
    ? '.mcp.json은 그대로이지만 실행할 작업 폴더 안 파일이 승인 뒤 바뀌었거나, 이번에 처음 확인합니다. 아래 파일을 다시 확인하세요.'
    : '이전 설정을 보관하지 않아 바뀐 부분을 따로 표시할 수 없습니다. 아래 전체를 다시 확인하세요.';
}

// 명령·인자가 작업 폴더 안 파일을 가리킬 때 보여 줄 경고입니다. 해시로 묶은 범위와 묶지 못한 범위를 함께 밝힙니다.
export function localFilesShape(files = []) {
  if (!files.length) return null;
  const dirs = files.some(file => file.kind === 'dir');
  return {
    title: '작업 폴더 안 파일을 실행합니다. 에이전트가 고칠 수 있는 파일입니다.',
    items: files.map(file => (file.kind === 'dir' ? `${file.path}/ (폴더)` : file.path)),
    note: '아래 파일이 바뀌면 다시 묻습니다. 이 파일이 불러오는 다른 파일'
      + (dirs ? '과 폴더 안 내용' : '')
      + '은 확인하지 않으므로, 그쪽이 바뀌면 다시 묻지 않고 바뀐 코드가 실행됩니다.',
  };
}

// 경로를 적지 않고도 작업 폴더의 코드를 실행할 수 있는 서버에 보일 경고입니다. 서버는 서버별 까닭(reasons)을 알려 줍니다.
const opaqueReasonLabels = {
  script: '패키지 스크립트 실행 (package.json의 명령)',
  package: '작업 폴더에 설치된 같은 이름의 프로그램을 먼저 실행',
  module: '작업 폴더의 Python 모듈 실행',
  project: '프로젝트 설정 파일에 적힌 명령 실행',
  shell: '셸에 문자열로 넘긴 명령',
  inline: '명령줄에 적은 코드',
  folder: '폴더를 넘겨 그 안의 시작 파일 실행',
  env: '코드를 불러오는 환경 변수',
};
export function opaqueShape(opaque = []) {
  const rows = opaque.filter(item => item?.server && Array.isArray(item.reasons) && item.reasons.length);
  if (!rows.length) return null;
  return {
    title: '이 명령은 작업 폴더의 코드를 실행할 수 있고, 무엇이 실행되는지 Quorum이 확인하지 못합니다.',
    items: rows.map(item => `${item.server}: ${item.reasons.map(reason => opaqueReasonLabels[reason] || reason).join(' · ')}`),
    note: 'package.json처럼 확인할 수 있는 파일은 바뀌면 다시 묻지만, 그 파일이 실행하는 코드는 바뀌어도 다시 묻지 않습니다. 이 저장소를 믿을 수 있을 때만 연결하세요.',
  };
}

// 승인 대상이 모두 눈에 들어온 뒤에만 승인할 수 있습니다. 목록이 카드 안에서 넘치지 않으면 처음부터 승인할 수 있습니다.
// seen: 한 번이라도 끝까지 보인 서버 수, atEnd: 목록을 맨 아래까지 본 적이 있는지.
export function reviewGate({ total, seen, atEnd }) {
  if (atEnd || total < 1) return { ready: true, message: '' };
  return {
    ready: false,
    // "N개 중 M개"는 아직 다 보지 못한 서버가 있을 때만 씁니다. 서버는 다 보였지만 아래 내용이 남았으면 그렇게 말합니다.
    message: total > 1 && seen < total
      ? `서버 ${total}개 중 ${seen}개만 보입니다. 목록을 아래까지 확인하세요.`
      : '아래에 남은 내용이 있습니다. 목록을 끝까지 내려 확인하세요.',
  };
}

// 스크롤할 때마다 각 서버의 아래 끝 위치와 보이는 아래 끝을 받아, 한 번이라도 끝까지 보인 서버와 맨 아래 도달 여부를 기억합니다.
export function createReviewTracker(total) {
  const seen = new Set();
  let atEnd = false;
  return {
    update({ itemBottoms = [], viewBottom = 0, scrollHeight = 0 }) {
      // 화면에 없는 목록은 높이가 0입니다. 그동안은 아무것도 본 것으로 세지 않습니다.
      if (scrollHeight > 0) {
        itemBottoms.forEach((itemBottom, index) => { if (itemBottom <= viewBottom + 2) seen.add(index); });
        if (scrollHeight - viewBottom <= 4) atEnd = true;
      }
      return reviewGate({ total, seen: seen.size, atEnd });
    },
  };
}

const svgNs = 'http://www.w3.org/2000/svg';
function warningIcon() {
  const svg = document.createElementNS(svgNs, 'svg');
  svg.setAttribute('viewBox', '0 0 16 16');
  svg.setAttribute('width', '14');
  svg.setAttribute('height', '14');
  svg.setAttribute('aria-hidden', 'true');
  svg.setAttribute('class', 'project-mcp-warn-icon');
  const path = document.createElementNS(svgNs, 'path');
  path.setAttribute('d', 'M8 1.8 15 14H1L8 1.8Zm0 4.2v4m0 2v.01');
  path.setAttribute('fill', 'none');
  path.setAttribute('stroke', 'currentColor');
  path.setAttribute('stroke-width', '1.5');
  path.setAttribute('stroke-linecap', 'round');
  path.setAttribute('stroke-linejoin', 'round');
  svg.append(path);
  return svg;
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
    const card = el('div', info.changed ? 'mcp-permission project-mcp-card is-changed' : 'mcp-permission project-mcp-card');
    card.setAttribute('role', 'group');
    const shape = approvalShape(info.servers);

    // 제목·설명과 결정 버튼은 늘 보이고, 서버 목록만 카드 안에서 스크롤됩니다.
    const head = el('div', 'project-mcp-head');
    const titleRow = el('div', 'mcp-permission-title-row');
    const title = el('strong', 'project-mcp-title', info.changed ? '프로젝트 MCP 설정이 바뀌었습니다' : '이 프로젝트의 MCP 서버를 연결할까요?');
    title.id = 'project-mcp-title-' + roomId;
    card.setAttribute('aria-labelledby', title.id);
    titleRow.append(el('span', info.changed ? 'mcp-badge is-changed' : 'mcp-badge', info.changed ? '다시 승인 필요' : '승인 필요'), title);
    head.append(titleRow);
    if (info.changed) {
      const changed = el('p', 'project-mcp-changed');
      changed.append(warningIcon(), el('span', '', changedMessage(info.changedPart)));
      head.append(changed);
    }
    if (info.servers.length > 1) {
      const names = info.servers.map(server => (server.transport === 'stdio' ? server.name : `${server.name}(${addressLabel(server)} 주소)`)).join(', ');
      head.append(el('p', 'project-mcp-names', `서버 ${info.servers.length}개: ${names}`));
    }
    const lead = window.quorumNativeClassic === true
      ? `승인하면 이 프로젝트에서 /work, /team으로 요청하거나 계획을 승인한 실행에 아래 서버를 연결합니다. ${leftOut} 세션별 선택은 공용 MCP 설정에서 바꿀 수 있습니다. `
        + (info.servers.some(s => s.transport === 'stdio') ? '로컬 명령은 내 권한으로 실행됩니다. ' : '')
        + (info.servers.some(s => s.transport !== 'stdio') ? '등록된 주소로 요청을 보냅니다. ' : '')
        + '도구를 실행할 때 참여자별로 승인합니다. 계속 허용한 도구는 이 세션에서 앱을 종료할 때까지 다시 묻지 않습니다.'
      : shape.lead;
    head.append(el('p', 'project-mcp-lead', lead));

    // 목록은 키보드로도 스크롤할 수 있게 초점을 받습니다(Tab으로 들어와 ↓·PageDown).
    const scrollWrap = el('div', 'project-mcp-scroll-wrap');
    const scroll = el('div', 'project-mcp-scroll');
    scroll.tabIndex = 0;
    scroll.setAttribute('role', 'region');
    scroll.setAttribute('aria-label', `승인할 MCP 서버 목록, ${info.servers.length}개`);
    const fade = el('div', 'project-mcp-fade');
    fade.setAttribute('aria-hidden', 'true');
    fade.hidden = true;
    scrollWrap.append(scroll, fade);
    const opaque = opaqueShape(Array.isArray(info.opaque) ? info.opaque : []);
    if (opaque) {
      const box = el('div', 'project-mcp-local project-mcp-opaque');
      const heading = el('p', 'project-mcp-local-title');
      heading.append(warningIcon(), el('span', '', opaque.title));
      const rows = el('ul', 'project-mcp-local-list');
      for (const item of opaque.items) rows.append(el('li', '', item));
      box.append(heading, rows, el('p', 'project-mcp-local-note', opaque.note));
      scroll.append(box);
    }
    const local = localFilesShape(Array.isArray(info.localFiles) ? info.localFiles : []);
    if (local) {
      const box = el('div', 'project-mcp-local');
      const heading = el('p', 'project-mcp-local-title');
      heading.append(warningIcon(), el('span', '', local.title));
      const files = el('ul', 'project-mcp-local-list');
      for (const item of local.items) {
        const row = el('li');
        row.append(el('code', '', item));
        files.append(row);
      }
      box.append(heading, files, el('p', 'project-mcp-local-note', local.note));
      scroll.append(box);
    }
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
    const review = el('p', 'project-mcp-review');
    review.id = 'project-mcp-review-' + roomId;
    review.setAttribute('aria-live', 'polite');
    const error = el('p', 'form-error');
    error.setAttribute('role', 'alert');
    const actions = el('div', 'mcp-permission-actions');
    const tracker = createReviewTracker(info.servers.length);
    let gate = reviewGate({ total: info.servers.length, seen: 0, atEnd: false });
    async function decide(decision) {
      if (decision === 'approve' && !gate.ready) {
        // 아직 다 보지 않았으면 승인하지 않습니다. 목록을 대신 내리지 않고(두 번 누르기로 넘어가지 않게) 목록에 초점을 옮기고 이유를 다시 알립니다.
        scroll.focus({ preventScroll: true });
        review.textContent = '';
        review.textContent = gate.message;
        review.classList.remove('is-nudged');
        void review.offsetWidth;
        review.classList.add('is-nudged');
        return;
      }
      for (const control of actions.children) control.disabled = true;
      error.textContent = '';
      try {
        const next = await api(route(roomId) + '/project-mcp', { decision, hash: info.hash });
        if (current.roomId === roomId) render(roomId, next);
      } catch (failure) {
        error.textContent = failure.message;
        for (const control of actions.children) control.disabled = false;
        syncReview();
        if (failure.status === 409) refresh({ id: roomId, workspace: true });
      }
    }
    const reject = el('button', 'secondary', '연결하지 않기');
    reject.type = 'button';
    reject.addEventListener('click', () => decide('reject'));
    const approve = el('button', 'primary', shape.approve);
    approve.type = 'button';
    approve.addEventListener('click', () => decide('approve'));
    approve.setAttribute('aria-describedby', review.id);
    actions.append(reject, approve);
    foot.append(review, error, actions);
    card.append(head, scrollWrap, foot);
    container.replaceChildren(card);
    container.hidden = false;

    // 보인 서버를 세고, 맨 아래까지 본 뒤에 승인 단추를 켭니다. 한 번 켜지면 다시 끄지 않습니다.
    function syncReview() {
      const viewBottom = scroll.scrollTop + scroll.clientHeight;
      const itemBottoms = [...list.querySelectorAll('.project-mcp-item')].map(item => item.offsetTop + item.offsetHeight);
      gate = tracker.update({ itemBottoms, viewBottom, scrollHeight: scroll.scrollHeight });
      fade.hidden = scroll.scrollHeight - viewBottom <= 4;
      review.textContent = gate.message;
      review.hidden = !gate.message;
      approve.setAttribute('aria-disabled', String(!gate.ready));
      approve.classList.toggle('is-gated', !gate.ready);
    }
    syncReview();
    scroll.addEventListener('scroll', syncReview, { passive: true });
    current.observer?.disconnect();
    current.observer = new ResizeObserver(syncReview);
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
