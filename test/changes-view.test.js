// 변경 보기(changes-ui.js): 파일의 차례와 이름, 차례대로 불러오기, 머리 줄의 버튼, 목록의 키보드, 크게 보기를 실제 화면 조각으로 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { createChangesView, joinPairs, openFiles, runFiles } from '../public/changes-ui.js';
import { commitRows, orderFiles } from '../public/diff-review-ui.js';
import { changedPart, diffBody } from '../public/diff.js';
import { panelWidths } from '../public/layout-rules.js';
import { pressGuard } from '../public/press-guard.js';
import { MiniElement, button, installDom, node } from './fixtures/mini-dom.js';
import { fromPage } from './fixtures/page-parts.js';

const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
MiniElement.prototype.getBoundingClientRect = () => ({ top: 0, height: 0 });
MiniElement.prototype.hidePopover = function hide() { this.shown = false; };
const settled = () => new Promise(setImmediate);

const patch = (path, lines = '@@ -1,2 +1,2 @@\n keep\n-old\n+new') => ({ path, kind: 'diff', content: lines, truncated: false, runId: 'a', undone: false, changedSince: false });
const row = (path, extra) => ({ path, paths: [path], label: '', added: 1, removed: 1, ...extra });
const modelOf = (files, extra) => ({ key: 'r:a', title: '할인 계산 고치기', count: `파일 ${files.length}개`, state: '', note: '', files, scopes: [], info: true, revision: '1', actions: [{ id: 'undo', label: '되돌리기', danger: true }, { id: 'commit', label: '커밋할 파일 고르기', short: '커밋…', primary: true }], ...extra });

// phone을 주면 640px보다 좁은 화면으로 시작하고, 넓히거나 좁힐 때 turn(좁은지)을 부릅니다.
function mount(t, { load = async path => patch(path), phone, ...on } = {}) {
  installDom(t);
  const media = globalThis.matchMedia;
  const narrow = { matches: Boolean(phone), addEventListener: (type, heard) => { narrow.heard = heard; } };
  globalThis.matchMedia = query => (query === `(max-width: ${panelWidths.changesNarrow}px)` ? narrow : { matches: false, addEventListener() {} });
  t.after(() => { globalThis.matchMedia = media; });
  const page = globalThis.document;
  const pane = node('div');
  const dialog = fromPage('run-dialog');
  pane.append(fromPage('studio-run-detail'));
  page.body.append(pane, dialog);
  const near = [];
  // 보이는 자리 밖에 있는 파일의 경로입니다. 화면은 그린 뒤에 다시 물어 답을 받습니다.
  const outside = new Set();
  const observers = globalThis.IntersectionObserver;
  let seen;
  let sight;
  const place = target => ({ isIntersecting: !outside.has(target.dataset.path), target });
  globalThis.IntersectionObserver = class {
    constructor(callback, options) {
      this.near = options.rootMargin.startsWith('600');
      if (this.near) [seen, near.options] = [callback, options];
      else sight = callback;
    }
    observe(target) { if (this.near) near.push(target); else sight([place(target)]); }
    unobserve() {} disconnect() {}
  };
  t.after(() => { globalThis.IntersectionObserver = observers; });
  const calls = [];
  const $ = id => page.getElementById(id);
  const ui = createChangesView({
    $, node, button, icon: () => node('svg'),
    openModal(target) { target.open = true; target.focus(); },
    on: {
      load: file => { calls.push(['load', file.path]); return load(file.path, file); }, note: () => '', fileActions: () => [], comments: () => [], drawn() {}, behind() {}, front: () => true,
      act: async id => { calls.push(['act', id]); }, scope: id => calls.push(['scope', id]), ...on,
    },
  });
  const view = $('studio-run-detail');
  view.hidden = false;
  const heads = () => $('changes-diffs').querySelectorAll('.file-diff');
  const scroll = (path, visible) => { outside[visible ? 'delete' : 'add'](path); sight([place(heads().find(head => head.dataset.path === path))]); };
  const turn = matches => { narrow.matches = matches; narrow.heard(); };
  return { ui, $, view, pane, dialog, calls, near, heads, outside, scroll, turn, show: (...paths) => seen(paths.map(path => ({ isIntersecting: true, target: near.find(item => item.dataset.path === path) }))) };
}
const at = () => document.activeElement;

test('고친 코드를 먼저, 테스트를 뒤에 두고 이름 차례로 늘어놓는다', () => {
  assert.deepEqual(orderFiles(['test/a.js', 'src/z.js', 'src/b.test.js', 'src/b.js'].map(path => ({ path }))).map(file => file.path), ['src/b.js', 'src/z.js', 'src/b.test.js', 'test/a.js']);
});

// 그림이 이름 차례로 맨 앞에 서서, 첫 코드가 화면 아래로 밀렸습니다.
test('볼 내용이 없는 파일은 테스트보다도 뒤에 둔다', () => {
  const files = [{ path: 'assets/a.png' }, { path: '.env', hidden: true }, { path: 'docs/b.md', from: 'docs/a.md', same: true }, { path: 'src/a.test.js' }, { path: 'src/z.js' }, { path: 'vendor/tool/' }];
  assert.deepEqual(orderFiles(files).map(file => file.path), ['src/z.js', 'src/a.test.js', '.env', 'assets/a.png', 'docs/b.md', 'vendor/tool/'], '이름만 바꾼 파일에도 볼 내용이 없다');
});

test('실행이 바꾼 파일은 줄 수와 표시 이름을 함께 갖고, 되돌린 파일도 남는다', () => {
  const run = {
    changes: { files: [{ path: 'src/new.js', before: '', after: '??' }, { path: 'src/old.js', before: '', after: ' D' }, { path: 'logo.png', before: '', after: ' M' }] },
    outcome: { files: { list: [{ path: 'src/new.js', status: 'A', added: 6, removed: 0 }, { path: 'src/old.js', status: 'D', added: 0, removed: 2 }, { path: 'logo.png', status: 'M' }] } },
  };
  const own = (path, extra) => ({ path, paths: [path], added: 0, removed: 0, ...extra });
  assert.deepEqual(runFiles(run, [{ path: 'src/back.js', undone: true, added: 3, removed: 1 }, { path: 'src/kept.js', undone: false }]), [
    own('src/back.js', { label: '되돌림', undone: true, added: 3, removed: 1 }), own('src/kept.js', { label: '' }),
    own('src/new.js', { label: '새 파일', added: 6 }), own('src/old.js', { label: '삭제', removed: 2 }), own('logo.png', { label: '' }),
  ], '목록이 끊긴 실행의 나머지 파일은 되돌리기 기록에서 가져온다');
  assert.deepEqual(runFiles({ outcome: { files: { list: [{ path: 'a.js', status: 'D', removed: 4 }] } } }), [own('a.js', { label: '삭제', removed: 4 })], '바뀐 파일의 기록이 없는 실행은 결과의 목록을 쓴다');
  const [listed, further] = runFiles({ changes: { files: [{ path: 'a.js', after: ' M' }, { path: 'b.js', after: ' M' }] }, outcome: { files: { list: [{ path: 'a.js', status: 'M', added: 1 }] } } });
  assert.deepEqual([listed.uncounted, further.uncounted], [undefined, true], '결과의 목록에서 끊긴 파일의 줄 수를 0이라고 하지 않는다');
});

// 이름을 바꾼 파일이 화면마다 두 줄, 한 줄, 새 파일 하나로 달리 보였습니다.
test('이름을 바꾼 파일은 어느 기록에서 와도 한 줄이다', () => {
  const pair = [{ path: 'src/new.js', kind: 'add', renamedFrom: 'src/old.js', same: false, added: 1, removed: 1, undone: false }, { path: 'src/old.js', kind: 'delete', renamedTo: 'src/new.js', added: 0, removed: 9, undone: false }];
  const changes = { files: [{ path: 'src/new.js', before: '', after: '??' }, { path: 'src/old.js', before: '', after: ' D' }] };
  const told = files => files.map(({ path, from, label, added, removed }) => [path, from, label, added, removed]);
  const row = ['src/new.js', 'src/old.js', '이름 바꿈', 1, 1];
  assert.deepEqual(told(runFiles({ changes }, pair)), [row], '되돌리기 기록');
  assert.deepEqual(told(runFiles({ changes, outcome: { files: { list: [{ path: 'src/new.js', status: 'R', renamedFrom: 'src/old.js', same: true, added: 0, removed: 0 }] } } })), [['src/new.js', 'src/old.js', '이름 바꿈 · 내용 같음', 0, 0]], '결과의 목록');
  assert.deepEqual(told(runFiles({ changes }, pair.map(file => ({ ...file, undone: true })))), [['src/new.js', 'src/old.js', '되돌림', 1, 1]]);
  assert.equal(runFiles({ changes }, [pair[0], { ...pair[1], undone: true }]).length, 2, '한쪽만 되돌렸으면 따로 보인다');
  const git = commitRows({ files: [{ path: 'src/new.js', after: '??', renamedFrom: 'src/old.js', same: true }, { path: 'src/old.js', after: ' D', renamedTo: 'src/new.js', same: true }, { path: 'x.js', after: ' M' }] });
  assert.deepEqual(told(openFiles(git)), [['x.js', undefined, '', undefined, undefined], ['src/new.js', 'src/old.js', '이름 바꿈 · 내용 같음', undefined, undefined]], '커밋 안 한 파일');
  // 에이전트가 셸로 옮기면 실행의 기록에는 한쪽만 있습니다.
  for (const path of ['src/new.js', 'src/old.js']) {
    const [only, ...rest] = joinPairs(runFiles({ outcome: { files: { list: [{ path, status: 'A' }] } } }), git);
    assert.deepEqual([only.path, only.paths, only.joined, rest.length], ['src/new.js', ['src/new.js', 'src/old.js'], true, 0], path);
  }
});

// macOS는 한글을 풀어 적은 이름(NFD)을 그대로 두고, Git은 모아 적습니다(NFC). 같은 파일을 두 개로 셌습니다.
test('한글 이름을 달리 적은 같은 파일은 한 파일이고, 이름은 저마다 읽은 곳의 것을 쓴다', () => {
  const [disk, git] = ['문서/할인.md'.normalize('NFD'), '문서/할인.md'.normalize('NFC')];
  assert.notEqual(disk, git);
  const files = runFiles({ changes: { files: [{ path: git, after: ' M' }] }, outcome: { files: { list: [{ path: git, status: 'M', added: 4, removed: 2 }] } } }, [{ path: disk, kind: 'modify', undone: false, added: 4, removed: 2 }]);
  assert.deepEqual(files.map(({ path, added }) => [path, added]), [[disk, 4]], '되돌리기 기록은 이 이름으로 찾는다');
  const [row, ...rest] = commitRows({ files: [{ path: git, after: ' M' }] }, { own: files });
  assert.deepEqual([row.path, row.own, rest.length], [git, true, 0], 'Git에는 Git이 적은 이름을 보낸다');
});

test('커밋 안 한 파일에는 내용을 보일 수 없는 파일도 까닭과 함께 끝에 있다', () => {
  assert.deepEqual(openFiles(commitRows({ files: [{ path: 'src/a.js', before: '', after: ' M' }], leftOut: [{ path: '.env', after: ' M', label: '비밀 파일', hidden: true }] })),
    [{ path: 'src/a.js', paths: ['src/a.js'], label: '', uncounted: true }, { path: '.env', paths: ['.env'], label: '비밀 파일', uncounted: true, hidden: true }]);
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

// 의견을 쓰는 동안 파일이 바뀌면 지난 내용을 말없이 두었습니다. 그대로 커밋하면 보지 못한 줄이 들어갔습니다.
test('의견을 쓰는 동안 바뀐 파일은 그렇다고 알리고, 새 내용을 그리기 전에는 보았다고 하지 않는다', async t => {
  let text = '@@ -1 +1,2 @@\n-old\n+new\n+two';
  const drawn = [];
  const { ui, show, heads } = mount(t, { load: async path => ({ ...patch(path, text) }), addComment() {}, removeComment() {}, drawn: (file, stamps, unseen) => drawn.push([file.path, ...stamps, unseen]) });
  const files = stamp => [row('src/a.js', { stamps: [stamp] })];
  ui.render(modelOf(files('1')));
  assert.deepEqual(drawn, [], '그리기 전에는 본 것이 없다');
  show('src/a.js');
  await settled();
  assert.deepEqual(drawn, [['src/a.js', '1', '']]);
  await heads()[0].querySelectorAll('.diff-comment-trigger')[1].click();
  heads()[0].querySelector('.diff-comment-input').value = '여기는 왜';
  text = '@@ -1 +1,3 @@\n-old\n+first\n+new\n+two';
  ui.render(modelOf(files('2'), { revision: '2' }));
  await settled();
  const notice = heads()[0].querySelector('.file-diff-notice');
  assert.match(notice.textContent, /파일이 바뀌었습니다\. 아래는 바뀌기 전 내용입니다/u);
  assert.doesNotMatch(heads()[0].querySelector('.diff-lines').textContent, /first/u);
  assert.equal(drawn.length, 1);
  await notice.querySelector('button').click();
  assert.match(heads()[0].querySelector('.diff-lines').textContent, /first/u);
  assert.equal(heads()[0].querySelector('.diff-comment-input').value, '여기는 왜', '쓰던 의견은 남는다');
  assert.equal(notice.textContent, '');
  assert.deepEqual(drawn.at(-1), ['src/a.js', '2', '']);
  text = '@@ -1 +1 @@\n-old\n+last';
  ui.render(modelOf(files('3'), { revision: '3' }));
  await settled();
  assert.equal(drawn.at(-1)[1], '2');
  await heads()[0].querySelector('.diff-comment-form .quiet-button').click();
  assert.match(heads()[0].querySelector('.diff-lines').textContent, /last/u, '의견을 그만두면 읽어 둔 새 내용을 그린다');
  assert.deepEqual(drawn.at(-1), ['src/a.js', '3', '']);
});

// 화면 밖에서 그린 것도 본 것으로 적었습니다.
test('그린 파일은 화면이 앞에 있고 머리나 줄이 보이는 자리에 들어온 뒤에 한 번만 보았다고 한다', async t => {
  let front = true;
  let behind = 0;
  let text = '@@ -1 +1 @@\n-old\n+new';
  const drawn = [];
  const { ui, show, outside, scroll } = mount(t, { load: async path => patch(path, text), front: () => front, behind() { behind += 1; }, drawn: (file, stamps) => drawn.push([file.path, stamps[0]]) });
  const files = stamp => ['a', 'b'].map(name => row(`src/${name}.js`, { stamps: [stamp, ''] }));
  outside.add('src/b.js');
  ui.render(modelOf(files('1')));
  show('src/a.js', 'src/b.js');
  await settled();
  assert.deepEqual(drawn, [['src/a.js', '1']], '아래에 있는 파일은 읽어 두었을 뿐이다');
  assert.deepEqual(ui.paths(), ['src/a.js']);
  scroll('src/b.js', true);
  assert.deepEqual(drawn.at(-1), ['src/b.js', '1']);
  scroll('src/b.js', false);
  scroll('src/b.js', true);
  assert.equal(drawn.length, 2);
  front = false;
  text = '@@ -1 +1 @@\n-old\n+newer';
  ui.render(modelOf(files('2'), { revision: '2' }));
  assert.deepEqual(ui.paths({ reading: true }), [], '가려진 화면은 곧 보일 것이 없다');
  await settled();
  assert.deepEqual([drawn.length, ui.paths()], [2, []]);
  assert.ok(behind > 0, '보이지 못했으면 수를 다시 센다');
  front = true;
  ui.look();
  assert.deepEqual(drawn.slice(2), [['src/a.js', '2'], ['src/b.js', '2']]);
  assert.deepEqual(ui.paths(), ['src/a.js', 'src/b.js']);
});

// 실행 권한만 바뀐 파일은 빈 칸이었고, 빈 새 파일은 '+1'과 '@@ -0,0 +1,0 @@'였습니다.
test('권한만 바뀐 파일과 빈 파일은 머리의 한 마디가 전부이고, 볼 수 없는 파일로 적지 않는다', async t => {
  const drawn = [];
  const texts = {
    'run.sh': 'diff --git a/run.sh b/run.sh\nold mode 100644\nnew mode 100755', 'blank.txt': '--- /dev/null\n+++ b/blank.txt', 'gone.txt': 'diff --git a/gone.txt b/gone.txt\ndeleted file mode 100644\nindex e69de29..0000000',
    'both.sh': 'diff --git a/both.sh b/both.sh\nold mode 100644\nnew mode 100755\n--- a/both.sh\n+++ b/both.sh\n@@ -1 +1 @@\n-old\n+new',
  };
  const { ui, show, heads } = mount(t, { load: async path => patch(path, texts[path]), drawn: (file, stamps, unseen) => drawn.push(unseen) });
  ui.render(modelOf(Object.keys(texts).map(path => row(path, { added: undefined, removed: undefined, uncounted: true, stamps: ['1', ''] }))));
  show(...Object.keys(texts));
  await settled();
  const told = heads().map(head => [head.querySelector('.file-diff-facts').textContent, head.querySelector('.file-diff-body').children.length > 0]);
  assert.deepEqual(told, [['실행 권한만 바뀜', false], ['빈 파일', false], ['빈 파일', false], ['실행 권한 바뀜+1−1', true]]);
  assert.equal(heads()[0].querySelector('.file-label').title, '내용은 그대로이고 실행 권한만 바뀌었습니다.');
  assert.deepEqual(drawn, ['', '', '', '']);
});

test('다시 읽지 못한 파일은 지난 내용이라고 알리고, 다시 부르면 지금 것을 그린다', async t => {
  let broken = false;
  const drawn = [];
  const { ui, show, heads } = mount(t, { load: async path => { if (broken) throw Error('끊김'); return patch(path); }, drawn: (file, stamps) => drawn.push(stamps[0]) });
  const files = stamp => [row('src/a.js', { stamps: [stamp] })];
  ui.render(modelOf(files('1')));
  show('src/a.js');
  await settled();
  broken = true;
  ui.render(modelOf(files('1'), { revision: '2' }));
  await settled();
  const notice = heads()[0].querySelector('.file-diff-notice');
  assert.equal(notice.textContent, '', '파일이 그대로면 보이는 것이 지금 내용이다');
  ui.render(modelOf(files('2'), { revision: '3' }));
  await settled();
  assert.match(notice.textContent, /다시 불러오지 못했습니다/u);
  assert.deepEqual(drawn, ['1']);
  broken = false;
  await notice.querySelector('button').click();
  await settled();
  assert.equal(notice.textContent, '');
  assert.deepEqual(drawn, ['1', '2'], '내용이 같아도 지금 상태를 보았다');
});

test('내용 없이 이름만 바뀐 파일과 내용을 볼 수 없는 파일은 머리 한 줄이 전부다', async t => {
  const drawn = [];
  const { ui, show, heads, calls, near } = mount(t, { load: async path => ({ path, kind: 'binary', content: '' }), drawn: (file, stamps, unseen) => drawn.push([file.path, stamps.length, unseen]) });
  const same = row('src/b.js', { paths: ['src/b.js', 'src/a.js'], from: 'src/a.js', same: true, label: '이름 바꿈 · 내용 같음', stamps: ['1', '-1'] });
  ui.render(modelOf([same, row('src/data.bin', { label: '새 파일', stamps: ['1'] }), row('.env', { label: '비밀 파일', hidden: true, stamps: [''] })]));
  assert.deepEqual(near.map(item => item.dataset.path), ['src/data.bin'], '읽을 것이 없는 파일은 묻지 않는다');
  show('src/data.bin');
  await settled();
  assert.deepEqual(calls, [['load', 'src/data.bin']]);
  assert.deepEqual(heads().map(head => head.querySelector('.file-diff-body').children.length), [0, 0, 0]);
  assert.deepEqual(heads().map(head => head.querySelector('.file-diff-facts').querySelectorAll('.file-label').map(label => label.textContent)), [['이름 바꿈 · 내용 같음'], ['새 파일', '볼 수 없는 파일'], ['비밀 파일']]);
  assert.match(heads()[0].querySelector('.file-label').title, /src\/a\.js에서 이름을 바꿨습니다/u);
  assert.deepEqual(drawn, [['src/b.js', 2, ''], ['.env', 1, ''], ['src/data.bin', 1, 'binary']]);
});

test('확인이 필요한 파일은 머리와 목록에 그렇게 적고, 제목 아래의 수를 누르면 그 파일로 간다', async t => {
  const { ui, $, heads } = mount(t);
  const check = '에이전트가 바꿨다는 기록이 없습니다.';
  const files = ['a', 'b', 'c', 'd'].map(name => row(`src/${name}.js`, name > 'b' ? { group: 'check', check } : { group: 'ready' }));
  ui.render(modelOf(files, { line: { total: 5, parts: [{ key: 'ready', text: '2개 커밋 가능' }, { key: 'check', text: '2개 확인 필요' }, { key: 'secret', text: '1개 비밀 파일' }] } }));
  assert.equal($('changes-line').textContent, '5개 중 2개 커밋 가능 · 2개 확인 필요 · 1개 비밀 파일');
  const marked = root => root.querySelectorAll('.is-check').map(item => [item.textContent, item.title]);
  assert.deepEqual(marked(heads()[2]), [['확인 필요', check]]);
  assert.deepEqual(marked(heads()[0]), []);
  assert.equal(marked($('changes-list')).length, 2);
  const [, jump, ...rest] = $('changes-line').querySelectorAll('button');
  assert.deepEqual([jump.textContent, rest.length], ['2개 확인 필요', 0], '목록에 없는 파일의 수는 누를 수 없다');
  heads().forEach((head, at) => { head.getBoundingClientRect = () => ({ top: at === 2 && head.now ? 0 : at * 100, height: 0 }); });
  await jump.click();
  assert.equal(at(), heads()[2].querySelector('.file-diff-name'));
});

// 화면 전체의 누름 지킴이가 막는 것은 하는 일이 바뀐 버튼입니다. 읽는 자리만 옮기는 것은 다른 것을 누른 바로 뒤에도, 다시 그린 뒤에도 받습니다.
test('파일 목록과 범위, 제목 아래의 수는 가까이 있는 것을 잇따라 눌러도 모두 받고, 이어진 누름이 커밋을 누르지는 못한다', t => {
  const { ui, $ } = mount(t);
  const files = ['a', 'b', 'c', 'd'].map(name => row(`src/${name}.js`, { group: name > 'b' ? 'check' : 'ready' }));
  const draw = ready => ui.render(modelOf(files, { line: { total: 4, parts: [{ key: 'ready', text: `${ready}개 커밋 가능` }, { key: 'check', text: `${4 - ready}개 확인 필요` }] }, scopes: [{ id: 'run', label: '이 실행 4', pressed: true }, { id: 'all', label: '커밋 안 한 파일 4', pressed: false }] }));
  draw(2);
  const guard = pressGuard();
  let time = 1000;
  const press = (target, y = 50) => { time += 120; return !guard.ignore({ type: 'click', target, isTrusted: true, detail: 1, clientX: 50, clientY: y, pointerType: 'touch', timeStamp: time }); };
  const buttons = id => $(id).querySelectorAll('button');
  for (const [at, item] of buttons('changes-list').entries()) assert.ok(press(item, 50 + at * 28), item.textContent);
  for (const item of [...buttons('changes-scopes'), $('changes-wrap'), $('changes-files-toggle'), $('changes-info-toggle')]) assert.ok(press(item), item.textContent);
  assert.ok(press(buttons('changes-line')[1]));
  draw(3);
  assert.ok(press(buttons('changes-line')[1]), '수가 바뀌어 다시 그린 버튼');
  assert.equal(press(buttons('changes-actions').at(-1)), false);
});

// 휴대폰에서 파일이 50개를 넘으면 보이는 파일만 더해 실제보다 적은 줄 수를 적었습니다.
test('목록이 끊겨 줄 수를 모르는 파일이 있으면 실행의 결과가 센 합을 적고, 그것도 없으면 적지 않는다', t => {
  const { ui, $ } = mount(t);
  const files = [row('src/a.js', { added: 3, removed: 2 }), row('src/b.js', { added: 0, removed: 0, uncounted: true })];
  ui.render(modelOf(files, { totals: { added: 64, removed: 60 } }));
  assert.equal($('changes-counts').textContent, '+64−60');
  ui.render(modelOf(files));
  assert.equal($('changes-counts').textContent, '');
  ui.render(modelOf(files.slice(0, 1), { partial: true, totals: { added: 64, removed: 60 } }));
  assert.equal($('changes-counts').textContent, '+64−60', '목록에 없는 파일이 있어도 그렇다');
});

test('의견을 남기는 +는 줄 번호와 내용을 가리지 않고, 손가락으로는 줄을 눌러야 나타난다', async t => {
  installDom(t);
  const [frame] = diffBody(patch('src/a.js'), { onAddComment() {} });
  const body = frame.querySelector('.diff-lines');
  const [, first, second] = body.querySelectorAll('.diff-line');
  await body.dispatch('click', { target: first });
  await body.dispatch('click', { target: second });
  assert.deepEqual([first, second].map(line => line.classList.contains('is-picked')), [false, true], '한 줄에만 둔다');
  const rule = css.match(/\n\.diff-comment-trigger \{[^}]*\}/u)[0];
  assert.match(rule, /inset: 1px auto auto calc\(var\(--diff-no-w\) - 4px\);/, '번호의 오른쪽 여백에서 시작한다');
  assert.match(rule, /width: calc\(1ch \+ 8px\);/, '기호 칸에서 끝난다');
  assert.match(css, /@media \(hover: none\) \{\n  \.diff-line:not\(\.is-picked\) \.diff-comment-trigger:not\(:focus-visible\) \{ opacity: 0; pointer-events: none; \}/);
});

test('머리 줄은 무엇을 한 변경인지 먼저 말하고, 파일 수와 줄 수, 검토한 수는 그 아래에 적는다', async t => {
  const { ui, $, calls } = mount(t);
  ui.render(modelOf([row('src/a.js', { added: 3, removed: 2 }), row('src/b.js', { added: 9, removed: 1 }), row('src/c.js', { added: 5, removed: 5, undone: true })]));
  assert.deepEqual([$('changes-title').textContent, $('changes-title').title, $('changes-total').textContent], ['할인 계산 고치기', '할인 계산 고치기', '파일 3개']);
  assert.ok(!$('changes-title').parentElement.children[1].contains($('changes-title')) && ['changes-total', 'changes-counts', 'changes-review'].every(id => $('changes-title').parentElement.children[1].contains($(id))), '수는 모두 둘째 줄에 있다');
  assert.equal($('changes-counts').textContent, '+12−3', '되돌린 파일은 세지 않는다');
  assert.deepEqual($('changes-actions').querySelectorAll('button').map(item => [item.textContent, item.className]), [['되돌리기', 'quiet-button'], ['커밋할 파일 고르기', 'primary']]);
  const menu = $('changes-menu');
  await menu.dispatch('beforetoggle', { newState: 'open' });
  const [wrap, info, ...rest] = menu.querySelectorAll('button');
  assert.deepEqual([wrap.textContent, info.textContent, rest.length], ['줄바꿈 켜기', '실행 정보 보기', 0], '보이는 버튼은 목록에 되풀이하지 않는다');
  await info.click();
  assert.equal($('changes-info').hidden, false, '실행 정보는 메뉴에서 편다');
  await menu.dispatch('beforetoggle', { newState: 'open' });
  assert.equal(menu.querySelectorAll('button')[1].textContent, '실행 정보 접기');
  ui.render(modelOf([row('src/a.js', { added: 0, removed: 4 })]));
  assert.equal($('changes-counts').textContent, '−4', '0줄은 적지 않는다');
});

// 휴대폰에서 되돌리기가 ⋯ 안에 숨어 있었고, 커밋은 엄지가 닿지 않는 맨 위에 있었습니다.
test('휴대폰에서는 되돌리기와 커밋이 아래 띠에 있고, 나머지 일은 ⋯ 안에 있다', async t => {
  const { ui, $, view, calls, turn } = mount(t, { phone: true });
  const redo = { id: 'redo', label: '되돌리기 취소' };
  const model = modelOf([row('src/a.js')], { review: '검토 5/5 통과' });
  ui.render({ ...model, actions: [model.actions[0], redo, model.actions[1]] });
  const foot = $('changes-foot');
  const buttons = () => $('changes-actions').querySelectorAll('button').map(item => item.dataset.action);
  assert.equal(foot.previousElementSibling ?? view.children.at(-2), $('changes-body'), '파일들 아래에 있다');
  assert.deepEqual([foot.hidden, foot.children, buttons()], [false, [$('changes-actions'), $('changes-state')], ['undo', 'commit']]);
  const send = () => $('changes-actions').querySelector('.primary');
  assert.deepEqual([send().textContent, send().getAttribute('aria-label')], ['커밋…', '커밋할 파일 고르기'], '좁은 띠에는 짧게 적고 읽을 때는 다 읽는다');
  assert.deepEqual([$('changes-review').hidden, $('changes-review').textContent], [false, '검토 5/5 통과'], '검토 결과는 제목 아래에 남는다');
  const menu = $('changes-menu');
  await menu.dispatch('beforetoggle', { newState: 'open' });
  const [, , other, ...rest] = menu.querySelectorAll('button');
  assert.deepEqual([other.textContent, other.className, rest.length], ['되돌리기 취소', 'msg-action-btn is-apart', 0]);
  await other.click();
  await $('changes-actions').querySelectorAll('button')[0].click();
  assert.deepEqual(calls, [['act', 'redo'], ['act', 'undo']]);
  $('changes-actions').querySelector('.primary').focus();
  turn(false);
  assert.deepEqual([foot.hidden, foot.children.length, buttons(), at().dataset.action], [true, 0, ['undo', 'redo', 'commit'], 'commit'], '넓히면 머리 줄로 돌아가고 초점도 따라간다');
  assert.deepEqual([send().textContent, send().getAttribute('aria-label')], ['커밋할 파일 고르기', null]);
  const bar = $('changes-actions').parentElement.children;
  assert.deepEqual(bar.slice(bar.indexOf($('changes-actions'))).slice(0, 3), [$('changes-actions'), $('changes-state'), $('changes-expand')]);
  turn(true);
  for (const id of ['commit', 'all']) {
    ui.render({ ...model, actions: [model.actions[0], redo, { ...model.actions[1], id, primary: false }] });
    assert.deepEqual([buttons(), $('changes-actions').querySelector('.primary')], [['undo', id], null], '통과하지 못한 결과에서는 보통 버튼이지만 자리는 그대로다');
  }
  ui.render({ ...model, actions: [], state: '커밋함 a1b2c3d', done: true });
  assert.equal(foot.hidden, false, '커밋한 말이 버튼의 자리를 지킨다');
  ui.render({ ...model, actions: [], state: '' });
  assert.equal(foot.hidden, true, '할 일이 없으면 자리를 비운다');
  const rules = css.slice(css.indexOf(`@media (max-width: ${panelWidths.changesNarrow}px) {\n  .changes-bar`));
  assert.match(rules, /\.changes-foot:not\(\[hidden\]\) \{[^}]*grid-template-columns: minmax\(max-content, 1fr\) 2fr;[^}]*gap: 16px;[^}]*safe-area-inset-bottom/u);
  assert.match(rules, /\.changes-foot > \.changes-actions > button \{[^}]*min-height: var\(--touch-h\);/u);
});

// 회색 작은 글씨로 '커밋 안 한 파일에서 볼 수 있다'고만 적혀 있어, 읽지도 찾아가지도 못했습니다.
test('실행 전부터 있던 변경이 함께 커밋되면 파일 이름을 대고, 그 자리에서 합친 내용을 보러 간다', async t => {
  const { ui, $, calls } = mount(t, { whole: path => calls.push(['whole', path]) });
  const warning = { text: 'a.js에 이 실행 전부터 있던 변경이 있습니다. 커밋하면 함께 들어갑니다.', label: '합친 내용 보기', path: 'src/a.js' };
  ui.render(modelOf([row('src/a.js')]));
  const box = $('changes-warning');
  assert.equal(box.hidden, true);
  ui.render(modelOf([row('src/a.js')], { warning }));
  assert.deepEqual([box.hidden, box.getAttribute('role'), box.children.map(item => item.tagName), box.querySelector('p').textContent, box.querySelector('button').textContent], [false, 'note', ['SVG', 'P', 'BUTTON'], warning.text, warning.label]);
  await box.querySelector('button').click();
  assert.deepEqual(calls.filter(([name]) => name === 'whole'), [['whole', 'src/a.js']]);
  ui.render(modelOf([row('src/a.js')], { key: 'r:b' }));
  assert.equal(box.hidden, true);
  assert.match(css, /\n\.changes-warning \{[^}]*background: var\(--amber-wash\); color: var\(--ink\); font-size: var\(--font-sm\);/u, '글은 13px 본문 색이다');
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
  assert.match(css, /\.changes-actions > :is\(\.primary, \[data-action="commit"\], \[data-action="all"\]\) \{[^}]*min-width: 116px;/, '일부만 커밋해 버튼의 말이 짧아져도, 커밋이 보통 버튼이어도 자리는 그대로다');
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

test('휴대폰에서 아래로 읽는 동안에는 탭 줄이 자리를 내주고, 위로 올리거나 다른 실행을 열면 돌아온다', async t => {
  const frame = globalThis.requestAnimationFrame;
  globalThis.requestAnimationFrame = run => run();
  t.after(() => { globalThis.requestAnimationFrame = frame; });
  const { ui, $, view } = mount(t, { phone: true });
  ui.render(modelOf([row('src/a.js')]));
  const body = $('changes-body');
  Object.assign(body, { scrollHeight: 1600, clientHeight: 600 });
  const at = async (...tops) => { for (const top of tops) { body.scrollTop = top; await body.dispatch('scroll'); } return view.classList.contains('is-reading-down'); };
  assert.deepEqual([await at(100), await at(119), await at(120)], [false, false, true], '조금 내린 것으로는 바뀌지 않는다');
  assert.deepEqual([await at(400), await at(377), await at(376)], [true, true, false], '24px을 올려야 돌아온다');
  assert.deepEqual([await at(399), await at(400)], [false, true]);
  assert.equal(await at(1000, 1040, 1000), true, '끝에서 튕겨 돌아온 것은 올린 것이 아니다');
  assert.equal(await at(0), false);
  assert.equal(await at(890), false, '아래에 남은 것이 적으면 비키지 않는다');
  await at(0, 500);
  ui.render(modelOf([row('src/b.js')], { key: 'r:b' }));
  assert.deepEqual([view.classList.contains('is-reading-down'), body.scrollTop], [false, 0]);
  const rules = css.slice(css.indexOf(`@media (max-width: ${panelWidths.changesNarrow}px) {\n  .changes-bar`));
  assert.match(rules, /\.changes-view\.is-reading-down:not\(\[hidden\]\)\) > \.studio-head:not\(:has\(:focus-visible\)\) \{ margin-block-start: calc\(-1px - var\(--head-h\)\); \}/u, '키보드로 탭에 가면 보인다');
});

// 의견 버튼의 누르는 자리가 줄 밖으로 4px 나와 코드 칸이 세로로도 굴렀고, 휴대폰의 첫 스와이프는 그 4px에 쓰였습니다.
test('코드 칸은 옆으로만 굴러 세로 스와이프를 가로채지 않는다', () => {
  assert.match(css, /\n\.diff-lines \{[^}]*overflow: auto hidden;/u);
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
test('코드 80자가 들어가지 않으면(700px 아래) 스스로 줄을 바꾸고, 사용자가 정한 것은 지키며, 버튼이 켰는지를 말한다', async t => {
  const { ui, $, view } = mount(t);
  const files = Array.from({ length: 5 }, (_, i) => row(`src/${i}.js`));
  const wide = (width, model) => { $('changes-body').offsetWidth = width; $('changes-files').offsetWidth = 240; ui.render(model); return view.classList.contains('is-wrapped'); };
  const told = () => [$('changes-wrap-state').textContent, $('changes-wrap').getAttribute('aria-pressed')];
  assert.equal(wide(700, modelOf(files.slice(0, 2))), false);
  assert.deepEqual(told(), ['끔', 'false']);
  assert.equal(wide(699, modelOf(files.slice(0, 2))), true);
  assert.deepEqual(told(), ['켬', 'true']);
  assert.equal(wide(860, modelOf(files.slice(0, 2))), false);
  assert.equal(wide(930, modelOf(files)), true, '파일 목록이 옆에 있으면 그만큼 좁다');
  assert.equal(wide(1080, modelOf(files)), false);
  await $('changes-wrap').click();
  assert.equal(view.classList.contains('is-wrapped'), true);
});

// 짝지은 기기에서는 파일 하나를 읽을 때마다 Mac에 확인 창이 뜹니다. 화면을 여는 것만으로 파일 수만큼 물었습니다.
test('짝지은 기기에서는 내용 보기를 누른 파일만, 하나씩 불러온다', async t => {
  const answers = [];
  const { ui, calls, near, heads } = mount(t, { asks: () => true, load: path => new Promise((resolve, reject) => { answers.push({ done: () => resolve(patch(path)), refuse: () => reject(Error('Mac에서 허용하지 않았습니다.')) }); }) });
  const files = ['a', 'b', 'c'].map(name => row(`src/${name}.js`, { stamps: ['1'] }));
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
  ui.render(modelOf(files.map(file => ({ ...file, stamps: ['2'] })), { revision: '3' }));
  assert.equal(calls.length, 2);
  assert.match(heads()[0].textContent, /내용을 연 뒤에 파일이 바뀌었습니다/u, '지난 내용을 지금 것처럼 두지 않는다');
  assert.equal(ask(0).textContent, '내용 보기');
  await ask(0).click();
  answers.at(-1).done();
  await settled();
  ui.render(modelOf(files.map(file => ({ ...file, stamps: [''] })), { revision: '4' }));
  assert.match(heads()[0].textContent, /내용을 연 뒤에 커밋했거나 되돌린 파일입니다/u, '커밋한 파일을 바뀌었다고 하지 않는다');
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
  ui.render(modelOf([], { count: '바뀐 파일 없음', actions: [], note: '이 실행은 파일을 바꾸지 않았습니다.' }));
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

// 한 글자만 달라진 줄도 줄 전체가 같은 색이라 무엇이 바뀌었는지 눈으로 견주어야 했습니다.
test('뺀 줄과 더한 줄이 짝을 이루면 달라진 낱말만 더 진하게 하고, 거의 다 다르거나 긴 줄은 그대로 둔다', t => {
  installDom(t);
  const marked = (before, after) => (changedPart(before, after) || []).map(([from, to], side) => [before, after][side].slice(from, to));
  assert.deepEqual(marked('const rate = 0.1;', 'const rate = 0.15;'), ['1', '15'], '낱말을 가르지 않는다');
  assert.deepEqual(marked('쿠폰을 쓰면 할인', '쿠폰이 쓰면 할인'), ['쿠폰을', '쿠폰이']);
  assert.deepEqual(marked('total(cart)', 'total(cart, coupon)'), ['', ', coupon'], '더하기만 했으면 한쪽만 표시한다');
  assert.deepEqual(marked('  label: "👩‍💻 일"', '  label: "👨‍💻 일"'), ['👩‍💻', '👨‍💻'], '그림 글자를 반으로 나누지 않는다');
  assert.deepEqual([marked('return a;', 'throw new Error("없음");'), marked('같은 줄', '같은 줄'), marked('a'.repeat(300) + ' b' + ' c'.repeat(60), 'a'.repeat(300) + ' d' + ' c'.repeat(60))], [[], [], []]);
  const marks = (...rows) => diffBody(patch('src/a.js', ['@@ -1,9 +1,9 @@', ...rows].join('\n')))[0].querySelectorAll('.diff-line').flatMap(line => line.querySelectorAll('.diff-mark').map(mark => [line.className.split(' ')[1], mark.tagName, mark.textContent]));
  assert.deepEqual(marks(' keep', '-price = 10', '-count = 1', '+price = 12', '+count = 2', ' keep'), [['is-del', 'MARK', '10'], ['is-del', 'MARK', '1'], ['is-add', 'MARK', '12'], ['is-add', 'MARK', '2']]);
  assert.deepEqual(marks('-price = 10', '+price = 12', '+count = 2'), [], '수가 다르면 어느 줄이 짝인지 모른다');
  const many = Array.from({ length: 300 }, (_, i) => [`-price = ${i}0`, `+price = ${i}5`, ' keep']).flat();
  assert.equal(marks(...many).length, 400, '파일 하나에서 200쌍까지만 견준다');
  const [frame] = diffBody(patch('src/a.js', '@@ -1 +1 @@\n-price = 10\n+price = 12'));
  assert.deepEqual(frame.querySelectorAll('.diff-text').map(text => text.textContent), ['1행', 'price = 10', 'price = 12'], '글은 그대로다');
  for (const [side, token] of [['', 'add'], ['.is-del > .diff-text > ', 'del']]) assert.ok(css.includes(`${side}.diff-mark { ${side ? '' : 'border-radius: 2px; '}background: var(--diff-${token}-mark);`), token);
  assert.equal(css.match(/--diff-(?:add|del)-mark: rgba/gu).length, 6, '밝은 화면과 두 어두운 화면에 모두 있다');
});

test('코드는 13px에 줄 높이 21px이고, 한 줄이 들어와야 본 것이다', () => {
  assert.match(css, /\n\.diff-lines \{[^}]*font: 13px\/21px var\(--mono\);/u);
  assert.match(readFileSync(new URL('../public/changes-ui.js', import.meta.url), 'utf8'), /const seenHeight = 21;/u);
});

// 바꾼 줄의 나머지가 왼쪽 끝에서 시작해 다른 줄로 읽혔습니다.
test('바꾼 줄의 둘째 줄은 그 줄이 들여 쓴 자리에서 14px 더 들어가고, 구간 머리는 한 줄이다', t => {
  installDom(t);
  const texts = ['keep', '  two', '   three', '\ttab', '\t\t\t\tdeep', '    '];
  const [frame] = diffBody(patch('src/a.js', ['@@ -1,6 +1,6 @@ function total() {', ...texts.map(text => ' ' + text)].join('\n')));
  assert.deepEqual(frame.querySelectorAll('.diff-text').map(item => item.className.replace('diff-text', '').trim()), ['', '', 'in-2', 'in-2', 'in-4', 'in-12', 'in-4']);
  assert.match(css, /\n\.is-wrapped \.diff-text \{ --in: 0ch; padding-inline-start: calc\(var\(--in\) \+ 14px\); text-indent: calc\(-1 \* var\(--in\) - 14px\);/u);
  for (const step of [2, 4, 6, 8, 10, 12]) assert.ok(css.includes(`.is-wrapped .diff-text.in-${step} { --in: ${step}ch; }`), String(step));
  assert.match(css, /\.is-wrapped \.is-hunk > \.diff-text \{[^}]*text-overflow: ellipsis; white-space: nowrap; \}/u);
});

// 줄인 이름이 칸의 가운데에서 시작하고, 끝이 다른 비슷한 이름들이 같아 보였습니다.
test('긴 이름은 왼쪽 끝에서 시작하고 가운데가 줄며, 휴대폰에서는 폴더가 둘째 줄로 내려간다', t => {
  const { ui, heads } = mount(t);
  ui.render(modelOf([row('src/menu/overflow-menu-variant-1.module.css'), row('문서/할인 안내.md'.normalize('NFD')), row('a.js')]));
  const told = head => { const [name, dir] = head.querySelector('.file-path').children; return [name.children.map(piece => piece.textContent), dir?.textContent]; };
  assert.deepEqual(heads().map(told), [[['overflow-menu-variant', '-1.module.css'], 'src/menu'], [['할인 안내.md'], '문서'.normalize('NFD')], [['a.js'], undefined]].map(([pieces, dir]) => [pieces.length > 1 ? [pieces.join('').slice(0, -14), pieces.join('').slice(-14)] : pieces, dir]), '끝의 글자는 늘 남긴다');
  assert.equal(heads()[0].querySelector('.file-path').title, 'src/menu/overflow-menu-variant-1.module.css');
  assert.match(css, /\.file-path-name > :first-child \{[^}]*text-overflow: ellipsis; \}\n\.file-path-name > \* \+ \* \{ flex: none; \}/);
  assert.doesNotMatch(css.match(/\.file-path-name[^{]*\{[^}]*\}/gu).join(''), /rtl/, '이름의 앞이 잘리지 않는다');
  assert.match(css, /@media \(max-width: 640px\) \{\n  \.changes-bar[\s\S]*?\.file-diff-name > \.file-path \{ flex-wrap: wrap; row-gap: 0; \}/);
});

test('폭과 접는 기준은 스크립트와 styles.css가 같은 값을 쓴다', () => {
  const { panelMax, filesBeside, changesNarrow, shortBar } = panelWidths;
  assert.ok(css.includes(`끌어서 좁힌 패널(shortBar ${shortBar}px 미만)`));
  assert.ok(css.includes(`body.reads-changes:not([data-inspector-w]) .layout { --inspector-width: ${panelMax}px; }`));
  assert.ok(css.includes(`@container changes (min-width: ${filesBeside}px) {`));
  assert.match(css.slice(css.indexOf(`@media (max-width: ${changesNarrow}px) {\n  .changes-bar`)), /#changes-files-toggle:not\(\[hidden\]\) \{ display: flex;/);
});

// 1440px 창에서 패널을 368px로 좁히면 '크게 보기'가 패널 밖으로 나갔습니다.
test('좁힌 패널에서는 커밋을 짧게 적고, 그래도 모자라면 버튼들이 한꺼번에 아랫줄로 내려간다', t => {
  let resized;
  const before = globalThis.ResizeObserver;
  globalThis.ResizeObserver = class { constructor(run) { resized = run; } observe() {} disconnect() {} };
  t.after(() => { globalThis.ResizeObserver = before; });
  const { ui, $, view } = mount(t);
  ui.render(modelOf([row('src/a.js')]));
  const commit = () => $('changes-actions').querySelector('.primary');
  const widths = [[panelWidths.shortBar, '커밋할 파일 고르기'], [panelWidths.shortBar - 1, '커밋…'], [368, '커밋…'], [631, '커밋할 파일 고르기']];
  for (const [width, text] of widths) {
    $('changes-body').offsetWidth = width;
    resized();
    assert.deepEqual([commit().textContent, view.classList.contains('is-tight')], [text, width < panelWidths.shortBar], String(width));
    assert.equal(commit().getAttribute('aria-label') || commit().textContent, '커밋할 파일 고르기', '읽어 주는 이름은 그대로다');
  }
  const tools = $('changes-actions').parentElement;
  assert.equal(tools.className, 'changes-tools');
  assert.deepEqual(['changes-actions', 'changes-state', 'changes-expand', 'changes-more'].map(id => $(id).parentElement === tools), [true, true, true, true]);
  assert.match(css, /\n\.changes-bar \{ flex-wrap: wrap;/u);
  assert.match(css, /\n\.changes-tools \{ flex: none;[^}]*max-width: 100%;/u);
  assert.match(css, /\n\.changes-actions \{[^}]*flex-wrap: wrap;/u);
  assert.match(css, /\n\.is-tight \.changes-tools > \.changes-state, \.is-tight \.changes-actions > :is\(\.primary, \[data-action="commit"\], \[data-action="all"\]\) \{ min-width: 72px; \}/u, '커밋한 말이 버튼과 같은 폭이다');
});

// 390px에서는 줄 수가 커밋 버튼 밑으로 들어가 '−3007'의 끝이 가려졌습니다.
test('제목은 한 줄로 줄고, 그 아래의 수는 자리가 모자라면 통째로 비킨다', () => {
  const rule = name => css.match(new RegExp(`\\n\\.${name} \\{([^}]*)\\}`, 'u'))[1];
  assert.ok(rule('changes-heading').includes('flex: 1 1 88px; min-width: 0;'), '줄어드는 것은 버튼이 아니라 제목 칸이다');
  for (const part of ['font-size: var(--font-md)', 'text-overflow: ellipsis', 'white-space: nowrap', 'overflow: hidden']) assert.ok(rule('changes-bar h2').includes(part), part);
  for (const part of ['flex-wrap: wrap', 'height: 18px', 'line-height: 18px', 'overflow: hidden']) assert.ok(rule('changes-facts').includes(part), part);
  assert.match(css, /\.changes-facts > span \{ flex: none; white-space: nowrap; \}/u);
});

test('패널이 대화를 덮으면 대화의 변경 표시가 그 위로 비치지 않는다', () => {
  assert.ok(css.includes(':is(.show-inspector, .show-rooms) .chat-diff-rail { z-index: auto; }'));
});
