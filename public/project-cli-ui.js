// 프로젝트 폴더의 Claude 설정(.claude/settings.json, settings.local.json) 확인 카드입니다.
// 설정이 실행하는 명령과 미리 허용하는 작업을 보여 주고, 고른 답은 그 내용(해시)에만 적용됩니다.
import { createReviewTracker } from './project-mcp-ui.js';

function el(tag, className, text) {
  const item = document.createElement(tag);
  if (className) item.className = className;
  if (text !== undefined) item.textContent = text;
  return item;
}

const kept = 'CLAUDE.md와 AGENTS.md는 그대로 읽습니다.';
const uses = '사용하면 Claude가 작업할 때 아래 명령이 이 Mac에서 내 권한으로 실행될 수 있습니다.';

// 상태마다 카드의 제목, 설명, 고를 수 있는 답이 다릅니다.
export function settingsShape(info = {}) {
  const shapes = {
    pending: {
      badge: info.changed ? '다시 확인 필요' : '확인 필요',
      title: info.changed ? '프로젝트의 Claude 설정이 바뀌었습니다' : '이 프로젝트의 Claude 설정을 사용할까요?',
      lead: `지금은 이 설정 없이 작업합니다. ${kept} ${uses}`,
      choices: ['reject', 'approve'],
    },
    approved: {
      title: '이 프로젝트의 Claude 설정',
      lead: '지금 사용하고 있습니다. 내용이 바뀌면 다시 묻습니다. 사용하지 않기로 바꾸면 다음 작업부터 적용됩니다.',
      choices: ['reject'],
    },
    rejected: {
      title: '이 프로젝트의 Claude 설정',
      lead: `지금은 이 설정 없이 작업합니다. ${kept} ${uses}`,
      choices: ['approve'],
    },
  };
  return info.files?.length ? shapes[info.status] || null : null;
}

// 파일마다 무엇이 실행되고 허용되는지 먼저 보여 주고, 전체 내용은 접어 둡니다.
export function fileSections(file) {
  return [
    ['Claude가 스스로 실행하는 명령', file.commands],
    ['묻지 않고 허용하는 작업', file.allows],
    ['그 밖의 항목', file.others?.length ? [file.others.join(', ')] : []],
  ].filter(([, lines]) => lines?.length);
}

// 긴 명령도 잘리지 않게 줄을 바꿔 보여 줍니다.
function codeBlock(text) {
  const block = el('pre', 'project-mcp-command');
  block.append(el('code', 'project-mcp-arg is-long', text));
  return block;
}

function fileItem(file) {
  const item = el('li', 'project-mcp-item');
  item.append(el('strong', 'project-mcp-name', file.path));
  for (const [label, lines] of fileSections(file)) {
    item.append(el('span', 'field-hint', label), codeBlock(lines.join('\n')));
  }
  if (file.starts?.length) {
    item.append(el('p', 'field-hint', `${file.starts.join(', ')} 파일이 바뀌어도 다시 묻습니다. 이 파일이 불러오는 다른 파일은 확인하지 못합니다.`));
  }
  const whole = el('details');
  whole.append(el('summary', '', '파일 내용 보기'), codeBlock(file.text));
  item.append(whole);
  return item;
}

export function createProjectCliController({ api, container, route, settled }) {
  let roomId = '';
  // 이미 고른 설정은 실행 환경에서 열었을 때만 다시 보여 줍니다.
  let opened = false;
  let observer = null;

  function hide() {
    opened = false;
    observer?.disconnect();
    container.hidden = true;
    container.replaceChildren();
    container.dataset.signature = '';
  }

  function finish() {
    hide();
    settled();
  }

  function render(info, notice = '') {
    const shape = settingsShape(info);
    if (!shape || (info.status !== 'pending' && !opened)) {
      hide();
      return;
    }
    container.classList.toggle('is-opened', opened);
    const signature = [roomId, info.status, info.hash].join(':');
    if (container.dataset.signature === signature && !container.hidden) return;
    container.dataset.signature = signature;

    const title = el('strong', 'project-mcp-title', shape.title);
    title.id = 'project-cli-title';
    const titleRow = el('div', 'mcp-permission-title-row');
    if (shape.badge) titleRow.append(el('span', 'mcp-badge', shape.badge));
    titleRow.append(title);
    const head = el('div', 'project-mcp-head');
    head.append(titleRow, el('p', 'project-mcp-lead', shape.lead));

    const list = el('ul', 'project-mcp-list');
    list.append(...info.files.map(fileItem));
    const scroll = el('div', 'project-mcp-scroll');
    scroll.tabIndex = 0;
    scroll.setAttribute('role', 'region');
    scroll.setAttribute('aria-label', 'Claude 설정 내용');
    scroll.append(list);

    const foot = decisions(info, shape, scroll, notice);
    const card = el('div', info.changed ? 'mcp-permission project-mcp-card is-changed' : 'mcp-permission project-mcp-card');
    card.setAttribute('role', 'group');
    card.setAttribute('aria-labelledby', title.id);
    card.append(head, scroll, foot.element);
    container.replaceChildren(card);
    container.hidden = false;
    observer?.disconnect();
    observer = new ResizeObserver(foot.sync);
    observer.observe(scroll);
  }

  function decisions(info, shape, scroll, notice) {
    const element = el('div', 'project-mcp-foot');
    const review = el('p', 'project-mcp-review');
    review.hidden = true;
    review.setAttribute('aria-live', 'polite');
    const error = el('p', 'form-error', notice);
    error.setAttribute('role', 'alert');
    const actions = el('div', 'mcp-permission-actions');
    const button = (label, css, run) => {
      const control = el('button', css, label);
      control.type = 'button';
      control.addEventListener('click', run);
      actions.append(control);
      return control;
    };
    // 실행될 명령이 아래에 가려져 있으면 끝까지 본 뒤에만 사용할 수 있습니다.
    const tracker = createReviewTracker(1);
    let gate = { ready: false, message: '' };
    const send = async decision => {
      if (decision === 'approve' && !gate.ready) {
        scroll.focus({ preventScroll: true });
        review.classList.add('is-nudged');
        return;
      }
      for (const control of actions.children) control.disabled = true;
      const failure = await decide(decision, info);
      if (!failure) return;
      for (const control of actions.children) control.disabled = false;
      error.textContent = failure;
    };
    if (info.status !== 'pending') button('닫기', 'secondary', finish);
    if (shape.choices.includes('reject')) button('사용하지 않기', 'secondary', () => send('reject'));
    const approve = shape.choices.includes('approve') ? button('이 설정 사용', 'primary', () => send('approve')) : null;
    element.append(review, error, actions);

    const sync = () => {
      if (!approve) return;
      gate = tracker.update({ viewBottom: scroll.scrollTop + scroll.clientHeight, scrollHeight: scroll.scrollHeight });
      review.textContent = gate.message;
      review.hidden = gate.ready;
      approve.setAttribute('aria-disabled', String(!gate.ready));
      approve.classList.toggle('is-gated', !gate.ready);
    };
    scroll.addEventListener('scroll', sync, { passive: true });
    return { element, sync };
  }

  // 답을 저장하지 못한 까닭을 돌려줍니다. 그 사이 내용이 바뀌었으면 새 내용으로 다시 그립니다.
  async function decide(decision, info) {
    const asked = roomId;
    try {
      await api(route(asked) + '/project-cli', { decision, hash: info.hash });
      if (roomId === asked) finish();
      return '';
    } catch (failure) {
      if (roomId === asked && failure.status === 409) await load(failure.message);
      return failure.message;
    }
  }

  async function load(notice) {
    const asked = roomId;
    try {
      const info = await api(route(asked) + '/project-cli');
      if (roomId === asked) render(info, notice);
    } catch {
      if (roomId === asked) hide();
    }
  }

  // 방을 열 때, 실행이 끝났을 때, 폴더를 바꿨을 때 부릅니다. Claude가 참여하지 않는 방에는 묻지 않습니다.
  async function refresh(room) {
    const takesPart = !room?.enabledAgents?.length || room.enabledAgents.includes('claude');
    const next = room?.workspace && !room.demo && takesPart ? room.id : '';
    if (next !== roomId) hide();
    roomId = next;
    if (roomId) await load();
  }

  async function open(room) {
    opened = true;
    roomId = room.id;
    await load();
    container.querySelector('.project-mcp-scroll')?.focus();
  }

  return { refresh, open };
}
