// 작성창 파일 첨부, 대화의 첨부 파일 및 @멘션 자동완성 팝오버 컨트롤러입니다.
import { authUrl } from './api-client.js';
import { documentMimeType, maxAttachmentBytes, maxAttachments } from './attachment-types.js';
import { formatOutgoingWithCitations } from './citations-ui.js';

// 요청별 명령은 입력에만 남긴다. 다음 메시지나 다른 세션에는 선택 상태가 없다.
const shortcuts = [
  { name: 'plan', description: '실행 전 검토할 계획만 작성' },
  { name: 'discuss', description: '파일을 수정하지 않고 답변' },
  { name: 'team', description: '에이전트끼리 논의하고 협업' },
  { name: 'work', description: '작업 실행 요청' },
];
const consensusCommands = ['consensus', 'review', 'arch', 'redteam'];
const pipelineCommands = ['ship', 'heal-ci'];
// 브라우저를 함께 쓸 수 있는 방식입니다. 내장 명령은 이 방식을 고르는 것만 브라우저를 씁니다.
const computerModes = ['auto', 'discuss', 'team', 'work'];

// A chat approval may only narrow the current selection. Edited instructions
// must be submitted through the plan editor, which sends the edited text.
export function inlinePlanSelection(plan, displayedId, drafts) {
  if (plan?.status !== 'pending') return undefined;
  const taskIds = [];
  if (plan.id !== displayedId) return { planId: plan.id, taskIds };
  for (const task of plan.tasks || []) {
    const draft = drafts.get(task.id);
    if (!draft?.checked) continue;
    if (draft.instruction !== (task.instruction || '')) return { planId: plan.id, taskIds: [] };
    taskIds.push(task.id);
  }
  return { planId: plan.id, taskIds };
}

export function composerCommands(room, commands = [], taskId, readOnly = false) {
  const shared = taskId ? [] : commands.filter(c => c.builtIn || (!room.demo && room.workspace));
  const available = shortcuts.filter(c => !shared.some(s => s.name === c.name));
  return [...available, ...shared].filter(c =>
    (room.demo || room.workspace || !['work', 'team', 'plan', ...pipelineCommands].includes(c.name)) &&
    (!taskId || c.name === 'discuss' || (!readOnly && c.name === 'work')) &&
    (c.name !== 'plan' || room.plan?.status !== 'pending'));
}

// 검색 팔레트와 + 목록에서 명령을 바꿔도 본문과 절대 경로는 보존한다.
export function commandBodyStart(value, commands) {
  const prefix = /^\/([a-z0-9_-]+)(?:\s+|$)/iu.exec(value);
  if (!prefix) return 0;
  const name = prefix[1].toLowerCase();
  return commands.some(c => c.name === name) || consensusCommands.includes(name) ? prefix[0].length : 0;
}

// 서버가 원래 요청을 제공한 실행에만 허용한다. 답변 본문이나 축약된 실행 요약은 사용하지 않는다.
export function directWorkDraft(room, { busy, taskId, commands = [] } = {}) {
  const source = room?.directWorkDraft;
  const run = room?.run;
  if (!room?.id || !source?.runId || source.runId !== run?.id || run.status !== 'done' || run.requestedMode !== 'auto'
    || !['direct', 'answer'].includes(run.action) || run.awaitingReply || run.computerUse || run.write
    || busy || taskId || room.demo || !room.workspace || room.fullAccess !== true || room.nativeEditable !== true
    || room.computerUse || room.plan?.status === 'pending') return;
  const text = typeof source.text === 'string' && source.text.trim();
  if (!text || text.startsWith('/') || commands.some(c => c.name === 'work' && !c.builtIn)) return;
  const reply = room.messages?.findLast(item => item.runId === run.id && item.coordinator && !item.taskId);
  if (!reply?.id || reply.pending || reply.error || reply.interrupted || reply.computerUse) return;
  return { messageId: reply.id, runId: run.id, roomId: room.id, inline: run.action === 'direct', value: '/work ' + text };
}

// 협업·검증 필요 여부는 서버가 판단한다. 사용자가 직접 입력한 명령만 이번 요청에 한해 우선한다.
export function composerRequest(value, { room, taskId, commands = [], citations = [], override, readOnly } = {}) {
  const raw = value.trim();
  const restricted = taskId && (readOnly || (!room?.demo && !room?.workspace));
  // 사용자가 고른 이어가기 대상과 합의 재실행은 원래 범위를 유지한다.
  if (override) return {
    mode: restricted ? 'discuss' : override, text: formatOutgoingWithCitations(citations, raw),
    allowComputer: computerModes.includes(override),
  };
  const match = /^\/([a-z0-9_-]+)(?:\s+|$)/iu.exec(raw);
  const name = match?.[1].toLowerCase();
  const shortcut = shortcuts.find(c => c.name === name);
  const otherBuiltIn = !taskId && !shortcut
    && ([...consensusCommands, ...pipelineCommands].includes(name) || commands.some(c => c.builtIn && c.name === name));
  const projectCommand = !taskId && room?.workspace && commands.some(c => !c.builtIn && c.name === name);
  const mode = shortcut?.name || 'auto';
  const body = match ? raw.slice(match[0].length) : raw;
  if (shortcut) {
    if (taskId && ['plan', 'team'].includes(mode)) return { error: '받는 곳을 이 세션으로 바꾼 뒤 이 명령을 사용하세요.' };
    if (mode !== 'discuss' && !room?.demo && !room?.workspace) return { error: '프로젝트 폴더를 먼저 지정하세요.' };
    if (restricted && mode === 'work') return { error: '이 작업은 읽기 전용입니다. 수정하려면 읽기 전용을 해제하세요.' };
    if (mode === 'plan' && room?.plan?.status === 'pending') return { error: '검토 중인 계획을 먼저 확인하세요.' };
    if (!body && !projectCommand) return { error: '/' + name + ' 뒤에 요청 내용을 입력하세요.' };
    // 서버가 본문 첫 단어를 다시 명령으로 해석해 /discuss 또는 /plan을 무시하지 않게 한다.
    const nested = /^\/([a-z0-9_-]+)(?:\s+|$)/iu.exec(body)?.[1].toLowerCase();
    if (nested && (pipelineCommands.includes(nested) || consensusCommands.includes(nested) || shortcuts.some(s => s.name === nested))) {
      return { error: '메시지 하나에 명령 하나만 입력하세요.' };
    }
  }
  // 프로젝트 명령과 /review, /ship 등의 해석은 서버가 담당하므로 인용보다 앞에 둔다.
  const keepPrefix = match && (!shortcut || projectCommand) && !taskId;
  let text = shortcut && !projectCommand ? body : raw;
  if (citations.length) {
    if (keepPrefix) {
      // Only an explicit first option on the command line can request a push.
      const push = name === 'heal-ci' && /^\/\S+[ \t]+--push(?=\s|$)/u.exec(raw);
      const prefix = push ? push[0] : match[0];
      text = prefix.trim() + ' ' + formatOutgoingWithCitations(citations, raw.slice(prefix.length));
    } else {
      text = formatOutgoingWithCitations(citations, text || '첨부한 인용 · 터미널 출력을 확인해 주세요.');
    }
  }
  return {
    mode: restricted ? 'discuss' : mode, text,
    allowComputer: computerModes.includes(mode) && !otherBuiltIn,
    hint: shortcut?.description || '',
  };
}

// 보내기와 중단의 상태입니다. 실행 중의 보내기는 추가 지시를 전하므로 자리를 지키고, 중단은 그 앞에 따로 나타납니다.
export function sendControls({ opening, hasRoom, demo, running, stopping, sending, waiting, uploading, saving, text }) {
  if (opening) return { sendLabel: '메시지 보내기', sendDisabled: true, stopHidden: true, stopDisabled: true, stopLabel: '중단' };
  if (!hasRoom) return { sendLabel: '새 세션 시작', sendDisabled: false, stopHidden: true, stopDisabled: false, stopLabel: '중단' };
  const blocked = sending || waiting || uploading || saving;
  return {
    sendLabel: running && !demo ? '실행 중인 작업에 전달' : '메시지 보내기',
    sendDisabled: Boolean(blocked || (running && (demo || stopping || !text))),
    stopHidden: !running,
    stopDisabled: Boolean(stopping),
    stopLabel: stopping ? '멈추는 중' : '중단',
  };
}

// 보내기를 두 번 누른 손이 방금 나타난 중단까지 누르지 않도록, 나타난 직후의 클릭은 받지 않습니다.
const stopGuardMs = 600;
export const stopAccepts = (shownAt, now) => now - shownAt >= stopGuardMs;

// 실행 중에 보내는 추가 지시입니다. 붙여 둔 인용도 함께 보내고, 서버가 받지 않을 길이는 보내기 전에 알립니다.
const noteLimit = 2000;
export function runNote(draft, citations = []) {
  const text = formatOutgoingWithCitations(citations, draft.trim());
  return text.length > noteLimit
    ? { error: '추가 지시는 2,000자까지 보낼 수 있습니다. 지금은 ' + text.length.toLocaleString('ko-KR') + '자입니다.' }
    : { text };
}

export function permissionLabel({ readOnly, host, full, tests }) {
  if (readOnly) return '읽기 전용';
  if (host) return 'Mac에서 직접 실행';
  if (full) return '전체 권한';
  return tests ? '테스트·빌드 실행' : '기본 권한';
}

const permissionRows = [
  { key: 'allowTestShell', label: '테스트·빌드 실행', access: true },
  { key: 'autoReview', label: '다른 에이전트가 검토' },
  { key: 'parallelWorktrees', label: '작업 사본에서 동시에 진행' },
  // 이 설정이 없는 서버에서는 보이지 않습니다.
  { key: 'webSearch', label: 'Codex 웹 검색', optional: true, folderless: true },
];

function permissionNote({ room, host, remote, readOnly, locked, running, canLower }) {
  if (!room?.workspace) return '프로젝트 폴더를 지정하면 권한을 바꿀 수 있습니다.';
  if (readOnly) return '읽기 전용 프로젝트입니다. 에이전트가 파일을 고치거나 명령을 실행할 수 없습니다.';
  if (host) return 'Mac에서 직접 실행을 항상 허용하고 있습니다. 맨 아래 실행 환경에서 해제하세요.';
  if (remote) return '권한은 Quorum을 실행 중인 Mac에서만 바꿀 수 있습니다.';
  if (canLower && (room.fullAccess || room.allowTestShell)) return '실행 중에는 켜 둔 권한을 끌 수만 있습니다. 끄면 남은 단계부터 적용됩니다.';
  return locked || running ? '실행이 끝나면 바꿀 수 있습니다.' : '';
}

// 권한 메뉴입니다. 실행 중 화면이 새로 그려질 때마다 불리므로, 항목을 다시 만들지 않고 값만 바꿔 키보드 위치를 지킵니다.
// getState(): { room, sending, running, locked, readOnly, remote, host, hints }
export function createPermissionMenu({ $, node, menu, trigger, getState, save }) {
  const note = $('permission-menu-note'), howTo = menu.querySelector('[popovertarget="project-access"]'), environment = menu.querySelector('#open-preflight');
  const modes = menu.querySelectorAll('.permission-menu-item');
  const rows = permissionRows.map(row => {
    const item = node('button', 'permission-extra-item');
    item.type = 'button';
    item.setAttribute('role', 'menuitemcheckbox');
    item.append(node('span', 'permission-extra-label', row.label), node('span', 'switch-mark'));
    item.addEventListener('click', () => {
      if (item.getAttribute('aria-disabled') !== 'true') save({ [row.key]: !getState().room?.[row.key] });
    });
    return { ...row, item };
  });
  $('permission-menu-extras').append(...rows.map(row => row.item));

  // 꺼진 항목도 초점을 받아 까닭을 읽을 수 있게, disabled 대신 aria-disabled를 씁니다.
  const setItem = (item, checked, blocked) => {
    item.setAttribute('aria-checked', String(checked));
    item.setAttribute('aria-disabled', String(blocked));
  };

  function sync() {
    const state = getState();
    const { room, sending, running, readOnly, locked, host, hints } = state;
    const ready = Boolean(room) && !sending;
    const usable = ready && Boolean(room.workspace);
    const full = Boolean(room?.workspace && room.fullAccess);
    const label = permissionLabel({ readOnly, host, full, tests: room?.allowTestShell });
    // 실행 중에 호스트가 받는 변경은 켜 둔 권한을 끄는 것뿐입니다.
    const canLower = Boolean(running && hints && !state.remote && !host);
    trigger.hidden = !room || Boolean(room.demo);
    trigger.classList.toggle('is-on', full || Boolean(host));
    // 꼭 확인할 점검 항목은 메뉴를 열지 않아도 알 수 있게 단추에도 알립니다.
    const needsCheck = !environment.hidden && environment.classList.contains('needs-check');
    trigger.classList.toggle('needs-check', needsCheck);
    trigger.setAttribute('aria-label', '에이전트 권한: ' + label + (needsCheck ? ', ' + environment.textContent : ''));
    trigger.title = needsCheck ? environment.textContent : '에이전트 권한 바꾸기';
    $('composer-full-access-label').textContent = label;
    for (const item of modes) {
      const wantsFull = item.dataset.permission === 'full';
      setItem(item, full === wantsFull, !usable || Boolean(host) || (wantsFull && Boolean(locked)));
      if (hints) item.querySelector('.permission-menu-hint').textContent = hints[item.dataset.permission];
    }
    for (const row of rows) {
      row.item.hidden = Boolean(row.optional && typeof room?.[row.key] !== 'boolean');
      const on = Boolean(room?.[row.key]), held = running || (row.access && locked);
      setItem(row.item, on, !(row.folderless ? ready : usable) || Boolean(held && !(canLower && row.access && on)));
    }
    note.textContent = permissionNote({ ...state, canLower });
    note.hidden = !note.textContent;
    howTo.hidden = !readOnly;
  }

  const items = () => [howTo, ...modes, ...rows.map(row => row.item), environment].filter(item => !item.hidden);
  for (const item of modes) {
    item.addEventListener('click', () => {
      if (item.getAttribute('aria-disabled') === 'true') return;
      const fullAccess = item.dataset.permission === 'full';
      menu.hidePopover?.();
      trigger.focus();
      if (fullAccess !== Boolean(getState().room?.fullAccess)) save({ fullAccess });
    });
  }
  menu.addEventListener('toggle', event => {
    const open = event.newState === 'open';
    trigger.setAttribute('aria-expanded', String(open));
    if (open) (items().find(item => item.getAttribute('aria-checked') === 'true') || items()[0]).focus();
    else if (document.activeElement === document.body || menu.contains(document.activeElement)) trigger.focus();
  });
  menu.addEventListener('keydown', event => {
    const list = items();
    const index = list.indexOf(event.target.closest('[role^="menuitem"]'));
    const next = { ArrowDown: index + 1, ArrowUp: index - 1, Home: 0, End: list.length - 1 }[event.key];
    if (next === undefined) return;
    event.preventDefault();
    list[(next + list.length) % list.length].focus();
  });

  return { sync };
}

export function fileToBase64(file) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const res = String(reader.result || '');
      const comma = res.indexOf(',');
      resolve(comma >= 0 ? res.slice(comma + 1) : res);
    };
    reader.onerror = () => reject(reader.error || new Error('파일을 읽지 못했습니다.'));
    reader.readAsDataURL(file);
  });
}

const imageTypes = new Map([
  ['png', 'image/png'], ['jpg', 'image/jpeg'], ['jpeg', 'image/jpeg'], ['webp', 'image/webp'], ['gif', 'image/gif'],
]);

function uploadMimeType(file) {
  const ext = /\.([^.]+)$/u.exec(file.name)?.[1].toLowerCase();
  if (ext) return documentMimeType(file.name) || imageTypes.get(ext);
  // 클립보드의 이미지는 확장자가 없을 수 있습니다.
  if ([...imageTypes.values()].includes(file.type)) return file.type;
}

const attachmentErrors = new Map([
  ['MEDIA_FORMAT', '파일 형식과 내용을 확인해 주세요. 텍스트는 UTF-8로 저장해 주세요.'],
  ['MEDIA_SIZE', '파일당 6MB 이하로 첨부해 주세요.'],
  ['MEDIA_COUNT', `이미지와 문서를 합쳐 최대 ${maxAttachments}개까지 첨부할 수 있습니다.`],
  ['MEDIA_ID', '첨부 파일을 다시 선택해 주세요.'],
  ['MISSING_MEDIA', '첨부 파일을 찾을 수 없습니다. 원본을 다시 첨부해 주세요.'],
  ['MEDIA_IO', '파일을 처리하지 못했습니다. 다시 첨부해 주세요.'],
  ['DOCUMENT_LOCKED', '암호가 없는 문서를 첨부해 주세요.'],
  ['DOCUMENT_LIMIT', '문서 처리 한도를 넘었습니다. 필요한 부분만 나눠서 첨부해 주세요.'],
]);

export function attachmentErrorMessage(error) {
  if (error instanceof TypeError) return '연결을 확인한 뒤 다시 시도해 주세요.';
  return attachmentErrors.get(error.message) || error.message || attachmentErrors.get(error.code) || '파일을 다시 첨부해 주세요.';
}

// 이전 대화의 캡처는 파일 ID 없이 이미지 주소만 갖기도 합니다.
export function isDocumentAttachment(att) {
  return Boolean(documentMimeType(att.file));
}
// 글 없이 파일만 보낼 때 입력창이 대신 적는 글입니다. 요청 막대와 목록은 이 글 대신 파일 이름을 적습니다.
export const filesOnlyText = { document: '첨부 파일을 확인해 주세요.', image: '첨부 이미지를 확인해 주세요.' };

// 다운로드 확장자는 서버가 검증해 저장한 형식과 일치시킵니다.
function downloadName({ name, file }) {
  const base = String(name || file).split(/[\\/]/u).at(-1).replace(/[\p{Cc}\p{Cf}]/gu, '').trim() || file;
  return documentMimeType(base) === documentMimeType(file) ? base : base + file.slice(file.lastIndexOf('.'));
}

// 파일 이름은 사용자가 쓴 글이 아니므로 늘 인용(`…`)으로 넣습니다. 그러면 이름에 든 @에이전트나 $기술을 서버가 지시로 읽지 않습니다.
// 앞글에 닫지 않은 `가 있어도 인용으로 남도록, 이름과 앞글에 없는 너비를 고릅니다. 한 줄에서 짝이 맞는 `…`은 닫힌 것으로 봅니다.
const closedCode = /(?<![`\\])`(?!`)[^`\\\r\n"'“”‘’「」『』]+`(?!`)/gu;
const quoteMark = /["'“”‘’「」『』]/u;

function fileReference(name, before) {
  const open = before.replace(closedCode, ' ');
  // 줄바꿈이나 인용 머리말이 든 이름, 그리고 앞글의 `나 따옴표를 닫을 수 있는 이름은 권하지 않습니다.
  if (/\p{Cc}|\[(?:인용|터미널 출력)/u.test(name) || [/`/u, quoteMark].some(mark => mark.test(name) && mark.test(open))) return '';
  const used = (open + ' ' + name).match(/`+/gu) || [];
  let mark = '`';
  while (used.includes(mark)) mark += '`';
  const pad = /^`|`$/u.test(name) ? ' ' : '';
  return mark + pad + name + pad + mark;
}

export function createComposerExtras({
  $, node, button, svgIcon, statusText, openModal, api, route, keepDraft, draftScope,
  closeComposerTools, renderComposer, showAppToast, people, enabledAgentIds, getRoom, isOpening, getComposerTaskId,
  getCommands = () => [], isTaskReadOnly = () => false, isRunning, isSending, setComposerError, onPinLocation,
}) {
  // 보내기를 기다리는 첨부는 세션마다 따로 둡니다. 다른 세션을 보고 와도 쓰던 글과 함께 남아 있습니다.
  const waiting = new Map();
  const uploading = new Set();
  const waitingIn = roomId => waiting.get(roomId) || [];
  let mentionState = null;
  let fileListCache = { roomId: '', files: [], fetchedAt: 0 };
  let modalState = { src: '', title: '첨부 이미지', peerImages: [], compare: false, pinMode: false, beforeImg: null, afterImg: null };

  function renderCompareCanvas() {
    const canvas = $('image-compare-canvas');
    const slider = $('image-compare-slider');
    if (!canvas || !slider || !modalState.beforeImg || !modalState.afterImg) return;
    const before = modalState.beforeImg;
    const after = modalState.afterImg;
    const w = Math.max(before.naturalWidth || 0, after.naturalWidth || 0, 640);
    const h = Math.max(before.naturalHeight || 0, after.naturalHeight || 0, 360);
    if (canvas.width !== w || canvas.height !== h) {
      canvas.width = w;
      canvas.height = h;
    }
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.clearRect(0, 0, w, h);
    ctx.drawImage(after, 0, 0, w, h);
    const ratio = Math.max(0, Math.min(100, Number(slider.value) || 50)) / 100;
    const splitX = Math.round(w * ratio);
    ctx.save();
    ctx.beginPath();
    ctx.rect(0, 0, splitX, h);
    ctx.clip();
    ctx.drawImage(before, 0, 0, w, h);
    ctx.restore();
    ctx.fillStyle = '#ffffff';
    ctx.fillRect(Math.max(0, splitX - 1), 0, 3, h);
    ctx.beginPath();
    ctx.arc(splitX, Math.round(h / 2), 14, 0, Math.PI * 2);
    ctx.fillStyle = '#0f172a';
    ctx.fill();
    ctx.lineWidth = 2;
    ctx.strokeStyle = '#ffffff';
    ctx.stroke();
  }

  function syncImageModalUi() {
    const img = $('image-dialog-img');
    const compareWrap = $('image-compare-wrap');
    const compareBtn = $('image-compare-toggle');
    const pinBtn = $('image-pin-toggle');
    const pinHint = $('image-pin-hint');
    const hasPair = modalState.peerImages.length >= 2;
    if (!hasPair) modalState.compare = false;
    if (compareBtn) {
      compareBtn.hidden = !hasPair;
      compareBtn.classList.toggle('is-active', modalState.compare);
      compareBtn.textContent = modalState.compare ? '단일 보기' : '전후 비교';
    }
    if (img) {
      img.hidden = modalState.compare;
      img.classList.toggle('is-pin-target', modalState.pinMode);
    }
    if (compareWrap) compareWrap.hidden = !modalState.compare;
    if (pinBtn) {
      pinBtn.classList.toggle('is-active', modalState.pinMode);
      pinBtn.setAttribute('aria-pressed', String(modalState.pinMode));
    }
    if (pinHint) pinHint.hidden = !modalState.pinMode;
  }

  function loadCompareImages() {
    if (modalState.peerImages.length < 2) return;
    const first = modalState.peerImages[0];
    const last = modalState.peerImages.at(-1);
    const before = new Image();
    const after = new Image();
    let loaded = 0;
    const onLoad = () => {
      loaded += 1;
      if (loaded >= 2) {
        modalState.beforeImg = before;
        modalState.afterImg = after;
        renderCompareCanvas();
      }
    };
    before.onload = onLoad;
    after.onload = onLoad;
    before.src = authUrl(first.url || first.src || '');
    after.src = authUrl(last.url || last.src || '');
  }

  $('image-compare-toggle')?.addEventListener('click', () => {
    if (modalState.peerImages.length < 2) return;
    modalState.compare = !modalState.compare;
    syncImageModalUi();
    if (modalState.compare) loadCompareImages();
  });

  $('image-compare-slider')?.addEventListener('input', () => renderCompareCanvas());

  $('image-pin-toggle')?.addEventListener('click', () => {
    modalState.pinMode = !modalState.pinMode;
    syncImageModalUi();
  });

  function handlePinClick(event) {
    if (!modalState.pinMode) return;
    const rect = event.currentTarget.getBoundingClientRect();
    if (!rect.width || !rect.height) return;
    const xPct = Math.max(0, Math.min(100, Math.round(((event.clientX - rect.left) / rect.width) * 100)));
    const yPct = Math.max(0, Math.min(100, Math.round(((event.clientY - rect.top) / rect.height) * 100)));
    modalState.pinMode = false;
    syncImageModalUi();
    $('image-dialog')?.close();
    onPinLocation?.({ xPct, yPct, title: modalState.title || '스크린샷' });
  }

  $('image-dialog-img')?.addEventListener('click', handlePinClick);
  $('image-compare-canvas')?.addEventListener('click', handlePinClick);

  function openImageModal(src, title, { peerImages = [], compare = false } = {}) {
    const dialog = $('image-dialog');
    const img = $('image-dialog-img');
    if (!dialog || !img || !src) return;
    const peers = Array.isArray(peerImages) ? peerImages.filter(item => item && (item.url || item.src)) : [];
    modalState = {
      src,
      title: title || '첨부 이미지',
      peerImages: peers,
      compare: Boolean(compare && peers.length >= 2),
      pinMode: false,
      beforeImg: null,
      afterImg: null,
    };
    img.src = authUrl(src);
    img.alt = title || '첨부 이미지 미리보기';
    statusText($('image-dialog-title'), title || '첨부 이미지');
    syncImageModalUi();
    openModal(dialog);
    if (modalState.compare) loadCompareImages();
  }

  function documentButton(att) {
    // 기록에 담긴 URL은 인증 헤더를 보낼 대상으로 쓰지 않습니다.
    const url = route() + '/attachments/' + encodeURIComponent(att.file);
    const name = downloadName(att);
    const btn = button('message-attachment-btn document-download', undefined, async () => {
      btn.disabled = true;
      try {
        const file = await api(url, undefined, { responseType: 'blob' });
        const link = node('a');
        link.download = name;
        link.href = URL.createObjectURL(file);
        try { link.click(); }
        finally { setTimeout(() => URL.revokeObjectURL(link.href), 1000); }
      } catch (error) {
        showAppToast({ kind: 'error', title: '파일을 다운로드하지 못했습니다.', body: error.status === 404
          ? attachmentErrors.get('MISSING_MEDIA') : '연결을 확인한 뒤 다시 시도해 주세요.' });
      } finally {
        btn.disabled = false;
      }
    });
    btn.title = name;
    btn.setAttribute('aria-label', name + ' 다운로드');
    btn.append(node('span', 'attachment-name', name), node('span', 'download-action', '다운로드'));
    return btn;
  }

  // 앞선 메시지의 파일을 호스트가 함께 전달하면, 새로 보낸 파일과 섞이지 않게 접어 둡니다.
  function messageAttachmentNodes(attachList) {
    const earlier = attachList.filter(att => att.carried);
    if (!earlier.length) return attachmentNodes(attachList);
    const folded = node('details', 'attachments-carried');
    folded.append(node('summary', 'disclosure', '함께 전달한 이전 파일 ' + earlier.length + '개'), ...attachmentNodes(earlier));
    return [...attachmentNodes(attachList.filter(att => !att.carried)), folded];
  }

  function attachmentNodes(attachList) {
    const peerImages = attachList.filter(att => !isDocumentAttachment(att)).map(att => ({
      url: att.url || (route() + '/attachments/' + encodeURIComponent(att.file)),
      name: att.name || '첨부 이미지',
    }));
    const nodes = attachList.map(att => {
      if (isDocumentAttachment(att)) return documentButton(att);
      const url = att.url || (route() + '/attachments/' + encodeURIComponent(att.file));
      const btn = button('message-attachment-btn', undefined, () => openImageModal(url, att.name, { peerImages }));
      btn.title = att.name || '첨부 이미지';
      btn.setAttribute('aria-label', (att.name || '첨부 이미지') + ' 크게 보기');
      const img = node('img', 'message-attachment-img');
      img.src = authUrl(url);
      img.alt = att.name || '첨부 이미지';
      img.loading = 'eager';
      img.addEventListener('error', () => {
        if (img.dataset.retry) {
          btn.append(node('span','attachment-error','미리보기 실패 · 눌러서 다시 열기'));
          return;
        }
        img.dataset.retry = '1';
        img.src = authUrl(url + (url.includes('?') ? '&' : '?') + 'retry=1');
      });
      btn.append(img);
      return btn;
    });
    if (peerImages.length >= 2) {
      nodes.push(button('quiet-button message-compare-btn', '전후 비교', () => openImageModal(peerImages.at(-1).url, peerImages.at(-1).name, { peerImages, compare: true })));
    }
    return nodes;
  }

  function renderAttachmentsStrip() {
    const strip = $('composer-attachments');
    const draft = $('draft');
    if (!strip) return;
    const room = getRoom();
    const attachments = waitingIn(room?.id);
    const show = Boolean(room && !room.demo && !getComposerTaskId() && attachments.length);
    strip.hidden = !show;
    const key = show ? JSON.stringify(attachments.map(a => a.file)) : '';
    if (draft) draft.required = !show;
    if (strip.dataset.files === key) return;
    strip.dataset.files = key;
    if (!show) {
      strip.replaceChildren();
      return;
    }
    strip.replaceChildren(...attachments.map(att => {
      const chip = node('div', 'attachment-chip');
      if (isDocumentAttachment(att)) {
        const kind = node('span', 'attachment-kind', att.file.split('.').at(-1).toUpperCase());
        kind.setAttribute('aria-hidden', 'true');
        chip.append(kind);
      } else {
        const preview = button('attachment-thumb', undefined, () => openImageModal(att.url, att.name));
        preview.setAttribute('aria-label', att.name + ' 크게 보기');
        const img = node('img');
        img.src = authUrl(att.url);
        img.alt = att.name;
        preview.append(img);
        chip.append(preview);
      }
      const label = node('span', 'attachment-name', att.name);
      label.title = att.name;
      const removeBtn = button('attachment-remove', undefined, () => {
        waiting.set(room.id, waitingIn(room.id).filter(item => item !== att));
        renderAttachmentsStrip();
        renderComposer();
      });
      removeBtn.dataset.press = 'repeat';
      removeBtn.append(svgIcon('close'));
      removeBtn.setAttribute('aria-label', att.name + ' 첨부 제거');
      chip.append(label, removeBtn);
      return chip;
    }));
  }

  function attachmentBlocker() {
    const room = getRoom();
    if (isOpening?.()) return '대화를 불러온 뒤 첨부하세요.';
    if (!room || room.demo) return '이 세션에는 파일을 첨부할 수 없습니다. 새 세션에서 첨부하세요.';
    if (getComposerTaskId()) return '작업에는 파일을 첨부할 수 없습니다. 받는 곳을 이 세션으로 바꾼 뒤 첨부하세요.';
    if (uploading.has(room.id)) return '업로드가 끝나면 파일을 추가해 주세요.';
    if (isRunning() || isSending()) return '진행 중인 요청이 끝나면 파일을 첨부해 주세요.';
    return '';
  }

  async function uploadFiles(fileList) {
    const files = [...(fileList || [])];
    if (!files.length) return;
    const blocked = attachmentBlocker();
    setComposerError(blocked);
    if (blocked) {
      renderComposer();
      return;
    }
    // 올리는 사이에 다른 세션을 열어도 고른 파일은 고른 세션에 모두 올립니다.
    const { id: roomId, name: roomName } = getRoom();
    uploading.add(roomId);
    const errors = [];
    renderComposer();
    try {
      for (const file of files) {
        if (waitingIn(roomId).length >= maxAttachments) {
          errors.push(attachmentErrors.get('MEDIA_COUNT'));
          break;
        }
        const name = file?.name || 'screenshot.png';
        const mimeType = file && uploadMimeType(file);
        if (!mimeType) {
          errors.push(file ? name + ' · 지원하지 않는 형식입니다. 이미지나 PDF, 한글, Office 문서 등을 선택해 주세요.' : '파일을 읽지 못했습니다. 다시 선택해 주세요.');
          continue;
        }
        if (!file.size || file.size > maxAttachmentBytes) {
          errors.push(name + ' · ' + (file.size ? attachmentErrors.get('MEDIA_SIZE') : '내용이 있는 파일을 선택해 주세요.'));
          continue;
        }
        try {
          const dataBase64 = await fileToBase64(file);
          const uploaded = await api(route(roomId) + '/attachments', { name, mimeType, dataBase64 });
          if (!uploaded?.file) throw new Error('MEDIA_ID');
          waiting.set(roomId, [...waitingIn(roomId), {
            file: uploaded.file,
            name: uploaded.name || name,
            mimeType: uploaded.mimeType || mimeType,
            url: uploaded.url,
          }]);
        } catch (error) {
          errors.push(name + ' · ' + attachmentErrorMessage(error));
          if (error.status === 401 || error.status === 403) break;
        }
      }
    } finally {
      uploading.delete(roomId);
      if (errors.length) {
        const problem = errors.length > 1 ? '첨부 오류 ' + errors.length + '건 · ' + errors[0] : errors[0];
        if (getRoom()?.id === roomId) setComposerError(problem);
        else showAppToast({ kind: 'error', title: `‘${roomName}’에 첨부하지 못한 파일이 있습니다`, body: problem });
      }
      renderAttachmentsStrip();
      renderComposer();
    }
  }

  function hideMentionPopover() {
    mentionState = null;
    for (const name of ['role', 'aria-expanded', 'aria-activedescendant']) $('draft').removeAttribute(name);
    const pop = $('mention-popover');
    if (!pop) return;
    pop.hidden = true;
    pop.replaceChildren();
  }

  function applyMentionSelection(index) {
    if (!mentionState || !mentionState.items[index]) return false;
    const item = mentionState.items[index];
    const draft = $('draft');
    const value = draft.value;
    const before = value.slice(0, mentionState.start);
    const after = value.slice(mentionState.end);
    const inserted = item.value + ' ';
    draft.value = before + inserted + after;
    const nextPos = before.length + inserted.length;
    const room = getRoom();
    if (room) keepDraft(draftScope(room.id, getComposerTaskId()), draft.value);
    hideMentionPopover();
    draft.focus();
    draft.setSelectionRange(nextPos, nextPos);
    if (item.kind === 'command') draft.dispatchEvent(new Event('input'));
    return true;
  }

  function renderMentionPopover() {
    if (!mentionState?.items.length) return hideMentionPopover();
    const pop = $('mention-popover');
    pop.hidden = false;
    // 입력칸은 목록이 열린 동안에만 콤보 상자입니다. 평소에는 여러 줄 입력칸으로 읽혀야 합니다.
    $('draft').setAttribute('role', 'combobox');
    $('draft').setAttribute('aria-expanded', 'true');
    pop.replaceChildren(...mentionState.items.map((item, idx) => {
      const active = idx === mentionState.activeIndex;
      const option = button('mention-option' + (active ? ' is-active' : ''), undefined, () => applyMentionSelection(idx));
      option.id = 'suggestion-' + idx;
      option.setAttribute('role', 'option');
      option.setAttribute('aria-selected', String(active));
      if (item.kind === 'agent') {
        const mark = node('span', 'tiny-mark ' + item.id, people[item.id].mark);
        mark.setAttribute('aria-hidden', 'true');
        option.append(mark, node('span', 'mention-option-kind', '에이전트'), node('span', 'mention-option-path', item.value));
      } else if (item.kind === 'command') {
        option.append(node('span', 'mention-option-kind', '명령'), node('span', 'mention-option-path', item.label + (item.meta ? ' — ' + item.meta : '')));
      } else {
        option.append(node('span', 'mention-option-kind', '파일'), node('span', 'mention-option-path', item.label));
      }
      return option;
    }));
    const active = pop.children[mentionState.activeIndex];
    $('draft').setAttribute('aria-activedescendant', active.id);
    active.scrollIntoView({ block: 'nearest' });
  }

  async function refreshMentionPopover({ browse = false } = {}) {
    const draft = $('draft');
    const room = getRoom();
    if (!draft || !room) {
      hideMentionPopover();
      return;
    }
    const pos = draft.selectionStart ?? draft.value.length;
    const headText = draft.value.slice(0, pos);
    const slashMatch = !isRunning() && (browse ? '/' : headText).match(/^\/([^\s/]*)$/);
    if (slashMatch) {
      const qCmd = (slashMatch[1] || '').toLowerCase();
      const taskId = getComposerTaskId();
      const allCmds = composerCommands(room, getCommands(), taskId, isTaskReadOnly(taskId));
      const cmds = allCmds
        .filter(c => !qCmd || c.name.includes(qCmd) || (c.description || '').toLowerCase().includes(qCmd))
        .map(c => ({ kind: 'command', value: '/' + c.name, label: '/' + c.name, meta: c.description || '' }));
      if (!cmds.length) {
        hideMentionPopover();
        return;
      }
      const end = browse ? commandBodyStart(draft.value, allCmds) : pos;
      mentionState = { start: 0, end, query: qCmd, items: cmds, activeIndex: 0 };
      renderMentionPopover();
      return;
    }
    const match = !getComposerTaskId() && headText.match(/(?:^|\s)(@([^\s@]*))$/);
    if (!match) {
      hideMentionPopover();
      return;
    }
    const token = match[1];
    const query = match[2] || '';
    const start = pos - token.length;
    const end = pos;
    const qLower = query.toLowerCase();

    const activeIds = enabledAgentIds();
    const agentItems = activeIds
      .filter(id => !qLower || people[id].name.toLowerCase().includes(qLower) || id.includes(qLower) || people[id].product.toLowerCase().includes(qLower))
      .map(id => ({ kind: 'agent', id, value: '@' + people[id].name, label: '@' + people[id].name, meta: people[id].product }));

    let fileItems = [];
    if (!room.demo && room.workspace) {
      const now = Date.now();
      const roomId = room.id;
      let files = fileListCache.roomId === roomId && now - fileListCache.fetchedAt < 5000 ? fileListCache.files : null;
      if (!files) {
        try {
          const res = await api(route(roomId) + '/files' + (query ? '?q=' + encodeURIComponent(query) : ''));
          if (getRoom()?.id !== roomId) return;
          files = res.files || [];
          if (!query) fileListCache = { roomId, files, fetchedAt: Date.now() };
        } catch {
          files = [];
        }
      } else if (query) {
        files = files.filter(f => f.toLowerCase().includes(qLower));
      }
      const before = draft.value.slice(0, start);
      fileItems = files.map(name => ({ kind: 'file', value: fileReference(name, before), label: name })).filter(item => item.value).slice(0, 10);
    }

    const currentPos = draft.selectionStart ?? draft.value.length;
    if (draft.value.slice(0, currentPos) !== headText) return;
    const items = [...agentItems, ...fileItems].slice(0, 12);
    if (!items.length) {
      hideMentionPopover();
      return;
    }
    mentionState = { start, end, query, items, activeIndex: 0 };
    renderMentionPopover();
  }

  function handleDraftKeydown(event) {
    if (!mentionState || $('mention-popover').hidden || event.isComposing || event.keyCode === 229) return false;
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      mentionState.activeIndex = (mentionState.activeIndex + 1) % mentionState.items.length;
      renderMentionPopover();
      return true;
    }
    if (event.key === 'ArrowUp') {
      event.preventDefault();
      mentionState.activeIndex = (mentionState.activeIndex - 1 + mentionState.items.length) % mentionState.items.length;
      renderMentionPopover();
      return true;
    }
    if (event.key === 'Enter' || event.key === 'Tab') {
      event.preventDefault();
      applyMentionSelection(mentionState.activeIndex);
      return true;
    }
    if (event.key === 'Escape') {
      event.preventDefault();
      hideMentionPopover();
      return true;
    }
    return false;
  }

  $('show-commands')?.addEventListener('click', () => {
    closeComposerTools();
    $('draft').focus();
    refreshMentionPopover({ browse: true });
  });

  $('attach-image-btn')?.addEventListener('click', () => {
    closeComposerTools();
    if (attachmentBlocker()) return;
    $('attach-file-input')?.click();
  });

  $('attach-file-input')?.addEventListener('change', event => {
    const input = event.currentTarget;
    if (input.files?.length) uploadFiles(input.files);
    input.value = '';
  });

  function handleDraftPaste(event) {
    const data = event.clipboardData;
    const files = data?.files?.length ? data.files : [...(data?.items || [])]
      .filter(item => item.kind === 'file').map(item => item.getAsFile());
    if (!files.length) return;
    event.preventDefault();
    return uploadFiles(files);
  }

  $('draft').addEventListener('blur', () => {
    setTimeout(() => {
      if (document.activeElement === $('draft') || document.activeElement?.closest('#mention-popover')) return;
      hideMentionPopover();
    }, 120);
  });

  const composerForm = $('composer');
  if (composerForm) {
    let dragDepth = 0;
    const draggingFiles = event => event.dataTransfer?.types?.includes('Files');
    composerForm.addEventListener('dragenter', event => {
      if (!draggingFiles(event)) return;
      event.preventDefault();
      if (attachmentBlocker()) return;
      dragDepth += 1;
      composerForm.classList.add('is-drag-over');
    });
    composerForm.addEventListener('dragover', event => {
      if (!draggingFiles(event)) return;
      event.preventDefault();
      if (attachmentBlocker()) {
        event.dataTransfer.dropEffect = 'none';
        return;
      }
      event.dataTransfer.dropEffect = 'copy';
      composerForm.classList.add('is-drag-over');
    });
    composerForm.addEventListener('dragleave', () => {
      dragDepth = Math.max(0, dragDepth - 1);
      if (!dragDepth) composerForm.classList.remove('is-drag-over');
    });
    composerForm.addEventListener('drop', event => {
      dragDepth = 0;
      composerForm.classList.remove('is-drag-over');
      if (!draggingFiles(event)) return;
      event.preventDefault();
      return uploadFiles(event.dataTransfer.files);
    });
  }

  return {
    openImageModal,
    renderAttachmentsStrip,
    messageAttachmentNodes,
    uploadFiles,
    hideMentionPopover,
    refreshMentionPopover,
    handleDraftKeydown,
    handleDraftPaste,
    isUploading: () => uploading.has(getRoom()?.id),
    getOutgoingAttachments: () => waitingIn(getRoom()?.id).map(({ file, name, mimeType }) => ({ file, name, mimeType })),
    clearAttachments: (roomId = getRoom()?.id) => {
      waiting.delete(roomId);
      renderAttachmentsStrip();
    },
    resetRoom: () => {
      fileListCache = { roomId: '', files: [], fetchedAt: 0 };
      hideMentionPopover();
      renderAttachmentsStrip();
    },
  };
}
