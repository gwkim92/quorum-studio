// 변경 내용을 보고 하는 일입니다: 줄마다 의견 남기기, 되돌리거나 커밋할 파일 고르기.
import { changeLabel, countNodes, pathNode } from './diff.js';
import { ownWords, quoteText } from './ui-format.js';

export function isTestFilePath(filePath) {
  return /(\.(test|spec)\.[^./\\]+$|[\\/]__tests__[\\/]|^tests?[\\/])/iu.test(String(filePath || ''));
}

export function formatDiffReviewPrompt(comments) {
  const list = Array.isArray(comments) ? comments.filter(c => c && c.path && c.note) : [];
  if (!list.length) return '';
  // 파일 이름과 코드는 인용으로 두고 의견만 사용자의 말로 적습니다.
  const notes = list.map(c => {
    const place = c.path + (c.lineNo ? ':' + c.lineNo : '');
    const code = String(c.code || '').trim().slice(0, 80);
    return quoteText(code ? place + '\n' + code : place) + '\n\n' + String(c.note).trim();
  });
  return [`변경 내용에 남긴 의견 ${list.length}건을 반영해 고치고 확인해 주세요.`, ...notes].join('\n\n');
}

export function createDiffReviewController({ $, node, button, getRoomId, onApplyPrompt, onCleared }) {
  const byRoom = new Map();

  function listFor(roomId = getRoomId?.()) {
    if (!roomId) return [];
    let list = byRoom.get(roomId);
    if (!list) {
      list = [];
      byRoom.set(roomId, list);
    }
    return list;
  }

  function renderReviewBar(roomId = getRoomId?.()) {
    const bar = $('diff-review-bar');
    if (!bar) return;
    const list = listFor(roomId);
    bar.hidden = list.length === 0;
    if (!list.length) {
      bar.replaceChildren();
      return;
    }
    const applyBtn = button('primary diff-review-send', `에이전트에게 수정 요청 (${list.length})`, () => {
      const prompt = formatDiffReviewPrompt(list);
      if (prompt) onApplyPrompt?.(prompt);
    });
    const clearBtn = button('quiet-button', '의견 비우기', () => {
      clearRoom(roomId);
    });
    bar.replaceChildren(
      node('span', 'diff-review-count', `변경 내용에 남긴 의견 ${list.length}건`),
      applyBtn,
      clearBtn,
    );
  }

  function addComment(roomId, { path, lineNo, kind, code, note }) {
    const cleanNote = String(note || '').trim();
    if (!roomId || !path || !cleanNote) return null;
    const item = {
      id: `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
      path,
      lineNo: lineNo || null,
      kind: kind || '',
      code: String(code || '').slice(0, 160),
      note: cleanNote.slice(0, 400),
    };
    listFor(roomId).push(item);
    renderReviewBar(roomId);
    return item;
  }

  function removeComment(roomId, commentId) {
    const list = listFor(roomId);
    const idx = list.findIndex(item => item.id === commentId);
    if (idx >= 0) list.splice(idx, 1);
    renderReviewBar(roomId);
  }

  function clearRoom(roomId = getRoomId?.()) {
    listFor(roomId).length = 0;
    renderReviewBar(roomId);
    onCleared?.();
  }

  return {
    addComment,
    removeComment,
    clearRoom,
    getComments: (roomId, filePath) => listFor(roomId).filter(item => !filePath || item.path === filePath),
    renderReviewBar,
  };
}

// ---------------------------------------------------------------------------------------------
// 되돌리거나 커밋할 파일 고르기

// 실행 중에 바뀌었지만 에이전트가 바꿨다는 기록이 없는 파일입니다(셸로 지운 파일 따위). 골라 두지 않은 것이 긴 목록 아래에 묻히지 않게 먼저 보입니다.
const maybeMineGroup = files => ({ title: '내가 바꿨을 수 있는 파일', hint: '에이전트가 바꿨다는 기록이 없어 골라 두지 않았습니다.', files });

const undoEffects = { add: '새 파일 · 되돌리면 삭제', delete: '지운 파일 · 되돌리면 복구' };
const names = files => files.slice(0, 5).map(file => file.path).join(', ') + (files.length > 5 ? ` 외 ${files.length - 5}개` : '');

// 이름을 바꾼 파일의 두 줄은 붙여 둡니다.
const together = rows => rows.filter(row => !row.renamedFrom || !row.twin || !rows.some(({ path }) => path === row.twin))
  .flatMap(row => [row, ...rows.filter(({ path, renamedFrom }) => row.twin && path === row.twin && renamedFrom)]);

// 서버가 가진 실행 기록(GET rollback)에서 되돌릴 수 있는 파일을 고릅니다. 에이전트가 바꿨다는 기록이 있는 파일만 미리 골라 둡니다.
// committed는 이 실행의 내용을 담은 커밋(sha)입니다. 그때는 파일만 바뀌고 커밋은 남습니다.
export function undoChoices({ files = [], unrecorded = [], commits = [], moved = false }, { committed = '' } = {}) {
  const left = files.filter(file => !file.undone).map(file => ({
    path: file.path, added: file.added, removed: file.removed, label: undoEffects[file.kind] || '', maybeMine: file.maybeMine, renamedFrom: file.renamedFrom,
    checked: !file.maybeMine && !file.changedSince, disabled: Boolean(file.changedSince),
    note: file.changedSince ? '실행이 끝난 뒤 다시 바뀌어 되돌릴 수 없습니다.' : file.mixed ? '직접 고친 내용도 함께 되돌아갈 수 있습니다.' : '',
  }));
  // 이름을 바꾼 파일은 두 이름을 함께 되돌립니다. 새 이름만 되돌리면 어느 이름으로도 남지 않으므로, 옛 이름을 되돌릴 수 없으면 골라 두지 않습니다.
  for (const row of left) {
    const old = row.renamedFrom && left.find(({ path }) => path === row.renamedFrom);
    if (!old) continue;
    if (old.disabled || row.disabled) {
      row.checked = false;
      continue;
    }
    const maybeMine = old.maybeMine && row.maybeMine;
    Object.assign(old, { twin: row.path, maybeMine, checked: !maybeMine });
    Object.assign(row, { twin: old.path, maybeMine, checked: !maybeMine, label: '이름 바꿈', note: `${old.path}에서 이름을 바꿨습니다. 두 파일을 함께 고릅니다.` });
  }
  return {
    title: committed ? '내용을 되돌릴 파일 고르기' : '되돌릴 파일 고르기', danger: true,
    lead: committed ? `커밋(${committed})은 그대로 두고, 고른 파일의 내용만 이 실행 전으로 되돌립니다. 되돌린 내용은 커밋하지 않은 변경이 됩니다.`
      : '고른 파일만 이 실행 전 내용으로 되돌립니다. 되돌린 뒤에도 ‘되돌리기 취소’로 다시 바꿀 수 있습니다.',
    groups: [
      maybeMineGroup(left.filter(file => file.maybeMine)),
      { title: '이 실행이 바꾼 파일', files: together(left.filter(file => !file.maybeMine)) },
    ],
    notes: [
      unrecorded.length ? `이전 내용을 저장하지 못해 되돌릴 수 없는 파일: ${names(unrecorded)}` : '',
      commits.length && !committed ? `이 실행 중에 생긴 커밋 ${commits.length}개는 그대로 남습니다. 되돌린 내용은 커밋하지 않은 변경이 됩니다.` : '',
      moved ? '이 실행 뒤에 새 커밋이 생겼거나 브랜치가 바뀌었습니다. 커밋은 그대로 두고 파일만 되돌립니다.' : '',
    ].filter(Boolean),
    verb: count => (count ? `파일 ${count}개 되돌리기` : '되돌리기'), busy: '되돌리는 중입니다…', failed: '되돌리지 못했습니다',
  };
}

// 파일마다 되돌릴 수 없는 호스트는 프로젝트를 실행을 시작할 때의 커밋으로 돌립니다. 그 뒤의 수정과 커밋까지 사라지므로 목록의 파일만 바뀐다고 하지 않습니다.
export function wholeRunChoice(files) {
  return {
    title: '실행 전체 되돌리기', whole: true, danger: true,
    lead: '이 실행이 시작된 뒤 프로젝트에서 바뀐 것을 모두 실행 전으로 되돌립니다. 실행 중이나 끝난 뒤에 직접 고친 내용과 그동안의 커밋도 함께 사라집니다. 되돌린 뒤에는 취소할 수 없습니다.',
    groups: [{ title: '이 실행이 바꾼 파일', files: files.map(file => ({ path: file.path, label: changeLabel(file) })) }],
    notes: [], verb: () => '실행 전체 되돌리기', busy: '되돌리는 중입니다…', failed: '되돌리지 못했습니다',
  };
}

const messageMax = 500;
const subjectMax = 72;
const oneLine = text => String(text || '').trim().split('\n')[0].trim();

// 이 실행이 끝낸 작업의 제목입니다. 확인만 한 작업은 바꾼 것이 없으므로 뺍니다.
export function finishedTitles(room, run) {
  const tasks = new Map((room?.tasks || []).map(task => [task.id, task]));
  const results = new Map((run?.taskResults || []).map(result => [result.id, result]));
  const titles = (run?.taskIds || []).map(id => ({ ...tasks.get(id), ...results.get(id) }))
    .filter(({ status, phase }) => status === 'done' && phase !== 'verify').map(({ title }) => title);
  const { brief } = room || {};
  return !titles.length && brief && brief.runId === run?.id ? brief.done || [] : titles;
}

// 커밋 메시지 초안입니다. 끝낸 작업(tasks)의 제목이 있으면 첫 제목을 첫 줄에, 나머지를 한 줄씩 적고, 없으면 시킨 말의 첫 줄을 씁니다.
// 부른 이름(@클로)과 명령(/work)은 무엇을 바꿨는지 말하지 않으므로 뺍니다. 보내기 전에 고칠 수 있습니다.
export function commitMessage({ tasks = [], request = '' } = {}) {
  const [first, ...rest] = new Set(tasks.map(oneLine).filter(Boolean));
  const subject = first || oneLine(ownWords(request).replace(/^(?:\s*(?:@\S+|\/[a-z][\w-]*(?=\s|$)))+/iu, ''));
  const lines = [subject.length > subjectMax ? subject.slice(0, subjectMax - 1).trimEnd() + '…' : subject, ...(rest.length ? [''] : [])];
  let room = messageMax - lines.join('\n').length;
  for (const line of rest) {
    room -= line.length + 1;
    if (room < 0) break;
    lines.push(line);
  }
  return lines.join('\n').trimEnd();
}

// 골라도 커밋할 수 없는 파일입니다. 호스트도 같은 까닭으로 거절합니다.
const blockedNotes = {
  special: '프로젝트 밖과 연결된 파일이라 커밋할 수 없습니다.', foreign: '프로젝트 밖과 연결된 파일이라 커밋할 수 없습니다.',
  staged: '스테이징에만 있는 변경입니다. 터미널에서 커밋하세요.', repository: '안에 있는 다른 Git 저장소입니다. 그 저장소에서 커밋하세요.',
};
const checkNotes = {
  later: '이 실행이 끝난 뒤 다시 바뀌었습니다. 나중에 바뀐 내용도 함께 커밋됩니다.',
  fresh: '보던 화면을 연 뒤에 다시 바뀌었습니다.',
  asked: '내용을 확인한 뒤 고르세요.',
  unsure: '에이전트가 바꿨다는 기록이 없습니다. 내가 바꿨을 수 있습니다.',
};

// 파일마다 지금 커밋할 수 있는지 봅니다. 제목 아래의 수, 커밋 버튼, 커밋 창이 모두 이 결과를 세므로 서로 어긋나지 않습니다.
// status는 Git 상태({ files, leftOut })이고, own은 실행이 바꾼 파일입니다(path, maybeMine, later, earlier). 없으면 커밋하지 않은 파일을 모두 봅니다.
// shown은 보던 화면이 가진 파일의 상태(path → stamp)입니다. 그 뒤에 바뀐 파일은 보지 못한 것입니다.
// why가 비어 있으면 골라 두고, checkNotes의 까닭이면 사용자가 직접 고르며, secret과 blocked는 고를 수 없습니다.
export function commitRows({ files = [], leftOut = [] } = {}, { own, shown } = {}) {
  const mine = own && new Map(own.map(file => [file.path, file]));
  const asked = new Set(leftOut);
  const rows = [...files, ...leftOut].map(file => {
    const made = mine ? mine.get(file.path) : {};
    const why = file.hidden ? 'secret' : blockedNotes[file.reason] ? 'blocked' : made?.later ? 'later'
      : shown && shown.get(file.path) !== (file.stamp ?? null) ? 'fresh' : made?.maybeMine ? 'unsure' : asked.has(file) ? 'asked' : '';
    return { ...file, own: Boolean(made), earlier: Boolean(made?.earlier), mixed: Boolean(made?.mixed), why };
  });
  // 내용이 같은 지운 파일과 새 파일은 이름을 바꾼 한 파일입니다. 한쪽만 커밋하면 둘 다 남거나 둘 다 사라지므로 늘 함께 고릅니다.
  // 한쪽을 에이전트가 바꿨다는 기록이 있으면 다른 쪽도 그 일의 반쪽입니다.
  const byPath = new Map(rows.map(row => [row.path, row]));
  const reasons = Object.keys(checkNotes);
  for (const row of rows) {
    const twin = byPath.get(row.renamedFrom);
    const pair = [row, twin];
    if (!twin || twin.own !== row.own || pair.some(({ why }) => why && !reasons.includes(why))) continue;
    const why = reasons.find(name => (name === 'unsure' ? pair.every(half => half.why === name) : pair.some(half => half.why === name))) || '';
    for (const half of pair) half.why = why;
    row.twin = twin.path;
    twin.twin = row.path;
  }
  return rows;
}

// 한 번에 커밋하는 파일 수입니다. 호스트는 512개까지 받습니다.
export const commitMax = 500;
export function commitCounts(rows) {
  const own = rows.filter(row => row.own);
  const count = list => own.filter(({ why }) => list.includes(why)).length;
  return { ready: count(['']), check: count(Object.keys(checkNotes)), later: count(['later']), secret: count(['secret']), blocked: count(['blocked']) };
}

// 제목 아래 한 줄입니다. 모두 그대로 커밋할 수 있으면 제목과 버튼이 이미 말하므로 비웁니다.
export function commitLine({ total, ready = 0, check = 0, secret = 0, blocked = 0, committed = 0, undone = 0 }) {
  if (ready === total) return '';
  const parts = [[committed, '커밋함'], [ready, '커밋 가능'], [check, '확인 필요'], [secret, '비밀 파일'], [blocked, '커밋할 수 없음'], [undone, '되돌림']]
    .filter(([count]) => count).map(([count, word]) => `${count}개 ${word}`);
  return parts.length ? `${total}개 중 ${parts.join(' · ')}` : '';
}

// 커밋할 파일 한 줄의 설명입니다. 호스트가 알려 준 까닭(label)이 이미 말하는 '새 파일'과 '스테이징'은 되풀이하지 않습니다.
// Node 호스트는 Git 상태를 after가 아니라 status에 적습니다.
const commitLabel = file => [
  file.twin ? '이름 바꿈' : file.reason !== 'unfamiliar' && changeLabel({ ...file, after: file.after ?? file.status }), file.label, file.staged && file.reason !== 'staged' && '스테이징됨',
].filter(Boolean).join(' · ');

function commitNote(row) {
  const twin = row.twin && (row.renamedFrom ? `${row.renamedFrom}에서 이름을 바꿨습니다. 두 파일을 함께 고릅니다.` : '');
  const reason = row.why === 'secret' ? '비밀 정보가 들어 있을 수 있어 여기서는 커밋하지 않습니다.' : row.why === 'blocked' ? blockedNotes[row.reason] : checkNotes[row.why];
  const more = row.earlier ? '이 실행 전부터 있던 변경도 함께 커밋됩니다.' : row.mixed && '직접 고친 내용도 함께 커밋될 수 있습니다.';
  return [twin, reason, !reason && more].filter(Boolean).join(' ');
}

// workflow: GET git-workflow의 응답, own·shown: commitRows와 같습니다. earlier: 어느 파일인지는 모르지만 실행 전부터 커밋하지 않은 변경이 있었는지
export function commitChoices(workflow, { own, shown, tasks, request, earlier = false } = {}) {
  const { branch } = workflow;
  const rows = commitRows(workflow, { own, shown });
  const locked = row => ['secret', 'blocked'].includes(row.why);
  const listed = match => together(rows.filter(match)).map(row => ({
    path: row.path, label: commitLabel(row), checked: row.own && !row.why, disabled: locked(row), note: commitNote(row), ...(row.twin && { twin: row.twin }),
  }));
  const ready = listed(row => row.own && !row.why);
  return {
    title: '커밋할 파일 고르기',
    lead: `고른 파일만 ${branch || '지금'} 브랜치에 커밋합니다.`,
    message: { label: '커밋 메시지', value: commitMessage({ tasks, request }), max: messageMax, hint: '무엇을 바꿨는지 적으세요', act: '커밋', missing: '커밋 메시지를 적으면 커밋할 수 있습니다.' },
    busy: '커밋하는 중입니다…', failed: '커밋하지 못했습니다',
    groups: [
      { title: '확인이 필요한 파일', hint: '골라 두지 않았습니다. 커밋에 넣으려면 직접 고르세요.', files: listed(row => row.own && row.why && !locked(row)) },
      { title: own ? '이 실행이 바꾼 파일' : '커밋하지 않은 변경', files: ready },
      { title: '여기서 커밋할 수 없는 파일', files: listed(row => row.own && locked(row)) },
      { title: '그 밖의 변경', files: listed(row => !row.own) },
    ],
    notes: [
      earlier && '이 실행 전부터 커밋하지 않은 변경이 있었습니다. 같은 파일에 있던 예전 변경도 함께 커밋됩니다.',
      ready.length > commitMax && `한 번에 ${commitMax}개까지 커밋할 수 있습니다. 나머지는 이 커밋이 끝난 뒤 다시 커밋하세요.`,
    ].filter(Boolean),
    verb: count => (count ? `파일 ${count}개 커밋` : '커밋'),
  };
}

const rowLimit = commitMax;
const messageLines = [2, 6];

// 고른 파일로 한 가지 일을 하는 창을 여는 함수를 만듭니다. act({ files, message })가 실패하면 창을 닫지 않고 까닭을 보입니다.
// 그 오류의 untick에 적힌 파일은 고른 뒤에 바뀐 것이라 빼 둡니다. 창을 먼저 닫았으면 실패는 lost가 전합니다.
// 보내는 길은 버튼과 ⌘Enter뿐입니다. 체크 상자에서 누른 Enter는 그 상자를 고르거나 뺄 뿐입니다.
// closed는 창을 치운 뒤에 부릅니다. 창을 연 버튼이 그사이 사라졌으면 초점을 둘 곳을 여기서 정합니다.
// canType은 글을 쓸 칸에 초점을 두어도 되는지입니다. 휴대폰에서는 자판이 파일 목록을 가리므로 두지 않습니다.
export function createFilePicker({ node, button, openModal, canType = () => true, commandKey = '⌘' }) {
  function counts(file) {
    const element = node('span', 'pick-counts');
    element.append(...countNodes(file));
    return element;
  }

  function fileRow(file, whole) {
    const row = node(whole ? 'div' : 'label', 'pick-row');
    if (!whole) {
      const box = node('input', 'pick-box');
      Object.assign(box, { type: 'checkbox', value: file.path, checked: file.checked, disabled: file.disabled });
      if (file.twin) box.dataset.twin = file.twin;
      row.append(box);
    }
    const line = node('span', 'pick-line');
    line.append(pathNode(file.path), ...(file.label ? [node('span', 'pick-label', file.label)] : []), counts(file));
    row.append(line);
    if (file.note) row.append(node('span', 'pick-note', file.note));
    return row;
  }

  // 파일 묶음 하나입니다. 고를 파일이 여럿이면 한꺼번에 고르거나 빼는 버튼을 둡니다.
  function fileGroup({ title, hint, files }, whole, changed) {
    const element = node('fieldset', 'pick-group');
    element.append(node('legend', 'pick-title', `${title} ${files.length}개`));
    if (hint) element.append(node('p', 'field-hint', hint));
    element.append(...files.slice(0, rowLimit).map(file => fileRow(file, whole)));
    if (files.length > rowLimit) element.append(node('p', 'field-hint', `목록이 길어 ${files.length - rowLimit}개는 보이지 않습니다.`));
    const boxes = [...element.querySelectorAll('.pick-box')].filter(box => !box.disabled);
    const all = () => boxes.every(box => box.checked);
    const toggle = button('quiet-button pick-all', '', () => {
      const checked = !all();
      for (const box of boxes) box.checked = checked;
      changed();
    });
    if (boxes.length > 1) element.append(toggle);
    return { element, boxes, sync: () => { toggle.textContent = all() ? '모두 빼기' : '모두 고르기'; } };
  }

  // 첫 줄은 커밋의 이름이고 그 아래가 설명입니다. 쓰는 만큼 늘어나고, 늘릴 줄 모르는 브라우저에서는 초안의 줄 수에 맞춥니다.
  function messageField({ label, value, max, hint }) {
    const wrap = node('label', 'pick-message', label);
    const input = node('textarea');
    const [low, high] = messageLines;
    Object.assign(input, { value, maxLength: max, required: true, name: 'message', placeholder: hint, rows: Math.min(high, Math.max(low, value.split('\n').length)) });
    wrap.append(input);
    return { wrap, input };
  }

  return choice => {
    const dialog = node('dialog', 'work-dialog file-picker');
    dialog.tabIndex = -1;
    dialog.setAttribute('aria-labelledby', 'file-picker-title');
    dialog.addEventListener('close', () => {
      dialog.remove();
      choice.closed?.();
    });
    const title = node('h2', '', choice.title);
    title.id = 'file-picker-title';
    const head = node('div', 'dialog-header');
    head.append(title);

    const form = node('form', 'pick-form');
    const body = node('div', 'dialog-content');
    const alert = node('div', 'form-error pick-failure');
    alert.setAttribute('role', 'alert');
    const send = node('button', 'primary' + (choice.danger ? ' is-danger' : ''));
    send.type = 'submit';
    let busy = false;
    const groups = choice.groups.filter(group => group.files.length).map(group => fileGroup(group, choice.whole, () => sync()));
    const boxes = groups.flatMap(group => group.boxes);
    const picked = () => boxes.filter(box => box.checked).map(box => box.value);
    const field = choice.message && messageField(choice.message);
    // 이름을 바꾼 파일의 두 줄은 한 번에 고르고 뺍니다.
    function pair(box) {
      const twin = box?.dataset?.twin && boxes.find(item => item.value === box.dataset.twin);
      if (twin) twin.checked = box.checked;
    }
    // 버튼이 꺼져 있으면 그 까닭을, 보내는 중이면 무엇을 하는지를 버튼 옆에 적습니다.
    function sync() {
      const count = picked().length;
      const missing = !choice.whole && !count ? '고른 파일이 없습니다.' : field && !field.input.value.trim() ? choice.message.missing : '';
      send.textContent = choice.verb(count);
      send.disabled = Boolean(missing);
      chosen.textContent = choice.whole ? '' : `${boxes.length}개 중 ${count}개 선택`;
      progress.textContent = busy ? choice.busy || '' : missing;
      keys.hidden = busy || Boolean(missing);
      form.classList.toggle('is-busy', busy);
      cancel.textContent = busy ? '창 닫기' : '취소';
      for (const box of boxes) box.disabled = busy;
      if (field) field.input.readOnly = busy;
      // 보내는 동안에는 잠갔다는 표시만 합니다. 꺼 버리면 초점이 사라져, 실패한 뒤 다시 누를 자리를 잃습니다.
      if (busy) send.setAttribute('aria-disabled', 'true');
      else send.removeAttribute('aria-disabled');
      for (const group of groups) group.sync();
    }
    body.append(node('p', 'pick-lead', choice.lead), ...(field ? [field.wrap] : []), ...groups.map(group => group.element), ...choice.notes.map(text => node('p', 'field-hint', text)));
    const actions = node('div', 'dialog-actions');
    const typing = Boolean(field) && canType();
    const progress = node('span', 'pick-progress');
    progress.setAttribute('role', 'status');
    const chosen = node('span', 'pick-chosen');
    const cancel = button('quiet-button', '취소', () => dialog.close());
    const keys = node('span', 'pick-keys', typing ? `${commandKey}Enter로 ${choice.message.act}` : '');
    actions.append(progress, keys, chosen, cancel, send);
    form.append(body, alert, actions);
    form.addEventListener('input', event => {
      pair(event.target);
      sync();
    });
    form.addEventListener('keydown', event => {
      if (event.key !== 'Enter' || event.isComposing) return;
      const box = boxes.includes(event.target) ? event.target : null;
      const sends = event.metaKey || event.ctrlKey;
      if (!sends && !box) return;
      event.preventDefault();
      if (busy || event.repeat) return;
      if (sends) return send.disabled ? undefined : form.requestSubmit();
      box.checked = !box.checked;
      pair(box);
      sync();
    });
    form.addEventListener('submit', async event => {
      event.preventDefault();
      if (busy) return;
      busy = true;
      alert.replaceChildren();
      const files = choice.whole ? undefined : picked();
      sync();
      try {
        await choice.act({ files, message: field?.input.value.trim() });
        dialog.close();
      } catch (error) {
        if (!document.body.contains(dialog)) return choice.lost?.(error);
        for (const box of boxes) if (error.untick?.includes(box.value)) { box.checked = false; pair(box); }
        alert.replaceChildren(node('strong', '', choice.failed), node('p', '', error.message));
      } finally {
        busy = false;
        sync();
        // 잠근 칸에서 보냈으면 초점이 창에만 남습니다. 다시 누를 버튼이 받습니다.
        if ([dialog, document.body, null].includes(document.activeElement) && document.body.contains(dialog)) send.focus();
      }
    });
    dialog.append(head, form);
    document.body.append(dialog);
    sync();
    openModal(dialog);
    if (!typing) return;
    // 초안이 마음에 들지 않으면 바로 쳐서 첫 줄을 바꿉니다.
    field.input.focus();
    field.input.setSelectionRange(0, field.input.value.split('\n')[0].length);
  };
}
