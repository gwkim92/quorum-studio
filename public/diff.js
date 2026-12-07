import { splitPath } from './layout-rules.js';

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function popoutIcon() {
  const ns = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(ns, 'svg');
  for (const [k, v] of [['viewBox', '0 0 16 16'], ['width', '16'], ['height', '16'], ['fill', 'none'], ['stroke', 'currentColor'], ['stroke-width', '1.5'], ['stroke-linecap', 'round'], ['stroke-linejoin', 'round'], ['aria-hidden', 'true']]) {
    svg.setAttribute(k, v);
  }
  const path = document.createElementNS(ns, 'path');
  path.setAttribute('d', 'M9.5 2.75h3.75V6.5M13.25 2.75 7.75 8.25M7 3.5H4.25A1.5 1.5 0 0 0 2.75 5v6.75a1.5 1.5 0 0 0 1.5 1.5H11a1.5 1.5 0 0 0 1.5-1.5V9');
  svg.append(path);
  return svg;
}

// 화면에 보일 Diff 줄입니다(D1). 파일마다 첫 @@ 앞의 머리 줄(diff --git, index, ---, +++, mode 등)은
// 사람이 읽을 내용이 아니라서 빼고, 더한 줄·뺀 줄 수도 그 밖에서만 셉니다. Diff 복사·되돌리기는 원문(result.content)을 그대로 씁니다.
export function diffDisplayLines(content) {
  const lines = [];
  let added = 0;
  let removed = 0;
  let inHeader = false;
  for (const line of String(content || '').split('\n')) {
    if (line.startsWith('diff --git ')) { inHeader = true; continue; }
    if (line.startsWith('@@')) inHeader = false;
    else if (inHeader || ((line.startsWith('--- ') || line.startsWith('+++ ')) && !lines.length)) continue;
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

// 구간 머리를 읽을 수 있는 말로 바꿉니다(5C): '1–48행 → 1–49행', 새 파일은 '1–3행 추가', 지운 파일은 '1–4행 삭제'.
// 머리 뒤에 Git이 붙인 문맥(함수 이름 등)이 있으면 ' · ' 뒤에 둡니다. 읽지 못하면 원문을 그대로 돌려줍니다.
export function hunkLabel(line) {
  const hunk = parseHunkHeader(line);
  if (!hunk || (!hunk.oldCount && !hunk.newCount)) return String(line || '');
  const range = !hunk.oldCount ? lineSpan(hunk.newStart, hunk.newCount) + ' 추가'
    : !hunk.newCount ? lineSpan(hunk.oldStart, hunk.oldCount) + ' 삭제'
      : lineSpan(hunk.oldStart, hunk.oldCount) + ' → ' + lineSpan(hunk.newStart, hunk.newCount);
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
// 실행 뒤 코드가 없으면 '변경 해소', 새로 생긴 추적 안 된 파일은 '새 파일', 실행 뒤 코드에 D가 있으면(충돌 표시 U 제외) '삭제'입니다.
export function changeLabel(file) {
  const after = String(file?.after || '');
  if (!after) return '변경 해소';
  if (after === '??' && !file.before) return '새 파일';
  if (after.includes('D') && !after.includes('U')) return '삭제';
  return '변경';
}

// 실행 상세의 하위 작업 한 줄 요약(C)입니다. 작업마다 상태 이름을 받아 '하위 작업 N개 · 완료 N · 확인 필요 N'으로 셉니다.
// 상태는 처음 나온 순서대로 적습니다.
export function runTasksSummaryText(labels) {
  const counts = new Map();
  for (const label of labels) counts.set(label, (counts.get(label) || 0) + 1);
  return ['하위 작업 ' + labels.length + '개', ...[...counts].map(([label, count]) => label + ' ' + count)].join(' · ');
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

// 가로로 넘치는 Diff는 오른쪽 끝을, 아래로 더 있는 Diff는 아래 끝을 흐려 더 있음을 보이고, 끝까지 밀면 흐림을 없앱니다.
function watchOverflow(scroller, frame) {
  const update = () => {
    frame.classList.toggle('has-more-right', scroller.scrollLeft + scroller.clientWidth < scroller.scrollWidth - 1);
    frame.classList.toggle('has-more-below', scroller.scrollTop + scroller.clientHeight < scroller.scrollHeight - 1);
  };
  scroller.addEventListener('scroll', update, { passive: true });
  if (typeof ResizeObserver === 'function') new ResizeObserver(update).observe(scroller);
  requestAnimationFrame(update);
}

export function renderDiff(container, result, { onRestore, onExpand, comments = [], onAddComment, onRemoveComment } = {}) {
  if (!container) return;
  if (!result) {
    container.replaceChildren();
    return;
  }

  const head = el('div', 'diff-header');
  const titleWrap = el('div', 'diff-title-wrap');
  titleWrap.append(pathNode(result.path || '파일', 'diff-path'));

  const kindMessages = {
    denied: '보안 정책에 따라 .env 계열 파일의 Diff는 표시하지 않습니다.',
    binary: '바이너리 파일은 텍스트 Diff를 표시할 수 없습니다.',
    empty: '현재 HEAD 기준으로 표시할 텍스트 변경 사항이 없습니다.',
    unavailable: 'Git 변경 내용을 불러올 수 없습니다.',
  };

  if (kindMessages[result.kind]) {
    head.append(titleWrap);
    container.replaceChildren(head, el('p', 'diff-empty field-hint', kindMessages[result.kind]));
    return;
  }

  const { lines, added, removed } = diffDisplayLines(result.content);

  const stats = el('div', 'diff-stats');
  if (result.kind === 'new') stats.append(el('span', 'diff-badge is-new', '새 파일'));
  stats.append(el('span', 'diff-stat is-add', '+' + added), el('span', 'diff-stat is-del', '-' + removed));

  // Diff 도구 줄의 버튼은 모두 조용한 버튼 한 단계입니다(5C). 되돌리기는 위험 동작이라 색만 다르고 높이는 같습니다.
  const copyBtn = el('button', 'quiet-button diff-copy', 'Diff 복사');
  copyBtn.type = 'button';
  let timer;
  copyBtn.addEventListener('click', async () => {
    let ok = false;
    try {
      await navigator.clipboard.writeText(result.content || '');
      ok = true;
    } catch {
      const area = document.createElement('textarea');
      area.value = result.content || '';
      area.setAttribute('readonly', '');
      area.className = 'sr-only';
      document.body.append(area);
      area.select();
      try { ok = document.execCommand('copy'); } catch {}
      area.remove();
    }
    if (!ok) return;
    copyBtn.textContent = '복사됨 ✓';
    copyBtn.classList.add('copied');
    clearTimeout(timer);
    timer = setTimeout(() => {
      copyBtn.textContent = 'Diff 복사';
      copyBtn.classList.remove('copied');
    }, 1500);
  });

  const right = el('div', 'diff-header-actions');
  right.append(stats, copyBtn);
  if (typeof onExpand === 'function') {
    const expandBtn = el('button', 'quiet-button has-icon diff-expand');
    expandBtn.type = 'button';
    expandBtn.title = '실행 기록 창에서 이 Diff를 넓게 봅니다';
    expandBtn.append(el('span', '', '크게 보기'), popoutIcon());
    expandBtn.addEventListener('click', () => onExpand(result.path));
    right.append(expandBtn);
  }
  if (result.kind === 'diff' && typeof onRestore === 'function') {
    const restoreBtn = el('button', 'diff-restore-btn', '되돌리기');
    restoreBtn.type = 'button';
    restoreBtn.title = '이 파일의 변경 사항을 HEAD 상태로 되돌립니다';
    restoreBtn.addEventListener('click', () => onRestore(result.path));
    right.append(restoreBtn);
  }
  head.append(titleWrap, right);

  // 줄마다 [옛 번호][새 번호][+/- 기호][내용] 칸입니다(5C). 번호 칸 폭은 가장 큰 번호의 자릿수(2~6)에 맞춥니다.
  // 번호·기호 칸은 선택·복사되지 않고(styles.css), Diff 복사는 위처럼 원문(result.content)을 그대로 넘깁니다.
  const numbered = numberDiffLines(lines);
  const widest = Math.max(0, ...numbered.map(line => Math.max(line.oldNo || 0, line.newNo || 0)));
  const body = el('div', 'diff-lines digits-' + Math.min(6, Math.max(2, String(widest).length)));
  const fragment = document.createDocumentFragment();
  const commentList = Array.isArray(comments) ? comments : [];
  let activeCommentForm = null;

  function openInlineForm(anchorRow, { lineNo, kind, code }) {
    if (activeCommentForm) {
      activeCommentForm.remove();
      activeCommentForm = null;
    }
    const form = el('form', 'diff-comment-form');
    const input = el('input', 'diff-comment-input');
    input.type = 'text';
    input.maxLength = 400;
    input.placeholder = `${lineNo || ''}행 리뷰 코멘트를 입력하세요…`;
    input.required = true;
    const submit = el('button', 'primary diff-comment-submit', '추가');
    submit.type = 'submit';
    const cancel = el('button', 'quiet-button', '취소');
    cancel.type = 'button';
    cancel.addEventListener('click', () => {
      form.remove();
      activeCommentForm = null;
    });
    form.addEventListener('submit', event => {
      event.preventDefault();
      const note = input.value.trim();
      if (!note) return;
      onAddComment?.({ path: result.path || '파일', lineNo, kind, code, note });
      form.remove();
      activeCommentForm = null;
    });
    form.append(input, submit, cancel);
    anchorRow.after(form);
    activeCommentForm = form;
    input.focus();
  }

  for (const { kind, text, oldNo, newNo, label } of numbered) {
    const row = el('div', 'diff-line ' + kind);
    let sign = '';
    let content = text;
    if (kind === 'is-hunk') {
      content = label;
      row.title = text;
    } else if (kind === 'is-meta') {
      content = text === '\\ No newline at end of file' ? '파일 끝 줄바꿈 없음' : text.replace(/^\\\s*/u, '');
      row.title = text;
    } else if (kind !== 'is-ctx' || text.startsWith(' ')) {
      sign = text.slice(0, 1).trim();
      content = text.slice(1);
    }
    const oldCell = el('span', 'diff-no is-old', oldNo === null ? '' : String(oldNo));
    const newCell = el('span', 'diff-no is-new', newNo === null ? '' : String(newNo));
    oldCell.setAttribute('aria-hidden', 'true');
    newCell.setAttribute('aria-hidden', 'true');
    const lineNo = newNo ?? oldNo;
    row.append(oldCell, newCell, el('span', 'diff-sign', sign), el('span', 'diff-text', content === '' ? ' ' : content));
    if (typeof onAddComment === 'function' && lineNo && ['is-add', 'is-del', 'is-ctx'].includes(kind)) {
      const addBtn = el('button', 'diff-comment-trigger', '+');
      addBtn.type = 'button';
      addBtn.title = `${lineNo}행에 리뷰 코멘트 달기`;
      addBtn.setAttribute('aria-label', `${lineNo}행에 리뷰 코멘트 달기`);
      addBtn.addEventListener('click', () => openInlineForm(row, { lineNo, kind, code: content }));
      row.append(addBtn);
    }
    fragment.append(row);

    if (lineNo && commentList.length) {
      const matched = commentList.filter(c => c.lineNo === lineNo && (!c.kind || c.kind === kind));
      for (const comment of matched) {
        const card = el('div', 'diff-inline-comment');
        card.append(
          el('span', 'diff-inline-comment-loc', `${comment.lineNo}행 리뷰`),
          el('span', 'diff-inline-comment-note', comment.note),
        );
        if (typeof onRemoveComment === 'function') {
          const del = el('button', 'quiet-button', '삭제');
          del.type = 'button';
          del.addEventListener('click', () => onRemoveComment(comment.id));
          card.append(del);
        }
        fragment.append(card);
      }
    }
  }
  body.append(fragment);
  const frame = el('div', 'diff-scroll');
  frame.append(body);
  watchOverflow(body, frame);

  const children = [head, frame];
  if (result.truncated) {
    children.push(el('p', 'field-hint diff-truncated', '파일이 커서 일부 내용만 표시했습니다.'));
  }
  container.replaceChildren(...children);
}
