// 변경 보기: 실행 하나가 바꾼 파일이나 커밋하지 않은 파일을 모두 이어서 보입니다.
// 무엇을 보일지(모델)와 누르면 무엇을 할지는 app.js가 정하고, 여기서는 그리고 차례대로 불러옵니다.
// 짝지은 기기에서는 파일 하나를 읽을 때마다 Mac이 묻습니다. 그때(on.asks)는 스스로 읽지 않고 '내용 보기'를 누른 파일만 하나씩 읽습니다.
import { changeLabel, copyDiff, countNodes, diffBody, diffDisplayLines, hasDiff } from './diff.js';
import { commitMax, isTestFilePath } from './diff-review-ui.js';
import { panelWidths, splitPath } from './layout-rules.js';
import { moveFocus } from './sidebar-ui.js';

// 파일이 이보다 많으면 넓은 화면에도 목록을 둡니다. 목록은 foldedFiles줄만 보이다가 펼칩니다. 첫 코드가 화면 아래로 밀리지 않게 합니다.
const fewFiles = 3;
export const foldedFiles = 2;
const loadsAtOnce = 3;
// 한 화면에 이어 붙이는 파일 수입니다. 커밋 창이 한 번에 담는 수와 같아, 커밋하는 파일은 모두 여기서 볼 수 있습니다.
export const viewMax = commitMax;
const wrapKey = 'quorum:diff-wrap';
// 코드 80자와 번호·기호 칸이 들어가는 폭(px)입니다. 이보다 좁으면 긴 줄을 스스로 바꿉니다.
const codeWidth = 631;

// 고친 코드를 먼저, 그것을 확인하는 테스트를 뒤에 둡니다.
export function orderFiles(files) {
  const rank = ({ path }) => (isTestFilePath(path) ? 1 : 0);
  return [...files].sort((a, b) => rank(a) - rank(b) || (a.path < b.path ? -1 : a.path > b.path ? 1 : 0));
}

const statusLabels = { A: '새 파일', D: '삭제', R: '이름 바꿈' };
const plainLabel = label => (label === '변경' ? '' : label);

const recordLabels = { add: '새 파일', delete: '삭제' };

// 실행이 바꾼 파일입니다. 결과의 목록(outcome)은 50개에서 끊기므로 실행 기록(changes)과 되돌리기 기록(record)을 합칩니다.
// 되돌린 파일은 호스트가 목록에서 빼므로 되돌리기 기록에서 다시 가져와 함께 보입니다.
export function runFiles(run, record = []) {
  const counted = new Map((run.outcome?.files?.list || []).map(file => [file.path, file]));
  const numbers = file => ({ added: file?.added || 0, removed: file?.removed || 0 });
  const rows = new Map((run.changes?.files || []).map(file => [file.path, { path: file.path, label: plainLabel(changeLabel(file)), ...numbers(counted.get(file.path)) }]));
  for (const file of counted.values()) if (!rows.has(file.path)) rows.set(file.path, { path: file.path, label: statusLabels[file.status] || '', ...numbers(file) });
  for (const file of record) {
    if (file.undone) rows.set(file.path, { path: file.path, label: '되돌림', undone: true, ...numbers(file) });
    else rows.set(file.path, { path: file.path, label: recordLabels[file.kind] || '', ...numbers(counted.get(file.path) || file) });
  }
  return orderFiles(rows.values());
}

// 커밋하지 않은 파일입니다. 호스트는 줄 수를 알려 주지 않으므로 내용을 불러온 뒤에 셉니다. 내용을 보일 수 없는 파일(.env 등)은 까닭과 함께 끝에 둡니다.
export function openFiles({ files = [], leftOut = [] }) {
  return [files, leftOut].flatMap(list => orderFiles(list.map(file => ({ path: file.path, label: file.label || plainLabel(changeLabel(file)), uncounted: true, ...(file.stamp && { stamp: file.stamp }) }))));
}

const fileName = path => String(path).split('/').at(-1);

export function createChangesView({ $, node, button, icon, openModal, on }) {
  const view = $('studio-run-detail');
  const body = $('changes-body');
  const title = $('changes-title');
  const alert = $('changes-error');
  const list = $('changes-list');
  const listToggle = $('changes-files-toggle');
  const listRest = $('changes-files-rest');
  const files = $('changes-files');
  const diffs = $('changes-diffs');
  const menu = $('changes-menu');
  const expandButton = $('changes-expand');
  const dialog = $('run-dialog');
  const home = view.parentElement;
  const narrow = globalThis.matchMedia?.(`(max-width: ${panelWidths.changesNarrow}px)`);
  const parts = new Map();
  let model = { key: '', files: [], actions: [], scopes: [] };
  let drawn = {};
  let loading = 0;
  let lastPlace = null;
  let aim = '';
  let menus = 0;

  // -------------------------------------------------------------------------------------------
  // 보던 자리: 맨 위에 걸린 파일과 거기서 내려온 만큼으로 기억합니다. 창을 옮기거나 줄바꿈을 바꿔도 같은 곳을 봅니다.

  const topOf = element => element.getBoundingClientRect().top;
  function readingPlace() {
    const edge = topOf(body);
    const part = [...parts.values()].findLast(({ section }) => topOf(section) <= edge + 1);
    return part ? { part, offset: edge - topOf(part.section) } : { offset: body.scrollTop };
  }
  function returnTo({ part, offset }) {
    if (part) body.scrollTop += topOf(part.section) - topOf(body) + offset;
    else body.scrollTop = offset;
  }

  // 고른 파일의 머리를 맨 위로 올립니다. 위쪽 파일이 뒤늦게 불려 와 밀리면 사용자가 움직이기 전까지 다시 맞춥니다.
  function align(path) {
    const part = parts.get(path);
    if (part) body.scrollTop += topOf(part.section) - topOf(body);
  }
  for (const type of ['wheel', 'touchmove', 'keydown', 'pointerdown']) body.addEventListener(type, () => { aim = ''; }, { passive: true });

  function go(path, { focus = false } = {}) {
    if (!parts.has(path)) return;
    align(path);
    aim = path;
    if (focus) parts.get(path).head.focus({ preventScroll: true });
    markCurrent();
  }

  // -------------------------------------------------------------------------------------------
  // 누르면 하는 일. 처리하는 동안 끄지(disabled) 않고 잠갔다는 표시만 해, 이 버튼이 연 창을 닫으면 초점이 돌아옵니다.

  async function press(item, work, place = alert) {
    if (item.getAttribute('aria-disabled') === 'true') return;
    item.setAttribute('aria-disabled', 'true');
    place.textContent = '';
    try {
      await work();
    } catch (error) {
      place.textContent = error.message;
    } finally {
      item.removeAttribute('aria-disabled');
      keepFocus();
    }
  }

  // 누른 버튼이 사라져 초점을 잃었으면 제목이 받습니다. 다른 곳으로 옮긴 초점은 그대로 둡니다.
  function keepFocus() {
    const held = document.activeElement;
    if (!view.hidden && (!held || held === document.body)) focusTitle();
  }
  const focusTitle = () => title.focus({ preventScroll: true });

  // 단추에 붙는 목록입니다. 열 때마다 지금 할 수 있는 일을 다시 묻습니다.
  // 휴대폰에는 도구 설명이 없으므로 파일의 메뉴는 줄이지 않은 경로(name)로 시작합니다.
  function fillMenu(element, entries, name) {
    element.replaceChildren(...(name ? [node('p', 'action-menu-title', name)] : []), ...entries.map(({ label, act, apart, danger }) => {
      const item = button('msg-action-btn' + (apart ? ' is-apart' : '') + (danger ? ' is-danger' : ''), label, () => act(item));
      return item;
    }));
  }
  const closeMenu = element => { if (element.matches?.(':popover-open')) element.hidePopover(); };

  // -------------------------------------------------------------------------------------------
  // 머리 줄

  function countsOf(file) {
    const result = parts.get(file.path)?.result;
    if (!file.uncounted) return file;
    return result && !result.truncated ? (hasDiff(result) ? diffDisplayLines(result.content) : { added: 0, removed: 0 }) : null;
  }

  function drawTotals() {
    const each = model.files.filter(file => !file.undone).map(countsOf);
    const sum = key => each.reduce((total, item) => total + (item[key] || 0), 0);
    $('changes-counts').replaceChildren(...(each.every(Boolean) ? countNodes({ added: sum('added'), removed: sum('removed') }) : []));
  }

  // 바뀐 부분만 다시 그려 초점을 지킵니다. 초점이 있던 버튼을 새로 그렸으면 같은 일을 하는 새 버튼으로 옮깁니다.
  function redraw(name, value, host, draw) {
    const signature = JSON.stringify(value);
    if (drawn[name] === signature) return;
    drawn[name] = signature;
    const held = host.contains(document.activeElement) ? document.activeElement.dataset?.action || '' : null;
    draw();
    if (held === null) return;
    const next = [...host.querySelectorAll('button')].find(item => item.dataset.action === held);
    (next || title).focus({ preventScroll: true });
  }

  function actionButton({ id, label, primary }) {
    const item = button(primary ? 'primary' : 'quiet-button', label, () => press(item, () => on.act(id, item)));
    item.dataset.action = id;
    return item;
  }

  // 커밋 버튼이 없어지면 그 까닭(state)이 버튼의 자리를 지킵니다. 그 자리로 되돌리기가 밀려오면 같은 곳을 두 번 누른 사람이 되돌리게 됩니다.
  function drawBar() {
    title.textContent = model.title;
    redraw('state', [model.state, model.done], $('changes-state'), () => $('changes-state').replaceChildren(...(model.done ? [icon('check')] : []), ...(model.state ? [node('span', '', model.state)] : [])));
    $('changes-state').hidden = !model.state;
    const line = saying || model.line || '';
    if ($('changes-line').textContent !== line) $('changes-line').textContent = line;
    $('changes-line').hidden = !line;
    $('changes-review').textContent = model.review || '';
    $('changes-review').hidden = !model.review;
    redraw('actions', [model.key, model.actions], $('changes-actions'), () => $('changes-actions').replaceChildren(...model.actions.map(actionButton)));
    redraw('scopes', model.scopes, $('changes-scopes'), () => {
      $('changes-scopes').replaceChildren(...model.scopes.map(({ id, label, pressed }) => {
        const item = button('changes-scope', label, () => on.scope(id));
        item.dataset.action = 'scope:' + id;
        item.setAttribute('aria-pressed', String(pressed));
        return item;
      }));
    });
    $('changes-scopes').hidden = !model.scopes.length;
    $('changes-info-toggle').hidden = !model.info;
    $('changes-note').textContent = model.note || '';
    $('changes-note').hidden = !model.note;
    for (const element of [$('changes-wrap'), $('changes-more'), expandButton]) element.hidden = !model.files.length;
  }

  // 누른 일이 무엇을 기다리는지 제목 아래에 잠시 적습니다. 빈 글이면 제자리의 한 줄로 돌아갑니다.
  let saying = '';
  function say(text) {
    saying = text;
    drawBar();
  }

  // 휴대폰에서는 되돌리기가 커밋 옆이 아니라 이 목록 안에 있습니다. 줄바꿈도 여기서 켜고 끕니다.
  menu.addEventListener('beforetoggle', event => {
    if (event.newState !== 'open') return;
    fillMenu(menu, [
      { label: wrapped() ? '줄바꿈 끄기' : '줄바꿈 켜기', act: () => { closeMenu(menu); setWrap(!wrapped()); } },
      ...model.actions.filter(action => !action.primary).map(({ id, label, danger }, at) => ({
        label, danger, apart: at === 0, act: () => { closeMenu(menu); press($('changes-more'), () => on.act(id, $('changes-more'))); },
      })),
    ]);
  });

  // -------------------------------------------------------------------------------------------
  // 실행 정보와 줄바꿈

  function setInfo(open) {
    $('changes-info').hidden = !open;
    $('changes-info-toggle').setAttribute('aria-expanded', String(open));
  }
  $('changes-info-toggle').addEventListener('click', () => {
    setInfo($('changes-info').hidden);
    if (!$('changes-info').hidden) body.scrollTop = 0;
  });

  const savedWrap = () => { try { return localStorage.getItem(wrapKey); } catch { return null; } };
  let chosenWrap = savedWrap();
  const wrapped = () => view.classList.contains('is-wrapped');
  const beside = width => files.classList.contains('has-many') && width >= panelWidths.filesBeside;
  function fitsCode() {
    const width = body.offsetWidth;
    if (!width) return !narrow?.matches;
    return width - (beside(width) ? files.offsetWidth : 0) >= codeWidth;
  }
  function applyWrap() {
    const wrap = chosenWrap === null ? !fitsCode() : chosenWrap === '1';
    if (wrap === wrapped() && $('changes-wrap').hasAttribute('aria-pressed')) return;
    const place = readingPlace();
    view.classList.toggle('is-wrapped', wrap);
    $('changes-wrap').setAttribute('aria-pressed', String(wrap));
    returnTo(place);
  }
  function setWrap(wrap) {
    chosenWrap = wrap ? '1' : '0';
    try { localStorage.setItem(wrapKey, chosenWrap); } catch {}
    applyWrap();
  }
  $('changes-wrap').addEventListener('click', () => setWrap(!wrapped()));
  narrow?.addEventListener('change', applyWrap);
  if (typeof ResizeObserver === 'function') new ResizeObserver(applyWrap).observe(body);

  // -------------------------------------------------------------------------------------------
  // 파일 목록: Tab으로는 한 번에 지나가고 안에서는 화살표로 움직입니다.

  // 이름을 먼저, 폴더를 뒤에 둡니다. 모자라면 폴더의 앞쪽이, 그래도 모자라면 이름의 앞쪽이 줄어듭니다(비슷한 이름은 끝이 다릅니다).
  function pathParts(path) {
    const dir = splitPath(path).dir.slice(0, -1);
    const code = node('span', 'file-path');
    code.title = path;
    const cut = (className, text) => {
      const box = node('span', className);
      const inner = node('bdi', '', text);
      inner.dir = 'ltr';
      box.append(inner);
      return box;
    };
    code.append(cut('file-path-name', fileName(path)), ...(dir ? [cut('file-path-dir', dir)] : []));
    return code;
  }

  const rows = () => [...list.querySelectorAll('.changes-file')];
  const visibleRows = () => rows().filter(row => !row.getClientRects || row.getClientRects().length);

  // 접은 목록에 보이는 줄입니다. 가장 많이 바뀐 파일이 접힌 쪽에 있으면 마지막 줄 대신 그 파일을 보입니다.
  function firstRows() {
    const size = file => (file.undone ? 0 : (file.added || 0) + (file.removed || 0));
    const biggest = model.files.reduce((best, file) => (size(file) > size(best) ? file : best), model.files[0]);
    const first = model.files.slice(0, foldedFiles);
    return new Set(first.includes(biggest) ? first : [...first.slice(0, -1), biggest]);
  }

  function drawList() {
    const many = model.files.length > fewFiles;
    files.hidden = !model.files.length;
    files.classList.toggle('has-many', many);
    applyWrap();
    listRest.textContent = `파일 ${model.files.length - foldedFiles}개 더 보기`;
    listRest.hidden = !many;
    redraw('list', model.files.map(file => [file, countsOf(file)]), list, () => {
      const first = firstRows();
      list.replaceChildren(...model.files.map(file => {
        const item = node('li', first.has(file) ? '' : 'is-rest');
        const row = button('changes-file', undefined, () => go(file.path, { focus: true }));
        row.dataset.action = 'file:' + file.path;
        row.tabIndex = -1;
        row.append(pathParts(file.path), ...(file.label ? [node('span', 'file-label', file.label)] : []), ...countNodes(countsOf(file) || {}));
        item.append(row);
        return item;
      }));
      markCurrent();
    });
  }

  function openList(open) {
    files.classList.toggle('is-open', open);
    for (const item of [listToggle, listRest]) item.setAttribute('aria-expanded', String(open));
  }
  listToggle.addEventListener('click', () => openList(!files.classList.contains('is-open')));
  listRest.addEventListener('click', () => {
    openList(true);
    list.querySelector('.is-rest .changes-file')?.focus();
  });
  list.addEventListener('keydown', event => moveFocus(event, visibleRows()));
  list.addEventListener('focusin', event => {
    for (const row of rows()) row.tabIndex = row === event.target ? 0 : -1;
  });

  // 지금 읽는 파일의 줄에 표시합니다.
  function markCurrent() {
    const path = readingPlace().part?.file.path || model.files[0]?.path;
    for (const row of rows()) {
      const current = row.dataset.action === 'file:' + path;
      if (current) row.setAttribute('aria-current', 'true');
      else row.removeAttribute('aria-current');
      if (!list.contains(document.activeElement)) row.tabIndex = current ? 0 : -1;
    }
  }
  let marking = false;
  body.addEventListener('scroll', () => {
    if (marking) return;
    marking = true;
    requestAnimationFrame(() => {
      marking = false;
      if (dialog.open) lastPlace = readingPlace();
      markCurrent();
    });
  }, { passive: true });

  // -------------------------------------------------------------------------------------------
  // 파일마다의 변경 내용: 보이는 곳에서 600px 안으로 들어오면 불러오고, 한꺼번에 셋까지만 부릅니다.

  const asks = () => Boolean(on.asks?.());
  const near = typeof IntersectionObserver === 'function' ? new IntersectionObserver(entries => {
    for (const { isIntersecting, target } of entries) if (isIntersecting && !asks()) want(target.dataset.path);
  }, { root: body, rootMargin: '600px 0px' }) : null;

  function want(path) {
    const part = parts.get(path);
    if (!part || part.wanted || part.state === 'shown') return;
    part.wanted = true;
    loadNext();
  }

  function loadNext() {
    while (loading < (asks() ? 1 : loadsAtOnce)) {
      const next = model.files.map(file => parts.get(file.path)).find(part => part?.wanted && part.state !== 'loading');
      if (!next) return;
      load(next);
    }
  }

  async function load(part) {
    const { key } = model;
    part.wanted = false;
    part.state = 'loading';
    part.stamp = part.file.stamp;
    loading += 1;
    if (!part.result) showText(part, asks() ? 'Mac에서 허용을 기다리는 중입니다.' : '변경 내용을 불러오는 중입니다.', true);
    let refused = '';
    const result = await on.load(part.file.path).catch(error => { refused = error.message; });
    loading -= 1;
    if (parts.get(part.file.path) === part && model.key === key) {
      part.state = 'shown';
      if (result) show(part, result);
      else if (!part.result) showFailure(part, refused);
      if (aim) align(aim);
    }
    loadNext();
  }

  function showText(part, text, loading = false) {
    part.section.classList.toggle('is-loading', loading);
    part.content.replaceChildren(node('p', 'diff-empty field-hint', text));
  }

  // 누르면 그 파일을 읽습니다. 앞에 누른 파일이 Mac의 답을 기다리는 동안에는 차례를 기다립니다.
  function offer(part, text, label) {
    part.section.classList.remove('is-loading');
    part.content.replaceChildren(...(text ? [node('p', 'diff-empty field-hint', text)] : []), button('quiet-button diff-reload', label, () => {
      part.head.focus({ preventScroll: true });
      part.state = '';
      if (asks() && loading) showText(part, '앞 파일을 연 뒤 이어서 Mac에 묻습니다.', true);
      want(part.file.path);
    }));
  }
  const showFailure = (part, reason) => (asks() ? offer(part, reason || 'Mac에서 허용하지 않아 내용을 열지 못했습니다.', '다시 묻기')
    : offer(part, '이 파일의 변경 내용을 불러오지 못했습니다.', '다시 불러오기'));
  function close(part, text = '') {
    Object.assign(part, { state: '', wanted: false, result: null, signature: '' });
    offer(part, text, '내용 보기');
    drawHead(part);
  }

  // 새로 읽은 내용이 같거나 의견을 쓰는 중이면 화면을 그대로 둡니다.
  function show(part, result) {
    const { path } = part.file;
    const signature = JSON.stringify([result, on.comments(path)]);
    if (part.signature === signature || part.content.querySelector('.diff-comment-input')?.value) return;
    Object.assign(part, { signature, result });
    const held = part.content.contains(document.activeElement);
    const note = on.note(result);
    const redrawComments = change => value => {
      change(path, value);
      show(part, result);
      if (!document.activeElement || document.activeElement === document.body) part.head.focus({ preventScroll: true });
    };
    part.section.classList.remove('is-loading');
    part.content.replaceChildren(...(note ? [node('p', 'field-hint diff-note', note)] : []), ...diffBody({ ...result, path }, {
      comments: on.comments(path),
      ...(on.addComment && { onAddComment: redrawComments(on.addComment), onRemoveComment: redrawComments(on.removeComment) }),
    }));
    if (held) part.head.focus({ preventScroll: true });
    drawHead(part);
    drawTotals();
    drawList();
  }

  function drawHead(part) {
    const { file, result } = part;
    const label = result?.undone ? '되돌림' : file.label;
    part.facts.replaceChildren(...(label ? [node('span', 'file-label', label)] : []), ...countNodes(countsOf(file) || {}));
    part.trigger.hidden = Boolean(result) && !fileActions(part).length;
  }

  function addPart(file) {
    const section = node('section', 'file-diff');
    section.dataset.path = file.path;
    section.setAttribute('aria-label', fileName(file.path));
    const top = node('div', 'file-diff-head');
    const head = node('h3', 'file-diff-name');
    head.tabIndex = -1;
    const facts = node('span', 'file-diff-facts');
    const trigger = node('button', 'icon-button file-diff-more');
    trigger.type = 'button';
    trigger.setAttribute('aria-label', fileName(file.path) + ' 메뉴');
    trigger.append(icon('ellipsis'));
    const actions = node('div', 'anchored action-menu');
    actions.id = 'file-menu-' + (++menus);
    actions.popover = 'auto';
    actions.setAttribute('role', 'group');
    actions.setAttribute('aria-label', fileName(file.path) + ' 메뉴');
    trigger.setAttribute('popovertarget', actions.id);
    head.append(pathParts(file.path));
    const error = node('p', 'form-error diff-error');
    error.setAttribute('role', 'alert');
    const content = node('div', 'file-diff-body');
    top.append(head, facts, trigger, actions);
    section.append(top, error, content);
    const part = { file, section, head, facts, trigger, content, error, state: '', wanted: false, result: null, signature: '' };
    actions.addEventListener('beforetoggle', event => {
      if (event.newState === 'open') fillMenu(actions, fileActions(part, actions), file.path);
    });
    // 줄마다 있는 의견 버튼은 Tab 한 번에 지나가고, 그 안에서는 화살표로 움직입니다.
    const triggers = () => [...content.querySelectorAll('.diff-comment-trigger')];
    content.addEventListener('keydown', event => { if (triggers().includes(event.target)) moveFocus(event, triggers()); });
    content.addEventListener('focusin', event => {
      if (triggers().includes(event.target)) for (const item of triggers()) item.tabIndex = item === event.target ? 0 : -1;
    });
    parts.set(file.path, part);
    if (asks()) close(part);
    else {
      showText(part, '변경 내용을 불러오는 중입니다.', true);
      near?.observe(section);
    }
    return part;
  }

  function fileActions({ file, result, trigger, error }, actions) {
    const copy = { label: '내용 복사', async act(item) { if (await copyDiff(result)) item.textContent = '복사됨'; setTimeout(() => closeMenu(actions), 700); } };
    return [...(result && hasDiff(result) ? [copy] : []), ...on.fileActions(file, result).map(({ label, apart, danger, act }) => ({
      label, apart, danger, act() { closeMenu(actions); press(trigger, act, error); },
    }))];
  }

  function drawFiles() {
    const wanted = new Set(model.files.map(file => file.path));
    for (const [path, part] of parts) {
      if (wanted.has(path)) continue;
      near?.unobserve(part.section);
      part.section.remove();
      parts.delete(path);
    }
    model.files.forEach((file, at) => {
      const part = parts.get(file.path) || addPart(file);
      part.file = file;
      drawHead(part);
      if (diffs.children[at] !== part.section) diffs.insertBefore(part.section, diffs.children[at] || null);
      if (!near && !asks()) want(file.path);
    });
  }

  // 되돌리거나 커밋해서 달라졌을 수 있는 내용만 조용히 다시 읽습니다.
  // 물어야 읽을 수 있는 기기에서는 다시 읽지 않습니다. 그사이 바뀐 파일은 지난 내용을 치우고 다시 열게 합니다.
  function refresh(before) {
    for (const part of parts.values()) {
      if (part.state !== 'shown' && part.state !== 'loading') continue;
      if (asks()) {
        if (part.state === 'shown' && (part.stamp !== part.file.stamp || before.undoing !== model.undoing)) close(part, '내용을 연 뒤에 파일이 바뀌었습니다.');
        continue;
      }
      part.wanted = true;
      if (part.state === 'shown') part.state = 'stale';
    }
    loadNext();
  }

  // 모델: { key, title, line, state, review, note, files, actions, scopes, info, undoing, revision }
  // line은 제목 아래 한 줄, state는 커밋 버튼 자리에 적는 말(done이면 커밋을 마친 것), undoing은 되돌린 상태를 나타내는 값입니다.
  function render(next) {
    const moved = next.key !== model.key;
    const before = model;
    const changed = !moved && next.revision !== model.revision;
    model = next;
    if (moved) {
      drawn = {};
      aim = '';
      alert.textContent = saying = '';
      for (const part of parts.values()) part.section.remove();
      parts.clear();
      near?.disconnect();
      openList(false);
      // 볼 변경이 없으면 남는 것은 실행 정보뿐입니다.
      setInfo(model.info && !model.files.length);
      body.scrollTop = 0;
    }
    drawBar();
    drawFiles();
    drawList();
    drawTotals();
    if (changed) refresh(before);
  }

  // -------------------------------------------------------------------------------------------
  // 크게 보기: 같은 화면을 창으로 옮길 뿐 다시 그리지 않습니다. 닫으면 보던 자리 그대로 돌아옵니다.

  function sayExpanded(open) {
    const label = open ? '작게 보기' : '크게 보기';
    expandButton.setAttribute('aria-label', label);
    expandButton.title = label;
    expandButton.setAttribute('aria-expanded', String(open));
  }
  function expand() {
    const place = readingPlace();
    dialog.append(view);
    openModal(dialog);
    returnTo(place);
    sayExpanded(true);
    expandButton.focus();
  }
  // 창이 닫히면 그 안의 자리는 모두 0으로 읽힙니다. 닫기 전에 읽어 두고, Esc로 닫혀도 마지막에 본 자리로 돌아갑니다.
  function collapse() {
    if (view.parentElement === home) return;
    const place = dialog.open ? readingPlace() : lastPlace || readingPlace();
    home.append(view);
    if (dialog.open) dialog.close();
    returnTo(place);
    lastPlace = null;
    sayExpanded(false);
    if (!document.activeElement || document.activeElement === document.body) expandButton.focus({ preventScroll: true });
  }
  dialog.addEventListener('cancel', () => { lastPlace = readingPlace(); });
  dialog.addEventListener('close', collapse);
  expandButton.addEventListener('click', () => (view.parentElement === home ? expand() : collapse()));

  return { render, say, go, focusTitle, collapse, keepFocus, showInfo: () => setInfo(true), shows: key => model.key === key, hasFiles: () => model.files.length > 0 };
}
