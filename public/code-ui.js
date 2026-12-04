// 스튜디오 패널 '코드' 탭 컨트롤러입니다: 프로젝트 파일 탐색·심볼 검색·구문/타입 진단·백그라운드 서버 관리.
export function createCodeController({ $, node, button, statusText, api, route, getRoom, isRunning, isSending }) {
  let loadedRoomId = '';
  let currentDir = '';
  let currentFile = '';
  let highlightLine = 0;
  let searchTimer = 0;
  let diagRunning = false;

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
      list.replaceChildren(node('li', 'field-hint code-empty', '프로젝트 폴더가 지정된 방에서 코드를 탐색할 수 있습니다.'));
      return;
    }
    const roomId = room.id;
    currentDir = dir;
    renderBreadcrumbs();
    try {
      const data = await api(route(roomId) + '/tree?dir=' + encodeURIComponent(dir));
      if (getRoom()?.id !== roomId) return;
      const items = [];
      if (dir) {
        const up = dir.split('/').slice(0, -1).join('/');
        const backBtn = button('code-entry is-dir', undefined, () => loadTree(up));
        backBtn.append(node('span', 'code-entry-badge', 'DIR'), node('span', 'code-entry-name', '..'));
        const backLi = node('li');
        backLi.append(backBtn);
        items.push(backLi);
      }
      for (const entry of data.entries || []) {
        const li = node('li');
        const btn = button('code-entry ' + (entry.kind === 'dir' ? 'is-dir' : 'is-file'), undefined, () => {
          if (entry.kind === 'dir') loadTree(entry.path);
          else loadFile(entry.path, 1, 0);
        });
        btn.classList.toggle('is-active', entry.kind === 'file' && entry.path === currentFile);
        const badge = node('span', 'code-entry-badge', entry.kind === 'dir' ? 'DIR' : 'FILE');
        const name = node('span', 'code-entry-name', entry.name);
        btn.append(badge, name);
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
    viewer.replaceChildren(node('p', 'field-hint code-empty', '파일을 읽는 중…'));
    try {
      const data = await api(`${route(roomId)}/file?path=${encodeURIComponent(filePath)}&start=${reqStart}&end=${reqEnd}`);
      if (getRoom()?.id !== roomId) return;
      const meta = node('span', 'field-hint', `${data.startLine}–${data.endLine} / ${data.totalLines}줄`);
      const navControls = [];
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
        list.replaceChildren(node('li', 'field-hint code-empty', '일치하는 심볼이나 코드가 없습니다.'));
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
    if (summary) statusText(summary, '구문·타입 진단 실행 중…');
    try {
      const data = await api(route(roomId) + '/diagnostics', {});
      if (getRoom()?.id !== roomId) return;
      const diags = data.diagnostics || [];
      if (summary) {
        statusText(summary, data.ok
          ? `${data.tool} · 오류 0건 (${data.checkedFiles}개 확인)`
          : `${data.tool} · 오류 ${data.count}건`);
      }
      if (list) {
        list.hidden = !diags.length;
        list.replaceChildren(...diags.map(d => {
          const li = node('li');
          const row = button('code-diag-item', undefined, () => loadFile(d.file, 1, d.line));
          row.append(
            node('strong', 'code-diag-loc', `${d.file}:${d.line}`),
            node('span', 'code-diag-msg', d.message),
          );
          li.append(row);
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

  async function refreshDaemons() {
    const room = getRoom();
    const section = $('code-daemons-section');
    const list = $('code-daemons-list');
    if (!section || !list || !room || room.demo) {
      if (section) section.hidden = true;
      return;
    }
    try {
      const data = await api(route(room.id) + '/daemons');
      const items = data.daemons || [];
      section.hidden = items.length === 0;
      list.replaceChildren(...items.map(d => {
        const li = node('li', 'code-daemon-item');
        const info = node('div', 'code-daemon-info');
        info.append(
          node('strong', '', `${d.name} (${d.status})`),
          node('code', 'field-hint', `${d.command} · pid ${d.pid}`),
        );
        li.append(info);
        if (d.status === 'running') {
          const stopBtn = button('quiet-button', '종료', async () => {
            stopBtn.disabled = true;
            await api(route(room.id) + '/daemons/stop', { id: d.id }).catch(() => {});
            refreshDaemons();
          });
          li.append(stopBtn);
        }
        return li;
      }));
    } catch {
      section.hidden = true;
    }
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
  }

  function sync(activeTab) {
    const room = getRoom();
    const enabled = Boolean(room && !room.demo && room.workspace);
    const diagBtn = $('code-diag-btn');
    const input = $('code-symbol-input');
    if (diagBtn) diagBtn.disabled = !enabled || diagRunning || isSending();
    if (input) input.disabled = !enabled;
    if (room?.id !== loadedRoomId) {
      loadedRoomId = room?.id || '';
      currentDir = '';
      currentFile = '';
      highlightLine = 0;
      if ($('code-symbol-input')) $('code-symbol-input').value = '';
      if ($('code-symbol-results')) {
        $('code-symbol-results').hidden = true;
        $('code-symbol-results').replaceChildren();
      }
      if ($('code-diag-summary')) statusText($('code-diag-summary'), enabled ? '파일 탐색이나 진단을 실행해 보세요.' : '');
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
      }
    } else if (activeTab === 'code' && (isRunning() || !$('code-tree-list')?.children.length)) {
      if (!$('code-tree-list')?.children.length) loadTree(currentDir);
      refreshDaemons();
    }
  }

  return { bind, sync, loadTree, loadFile, refreshDaemons };
}
