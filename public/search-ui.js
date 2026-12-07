// 실행 기록·방·메시지 통합 검색 모달(⌘K / Ctrl+K) 컨트롤러입니다.

export function createSearchController({
  $, node, button, statusText, api, selectRoom, modeNames, people, runLabel, runDate, highlightParts,
  getQuickActions = () => [],
  getRooms = () => [],
}) {
  const runSearchDialog = $('run-search-dialog');
  const runSearchQuery = $('run-search-query');
  const runSearchResults = $('run-search-results');
  let runSearchTimer;
  let runSearchRevision = 0;
  let runSearchComposing = false;
  let runSearchOpener;
  let searchFocusIndex = -1;

  function setRunSearchStatus(message, error = false) {
    const status = $('run-search-status');
    status.classList.toggle('error', error);
    statusText(status, message);
  }

  function runSearchIsCurrent(revision) {
    return runSearchDialog.open && revision === runSearchRevision;
  }

  function updateSearchFocus() {
    const buttons = [...runSearchResults.querySelectorAll('button.run-search-result')];
    buttons.forEach((btn, idx) => {
      const active = idx === searchFocusIndex;
      btn.classList.toggle('is-focused', active);
      if (active) btn.scrollIntoView({ block: 'nearest' });
    });
  }

  function highlighted(tag, klass, text, query) {
    const item = node(tag, klass);
    item.append(...highlightParts(text, query).map(part => (part.hit ? node('mark', 'search-hit', part.text) : document.createTextNode(part.text))));
    return item;
  }

  function renderSearchGroup(title, items) {
    if (!items.length) return null;
    const group = node('section', 'search-group');
    group.append(node('h3', 'search-group-title', title));
    const list = node('div', 'search-group-list');
    list.append(...items);
    group.append(list);
    return group;
  }

  function quickActionButtons(query) {
    const q = query.trim().toLowerCase();
    const list = (getQuickActions() || []).filter(item => {
      if (!q) return true;
      const haystack = [item.label, item.hint, item.keywords].filter(Boolean).join(' ').toLowerCase();
      return haystack.includes(q);
    });
    return list.slice(0, q ? 5 : 10).map(item => {
      const row = button('run-search-result is-action', undefined, () => {
        runSearchDialog.close();
        item.run?.();
      });
      const title = q ? highlighted('span', 'run-search-result-title', item.label, query) : node('span', 'run-search-result-title', item.label);
      row.append(title, node('span', 'run-search-result-meta', item.hint || '빠른 실행'));
      return row;
    });
  }

  async function searchRuns(query, revision) {
    try {
      const data = await api('/api/search?' + new URLSearchParams({ q: query }));
      if (!runSearchIsCurrent(revision)) return;
      searchFocusIndex = -1;

      const actionItems = quickActionButtons(query);

      const roomItems = (data.rooms || []).map(item => {
        const row = button('run-search-result', undefined, async () => {
          if (await selectRoom(item.id, { searchRevision: revision })) runSearchDialog.close();
        });
        const title = highlighted('span', 'run-search-result-title', item.name, query);
        title.prepend('# ');
        row.append(title,
          item.workspace ? highlighted('span', 'run-search-result-meta', item.workspace, query)
            : node('span', 'run-search-result-meta', item.demo ? '협업 예시 · 데모' : '폴더 미지정'));
        return row;
      });

      const runItems = (data.runs || []).map(result => {
        const row = button('run-search-result', undefined, () => {
          setRunSearchStatus('실행 기록을 여는 중입니다…');
          selectRoom(result.roomId, { runId: result.runId, searchRevision: revision });
        });
        const mode = modeNames[result.mode];
        const title = result.request || mode || '실행 기록';
        const meta = [result.roomName, mode, runLabel(result), runDate(result.startedAt)].filter(Boolean).join(' · ');
        row.append(highlighted('span', 'run-search-result-snippet', title, query), node('span', 'run-search-result-meta', meta));
        if (result.matchedPaths.length) {
          const paths = node('span', 'run-search-result-paths');
          paths.append(...result.matchedPaths.map(path => highlighted('code', '', path, query)));
          row.append(paths);
        }
        return row;
      });

      const msgItems = (data.messages || []).map(msg => {
        const row = button('run-search-result', undefined, async () => {
          if (await selectRoom(msg.roomId, { searchRevision: revision, messageId: msg.messageId })) runSearchDialog.close();
        });
        const who = people[msg.author]?.name || '참여자';
        row.append(highlighted('span', 'run-search-result-snippet', msg.text, query),
          node('span', 'run-search-result-meta', [msg.roomName, who, runDate(msg.at)].filter(Boolean).join(' · ')));
        return row;
      });

      const groups = [
        renderSearchGroup('빠른 실행', actionItems),
        renderSearchGroup('채팅방', roomItems),
        renderSearchGroup('실행 · 변경 파일', runItems),
        renderSearchGroup('대화 메시지', msgItems),
      ].filter(Boolean);

      runSearchResults.replaceChildren(...groups);
      const total = actionItems.length + roomItems.length + runItems.length + msgItems.length;
      setRunSearchStatus(total ? `검색 결과 ${total}건` : '일치하는 결과가 없습니다.');
    } catch {
      if (runSearchIsCurrent(revision)) setRunSearchStatus('검색하지 못했습니다. 검색어를 다시 입력하세요.', true);
    }
  }

  function queueRunSearch() {
    const revision = ++runSearchRevision;
    clearTimeout(runSearchTimer);
    runSearchResults.replaceChildren();
    searchFocusIndex = -1;
    const query = runSearchQuery.value.trim();
    if (!query) {
      const actionItems = quickActionButtons('');
      const quickRooms = (getRooms() || []).slice(0, 6).map(item => {
        const row = button('run-search-result', undefined, async () => {
          if (await selectRoom(item.id)) runSearchDialog.close();
        });
        const title = node('span', 'run-search-result-title', '# ' + item.name);
        row.append(title, node('span', 'run-search-result-meta', item.demo ? '데모' : (item.workspace || '폴더 미지정')));
        return row;
      });
      const groups = [
        renderSearchGroup('빠른 실행', actionItems),
        renderSearchGroup('채팅방 바로 이동', quickRooms),
      ].filter(Boolean);
      runSearchResults.replaceChildren(...groups);
      setRunSearchStatus('빠른 실행을 고르거나 검색어를 입력하세요.');
      return;
    }
    setRunSearchStatus('검색 중…');
    runSearchTimer = setTimeout(() => searchRuns(query, revision), 200);
  }

  function showRunSearch() {
    if (document.querySelector('dialog[open]')) return;
    runSearchOpener = document.activeElement;
    runSearchDialog.showModal();
    runSearchQuery.focus();
    queueRunSearch();
  }

  runSearchQuery.addEventListener('input', event => {
    if (!event.isComposing && !runSearchComposing) queueRunSearch();
  });
  runSearchQuery.addEventListener('compositionstart', () => {
    runSearchComposing = true;
    clearTimeout(runSearchTimer);
    runSearchRevision++;
    runSearchResults.replaceChildren();
  });
  runSearchQuery.addEventListener('compositionend', () => {
    runSearchComposing = false;
    if (runSearchDialog.open) queueRunSearch();
  });
  runSearchQuery.addEventListener('keydown', event => {
    if (event.key === 'Escape' && !event.isComposing && !runSearchComposing) {
      event.preventDefault();
      runSearchDialog.close();
      return;
    }
    const buttons = [...runSearchResults.querySelectorAll('button.run-search-result')];
    if (!buttons.length || event.isComposing) return;
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      searchFocusIndex = (searchFocusIndex + 1) % buttons.length;
      updateSearchFocus();
    } else if (event.key === 'ArrowUp') {
      event.preventDefault();
      searchFocusIndex = searchFocusIndex <= 0 ? buttons.length - 1 : searchFocusIndex - 1;
      updateSearchFocus();
    } else if (event.key === 'Enter' && searchFocusIndex >= 0 && buttons[searchFocusIndex]) {
      event.preventDefault();
      buttons[searchFocusIndex].click();
    }
  });
  runSearchDialog.addEventListener('close', () => {
    clearTimeout(runSearchTimer);
    runSearchRevision++;
    runSearchComposing = false;
    searchFocusIndex = -1;
    if (!document.querySelector('dialog[open]') && runSearchOpener?.getClientRects().length) runSearchOpener.focus();
  });

  $('open-run-search').onclick = showRunSearch;
  $('open-run-search-mobile').onclick = showRunSearch;

  return {
    showRunSearch,
    queueRunSearch,
    setRunSearchStatus,
    isCurrent: runSearchIsCurrent,
    closeIfOpen: () => { if (runSearchDialog.open) runSearchDialog.close(); },
  };
}
