// 검색 창(⌘K / Ctrl+K)입니다. 최근 세션, 명령, 대화, 변경한 파일을 찾아 바로 엽니다.
// 세션과 명령은 화면이 이미 알고 있어 치는 대로 보이고, 대화와 파일은 호스트가 답한 뒤 그 아래에 붙습니다.
import { shortPath } from './layout-rules.js';
import { foldQuery, plainText, snippetAround } from './markdown-text.js';
import { sessionStateKey, stateInfo } from './run-state.js';
import { createStatusIcon } from './uistacks-ui.js';

const recentCount = 6;
const nothing = { query: '', talks: [], files: [] };

function projectName(room, rooms) {
  if (!room.workspace) return room.demo ? '데모' : '폴더 없음';
  const name = item => item.projectName || item.workspace.split('/').filter(Boolean).at(-1);
  const twin = rooms.some(other => other.workspace && other.workspace !== room.workspace && name(other) === name(room));
  return twin ? shortPath(room.workspace) : name(room);
}

// 호스트는 글을 한 줄로 잘라 주므로 표, 제목, 코드의 기호가 줄 중간에 남습니다. 읽을 글자만 남깁니다.
function readable(text) {
  const words = String(text ?? '').replace(/\s:?-{3,}:?(?=\s|$)/gu, '').replace(/(?:^|\s)(?:#{1,6}|```\w*)(?=\s|$)|\*\*/gu, ' ');
  return plainText(words.replace(/(?:\s*\|)+\s*/gu, ' · '));
}

// 사용자가 보낸 요청은 대화와 실행 기록 양쪽에서 찾아집니다. 대화에 있으면 그 줄 하나로 둡니다.
// 호스트는 세션 이름만 맞은 실행도 모두 돌려주므로, 요청에 검색어가 없는 실행은 뺍니다.
function mergeAnswer({ runs = [], messages = [] }, needle) {
  const said = run => messages.some(item => item.roomId === run.roomId && item.author === 'user'
    && (item.text === run.request || Math.abs(Date.parse(item.at) - Date.parse(run.startedAt)) < 5000));
  const requests = runs.filter(run => !run.matchedPaths?.length && foldQuery(run.request).includes(needle) && !said(run))
    .map(run => ({ roomId: run.roomId, roomName: run.roomName, runId: run.runId, author: 'user', text: run.request, at: run.startedAt }));
  return {
    talks: [...messages, ...requests].sort((a, b) => String(b.at || '').localeCompare(String(a.at || ''))),
    files: runs.filter(run => run.matchedPaths?.length),
  };
}

export function createSearchController({
  $, node, button, statusText, api, selectRoom, people, runDate, highlightParts,
  getQuickActions = () => [],
  getRooms = () => [],
  getRoom = () => undefined,
}) {
  const dialog = $('run-search-dialog'), input = $('run-search-query'), results = $('run-search-results');
  let answer = nothing;
  let options = [], chosen = -1;
  let composing = false, enterWaiting = false;
  let revision = 0, timer, opener;

  function setRunSearchStatus(message, error = false) {
    const status = $('run-search-status');
    status.classList.toggle('error', error);
    // 결과가 보이면 개수는 화면 읽기 프로그램에만 알립니다.
    status.classList.toggle('sr-only', !error && options.length > 0);
    statusText(status, message);
  }

  const isCurrent = value => dialog.open && value === revision;

  function choose(index) {
    chosen = index;
    options.forEach((item, at) => item.setAttribute('aria-selected', String(at === index)));
    if (options[index]) {
      input.setAttribute('aria-activedescendant', options[index].id);
      options[index].scrollIntoView({ block: 'nearest' });
    } else input.removeAttribute('aria-activedescendant');
  }

  // 설정을 바꾸는 명령은 Enter 한 번으로 실행되지 않게 저절로 고르지 않습니다. 한글을 조합하는 동안에도 고르지 않습니다.
  function chooseFirst() {
    choose(composing ? -1 : options.findIndex(item => item.dataset.changes === undefined));
  }

  function marked(tag, className, text, query) {
    const item = node(tag, className);
    item.append(...highlightParts(text, query).map(part => (part.hit ? node('mark', 'search-hit', part.text) : document.createTextNode(part.text))));
    return item;
  }

  function option(key, className, open) {
    const item = button('palette-row' + className, undefined, open);
    item.setAttribute('role', 'option');
    item.tabIndex = -1;
    item.dataset.key = key;
    return item;
  }

  // 고른 세션이나 메시지가 초점을 가져가므로, 닫으면서 검색을 연 단추로 돌려보내지 않습니다.
  function closeIfOpen() {
    opener = undefined;
    if (dialog.open) dialog.close();
  }

  async function openRoom(id, target) {
    if (await selectRoom(id, { searchRevision: revision, ...target })) closeIfOpen();
  }

  function sessionRow(room, query) {
    const { word, icon } = stateInfo(sessionStateKey(room));
    const row = option('room:' + room.id, '', () => openRoom(room.id));
    row.append(createStatusIcon(icon, 14), marked('span', 'palette-title', room.name, query),
      ...(word ? [node('span', 'sr-only', word)] : []), marked('span', 'palette-side', projectName(room, getRooms()), query));
    return row;
  }

  function actionRow(action, query) {
    const row = option('action:' + action.label, ' is-action', () => {
      closeIfOpen();
      action.run();
    });
    if (action.changes) row.dataset.changes = '';
    row.append(marked('span', 'palette-title', action.label, query),
      ...(action.keys ? [node('kbd', 'palette-keys', action.keys)] : action.hint ? [node('span', 'palette-side', action.hint)] : []));
    return row;
  }

  function talkRow(item, query) {
    const target = item.messageId === undefined ? { runId: item.runId, atRequest: true } : { messageId: item.messageId };
    const row = option(['talk', item.roomId, item.messageId ?? item.runId].join(':'), ' is-text', () => openRoom(item.roomId, target));
    row.append(marked('span', 'palette-text', snippetAround(readable(item.text), query, 140), query),
      node('span', 'palette-side', [item.roomName, people[item.author]?.name || '에이전트', runDate(item.at)].filter(Boolean).join(' · ')));
    return row;
  }

  function fileRow(run, query) {
    const row = option('files:' + run.runId, ' is-text', () => openRoom(run.roomId, { runId: run.runId }));
    row.append(marked('span', 'palette-text palette-path', run.matchedPaths.join('  '), query),
      node('span', 'palette-side', [run.request, run.roomName, runDate(run.startedAt)].filter(Boolean).join(' · ')));
    return row;
  }

  const byRecent = (a, b) => String(b.updatedAt || '').localeCompare(String(a.updatedAt || ''));

  function findSessions(needle) {
    const rooms = getRooms() || [];
    if (!needle) return rooms.filter(room => room.id !== getRoom()?.id).sort(byRecent).slice(0, recentCount);
    const words = needle.split(' ');
    const rank = room => {
      const name = foldQuery(room.name), all = name + ' ' + foldQuery(projectName(room, rooms));
      return name.startsWith(needle) ? 0 : name.includes(needle) ? 1 : words.every(word => all.includes(word)) ? 2 : 3;
    };
    return rooms.filter(room => rank(room) < 3).sort((a, b) => rank(a) - rank(b) || byRecent(a, b)).slice(0, 8);
  }

  function findActions(needle) {
    const words = needle.split(' ');
    const list = (getQuickActions() || []).filter(item => {
      const text = foldQuery([item.label, item.hint, item.keywords].filter(Boolean).join(' '));
      return words.every(word => text.includes(word));
    });
    return needle ? list.slice(0, 5) : list.filter(item => !item.changes);
  }

  function renderGroup(title, rows) {
    if (!rows.length) return [];
    const group = node('div', 'palette-group'), heading = node('div', 'palette-group-title', title);
    group.setAttribute('role', 'group');
    group.setAttribute('aria-label', title);
    heading.setAttribute('aria-hidden', 'true');
    group.append(heading, ...rows);
    return [group];
  }

  function describe(pending, failed) {
    if (failed) return setRunSearchStatus('대화와 파일을 찾지 못했습니다. 잠시 뒤 다시 검색하세요.', true);
    setRunSearchStatus(options.length ? `결과 ${options.length}개` : pending ? '찾는 중입니다…' : '맞는 결과가 없습니다. 다른 낱말로 찾아보세요.');
  }

  // 답이 늦게 와서 다시 그려도 화살표로 고른 줄은 그대로 둡니다.
  function render() {
    const query = input.value.trim(), needle = foldQuery(query);
    const kept = options[chosen]?.dataset.key;
    const found = answer.query === needle ? answer : nothing;
    results.replaceChildren(
      ...renderGroup(needle ? '세션' : '최근 세션', findSessions(needle).map(room => sessionRow(room, query))),
      ...renderGroup('명령', findActions(needle).map(action => actionRow(action, query))),
      ...renderGroup('변경한 파일', found.files.map(run => fileRow(run, query))),
      ...renderGroup('대화', found.talks.map(item => talkRow(item, query))),
    );
    options = [...results.querySelectorAll('[role="option"]')];
    options.forEach((item, index) => { item.id = 'palette-option-' + index; });
    input.setAttribute('aria-expanded', String(options.length > 0));
    const same = options.findIndex(item => item.dataset.key === kept);
    if (same >= 0 && !composing) choose(same);
    else chooseFirst();
    describe(needle && answer.query !== needle, found.failed);
  }

  async function ask(needle, mine) {
    let next;
    try {
      next = mergeAnswer(await api('/api/search?' + new URLSearchParams({ q: needle })), needle);
    } catch {
      next = { talks: [], files: [], failed: true };
    }
    if (!isCurrent(mine)) return;
    answer = { query: needle, ...next };
    render();
    if (enterWaiting) options[chosen]?.click();
    enterWaiting = false;
  }

  function queueRunSearch() {
    const mine = ++revision, needle = foldQuery(input.value);
    clearTimeout(timer);
    enterWaiting = false;
    chosen = -1;
    render();
    if (needle && (answer.query !== needle || answer.failed)) timer = setTimeout(() => ask(needle, mine), 200);
  }

  function showRunSearch() {
    if (document.querySelector('dialog[open]')) return;
    opener = document.activeElement;
    input.value = '';
    answer = nothing;
    composing = false;
    dialog.showModal();
    input.focus();
    queueRunSearch();
  }

  input.addEventListener('input', queueRunSearch);
  input.addEventListener('compositionstart', () => { composing = true; choose(-1); });
  input.addEventListener('compositionend', () => {
    composing = false;
    if (dialog.open) chooseFirst();
  });
  input.addEventListener('keydown', event => {
    if (event.isComposing || event.keyCode === 229) return;
    const step = { ArrowDown: 1, ArrowUp: -1 }[event.key];
    if (event.key === 'Escape') {
      event.preventDefault();
      dialog.close();
    } else if (step && options.length) {
      event.preventDefault();
      choose(chosen < 0 && step < 0 ? options.length - 1 : (chosen + step + options.length) % options.length);
    } else if (event.key === 'Enter') {
      event.preventDefault();
      if (options[chosen]) options[chosen].click();
      else enterWaiting = !options.length;
    }
  });
  dialog.addEventListener('close', () => {
    clearTimeout(timer);
    revision++;
    enterWaiting = false;
    if (!document.querySelector('dialog[open]') && opener?.getClientRects().length) opener.focus();
  });

  $('open-run-search').onclick = showRunSearch;
  $('open-run-search-mobile').onclick = showRunSearch;

  return { showRunSearch, setRunSearchStatus, isCurrent, closeIfOpen };
}
