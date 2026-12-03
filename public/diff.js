import { splitPath } from './layout-rules.js';

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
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

export function renderDiff(container, result, { onRestore, onExpand } = {}) {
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

  const copyBtn = el('button', 'code-copy diff-copy', 'Diff 복사');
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
    const expandBtn = el('button', 'code-copy diff-expand', '크게 보기 ⤢');
    expandBtn.type = 'button';
    expandBtn.title = '실행 기록 창에서 이 Diff를 넓게 봅니다';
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

  const body = el('div', 'diff-lines');
  const fragment = document.createDocumentFragment();
  for (const { kind, text } of lines) fragment.append(el('div', 'diff-line ' + kind, text === '' ? ' ' : text));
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
