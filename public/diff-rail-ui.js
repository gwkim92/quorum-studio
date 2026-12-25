// Codex / Antigravity / Cursor style left vertical turn & diff minimap rail with pure-CSS hover tooltips (strict CSP safe).
import { moveFocus } from './sidebar-ui.js';
import { unquoted } from './ui-format.js';

const MAX_RAIL_ITEMS = 32;
// 요청이 이보다 적으면 굴려서 바로 찾으므로 점을 두지 않습니다.
const MIN_REQUESTS = 5;
const MAX_TOOLTIP_FILES = 6;

function cleanOneLine(text, limit = 56) {
  const flat = unquoted(text).trim().replace(/\s+/g, ' ');
  if (!flat) return '';
  return flat.length > limit ? flat.slice(0, limit - 1) + '…' : flat;
}

function normalizeFile(file) {
  if (typeof file === 'string') {
    return file ? { path: file, status: 'modified', after: 'M', before: ' ' } : null;
  }
  const path = typeof file?.path === 'string' ? file.path : '';
  if (!path) return null;
  const status = file.status || 'modified';
  const fallbackAfter = status === 'untracked' || status === 'added' ? '??'
    : status === 'deleted' ? 'D'
    : 'M';
  return {
    path,
    status,
    before: file.before ?? '',
    after: file.after !== undefined ? file.after : fallbackAfter,
  };
}

function shortFileLabel(path) {
  const parts = String(path || '').split('/').filter(Boolean);
  if (parts.length <= 2) return parts.join('/');
  return parts.slice(-2).join('/');
}

/**
 * Collect chronological turn/diff entries for the left vertical minimap rail.
 * Turns with code/git changes render as subtle vertical pills (`hasDiff: true`),
 * while regular turns render as compact circular dots (`hasDiff: false`).
 * @param {object} room
 * @param {object|null} gitInfo
 */
export function collectDiffRailEntries(room, gitInfo = null) {
  if (!room || room.demo) return [];
  const runById = new Map();
  for (const run of [...(room.history || []), ...(room.run ? [room.run] : [])]) {
    if (run?.id && !runById.has(run.id)) runById.set(run.id, run);
  }

  const entries = [];
  const matchedRuns = new Set();

  for (const msg of room.messages || []) {
    if (!msg || msg.author !== 'user') continue;
    const text = cleanOneLine(msg.text, 56);
    if (!text) continue;
    const matchedRun = msg.runId ? runById.get(msg.runId) : null;
    if (matchedRun?.id) matchedRuns.add(matchedRun.id);
    const files = matchedRun?.changes?.kind === 'git' && Array.isArray(matchedRun.changes.files)
      ? matchedRun.changes.files.map(normalizeFile).filter(Boolean)
      : [];
    entries.push({
      kind: 'turn',
      id: msg.id || matchedRun?.id || `turn-${entries.length}`,
      msgId: msg.id || '',
      runId: matchedRun?.id || msg.runId || '',
      run: matchedRun || null,
      label: text,
      startedAt: msg.at || matchedRun?.startedAt || '',
      status: matchedRun?.status || 'done',
      hasDiff: files.length > 0,
      changedCount: files.length,
      files,
    });
  }

  for (const run of runById.values()) {
    if (matchedRuns.has(run.id)) continue;
    if (run.changes?.kind !== 'git' || !Array.isArray(run.changes.files) || !run.changes.files.length) continue;
    const files = run.changes.files.map(normalizeFile).filter(Boolean);
    if (!files.length) continue;
    entries.push({
      kind: 'run',
      id: run.id,
      msgId: '',
      runId: run.id,
      run,
      label: cleanOneLine(run.request, 56) || '변경 이력',
      startedAt: run.startedAt || '',
      status: run.status || 'done',
      hasDiff: true,
      changedCount: files.length,
      files,
    });
  }

  const sliced = entries.slice(-MAX_RAIL_ITEMS);
  const workingCount = Number(gitInfo?.changedCount || 0);
  if (gitInfo?.isGit && workingCount > 0) {
    const workingFiles = Array.isArray(gitInfo.files)
      ? gitInfo.files.map(normalizeFile).filter(Boolean).slice(0, 8)
      : [];
    sliced.push({
      kind: 'working-tree',
      id: '__working_tree__',
      msgId: '',
      runId: '__working_tree__',
      run: null,
      label: `커밋하지 않은 변경 (${gitInfo.branch || 'HEAD'})`,
      startedAt: '',
      status: 'dirty',
      hasDiff: true,
      changedCount: workingCount,
      files: workingFiles,
    });
  }

  return sliced;
}

export function syncActiveDiffRailDot(container, scrollEl, messagesEl) {
  if (!container || container.hidden || !scrollEl || !messagesEl) return;
  const dots = [...container.querySelectorAll('.diff-rail-dot')];
  if (!dots.length) return;

  const viewportTop = scrollEl.scrollTop;
  const targetY = viewportTop + scrollEl.clientHeight * 0.35;
  let bestDot = dots[dots.length - 1];
  let bestDist = Infinity;

  for (const dot of dots) {
    const msgId = dot.dataset.msgId;
    const runId = dot.dataset.runId;
    const target = msgId
      ? messagesEl.querySelector(`[data-msg-id="${CSS.escape(msgId)}"]`)
      : runId && runId !== '__working_tree__'
        ? messagesEl.querySelector(`[data-run-id="${CSS.escape(runId)}"]`)
        : null;
    if (!target) continue;
    const dist = Math.abs(target.offsetTop - targetY);
    if (dist < bestDist) {
      bestDist = dist;
      bestDot = dot;
    }
  }

  for (const dot of dots) {
    dot.classList.toggle('is-current', dot === bestDot);
    dot.tabIndex = dot === bestDot ? 0 : -1;
  }
}

export function renderDiffRail({
  container,
  room,
  gitInfo = null,
  selectedRunId = '',
  node,
  runDate,
  changeLabel,
  onSelectEntry,
  onSelectRun,
  onSelectFile,
  onOpenWorkingTree,
}) {
  if (!container) return;
  const entries = collectDiffRailEntries(room, gitInfo);
  if (entries.filter(entry => entry.kind !== 'working-tree').length < MIN_REQUESTS) {
    container.hidden = true;
    container.dataset.signature = '';
    container.replaceChildren();
    return;
  }

  const signature = JSON.stringify([
    room.id,
    selectedRunId,
    entries.map(e => [e.kind, e.id, e.runId, e.hasDiff, e.changedCount, e.files.map(f => f.path)]),
  ]);
  if (container.dataset.signature === signature) {
    container.hidden = false;
    return;
  }
  container.dataset.signature = signature;
  container.hidden = false;

  // 점이 서른 개가 넘을 수 있어 Tab은 한 번만 멈추고, 점 사이는 화살표로 옮깁니다.
  const list = node('ol', 'diff-rail-list');
  list.dataset.press = 'repeat';
  list.addEventListener('keydown', event => {
    const dots = [...list.querySelectorAll('.diff-rail-dot')];
    if (dots.includes(event.target)) moveFocus(event, dots);
  });
  entries.forEach((entry, idx) => {
    const li = node('li', 'diff-rail-item');
    const isActive = Boolean(entry.runId && selectedRunId && selectedRunId === entry.runId);
    const isLatestDefault = !selectedRunId && idx === entries.length - 1;
    const dot = document.createElement('button');
    dot.type = 'button';
    dot.className = `diff-rail-dot ${entry.hasDiff ? 'is-pill' : 'is-dot'}${entry.kind === 'working-tree' ? ' is-dirty' : ''}${isActive ? ' is-active' : ''}${isLatestDefault ? ' is-current' : ''}`;
    if (entry.msgId) dot.dataset.msgId = entry.msgId;
    if (entry.runId) dot.dataset.runId = entry.runId;
    dot.setAttribute('aria-label', entry.hasDiff ? `${entry.label} · 변경 ${entry.changedCount}개` : entry.label);
    dot.tabIndex = isActive || isLatestDefault ? 0 : -1;
    if (isActive) dot.setAttribute('aria-current', 'step');
    dot.addEventListener('click', () => {
      if (entry.kind === 'working-tree') {
        onOpenWorkingTree?.();
      } else if (onSelectEntry) {
        onSelectEntry(entry);
      } else if (entry.run) {
        onSelectRun?.(entry.run);
      }
    });

    const tip = node('div', 'diff-rail-tooltip');
    tip.setAttribute('role', 'region');
    tip.setAttribute('aria-label', '대화 및 변경 미리보기');

    const head = node('div', 'diff-rail-tip-head');
    const title = node('strong', 'diff-rail-tip-title', entry.label);
    const timeText = entry.startedAt && runDate ? runDate(entry.startedAt) : '';
    head.append(title);
    if (timeText) head.append(node('span', 'diff-rail-tip-time', timeText));

    const metaText = entry.hasDiff
      ? `변경 파일 ${entry.changedCount}개 · 눌러서 변경 내용 보기`
      : '눌러서 이 요청으로 이동';
    const meta = node('div', 'diff-rail-tip-meta', metaText);
    tip.append(head, meta);

    if (entry.hasDiff && entry.files.length) {
      const filesWrap = node('div', 'diff-rail-tip-files');
      for (const file of entry.files.slice(0, MAX_TOOLTIP_FILES)) {
        const fileBtn = document.createElement('button');
        fileBtn.type = 'button';
        fileBtn.className = 'diff-rail-tip-file';
        fileBtn.title = file.path;
        const badgeText = changeLabel ? changeLabel(file) : file.status;
        const badgeClass = badgeText === '새 파일' ? 'is-add'
          : badgeText === '삭제' ? 'is-del'
          : 'is-mod';
        fileBtn.append(
          node('span', `diff-rail-file-badge ${badgeClass}`, badgeText),
          node('span', 'diff-rail-file-path', shortFileLabel(file.path)),
        );
        fileBtn.addEventListener('click', event => {
          event.stopPropagation();
          if (entry.kind === 'working-tree') onOpenWorkingTree?.(file.path);
          else onSelectFile?.(entry.run, file.path);
        });
        filesWrap.append(fileBtn);
      }
      if (entry.changedCount > MAX_TOOLTIP_FILES) {
        const moreBtn = document.createElement('button');
        moreBtn.type = 'button';
        moreBtn.className = 'diff-rail-tip-more';
        moreBtn.textContent = `외 ${entry.changedCount - MAX_TOOLTIP_FILES}개 파일 더 보기 →`;
        moreBtn.addEventListener('click', event => {
          event.stopPropagation();
          if (entry.kind === 'working-tree') onOpenWorkingTree?.();
          else onSelectRun?.(entry.run);
        });
        filesWrap.append(moreBtn);
      }
      tip.append(filesWrap);
    }

    li.append(dot, tip);
    list.append(li);
  });

  container.replaceChildren(list);
}
