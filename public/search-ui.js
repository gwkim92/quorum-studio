// 검색 창(⌘K / Ctrl+K)입니다. 최근 세션, 명령, 변경한 파일, 커밋, 대화를 찾아 바로 엽니다.
// 세션과 명령은 화면이 이미 알고 있어 치는 대로 보이고, 나머지는 호스트가 답한 뒤 그 아래에 붙습니다.
import { shortPath } from './layout-rules.js';
import { foldQuery, plainText, snippetAround } from './markdown-text.js';
import { isQuietRow, needsUser, rowIcon, runningWords, sessionSide, sessionStateKey, stateInfo } from './run-state.js';
import { createStatusIcon } from './uistacks-ui.js';

const recentCount = 6;
const nothing = { query: '', talks: [], files: [], commits: [] };
const moreCommands = '이름을 입력하면 명령을 더 찾습니다.';

// 명령의 단축키입니다. Chrome이 이미 쓰는 키는 뺐습니다. Mac에서 ⌥⌘N은 분할 보기를 열고, ⌥⌘↓는 창 안의 영역을 옮깁니다.
export const commandKeys = apple => (apple ? { changes: { code: 'KeyG', label: '⌥⌘G' } } : {
  create: { code: 'KeyN', label: 'Ctrl+Alt+N' }, next: { code: 'ArrowDown', label: 'Ctrl+Alt+↓' }, changes: { code: 'KeyG', label: 'Ctrl+Alt+G' },
});

// 누른 키가 부르는 명령입니다. 글쇠의 자리(code)로 가려 한글 자판에서도 같습니다. AltGr은 Ctrl+Alt로도 오지만 글자를 치는 키입니다.
export function pressedCommand(event, apple) {
  if (event.repeat || event.isComposing || event.keyCode === 229 || event.shiftKey || event.getModifierState('AltGraph')) return undefined;
  if (!event.altKey || event.metaKey !== apple || event.ctrlKey === apple) return undefined;
  return Object.entries(commandKeys(apple)).find(([, { code }]) => code === event.code)?.[0];
}

// 세션을 찾는 상태 말입니다. 목록에 적히는 말과 흔히 부르는 말, 실행 중이면 그 단계와 차례로 찾습니다. 끝난 상태는 거의 모든 세션에 맞아 빼고, '커밋 전'은 다 적었을 때만 찾습니다.
const alsoCalled = { reply: '답변 필요', approval: '허락 필요', running: '실행 중' };
const joined = text => foldQuery(text).replaceAll(' ', '');
function stateWord(room, needle) {
  const key = sessionStateKey(room), asked = joined(needle);
  if (Number(room.uncommitted) > 0 && asked === '커밋전') return '커밋 전';
  const live = ['running', 'stopping'].includes(key);
  if (asked.length < 2 || room.settled && !room.quiet || !needsUser(key) && !live) return '';
  const { word, short = word } = stateInfo(key), side = sessionSide(room, { filtered: true }).text;
  return [side, short, alsoCalled[key], ...(live ? runningWords(room) : [])].some(text => text && joined(text).startsWith(asked)) ? side : '';
}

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
function mergeAnswer({ runs = [], messages = [], commits = [] }, needle) {
  const said = run => messages.some(item => item.roomId === run.roomId && item.author === 'user'
    && (item.text === run.request || Math.abs(Date.parse(item.at) - Date.parse(run.startedAt)) < 5000));
  const requests = runs.filter(run => !run.matchedPaths?.length && foldQuery(run.request).includes(needle) && !said(run))
    .map(run => ({ roomId: run.roomId, roomName: run.roomName, runId: run.runId, author: 'user', text: run.request, at: run.startedAt }));
  return {
    talks: [...messages, ...requests].sort((a, b) => String(b.at || '').localeCompare(String(a.at || ''))),
    files: runs.filter(run => run.matchedPaths?.length),
    commits,
  };
}

export function createSearchController({
  $, node, button, statusText, api, selectRoom, people, runDate, highlightParts,
  getQuickActions = () => [],
  getRooms = () => [],
  getRoom = () => undefined,
  findsCommits = false,
  returnFocus = item => { if (item.getClientRects().length) item.focus(); },
  rest = () => {},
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
  // 브라우저는 그래도 초점을 되돌립니다. 이어 누른 Enter가 그 단추를 누르지 않게 잠깐 쉽니다.
  function closeIfOpen() {
    opener = undefined;
    if (!dialog.open) return;
    dialog.close();
    if (document.activeElement.matches('button')) rest(document.activeElement);
  }

  async function openRoom(id, target) {
    if (await selectRoom(id, { searchRevision: revision, ...target })) closeIfOpen();
  }

  function sessionRow(room, query) {
    const { word } = stateInfo(sessionStateKey(room)), { text, tone } = sessionSide(room);
    const row = option('room:' + room.id, isQuietRow(room) ? ' is-quiet' : '', () => openRoom(room.id));
    // 볼 일이 있거나 응답이 끊긴 줄은 목록과 같은 말과 색으로 상태를 보이고, 상태로 찾은 줄은 찾은 까닭을 보입니다. 나머지는 그림으로 충분합니다.
    const told = tone !== 'quiet' ? text : nameRank(room, foldQuery(query)) === unnamed && stateWord(room, query);
    const side = marked('span', 'palette-side', projectName(room, getRooms()), query);
    if (told) {
      const state = marked('span', 'palette-state', told, query);
      state.dataset.tone = tone;
      side.prepend(state, ' · ');
    }
    row.append(createStatusIcon(rowIcon(room), 14), marked('span', 'palette-title', room.name, query), ...(word && !told ? [node('span', 'sr-only', word)] : []), side);
    return row;
  }

  function actionRow(action, query) {
    const row = option('action:' + action.label, ' is-action', () => {
      closeIfOpen();
      action.run();
    });
    if (action.changes) row.dataset.changes = '';
    const side = action.hint || action.target;
    row.append(marked('span', 'palette-title', action.label, query),
      ...(action.keys ? [node('kbd', 'palette-keys', action.keys)] : side ? [node('span', 'palette-side', side)] : []));
    return row;
  }

  // 찾은 내용의 둘째 줄입니다. 세션의 줄처럼 프로젝트에서 시작하고, 좁아서 잘려도 어디의 일인지는 남습니다.
  function origin(id, name, ...more) {
    const room = (getRooms() || []).find(item => item.id === id);
    return node('span', 'palette-side', [room && projectName(room, getRooms()), name || room?.name, ...more].filter(Boolean).join(' · '));
  }

  function talkRow(item, query) {
    const target = item.messageId === undefined ? { runId: item.runId, atRequest: true } : { messageId: item.messageId };
    const row = option(['talk', item.roomId, item.messageId ?? item.runId].join(':'), ' is-text', () => openRoom(item.roomId, target));
    row.append(marked('span', 'palette-text', snippetAround(readable(item.text), query, 140), query),
      origin(item.roomId, item.roomName, people[item.author]?.name || '에이전트', runDate(item.at)));
    return row;
  }

  function fileRow(run, query) {
    const row = option('files:' + run.runId, ' is-text', () => openRoom(run.roomId, { runId: run.runId }));
    const side = origin(run.roomId, run.roomName, runDate(run.startedAt));
    if (run.request) side.append(node('span', 'palette-request', ' · ' + run.request));
    row.append(marked('span', 'palette-text palette-path', run.matchedPaths.join('  '), query), side);
    return row;
  }

  function commitRow({ roomId, runId, sha, subject, at }, query) {
    const row = option(['commit', roomId, sha].join(':'), ' is-text', () => openRoom(roomId, { runId }));
    const text = node('span', 'palette-text');
    text.append(marked('code', 'palette-path', sha, query), ' · ', marked('span', '', subject, query));
    row.append(text, origin(roomId, '', runDate(at)));
    return row;
  }

  const byRecent = (a, b) => String(b.updatedAt || '').localeCompare(String(a.updatedAt || ''));

  const unnamed = 3;
  function nameRank(room, needle) {
    const name = foldQuery(room.name), all = name + ' ' + foldQuery(projectName(room, getRooms()));
    return name.startsWith(needle) ? 0 : name.includes(needle) ? 1 : needle.split(' ').every(word => all.includes(word)) ? 2 : unnamed;
  }

  function findSessions(needle) {
    const rooms = getRooms() || [];
    if (!needle) return rooms.filter(room => room.id !== getRoom()?.id).sort(byRecent).slice(0, recentCount);
    return rooms.map(room => ({ room, rank: nameRank(room, needle) }))
      .filter(({ room, rank }) => rank < unnamed || stateWord(room, needle))
      .sort((a, b) => a.rank - b.rank || byRecent(a.room, b.room)).slice(0, 8).map(({ room }) => room);
  }

  function findActions(needle) {
    const words = needle.split(' ');
    const list = (getQuickActions() || []).filter(item => {
      const text = foldQuery([item.label, item.hint, item.keywords].filter(Boolean).join(' '));
      return words.every(word => text.includes(word));
    });
    return needle ? list.slice(0, 5) : list.filter(item => !item.typed);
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
    if (options.length || !pending) $('run-search-keys').textContent = options.length ? '↑↓ 이동 · Enter 열기 · Esc 닫기' : 'Esc 닫기';
    if (failed) return setRunSearchStatus('대화와 파일을 찾지 못했습니다. 잠시 뒤 다시 검색하세요.', true);
    setRunSearchStatus(options.length ? `결과 ${options.length}개` + (input.value.trim() ? '' : '. ' + moreCommands) : pending ? '찾는 중입니다…' : '맞는 결과가 없습니다. 다른 낱말로 찾아보세요.');
  }

  // 답이 늦게 와서 다시 그려도 화살표로 고른 줄은 그대로 둡니다.
  function render() {
    const query = input.value.trim(), needle = foldQuery(query);
    const kept = options[chosen]?.dataset.key;
    const found = answer.query === needle ? answer : nothing;
    const commands = findActions(needle).map(action => actionRow(action, query));
    if (!needle && commands.length) commands.push(node('p', 'palette-note', moreCommands));
    results.replaceChildren(
      ...renderGroup(needle ? '세션' : '최근 세션', findSessions(needle).map(room => sessionRow(room, query))),
      ...renderGroup('명령', commands),
      ...renderGroup('변경한 파일', found.files.map(run => fileRow(run, query))),
      ...renderGroup('커밋', found.commits.map(item => commitRow(item, query))),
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

  // 알림을 누르는 것처럼 창 밖의 일로 세션이 바뀌면 명령도 그 세션의 것으로 다시 그립니다.
  // 바로 바꾸는 명령은 앞 세션을 보고 골랐으므로 고른 것을 풀고, 같은 자리를 이어 눌러도 잠깐 받지 않습니다.
  function roomChanged() {
    if (!dialog.open) return;
    const acted = options[chosen]?.dataset.changes !== undefined;
    render();
    if (acted) choose(-1);
    for (const item of options) if (item.dataset.changes !== undefined) rest(item);
  }

  async function ask(needle, mine) {
    let next;
    try {
      next = mergeAnswer(await api('/api/search?' + new URLSearchParams({ q: needle, ...(findsCommits && { commits: 1 }) })), needle);
    } catch {
      next = { ...nothing, failed: true };
    }
    if (!isCurrent(mine)) return;
    answer = { ...next, query: needle };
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

  // Safari는 누른 단추에 초점을 두지 않으므로, 단추로 열었으면 그 단추를 기억합니다.
  function showRunSearch(event) {
    if (document.querySelector('dialog[open]')) return;
    opener = event?.currentTarget || document.activeElement;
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
    if (opener && !document.querySelector('dialog[open]')) returnFocus(opener);
  });

  $('open-run-search').onclick = showRunSearch;
  $('open-run-search-mobile').onclick = showRunSearch;

  return { showRunSearch, setRunSearchStatus, isCurrent, closeIfOpen, roomChanged };
}
