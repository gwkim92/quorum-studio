// 변경 내용을 보고 하는 일입니다: 줄마다 의견 남기기, 되돌리거나 커밋할 파일 고르기.
import { changeLabel, countNodes, modeLabel, pathNode } from './diff.js';
import { ownWords, quoteText } from './ui-format.js';

export function isTestFilePath(filePath) {
  return /(\.(test|spec)\.[^./\\]+$|[\\/]__tests__[\\/]|^tests?[\\/])/iu.test(String(filePath || ''));
}

// 한글 이름은 같은 글자를 모아 적을 수도(NFC), 풀어 적을 수도(NFD) 있습니다. 실행 기록과 Git 목록이 다르게 적은 같은 파일을 한 파일로 봅니다.
// 이름이 꼭 같은 파일을 먼저 찾습니다. 적는 법만 다른 파일이 정말 둘이면 서로 섞지 않습니다.
export const nameKey = path => String(path).normalize('NFC');
export function byName(files) {
  const exact = new Map(files.map(file => [file.path, file]));
  const loose = new Map();
  for (const file of exact.values()) loose.set(nameKey(file.path), loose.has(nameKey(file.path)) ? null : file);
  return { get: path => exact.get(path) || loose.get(nameKey(path)) || undefined };
}

// 글자로 보일 수 없는 파일입니다. 내용을 불러오기 전에는 이름과 호스트가 알려 준 까닭으로만 압니다.
export const notText = /\.(?:png|jpe?g|gif|webp|avif|heic|ico|icns|bmp|tiff?|psd|sketch|fig|pdf|zip|gz|tgz|7z|jar|woff2?|ttf|otf|eot|mp[34]|m4a|wav|ogg|mov|webm|wasm|dylib|dll|exe|sqlite|db)$|\/$/iu;
const unreadable = file => Boolean(file.hidden) || ['secret', 'special', 'foreign', 'repository'].includes(file.reason) || notText.test(file.path);

// 고친 코드를 먼저, 그것을 확인하는 테스트를 뒤에, 읽을 내용이 없는 파일(그림, 내용 없이 이름만 바뀐 파일)을 맨 뒤에 둡니다. 변경 보기와 커밋 창이 같은 차례를 씁니다.
export function orderFiles(files) {
  const rank = file => (unreadable(file) || file.same ? 2 : isTestFilePath(file.path) ? 1 : 0);
  return [...files].sort((a, b) => rank(a) - rank(b) || (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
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

export const renameLabel = same => (same ? '이름 바꿈 · 내용 같음' : '이름 바꿈');
export const renameNote = from => `${from}에서 이름을 바꿨습니다.`;

// 서버가 가진 실행 기록(GET rollback)에서 되돌릴 수 있는 파일을 고릅니다. 에이전트가 바꿨다는 기록이 있는 파일만 미리 골라 둡니다.
// committed는 이 실행의 내용을 담은 커밋(sha)들입니다. 그때는 파일만 바뀌고 커밋은 남습니다. only는 이 파일 하나만 물을 때의 경로입니다.
export function undoChoices({ files = [], unrecorded = [], commits = [], moved = false }, { committed = [], only = '' } = {}) {
  let left = files.filter(file => !file.undone).map(file => ({
    path: file.path, paths: [file.path], back: Boolean(file.asBefore), added: file.added, removed: file.removed, label: undoEffects[file.kind] || '', maybeMine: file.maybeMine, renamedFrom: file.renamedFrom, same: file.same,
    checked: !file.maybeMine && !file.changedSince && !file.asBefore, disabled: Boolean(file.changedSince || file.asBefore),
    note: file.changedSince ? '실행이 끝난 뒤 다시 바뀌어 되돌릴 수 없습니다.' : file.asBefore ? '지금 파일이 이미 이 실행 전 내용입니다.' : file.mixed ? '직접 고친 내용도 함께 되돌아갈 수 있습니다.' : '',
  }));
  // 이름을 바꾼 파일은 한 줄이고 두 이름을 함께 되돌립니다. 한쪽을 되돌릴 수 없으면 두 줄로 두고, 남은 쪽도 골라 두지 않습니다.
  // 한쪽이 이미 실행 전 내용이면(터미널에서 돌려놓은 파일) 남은 쪽만 되돌려도 온전합니다.
  const halves = new Map();
  for (const row of left) {
    const old = row.renamedFrom && left.find(({ path }) => path === row.renamedFrom);
    if (!old) continue;
    if (old.disabled !== row.disabled) {
      if (!old.back && !row.back) for (const [half, text] of [[row, `${row.path}만 되돌리면 이 파일은 어느 이름으로도 남지 않습니다.`], [old, `${old.path}만 되돌리면 두 이름의 파일이 모두 남습니다.`]]) {
        half.checked = false;
        halves.set(half.path, text);
      }
      continue;
    }
    const maybeMine = old.maybeMine && row.maybeMine;
    Object.assign(row, { paths: [row.path, old.path], maybeMine, checked: !maybeMine && !row.disabled, label: renameLabel(row.same), note: row.disabled ? row.note : renameNote(old.path) });
    old.joined = true;
  }
  left = left.filter(row => !row.joined);
  if (only) left = left.filter(row => row.paths.includes(only)).map(row => ({ ...row, checked: !row.disabled }));
  return {
    title: only ? '이 파일을 되돌릴까요?' : committed.length ? '내용을 되돌릴 파일 고르기' : '되돌릴 파일 고르기', danger: true,
    lead: committed.length ? `커밋${committed.length > 1 ? ` ${committed.length}개` : ''}(${committed.join(', ')})은 그대로 두고, 고른 파일의 내용만 이 실행 전으로 되돌립니다. 되돌린 내용은 커밋하지 않은 변경이 됩니다.`
      : '고른 파일만 이 실행 전 내용으로 되돌립니다. 되돌린 뒤에도 ‘되돌리기 취소’로 다시 바꿀 수 있습니다.',
    groups: [
      maybeMineGroup(left.filter(file => file.maybeMine)),
      { title: '이 실행이 바꾼 파일', files: left.filter(file => !file.maybeMine) },
    ],
    warn: paths => paths.map(path => halves.get(path)).find(Boolean) || '',
    notes: only ? [] : [
      unrecorded.length ? `이전 내용을 저장하지 못해 되돌릴 수 없는 파일: ${names(unrecorded)}` : '',
      commits.length && !committed.length ? `이 실행 중에 생긴 커밋 ${commits.length}개는 그대로 남습니다. 되돌린 내용은 커밋하지 않은 변경이 됩니다.` : '',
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

// 이 실행이 끝낸 작업의 제목입니다. 확인만 한 작업은 바꾼 것이 없으므로 뺍니다. 되돌리면 호스트가 그 작업을 다시 할 일(dependency)로 두지만, 이 실행이 한 일은 그대로입니다.
// 요약(brief)은 세션 전체의 것이라 이 실행의 작업을 모를 때만 씁니다.
export function finishedTitles(room, run) {
  const tasks = new Map((room?.tasks || []).map(task => [task.id, task]));
  const results = new Map((run?.taskResults || []).map(result => [result.id, result]));
  const own = (run?.taskIds || []).map(id => ({ ...tasks.get(id), ...results.get(id) })).filter(({ title, phase }) => title && phase !== 'verify');
  const done = own.filter(({ status }) => status === 'done');
  const undone = run?.undo?.undone > 0 ? own.filter(({ blockedReason }) => blockedReason === 'dependency') : [];
  const { brief } = room || {};
  return !own.length && brief && brief.runId === run?.id ? brief.done || [] : (done.length ? done : undone).map(({ title }) => title);
}

// 시킨 말을 한 줄로 적습니다. 앞에 붙인 @이름과 /명령은 뺍니다.
export const requestLine = (request = '') => oneLine(ownWords(request).replace(/^(?:\s*(?:@\S+|\/[a-z][\w-]*(?=\s|$)))+/iu, ''));

// 커밋 메시지 초안입니다. 끝낸 작업(tasks)의 제목이 있으면 첫 제목을 첫 줄에, 나머지를 한 줄씩 적고, 없으면 시킨 말의 첫 줄을 씁니다.
// 부른 이름(@클로)과 명령(/work)은 무엇을 바꿨는지 말하지 않으므로 뺍니다. 보내기 전에 고칠 수 있습니다.
export function commitMessage({ tasks = [], request = '' } = {}) {
  const [first, ...rest] = new Set(tasks.map(oneLine).filter(Boolean));
  const subject = first || requestLine(request);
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
  fresh: '화면에서 본 뒤에 다시 바뀌었습니다.',
  later: '이 실행이 끝난 뒤 다시 바뀌었습니다. 나중에 바뀐 내용도 함께 커밋됩니다.',
  asked: '내용을 확인한 뒤 고르세요.',
  unsure: '에이전트가 바꿨다는 기록이 없습니다. 내가 바꿨을 수 있습니다.',
  other: '이 세션의 실행이 바꾼 파일이 아닙니다.',
};
const lockedWhy = ['secret', 'blocked'];
export const needsCheck = why => Boolean(checkNotes[why]);
// 어느 실행인지 정하지 않고 연 창과 화면(브랜치 메뉴, 코드 탭, 커밋 안 한 파일)에서는 '이 실행'이라고 할 수 없습니다.
export const runName = run => (run ? '이 실행' : '마지막 실행');
export const checkNote = (why, start = runName(true)) => (checkNotes[why] || '').replace(/^이 실행/u, start);
// Git이 이름을 바꾼 한 파일로 짝지은 다른 이름입니다.
export const otherName = file => file?.renamedFrom || file?.renamedTo || '';

// 파일마다 지금 커밋할 수 있는지 봅니다. 변경 보기의 제목과 버튼, 코드 탭, 브랜치 표시, 커밋 창이 모두 이 줄을 세므로 서로 어긋나지 않습니다.
// status는 Git 상태({ files, leftOut })입니다. own은 실행이 바꾼 파일(path, maybeMine, later, earlier, mixed)이고, 있으면 그 실행의 파일만 셉니다.
// 없으면 커밋하지 않은 파일을 모두 셉니다. claims는 이 세션의 실행들이 바꾼 파일(own과 같은 모양)이고, 있으면 거기 없는 파일은 골라 두지 않습니다.
// shown.get(경로)는 화면에서 본 내용이 어느 상태(stamp)의 파일이었고 어느 이름과 짝지어 있었는지(other), 보이지 못한 것(unseen)이 있는지, 마지막 커밋 뒤의 변경을 모두 보인 화면이었는지(whole)입니다.
// 지금 상태와 다르면 보지 못한 내용이 있습니다. 짝이 바뀌면 이름만 바뀐 것으로 본 파일이 통째로 새 파일이 됩니다.
// why가 비어 있으면 골라 두고, checkNotes의 까닭이면 사용자가 직접 고르며, secret과 blocked는 고를 수 없습니다.
export function commitRows({ files = [], leftOut = [] } = {}, { own, claims, shown } = {}) {
  const mine = own && byName(own);
  const any = claims && byName(claims);
  const asked = new Set(leftOut);
  const rows = [...files, ...leftOut].map(file => {
    const made = (mine || any)?.get(file.path);
    const seen = shown?.get(file.path);
    const current = Boolean(seen) && seen.stamp === (file.stamp ?? null) && (seen.other || '') === otherName(file);
    // 실행의 화면은 그 실행이 바꾼 내용만 보입니다. 지금 내용을 보이는 화면에서 다 본 파일은 나중에 바뀌었어도 확인한 것입니다.
    const later = made?.later && (mine || !seen);
    const why = file.hidden ? 'secret' : blockedNotes[file.reason] ? 'blocked' : later ? 'later'
      : seen && !current ? 'fresh' : made?.maybeMine ? 'unsure' : asked.has(file) ? 'asked' : any && !made ? 'other' : '';
    return {
      ...file, paths: [file.path], own: mine ? Boolean(made) : true, claimed: Boolean(made) && !made.maybeMine,
      // 실행의 화면은 실행 전부터 있던 변경을 보이지 못합니다. 그것까지 보이는 화면에서 본 파일이 아니면 어느 창에서나 말합니다.
      earlier: Boolean(made?.earlier && (mine || !(current && seen.whole))), mixed: Boolean(made?.mixed && (mine || !seen)), unseen: current && seen.unseen || '', why,
    };
  });
  // 호스트가 짝지어 준 지운 파일과 새 파일은 이름을 바꾼 한 파일입니다. 한쪽만 커밋하면 둘 다 남거나 둘 다 사라지므로 한 줄로 세고 함께 고릅니다.
  // 실행이 한쪽만 바꿨다고 기록했어도(셸로 옮긴 파일) 다른 쪽은 그 일의 반쪽입니다. 한쪽을 커밋할 수 없으면 두 줄로 둡니다.
  const named = byName(rows);
  const halves = new Set();
  for (const row of rows) {
    const old = row.renamedFrom && named.get(row.renamedFrom);
    const pair = [row, old];
    if (!old || pair.some(({ why }) => lockedWhy.includes(why))) continue;
    const either = key => pair.some(half => half[key]);
    const settled = either('claimed') ? ['unsure', 'other'] : [];
    const why = Object.keys(checkNotes).find(name => pair.some(half => half.why === name) && !settled.includes(name)) || '';
    Object.assign(row, { from: old.path, paths: [row.path, old.path], own: either('own'), claimed: either('claimed'), earlier: either('earlier'), mixed: either('mixed'), why });
    halves.add(old);
  }
  return rows.filter(row => !halves.has(row));
}

// 바뀐 파일의 수입니다. 목록에 다 적지 못한 파일도 세고, 이름을 바꾼 파일은 하나로 셉니다. 브랜치 표시와 코드 탭, 변경 보기가 함께 씁니다.
const totals = new WeakMap();
export function changeTotal(status) {
  if (!status) return 0;
  if (!totals.has(status)) totals.set(status, countAll(status));
  return totals.get(status);
}
function countAll(status) {
  const { files = [], leftOut = [] } = status;
  const all = (status.changedCount ?? files.length) + (status.skippedSensitive ?? leftOut.length);
  return commitRows(status).length + Math.max(0, all - files.length - leftOut.length);
}

// 한 번에 커밋하는 파일 수입니다. 호스트는 512개까지 받습니다. 이름을 바꾼 파일은 두 이름이 한 줄이라 반으로 나뉘지 않습니다.
export const commitMax = 500;
export function withinLimit(rows) {
  let room = commitMax;
  return rows.filter(row => (room -= row.paths?.length || 1) >= 0);
}

export function commitCounts(rows) {
  const own = rows.filter(row => row.own);
  const count = list => own.filter(({ why }) => list.includes(why)).length;
  return {
    ready: count(['']), check: count(Object.keys(checkNotes)), later: count(['later']), secret: count(['secret']), blocked: count(['blocked']),
  };
}

// 커밋 창을 여는 버튼의 이름입니다. 몇 개를 커밋한다는 말은 정말 커밋하는 마지막 버튼에만 둡니다.
export const commitOpener = '커밋할 파일 고르기';
// 창을 연 뒤에 브랜치가 바뀌었으면 마지막 버튼이 브랜치(branch)도 댑니다. 긴 이름은 가운데를 줄입니다.
const shortBranch = name => { const letters = [...name]; return letters.length > 24 ? letters.slice(0, 12).join('') + '…' + letters.slice(-11).join('') : name; };
export const commitText = (count, branch) => (branch ? shortBranch(branch) + '에 ' : '') + (count ? `파일 ${count}개 커밋` : '커밋');

// 제목 아래 한 줄의 조각입니다. key는 그 수에 드는 파일을 찾을 때 씁니다. 모두 그대로 커밋할 수 있으면 제목과 버튼이 이미 말하므로 비웁니다.
export function commitParts({ total, ready = 0, check = 0, secret = 0, blocked = 0, committed = 0, changed = 0, undone = 0 }) {
  if (ready === total) return [];
  return [[committed, '커밋함', 'committed'], [ready, '커밋 가능', 'ready'], [check, '확인 필요', 'check'], [secret, '비밀 파일', 'secret'],
    [blocked, '커밋할 수 없음', 'blocked'], [changed, '실행 결과와 다름', 'changed'], [undone, '되돌림', 'undone']]
    .filter(([count]) => count).map(([count, word, key]) => ({ key, text: `${count}개 ${word}` }));
}
export function commitLine(counts) {
  const parts = commitParts(counts);
  return parts.length ? `${counts.total}개 중 ${parts.map(({ text }) => text).join(' · ')}` : '';
}

// 커밋할 파일 한 줄의 설명입니다. 호스트가 알려 준 까닭(label)이 이미 말하는 '새 파일'과 '스테이징'은 되풀이하지 않습니다.
// Node 호스트는 Git 상태를 after가 아니라 status에 적습니다.
const commitLabel = file => [
  file.from ? renameLabel(file.same) : file.reason !== 'unfamiliar' && changeLabel({ ...file, after: file.after ?? file.status }), modeLabel(file), file.label, file.staged && file.reason !== 'staged' && '스테이징됨',
].filter(Boolean).join(' · ');

// 거절당한 뒤 다시 읽은 상태(status)로 창의 줄을 고쳐 적을 때 씁니다. 줄마다 무엇이 바뀌었는지(label)와 늘고 준 줄 수입니다.
export const commitFacts = status => byName(commitRows(status).map(row => ({ path: row.path, label: commitLabel(row), added: row.added, removed: row.removed })));

// 커밋은 파일을 통째로 담습니다. 확인이 필요한 까닭과 실행 전부터 있던 변경은 서로 다른 사실이라 함께 적습니다. start는 그 실행의 이름입니다.
function commitNote(row, start) {
  const reason = row.why === 'secret' ? '비밀 정보가 들어 있을 수 있어 여기서는 커밋하지 않습니다.' : row.why === 'blocked' ? blockedNotes[row.reason] : checkNote(row.why, start);
  const more = lockedWhy.includes(row.why) ? '' : row.earlier ? `${start} 전부터 있던 변경도 함께 커밋됩니다.` : !reason && row.mixed && '직접 고친 내용도 함께 커밋될 수 있습니다.';
  // 고를 수 없는 파일에는 무엇을 보지 못했는지가 상관이 없습니다.
  const { [lockedWhy.includes(row.why) ? '' : row.unseen]: unseen } = { part: '화면에는 앞부분만 보였습니다.', binary: '글자 파일이 아니라 내용은 보이지 못했습니다.' };
  return [row.from && renameNote(row.from), reason, more, unseen].filter(Boolean).join(' ');
}

// 선택한 브랜치가 없으면(detached HEAD) 커밋이 어느 브랜치에도 남지 않습니다. 호스트도 거절합니다.
const noBranch = branch => branch === 'HEAD';
export const branchBlock = branch => (noBranch(branch) ? '선택한 브랜치가 없어 커밋할 수 없습니다. 브랜치를 만들거나 선택한 뒤 다시 여세요.' : '');
// 브랜치 이름은 눈에 띄게(strong) 적습니다.
export const commitLead = branch => branchBlock(branch) || (branch ? ['고른 파일만 ', { strong: branch }, ' 브랜치에 커밋합니다.'] : '고른 파일만 지금 브랜치에 커밋합니다.');

// workflow: GET git-workflow의 응답, own·claims·shown: commitRows와 같습니다. earlier: 어느 파일인지는 모르지만 실행 전부터 커밋하지 않은 변경이 있었는지
// message가 있으면 초안 대신 씁니다. 이미 커밋한 실행(again)의 남은 파일에는 앞 커밋의 초안이 맞지 않으므로 비워 둡니다.
export function commitChoices(workflow, { own, claims, shown, tasks, request, earlier = false, message, again = false } = {}) {
  const { branch } = workflow;
  const start = runName(own);
  const rows = orderFiles(commitRows(workflow, { own, claims, shown }));
  const locked = row => lockedWhy.includes(row.why);
  const row = file => ({
    path: file.path, paths: file.paths, label: commitLabel(file), checked: file.own && !file.why, disabled: locked(file), note: commitNote(file, start), added: file.added, removed: file.removed,
  });
  const listed = match => rows.filter(match).map(row);
  const ready = rows.filter(file => file.own && !file.why);
  const fits = withinLimit(ready);
  return {
    title: commitOpener,
    lead: commitLead(branch), blocked: branchBlock(branch),
    message: { label: '커밋 메시지', value: message ?? (again ? '' : commitMessage({ tasks, request })), max: messageMax, hint: again ? '남은 파일에서 무엇을 바꿨는지 적으세요' : '무엇을 바꿨는지 적으세요', act: '커밋', missing: '커밋 메시지를 적으면 커밋할 수 있습니다.' },
    busy: '커밋하는 중입니다…', failed: '커밋하지 못했습니다',
    groups: [
      { title: '확인이 필요한 파일', hint: '골라 두지 않았습니다. 커밋에 넣으려면 직접 고르세요.', files: listed(file => file.own && needsCheck(file.why)) },
      { title: own ? '이 실행이 바꾼 파일' : '커밋하지 않은 변경', files: fits.map(row), rest: ready.length - fits.length },
      { title: '여기서 커밋할 수 없는 파일', files: listed(file => file.own && locked(file)) },
      { title: '그 밖의 변경', files: listed(file => !file.own) },
    ],
    // 두 이름 가운데 하나를 커밋할 수 없는 파일은 두 줄로 남습니다. 고른 쪽만 담기면 어떻게 되는지 버튼 옆에서 알립니다.
    warn: paths => {
      const half = rows.find(({ path, from, renamedFrom, renamedTo }) => !from && (renamedFrom || renamedTo) && paths.includes(path));
      return half ? `${half.path}은(는) 이름을 바꾼 파일의 한쪽입니다. 다른 쪽(${half.renamedFrom || half.renamedTo})은 이 커밋에 담기지 않습니다.` : '';
    },
    notes: [
      earlier && `${start} 전부터 커밋하지 않은 변경이 있었습니다. 같은 파일에 있던 예전 변경도 함께 커밋됩니다.`,
      ready.length > fits.length && `한 번에 ${commitMax}개까지 커밋할 수 있습니다. 나머지는 이 커밋이 끝난 뒤 다시 커밋하세요.`,
    ].filter(Boolean),
    verb: count => commitText(count),
  };
}

const messageLines = [2, 6];

// 고른 파일로 한 가지 일을 하는 창을 여는 함수를 만듭니다. act({ files, message })가 실패하면 창을 닫지 않고 까닭을 보입니다.
// 그 오류가 창을 연 뒤에 바뀐 파일(changed)이나 바뀐 것이 없어진 파일(gone)을 알려 주면 그 줄에 적고 선택에서 뺍니다. facts.get(경로)는 다시 읽은 상태의 말과 줄 수이고(commitFacts), look은 그 내용을 보러 가는 버튼이고, lead는 창의 첫 줄을, verb는 버튼의 말을 바꿉니다.
// blocked는 지금은 어느 파일도 보낼 수 없는 까닭입니다. 첫 줄(lead)이 그 까닭을 말하고 버튼은 꺼 둡니다. 실패한 뒤의 오류도 blocked를 알려 줄 수 있습니다.
// 창을 먼저 닫았으면 실패는 lost가 전합니다.
// 보내는 길은 버튼과 ⌘Enter뿐입니다. 체크 상자에서 누른 Enter는 그 상자를 고르거나 뺄 뿐입니다.
// closed는 창을 치운 뒤에 부릅니다. 창을 연 버튼이 그사이 사라졌으면 초점을 둘 곳을 여기서 정합니다.
// canType은 글을 쓸 칸에 초점을 두어도 되는지입니다. 휴대폰에서는 자판이 파일 목록을 가리므로 두지 않습니다.
// pause(창)는 창이 막 열렸거나 막 거절당했을 때 부릅니다. 이어 누른 손이 그 안에서 일하지 않게 합니다(press-guard.js의 restWindow).
export function createFilePicker({ node, button, openModal, pause = () => {}, canType = () => true, commandKey = '⌘' }) {
  let groupCount = 0;
  const leadNodes = lead => [lead].flat().map(piece => (piece.strong ? node('strong', 'pick-branch', piece.strong) : piece));

  function counts(file) {
    const element = node('span', 'pick-counts');
    element.append(...countNodes(file));
    return element;
  }

  // 파일 한 줄입니다. 창을 연 뒤에 알게 된 것은 mark가 이름 옆에 적고, 다시 읽은 말과 줄 수는 tell이 고쳐 적습니다.
  function fileRow(file, whole) {
    const element = node(whole ? 'div' : 'label', 'pick-row');
    const box = whole ? null : node('input', 'pick-box');
    if (box) {
      Object.assign(box, { type: 'checkbox', value: file.path, checked: file.checked, disabled: file.disabled });
      element.append(box);
    }
    const line = node('span', 'pick-line');
    const name = pathNode(file.path);
    const news = node('span', 'pick-label is-check');
    const tell = facts => line.replaceChildren(name, ...(facts.label ? [node('span', 'pick-label', facts.label)] : []), news, counts(facts));
    tell(file);
    element.append(line);
    if (file.note) element.append(node('span', 'pick-note', file.note));
    return { file, element, box, paths: file.paths || [file.path], locked: Boolean(file.disabled), tell, mark: text => { news.textContent = text; } };
  }

  // 파일 묶음 하나입니다. 고를 파일이 여럿이면 제목과 같은 줄에 한꺼번에 고르거나 빼는 버튼을 둡니다. rest는 한 번에 담을 수 없어 적지 않은 파일의 수입니다.
  function fileGroup({ title, hint, files, rest = 0 }, whole, changed) {
    const element = node('div', 'pick-group');
    element.dataset.press = 'repeat';
    const name = node('h3', 'pick-title', `${title} ${files.length + rest}개`);
    name.id = 'pick-group-' + (++groupCount);
    element.setAttribute('role', 'group');
    element.setAttribute('aria-labelledby', name.id);
    const rows = files.slice(0, commitMax).map(file => fileRow(file, whole));
    const hidden = files.length - rows.length + rest;
    const open = () => rows.filter(({ box, locked }) => box && !locked);
    const all = () => open().every(({ box }) => box.checked);
    const toggle = button('quiet-button pick-all', '', () => {
      const checked = !all();
      for (const { box } of open()) box.checked = checked;
      changed();
    });
    const head = node('div', 'pick-head');
    head.append(name, ...(open().length > 1 ? [toggle] : []));
    element.append(head, ...(hint ? [node('p', 'field-hint', hint)] : []), ...rows.map(row => row.element));
    if (hidden) element.append(node('p', 'field-hint', `목록이 길어 ${hidden}개는 보이지 않습니다.`));
    return { element, rows, open, sync: () => { toggle.textContent = all() ? '모두 선택 해제' : '모두 선택'; } };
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
    let { blocked = '', verb } = choice;
    const groups = choice.groups.filter(group => group.files.length).map(group => fileGroup(group, choice.whole, () => sync()));
    const rows = () => groups.flatMap(group => group.open());
    const picked = () => rows().filter(({ box }) => box.checked);
    const pickedPaths = () => picked().flatMap(({ paths }) => paths);
    const field = choice.message && messageField(choice.message);
    // 버튼이 꺼져 있으면 그 까닭을, 보내는 중이면 무엇을 하는지를 버튼 옆에 적습니다.
    function sync() {
      const count = picked().length;
      const none = !choice.whole && !count;
      const missing = none ? '고른 파일이 없습니다.' : field && !field.input.value.trim() ? choice.message.missing : '';
      send.textContent = verb(count);
      send.disabled = Boolean(blocked || missing);
      chosen.textContent = choice.whole || none ? '' : `${rows().length}개 중 ${count}개 선택`;
      progress.textContent = busy ? choice.busy || '' : blocked ? '' : missing;
      warning.textContent = choice.warn?.(pickedPaths()) || '';
      keys.hidden = busy || send.disabled;
      form.classList.toggle('is-busy', busy);
      cancel.textContent = busy ? '창 닫기' : '취소';
      for (const { box } of rows()) box.disabled = busy;
      if (field) field.input.readOnly = busy;
      // 보내는 동안에는 잠갔다는 표시만 합니다. 꺼 버리면 초점이 사라져, 실패한 뒤 다시 누를 자리를 잃습니다.
      if (busy) send.setAttribute('aria-disabled', 'true');
      else send.removeAttribute('aria-disabled');
      for (const group of groups) group.sync();
    }
    const lead = node('p', 'pick-lead');
    lead.append(...leadNodes(choice.lead));
    body.append(lead, ...(field ? [field.wrap] : []), ...groups.map(group => group.element), ...choice.notes.map(text => node('p', 'field-hint', text)));
    const warning = node('p', 'pick-warning');
    warning.setAttribute('role', 'status');
    const actions = node('div', 'dialog-actions');
    const typing = Boolean(field) && canType();
    const progress = node('span', 'pick-progress');
    progress.setAttribute('role', 'status');
    const chosen = node('span', 'pick-chosen');
    const cancel = button('quiet-button', '취소', () => dialog.close());
    cancel.dataset.press = 'leave';
    const keys = node('span', 'pick-keys', typing ? `${commandKey}Enter로 ${choice.message.act}` : '');
    actions.append(progress, keys, chosen, cancel, send);
    form.append(body, alert, warning, actions);
    form.addEventListener('input', sync);
    form.addEventListener('keydown', event => {
      if (event.key !== 'Enter' || event.isComposing) return;
      const box = rows().find(row => row.box === event.target)?.box;
      const sends = event.metaKey || event.ctrlKey;
      if (!sends && !box) return;
      event.preventDefault();
      if (busy || event.repeat) return;
      if (sends) return send.disabled ? undefined : form.requestSubmit();
      box.checked = !box.checked;
      sync();
    });
    form.addEventListener('submit', async event => {
      event.preventDefault();
      if (busy) return;
      busy = true;
      alert.replaceChildren();
      const files = choice.whole ? undefined : pickedPaths();
      sync();
      try {
        await choice.act({ files, message: field?.input.value.trim() });
        dialog.close();
      } catch (error) {
        if (!document.body.contains(dialog)) return choice.lost?.(error);
        const has = (row, list) => row.paths.some(path => list?.includes(path));
        if (error.facts) for (const row of groups.flatMap(group => group.rows)) row.tell(has(row, error.gone) ? {} : error.facts.get(row.file.path) || row.file);
        for (const row of rows()) {
          const gone = has(row, error.gone);
          if (!gone && !has(row, error.changed)) continue;
          row.box.checked = false;
          row.locked = row.box.disabled = gone;
          row.mark(gone ? '변경이 없어짐' : '다시 바뀜');
        }
        const { look } = error;
        if (error.lead) lead.replaceChildren(...leadNodes(error.lead));
        blocked = error.blocked ?? blocked;
        verb = error.verb || verb;
        // 두 번 누르기의 둘째 누름이 거절을 읽기도 전에 다시 보내지 않게 합니다.
        pause(dialog);
        alert.replaceChildren(node('strong', '', choice.failed), node('p', '', error.message), ...(look ? [button('quiet-button', look.label, () => {
          const text = field?.input.value;
          dialog.close();
          look.act(text);
        })] : []));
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
    pause(dialog);
    if (!typing) return;
    // 첫 줄의 끝에서 이어 씁니다. 줄을 골라 두면 버튼을 연 Enter에 이어진 Enter가 초안을 지웁니다.
    field.input.focus();
    const [subject] = field.input.value.split('\n');
    field.input.setSelectionRange(subject.length, subject.length);
  };
}
