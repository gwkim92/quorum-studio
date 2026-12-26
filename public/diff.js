import { splitPath } from './layout-rules.js';

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

// 화면에 보일 변경 내용 줄입니다(D1). 파일마다 첫 @@ 앞의 머리 줄(diff --git, index, ---, +++, mode 등)은
// 사람이 읽을 내용이 아니라서 빼고, 더한 줄·뺀 줄 수도 그 밖에서만 셉니다. 복사와 되돌리기는 원문(result.content)을 그대로 씁니다.
export function diffDisplayLines(content) {
  const lines = [];
  let added = 0;
  let removed = 0;
  let inHeader = false;
  for (const line of String(content || '').split('\n')) {
    if (line.startsWith('diff --git ')) { inHeader = true; continue; }
    if (line.startsWith('@@')) inHeader = false;
    // 되돌리기 기록에서 만든 내용에는 diff --git 줄이 없습니다.
    else if (inHeader || !lines.length && /^(?:---|\+\+\+|(?:old|new) mode) /u.test(line)) continue;
    let kind = 'is-ctx';
    if (line.startsWith('@@')) kind = 'is-hunk';
    else if (line.startsWith('+')) { kind = 'is-add'; added++; }
    else if (line.startsWith('-')) { kind = 'is-del'; removed++; }
    else if (line.startsWith('\\')) kind = 'is-meta';
    lines.push({ kind, text: line });
  }
  while (lines.length && lines.at(-1).kind === 'is-ctx' && lines.at(-1).text === '') lines.pop();
  return { lines, added, removed };
}

// 구간 머리 '@@ -a,b +c,d @@ 문맥'을 읽습니다(5C). ',b'·',d'가 없으면 1줄입니다. 읽지 못하면 null입니다.
export function parseHunkHeader(line) {
  const match = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@(.*)$/.exec(String(line || ''));
  if (!match) return null;
  return {
    oldStart: Number(match[1]), oldCount: match[2] === undefined ? 1 : Number(match[2]),
    newStart: Number(match[3]), newCount: match[4] === undefined ? 1 : Number(match[4]),
    context: match[5].trim(),
  };
}

const lineSpan = (start, count) => (count === 1 ? start + '행' : start + '–' + (start + count - 1) + '행');

// 구간 머리를 읽을 수 있는 말로 바꿉니다: '14–19행'. 번호는 늘 바뀐 뒤의 파일에서 셉니다. 지운 파일에는 그런 줄이 없어 '1–4행 삭제'입니다.
// 머리 뒤에 Git이 붙인 문맥(함수 이름 등)이 있으면 ' · ' 뒤에 둡니다. 읽지 못하면 원문을 그대로 돌려줍니다.
export function hunkLabel(line) {
  const hunk = parseHunkHeader(line);
  if (!hunk || (!hunk.oldCount && !hunk.newCount)) return String(line || '');
  const range = hunk.newCount ? lineSpan(hunk.newStart, hunk.newCount) : lineSpan(hunk.oldStart, hunk.oldCount) + ' 삭제';
  return hunk.context ? range + ' · ' + hunk.context : range;
}

// diffDisplayLines의 줄마다 옛 줄 번호(oldNo)·새 줄 번호(newNo)를 매깁니다(5C). 번호는 구간 머리에서 다시 시작합니다.
// 추가 줄은 옛 번호가, 삭제 줄은 새 번호가 비고(null), 구간 머리·'\ No newline at end of file'·첫 구간 앞 줄은 둘 다 빕니다.
// 구간 머리에는 읽을 수 있는 말(label)을 붙입니다. 원문 글자(text)는 바꾸지 않습니다.
export function numberDiffLines(lines) {
  let oldNo = null;
  let newNo = null;
  return lines.map(line => {
    if (line.kind === 'is-hunk') {
      const hunk = parseHunkHeader(line.text);
      oldNo = hunk ? hunk.oldStart : null;
      newNo = hunk ? hunk.newStart : null;
      return { ...line, oldNo: null, newNo: null, label: hunkLabel(line.text) };
    }
    if (line.kind === 'is-meta' || oldNo === null) return { ...line, oldNo: null, newNo: null };
    if (line.kind === 'is-add') return { ...line, oldNo: null, newNo: newNo++ };
    if (line.kind === 'is-del') return { ...line, oldNo: oldNo++, newNo: null };
    return { ...line, oldNo: oldNo++, newNo: newNo++ };
  });
}

// 달라진 파일 한 줄의 표시 이름입니다(5C). before·after는 실행 전후 git status --porcelain의 두 글자 코드입니다.
// 실행 뒤 코드가 없으면 '변경 해소', 새로 생긴 파일(추적하지 않는 ??, 스테이징한 A)은 '새 파일', 실행 뒤 코드에 D가 있으면(충돌 표시 U 제외) '삭제'입니다.
export function changeLabel(file) {
  const after = String(file?.after || '');
  if (!after) return '변경 해소';
  if (after.includes('D') && !after.includes('U')) return '삭제';
  if (!file.before && (after === '??' || (after.includes('A') && !/AA|U/.test(after)))) return '새 파일';
  return '변경';
}

// 실행 상세의 작업 한 줄 요약(C)입니다. 작업마다 상태 이름을 받아 '작업 N개 · 완료 N · 보류 N'으로 셉니다.
// 상태는 처음 나온 순서대로 적습니다.
export function runTasksSummaryText(labels) {
  const counts = new Map();
  for (const label of labels) counts.set(label, (counts.get(label) || 0) + 1);
  return ['작업 ' + labels.length + '개', ...[...counts].map(([label, count]) => label + ' ' + count)].join(' · ');
}

// 파일 경로 표시(D1): [폴더/][이름][.확장자]를 한 줄에 두고, 모자라면 이름을 둘째 줄로 내립니다(두 줄 이내).
// 폴더가 길면 앞쪽을 말줄임하고(마지막 폴더가 보이도록), 이름이 길면 이름 가운데 끝을 줄이되 확장자는 늘 보입니다.
// 줄바꿈은 폴더 끝의 / 뒤에서만 일어납니다. 전체 경로는 title로 봅니다.
export function pathNode(path, className = '') {
  const { dir, stem, ext } = splitPath(path);
  const code = el('code', (className ? className + ' ' : '') + 'path-code');
  code.title = path;
  if (dir) {
    const folder = el('span', 'path-dir');
    const text = el('bdi', '', dir);
    text.dir = 'ltr';
    folder.append(text);
    code.append(folder);
  }
  const name = el('span', 'path-name');
  name.append(el('span', 'path-stem', stem));
  if (ext) name.append(el('span', 'path-ext', ext));
  code.append(name);
  return code;
}

// 더한 줄과 뺀 줄의 수입니다. 없는 쪽은 0이라고 적지 않습니다.
export const fileName = path => String(path).split('/').at(-1);
// 긴 이름을 줄일 때 남겨 두는 끝의 글자 수입니다.
const nameEnd = 14;
// 폴더 없이 이름만 적습니다. 자리가 모자라면 가운데가 줄어듭니다(.file-path-name). 비슷한 이름은 끝이 다릅니다.
export function nameNode(path) {
  const letters = [...fileName(path).normalize('NFC')];
  const at = letters.length > 2 * nameEnd ? letters.length - nameEnd : letters.length;
  const name = el('span', 'file-path-name');
  name.append(...[letters.slice(0, at), letters.slice(at)].filter(({ length }) => length).map(piece => el('span', '', piece.join(''))));
  return name;
}
export function countNodes({ added = 0, removed = 0 } = {}) {
  return [
    ...(added ? [el('span', 'diff-stat is-add', '+' + added)] : []),
    ...(removed ? [el('span', 'diff-stat is-del', '−' + removed)] : []),
  ];
}

// 가로로 넘치는 Diff는 오른쪽 끝을 흐려 더 있음을 보이고, 끝까지 밀면 흐림을 없앱니다. 넘치는 동안에는 키보드로도 밀 수 있게 초점을 받습니다.
function watchOverflow(scroller, frame, name) {
  const update = () => {
    frame.classList.toggle('has-more-right', scroller.scrollLeft + scroller.clientWidth < scroller.scrollWidth - 1);
    const wide = scroller.scrollWidth > scroller.clientWidth + 1;
    if (wide === (scroller.getAttribute('role') === 'region')) return;
    for (const [key, value] of [['role', 'region'], ['tabindex', '0'], ['aria-label', name + ' 변경 내용']]) {
      if (wide) scroller.setAttribute(key, value);
      else scroller.removeAttribute(key);
    }
  };
  scroller.addEventListener('scroll', update, { passive: true });
  if (typeof ResizeObserver === 'function') new ResizeObserver(update).observe(scroller);
  globalThis.requestAnimationFrame?.(update);
}

const noDiffTexts = {
  denied: '비밀 정보가 들어 있을 수 있는 파일이라 내용을 보이지 않습니다.',
  binary: '글자 파일이 아니라서 변경 내용을 보일 수 없습니다.',
  empty: '마지막 커밋과 다른 점이 없습니다. 이미 커밋했거나 되돌린 파일일 수 있습니다.',
  missing: '비교할 원본이 더는 없습니다. 커밋했다면 Git 기록에서 볼 수 있습니다.',
  unavailable: '변경 내용을 불러오지 못했습니다.',
  mode: '내용은 그대로이고 실행 권한만 바뀌었습니다.',
  blank: '빈 파일이라 보일 내용이 없습니다.',
};
// 줄이 하나도 바뀌지 않은 Diff입니다. 호스트는 머리 줄로만 까닭을 알려 줍니다.
function kindOf({ kind, content = '' }) {
  if (noDiffTexts[kind] || /^(?:@@| |\+(?!\+\+ )|-(?!-- ))/mu.test(content)) return kind;
  return /^new mode /mu.test(content) ? 'mode' : /^(?:---|\+\+\+) \/dev\/null$|^(?:new|deleted) file mode /mu.test(content) ? 'blank' : kind;
}
export const hasDiff = result => !noDiffTexts[kindOf(result)];

// 내용을 볼 수 없는 파일은 이름 옆에 짧게 적고 긴 까닭은 설명(title)에 둡니다. 다시 읽거나 커밋을 찾아보면 되는 경우는 본문에 적으므로 null입니다.
const noDiffLabels = { denied: '내용 숨김', binary: '볼 수 없는 파일', mode: '실행 권한만 바뀜', blank: '빈 파일' };
export function noDiffLabel(result) {
  const kind = kindOf(result);
  return noDiffLabels[kind] ? { text: noDiffLabels[kind], title: result.message || noDiffTexts[kind] } : null;
}

// 실행할 수 있는 새 파일(program)과 실행 권한이 바뀐 파일입니다. 바뀐 권한은 호스트가 알려 주거나(executable) 읽은 내용의 머리 줄에 있습니다. 줄만 보아서는 어느 쪽도 알 수 없습니다.
export const modeLabel = ({ program, executable, content = '' } = {}) => (program ? '실행 파일' : typeof executable === 'boolean' || /^new mode /mu.test(content) ? '실행 권한 바뀜' : '');

// 화면 줄이 아니라 원문을 그대로 복사합니다.
export async function copyDiff(result) {
  try {
    await navigator.clipboard.writeText(result.content || '');
    return true;
  } catch {
    const area = document.createElement('textarea');
    area.value = result.content || '';
    area.setAttribute('readonly', '');
    area.className = 'sr-only';
    document.body.append(area);
    area.select();
    try { return document.execCommand('copy'); } catch { return false; } finally { area.remove(); }
  }
}

// 줄 하나에 의견을 적는 칸입니다. 한 번에 하나만 엽니다.
function commentForm({ lineNo, kind }, add, cancelled) {
  const form = el('form', 'diff-comment-form');
  Object.assign(form.dataset, { line: String(lineNo), kind });
  const input = el('input', 'diff-comment-input');
  input.type = 'text';
  input.maxLength = 400;
  input.placeholder = `${lineNo}행에 남길 의견을 적으세요`;
  input.setAttribute('aria-label', `${lineNo}행에 남길 의견`);
  input.required = true;
  const submit = el('button', 'primary diff-comment-submit', '추가');
  submit.type = 'submit';
  const cancel = el('button', 'quiet-button', '취소');
  cancel.type = 'button';
  cancel.addEventListener('click', () => {
    form.remove();
    cancelled?.();
  });
  form.addEventListener('submit', event => {
    event.preventDefault();
    const note = input.value.trim();
    if (!note) return;
    form.remove();
    add(note);
  });
  form.append(input, submit, cancel);
  return { form, input };
}

// 쓰던 의견입니다. 파일을 새로 그린 뒤 같은 줄에서 이어 씁니다. 그 줄이 없어졌으면 가장 가까운 앞줄에서 엽니다.
export function commentDraft(body) {
  const form = body.querySelector('.diff-comment-form');
  return form && { line: Number(form.dataset.line), kind: form.dataset.kind, note: form.querySelector('.diff-comment-input').value };
}
export function openComment(body, draft) {
  if (!draft) return;
  const adds = [...body.querySelectorAll('.diff-comment-trigger')];
  const at = add => Number(add.dataset.line);
  const same = adds.filter(add => at(add) === draft.line);
  const add = same.find(item => item.dataset.kind === draft.kind) || same[0] || adds.filter(item => at(item) < draft.line).at(-1) || adds[0];
  add?.click();
  const input = body.querySelector('.diff-comment-input');
  if (input) input.value = draft.note;
}

// 의견이 어느 줄의 것인지 말할 때만 두 번호를 다 적습니다. 화면에는 번호 하나만 보입니다.
function commentCard(comment, { oldNo, newNo }, remove) {
  const card = el('div', 'diff-inline-comment');
  const both = oldNo !== null && newNo !== null && oldNo !== newNo;
  card.append(el('span', 'diff-inline-comment-loc', `${comment.lineNo}행 의견`),
    ...(both ? [el('span', 'sr-only', `바꾸기 전 ${oldNo}행`)] : []),
    el('span', 'diff-inline-comment-note', comment.note));
  if (remove) {
    const del = el('button', 'quiet-button', '삭제');
    del.type = 'button';
    del.setAttribute('aria-label', `${comment.lineNo}행 의견 삭제`);
    del.addEventListener('click', () => remove(comment.id));
    card.append(del);
  }
  return card;
}

// 바꾼 줄의 둘째 줄부터는 그 줄이 들여 쓴 만큼에서 조금 더 들여 시작합니다. 두 칸씩 세고, 깊은 줄은 글 쓸 자리가 남게 열두 칸에서 멈춥니다.
const deepest = 12;
function indentClass(content) {
  let columns = 0;
  for (const letter of content) {
    if (letter !== ' ' && letter !== '\t' || columns >= deepest) break;
    columns += letter === '\t' ? 4 : 1;
  }
  const step = Math.min(deepest, columns - columns % 2);
  return step ? ' in-' + step : '';
}

// 뺀 줄 바로 뒤에 같은 수의 더한 줄이 오면 하나씩 짝지어, 달라진 낱말만 더 진하게 합니다. 앞뒤로 같은 글자를 빼고 남은 가운데가 달라진 곳입니다.
// 값싸게만 합니다. 긴 줄은 견주지 않고, 파일 하나에서 정한 수까지만 짝짓습니다. 거의 다 다른 두 줄은 새로 쓴 줄이라 표시하지 않습니다.
const markLimit = { length: 400, pairs: 200, same: 0.3 };
const inWord = /[\p{L}\p{N}\p{M}\p{Cs}\u200d_]/u;
export function changedPart(before, after) {
  const longest = Math.max(before.length, after.length);
  const shortest = Math.min(before.length, after.length);
  if (before === after || longest > markLimit.length) return null;
  const cutsWord = (text, at) => at > 0 && at < text.length && inWord.test(text[at - 1]) && inWord.test(text[at]);
  let start = 0;
  while (start < shortest && before[start] === after[start]) start++;
  while (cutsWord(before, start) || cutsWord(after, start)) start--;
  let end = 0;
  while (end < shortest - start && before.at(-1 - end) === after.at(-1 - end)) end++;
  while (end && (cutsWord(before, before.length - end) || cutsWord(after, after.length - end))) end--;
  const same = before.slice(0, start).trim().length + (end ? before.slice(-end).trim().length : 0);
  if (same < markLimit.same * Math.max(before.trim().length, after.trim().length)) return null;
  return [[start, before.length - end], [start, after.length - end]];
}
function markChanges(lines) {
  const marks = new Map();
  let pairs = 0;
  for (let at = 0; at < lines.length && pairs < markLimit.pairs; at++) {
    if (lines[at].kind !== 'is-del') continue;
    const first = at;
    while (lines[at]?.kind === 'is-del') at++;
    const count = at - first;
    let added = 0;
    while (lines[at + added]?.kind === 'is-add') added++;
    if (added === count) for (let row = 0; row < count && pairs < markLimit.pairs; row++, pairs++) {
      const pair = [lines[first + row], lines[at + row]];
      const parts = changedPart(...pair.map(({ text }) => text.slice(1)));
      if (parts) pair.forEach((line, side) => marks.set(line, parts[side]));
    }
    at += added - 1;
  }
  return marks;
}
function textNode(content, part) {
  const text = el('span', 'diff-text' + indentClass(content), part ? undefined : content === '' ? ' ' : content);
  if (part) text.append(...[content.slice(0, part[0]), part[0] < part[1] ? el('mark', 'diff-mark', content.slice(...part)) : '', content.slice(part[1])].filter(Boolean));
  return text;
}

// 화면에 보일 글입니다. 구간 머리는 줄 번호로, Git의 안내(\ No newline…)는 읽을 수 있는 말로 바꿉니다.
function lineParts({ kind, text, label }) {
  if (kind === 'is-hunk') return { sign: '', content: label, original: text };
  if (kind === 'is-meta') return { sign: '', content: text === '\\ No newline at end of file' ? '파일 끝 줄바꿈 없음' : text.replace(/^\\\s*/u, ''), original: text };
  return kind !== 'is-ctx' || text.startsWith(' ') ? { sign: { '+': '+', '-': '−' }[text[0]] || '', content: text.slice(1) } : { sign: '', content: text };
}

// 파일 하나의 변경 내용입니다. 줄마다 [번호][+/− 기호][내용] 칸이고, 번호는 바뀐 뒤의 번호(뺀 줄만 바꾸기 전의 번호)입니다.
// 번호와 기호 칸은 선택·복사되지 않습니다(styles.css). 보일 내용이 없는 파일은 까닭을 적습니다.
// 의견을 남기는 +는 번호와 내용을 가리지 않게 기호 칸에 뜹니다. 손가락으로는 줄을 누르면(is-picked) 나타납니다.
export function diffBody(result, { comments = [], onAddComment, onRemoveComment, onCancelComment } = {}) {
  if (!hasDiff(result)) return [el('p', 'diff-empty field-hint', result.message || noDiffTexts[kindOf(result)])];
  const lines = numberDiffLines(diffDisplayLines(result.content).lines);
  const marks = markChanges(lines);
  const widest = Math.max(0, ...lines.map(line => line.newNo ?? line.oldNo ?? 0));
  const body = el('div', 'diff-lines digits-' + Math.min(6, Math.max(3, String(widest).length)));
  let open;
  let adds = 0;
  body.addEventListener('click', event => {
    const row = event.target.closest?.('.diff-line');
    for (const picked of body.querySelectorAll('.is-picked')) if (picked !== row) picked.classList.remove('is-picked');
    row?.classList.add('is-picked');
  });
  for (const line of lines) {
    const { kind, newNo, oldNo } = line;
    const { sign, content, original } = lineParts(line);
    const lineNo = newNo ?? oldNo;
    const row = el('div', 'diff-line ' + kind);
    if (original) row.title = original;
    const number = el('span', 'diff-no', lineNo === null ? '' : String(lineNo));
    number.setAttribute('aria-hidden', 'true');
    row.append(number, el('span', 'diff-sign', sign), textNode(content, marks.get(line)));
    body.append(row);
    if (!lineNo) continue;
    if (onAddComment) {
      const add = el('button', 'diff-comment-trigger', '+');
      add.type = 'button';
      add.tabIndex = adds++ ? -1 : 0;
      Object.assign(add.dataset, { line: String(lineNo), kind });
      add.title = `${lineNo}행에 의견 남기기`;
      add.setAttribute('aria-label', add.title);
      add.addEventListener('click', () => {
        open?.remove();
        const { form, input } = commentForm({ lineNo, kind }, note => onAddComment({ path: result.path, lineNo, kind, code: content, note }), onCancelComment);
        open = form;
        row.after(form);
        input.focus();
      });
      row.append(add);
    }
    body.append(...comments.filter(item => item.lineNo === lineNo && (!item.kind || item.kind === kind)).map(item => commentCard(item, line, onRemoveComment)));
  }
  const frame = el('div', 'diff-scroll');
  frame.append(body);
  watchOverflow(body, frame, String(result.path || '파일').split('/').at(-1));
  return [frame, ...(result.truncated ? [el('p', 'field-hint diff-truncated', '파일이 커서 앞부분만 보입니다.')] : [])];
}

// 파일 하나만 따로 보이는 화면(작업 도구 창)에서 씁니다. 변경 보기는 changes-ui.js가 그립니다.
export function renderDiff(container, result) {
  if (!container) return;
  if (!result) return container.replaceChildren();
  const head = el('div', 'diff-header');
  head.append(pathNode(result.path || '파일', 'diff-path'), ...(hasDiff(result) ? countNodes(diffDisplayLines(result.content)) : []));
  container.replaceChildren(head, ...diffBody(result));
}
