// 스튜디오 패널 '코드' 탭 컨트롤러입니다: 프로젝트 파일 탐색·심볼 검색·구문/타입 진단·Git 커밋/PR·백그라운드 서버·방 아티팩트 관리.
import { changeLabel, pathNode } from './diff.js';
import { commitMessage, finishedTitles } from './diff-review-ui.js';
import { pushBlocker } from './git-quickbar-ui.js';
import { createCopyIconButton, createSkeletonLines, createTreeIcon } from './uistacks-ui.js';
import { quoteText } from './ui-format.js';

// 커밋 목록에 그리는 파일 수입니다. 서버는 한 번에 512개까지 받습니다.
const shownFiles = 200;
const changedPaths = run => (run?.changes?.kind === 'git' ? run.changes.files.map(file => file.path) : []);
const sessionRuns = room => [room?.run, ...[...(room?.history || [])].reverse()].filter(Boolean);

// 커밋 메시지 초안입니다. 이 세션이 바꾼 파일만 골랐으면 그 일을 한 실행으로 적고(커밋 창과 같은 글), 아니면 파일 이름입니다.
function commitDraft(room, paths) {
  if (!paths.length) return '';
  const runs = sessionRuns(room);
  const own = new Set(runs.flatMap(changedPaths));
  const run = paths.every(path => own.has(path)) && runs.find(item => changedPaths(item).some(path => paths.includes(path)));
  const told = run ? commitMessage({ tasks: finishedTitles(room, run), request: run.request }) : '';
  if (told) return told;
  const names = paths.slice(0, 2).map(path => path.split('/').at(-1)).join(', ');
  return names + (paths.length > 2 ? ` 외 ${paths.length - 2}개` : '') + ' 변경';
}

// 비었거나 지난 초안 그대로인 칸만 새 초안으로 바꿉니다. 사용자가 고친 글은 그대로 둡니다.
function fillDraft(field, text) {
  if (field.value.trim() && field.value !== field.dataset.draft) return;
  field.value = text;
  field.dataset.draft = text;
}

export function createCodeController({ $, node, button, statusText, api, route, getRoom, isRunning, isSending, onPrefillDraft, onGitChanged, canType, agentName = id => id }) {
  let loadedRoomId = '';
  let lastTab = '';
  let wasRunning = false;
  let currentDir = '';
  let currentFile = '';
  let highlightLine = 0;
  let searchTimer = 0;
  let diagRunning = false;
  let gitBusy = false;
  let gitState = null;
  let gitRows = [];
  let gitGroups = [];
  const picked = new Map();
  // 끄지 못한 서버와 지우지 못한 결과물의 까닭, 펼쳐 둔 서버 출력입니다. 목록을 다시 그려도 남습니다.
  const failures = new Map();
  const openLogs = new Set();

  function renderBreadcrumbs() {
    const nav = $('code-tree-nav');
    if (!nav) return;
    const room = getRoom();
    if (!room || room.demo || !room.workspace) {
      nav.replaceChildren();
      return;
    }
    const parts = currentDir ? currentDir.split('/').filter(Boolean) : [];
    const crumbs = [];
    const rootBtn = button('quiet-button code-crumb', '루트', () => loadTree(''));
    rootBtn.disabled = !currentDir;
    crumbs.push(rootBtn);
    parts.forEach((part, idx) => {
      const target = parts.slice(0, idx + 1).join('/');
      crumbs.push(node('span', 'code-crumb-sep', '/'));
      const btn = button('quiet-button code-crumb', part, () => loadTree(target));
      btn.disabled = idx === parts.length - 1;
      crumbs.push(btn);
    });
    nav.replaceChildren(...crumbs);
  }

  async function loadTree(dir = '') {
    const room = getRoom();
    const list = $('code-tree-list');
    if (!list) return;
    if (!room || room.demo || !room.workspace) {
      currentDir = '';
      renderBreadcrumbs();
      list.replaceChildren(node('li', 'field-hint code-empty', '프로젝트 폴더를 지정하면 여기에서 코드를 볼 수 있습니다.'));
      return;
    }
    const roomId = room.id;
    // 보던 폴더를 다시 읽을 때는 목록을 그대로 두고, 다른 폴더를 열 때만 자리 표시를 먼저 그립니다.
    if (dir !== currentDir || !list.children.length) list.replaceChildren(...createSkeletonLines(4));
    currentDir = dir;
    renderBreadcrumbs();
    try {
      const data = await api(route(roomId) + '/tree?dir=' + encodeURIComponent(dir));
      if (getRoom()?.id !== roomId || currentDir !== dir) return;
      const items = [];
      if (dir) {
        const up = dir.split('/').slice(0, -1).join('/');
        const backBtn = button('code-entry is-dir us-tree-row', undefined, () => loadTree(up));
        backBtn.append(createTreeIcon('chevron', true), createTreeIcon('dir', true), node('span', 'code-entry-name', '..'));
        const backLi = node('li');
        backLi.append(backBtn);
        items.push(backLi);
      }
      for (const entry of data.entries || []) {
        const li = node('li');
        const isDir = entry.kind === 'dir';
        const btn = button('code-entry us-tree-row ' + (isDir ? 'is-dir' : 'is-file'), undefined, () => {
          if (isDir) loadTree(entry.path);
          else loadFile(entry.path, 1, 0);
        });
        btn.classList.toggle('is-active', !isDir && entry.path === currentFile);
        if (isDir) {
          btn.append(createTreeIcon('chevron', false), createTreeIcon('dir', false));
        } else {
          btn.append(createTreeIcon('file', false));
        }
        const name = node('span', 'code-entry-name', entry.name);
        btn.append(name);
        li.append(btn);
        items.push(li);
      }
      if (!items.length) items.push(node('li', 'field-hint code-empty', '표시할 파일이 없습니다.'));
      list.replaceChildren(...items);
    } catch (error) {
      list.replaceChildren(node('li', 'form-error', error.message));
    }
  }

  async function loadFile(filePath, startLine = 1, targetLine = 0) {
    const room = getRoom();
    const viewer = $('code-file-viewer');
    const head = $('code-file-head');
    if (!viewer || !head || !room || room.demo || !room.workspace) return;
    const roomId = room.id;
    const reqStart = targetLine > 0 ? Math.max(1, targetLine - 30) : startLine;
    const reqEnd = reqStart + 199;
    currentFile = filePath;
    highlightLine = targetLine;
    head.hidden = false;
    head.replaceChildren(node('code', 'code-file-path', filePath));
    viewer.hidden = false;
    const loadingList = node('ul', 'us-skeleton-list');
    loadingList.replaceChildren(...createSkeletonLines(5));
    viewer.replaceChildren(loadingList);
    try {
      const data = await api(`${route(roomId)}/file?path=${encodeURIComponent(filePath)}&start=${reqStart}&end=${reqEnd}`);
      if (getRoom()?.id !== roomId) return;
      const meta = node('span', 'field-hint', `${data.startLine}–${data.endLine} / ${data.totalLines}줄`);
      const fileSourceText = (data.lines || []).map(row => row.text || '').join('\n');
      const copyFileBtn = createCopyIconButton({
        getText: () => fileSourceText,
        label: '코드 복사',
        copiedLabel: '복사됨',
        className: 'quiet-button us-copy-btn',
      });
      const navControls = [copyFileBtn];
      if (typeof onPrefillDraft === 'function') {
        navControls.push(button('quiet-button', '질문하기', () => onPrefillDraft(quoteText(data.path) + '\n\n이 파일에 대해 질문: ')));
      }
      if (data.startLine > 1) {
        navControls.push(button('quiet-button', '이전 200줄', () => loadFile(filePath, Math.max(1, data.startLine - 200), 0)));
      }
      if (data.truncated) {
        navControls.push(button('quiet-button', '다음 200줄', () => loadFile(filePath, data.endLine + 1, 0)));
      }
      head.replaceChildren(node('code', 'code-file-path', data.path), meta, ...navControls);

      const pre = node('div', 'code-lines');
      for (const row of data.lines || []) {
        const lineEl = node('div', 'code-line' + (row.num === highlightLine ? ' is-highlight' : ''));
        lineEl.append(node('span', 'code-line-num', String(row.num)), node('code', 'code-line-text', row.text || ' '));
        pre.append(lineEl);
      }
      viewer.replaceChildren(pre);
      if (highlightLine) {
        viewer.querySelector('.code-line.is-highlight')?.scrollIntoView({ block: 'center' });
      }
      for (const btn of $('code-tree-list')?.querySelectorAll('.code-entry.is-file') || []) {
        btn.classList.toggle('is-active', btn.querySelector('.code-entry-name')?.textContent === filePath.split('/').at(-1));
      }
    } catch (error) {
      viewer.replaceChildren(node('p', 'form-error', error.message));
    }
  }

  async function runSymbolsSearch(query) {
    const room = getRoom();
    const list = $('code-symbol-results');
    if (!list) return;
    const trimmed = String(query || '').trim();
    if (!room || room.demo || !room.workspace || !trimmed) {
      list.hidden = true;
      list.replaceChildren();
      return;
    }
    const roomId = room.id;
    try {
      const data = await api(`${route(roomId)}/symbols?q=${encodeURIComponent(trimmed)}`);
      if (getRoom()?.id !== roomId) return;
      const matches = data.matches || [];
      list.hidden = false;
      if (!matches.length) {
        list.replaceChildren(node('li', 'field-hint code-empty', '맞는 코드를 찾지 못했습니다.'));
        return;
      }
      list.replaceChildren(...matches.map(item => {
        const li = node('li');
        const btn = button('code-match-btn', undefined, () => loadFile(item.path, 1, item.line));
        const head = node('span', 'code-match-head');
        head.append(
          node('strong', '', item.name || item.preview.slice(0, 36)),
          node('small', 'field-hint', `${item.path}:${item.line}`),
        );
        btn.append(head);
        if (item.preview) btn.append(node('code', 'code-match-preview', item.preview));
        li.append(btn);
        return li;
      }));
    } catch (error) {
      list.hidden = false;
      list.replaceChildren(node('li', 'form-error', error.message));
    }
  }

  async function runDiagnostics() {
    const room = getRoom();
    const btn = $('code-diag-btn');
    const summary = $('code-diag-summary');
    const list = $('code-diag-list');
    if (!room || room.demo || !room.workspace || diagRunning) return;
    const roomId = room.id;
    diagRunning = true;
    if (btn) btn.disabled = true;
    if (summary) statusText(summary, '코드를 진단하는 중입니다…');
    try {
      const url = route(roomId) + '/diagnostics';
      let options = {};
      if (room.nativeEditable === true && globalThis.window?.quorumNativeClassic) {
        const { compiler } = await api(url, { probeProject: true });
        if (getRoom()?.id !== roomId) return;
        if (compiler && globalThis.confirm(
          `이 프로젝트에 설치된 ${compiler.path}로 전체 타입을 확인할까요?\n신뢰하는 프로젝트에서만 실행하세요. 취소하면 문법만 확인합니다.`
        )) {
          options = { projectCompiler: compiler, confirmed: true };
        }
      }
      const data = await api(url, options);
      if (getRoom()?.id !== roomId) return;
      const diags = data.diagnostics || [];
      if (summary) {
        const detail = data.ok
          ? `${data.tool} · 오류 0건 (${data.checkedFiles}개 확인)`
          : `${data.tool} · 오류 ${data.count}건`;
        statusText(summary, data.projectTypeChecked && data.skipped
          ? `${detail} · 표시하지 않은 항목 ${data.skipped}건` : detail);
      }
      if (list) {
        list.hidden = !diags.length;
        list.replaceChildren(...diags.map(d => {
          const li = node('li', 'code-diag-row');
          const row = button('code-diag-item', undefined, () => loadFile(d.file, 1, d.line));
          row.append(
            node('strong', 'code-diag-loc', `${d.file}:${d.line}`),
            node('span', 'code-diag-msg', d.message),
          );
          li.append(row);
          if (typeof onPrefillDraft === 'function') {
            const fixBtn = button('quiet-button code-diag-fix', '수정 요청', () => {
              onPrefillDraft(quoteText(`${d.file}:${d.line}\n${d.message}`) + '\n\n이 오류를 고쳐 주세요.');
            });
            li.append(fixBtn);
          }
          return li;
        }));
      }
    } catch (error) {
      if (summary) statusText(summary, error.message);
    } finally {
      diagRunning = false;
      if (btn) btn.disabled = false;
    }
  }

  function alertLine(text) {
    const line = node('p', 'field-hint', text);
    line.setAttribute('role', 'alert');
    return line;
  }

  const serverStates = { stopping: '끄는 중', exited: '꺼짐' };
  function applyDaemons(items = []) {
    const room = getRoom();
    const countBadge = $('code-daemon-count');
    const section = $('code-daemons-section');
    const list = $('code-daemons-list');
    const runningCount = items.filter(d => d.status === 'running').length;
    if (countBadge) {
      countBadge.hidden = runningCount === 0;
      countBadge.textContent = String(runningCount);
    }
    if (!section || !list || !room || room.demo) {
      if (section) section.hidden = true;
      return;
    }
    section.hidden = items.length === 0;
    list.replaceChildren(...items.map(d => {
      const li = node('li', 'code-daemon-item');
      const head = node('div', 'code-daemon-head');
      const info = node('div', 'code-daemon-info');
      info.append(
        node('strong', '', d.name),
        node('code', 'field-hint', [serverStates[d.status], d.command].filter(Boolean).join(' · ')),
      );
      if (d.agent) info.append(node('p', 'field-hint', agentName(d.agent) + '의 작업이 끝난 뒤에도 켜져 있는 프로그램입니다.'));
      head.append(info);
      if (d.status === 'running') {
        const stopBtn = button('quiet-button', '끄기', async () => {
          stopBtn.disabled = true;
          failures.delete(d.id);
          try {
            await api(route(room.id) + '/daemons/stop', { id: d.id });
          } catch (error) {
            failures.set(d.id, error.message);
          }
          refreshDaemons();
        });
        head.append(stopBtn);
      }
      li.append(head);
      if (failures.has(d.id)) li.append(alertLine(failures.get(d.id)));
      if (Array.isArray(d.logsTail) && d.logsTail.length) {
        const logsBox = document.createElement('details');
        logsBox.className = 'code-daemon-logs';
        logsBox.open = openLogs.has(d.id);
        logsBox.addEventListener('toggle', () => openLogs[logsBox.open ? 'add' : 'delete'](d.id));
        logsBox.append(node('summary', 'disclosure', `최근 출력 ${d.logsTail.length}줄`), node('pre', 'code-daemon-pre', d.logsTail.join('\n')));
        li.append(logsBox);
      }
      return li;
    }));
  }

  async function refreshDaemons() {
    const room = getRoom();
    if (!room || room.demo) {
      applyDaemons([]);
      return;
    }
    const roomId = room.id;
    try {
      const data = await api(route(roomId) + '/daemons');
      if (getRoom()?.id !== roomId) return;
      applyDaemons(data.daemons || []);
    } catch {
      if (getRoom()?.id !== roomId) return;
      applyDaemons([]);
    }
  }

  function renderArtifacts() {
    const room = getRoom();
    const section = $('code-artifacts-section');
    const list = $('code-artifacts-list');
    if (!section || !list) return;
    const items = Array.isArray(room?.artifacts) ? room.artifacts : [];
    section.hidden = items.length === 0;
    // 화면을 새로 그릴 때마다 오므로, 달라진 것이 없으면 펼쳐 둔 결과물을 그대로 둡니다.
    const signature = JSON.stringify([room?.id, ...items.map(item => [item.id, item.title, item.content.length, failures.get(item.id)])]);
    if (list.dataset.signature === signature) return;
    list.dataset.signature = signature;
    const kindLabels = { plan: '계획', verify: '테스트', review: '검토', summary: '요약', consensus: '합의', ship: '커밋과 PR', 'ci-heal': 'CI 오류 수정' };
    list.replaceChildren(...items.map(item => {
      const li = node('li', 'code-artifact-item');
      const details = document.createElement('details');
      details.className = 'code-artifact-details';
      const summary = node('summary', 'code-artifact-summary disclosure');
      summary.append(
        node('span', 'code-entry-badge', kindLabels[item.kind] || item.kind),
        node('strong', 'code-artifact-title', item.title),
      );
      const body = node('pre', 'code-artifact-pre', item.content);
      details.append(summary, body);
      const delBtn = button('quiet-button code-artifact-del', '삭제', async () => {
        if (!window.confirm(`‘${item.title}’ 결과물을 삭제할까요? 삭제하면 되돌릴 수 없습니다.`)) return;
        delBtn.disabled = true;
        failures.delete(item.id);
        try {
          await api(route(room.id) + '/artifacts/delete', { id: item.id });
        } catch (error) {
          failures.set(item.id, error.message);
          delete list.dataset.signature;
          renderArtifacts();
        }
      });
      li.append(details, delBtn);
      if (failures.has(item.id)) li.append(alertLine(failures.get(item.id)));
      return li;
    }));
  }

  const chosenPaths = () => gitRows.filter(row => row.box.checked).map(row => row.path);

  function pickBox(label, onChange) {
    const box = node('input');
    box.type = 'checkbox';
    box.addEventListener('change', () => {
      onChange(box.checked);
      renderGit();
    });
    label.prepend(box);
    return box;
  }

  function gitFileRow(file) {
    const row = node('label', 'code-git-file');
    row.append(pathNode(file.path), node('span', 'field-hint', changeLabel(file)));
    const box = pickBox(row, checked => picked.set(file.path, checked));
    gitRows.push({ path: file.path, box });
    return row;
  }

  // 이 세션이 바꾼 파일은 골라 두고, 다른 세션이나 사용자가 바꾼 파일은 사용자가 골라야 커밋에 들어갑니다.
  function renderGitFiles(files) {
    const own = new Set(sessionRuns(getRoom()).flatMap(changedPaths));
    for (const path of own) if (!picked.has(path)) picked.set(path, true);
    const list = $('code-git-files');
    const signature = JSON.stringify([files, [...own]]);
    if (list.dataset.signature === signature) return;
    list.dataset.signature = signature;
    gitRows = [];
    gitGroups = [];
    const mine = files.filter(file => own.has(file.path));
    const others = files.filter(file => !own.has(file.path)).slice(0, Math.max(0, shownFiles - mine.length));
    const parts = [['이 세션에서 바꾼 파일', mine.slice(0, shownFiles)], [mine.length ? '그 밖의 변경' : '바뀐 파일', others]]
      .filter(([, group]) => group.length).flatMap(([name, group]) => {
        const head = node('label', 'code-git-group', name + ' ' + group.length);
        const box = pickBox(head, checked => { for (const file of group) picked.set(file.path, checked); });
        gitGroups.push({ box, paths: group.map(file => file.path) });
        return [head, ...group.map(gitFileRow)];
      });
    const rest = files.length - gitRows.length;
    if (rest) parts.push(node('p', 'field-hint', `나머지 ${rest}개는 여기서 고를 수 없습니다. 터미널에서 커밋하세요.`));
    list.replaceChildren(...parts);
  }

  function commitNote(files, paths) {
    if (!files.length) return '커밋할 변경이 없습니다.';
    if (isRunning()) return '실행이 끝나면 커밋할 수 있습니다.';
    return paths.length ? '' : '커밋할 파일을 고르세요.';
  }

  function renderGit() {
    const section = $('code-git-section');
    section.hidden = !gitState?.isGit;
    if (section.hidden) return;
    const files = gitState.files || [];
    // 목록에 없는 파일입니다. .env만이 아니라 새 숨김 파일·빌드 결과처럼 사용자가 확인해야 커밋하는 파일을 모두 셉니다.
    const leftOut = gitState.skippedSensitive ? ` · 따로 확인할 파일 ${gitState.skippedSensitive}개` : '';
    statusText($('code-git-badge'), `${gitState.branch || 'HEAD'} · 변경 ${files.length}개${leftOut}`);
    renderGitFiles(files);
    for (const { path, box } of gitRows) box.checked = picked.get(path) === true;
    for (const { box, paths } of gitGroups) {
      const count = paths.filter(path => picked.get(path)).length;
      box.checked = count === paths.length;
      box.indeterminate = count > 0 && count < paths.length;
    }
    const paths = chosenPaths();
    const busy = gitBusy || isRunning() || isSending();
    $('code-git-commit-btn').textContent = paths.length ? `파일 ${paths.length}개 커밋` : '커밋';
    $('code-git-commit-btn').disabled = busy || !paths.length;
    $('code-git-draft-btn').disabled = busy;
    $('code-git-note').textContent = commitNote(files, paths);
    $('code-git-note').hidden = !$('code-git-note').textContent;

    const blocker = pushBlocker(gitState);
    $('code-git-pr-note').textContent = blocker;
    $('code-git-pr-note').hidden = !blocker;
    $('code-git-pr-box').hidden = Boolean(blocker);
    $('code-git-pr-btn').disabled = busy;
    fillDrafts(fillDraft);
  }

  function fillDrafts(fill) {
    fill($('code-git-msg'), commitDraft(getRoom(), chosenPaths()));
    fill($('code-git-pr-title'), gitState.draft?.title || '');
    fill($('code-git-pr-body'), gitState.draft?.body || '');
  }

  function resetGit() {
    gitState = null;
    picked.clear();
    for (const id of ['code-git-msg', 'code-git-pr-title', 'code-git-pr-body']) $(id).value = '';
    statusText($('code-git-status'), '');
    renderGit();
  }

  // 같은 저장소를 동시에 읽으면 서버가 브랜치를 놓칠 수 있어, 앞의 읽기가 끝난 뒤 다음을 읽습니다.
  // 실행 중에는 화면이 바뀔 때마다 부르므로, 아직 시작하지 않은 읽기가 있으면 그것을 함께 기다립니다.
  let gitReads = Promise.resolve();
  let nextRead = null;
  function refreshGitWorkflow() {
    nextRead ??= gitReads = gitReads.then(() => {
      nextRead = null;
      return readGitWorkflow();
    });
    return nextRead;
  }

  async function readGitWorkflow() {
    const room = getRoom();
    if (!room || room.demo || !room.workspace) return resetGit();
    try {
      const data = await api(route(room.id) + '/git-workflow');
      if (getRoom()?.id !== room.id) return;
      gitState = data;
    } catch (error) {
      if (getRoom()?.id !== room.id) return;
      // 한 번 읽지 못했다고 고른 파일과 쓰던 메시지를 치우지 않습니다.
      statusText($('code-git-status'), 'Git 상태를 새로 읽지 못했습니다. ' + error.message);
    }
    renderGit();
  }

  // 커밋과 PR은 끝난 뒤 결과를 말하고 상태를 다시 읽습니다. 그사이 다른 세션을 열었으면 그 세션의 글을 건드리지 않습니다.
  async function runGit(busyText, action, body, done) {
    const room = getRoom();
    const say = text => { if (getRoom()?.id === room.id) statusText($('code-git-status'), text); };
    gitBusy = true;
    renderGit();
    say(busyText);
    try {
      const result = await api(route(room.id) + action, body);
      if (getRoom()?.id === room.id) say(done(result));
      onGitChanged?.();
    } catch (error) {
      say(error.message);
    }
    gitBusy = false;
    await refreshGitWorkflow();
  }

  async function commit() {
    const submit = $('code-git-commit-btn'), message = $('code-git-msg').value.trim();
    if (gitBusy) return;
    if (!message) return $('code-git-msg').focus();
    const held = document.activeElement === submit;
    await runGit('커밋하는 중입니다…', '/git-commit', { message, files: chosenPaths() }, result => {
      $('code-git-msg').value = '';
      picked.clear();
      return `파일 ${result.filesCommitted?.length || 0}개를 커밋했습니다: ${result.sha}`;
    });
    // 커밋하고 나면 고른 파일이 없어 단추가 꺼집니다. 초점을 다음 메시지를 쓸 자리로 옮깁니다.
    if (held && submit.disabled && document.activeElement === document.body && canType?.()) $('code-git-msg').focus();
  }

  function openPullRequest() {
    const title = $('code-git-pr-title').value.trim();
    if (gitBusy) return;
    if (!title) return $('code-git-pr-title').focus();
    if (!window.confirm(`현재 브랜치를 원격 저장소(origin)에 푸시하고 PR ‘${title}’을 만들까요?`)) return;
    runGit('푸시하고 PR을 만드는 중입니다…', '/git-pr', { title, body: $('code-git-pr-body').value.trim() }, result => `PR을 만들었습니다: ${result.url}`);
  }

  // Git 메뉴에서 '커밋'이나 '푸시하고 PR 만들기'를 고르면 접힌 칸을 펴고 쓸 자리로 초점을 옮깁니다.
  async function openGit(fieldId) {
    await refreshGitWorkflow();
    $('code-git-details').open = true;
    $(fieldId).focus();
  }

  function bind() {
    $('code-diag-btn')?.addEventListener('click', runDiagnostics);
    const input = $('code-symbol-input');
    if (input) {
      input.addEventListener('input', () => {
        clearTimeout(searchTimer);
        searchTimer = setTimeout(() => runSymbolsSearch(input.value), 250);
      });
    }
    $('code-git-draft-btn')?.addEventListener('click', async () => {
      await refreshGitWorkflow();
      fillDrafts((field, text) => { field.value = text; field.dataset.draft = text; });
    });
    $('code-git-commit-btn')?.addEventListener('click', commit);
    $('code-git-msg')?.addEventListener('keydown', event => {
      if (event.key !== 'Enter' || !(event.metaKey || event.ctrlKey) || event.isComposing) return;
      event.preventDefault();
      if (!$('code-git-commit-btn').disabled) commit();
    });
    $('code-git-pr-btn')?.addEventListener('click', openPullRequest);
  }

  function sync(activeTab) {
    const room = getRoom();
    const enabled = Boolean(room && !room.demo && room.workspace);
    const diagBtn = $('code-diag-btn');
    const input = $('code-symbol-input');
    if (diagBtn) diagBtn.disabled = !enabled || diagRunning || isSending();
    if (input) input.disabled = !enabled;
    renderArtifacts();
    const opened = activeTab !== lastTab;
    const ended = wasRunning && !isRunning();
    lastTab = activeTab;
    wasRunning = isRunning();
    const roomId = room?.id || '';
    const changedRoom = roomId !== loadedRoomId;
    if (changedRoom) {
      loadedRoomId = roomId;
      currentDir = '';
      currentFile = '';
      highlightLine = 0;
      $('code-tree-list')?.replaceChildren();
      applyDaemons([]);
      resetGit();
      if ($('code-symbol-input')) $('code-symbol-input').value = '';
      if ($('code-symbol-results')) {
        $('code-symbol-results').hidden = true;
        $('code-symbol-results').replaceChildren();
      }
      if ($('code-diag-summary')) statusText($('code-diag-summary'), enabled ? '문법과 타입 오류를 찾습니다.' : '');
      if ($('code-diag-list')) {
        $('code-diag-list').hidden = true;
        $('code-diag-list').replaceChildren();
      }
      if ($('code-file-head')) $('code-file-head').hidden = true;
      if ($('code-file-viewer')) {
        $('code-file-viewer').hidden = true;
        $('code-file-viewer').replaceChildren();
      }
    }
    if (activeTab !== 'code') return;
    const stale = changedRoom || opened || ended;
    if (stale) loadTree(currentDir);
    if (stale || isRunning()) {
      refreshDaemons();
      refreshGitWorkflow();
    }
  }

  return { bind, sync, loadTree, loadFile, refreshDaemons, applyDaemons, refreshGitWorkflow, openGit };
}
