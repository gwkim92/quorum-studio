// 변경 보기에서 커밋까지: 실제 화면(changes-ui.js)과 커밋 창, app.js의 연결을 파일이 정말 바뀌는 가짜 호스트에 이어, 화면이 보인 내용과 커밋에 담긴 내용을 견준다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { runInNewContext } from 'node:vm';
import * as changesView from '../public/changes-ui.js';
import * as choices from '../public/diff-review-ui.js';
import { readGitInfo } from '../public/git-quickbar-ui.js';
import * as rules from '../public/layout-rules.js';
import { pressGuard } from '../public/press-guard.js';
import * as cards from '../public/run-card.js';
import * as states from '../public/run-state.js';
import * as format from '../public/ui-format.js';
import { MiniElement, button, installDom, node } from './fixtures/mini-dom.js';
import { fromPage } from './fixtures/page-parts.js';

const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
MiniElement.prototype.getBoundingClientRect = () => ({ top: 0, height: 0 });
const settled = async () => { for (let i = 0; i < 12; i += 1) await new Promise(setImmediate); };
function part(from, to) {
  const start = app.indexOf(from);
  const end = app.indexOf(to, start);
  assert.ok(start >= 0 && end > start, from);
  return app.slice(start, end);
}

// 파일의 내용을 갖고 있는 호스트입니다. head는 마지막 커밋, disk는 지금 파일이고, 상태(stamp)는 둘의 내용과 되돌리기가 쓴 횟수(writes)에서 만듭니다.
// runs는 실행마다 바꾼 파일의 앞뒤 내용입니다: { 실행: { 경로: { before, after, maybeMine } } }
// asks는 호스트가 처음 보는 이름이라 확인을 부탁하는 파일입니다.
// modes는 실행 권한이 마지막 커밋과 다른 파일입니다: { 경로: 지금 실행할 수 있는지 }
function hostWith({ head, disk, runs = {}, renames = {}, asks = [] }) {
  const host = { modes: {}, counts: {}, times: {}, programs: new Set(), head: { ...head }, disk: { ...disk }, runs, renames, branch: 'main', writes: {}, commits: [], down: new Set(), asked: [], read: [] };
  const stamp = path => JSON.stringify([host.disk[path] ?? '', host.head[path] ?? '', host.writes[path] ?? 0, host.modes[path] ?? '']);
  const old = path => (renames[path] && host.disk[path] !== undefined && host.disk[renames[path]] === undefined ? renames[path] : undefined);
  const status = () => {
    const paths = [...new Set([...Object.keys(host.head), ...Object.keys(host.disk)])].filter(path => host.head[path] !== host.disk[path]).sort();
    const row = path => {
      const to = Object.keys(renames).find(name => old(name) === path);
      return { path, after: host.disk[path] === undefined ? ' D' : host.head[path] === undefined ? '??' : ' M', stamp: stamp(path), ...(path in host.modes && { executable: host.modes[path] }), ...(host.programs.has(path) && { program: true }), ...(host.counts[path] && { added: host.counts[path][0], removed: host.counts[path][1] }), ...(host.times[path] && { modified: host.times[path] }), ...(old(path) && { renamedFrom: old(path), same: host.disk[path] === host.head[old(path)] }), ...(to && { renamedTo: to }) };
    };
    const secret = path => path.endsWith('.env');
    const files = paths.filter(path => !secret(path) && !asks.includes(path)).map(row);
    const leftOut = [...paths.filter(secret).map(path => ({ ...row(path), hidden: true, reason: 'secret', label: '비밀 파일' })), ...asks.map(path => ({ ...row(path), reason: 'unfamiliar', label: '새 파일' }))];
    return { isGit: true, stamped: true, checksBranch: true, branch: host.branch, head: JSON.stringify(host.head), files, leftOut, changedCount: files.length, skippedSensitive: leftOut.length, hasChanges: files.length > 0 };
  };
  const undone = (name, path) => runs[name][path].undone;
  const record = name => ({
    files: Object.entries(runs[name]).map(([path, { before, after, maybeMine = false }]) => ({
      path, kind: before === undefined ? 'add' : after === undefined ? 'delete' : 'modify', undone: Boolean(undone(name, path)), touched: !maybeMine, maybeMine, mixed: false,
      changedSince: ![before, after].includes(host.disk[path]) || undefined === after && host.disk[path] !== undefined && host.disk[path] !== before,
      ...(host.disk[path] === before && !undone(name, path) && { asBefore: true }), added: 1, removed: 1,
      ...(runs[name][renames[path]] && { renamedFrom: renames[path], same: before === undefined && after === runs[name][renames[path]].before }),
      ...(Object.keys(renames).some(to => renames[to] === path && runs[name][to]) && { renamedTo: Object.keys(renames).find(to => renames[to] === path) }),
      commits: host.commits.filter(commit => path in commit.files && commit.files[path] === after).map(({ sha }) => sha),
    })), unrecorded: [], commits: [], moved: false,
  });
  const patch = (path, before, after) => ({ path, kind: 'diff', truncated: false, content: [`@@ -1,${before ? before.split('\n').length : 0} +1,${after ? after.split('\n').length : 0} @@`, ...(before || '').split('\n').filter(Boolean).map(line => '-' + line), ...(after || '').split('\n').filter(Boolean).map(line => '+' + line)].join('\n') });
  host.reply = async (url, body) => {
    const { pathname, searchParams } = new URL(url, 'http://host');
    const action = pathname.split('/').at(-1);
    host.asked.push(body ? [action, body] : [action]);
    if (host.down.has(action)) throw Error('끊김');
    const name = searchParams.get('runId');
    const path = searchParams.get('path');
    if (action === 'git-info' || action === 'git-workflow') return status();
    if (action === 'rollback' && !body) return record(name);
    if (action === 'diff' && name) {
      const { before, after } = runs[name][path];
      const { changedSince, asBefore, undone: back } = record(name).files.find(file => file.path === path);
      return { ...patch(path, before, after), runId: name, undone: back, changedSince, asBefore };
    }
    if (action === 'diff') return patch(path, host.head[searchParams.get('from') || path], host.disk[path]);
    if (action === 'rollback') {
      for (const file of body.files) {
        const entry = runs[body.runId][file];
        const text = body.redo ? entry.after : entry.before;
        if (text === undefined) delete host.disk[file]; else host.disk[file] = text;
        host.writes[file] = (host.writes[file] ?? 0) + 1;
        entry.undone = !body.redo;
      }
      return {};
    }
    if (action !== 'git-commit') throw Error(url);
    if (host.branch === 'HEAD') throw Object.assign(Error('선택된 브랜치가 없어 커밋하지 않았습니다.'), { code: 'GIT' });
    if (body.branch !== host.branch) throw Object.assign(Error('브랜치가 바뀌었습니다.'), { code: 'BRANCH_CHANGED' });
    if (body.files.some((file, at) => body.stamps[at] !== stamp(file))) throw Object.assign(Error('바뀐 파일이 있습니다.'), { code: 'STALE_RUN' });
    const files = Object.fromEntries(body.files.map(file => [file, host.disk[file]]));
    const had = Object.values(host.head);
    for (const file of body.files) if (files[file] === undefined) delete host.head[file]; else host.head[file] = files[file];
    host.commits.unshift({ sha: `${host.commits.length + 1}`.repeat(10), message: body.message, files, had });
    return {};
  };
  host.status = status;
  return host;
}

function open(t, host, { room = {}, ...extra } = {}) {
  installDom(t);
  const observers = globalThis.IntersectionObserver;
  // outside에 넣지 않은 파일은 모두 보이는 자리에 있습니다. 가까이 온 파일은 그 밖에 있어도 읽습니다.
  const outside = new Set();
  globalThis.IntersectionObserver = class {
    constructor(seen, { rootMargin }) { Object.assign(this, { seen, near: rootMargin.startsWith('600') }); }
    observe(target) { queueMicrotask(() => this.seen([{ isIntersecting: this.near || !outside.has(target.dataset.path), target }])); }
    unobserve() {} disconnect() {}
  };
  t.after(() => { globalThis.IntersectionObserver = observers; });
  const heard = {};
  document.addEventListener = (type, listener) => { heard[type] = listener; };
  const pane = node('div');
  const inspector = node('div');
  inspector.id = 'inspector';
  pane.append(fromPage('studio-run-detail'));
  inspector.append(pane);
  document.body.append(inspector, fromPage('run-dialog'));
  const $ = id => document.getElementById(id) || node('div');
  const comments = [];
  const toasts = [];
  const history = Object.entries(host.runs).map(([id, files], at) => ({
    id, mode: 'work', status: 'done', request: `${id} 요청`, startedAt: `2026-12-2${at}T00:00:00Z`, endedAt: '2999-12-31T00:00:00Z', taskIds: [],
    changes: { kind: 'git', files: Object.entries(files).map(([path, { before, after }]) => ({ path, before: '', after: before === undefined ? '??' : after === undefined ? ' D' : ' M' })) },
    undo: { files: Object.keys(files).length, maybeMine: Object.values(files).filter(file => file.maybeMine).length, get undone() { return Object.values(files).filter(file => file.undone).length; } },
    get outcome() { return { state: 'done', files: { count: Object.keys(files).length }, commits: host.commits.filter(commit => Object.keys(commit.files).some(path => path in files)).map(({ sha, message }) => ({ sha, subject: message })) }; },
  }));
  const context = {
    ...cards, ...changesView, ...choices, ...rules, ...states, ...format, node, button, $, document, URLSearchParams, queueMicrotask, svgIcon: () => node('svg'), window: { quorumNativeClassic: true },
    room: { id: 'r', workspace: '/w', history, tasks: [], messages: [], run: null, ...room }, studioPage: false, sending: false, switched: 0, commandKey: '⌘', touchScreen: { matches: false }, studioTab: 'history', gitInfo: null, gitRevision: 0,
    selectedRunId: history.at(-1)?.id || '', uncommittedShown: false, readingChanges: '', changesOpener: null, readGitInfo, guard: pressGuard(), api: host.reply, route: (id = 'r') => '/api/rooms/' + id,
    byId: (list, id) => list.find(item => item.id === id), running: () => false, takeRoom() {}, openInCode() {}, setInspectorOpen() {}, reviewCount: () => '', runCards: { focus() {}, render() {} }, setStudioTab(tab) { context.studioTab = tab; },
    openModal(dialog) { dialog.open = true; dialog.focus(); }, showAppToast: toast => toasts.push(toast.title), hideAppToast() {}, projectMcpUi: { refresh() {} }, projectCliUi: { refresh() {} }, codeUi: { refreshGitWorkflow() {} },
    diffReviewUi: { getComments: (_, path) => comments.filter(item => !path || item.path === path), addComment: (_, comment) => comments.push({ id: String(comments.length), ...comment }), removeComment() {} },
    ...extra,
  };
  // hidden이면 패널이 닫혀 있거나 다른 탭이 앞에 있습니다.
  let hidden = false;
  context.renderHistory = () => {
    const run = context.changesRun();
    context.readingChanges = hidden ? '' : run?.id || 'all';
    context.changesUi.render(context.changesModel(run));
  };
  context.render = context.renderHistory;
  runInNewContext(part('// 결과의 목록은 50개에서 끊깁니다. 실행 기록의', '// 까닭을 알 수 없는 실패에서는') + part('const stampsOf =', '// 답변에 붙는 한 줄입니다') + part('// 이 실행이 바꾸기 전 내용이 남아 있지 않으면', '// 스크롤 영역 아래에 내용이 더 있으면') + part('async function actOnSavedCopy(', 'function syncRequestToggle(')
    + part('function showUncommitted(path, run) {', 'function renderStudioRunDetail()') + part('async function fetchGitInfo(id) {', '// 목록을 읽었지만 세션이') + '\nObject.assign(globalThis, { changesUi, changesRun, commitAll });', context);
  const picker = () => document.querySelector('dialog.file-picker');
  const view = {
    context, host, toasts, picker, outside, heard,
    async hide(on = true) { hidden = on; context.renderHistory(); if (!on) context.changesUi.look(); await settled(); },
    async show(all = false) { context.uncommittedShown = all; await context.fetchGitInfo('r'); await settled(); },
    text: () => $('changes-diffs').textContent,
    head: path => $('changes-diffs').querySelectorAll('.file-diff').find(item => item.dataset.path === path),
    // 화면이 커밋할 수 있다고 말하는 파일의 수입니다. 모두 그대로 커밋할 수 있으면 제목 아래의 파일 수가 그 수입니다.
    ready() {
      if (!$('changes-actions').querySelectorAll('button').some(item => item.textContent === choices.commitOpener)) return 0;
      const line = $('changes-line').hidden ? $('changes-total').textContent.match(/\d+/u) : $('changes-line').textContent.match(/(\d+)개 커밋 가능/u) || [0, 0];
      return Number(line.at(-1));
    },
    // 커밋 창을 여는 길입니다: 변경 보기의 버튼, 브랜치 메뉴와 코드 탭의 버튼
    async commit(from = 'view') {
      await (from === 'view' ? context.openCommit(context.changesRun(), $('changes-actions').querySelectorAll('button').at(-1)) : context.commitAll());
      return view.ticks();
    },
    ticks: () => Object.fromEntries(picker().querySelectorAll('.pick-row').map(row => [row.querySelector('.pick-box').value, row.querySelector('.pick-box').checked])),
    note: path => picker().querySelectorAll('.pick-row').find(row => row.querySelector('.pick-box').value === path).textContent,
    async send(message = '고침') { const field = picker().querySelector('[name="message"]'); if (message) field.value = message; await picker().querySelector('form').dispatch('submit'); await settled(); },
    async close() { await picker().close(); await settled(); },
    // 마지막 커밋에 담긴 줄 가운데 화면이 보이지 않은 것입니다. 이름만 바꾼 파일의 내용은 이미 커밋돼 있던 것입니다.
    unseen(shown) { return Object.values(host.commits[0].files).filter(text => !host.commits[0].had.includes(text)).flatMap(text => (text || '').split('\n')).filter(row => row && !shown.includes(row)); },
  };
  return view;
}
const lines = (...rows) => rows.join('\n') + '\n';
const priced = () => {
  const [head, after] = [{ 'src/price.js': lines('합계'), 'src/price.test.js': lines('시험') }, { 'src/price.js': lines('합계', '할인'), 'src/price.test.js': lines('시험', '할인 시험') }];
  return hostWith({ head: { ...head, 'src/settle.js': lines('정산') }, disk: { ...after, 'src/settle.js': lines('정산') }, runs: { a: Object.fromEntries(Object.keys(head).map(path => [path, { before: head[path], after: after[path] }])) } });
};
const later = /화면에서 본 뒤에 다시 바뀌었습니다\./u;

// 커밋은 사용자가 읽은 것만 담거나, 읽지 못한 것을 이름을 대고 알려야 합니다. 화면이 보인 적 없는 줄이 커밋에 들어가던 세 길입니다.
test('의견을 쓰는 동안 바뀐 파일은 창을 몇 번 열어도 골라 두지 않고, 새 내용을 본 뒤에 골라 둔다', async t => {
  const view = open(t, priced());
  await view.show(true);
  assert.deepEqual(await view.commit(), { 'src/price.js': true, 'src/price.test.js': true });
  await view.close();
  await view.head('src/price.js').querySelector('.diff-comment-trigger').click();
  view.head('src/price.js').querySelector('.diff-comment-input').value = '여기는 왜';
  view.host.disk['src/price.js'] += '못 본 줄\n';
  await view.show(true);
  for (const from of ['view', 'menu', 'view']) {
    assert.deepEqual(await view.commit(from), { 'src/price.js': false, 'src/price.test.js': true }, from);
    assert.match(view.note('src/price.js'), later);
    await view.close();
  }
  assert.doesNotMatch(view.text(), /못 본 줄/u);
  assert.match(view.head('src/price.js').textContent, /확인 필요.*의견을 쓰는 동안 파일이 바뀌었습니다\. 아래는 바뀌기 전 내용입니다\./u, '화면도 지난 내용이라고 말한다');
  await view.commit();
  const shown = view.text();
  await view.send();
  assert.deepEqual([Object.keys(view.host.commits[0].files), view.unseen(shown)], [['src/price.test.js'], []]);
  await view.head('src/price.js').querySelectorAll('button').find(item => item.textContent === '취소').click();
  await settled();
  assert.match(view.text(), /못 본 줄/u);
  assert.deepEqual(await view.commit(), { 'src/price.js': true });
  const now = view.text();
  await view.send();
  assert.deepEqual(view.unseen(now), []);
});

test('파일을 다시 읽지 못해 지난 내용이 보이는 동안에는 그 파일을 골라 두지 않는다', async t => {
  const view = open(t, priced());
  await view.show(true);
  view.host.down.add('diff');
  view.host.disk['src/price.js'] += '못 본 줄\n';
  await view.show(true);
  for (const from of ['view', 'menu', 'view']) {
    assert.deepEqual(await view.commit(from), { 'src/price.js': false, 'src/price.test.js': true }, from);
    assert.match(view.note('src/price.js'), later);
    await view.close();
  }
  assert.match(view.head('src/price.js').textContent, /확인 필요/u);
  assert.equal(view.ready(), 1, '화면의 수도 같다');
  view.host.down.clear();
  await view.head('src/price.js').querySelector('.file-diff-notice button').click();
  await settled();
  assert.match(view.text(), /못 본 줄/u);
  assert.deepEqual(await view.commit('menu'), { 'src/price.js': true, 'src/price.test.js': true });
  const shown = view.text();
  await view.send();
  assert.deepEqual(view.unseen(shown), []);
});

test('화면을 연 채 바뀐 파일은 브랜치 메뉴와 코드 탭에서 커밋해도 골라 두지 않는다', async t => {
  for (const all of [true, false]) {
    const view = open(t, priced());
    await view.show(all);
    view.host.disk['src/price.js'] += '못 본 줄\n';
    assert.deepEqual(await view.commit('menu'), { 'src/price.js': false, 'src/price.test.js': true }, '화면은 아직 바뀐 것을 모른다');
    assert.match(view.note('src/price.js'), all ? later : /다시 바뀌었습니다/u);
    const shown = view.text();
    await view.send();
    assert.deepEqual([Object.keys(view.host.commits[0].files), view.unseen(shown)], [['src/price.test.js'], []]);
  }
});

// 패널을 닫아 둔 동안 다시 읽은 내용을 본 것으로 적어, 어느 화면에도 없던 줄이 골라진 채 커밋에 들어갔습니다.
test('화면이 가려진 동안 다시 읽은 내용은 본 것이 아니고, 화면이 돌아온 뒤에 보인 것만 본 것이다', async t => {
  const view = open(t, priced());
  await view.show(true);
  await view.hide();
  view.host.disk['src/price.js'] += '못 본 줄\n';
  await view.show(true);
  assert.match(view.text(), /못 본 줄/u, '다시 읽기는 했다');
  for (const from of ['menu', 'view']) {
    assert.deepEqual(await view.commit(from), { 'src/price.js': false, 'src/price.test.js': true }, from);
    assert.match(view.note('src/price.js'), later);
    await view.close();
  }
  await view.hide(false);
  assert.deepEqual(await view.commit(), { 'src/price.js': true, 'src/price.test.js': true }, '돌아온 화면에 보인다');
  assert.equal(view.ready(), 2);
});

test('다른 창이 덮고 있는 동안 다시 읽은 내용도, 그 창을 닫은 뒤에 본 것이 된다', async t => {
  const view = open(t, priced());
  await view.show(true);
  const cover = node('dialog');
  document.body.append(cover);
  cover.setAttribute('open', '');
  view.host.disk['src/price.js'] += '못 본 줄\n';
  await view.show(true);
  assert.equal(view.ready(), 1);
  cover.removeAttribute('open');
  view.heard.close();
  await settled();
  assert.equal(view.ready(), 2);
});

test('보이는 자리 밖에서 다시 바뀐 파일은 화면과 커밋 창이 함께 확인할 파일로 센다', async t => {
  const view = open(t, priced());
  await view.show(true);
  view.outside.add('src/price.test.js');
  view.host.disk['src/price.test.js'] += '못 본 줄\n';
  await view.show(true);
  assert.equal(view.ready(), 1);
  assert.match(view.head('src/price.test.js').textContent, /확인 필요/u);
  assert.deepEqual(await view.commit(), { 'src/price.js': true, 'src/price.test.js': false });
  assert.match(view.note('src/price.test.js'), later);
});

// 이름만 바꾼 파일로 보았는데 짝이 없어지면 통째로 새 파일입니다. 창은 아무 말 없이 골라 두었습니다.
test('이름을 바꾼 짝이 달라진 파일은 다시 바뀐 파일처럼 다룬다', async t => {
  const view = open(t, mixed());
  await view.show(true);
  assert.equal((await view.commit())['docs/new.md'], true);
  await view.close();
  delete view.host.renames['docs/new.md'];
  assert.equal((await view.commit())['docs/new.md'], false);
  assert.match(view.note('docs/new.md'), later);
  await view.close();
  await view.show(true);
  assert.equal((await view.commit())['docs/new.md'], true, '새 파일이라고 보인 뒤에는 다시 고른다');
});

// 실행 전부터 내가 고치던 파일은 되돌린 뒤에도 커밋하지 않은 변경으로 남습니다.
test('앱이 되돌렸다가 되돌리기를 취소한 파일은 다시 바뀐 파일이 아니다', async t => {
  const host = priced();
  host.head['src/price.js'] = lines('처음 합계');
  const view = open(t, host);
  const { context } = view;
  const [run] = context.room.history;
  await view.show();
  view.outside.add('src/price.js');
  for (const redo of [false, true]) {
    await context.restoreRunFiles(run, ['src/price.js'], { redo });
    await settled();
  }
  assert.equal(view.ready(), 2);
  assert.deepEqual(await view.commit(), { 'src/price.js': true, 'src/price.test.js': true });
});

test('실행의 화면에서도 다시 바뀐 파일이 실행의 결과 그대로이면 보인 뒤에 다시 고른다', async t => {
  const view = open(t, priced());
  await view.show();
  view.outside.add('src/price.js');
  view.host.writes['src/price.js'] = 1;
  await view.show();
  assert.equal(view.ready(), 1, '다시 저장한 파일을 아직 보지 못했다');
  view.outside.clear();
  view.context.changesUi.look();
  await settled();
  assert.equal(view.ready(), 2);
});

test('이름만 바꾼 파일이 실행 뒤에 바뀌었으면 실행의 화면을 보았어도 확인할 파일로 남는다', async t => {
  const view = open(t, mixed());
  view.host.disk['docs/new.md'] += '뒤에 쓴 줄\n';
  await view.show();
  assert.equal((await view.commit('menu'))['docs/new.md'], false);
  assert.match(view.note('docs/new.md'), /다시 바뀌었습니다/u);
});

// 실행의 파일을 커밋하고 나면, 같은 창이 이 세션과 상관없는 파일을 말없이 모두 골라 두었습니다.
test('이 세션의 실행이 바꾼 파일이 남아 있지 않으면 다른 파일은 까닭을 적고 골라 두지 않는다', async t => {
  const host = hostWith({ head: { 'src/a.js': '1\n' }, disk: { 'src/a.js': '2\n', 'memo.md': '메모\n', 'todo.md': '할 일\n' }, runs: { a: { 'src/a.js': { before: '1\n', after: '2\n' } } } });
  const view = open(t, host);
  await view.show();
  assert.deepEqual(await view.commit('menu'), { 'src/a.js': true, 'memo.md': false, 'todo.md': false });
  await view.send();
  await view.show(true);
  assert.equal(document.getElementById('changes-line').textContent, '2개 중 2개 확인 필요');
  for (const from of ['menu', 'view']) {
    assert.deepEqual(await view.commit(from), { 'memo.md': false, 'todo.md': false }, from);
    assert.match(view.note('memo.md'), /이 세션의 실행이 바꾼 파일이 아닙니다\./u);
    await view.close();
  }
  await view.commit('menu');
  await view.picker().querySelectorAll('button').find(item => item.textContent === '모두 선택').click();
  assert.deepEqual(view.ticks(), { 'memo.md': true, 'todo.md': true }, '한 번에 고를 수 있다');
  const fresh = open(t, hostWith({ head: {}, disk: { 'memo.md': '메모\n' } }));
  assert.deepEqual(await fresh.commit('menu'), { 'memo.md': true }, '실행한 적이 없는 세션에는 견줄 기록이 없다');
});

// 실행의 화면은 실행 전부터 있던 변경을 보이지 못하는데, 브랜치 메뉴와 코드 탭의 창은 그 변경을 말없이 담았습니다.
test('실행 전부터 있던 변경은 어느 창에서나 말하고, 합친 내용을 본 파일이면 브랜치 메뉴의 창은 되풀이하지 않는다', async t => {
  const host = hostWith({ head: { 'src/a.js': '1\n', 'src/b.js': '1\n' }, disk: { 'src/a.js': '1\n내가 쓴 줄\n2\n', 'src/b.js': '2\n' }, runs: { a: { 'src/a.js': { before: '1\n내가 쓴 줄\n', after: '1\n내가 쓴 줄\n2\n' }, 'src/b.js': { before: '1\n', after: '2\n' } } } });
  const view = open(t, host);
  const [run] = view.context.room.history;
  run.changes.earlier = ['src/a.js'];
  const told = async from => {
    await view.commit(from);
    const notes = ['src/a.js', 'src/b.js'].map(path => /전부터 있던 변경도 함께 커밋됩니다\./u.exec(view.note(path))?.input.match(/(?:이|마지막) 실행 전부터/u)[0] || '');
    await view.close();
    return notes;
  };
  await view.show();
  assert.deepEqual([await told('view'), await told('menu')], [['이 실행 전부터', ''], ['마지막 실행 전부터', '']]);
  await view.show(true);
  assert.match(view.text(), /내가 쓴 줄/u);
  assert.deepEqual(await told('menu'), ['', '']);
  await view.show();
  assert.deepEqual([await told('view'), await told('menu')], [['이 실행 전부터', ''], ['', '']], '한 번 본 것은 실행의 화면으로 돌아와도 본 것이다');
  host.disk['src/a.js'] = '1\n내가 다시 쓴 줄\n2\n';
  await view.show();
  assert.deepEqual(await told('menu'), ['마지막 실행 전부터', ''], '다시 바뀌었으면 아직 보지 못했다');
  // 이름을 알려 주지 않는 호스트에서는 어느 파일인지 모른다고 한다.
  delete run.changes.earlier;
  run.changes.preexisting = 1;
  await view.commit('menu');
  assert.match(view.picker().textContent, /마지막 실행 전부터 커밋하지 않은 변경이 있었습니다/u);
});

// 확인이 필요한 까닭이 있으면 실행 전부터 있던 변경은 적지 않았습니다.
test('확인이 필요한 파일에도 실행 전부터 있던 변경이 있으면 함께 적는다', async t => {
  const host = priced();
  host.runs.a['src/price.js'].maybeMine = true;
  const view = open(t, host);
  view.context.room.history[0].changes.earlier = ['src/price.js'];
  await view.show();
  await view.commit();
  assert.match(view.note('src/price.js'), /내가 바꿨을 수 있습니다\. 이 실행 전부터 있던 변경도 함께 커밋됩니다\./u);
});

// 화면에서 본 뒤에 chmod를 해도 아무 말 없이 커밋됐습니다.
test('내용과 함께 실행 권한도 바뀐 파일은 화면과 커밋 창이 그렇다고 적고, 본 뒤에 바뀌었으면 골라 두지 않는다', async t => {
  const view = open(t, priced());
  await view.show(true);
  view.host.modes['src/price.js'] = true;
  assert.equal((await view.commit('menu'))['src/price.js'], false);
  assert.match(view.note('src/price.js'), later);
  assert.match(view.note('src/price.js'), /변경 · 실행 권한 바뀜/u);
  assert.doesNotMatch(view.note('src/price.test.js'), /권한/u);
  await view.close();
  await view.show(true);
  assert.match(view.head('src/price.js').querySelector('.file-diff-facts').textContent, /실행 권한 바뀜/u);
  assert.doesNotMatch(view.head('src/price.test.js').querySelector('.file-diff-facts').textContent, /권한/u);
  assert.equal((await view.commit('menu'))['src/price.js'], true, '화면이 말한 뒤에는 본 것이다');
});

// 되돌리기 기록을 읽을 수 없으면 저장한 시각만 보아, 지웠거나 이미 커밋한 뒤 다시 고친 파일을 실행의 결과로 골라 두었습니다.
test('기록 없이도 실행이 남긴 것과 달라진 파일은 골라 두지 않는다', async t => {
  const host = hostWith({
    head: { 'src/gone.js': '1\n', 'src/back.js': '1\n', 'src/made.js': '1\n', 'src/same.js': '1\n', 'src/new.js': undefined }, disk: { 'src/back.js': '2\n', 'src/made.js': '3\n', 'src/same.js': '2\n', 'src/new.js': '1\n' },
    runs: { a: { 'src/gone.js': { before: '1\n', after: '2\n' }, 'src/back.js': { before: '1\n' }, 'src/made.js': { after: '1\n' }, 'src/same.js': { before: '1\n', after: '2\n' }, 'src/new.js': { after: '1\n' } } },
  });
  const view = open(t, host, { studioPage: true });
  await view.show(true);
  const { reply } = host;
  let staged = false;
  view.context.api = async (url, body) => {
    const answer = await reply(url, body);
    if (staged) for (const file of answer.files || []) file.after = { ' M': 'M ', '??': 'A ', ' D': 'D ' }[file.after];
    return answer;
  };
  for (staged of [false, true]) {
    assert.deepEqual(await view.commit('menu'), { 'src/gone.js': false, 'src/back.js': false, 'src/made.js': false, 'src/same.js': true, 'src/new.js': true }, String(staged));
    assert.match(view.note('src/gone.js'), /실행이 끝난 뒤 다시 바뀌었습니다/u);
    await view.close();
  }
});

// 호스트가 오래된 실행의 기록을 버린 뒤에도, 전에 읽어 둔 기록으로 '실행의 결과 그대로'라고 하고 골라 두었습니다.
test('되돌리기 기록이 없어진 실행은 전에 읽은 기록으로 말하지 않고, 시각과 상태로 짐작한다', async t => {
  const view = open(t, priced());
  const [run] = view.context.room.history;
  run.endedAt = '2026-12-20T01:00:00Z';
  // 기록만 읽고 아직 보지 않은 파일입니다.
  view.outside.add('src/price.js');
  await view.show();
  assert.deepEqual(await view.commit(), { 'src/price.js': true, 'src/price.test.js': true });
  await view.close();
  delete run.undo;
  view.host.disk['src/price.js'] += '실행 뒤에 직접 고친 줄\n';
  view.host.times['src/price.js'] = Date.parse(run.endedAt) + 60_000;
  await view.show();
  assert.equal((await view.commit())['src/price.js'], false);
  assert.match(view.note('src/price.js'), /이 실행이 끝난 뒤 다시 바뀌었습니다/u);
  await view.close();
  // 브랜치 메뉴의 창은 마지막으로 바꾼 실행을 찾아 같은 말을 합니다.
  view.context.room.history.push({ id: 'z', status: 'done', endedAt: run.endedAt, taskIds: [] });
  await view.commit('menu');
  assert.match(view.note('src/price.js'), /마지막 실행이 끝난 뒤 다시 바뀌었습니다/u);
});

// 브랜치 메뉴에서 연 창이 어느 실행인지 모르는 채 '이 실행이 끝난 뒤'라고 했습니다.
test('실행에서 열지 않은 창과 커밋 안 한 파일은 이 실행이 아니라 마지막 실행이라고 한다', async t => {
  const view = open(t, priced());
  view.host.disk['src/price.js'] += '실행 뒤에 직접 고친 줄\n';
  await view.show();
  await view.commit();
  assert.match(view.note('src/price.js'), /이 실행이 끝난 뒤 다시 바뀌었습니다/u);
  await view.close();
  await view.commit('menu');
  assert.match(view.note('src/price.js'), /마지막 실행이 끝난 뒤 다시 바뀌었습니다/u);
  assert.doesNotMatch(view.picker().textContent, /이 실행/u);
  await view.close();
  view.outside.add('src/price.js');
  await view.show(true);
  const told = view.head('src/price.js').querySelectorAll('.file-label').map(label => label.title).join();
  assert.match(told, /마지막 실행이 끝난 뒤 다시 바뀌었습니다/u);
  assert.doesNotMatch(told, /이 실행/u);
});

// 새 파일에 실행 권한이 있어도 '새 파일'이라고만 적혀 있었습니다.
test('실행할 수 있는 새 파일은 화면과 커밋 창이 그렇다고 적는다', async t => {
  const host = hostWith({ head: {}, disk: { 'bin/run.sh': 'echo\n', 'src/new.js': '1\n' }, runs: { a: { 'bin/run.sh': { after: 'echo\n' }, 'src/new.js': { after: '1\n' } } } });
  const { reply } = host;
  host.programs.add('bin/run.sh');
  // 실행의 화면은 읽은 내용에서, 커밋 안 한 파일은 상태의 줄에서 압니다.
  const view = open(t, host, { api: async (url, body) => ({ ...await reply(url, body), ...(url.includes('runId=') && url.includes('run.sh') && { program: true }) }) });
  const facts = path => view.head(path).querySelector('.file-diff-facts').textContent;
  for (const all of [false, true]) {
    await view.show(all);
    assert.match(facts('bin/run.sh'), /새 파일실행 파일/u, String(all));
    assert.doesNotMatch(facts('src/new.js'), /실행 파일/u);
  }
  await view.commit();
  assert.match(view.note('bin/run.sh'), /새 파일 · 실행 파일/u);
  assert.doesNotMatch(view.note('src/new.js'), /실행 파일/u);
});

// 창을 연 Enter에 이어진 Enter가, 골라 둔 첫 줄을 지우고 빈 줄로 바꿨습니다.
test('커밋 창은 추천한 첫 줄의 끝에 커서를 두고 아무것도 고르지 않으며, 취소는 창이 쉬는 동안에도 받는다', async t => {
  const view = open(t, priced());
  await view.show();
  await view.commit();
  const field = view.picker().querySelector('[name="message"]');
  const [subject] = field.value.split('\n');
  assert.ok(subject.length > 0);
  assert.deepEqual(field.selection, [subject.length, subject.length]);
  const cancel = view.picker().querySelectorAll('button').find(item => item.textContent === '취소');
  assert.equal(cancel.dataset.press, 'leave');
});

// 창은 main이라고 적고 다른 브랜치에 커밋했습니다.
test('창을 연 뒤에 브랜치가 바뀌면 커밋하지 않고 새 브랜치를 말한 뒤, 다시 눌러야 그 브랜치에 커밋한다', async t => {
  let now = 1000;
  t.mock.method(performance, 'now', () => now);
  const view = open(t, priced());
  await view.show();
  await view.commit();
  view.host.branch = 'feature';
  now += 5000;
  await view.send();
  assert.equal(view.host.commits.length, 0);
  const press = () => !view.context.guard.ignore({ type: 'click', target: view.picker().querySelector('.primary'), isTrusted: true, detail: 1, clientX: 50, clientY: 50, timeStamp: now });
  assert.equal(press(), false, '두 번 누르기의 둘째 누름은 새 브랜치에 커밋하지 않는다');
  now += 500;
  assert.equal(press(), true);
  assert.equal(view.picker().querySelector('.pick-failure').textContent, '커밋하지 못했습니다창을 연 뒤에 브랜치가 바뀌었습니다. 전에는 main, 지금은 feature입니다. 지금 브랜치에 커밋하려면 다시 누르세요.');
  assert.equal(view.picker().querySelector('.primary').textContent, 'feature에 파일 2개 커밋', '누를 버튼도 브랜치를 댄다');
  assert.deepEqual([view.picker().querySelector('.pick-lead').textContent, view.picker().querySelector('.pick-branch').textContent], ['고른 파일만 feature 브랜치에 커밋합니다.', 'feature']);
  assert.deepEqual(view.ticks(), { 'src/price.js': true, 'src/price.test.js': true }, '고른 것은 그대로다');
  await view.send('');
  assert.deepEqual(view.host.asked.filter(([action, body]) => action === 'git-commit' && body).map(([, body]) => body.branch), ['main', 'feature']);
  assert.equal(view.host.commits.length, 1);
});

// 창은 'HEAD 브랜치에 커밋합니다'라고 적고 누르게 한 뒤에야 거절했습니다.
test('선택한 브랜치가 없으면 창의 첫 줄이 그렇다고 하고 버튼을 꺼 두며, 창을 연 뒤에 없어져도 같다', async t => {
  const none = '선택한 브랜치가 없어 커밋할 수 없습니다. 브랜치를 만들거나 선택한 뒤 다시 여세요.';
  const view = open(t, priced());
  const said = () => [view.picker().querySelector('.pick-lead').textContent, view.picker().querySelector('.primary').disabled];
  view.host.branch = 'HEAD';
  await view.show();
  await view.commit();
  assert.deepEqual([said(), view.picker().querySelector('.pick-progress').textContent], [[none, true], ''], '까닭은 한 번만 말한다');
  await view.close();
  view.host.branch = 'main';
  await view.commit();
  assert.deepEqual(said(), ['고른 파일만 main 브랜치에 커밋합니다.', false]);
  view.host.branch = 'HEAD';
  await view.send();
  assert.deepEqual([said(), view.host.commits.length], [[none, true], 0]);
  assert.equal(view.picker().querySelector('.pick-failure').textContent, '커밋하지 못했습니다창을 연 뒤에 브랜치 선택이 풀렸습니다.');
  assert.equal(view.picker().querySelector('.primary').textContent, '파일 2개 커밋', "'HEAD에 커밋'이라고 하지 않는다");
});

// '다시 바뀜'이라고 하면서 줄 수는 창을 열 때의 것이었습니다.
test('커밋이 거절되면 창의 줄마다 줄 수와 바뀐 것을 다시 읽은 상태로 고쳐 적는다', async t => {
  const view = open(t, priced());
  view.host.counts = { 'src/price.js': [1, 1], 'src/price.test.js': [3, 0] };
  await view.show();
  await view.commit();
  const told = path => view.picker().querySelectorAll('.pick-row').find(row => row.querySelector('.pick-box').value === path).querySelector('.pick-line').textContent;
  assert.match(told('src/price.js'), /변경\+1−1$/u);
  view.host.disk['src/price.js'] += '뒤에 고친 줄\n';
  view.host.modes['src/price.js'] = true;
  view.host.counts['src/price.js'] = [2, 2];
  view.host.disk['src/price.test.js'] = view.host.head['src/price.test.js'];
  await view.send();
  assert.equal(view.host.commits.length, 0);
  assert.match(told('src/price.js'), /변경 · 실행 권한 바뀜다시 바뀜\+2−2$/u);
  assert.match(told('src/price.test.js'), /price\.test\.js변경이 없어짐$/u, '없어진 변경에는 줄 수도 없다');
});

test('브랜치를 견주지 않는 예전 호스트에는 브랜치를 보내지 않는다', async t => {
  const host = priced();
  const { reply } = host;
  const sent = [];
  host.reply = async (url, body) => {
    if (url.endsWith('/git-commit')) sent.push(Object.keys(body));
    const { checksBranch, ...answer } = await reply(url, body && { branch: 'main', ...body });
    return answer;
  };
  const view = open(t, host);
  await view.show();
  await view.commit();
  await view.send();
  assert.deepEqual([sent, host.commits.length], [[['message', 'files', 'stamps']], 1]);
});

// 화면을 연 적이 없으면 무엇을 보았는지 모릅니다. 창이 파일의 이름을 모두 대므로 그대로 골라 둡니다.
test('변경 보기를 연 적이 없으면 이 실행이 바꾼 파일을 골라 둔다', async t => {
  const view = open(t, priced());
  view.context.gitInfo = view.host.status();
  assert.deepEqual(await view.commit('menu'), { 'src/price.js': true, 'src/price.test.js': true });
});

const mixed = () => hostWith({
  head: { 'src/a.js': '1\n', 'src/gone.js': '1\n', 'docs/old.md': '글\n', 'memo.md': '1\n', '.env': '1\n' },
  disk: { 'src/a.js': '2\n', 'docs/new.md': '글\n', 'memo.md': '2\n', '.env': '2\n' }, renames: { 'docs/new.md': 'docs/old.md' },
  runs: { a: { 'src/a.js': { before: '1\n', after: '2\n' }, 'src/gone.js': { before: '1\n', maybeMine: true }, 'docs/new.md': { after: '글\n' }, 'docs/old.md': { before: '글\n', maybeMine: true } } },
});
// 같은 파일이 실행의 화면에서는 빠져 있고, 다른 데서 연 창에서는 골라져 있었습니다. 수도 14, 15, 11로 달랐습니다.
test('실행의 화면, 커밋 안 한 파일, 코드 탭과 브랜치 메뉴가 같은 파일을 골라 두고 같은 수를 말한다', async t => {
  const view = open(t, mixed());
  await view.show();
  const same = { 'src/gone.js': false, 'src/a.js': true, 'docs/new.md': true, '.env': false, 'memo.md': false };
  const sorted = ticks => Object.entries(ticks).sort();
  assert.equal(view.ready(), 2);
  assert.deepEqual(sorted(await view.commit()), sorted(same), '실행의 화면');
  await view.close();
  await view.show(true);
  assert.equal(view.ready(), 2);
  assert.deepEqual(['title', 'total'].map(name => document.getElementById('changes-' + name).textContent), ['커밋 안 한 파일', '파일 5개'], '이름을 바꾼 파일은 하나로 센다');
  assert.equal(document.getElementById('changes-line').textContent, '5개 중 2개 커밋 가능 · 2개 확인 필요 · 1개 비밀 파일');
  assert.deepEqual(sorted(await view.commit()), sorted(same), '커밋 안 한 파일');
  assert.equal(view.picker().querySelectorAll('.pick-title')[0].textContent, '확인이 필요한 파일 2개');
  await view.close();
  assert.deepEqual(sorted(await view.commit('menu')), sorted(same), '브랜치 메뉴와 코드 탭');
  assert.match(view.note('memo.md'), /이 세션의 실행이 바꾼 파일이 아닙니다\./u);
  assert.match(view.note('src/gone.js'), /에이전트가 바꿨다는 기록이 없습니다/u);
  assert.doesNotMatch(view.note('.env'), /글자 파일이 아니라/u, '고를 수 없는 파일에는 무엇을 보지 못했는지 적지 않는다');
  const told = view.context.openChanges(view.host.status());
  assert.deepEqual([told.total, told.line], [5, '5개 중 2개 커밋 가능 · 2개 확인 필요 · 1개 비밀 파일'], '두 곳에 적는 말');
  assert.equal(app.match(/onCommit: commitAll,\n  countChanges: openChanges,/gu).length, 2, '코드 탭과 브랜치 메뉴가 같은 창과 같은 수를 쓴다');
  await view.send();
  assert.deepEqual(Object.keys(view.host.commits[0].files).sort(), ['docs/new.md', 'docs/old.md', 'src/a.js'], '이름을 바꾼 파일은 두 이름을 함께 커밋한다');
});

test('고칠 파일의 수에서 확인 필요를 누르면 그 파일로 가고, 머리줄과 목록에도 그렇게 적혀 있다', async t => {
  const view = open(t, mixed());
  await view.show(true);
  const labels = id => document.getElementById(id).querySelectorAll('.is-check').map(item => item.textContent);
  assert.deepEqual(labels('changes-diffs'), ['확인 필요', '확인 필요']);
  assert.ok(labels('changes-files').includes('확인 필요'));
  const jump = document.getElementById('changes-line').querySelectorAll('button').find(item => item.textContent.includes('확인 필요'));
  await jump.click();
  assert.equal(document.activeElement.closest('.file-diff').dataset.path, 'memo.md');
  await jump.click();
  assert.equal(document.activeElement.closest('.file-diff').dataset.path, 'src/gone.js', '다시 누르면 다음 파일로 간다');
});

// 창을 연 뒤에 둘이 바뀌었는데 골라 둔 하나만 말했습니다. 다른 하나는 말없이 새 내용으로 커밋됐습니다.
test('커밋이 거절되면 창에 적힌 파일을 모두 견주어 바뀐 것마다 적고, 바뀐 내용을 보고 와도 쓴 메시지가 남는다', async t => {
  const host = mixed();
  const view = open(t, host);
  await view.show();
  await view.commit();
  view.picker().querySelector('[name="message"]').value = '손으로 쓴 메시지';
  host.disk['src/a.js'] += '뒤에 고친 줄\n';
  host.disk['memo.md'] += '뒤에 쓴 메모\n';
  await view.send('');
  assert.equal(host.commits.length, 0);
  assert.deepEqual(view.picker().querySelectorAll('.pick-row').filter(row => row.textContent.includes('다시 바뀜')).map(row => row.querySelector('.pick-box').value).sort(), ['memo.md', 'src/a.js']);
  assert.equal(view.ticks()['src/a.js'], false);
  const alert = view.picker().querySelector('.pick-failure');
  assert.equal(alert.textContent, '커밋하지 못했습니다창을 연 뒤에 파일 2개가 다시 바뀌어 선택에서 뺐습니다.바뀐 내용 보기', '같은 말을 두 번 하지 않는다');
  await alert.querySelector('button').click();
  await settled();
  assert.equal(view.picker(), null);
  assert.equal(view.context.uncommittedShown, true, '지금 내용을 보이는 화면으로 간다');
  assert.deepEqual(document.getElementById('changes-scopes').querySelectorAll('button').map(item => item.textContent), ['이 실행 3', '커밋 안 한 파일 5'], '보던 실행으로 돌아갈 수 있다');
  await view.commit();
  host.disk['src/a.js'] += '또 고친 줄\n';
  await view.send('');
  await view.picker().querySelector('.pick-failure button').click();
  await settled();
  assert.equal(document.getElementById('changes-scopes').querySelectorAll('button').length, 2, '커밋 안 한 파일에서 연 창도 그렇다');
  assert.match(view.text(), /뒤에 고친 줄/u);
  const ticks = await view.commit();
  assert.equal(view.picker().querySelector('[name="message"]').value, '손으로 쓴 메시지');
  assert.equal(ticks['src/a.js'], true, '새 내용을 보았다');
  const shown = view.text();
  await view.send('');
  assert.deepEqual([host.commits[0].message, view.unseen(shown)], ['손으로 쓴 메시지', []]);
  await view.commit().catch(() => {});
  assert.notEqual(view.picker()?.querySelector('[name="message"]').value, '손으로 쓴 메시지', '커밋한 뒤에는 되풀이하지 않는다');
});

// 터미널에서 git checkout으로 버린 일을 '커밋함'이라고 했습니다.
test('커밋한 적이 없는데 변경이 사라졌으면 커밋했다고 하지 않고, 되돌릴 것도 없다고 한다', async t => {
  const view = open(t, priced());
  await view.show();
  view.host.disk = { ...view.host.head };
  await view.show();
  const told = () => ['changes-state', 'changes-line'].map(id => document.getElementById(id).textContent);
  assert.deepEqual(told(), ['커밋할 변경 없음', '이 실행이 바꾼 내용이 지금 파일에 없습니다. 파일이 이미 실행 전 내용입니다.']);
  assert.equal(document.getElementById('changes-state').querySelector('svg'), null, '끝났다는 표시도 하지 않는다');
  assert.equal(document.getElementById('changes-actions').children.length, 0);
  assert.doesNotMatch(view.text(), /지금 파일에 없습니다/u, '파일마다 같은 말을 되풀이하지 않는다');
  // 하나만 버렸으면 남은 하나를 커밋할 수 있다고 합니다.
  view.host.disk['src/price.js'] = lines('합계', '할인');
  await view.show();
  assert.equal(document.getElementById('changes-line').textContent, '2개 중 1개 커밋 가능 · 1개 실행 결과와 다름');
  assert.deepEqual(['src/price.js', 'src/price.test.js'].map(path => /지금 파일에 없습니다/u.test(view.head(path).textContent)), [false, true], '어느 파일인지 적는다');
});

test('커밋이 여럿이면 모두 적고, 남은 파일의 메시지는 앞 커밋의 것으로 시작하지 않는다', async t => {
  const host = priced();
  const view = open(t, host);
  const run = view.context.room.history[0];
  await view.show();
  await view.commit();
  view.picker().querySelectorAll('.pick-box').find(box => box.value === 'src/price.test.js').checked = false;
  await view.send('');
  assert.deepEqual([host.commits[0].message, Object.keys(host.commits[0].files)], ['a 요청', ['src/price.js']]);
  assert.equal(document.getElementById('changes-line').textContent, '2개 중 1개 커밋함 · 1개 커밋 가능');
  await view.commit();
  assert.equal(view.picker().querySelector('[name="message"]').value, '');
  await view.send('할인 시험');
  assert.equal(document.getElementById('changes-state').textContent, '커밋 2개');
  assert.equal(view.context.runChangesText(run), '커밋 2개: 2222222, 1111111.');
  await view.context.openUndo(run);
  assert.match(view.picker().textContent, /커밋 2개\(2222222, 1111111\)은 그대로 두고/u);
  await view.close();
  // 터미널에서 뒤의 커밋을 버렸습니다.
  host.commits.shift();
  delete host.disk['src/price.test.js'];
  host.head['src/price.test.js'] = host.disk['src/price.test.js'] = lines('시험');
  await view.show();
  assert.equal(view.context.runChangesText(run), '커밋: 1111111.');
  assert.equal(document.getElementById('changes-line').textContent, '2개 중 1개 커밋함 · 1개 실행 결과와 다름');
});

// 버튼은 '파일 1개 커밋'인데 창은 둘을 골라 두었습니다.
test('짝지은 기기는 기록을 읽기 전에는 짐작한 수를 적고, 읽은 뒤에는 창과 같은 수로 고쳐 센다', async t => {
  const host = priced();
  host.runs.a['src/price.js'].maybeMine = true;
  const view = open(t, host, { studioPage: true });
  await view.show();
  assert.equal(view.ready(), 1);
  assert.equal(host.asked.filter(([action]) => ['rollback', 'diff'].includes(action)).length, 0, '스스로 묻지 않는다');
  host.runs.a['src/price.js'].maybeMine = false;
  const ticks = await view.commit();
  assert.deepEqual(ticks, { 'src/price.js': true, 'src/price.test.js': true });
  await view.close();
  assert.equal(view.ready(), 2);
});

// 이름을 바꾼 파일은 이름이 둘이고, 처음 보는 파일은 다른 까닭으로도 확인이 필요합니다. 수만 알면 겹쳐 셉니다.
test('호스트가 누가 바꿨는지 모르는 파일의 이름을 알려 주면 짝지은 기기도 묻지 않고 같은 수를 센다', async t => {
  const host = hostWith({
    head: { 'src/a.js': '1\n', 'src/gone.js': '1\n', 'docs/old.md': '글\n' }, disk: { 'src/a.js': '2\n', 'docs/new.md': '글\n' }, renames: { 'docs/new.md': 'docs/old.md' }, asks: ['docs/new.md'],
    runs: { a: { 'src/a.js': { before: '1\n', after: '2\n' }, 'src/gone.js': { before: '1\n', maybeMine: true }, 'docs/new.md': { after: '글\n', maybeMine: true }, 'docs/old.md': { before: '글\n', maybeMine: true } } },
  });
  const lines = [];
  const ticks = [];
  for (const studioPage of [false, true]) {
    const view = open(t, host, { studioPage });
    for (const file of view.context.room.history[0].changes.files) if (host.runs.a[file.path].maybeMine) file.maybeMine = true;
    host.asked.length = 0;
    await view.show();
    if (studioPage) assert.equal(host.asked.filter(([action]) => action === 'rollback').length, 0);
    lines.push([document.getElementById('changes-line').textContent, view.ready()]);
    ticks.push(await view.commit());
    if (studioPage) assert.equal(host.asked.filter(([action]) => action === 'rollback').length, 0, '창을 열 때도 Mac에 묻지 않는다');
    await view.close();
  }
  assert.deepEqual(lines, Array(2).fill(['3개 중 1개 커밋 가능 · 2개 확인 필요', 1]));
  assert.deepEqual(ticks, Array(2).fill({ 'docs/new.md': false, 'src/gone.js': false, 'src/a.js': true }));
});

// 되돌린 파일이 목록에 그대로 있고 '1개 커밋함'이라고 적혔습니다. 커밋한 것은 없었습니다.
test('짝지은 기기는 되돌리거나 커밋한 뒤 지난 기록으로 말하지 않는다', async t => {
  const host = priced();
  const view = open(t, host, { studioPage: true });
  const [run] = view.context.room.history;
  await view.show();
  await view.context.openUndo(run, document.getElementById('changes-more'));
  await view.close();
  host.runs.a['src/price.js'].undone = true;
  host.disk['src/price.js'] = host.head['src/price.js'];
  const left = commits => ({ ...run, undo: { ...run.undo, files: 1, undone: 1 }, changes: { ...run.changes, files: run.changes.files.filter(file => file.path !== 'src/price.js') }, outcome: { ...run.outcome, files: { count: 1 }, commits } });
  view.context.room.history = [left([])];
  await view.show();
  const said = () => ['total', 'line', 'state'].map(name => document.getElementById('changes-' + name).textContent);
  assert.deepEqual([said(), view.ready()], [['파일 1개', '', ''], 1]);
  assert.match(document.getElementById('changes-note').textContent, /되돌린 파일 1개는 목록에 없습니다/u);
  await view.commit();
  await view.send('할인');
  view.context.room.history = [left(run.outcome.commits)];
  await view.show();
  assert.deepEqual(said(), ['파일 1개', '', '커밋함 1111111']);
  // 기록을 읽은 뒤에 커밋했거나, 터미널에서 파일을 돌려놓았습니다.
  for (const thrown of [false, true]) {
    const other = priced();
    const next = open(t, other, { studioPage: true });
    await next.show();
    await next.context.openUndo(next.context.room.history[0], document.getElementById('changes-more'));
    await next.close();
    if (thrown) other.disk = { ...other.head };
    else {
      await next.commit();
      await next.send('할인');
    }
    await next.show();
    assert.equal(document.getElementById('changes-state').textContent, thrown ? '커밋할 변경 없음' : '커밋함 1111111');
  }
});

// 휴대폰에서 '변경 보기'를 두 번 누르면 둘째 누름이 막 나타난 화면의 버튼에 떨어져 파일이 되돌아갔습니다.
test('패널이 막 열린 뒤 500ms 동안은 그 안의 누름을 받지 않고, 보던 화면 안에서는 언제나 받는다', async t => {
  installDom(t);
  let now = 1000;
  const guard = pressGuard(() => now);
  const places = Object.fromEntries(['inspector', 'studio-run-detail'].map(id => [id, node('div')]));
  let shown = false;
  let looks = 0;
  const context = {
    markChangesKey() {}, // 카드를 다시 그린 뒤 단축키를 버튼의 도움말에 적는 일이 뒤따른다. 쉬는 규칙은 그대로다.
    ...choices, guard, $: id => places[id], studioTab: 'team', inspectorOpen: () => shown, room: null, readingChanges: '', changesUi: { hasFiles: () => true, look() { looks += 1; } }, document, usePanelWidth() {}, changesWidthKey: '', inspectorWidthKey: '', changesRun: () => null, runCardModels: () => new Map(),
  };
  context.room = { id: 'r' };
  runInNewContext(part("let panelAt = '';", 'function syncInspectorToggle()') + part('function syncChangesPanel() {', 'function syncRequestToggle('), context);
  const item = node('button');
  places.inspector.append(item);
  const press = () => !guard.ignore({ type: 'click', target: item, isTrusted: true, detail: 1, clientX: 50, clientY: 50, timeStamp: now });
  const turn = change => { change(); context.syncChangesPanel(); };
  turn(() => { shown = true; context.studioTab = 'history'; });
  for (const [wait, taken] of [[499, false], [1, true]]) {
    now += wait;
    assert.equal(press(), taken, String(now));
  }
  assert.equal(looks, 1, '화면이 앞에 나오면 그동안 그린 것이 보이는지 다시 본다');
  turn(() => {});
  assert.equal(press(), true, '다시 그리는 것은 새로 연 것이 아니다');
  assert.equal(looks, 1);
  turn(() => { context.studioTab = 'code'; });
  assert.equal(press(), true, '패널 안에서 옮겨 갈 때는 기다리지 않는다');
  turn(() => { shown = false; });
  turn(() => { shown = true; });
  assert.equal(press(), false, '닫았다 열면 다시 기다린다');
});
