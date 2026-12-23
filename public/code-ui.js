// 스튜디오 패널 '코드' 탭 컨트롤러입니다: 프로젝트 파일 탐색·심볼 검색·구문/타입 진단·Git 커밋/PR·백그라운드 서버·방 아티팩트 관리.
import { pushBlocker } from './git-quickbar-ui.js';
import { createCopyIconButton, createSkeletonLines, createTreeIcon } from './uistacks-ui.js';
import { quoteText } from './ui-format.js';

export function createCodeController({ $, node, button, statusText, api, route, getRoom, isRunning, isSending, onPrefillDraft, onGitChanged }) {
  let loadedRoomId = '';
  let currentDir = '';
  let currentFile = '';
  let highlightLine = 0;
  let searchTimer = 0;
  let diagRunning = false;
  let gitBusy = false;
  let lastGitDraft = { message: '', title: '', body: '' };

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
    currentDir = dir;
    renderBreadcrumbs();
    list.replaceChildren(...createSkeletonLines(4));
    try {
      const data = await api(route(roomId) + '/tree?dir=' + encodeURIComponent(dir));
      if (getRoom()?.id !== roomId) return;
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
      head.append(info);
      if (d.status === 'running') {
        const stopBtn = button('quiet-button', '끄기', async () => {
          stopBtn.disabled = true;
          await api(route(room.id) + '/daemons/stop', { id: d.id }).catch(() => {});
          refreshDaemons();
        });
        head.append(stopBtn);
      }
      li.append(head);
      if (Array.isArray(d.logsTail) && d.logsTail.length) {
        const logsBox = document.createElement('details');
        logsBox.className = 'code-daemon-logs';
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
    if (!items.length) {
      list.replaceChildren();
      return;
    }
    const kindLabels = { plan: '계획', verify: '테스트', review: '검토', summary: '요약', consensus: '합의', ship: '커밋과 PR', 'ci-heal': 'CI 오류 수정' };
    list.replaceChildren(...items.map(item => {
      const li = node('li', 'code-artifact-item');
      const details = document.createElement('details');
      details.className = 'code-artifact-details';
      const summary = node('summary', 'code-artifact-summary');
      summary.append(
        node('span', 'code-entry-badge', kindLabels[item.kind] || item.kind),
        node('strong', 'code-artifact-title', item.title),
      );
      const body = node('pre', 'code-artifact-pre', item.content);
      details.append(summary, body);
      const delBtn = button('quiet-button code-artifact-del', '삭제', async () => {
        delBtn.disabled = true;
        try {
          await api(route(room.id) + '/artifacts/delete', { id: item.id });
        } catch {
          delBtn.disabled = false;
        }
      });
      li.append(details, delBtn);
      return li;
    }));
  }

  function applyGitWorkflow(data) {
    const section = $('code-git-section');
    const badge = $('code-git-badge');
    const msgInput = $('code-git-msg');
    const draftBtn = $('code-git-draft-btn');
    const commitBtn = $('code-git-commit-btn');
    const prBox = $('code-git-pr-box');
    const prTitle = $('code-git-pr-title');
    const prBody = $('code-git-pr-body');
    const prBtn = $('code-git-pr-btn');
    if (!section) return;
    if (!data?.isGit) {
      section.hidden = true;
      return;
    }
    section.hidden = false;
    lastGitDraft = data.draft || { message: '', title: '', body: '' };
    const branchLabel = data.branch || 'HEAD';
    const fileCount = data.files?.length || 0;
    const skipNote = data.skippedSensitive ? ` · .env ${data.skippedSensitive}건 제외` : '';
    if (badge) statusText(badge, `${branchLabel} · 변경 ${fileCount}개${skipNote}`);
    const busy = gitBusy || isRunning() || isSending();
    if (commitBtn) commitBtn.disabled = busy || !data.hasChanges;
    if (draftBtn) draftBtn.disabled = busy;
    if (msgInput && !msgInput.value.trim() && lastGitDraft.message) msgInput.value = lastGitDraft.message;

    const blocker = pushBlocker(data);
    $('code-git-pr-note').textContent = blocker;
    $('code-git-pr-note').hidden = !blocker;
    if (prBox) prBox.hidden = Boolean(blocker);
    if (!blocker) {
      if (prTitle && !prTitle.value.trim() && lastGitDraft.title) prTitle.value = lastGitDraft.title;
      if (prBody && !prBody.value.trim() && lastGitDraft.body) prBody.value = lastGitDraft.body;
      if (prBtn) prBtn.disabled = busy;
    }
  }

  // 같은 저장소를 동시에 읽으면 서버가 브랜치를 놓칠 수 있어, 앞의 읽기가 끝난 뒤 다음을 읽습니다.
  let gitReads = Promise.resolve();
  const refreshGitWorkflow = () => (gitReads = gitReads.then(readGitWorkflow));

  async function readGitWorkflow() {
    const room = getRoom();
    const section = $('code-git-section');
    if (!room || room.demo || !room.workspace) {
      if (section) section.hidden = true;
      return;
    }
    const roomId = room.id;
    try {
      const data = await api(route(roomId) + '/git-workflow');
      if (getRoom()?.id !== roomId) return;
      applyGitWorkflow(data);
    } catch {
      if (getRoom()?.id !== roomId) return;
      if (section) section.hidden = true;
    }
  }

  // Git 메뉴에서 '커밋하기'나 '푸시하고 PR 만들기'를 고르면 접힌 칸을 펴고 쓸 자리로 초점을 옮깁니다.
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
      if ($('code-git-msg') && lastGitDraft.message) $('code-git-msg').value = lastGitDraft.message;
      if ($('code-git-pr-title') && lastGitDraft.title) $('code-git-pr-title').value = lastGitDraft.title;
      if ($('code-git-pr-body') && lastGitDraft.body) $('code-git-pr-body').value = lastGitDraft.body;
    });
    $('code-git-commit-btn')?.addEventListener('click', async () => {
      const room = getRoom();
      const statusEl = $('code-git-status');
      const commitBtn = $('code-git-commit-btn');
      const prBtn = $('code-git-pr-btn');
      const msg = ($('code-git-msg')?.value || '').trim();
      if (!room || gitBusy || !msg) return;
      gitBusy = true;
      if (commitBtn) commitBtn.disabled = true;
      if (prBtn) prBtn.disabled = true;
      if (statusEl) statusText(statusEl, '커밋하는 중입니다…');
      try {
        const res = await api(route(room.id) + '/git-commit', { message: msg });
        if ($('code-git-msg')) $('code-git-msg').value = '';
        if (statusEl) statusText(statusEl, `파일 ${res.filesCommitted?.length || 0}개를 커밋했습니다: ${res.sha}`);
        await refreshGitWorkflow();
        onGitChanged?.();
      } catch (error) {
        if (statusEl) statusText(statusEl, error.message);
      } finally {
        gitBusy = false;
        refreshGitWorkflow();
      }
    });
    $('code-git-pr-btn')?.addEventListener('click', async () => {
      const room = getRoom();
      const statusEl = $('code-git-status');
      const commitBtn = $('code-git-commit-btn');
      const prBtn = $('code-git-pr-btn');
      const title = ($('code-git-pr-title')?.value || '').trim();
      const body = ($('code-git-pr-body')?.value || '').trim();
      if (!room || gitBusy || !title) return;
      if (!window.confirm(`현재 브랜치를 원격 저장소(origin)에 푸시하고 PR ‘${title}’을 만들까요?`)) return;
      gitBusy = true;
      if (commitBtn) commitBtn.disabled = true;
      if (prBtn) prBtn.disabled = true;
      if (statusEl) statusText(statusEl, '푸시하고 PR을 만드는 중입니다…');
      try {
        const res = await api(route(room.id) + '/git-pr', { title, body });
        if (statusEl) statusText(statusEl, `PR을 만들었습니다: ${res.url}`);
        await refreshGitWorkflow();
        onGitChanged?.();
      } catch (error) {
        if (statusEl) statusText(statusEl, error.message);
      } finally {
        gitBusy = false;
        refreshGitWorkflow();
      }
    });
  }

  function sync(activeTab) {
    const room = getRoom();
    const enabled = Boolean(room && !room.demo && room.workspace);
    const diagBtn = $('code-diag-btn');
    const input = $('code-symbol-input');
    if (diagBtn) diagBtn.disabled = !enabled || diagRunning || isSending();
    if (input) input.disabled = !enabled;
    renderArtifacts();
    if (room?.id !== loadedRoomId) {
      loadedRoomId = room?.id || '';
      currentDir = '';
      currentFile = '';
      highlightLine = 0;
      applyDaemons([]);
      if ($('code-git-section')) $('code-git-section').hidden = true;
      if ($('code-git-msg')) $('code-git-msg').value = '';
      if ($('code-git-pr-title')) $('code-git-pr-title').value = '';
      if ($('code-git-pr-body')) $('code-git-pr-body').value = '';
      if ($('code-git-status')) statusText($('code-git-status'), '');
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
      if (activeTab === 'code') {
        loadTree('');
        refreshDaemons();
        refreshGitWorkflow();
      }
    } else if (activeTab === 'code' && (isRunning() || !$('code-tree-list')?.children.length)) {
      if (!$('code-tree-list')?.children.length) loadTree(currentDir);
      refreshDaemons();
      refreshGitWorkflow();
    }
  }

  return { bind, sync, loadTree, loadFile, refreshDaemons, applyDaemons, refreshGitWorkflow, openGit };
}
