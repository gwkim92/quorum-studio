// 변경 보기: 실행 하나가 바꾼 파일이나 커밋하지 않은 파일을 모두 이어서 보입니다.
// 무엇을 보일지(모델)와 누르면 무엇을 할지는 app.js가 정하고, 여기서는 그리고 차례대로 불러옵니다.
// 짝지은 기기에서는 파일 하나를 읽을 때마다 Mac이 묻습니다. 그때(on.asks)는 스스로 읽지 않고 '내용 보기'를 누른 파일만 하나씩 읽습니다.
import { changeLabel, commentDraft, copyDiff, countNodes, diffBody, diffDisplayLines, hasDiff, modeLabel, noDiffLabel, openComment } from './diff.js';
import { byName, notText, orderFiles, renameLabel, renameNote } from './diff-review-ui.js';
import { panelWidths, splitPath } from './layout-rules.js';
import { moveFocus } from './sidebar-ui.js';

// 파일이 이보다 많으면 넓은 화면에도 목록을 둡니다. 목록은 foldedFiles줄만 보이다가 펼칩니다. 첫 코드가 화면 아래로 밀리지 않게 합니다.
const fewFiles = 3;
export const foldedFiles = 2;
const loadsAtOnce = 3;
const wrapKey = 'quorum:diff-wrap';
// 13px 코드 80자와 번호·기호 칸이 들어가는 폭(px)입니다. 이보다 좁으면 긴 줄을 스스로 바꿉니다.
const codeWidth = 700;
// 파일이 보이는 자리에 이만큼(px) 들어와야 본 것입니다. 코드 한 줄의 높이입니다.
const seenHeight = 21;

const statusLabels = { A: '새 파일', D: '삭제', R: '이름 바꿈' };
const plainLabel = label => (label === '변경' ? '' : label);

const recordLabels = { add: '새 파일', delete: '삭제' };

// 이름을 바꾼 파일의 두 이름을 한 줄로 만듭니다. 줄 수와 그 밖의 것은 새 이름의 줄을 씁니다.
const pairOf = (file, from, same) => ({ ...file, from, same: Boolean(same), paths: [file.path, from], label: file.undone ? file.label : renameLabel(same) });

// 실행이 바꾼 파일입니다. 결과의 목록(outcome)은 50개에서 끊기므로 실행 기록(changes)과 되돌리기 기록(record)을 합칩니다.
// 되돌린 파일은 호스트가 목록에서 빼므로 되돌리기 기록에서 다시 가져와 함께 보입니다. 이름을 바꾼 파일은 어디에 두 줄로 적혀 있어도 한 줄입니다.
export function runFiles(run, record = []) {
  const counted = byName(run.outcome?.files?.list || []);
  const numbers = file => ({ added: file?.added || 0, removed: file?.removed || 0 });
  const halves = file => ({ renamedFrom: file.renamedFrom, same: file.same });
  const rows = new Map((run.changes?.files || []).map(file => {
    const count = counted.get(file.path);
    return [file.path, { path: file.path, label: plainLabel(changeLabel(file)), ...numbers(count), ...(count ? halves(count) : { uncounted: true }) }];
  }));
  for (const file of run.outcome?.files?.list || []) {
    if (!byName([...rows.values()]).get(file.path)) rows.set(file.path, { path: file.path, label: statusLabels[file.status] || '', ...numbers(file), ...halves(file) });
  }
  // 되돌리기 기록은 디스크에 적힌 이름을 씁니다. 그 이름으로 되돌리고 내용을 읽으므로 같은 파일이면 이 줄이 남습니다.
  const listed = byName([...rows.values()]);
  for (const file of record) {
    const known = listed.get(file.path);
    if (known) rows.delete(known.path);
    rows.set(file.path, {
      path: file.path, ...halves(file), ...(file.undone ? { label: '되돌림', undone: true } : { label: recordLabels[file.kind] || '' }),
      ...numbers(file.undone || file.renamedFrom ? file : counted.get(file.path) || file),
    });
  }
  const named = byName([...rows.values()]);
  const joined = new Set();
  const all = [...rows.values()].map(({ renamedFrom, same, ...file }) => {
    const old = renamedFrom && named.get(renamedFrom);
    if (!renamedFrom || old && Boolean(old.undone) !== Boolean(file.undone)) return { ...file, paths: [file.path] };
    if (old) joined.add(old.path);
    return pairOf(file, old?.path || renamedFrom, same);
  });
  return orderFiles(all.filter(file => !joined.has(file.path)));
}

// 실행이 한쪽만 바꿨다고 기록한 이름 바꾸기입니다(셸로 옮긴 파일, 먼저 지워 둔 파일). Git이 짝을 알면(rows) 실행의 화면에서도 한 줄로 보입니다.
// 이때는 실행의 기록에 나머지 반쪽이 없으므로(joined) 내용은 마지막 커밋과 견줍니다.
export function joinPairs(files, rows) {
  const named = byName(files);
  const gone = new Set();
  const made = new Map();
  for (const row of rows) {
    const [file, old] = row.from ? [named.get(row.path), named.get(row.from)] : [];
    if (!file && !old || [file, old].some(half => half?.from || half?.undone)) continue;
    if (old) gone.add(old);
    if (file) gone.add(file);
    made.set(row.path, pairOf({ ...(file || { added: 0, removed: 0 }), path: file?.path || row.path, uncounted: true, joined: true }, row.from, row.same));
  }
  return made.size ? orderFiles([...files.filter(file => !gone.has(file)), ...made.values()]) : files;
}

// 커밋하지 않은 파일입니다(commitRows의 줄). 호스트는 줄 수를 알려 주지 않으므로 내용을 불러온 뒤에 셉니다.
export function openFiles(rows) {
  return orderFiles(rows.map(({ path, paths, from, same, hidden, reason, label, ...file }) => ({
    path, paths, uncounted: true, ...(hidden && { hidden }), ...(reason && { reason }), ...(file.program ? { program: true } : modeLabel(file) && { executable: file.executable }), ...(from && { from, same: Boolean(same) }),
    label: [from && renameLabel(same), label].filter(Boolean).join(' · ') || plainLabel(changeLabel(file)),
  })));
}

const fileName = path => String(path).split('/').at(-1);
// 긴 이름을 줄일 때 남겨 두는 끝의 글자 수입니다.
const nameEnd = 14;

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
  const isNarrow = () => Boolean(narrow?.matches);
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

  // 이 수(group)에 드는 다음 파일로 갑니다. 끝까지 갔으면 처음으로 돌아옵니다.
  // 끝의 짧은 파일들은 맨 위까지 올라오지 못합니다. 사용자가 움직이기 전까지는 앞서 간 파일(aim)의 다음을 찾습니다.
  function goNext(group) {
    const from = aim || readingPlace().part?.file.path;
    const at = model.files.findIndex(file => file.path === from);
    const next = [...model.files.slice(at + 1), ...model.files.slice(0, at + 1)].find(file => file.group === group);
    if (next) go(next.path, { focus: true });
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
  // 휴대폰에는 도구 설명이 없으므로 파일의 메뉴는 줄이지 않은 경로와, 이름 옆의 말이 뜻하는 것으로 시작합니다.
  function fillMenu(element, entries, file) {
    const told = file ? [file.path, file.from && renameNote(file.from), file.check].filter(Boolean) : [];
    element.replaceChildren(...told.map(text => node('p', 'action-menu-title', text)), ...entries.map(({ label, act, apart, danger }) => {
      const item = button('msg-action-btn' + (apart ? ' is-apart' : '') + (danger ? ' is-danger' : ''), label, () => act(item));
      return item;
    }));
  }
  const closeMenu = element => { if (element.matches?.(':popover-open')) element.hidePopover(); };

  // -------------------------------------------------------------------------------------------
  // 머리 줄

  const still = file => Boolean(file.from && file.same || file.hidden || asks() && notText.test(file.path));
  function countsOf(file) {
    const result = parts.get(file.path)?.result;
    if (file.from && file.same) return { added: 0, removed: 0 };
    if (!file.uncounted) return file;
    return result && !result.truncated ? (hasDiff(result) ? diffDisplayLines(result.content) : { added: 0, removed: 0 }) : null;
  }

  // 보이는 파일이 전부가 아니거나 아직 세지 못한 파일이 있으면 실행의 결과가 센 합(totals)을 쓰고, 그것도 없으면 적지 않습니다.
  function drawTotals() {
    const each = model.files.filter(file => !file.undone).map(countsOf);
    const sum = key => each.reduce((total, item) => total + (item[key] || 0), 0);
    const all = !model.partial && each.every(Boolean) ? { added: sum('added'), removed: sum('removed') } : model.totals;
    $('changes-counts').replaceChildren(...(all ? countNodes(all) : []));
  }

  // 제목 아래 한 줄입니다. 수를 누르면 그 수에 드는 다음 파일로 갑니다. 목록에 없는 파일의 수는 글로만 적습니다.
  function lineNodes({ total, parts: pieces }) {
    const held = new Set(model.files.map(file => file.group));
    return [`${total}개 중 `, ...pieces.flatMap(({ key, text }, at) => {
      const piece = held.has(key) ? button('changes-jump', text, () => goNext(key)) : node('span', '', text);
      if (held.has(key)) Object.assign(piece.dataset, { action: 'jump:' + key });
      if (key === 'check') piece.classList.add('is-check');
      return at ? [' · ', piece] : [piece];
    })];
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

  // 여기 보이는 것보다 커밋에 더 많이 담길 때의 경고입니다. 까닭 옆에서 바로 그 내용을 보러 갑니다.
  function warningNodes({ text, label, path }) {
    const look = button('quiet-button', label, () => on.whole(path));
    look.dataset.action = 'whole';
    return [icon('warning'), node('p', '', text), look];
  }

  // short는 휴대폰의 아래 띠와 좁힌 패널에 적는 말입니다. 읽어 주는 이름은 그대로입니다.
  const isTight = () => view.classList.contains('is-tight');
  function actionButton({ id, label, short, primary }) {
    const brief = (isNarrow() || isTight()) && short;
    const item = button(primary ? 'primary' : 'quiet-button', brief || label, () => press(item, () => on.act(id, item)));
    if (brief) item.setAttribute('aria-label', label);
    item.dataset.action = id;
    item.dataset.press = 'rest';
    return item;
  }

  // 휴대폰에서는 되돌리기와 커밋(또는 그 자리의 'all')이 엄지가 닿는 아래 띠(changes-foot)에 있고, 나머지 일은 ⋯ 안에 있습니다.
  // 통과하지 못한 결과에서는 커밋이 보통 버튼이지만 자리는 그대로입니다.
  const below = ({ id, primary }) => Boolean(primary) || ['undo', 'commit', 'all'].includes(id);
  const besideTitle = () => (isNarrow() ? model.actions.filter(below) : model.actions);
  function placeActions() {
    const pieces = [$('changes-actions'), $('changes-state')];
    if (isNarrow()) $('changes-foot').append(...pieces);
    else expandButton.before(...pieces);
  }

  // 커밋 버튼이 없어지면 그 까닭(state)이 버튼의 자리를 지킵니다. 그 자리로 되돌리기가 밀려오면 같은 곳을 두 번 누른 사람이 되돌리게 됩니다.
  function drawBar() {
    title.textContent = title.title = model.title || '';
    $('changes-total').textContent = model.count || '';
    redraw('state', [model.state, model.done], $('changes-state'), () => $('changes-state').replaceChildren(...(model.done ? [icon('check')] : []), ...(model.state ? [node('span', '', model.state)] : [])));
    $('changes-state').hidden = !model.state;
    const line = saying || model.line || '';
    redraw('line', [line, line.parts?.map(({ key }) => model.files.some(file => file.group === key))], $('changes-line'), () => $('changes-line').replaceChildren(...(line.parts ? lineNodes(line) : [line])));
    $('changes-line').hidden = !line;
    $('changes-review').textContent = model.review || '';
    $('changes-review').hidden = !model.review;
    const actions = besideTitle();
    redraw('actions', [model.key, isNarrow(), isTight(), actions], $('changes-actions'), () => $('changes-actions').replaceChildren(...actions.map(actionButton)));
    $('changes-foot').hidden = !isNarrow() || !actions.length && !model.state;
    redraw('scopes', model.scopes, $('changes-scopes'), () => {
      $('changes-scopes').replaceChildren(...model.scopes.map(({ id, label, pressed }) => {
        const item = button('changes-scope', label, () => on.scope(id));
        item.dataset.action = 'scope:' + id;
        item.setAttribute('aria-pressed', String(pressed));
        return item;
      }));
    });
    $('changes-scopes').hidden = !model.scopes.length;
    redraw('warning', model.warning, $('changes-warning'), () => $('changes-warning').replaceChildren(...(model.warning ? warningNodes(model.warning) : [])));
    $('changes-warning').hidden = !model.warning;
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

  // 휴대폰에서는 아래 띠에 없는 일이 이 목록 안에 있습니다. 줄바꿈과 실행 정보도 여기서 엽니다.
  menu.addEventListener('beforetoggle', event => {
    if (event.newState !== 'open') return;
    fillMenu(menu, [
      { label: wrapped() ? '줄바꿈 끄기' : '줄바꿈 켜기', act: () => { closeMenu(menu); setWrap(!wrapped()); } },
      ...(model.info ? [{ label: $('changes-info').hidden ? '실행 정보 보기' : '실행 정보 접기', act: () => { closeMenu(menu); toggleInfo(); } }] : []),
      ...model.actions.filter(action => !below(action)).map(({ id, label, danger }, at) => ({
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
  function toggleInfo() {
    setInfo($('changes-info').hidden);
    if (!$('changes-info').hidden) body.scrollTop = 0;
  }
  $('changes-info-toggle').addEventListener('click', toggleInfo);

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
    $('changes-wrap-state').textContent = wrap ? '켬' : '끔';
    returnTo(place);
  }
  function setWrap(wrap) {
    chosenWrap = wrap ? '1' : '0';
    try { localStorage.setItem(wrapKey, chosenWrap); } catch {}
    applyWrap();
  }
  $('changes-wrap').addEventListener('click', () => setWrap(!wrapped()));
  placeActions();
  narrow?.addEventListener('change', () => {
    placeActions();
    drawBar();
    applyWrap();
    keepFocus();
  });
  function fitBar() {
    const width = body.offsetWidth;
    if (!width || isTight() === width < panelWidths.shortBar) return;
    view.classList.toggle('is-tight', width < panelWidths.shortBar);
    drawBar();
  }
  if (typeof ResizeObserver === 'function') new ResizeObserver(() => { fitBar(); applyWrap(); }).observe(body);

  // -------------------------------------------------------------------------------------------
  // 파일 목록: Tab으로는 한 번에 지나가고 안에서는 화살표로 움직입니다.

  // 이름을 먼저, 폴더를 뒤에 둡니다. 모자라면 폴더의 앞쪽이, 그래도 모자라면 이름의 가운데가 줄어듭니다. 이름은 늘 왼쪽 끝에서 시작하고, 비슷한 이름은 끝이 다릅니다.
  function pathParts(path) {
    const letters = [...fileName(path).normalize('NFC')];
    const at = letters.length > 2 * nameEnd ? letters.length - nameEnd : letters.length;
    const name = node('span', 'file-path-name');
    name.append(...[letters.slice(0, at), letters.slice(at)].filter(({ length }) => length).map(piece => node('span', '', piece.join(''))));
    const code = node('span', 'file-path');
    code.title = path;
    code.append(name);
    const dir = splitPath(path).dir.slice(0, -1);
    if (dir) {
      const inner = node('bdi', '', dir);
      inner.dir = 'ltr';
      const box = node('span', 'file-path-dir');
      box.append(inner);
      code.append(box);
    }
    return code;
  }

  // 이름 옆에 적는 말입니다. 확인이 필요한 파일은 주황으로, 무엇을 확인할지는 그 말의 설명(title)과 파일의 메뉴에 적습니다.
  function labelsOf(file) {
    const result = parts.get(file.path)?.result;
    const none = result ? noDiffLabel(result) : still(file) && !file.from ? noDiffLabel({ kind: file.hidden ? 'denied' : 'binary' }) : null;
    const label = result?.undone ? '되돌림' : file.label;
    // 비밀 파일이라는 말에는 내용을 보이지 않는다는 뜻이 이미 있습니다.
    const told = Boolean(label && file.hidden);
    // 권한만 바뀐 파일은 볼 것이 없는 까닭이 그 말입니다. 실행할 수 있는 새 파일은 빈 파일이거나 글자가 아니어도 그렇다고 적습니다.
    const mode = (!none || file.program || result?.program) && (modeLabel(file) || result && modeLabel(result));
    return [
      ...(label ? [{ text: label, title: file.from ? renameNote(file.from) : told ? none?.title : '' }] : []),
      ...(none && !told ? [none] : []),
      ...(mode ? [{ text: mode }] : []),
      ...(file.check ? [{ text: '확인 필요', title: file.check, check: true }] : []),
    ];
  }
  const labelNodes = file => labelsOf(file).map(({ text, title, check }) => {
    const label = node('span', 'file-label' + (check ? ' is-check' : ''), text);
    if (title) label.title = title;
    return label;
  });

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
    files.hidden = listToggle.hidden = !model.files.length;
    files.classList.toggle('has-many', many);
    applyWrap();
    listRest.textContent = `파일 ${model.files.length - foldedFiles}개 더 보기`;
    listRest.hidden = !many;
    redraw('list', model.files.map(file => [file.path, file.from, labelsOf(file).map(({ text }) => text), file.check, countsOf(file)]), list, () => {
      const first = firstRows();
      list.replaceChildren(...model.files.map(file => {
        const item = node('li', first.has(file) ? '' : 'is-rest');
        const row = button('changes-file', undefined, () => go(file.path, { focus: true }));
        row.dataset.action = 'file:' + file.path;
        row.tabIndex = -1;
        row.append(pathParts(file.path), ...labelNodes(file), ...countNodes(countsOf(file) || {}));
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
  listToggle.addEventListener('click', () => {
    openList(!files.classList.contains('is-open'));
    if (files.classList.contains('is-open')) body.scrollTop = 0;
  });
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

  // 휴대폰에서 아래로 읽는 동안에는 탭 줄이 자리를 내줍니다(styles.css의 is-reading-down). 방향을 바꾸고 turnAt만큼(px) 움직여야 바뀝니다.
  // 탭 줄이 비켜 화면이 길어져도 굴러간 자리가 밀리지 않게, 아래에 그만큼(rowSpace) 남아 있을 때만 비킵니다. 끝에서 튕겨 돌아오는 것은 위로 올린 것이 아닙니다.
  const [turnAt, rowSpace] = [24, 120];
  let farthest = 0;
  function readOn() {
    const end = Math.max(0, body.scrollHeight - body.clientHeight);
    const top = Math.min(Math.max(0, body.scrollTop), end);
    const down = view.classList.contains('is-reading-down');
    const turned = down ? top === 0 || farthest - top >= turnAt : top - farthest >= turnAt && top >= rowSpace && end - top >= rowSpace;
    if (turned) view.classList.toggle('is-reading-down', !down);
    farthest = turned ? top : Math[down ? 'max' : 'min'](farthest, top);
  }

  let marking = false;
  body.addEventListener('scroll', () => {
    if (marking) return;
    marking = true;
    requestAnimationFrame(() => {
      marking = false;
      readOn();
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

  // 그린 것을 보았다고 적는 것(on.drawn)은 화면이 앞에 있고(on.front) 그린 뒤에 그 파일의 머리나 줄이 보이는 자리에 있을 때뿐입니다.
  // 가려지거나 밖에 있는 동안 그린 것은 적지 않고(unsaid) 두었다가 그 파일이 보일 때 적습니다. 그때까지는 지난번에 본 상태가 남아, 커밋 창이 다시 바뀐 파일로 봅니다.
  const sight = typeof IntersectionObserver === 'function' ? new IntersectionObserver(entries => {
    for (const { isIntersecting, target } of entries) {
      const part = parts.get(target.dataset.path);
      if (part?.section !== target) continue;
      const { inside } = part;
      part.inside = isIntersecting;
      if (!part.unsaid) continue;
      if (isIntersecting && on.front()) saw(part);
      else if (inside) on.behind();
    }
  }, { root: body, rootMargin: `-${seenHeight}px 0px` }) : null;

  function saw(part) {
    const [file, ...told] = part.unsaid;
    part.unsaid = null;
    on.drawn({ ...file, check: part.file.check }, ...told);
  }

  // 새로 지켜보면 지금 보이는지를 다음 프레임에 다시 알려 줍니다. 그리고 난 뒤와 화면이 앞으로 돌아온 뒤에 부릅니다.
  function look(list = parts.values()) {
    for (const part of list) {
      if (!part.unsaid) continue;
      if (!sight) saw(part);
      sight?.unobserve(part.section);
      sight?.observe(part.section);
    }
  }

  function want(path) {
    const part = parts.get(path);
    if (!part || part.wanted || part.state === 'shown' || still(part.file)) return;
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
    const { file } = part;
    part.wanted = false;
    part.state = 'loading';
    loading += 1;
    if (!part.result) showText(part, asks() ? 'Mac에서 허용을 기다리는 중입니다.' : '변경 내용을 불러오는 중입니다.', true);
    let refused = '';
    const result = await on.load(file).catch(error => { refused = error.message; });
    loading -= 1;
    if (parts.get(file.path) === part && model.key === key) {
      part.state = 'shown';
      if (result) show(part, result, file.stamps);
      else if (!part.result) showFailure(part, refused);
      else if (!sameState(part.stamps, part.file.stamps)) fallBehind(part, '이 파일을 다시 불러오지 못했습니다. 아래 내용은 지금 파일과 다를 수 있습니다.');
      if (aim) align(aim);
    }
    loadNext();
  }

  // 상태를 알려 주지 않는 호스트에서는 같은지 알 수 없습니다.
  const sameState = (one, two) => Boolean(one && two) && one.join() === two.join();

  // 그린 내용이 지금 파일보다 지난 것이면 파일 머리와 그 아래 한 줄에 알립니다. 읽던 것을 말없이 바꾸거나 지난 내용을 지금 것처럼 두지 않습니다.
  function fallBehind(part, text, again = () => { part.state = ''; want(part.file.path); }) {
    const reload = button('quiet-button', '다시 불러오기', () => {
      part.head.focus({ preventScroll: true });
      again();
    });
    part.notice.replaceChildren(node('span', '', text), reload);
    on.behind();
  }

  function showText(part, text, loading = false) {
    part.section.classList.toggle('is-loading', loading);
    part.body.replaceChildren(node('p', 'diff-empty field-hint', text));
  }

  // 누르면 그 파일을 읽습니다. 앞에 누른 파일이 Mac의 답을 기다리는 동안에는 차례를 기다립니다.
  function offer(part, text, label) {
    part.section.classList.remove('is-loading');
    part.body.replaceChildren(...(text ? [node('p', 'diff-empty field-hint', text)] : []), button('quiet-button diff-reload', label, () => {
      part.head.focus({ preventScroll: true });
      part.state = '';
      if (asks() && loading) showText(part, '앞 파일을 연 뒤 이어서 Mac에 묻습니다.', true);
      want(part.file.path);
    }));
  }
  const showFailure = (part, reason) => (asks() ? offer(part, reason || 'Mac에서 허용하지 않아 내용을 열지 못했습니다.', '다시 묻기')
    : offer(part, '이 파일의 변경 내용을 불러오지 못했습니다.', '다시 불러오기'));
  function close(part, text = '') {
    Object.assign(part, { state: '', wanted: false, result: null, signature: '', content: '', waiting: null, unsaid: null });
    part.notice.replaceChildren();
    if (still(part.file)) part.body.replaceChildren();
    else offer(part, text, '내용 보기');
    drawHead(part);
  }

  // 새로 읽은 내용이 같으면 화면을 그대로 둡니다. stamps는 읽기 시작할 때의 상태입니다.
  // 의견을 쓰는 중에 내용이 달라졌으면 바꾸지 않고 기다립니다(waiting). 보이는 것은 지난 내용이므로 그렇다고 알립니다.
  function show(part, result, stamps) {
    const { path } = part.file;
    const { stamp, ...shown } = result;
    const content = JSON.stringify(shown);
    const signature = JSON.stringify([content, on.comments(path)]);
    const state = stamp && stamps ? [stamp, ...stamps.slice(1)] : stamps;
    if (part.content === content) settle(part, state);
    if (part.signature === signature) return;
    if (part.body.querySelector('.diff-comment-input')?.value) {
      if (part.content === content) return;
      part.waiting = { result, stamps };
      return fallBehind(part, '의견을 쓰는 동안 파일이 바뀌었습니다. 아래는 바뀌기 전 내용입니다.', () => {
        const draft = commentDraft(part.body);
        part.body.replaceChildren();
        show(part, result, stamps);
        openComment(part.body, draft);
      });
    }
    Object.assign(part, { signature, content, result });
    const held = part.body.contains(document.activeElement);
    // 의견을 더하거나 그만두면 그사이 읽어 둔 새 내용을 그립니다.
    const catchUp = () => {
      const next = part.waiting || { result: part.result, stamps: part.stamps };
      show(part, next.result, next.stamps);
      if (!document.activeElement || document.activeElement === document.body) part.head.focus({ preventScroll: true });
    };
    const redrawComments = change => value => {
      change(path, value);
      catchUp();
    };
    part.section.classList.remove('is-loading');
    part.body.replaceChildren(...(noDiffLabel(result) ? [] : diffBody({ ...result, path }, {
      comments: on.comments(path),
      ...(on.addComment && { onAddComment: redrawComments(on.addComment), onRemoveComment: redrawComments(on.removeComment), onCancelComment: catchUp }),
    })));
    drawNotes(part);
    settle(part, state);
    if (held) part.head.focus({ preventScroll: true });
    drawHead(part);
    drawTotals();
    drawList();
  }

  // 되돌렸거나 실행 뒤에 다시 바뀐 파일의 화면은 실행이 한 일을 보일 뿐, 지금 파일의 내용이 아닙니다. 보았다고 적지 않습니다.
  function settle(part, stamps) {
    const { result, file } = part;
    Object.assign(part, { stamps, waiting: null, unsaid: null });
    part.notice.replaceChildren();
    if (file.undone || result?.changedSince || result?.asBefore || result?.undone) return;
    const binary = result ? result.kind === 'binary' : !file.from && !file.hidden;
    part.unsaid = [file, stamps, binary ? 'binary' : result?.truncated ? 'part' : ''];
    look([part]);
  }

  // 내용 위에 적는 말입니다. 실행의 기록을 다시 읽으면 달라질 수 있어 화면을 그릴 때마다 맞춥니다.
  function drawNotes({ result, file, body }) {
    const texts = !result || noDiffLabel(result) ? [] : [on.note(result), file.from && renameNote(file.from)].filter(Boolean);
    const drawn = [...body.querySelectorAll('.diff-note')];
    if (drawn.map(item => item.textContent).join('\n') === texts.join('\n')) return;
    for (const item of drawn) item.remove();
    body.prepend(...texts.map(text => node('p', 'field-hint diff-note', text)));
  }

  function drawHead(part) {
    const { file } = part;
    part.facts.replaceChildren(...labelNodes(file), ...countNodes(countsOf(file) || {}));
    part.trigger.hidden = Boolean(part.result || still(file)) && !fileActions(part).length;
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
    const notice = node('p', 'file-diff-notice');
    notice.setAttribute('role', 'status');
    const body = node('div', 'file-diff-body');
    top.append(head, facts, trigger, actions);
    section.append(top, error, notice, body);
    const part = { file, section, head, facts, trigger, body, notice, error, state: '', wanted: false, result: null, signature: '', content: '' };
    actions.addEventListener('beforetoggle', event => {
      if (event.newState === 'open') fillMenu(actions, fileActions(part, actions), part.file);
    });
    // 줄마다 있는 의견 버튼은 Tab 한 번에 지나가고, 그 안에서는 화살표로 움직입니다.
    const triggers = () => [...body.querySelectorAll('.diff-comment-trigger')];
    body.addEventListener('keydown', event => { if (triggers().includes(event.target)) moveFocus(event, triggers()); });
    body.addEventListener('focusin', event => {
      if (triggers().includes(event.target)) for (const item of triggers()) item.tabIndex = item === event.target ? 0 : -1;
    });
    parts.set(file.path, part);
    sight?.observe(section);
    if (asks() || still(file)) close(part);
    else {
      showText(part, '변경 내용을 불러오는 중입니다.', true);
      near?.observe(section);
    }
    return part;
  }

  // 파일의 메뉴입니다. 이름과 폴더를 줄이지 않고 적고, 이름을 바꿨거나 확인이 필요하면 그 까닭도 적습니다.
  function fileActions({ file, result, trigger, error }, actions) {
    const copy = { label: '내용 복사', async act(item) { if (await copyDiff(result)) item.textContent = '복사됨'; setTimeout(() => closeMenu(actions), 700); } };
    return [...(result && hasDiff(result) ? [copy] : []), ...on.fileActions(file, result).map(({ label, apart, danger, act }) => ({
      label, apart, danger, act() { closeMenu(actions); press(trigger, () => act(trigger), error); },
    }))];
  }

  function drawFiles() {
    const wanted = new Set(model.files.map(file => file.path));
    for (const [path, part] of parts) {
      if (wanted.has(path)) continue;
      for (const watch of [near, sight]) watch?.unobserve(part.section);
      part.section.remove();
      parts.delete(path);
    }
    model.files.forEach((file, at) => {
      const part = parts.get(file.path) || addPart(file);
      const before = part.file;
      part.file = file;
      // 내용을 읽을 것이 없는 파일은 이 줄이 전부입니다. 그런 파일이 되거나 더는 아니면 다시 엽니다.
      if (still(before) !== still(file)) reopen(part);
      if (still(file) && file.stamps && !sameState(part.stamps, file.stamps)) settle(part, file.stamps);
      drawHead(part);
      drawNotes(part);
      if (diffs.children[at] !== part.section) diffs.insertBefore(part.section, diffs.children[at] || null);
      if (!near && !asks()) want(file.path);
    });
  }

  function reopen(part) {
    if (asks() || still(part.file)) return close(part);
    Object.assign(part, { state: '', wanted: false });
    showText(part, '변경 내용을 불러오는 중입니다.', true);
    want(part.file.path);
  }

  // 되돌리거나 커밋해서 달라졌을 수 있는 내용만 조용히 다시 읽습니다.
  // 물어야 읽을 수 있는 기기에서는 다시 읽지 않습니다. 그사이 바뀐 파일은 지난 내용을 치우고 다시 열게 합니다.
  function refresh(before) {
    for (const part of parts.values()) {
      if (part.state !== 'shown' && part.state !== 'loading') continue;
      if (asks()) {
        if (part.state !== 'shown' || part.stamps?.join() === part.file.stamps?.join() && before.undoing === model.undoing) continue;
        // 상태가 비었으면 커밋하지 않은 변경이 없습니다. 파일을 고친 것이 아니라 커밋했거나 되돌린 것입니다.
        const settled = part.file.stamps?.every(stamp => !stamp);
        close(part, settled ? '내용을 연 뒤에 커밋했거나 되돌린 파일입니다.' : '내용을 연 뒤에 파일이 바뀌었습니다.');
        continue;
      }
      part.wanted = true;
      if (part.state === 'shown') part.state = 'stale';
    }
    loadNext();
  }

  // 모델: { key, title, count, line, state, review, warning, note, files, totals, partial, actions, scopes, info, undoing, revision }
  // files의 줄: { path, paths, from, same, label, added, removed, uncounted, undone, hidden, group, check, stamps }
  // line은 제목 아래 한 줄(글이나 { total, parts }), state는 커밋 버튼 자리에 적는 말(done이면 커밋을 마친 것), undoing은 되돌린 상태를 나타내는 값입니다.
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
      for (const watch of [near, sight]) watch?.disconnect();
      openList(false);
      // 볼 변경이 없으면 남는 것은 실행 정보뿐입니다.
      setInfo(model.info && !model.files.length);
      body.scrollTop = farthest = 0;
      view.classList.remove('is-reading-down');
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

  // 본 내용을 그대로 보이고 있는 파일들입니다. reading이면 보이는 자리에서 다시 읽고 있어 곧 새 내용을 볼 파일들입니다.
  const soon = part => part.inside && on.front() && (part.wanted || part.state === 'loading' || part.unsaid);
  const paths = ({ reading = false } = {}) => [...parts.values()].filter(part => (part.result || still(part.file)) && (reading ? soon(part) : !part.unsaid)).flatMap(part => part.file.paths);

  return { render, say, go, look, paths, focusTitle, collapse, keepFocus, showInfo: () => setInfo(true), shows: key => model.key === key, hasFiles: () => model.files.length > 0 };
}
