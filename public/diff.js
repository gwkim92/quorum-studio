function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

export function renderDiff(container, result, { onRestore } = {}) {
  if (!container) return;
  if (!result) {
    container.replaceChildren();
    return;
  }

  const head = el('div', 'diff-header');
  const titleWrap = el('div', 'diff-title-wrap');
  titleWrap.append(el('code', 'diff-path', result.path || '파일'));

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

  const rawLines = String(result.content || '').split('\n');
  let added = 0;
  let removed = 0;
  for (const line of rawLines) {
    if (line.startsWith('+') && !line.startsWith('+++')) added++;
    else if (line.startsWith('-') && !line.startsWith('---')) removed++;
  }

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
  for (const line of rawLines) {
    let cls = 'diff-line is-ctx';
    if (line.startsWith('@@')) cls = 'diff-line is-hunk';
    else if (line.startsWith('+++') || line.startsWith('---') || line.startsWith('diff --git') || line.startsWith('index ')) cls = 'diff-line is-meta';
    else if (line.startsWith('+')) cls = 'diff-line is-add';
    else if (line.startsWith('-')) cls = 'diff-line is-del';
    fragment.append(el('div', cls, line === '' ? ' ' : line));
  }
  body.append(fragment);

  const children = [head, body];
  if (result.truncated) {
    children.push(el('p', 'field-hint diff-truncated', '파일이 커서 일부 내용만 표시했습니다.'));
  }
  container.replaceChildren(...children);
}
