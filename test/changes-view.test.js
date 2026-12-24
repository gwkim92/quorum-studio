// 변경 보기(changes-ui.js): 파일의 차례와 이름, 차례대로 불러오기, 머리 줄의 버튼, 목록의 키보드, 크게 보기를 실제 화면 조각으로 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { createChangesView, openFiles, orderFiles, runFiles } from '../public/changes-ui.js';
import { diffBody } from '../public/diff.js';
import { panelWidths } from '../public/layout-rules.js';
import { MiniElement, button, installDom, node } from './fixtures/mini-dom.js';

const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
MiniElement.prototype.getBoundingClientRect = () => ({ top: 0, height: 0 });
MiniElement.prototype.hidePopover = function hide() { this.shown = false; };
const settled = () => new Promise(setImmediate);

// index.html에서 요소 하나를 그대로 옮겨 와 이름이 어긋나면 바로 드러나게 합니다.
function fromPage(id) {
  const root = node('div');
  let at = root;
  const start = html.lastIndexOf('<', html.indexOf(`id="${id}"`));
  for (const [tag, close, name, attributes, text] of html.slice(start).matchAll(/<(\/?)([a-z][\w-]*)((?:\s[^<>]*)?)>|([^<]+)/giu)) {
    if (!name) { if (tag.trim()) at.append(text.trim()); continue; }
    if (close) at = at.parentElement;
    else {
      const element = node(name);
      for (const [, key, value = ''] of attributes.matchAll(/([\w-]+)(?:="([^"]*)")?/gu)) { element.setAttribute(key, value); if (key === 'hidden') element.hidden = true; }
      at.append(element);
      if (!attributes.endsWith('/')) at = element;
    }
    if (at === root) return root.firstElementChild;
  }
  throw Error(id);
}

const patch = (path, lines = '@@ -1,2 +1,2 @@\n keep\n-old\n+new') => ({ path, kind: 'diff', content: lines, truncated: false, runId: 'a', undone: false, changedSince: false });
const row = (path, extra) => ({ path, label: '', added: 1, removed: 1, ...extra });
const modelOf = (files, extra) => ({ key: 'r:a', title: `파일 ${files.length}개`, state: '', note: '', files, scopes: [], info: true, revision: '1', actions: [{ id: 'undo', label: '되돌리기', danger: true }, { id: 'commit', label: '파일 3개 커밋', primary: true }], ...extra });

function mount(t, { load = async path => patch(path), ...on } = {}) {
  installDom(t);
  const page = globalThis.document;
  const pane = node('div');
  const dialog = fromPage('run-dialog');
  pane.append(fromPage('studio-run-detail'));
  page.body.append(pane, dialog);
  const near = [];
  const observers = globalThis.IntersectionObserver;
  let seen;
  globalThis.IntersectionObserver = class { constructor(callback, options) { seen = callback; near.options = options; } observe(target) { near.push(target); } unobserve() {} disconnect() {} };
  t.after(() => { globalThis.IntersectionObserver = observers; });
  const calls = [];
  const $ = id => page.getElementById(id);
  const ui = createChangesView({
    $, node, button, icon: () => node('svg'),
    openModal(target) { target.open = true; target.focus(); },
    on: {
      load: path => { calls.push(['load', path]); return load(path); }, note: () => '', fileActions: () => [], comments: () => [],
      act: async id => { calls.push(['act', id]); }, scope: id => calls.push(['scope', id]), ...on,
    },
  });
  const view = $('studio-run-detail');
  view.hidden = false;
  const heads = () => $('changes-diffs').querySelectorAll('.file-diff');
  return { ui, $, view, pane, dialog, calls, near, heads, show: (...paths) => seen(paths.map(path => ({ isIntersecting: true, target: near.find(item => item.dataset.path === path) }))) };
}
const at = () => document.activeElement;

test('고친 코드를 먼저, 테스트를 뒤에 두고 이름 차례로 늘어놓는다', () => {
  assert.deepEqual(orderFiles(['test/a.js', 'src/z.js', 'src/b.test.js', 'src/b.js'].map(path => ({ path }))).map(file => file.path), ['src/b.js', 'src/z.js', 'src/b.test.js', 'test/a.js']);
});

test('실행이 바꾼 파일은 줄 수와 표시 이름을 함께 갖고, 되돌린 파일도 남는다', () => {
  const run = {
    changes: { files: [{ path: 'src/new.js', before: '', after: '??' }, { path: 'src/old.js', before: '', after: ' D' }, { path: 'logo.png', before: '', after: ' M' }] },
    outcome: { files: { list: [{ path: 'src/new.js', status: 'A', added: 6, removed: 0 }, { path: 'src/old.js', status: 'D', added: 0, removed: 2 }, { path: 'logo.png', status: 'M' }] } },
  };
  assert.deepEqual(runFiles(run, [{ path: 'src/back.js', undone: true, added: 3, removed: 1 }, { path: 'src/kept.js', undone: false }]), [
    { path: 'logo.png', label: '', added: 0, removed: 0 }, { path: 'src/back.js', label: '되돌림', undone: true, added: 3, removed: 1 },
    { path: 'src/kept.js', label: '', added: 0, removed: 0 }, { path: 'src/new.js', label: '새 파일', added: 6, removed: 0 }, { path: 'src/old.js', label: '삭제', added: 0, removed: 2 },
  ], '목록이 끊긴 실행의 나머지 파일은 되돌리기 기록에서 가져온다');
  assert.deepEqual(runFiles({ outcome: { files: { list: [{ path: 'a.js', status: 'D', removed: 4 }] } } }), [{ path: 'a.js', label: '삭제', added: 0, removed: 4 }], '바뀐 파일의 기록이 없는 실행은 결과의 목록을 쓴다');
});

test('커밋 안 한 파일에는 내용을 보일 수 없는 파일도 까닭과 함께 끝에 있다', () => {
  assert.deepEqual(openFiles({ files: [{ path: 'src/a.js', before: '', after: ' M' }], leftOut: [{ path: '.env', after: ' M', label: '비밀 파일', hidden: true }] }),
    [{ path: 'src/a.js', label: '', uncounted: true }, { path: '.env', label: '비밀 파일', uncounted: true }]);
});

test('가까이 온 파일만, 한꺼번에 셋까지, 위에서부터 불러온다', async t => {
  const waiting = [];
  const { ui, calls, near, show, heads } = mount(t, { load: path => new Promise(done => { waiting.push(() => done(patch(path))); }) });
  const paths = ['a', 'b', 'c', 'd', 'e'].map(name => `src/${name}.js`);
  ui.render(modelOf(paths.map(path => row(path))));
  assert.equal(near.options.rootMargin, '600px 0px');
  assert.deepEqual(calls, [], '아직 보이지 않는 파일은 부르지 않는다');
  show(paths[4], paths[0], paths[1], paths[2], paths[3]);
  assert.deepEqual(calls.map(([, path]) => path), [paths[4], paths[0], paths[1]]);
  waiting.shift()();
  await settled();
  assert.deepEqual(calls.at(-1), ['load', paths[2]], '하나가 끝나면 남은 것 가운데 위의 것부터');
  assert.match(heads()[4].textContent, /new/u);
  assert.match(heads()[0].textContent, /변경 내용을 불러오는 중입니다\./u);
});

test('한 파일을 불러오지 못해도 다른 파일은 읽을 수 있고, 그 파일만 다시 부른다', async t => {
  let broken = true;
  const { ui, show, heads } = mount(t, { load: async path => { if (broken && path === 'src/a.js') throw Error('끊김'); return patch(path); } });
  ui.render(modelOf([row('src/a.js'), row('src/b.js')]));
  show('src/a.js', 'src/b.js');
  await settled();
  assert.match(heads()[0].textContent, /이 파일의 변경 내용을 불러오지 못했습니다\./u);
  assert.match(heads()[1].textContent, /new/u);
  broken = false;
  await heads()[0].querySelector('.diff-reload').click();
  await settled();
  assert.match(heads()[0].textContent, /new/u);
  assert.equal(at(), heads()[0].querySelector('.file-diff-name'), '누른 버튼이 사라져도 그 파일에 남는다');
});

test('되돌리거나 커밋한 뒤에는 읽은 파일만 조용히 다시 읽고, 쓰던 의견은 지우지 않는다', async t => {
  let text = '@@ -1 +1 @@\n-old\n+new';
  const { ui, show, calls, heads } = mount(t, { load: async path => patch(path, text), addComment() {}, removeComment() {} });
  const files = [row('src/a.js'), row('src/b.js'), row('src/c.js')];
  ui.render(modelOf(files));
  show('src/a.js', 'src/b.js');
  await settled();
  const shown = heads()[0].querySelector('.diff-lines');
  ui.render(modelOf(files));
  assert.equal(calls.length, 2, '달라진 것이 없으면 다시 묻지 않는다');
  await heads()[1].querySelector('.diff-comment-trigger').click();
  heads()[1].querySelector('.diff-comment-input').value = '여기는 왜';
  ui.render(modelOf(files, { revision: '2' }));
  await settled();
  assert.deepEqual(calls.slice(2).map(([, path]) => path), ['src/a.js', 'src/b.js']);
  assert.equal(heads()[0].querySelector('.diff-lines'), shown, '내용이 같으면 그대로 둔다');
  text = '@@ -1 +1 @@\n-old\n+newer';
  ui.render(modelOf(files, { revision: '3' }));
  await settled();
  assert.match(heads()[0].textContent, /newer/u);
  assert.equal(heads()[1].querySelector('.diff-comment-input').value, '여기는 왜');
});

test('머리 줄은 파일 수와 줄 수, 커밋할 수를 말하고, 휴대폰에서는 되돌리기가 ⋯ 안에 따로 있다', async t => {
  const { ui, $, calls } = mount(t);
  ui.render(modelOf([row('src/a.js', { added: 3, removed: 2 }), row('src/b.js', { added: 9, removed: 1 }), row('src/c.js', { added: 5, removed: 5, undone: true })]));
  assert.equal($('changes-title').textContent, '파일 3개');
  assert.equal($('changes-counts').textContent, '+12−3', '되돌린 파일은 세지 않는다');
  assert.deepEqual($('changes-actions').querySelectorAll('button').map(item => [item.textContent, item.className]), [['되돌리기', 'quiet-button'], ['파일 3개 커밋', 'primary']]);
  const menu = $('changes-menu');
  await menu.dispatch('beforetoggle', { newState: 'open' });
  const [wrap, undo, ...rest] = menu.querySelectorAll('button');
  assert.deepEqual([wrap.textContent, undo.textContent, undo.className, rest.length], ['줄바꿈 켜기', '되돌리기', 'msg-action-btn is-apart is-danger', 0], '커밋은 목록에 되풀이하지 않는다');
  await undo.click();
  assert.deepEqual(calls, [['act', 'undo']]);
  ui.render(modelOf([row('src/a.js', { added: 0, removed: 4 })]));
  assert.equal($('changes-counts').textContent, '−4', '0줄은 적지 않는다');
});

test('누른 일이 Mac의 답을 기다리는 동안에는 제목 아래에 그렇게 적고, 끝나면 원래 글로 돌아간다', t => {
  const { ui, $ } = mount(t);
  const model = modelOf([row('src/a.js')], { line: '3개 중 2개 커밋 가능 · 1개 확인 필요' });
  ui.render(model);
  ui.say('Mac에서 허용을 기다리는 중입니다.');
  ui.render(model);
  assert.equal($('changes-line').textContent, 'Mac에서 허용을 기다리는 중입니다.');
  ui.say('');
  assert.equal($('changes-line').textContent, model.line);
  ui.say('Mac에서 허용을 기다리는 중입니다.');
  ui.render({ ...model, key: 'r:b', line: '' });
  assert.equal($('changes-line').hidden, true, '다른 실행의 화면에 남지 않는다');
});

// 커밋한 뒤 되돌리기가 커밋 버튼이 있던 자리로 밀려와, 같은 곳을 두 번 누르면 방금 한 일을 되돌리게 됐습니다.
test('제목 아래 한 줄과 검토 결과는 할 말이 있을 때만 있고, 커밋함은 커밋 버튼이 있던 자리에 온다', t => {
  const { ui, $ } = mount(t);
  ui.render(modelOf([row('src/a.js')]));
  assert.deepEqual(['changes-line', 'changes-review', 'changes-state'].map(id => $(id).hidden), [true, true, true]);
  ui.render(modelOf([row('src/a.js')], { line: '3개 중 2개 커밋 가능 · 1개 확인 필요', review: '검토 5/5 통과' }));
  assert.deepEqual([$('changes-line').textContent, $('changes-line').hidden, $('changes-review').textContent], ['3개 중 2개 커밋 가능 · 1개 확인 필요', false, '검토 5/5 통과']);
  const undo = [{ id: 'undo', label: '파일 내용 되돌리기', danger: true }];
  ui.render(modelOf([row('src/a.js')], { state: '커밋함 a1b2c3d', done: true, actions: undo }));
  const bar = $('changes-actions').parentElement.children;
  assert.equal(bar[bar.indexOf($('changes-actions')) + 1], $('changes-state'), '되돌리기가 그 자리로 밀려오지 않는다');
  assert.equal($('changes-state').children[0].tagName, 'SVG', '색이 아니라 표시로 끝났다고 말한다');
  assert.match(css, /\.changes-state \{[^}]*min-width: 116px;[^}]*color: var\(--ink\);/);
  assert.match(css, /\.changes-actions > \.primary \{[^}]*min-width: 116px;/, '일부만 커밋해 버튼의 말이 짧아져도 자리는 그대로다');
  ui.render(modelOf([row('src/a.js')], { state: '커밋할 변경 없음', actions: undo }));
  assert.deepEqual([$('changes-state').children.length, $('changes-state').textContent], [1, '커밋할 변경 없음'], '커밋한 것을 모르면 끝났다는 표시를 하지 않는다');
});

test('버튼은 처리하는 동안 초점을 잃지 않고 한 번만 일하며, 사라지면 제목이 초점을 받는다', async t => {
  let done;
  const { ui, $, calls } = mount(t, { act: id => { calls.push(id); return new Promise((resolve, reject) => { done = { resolve, reject }; }); } });
  ui.render(modelOf([row('src/a.js')]));
  const commit = $('changes-actions').querySelector('.primary');
  commit.focus();
  commit.click();
  commit.click();
  assert.deepEqual([calls, commit.getAttribute('aria-disabled'), Boolean(commit.disabled)], [['commit'], 'true', false]);
  done.reject(Error('커밋할 변경이 없습니다.'));
  await settled();
  assert.deepEqual([$('changes-error').textContent, commit.getAttribute('aria-disabled'), at()], ['커밋할 변경이 없습니다.', null, commit]);
  commit.click();
  ui.render(modelOf([row('src/a.js')], { actions: [], state: '커밋함 a1b2c3d' }));
  assert.equal(at(), $('changes-title'));
  assert.equal($('changes-state').textContent, '커밋함 a1b2c3d');
  const elsewhere = node('button');
  document.body.append(elsewhere);
  elsewhere.focus();
  done.resolve();
  await settled();
  assert.equal(at(), elsewhere, '그사이 다른 곳으로 옮긴 초점은 뺏지 않는다');
});

test('파일이 셋보다 많으면 둘과 나머지 수를 보이고, 목록은 Tab 한 번에 지나가며 화살표로 움직인다', async t => {
  const { ui, $, heads } = mount(t);
  const files = Array.from({ length: 12 }, (_, i) => row(`src/f${String(i).padStart(2, '0')}.js`));
  ui.render(modelOf(files.slice(0, 3)));
  assert.equal($('changes-files').classList.contains('has-many'), false);
  assert.equal($('changes-files-rest').hidden, true);
  ui.render(modelOf(files));
  assert.equal($('changes-files').classList.contains('has-many'), true);
  assert.equal($('changes-files-rest').textContent, '파일 10개 더 보기');
  const rows = $('changes-list').querySelectorAll('.changes-file');
  assert.equal(rows.filter(item => item.tabIndex === 0).length, 1);
  await $('changes-files-rest').click();
  assert.deepEqual([$('changes-files').classList.contains('is-open'), at()], [true, rows[2]], '펼치면 새로 보인 첫 줄로');
  await $('changes-list').dispatch('keydown', { key: 'End', target: rows[3] });
  assert.equal(at(), rows[11]);
  await rows[11].click();
  assert.equal(at(), heads()[11].querySelector('.file-diff-name'), '고르면 그 파일의 머리로 간다');
});

test('접은 목록에는 가장 많이 바뀐 파일이 꼭 보인다', async t => {
  const { ui, $ } = mount(t);
  const files = ['a', 'b', 'c', 'd', 'e'].map(name => row(`src/${name}.js`));
  const visible = () => $('changes-list').children.filter(item => !item.classList.contains('is-rest')).map(item => item.textContent.split('src')[0]);
  ui.render(modelOf(files));
  assert.deepEqual(visible(), ['a.js', 'b.js']);
  ui.render(modelOf(files.map(file => (file.path === 'src/e.js' ? { ...file, added: 90 } : file))));
  assert.deepEqual(visible(), ['a.js', 'e.js']);
  await $('changes-files-rest').click();
  assert.match(at().textContent, /^b\.js/u, '펼치면 새로 보인 첫 줄로');
});

test('줄마다 있는 의견 버튼은 Tab 한 번에 지나가고 화살표로 움직인다', async t => {
  const { ui, show, heads } = mount(t, { addComment() {}, removeComment() {} });
  ui.render(modelOf([row('src/a.js')]));
  show('src/a.js');
  await settled();
  const triggers = heads()[0].querySelectorAll('.diff-comment-trigger');
  assert.deepEqual(triggers.map(item => item.tabIndex), [0, -1, -1]);
  triggers[0].focus();
  const content = heads()[0].querySelector('.file-diff-body');
  await content.dispatch('keydown', { key: 'ArrowDown', target: triggers[0] });
  assert.equal(at(), triggers[1]);
  await content.dispatch('focusin', { target: triggers[1] });
  assert.deepEqual(triggers.map(item => item.tabIndex), [-1, 0, -1]);
});

// 80자가 들어가지 않는 폭에서는 줄마다 옆으로 밀어야 읽을 수 있었습니다.
test('코드 80자가 들어가지 않으면 스스로 줄을 바꾸고, 사용자가 정한 것은 지킨다', async t => {
  const { ui, $, view } = mount(t);
  const files = Array.from({ length: 5 }, (_, i) => row(`src/${i}.js`));
  const wide = (width, model) => { $('changes-body').offsetWidth = width; $('changes-files').offsetWidth = 240; ui.render(model); return view.classList.contains('is-wrapped'); };
  assert.equal(wide(700, modelOf(files.slice(0, 2))), false);
  assert.equal(wide(600, modelOf(files.slice(0, 2))), true);
  assert.equal(wide(860, modelOf(files.slice(0, 2))), false);
  assert.equal(wide(860, modelOf(files)), true, '파일 목록이 옆에 있으면 그만큼 좁다');
  assert.equal(wide(1080, modelOf(files)), false);
  await $('changes-wrap').click();
  assert.equal(view.classList.contains('is-wrapped'), true);
});

// 짝지은 기기에서는 파일 하나를 읽을 때마다 Mac에 확인 창이 뜹니다. 화면을 여는 것만으로 파일 수만큼 물었습니다.
test('짝지은 기기에서는 내용 보기를 누른 파일만, 하나씩 불러온다', async t => {
  const answers = [];
  const { ui, calls, near, heads } = mount(t, { asks: () => true, load: path => new Promise((resolve, reject) => { answers.push({ done: () => resolve(patch(path)), refuse: () => reject(Error('Mac에서 허용하지 않았습니다.')) }); }) });
  const files = ['a', 'b', 'c'].map(name => row(`src/${name}.js`, { stamp: '1' }));
  ui.render(modelOf(files));
  await settled();
  assert.deepEqual([calls, near.length], [[], 0], '여는 것만으로는 아무것도 묻지 않는다');
  const ask = index => heads()[index].querySelector('.diff-reload');
  assert.deepEqual([ask(0).textContent, heads()[0].querySelectorAll('.diff-stat').length], ['내용 보기', 2]);
  await ask(0).click();
  await ask(1).click();
  assert.deepEqual(calls, [['load', 'src/a.js']], '답을 기다리는 동안 다음 것을 묻지 않는다');
  assert.match(heads()[0].textContent, /Mac에서 허용을 기다리는 중입니다/u);
  assert.match(heads()[1].textContent, /앞 파일을 연 뒤 이어서 Mac에 묻습니다/u);
  answers[0].done();
  await settled();
  assert.match(heads()[0].textContent, /new/u);
  assert.deepEqual(calls.at(-1), ['load', 'src/b.js']);
  answers[1].refuse();
  await settled();
  assert.match(heads()[1].textContent, /Mac에서 허용하지 않았습니다\./u);
  assert.equal(ask(1).textContent, '다시 묻기');
  assert.equal(ask(2).textContent, '내용 보기');
  ui.render(modelOf(files, { revision: '2' }));
  await settled();
  assert.equal(calls.length, 2, '커밋하거나 새로 고쳐도 다시 묻지 않는다');
  assert.match(heads()[0].textContent, /new/u);
  ui.render(modelOf(files.map(file => ({ ...file, stamp: '2' })), { revision: '3' }));
  assert.equal(calls.length, 2);
  assert.match(heads()[0].textContent, /내용을 연 뒤에 파일이 바뀌었습니다/u, '지난 내용을 지금 것처럼 두지 않는다');
  assert.equal(ask(0).textContent, '내용 보기');
});

test('크게 보기는 같은 화면을 창으로 옮기고, 닫으면 그대로 돌아와 누른 버튼에 초점을 둔다', async t => {
  const { ui, $, view, pane, dialog } = mount(t);
  ui.render(modelOf([row('src/a.js')]));
  const expand = $('changes-expand');
  await expand.click();
  assert.deepEqual([view.parentElement, dialog.open, expand.getAttribute('aria-label'), at()], [dialog, true, '작게 보기', expand]);
  document.body.focus();
  await dialog.close();
  assert.deepEqual([view.parentElement, expand.getAttribute('aria-label'), at()], [pane, '크게 보기', expand]);
});

// 닫힌 창 안의 자리는 모두 0으로 읽힙니다. 닫힌 뒤에 자리를 물어, 크게 보기를 나오면 맨 위로 돌아갔습니다.
for (const [name, leave] of [
  ['Escape', async ({ dialog }) => { await dialog.dispatch('cancel'); await dialog.close(); }],
  ['버튼', async ({ $ }) => { await $('changes-expand').click(); }],
]) test(`크게 보기를 ${name}로 나와도 보던 자리로 돌아온다`, async t => {
  const page = mount(t);
  const { ui, $, dialog } = page;
  ui.render(modelOf(['a', 'b', 'c'].map(name => row(`src/${name}.js`))));
  await $('changes-expand').click();
  // 셋째 파일이 40px 지나간 자리를 흉내 냅니다. 창이 닫히면 브라우저는 모든 자리를 0으로 답하고, 옮긴 화면의 스크롤은 0으로 돌아갑니다.
  const body = $('changes-body');
  const tops = page.heads().map((_, at) => at * 500);
  let scroll = 1040;
  Object.defineProperty(body, 'scrollTop', { configurable: true, get: () => scroll, set: value => { scroll = value; } });
  page.heads().forEach((head, at) => { head.getBoundingClientRect = () => ({ top: page.view.parentElement === dialog && !dialog.open ? 0 : tops[at] - scroll, height: 0 }); });
  const move = page.pane.append.bind(page.pane);
  page.pane.append = (...items) => { move(...items); scroll = 0; };
  await leave(page);
  assert.equal(page.view.parentElement, page.pane);
  assert.equal(scroll, 1040);
});

test('바뀐 파일이 없으면 버튼 없이 실행 정보를 펼쳐 보인다', t => {
  const { ui, $ } = mount(t);
  ui.render(modelOf([], { title: '실행 정보', actions: [], note: '이 실행은 파일을 바꾸지 않았습니다.' }));
  assert.equal($('changes-info').hidden, false);
  assert.equal($('changes-note').textContent, '이 실행은 파일을 바꾸지 않았습니다.');
  for (const id of ['changes-wrap', 'changes-more', 'changes-expand', 'changes-files']) assert.equal($(id).hidden, true, id);
  ui.render(modelOf([row('src/a.js')], { key: 'r:b' }));
  assert.equal($('changes-info').hidden, true, '읽을 변경이 있으면 접어 둔다');
});

test('글자가 아니거나 비밀이 든 파일은 까닭을 말하고, 줄 번호는 바뀐 뒤의 것 하나만 보인다', t => {
  installDom(t);
  const says = kind => diffBody({ path: 'x', kind, content: '' }).map(item => item.textContent).join('');
  assert.equal(says('binary'), '글자 파일이 아니라서 변경 내용을 보일 수 없습니다.');
  assert.match(says('denied'), /비밀 정보가 들어 있을 수 있는 파일/u);
  const [frame, note] = diffBody({ ...patch('src/a.js', '@@ -14,2 +15,3 @@\n keep\n-old\n+new\n+more'), truncated: true });
  assert.deepEqual(frame.querySelectorAll('.diff-line').map(line => line.children.slice(0, 3).map(cell => cell.textContent)),
    [['', '', '15–17행'], ['15', '', 'keep'], ['15', '−', 'old'], ['16', '+', 'new'], ['17', '+', 'more']]);
  assert.match(note.textContent, /앞부분만/u);
});

test('폭과 접는 기준은 스크립트와 styles.css가 같은 값을 쓴다', () => {
  const { panelMax, filesBeside, changesNarrow } = panelWidths;
  assert.ok(css.includes(`body.reads-changes:not([data-inspector-w]) .layout { --inspector-width: ${panelMax}px; }`));
  assert.ok(css.includes(`@container changes (min-width: ${filesBeside}px) {`));
  assert.match(css.slice(css.indexOf(`@media (max-width: ${changesNarrow}px) {\n  .changes-bar`)), /#changes-files-toggle \{ display: flex;/);
});

test('패널이 대화를 덮으면 대화의 변경 표시가 그 위로 비치지 않는다', () => {
  assert.ok(css.includes(':is(.show-inspector, .show-rooms) .chat-diff-rail { z-index: auto; }'));
});
