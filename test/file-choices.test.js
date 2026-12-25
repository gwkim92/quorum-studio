// 되돌리거나 커밋할 파일 고르기: 내가 쓴 것을 모르고 지우거나 커밋하지 않게 하는 규칙을 확인한다.
import { readFileSync } from 'node:fs';
import test from 'node:test';
import assert from 'node:assert/strict';
import {
  changeTotal, commitChoices, commitCounts, commitLine, commitMax, commitMessage, commitRows, commitText, createFilePicker, finishedTitles, undoChoices, wholeRunChoice,
} from '../public/diff-review-ui.js';
import { pressGuard } from '../public/press-guard.js';
import { button, installDom, node } from './fixtures/mini-dom.js';

const file = (path, extra) => ({ path, kind: 'modify', undone: false, touched: true, maybeMine: false, changedSince: false, added: 2, removed: 1, ...extra });
const rows = choice => choice.groups.flatMap(group => group.files.map(({ path, checked, disabled }) => [path, checked, disabled]));

test('되돌리기는 에이전트가 바꾼 파일만 골라 두고, 내가 바꿨을 수 있는 파일은 따로 보인다', () => {
  const choice = undoChoices({ files: [file('src/cart.js'), file('docs/memo.md', { maybeMine: true, touched: false }), file('src/new.js', { kind: 'add' }), file('src/old.js', { undone: true })] });
  assert.deepEqual(rows(choice), [['docs/memo.md', false, false], ['src/cart.js', true, false], ['src/new.js', true, false]]);
  assert.deepEqual(choice.groups.map(group => group.title), ['내가 바꿨을 수 있는 파일', '이 실행이 바꾼 파일'], '골라 두지 않은 파일이 긴 목록 아래에 묻히지 않는다');
  assert.match(choice.groups[1].files[1].label, /되돌리면 삭제/u, '새 파일은 되돌리면 지워진다고 알린다');
  assert.match(choice.lead, /되돌리기 취소/u);
});

test('실행 뒤에 다시 바뀐 파일은 고를 수 없고 까닭을 적는다', () => {
  const [row] = undoChoices({ files: [file('src/cart.js', { changedSince: true })] }).groups[1].files;
  assert.equal(row.checked, false);
  assert.equal(row.disabled, true);
  assert.match(row.note, /다시 바뀌어/u);
});

test('이름을 바꾼 파일은 되돌릴 때도 한 줄이고 두 이름을 함께 되돌린다', () => {
  const pair = (old, fresh) => undoChoices({ files: [file('new.md', { kind: 'add', renamedFrom: 'old.md', same: true, ...fresh }), file('old.md', { kind: 'delete', renamedTo: 'new.md', ...old }), file('src/a.js')] });
  const [renamed, ...rest] = pair({ maybeMine: true }).groups[1].files;
  assert.deepEqual([renamed.paths, renamed.checked, renamed.label, rest.map(({ path }) => path)], [['new.md', 'old.md'], true, '이름 바꿈 · 내용 같음', ['src/a.js']]);
  assert.match(renamed.note, /old\.md에서 이름을 바꿨습니다/u);
  assert.deepEqual(rows(pair({ maybeMine: true }, { maybeMine: true })).map(([, checked]) => checked), [false, true]);
});

test('이름을 바꾼 파일의 한쪽을 되돌릴 수 없으면 두 줄로 두고, 남은 쪽을 고르면 어떻게 되는지 알린다', () => {
  const choice = undoChoices({ files: [file('new.md', { kind: 'add', renamedFrom: 'old.md' }), file('old.md', { kind: 'delete', renamedTo: 'new.md', changedSince: true }), file('src/a.js')] });
  assert.deepEqual(rows(choice).slice(0, 2), [['new.md', false, false], ['old.md', false, true]]);
  assert.match(choice.warn(['new.md', 'src/a.js']), /어느 이름으로도 남지 않습니다/u);
  assert.equal(choice.warn(['src/a.js']), '');
});

test('터미널에서 이미 돌려놓은 파일은 되돌릴 것이 없다고 적고, 이름의 다른 쪽은 그대로 되돌린다', () => {
  const back = { asBefore: true };
  const choice = undoChoices({ files: [file('a.js', back), file('new.md', { kind: 'add', renamedFrom: 'old.md' }), file('old.md', { kind: 'delete', renamedTo: 'new.md', ...back })] });
  assert.deepEqual(rows(choice), [['a.js', false, true], ['new.md', true, false], ['old.md', false, true]]);
  assert.match(choice.groups[1].files[0].note, /이미 이 실행 전 내용입니다/u);
  assert.equal(choice.warn(['new.md']), '', '옛 이름의 파일이 이미 돌아와 있다');
});

// 변경 보기에서 파일 하나를 되돌릴 때도 이 창을 거칩니다. 묻지 않고 되돌리는 버튼은 없습니다.
test('파일 하나만 물으면 그 파일과 이름의 반쪽만 보인다', () => {
  const record = { files: [file('a.js'), file('new.md', { kind: 'add', renamedFrom: 'old.md' }), file('old.md', { kind: 'delete' }), file('mine.md', { maybeMine: true })], unrecorded: [{ path: 'x' }] };
  const choice = undoChoices(record, { only: 'new.md' });
  assert.deepEqual([choice.title, choice.groups.flatMap(group => group.files).map(({ paths }) => paths), choice.notes], ['이 파일을 되돌릴까요?', [['new.md', 'old.md']], []]);
  assert.deepEqual(rows(undoChoices(record, { only: 'mine.md' })), [['mine.md', true, false]], '이 파일을 되돌리려고 연 창이다');
});

test('커밋한 실행의 되돌리기는 커밋이 몇 개인지와 함께 남는다고 말한다', () => {
  const lead = committed => undoChoices({ files: [file('a.js')] }, { committed }).lead;
  assert.match(lead(['1a2b3c4']), /^커밋\(1a2b3c4\)은 그대로 두고/u);
  assert.match(lead(['5d6e7f8', '1a2b3c4']), /^커밋 2개\(5d6e7f8, 1a2b3c4\)은 그대로 두고/u);
});

// 여러 번에 걸쳐 바뀐 파일에는 에이전트가 고친 내용과 직접 고친 내용이 섞일 수 있습니다. 짝지은 기기의 요청에는 Mac의 확인 창이 이것을 말하는데, 이 화면은 알리지 않았습니다.
test('직접 고친 내용까지 되돌아갈 수 있는 파일과, 실행 뒤에 바뀐 커밋을 알린다', () => {
  const choice = undoChoices({ files: [file('src/cart.js', { mixed: true }), file('src/button.js', { mixed: false }), file('src/late.js', { mixed: true, changedSince: true })], moved: true });
  const [cart, plain, late] = choice.groups[1].files;
  assert.deepEqual([cart.note, cart.checked, cart.disabled], ['직접 고친 내용도 함께 되돌아갈 수 있습니다.', true, false]);
  assert.equal(plain.note, '');
  assert.match(late.note, /되돌릴 수 없습니다/u, '고를 수 없는 까닭이 먼저다');
  assert.deepEqual(choice.notes, ['이 실행 뒤에 새 커밋이 생겼거나 브랜치가 바뀌었습니다. 커밋은 그대로 두고 파일만 되돌립니다.']);
  assert.deepEqual(undoChoices({ files: [file('a.js')], moved: false }).notes, []);
  assert.deepEqual(undoChoices({ files: [file('a.js')] }).notes, [], '이 값을 보내지 않는 호스트');
});

test('되돌릴 수 없는 파일과 남는 커밋을 미리 알린다', () => {
  const { notes } = undoChoices({ files: [file('a.js')], unrecorded: [{ path: '.env' }], commits: [{ sha: 'abc1234', subject: '할인' }] });
  assert.equal(notes.length, 2);
  assert.match(notes[0], /\.env/u);
  assert.match(notes[1], /커밋 1개는 그대로/u);
  assert.doesNotMatch(notes[1], /실행이 만든/u, '실행하는 동안 사용자가 직접 커밋했을 수 있다');
});

// 그 호스트는 실행을 시작할 때의 커밋으로 돌아갑니다. 실행이 끝난 뒤의 수정과 커밋까지 사라지는데, 창은 실행하는 동안의 것만 말했습니다.
test('파일별 기록이 없는 호스트에서는 무엇이 사라지는지 적고 고르는 칸을 두지 않는다', t => {
  const document = installDom(t);
  const choice = wholeRunChoice([{ path: 'src/cart.js', before: '', after: ' M' }]);
  assert.match(choice.lead, /시작된 뒤 프로젝트에서 바뀐 것을 모두/u);
  assert.match(choice.lead, /실행 중이나 끝난 뒤에 직접 고친 내용과 그동안의 커밋도 함께 사라집니다/u);
  assert.match(choice.lead, /취소할 수 없습니다/u);
  assert.deepEqual(choice.groups.map(group => group.title), ['이 실행이 바꾼 파일'], '사라지는 것이 이 파일뿐이라고 하지 않는다');
  createFilePicker({ node, button, openModal: dialog => { dialog.open = true; } })({ ...choice, act: async () => {} });
  const dialog = document.querySelector('dialog');
  assert.equal(dialog.querySelectorAll('.pick-box').length, 0);
  assert.equal(dialog.querySelector('.primary').textContent, '실행 전체 되돌리기');
  assert.equal(dialog.querySelector('.primary').disabled, false);
});

// 요청은 무엇이 잘못됐는지 말하고, 작업의 제목은 무엇을 바꿨는지 말합니다. 제목이 있으면 그것을 씁니다.
test('커밋 메시지는 끝난 작업의 제목으로 만든다', () => {
  assert.equal(commitMessage({ tasks: ['할인 계산 순서 수정', '할인 조합 테스트 추가', '할인 계산 순서 수정', ' '], request: '금액이 달라' }), '할인 계산 순서 수정\n\n할인 조합 테스트 추가');
  assert.equal(commitMessage({ tasks: ['할인 계산 순서 수정\n자세한 말'] }), '할인 계산 순서 수정', '제목 하나는 한 줄이다');
  const long = commitMessage({ tasks: Array.from({ length: 60 }, (_, at) => `${at}번째로 고친 파일의 이름`) });
  assert.ok(long.length <= 500 && /^\d+번째로 고친 파일의 이름$/u.test(long.split('\n').at(-1)), '넘치면 줄 하나를 통째로 뺀다');
});

test('끝난 작업의 제목이 없으면 요청의 첫 줄에서 만들고 길면 줄인다', () => {
  const from = request => commitMessage({ request });
  assert.equal(from('\n  할인을 고쳐줘 \n둘째 줄'), '할인을 고쳐줘');
  assert.equal(from('가'.repeat(100)).length, 72);
  assert.equal(commitMessage(), '');
  assert.equal(from('> 부분 환불을 허용할까요?\n\n전액만 허용'), '전액만 허용', '인용한 글은 내 말이 아니다');
  assert.equal(from('/work @클로 @코덱 할인을 고쳐줘'), '할인을 고쳐줘', '명령과 부른 이름은 뺀다');
  assert.equal(from('/usr/local 경로를 고쳐줘'), '/usr/local 경로를 고쳐줘', '경로는 명령이 아니다');
});

test('작업의 제목은 그 실행에서 끝낸 것만 쓰고, 기록이 없으면 진행 요약의 끝난 것을 쓴다', () => {
  const room = {
    tasks: [{ id: 'a', title: '계산 수정', status: 'running', phase: 'implement' }, { id: 'b', title: '확인', status: 'done', phase: 'verify' }, { id: 'c', title: '문구 수정', status: 'failed', phase: 'implement' }],
    brief: { runId: 'last', done: ['요약에 적힌 일'] },
  };
  const run = { id: 'old', taskIds: ['a', 'b', 'c', 'd'], taskResults: [{ id: 'a', status: 'done', title: '계산 수정' }, { id: 'd', status: 'done', title: '지운 작업' }] };
  assert.deepEqual(finishedTitles(room, run), ['계산 수정', '지운 작업'], '그 뒤에 다시 시킨 작업도 그 실행에서는 끝났다');
  assert.deepEqual(finishedTitles(room, { id: 'last' }), ['요약에 적힌 일']);
  assert.deepEqual([finishedTitles(room, { id: 'old' }), finishedTitles(room, undefined)], [[], []], '다른 실행의 요약은 쓰지 않는다');
  // 되돌린 뒤에 첫 실행의 제목이 나왔습니다. 요약에는 세션이 한 일이 모두 있습니다.
  const back = undone => ({ id: 'last', taskIds: ['x'], taskResults: [{ id: 'x', status: 'blocked', blockedReason: 'dependency', title: '되돌린 작업' }], undo: { files: 0, undone } });
  assert.deepEqual([finishedTitles(room, back(1)), finishedTitles(room, back(0))], [['되돌린 작업'], []]);
});

const own = (...paths) => paths.map(path => (typeof path === 'string' ? { path } : path));
const shown = choice => choice.groups.filter(group => group.files.length).map(({ title, files }) => [title, files.map(item => [item.path, item.checked, item.disabled])]);

test('커밋은 이 실행이 바꾼 파일만 골라 두고, 비밀 파일은 고를 수 없다', () => {
  const found = {
    branch: 'main', files: [{ path: 'src/cart.js', after: ' M' }, { path: 'notes.txt', after: '??' }],
    leftOut: [{ path: '.env', after: ' M', hidden: true, reason: 'secret', label: '비밀 파일' }, { path: 'dist/app.js', after: '??', reason: 'output', label: '빌드 결과' }, { path: 'link', after: ' M', reason: 'foreign', label: '프로젝트 밖' }],
  };
  const choice = commitChoices(found, { own: own('src/cart.js', '.env', 'dist/app.js'), request: '할인을 고쳐줘', earlier: true });
  assert.deepEqual(shown(choice), [
    ['확인이 필요한 파일', [['dist/app.js', false, false]]],
    ['이 실행이 바꾼 파일', [['src/cart.js', true, false]]],
    ['여기서 커밋할 수 없는 파일', [['.env', false, true]]],
    ['그 밖의 변경', [['notes.txt', false, false], ['link', false, true]]],
  ], '골라 두지 않은 파일이 긴 목록보다 먼저 보인다');
  assert.equal(choice.message.value, '할인을 고쳐줘');
  assert.deepEqual(choice.lead, ['고른 파일만 ', { strong: 'main' }, ' 브랜치에 커밋합니다.'], '브랜치 이름이 눈에 띈다');
  assert.match(choice.notes[0], /예전 변경도 함께/u);
  assert.deepEqual(rows(commitChoices(found)).filter(([, checked]) => checked).map(([path]) => path), ['notes.txt', 'src/cart.js'], '실행 없이 부르면 보통 파일을 모두 고른다');
});

// 이름을 바꾼 파일은 새 파일만 골라지고 지운 파일은 '그 밖의 변경'에 까닭 없이 섞여, 반만 커밋한 것을 알 수 없었습니다.
test('에이전트가 바꿨다는 기록이 없는 파일은 커밋 창에서도 까닭과 함께 따로 보이고 골라 두지 않는다', () => {
  const found = { files: [{ path: 'docs/new.md', after: '??' }, { path: 'docs/old.md', after: ' D' }, { path: 'notes.txt', after: ' M' }] };
  const choice = commitChoices(found, { own: own('docs/new.md', { path: 'docs/old.md', maybeMine: true }) });
  assert.deepEqual(shown(choice), [
    ['확인이 필요한 파일', [['docs/old.md', false, false]]], ['이 실행이 바꾼 파일', [['docs/new.md', true, false]]], ['그 밖의 변경', [['notes.txt', false, false]]],
  ]);
  assert.match(choice.groups[0].files[0].note, /기록이 없습니다/u);
});

// 실행 뒤에 다시 바뀐 파일을 골라 둔 채 커밋해, 화면에 없던 나중의 내용이 이 실행의 커밋에 들어갔습니다.
test('실행 뒤에 다시 바뀐 파일은 이름과 까닭을 적고 골라 두지 않는다', () => {
  const found = { files: [{ path: 'src/a.js', after: ' M' }, { path: 'src/b.js', after: ' M' }] };
  const mine = own('src/a.js', { path: 'src/b.js', later: true });
  const choice = commitChoices(found, { own: mine });
  assert.deepEqual(shown(choice), [['확인이 필요한 파일', [['src/b.js', false, false]]], ['이 실행이 바꾼 파일', [['src/a.js', true, false]]]]);
  assert.match(choice.groups[0].files[0].note, /끝난 뒤 다시 바뀌었습니다. 나중에 바뀐 내용도 함께 커밋됩니다/u);
  assert.deepEqual(commitCounts(commitRows(found, { own: mine })), { ready: 1, check: 1, later: 1, secret: 0, blocked: 0 });
});

const drawn = entries => new Map(Object.entries(entries).map(([path, entry]) => [path, typeof entry === 'string' ? { stamp: entry } : entry]));

// 화면이 무엇을 그렸는지가 아니라 목록이 언제 왔는지를 견주어, 그리지 못한 줄이 골라진 채 커밋에 들어갔습니다.
test('화면에 그린 뒤에 바뀐 파일은 골라 두지 않고, 그리지 않은 파일은 이름을 적어 골라 둔다', () => {
  const found = { files: [{ path: 'src/a.js', after: ' M', stamp: '1' }, { path: 'src/b.js', after: ' M', stamp: '3' }, { path: 'src/c.js', after: ' D', stamp: '-9' }, { path: 'src/d.js', after: '??', stamp: '4' }] };
  const choice = commitChoices(found, { shown: drawn({ 'src/a.js': '1', 'src/b.js': '2', 'src/c.js': '-8' }) });
  assert.deepEqual(shown(choice), [
    ['확인이 필요한 파일', [['src/b.js', false, false], ['src/c.js', false, false]]], ['커밋하지 않은 변경', [['src/a.js', true, false], ['src/d.js', true, false]]],
  ]);
  assert.match(choice.groups[0].files[0].note, /화면에서 본 뒤에 다시 바뀌었습니다/u);
});

test('본 뒤에 다른 이름과 짝지어졌거나 짝이 없어진 파일은 다시 바뀐 파일이다', () => {
  const why = (file, other) => commitRows({ files: [{ path: 'new.md', after: '??', stamp: '1', ...file }] }, { shown: drawn({ 'new.md': { stamp: '1', other } }) })[0].why;
  assert.deepEqual([why({ renamedFrom: 'old.md' }, 'old.md'), why({}, ''), why({}, 'old.md'), why({ renamedFrom: 'other.md' }, 'old.md'), why({ renamedFrom: 'old.md' }, '')], ['', '', 'fresh', 'fresh', 'fresh']);
});

test('고를 수 없는 파일에는 내용을 보지 못했다고 적지 않는다', () => {
  const found = { files: [], leftOut: [{ path: '.env', after: ' M', hidden: true, reason: 'secret', label: '비밀 파일', stamp: '1' }] };
  const [file] = commitChoices(found, { shown: drawn({ '.env': { stamp: '1', unseen: 'binary' } }) }).groups.flatMap(group => group.files);
  assert.deepEqual([file.path, file.disabled, /글자 파일/u.test(file.note || '')], ['.env', true, false]);
});

test('화면이 다 보이지 못한 파일은 골라 두되 그렇다고 적는다', () => {
  const found = { files: [{ path: 'src/a.js', after: ' M', stamp: '1' }, { path: 'data.bin', after: ' M', stamp: '2' }] };
  const files = commitChoices(found, { shown: drawn({ 'src/a.js': { stamp: '1', unseen: 'part' }, 'data.bin': { stamp: '2', unseen: 'binary' } }) }).groups[1].files;
  assert.deepEqual(Object.fromEntries(files.map(({ path, checked, note }) => [path, [checked, note]])), { 'src/a.js': [true, '화면에는 앞부분만 보였습니다.'], 'data.bin': [true, '글자 파일이 아니라 내용은 보이지 못했습니다.'] });
});

// 실행의 화면에서는 골라 두지 않은 파일을 브랜치 메뉴에서 연 창은 골라 두었습니다.
test('실행 없이 연 창도 이 세션의 실행이 바꾼 기록을 보고 같은 파일을 골라 둔다', () => {
  const found = { files: ['made.js', 'mine.js', 'late.js', 'other.js'].map(path => ({ path, after: ' M', stamp: '1' })), leftOut: [{ path: 'pack.lock', after: '??', stamp: '1' }] };
  const claims = own('made.js', { path: 'mine.js', maybeMine: true }, { path: 'late.js', later: true }, 'pack.lock');
  const ticks = options => rows(commitChoices(found, options)).filter(([, checked]) => checked).map(([path]) => path);
  assert.deepEqual(ticks({ own: claims }), ['made.js']);
  assert.deepEqual(ticks({ claims }), ['made.js']);
  const why = options => Object.fromEntries(commitRows(found, options).map(row => [row.path, row.why]));
  assert.deepEqual(why({ claims }), { 'made.js': '', 'mine.js': 'unsure', 'late.js': 'later', 'other.js': 'other', 'pack.lock': 'asked' });
  assert.equal(why({ claims, shown: drawn({ 'late.js': '1' }) })['late.js'], '', '지금 내용을 다 본 파일은 확인한 것이다');
  assert.equal(why({ own: claims, shown: drawn({ 'late.js': '1' }) })['late.js'], 'later', '실행의 화면은 나중에 바뀐 내용을 보이지 않는다');
  assert.deepEqual(ticks({}), ['late.js', 'made.js', 'mine.js', 'other.js'], '견줄 기록이 없으면 보통 파일을 모두 고른다');
});

// 이름을 바꾼 파일의 반쪽만 커밋하면 옛 이름의 파일이 남거나 새 파일이 빠집니다.
const renamed = (old = {}, fresh = {}) => [{ path: 'docs/old.md', after: ' D', renamedTo: 'guide/new.md', ...old }, { path: 'guide/new.md', after: '??', renamedFrom: 'docs/old.md', ...fresh }];
test('이름을 바꾼 파일은 커밋할 때도 한 줄이고 한 번 센다', () => {
  const found = { files: [...renamed({ same: true }, { same: true }), { path: 'src/a.js', after: ' M' }] };
  const [group] = commitChoices(found, { own: [{ path: 'docs/old.md', maybeMine: true }, { path: 'guide/new.md' }] }).groups.filter(({ files }) => files.length);
  assert.deepEqual(group.files.map(({ path, paths, label, checked }) => [path, paths, label, checked]), [['guide/new.md', ['guide/new.md', 'docs/old.md'], '이름 바꿈 · 내용 같음', true]]);
  assert.match(group.files[0].note, /docs\/old\.md에서 이름을 바꿨습니다/u);
  assert.equal(commitRows(found, { own: [{ path: 'docs/old.md' }, { path: 'guide/new.md', later: true }] })[0].why, 'later', '한쪽을 확인해야 하면 둘 다 확인한다');
  for (const path of ['guide/new.md', 'docs/old.md']) assert.deepEqual(commitRows(found, { own: [{ path }] }).filter(row => row.own).map(row => row.paths.length), [2], '실행의 기록에 한쪽만 있어도 다른 쪽은 그 일의 반쪽이다: ' + path);
  assert.equal(changeTotal({ ...found, changedCount: 3, skippedSensitive: 0 }), 2);
  assert.equal(changeTotal({ files: found.files, changedCount: 43, skippedSensitive: 2 }), 44, '목록에 없는 파일도 센다');
});

test('한쪽을 커밋할 수 없는 이름 바꾸기는 두 줄로 두고, 고르면 빠진 쪽을 버튼 옆에서 알린다', async t => {
  const document = installDom(t);
  const choice = commitChoices({ files: renamed({}, { reason: 'foreign' }) }, { tasks: ['이름 바꾸기'] });
  assert.deepEqual(shown(choice), [['커밋하지 않은 변경', [['docs/old.md', true, false]]], ['여기서 커밋할 수 없는 파일', [['guide/new.md', false, true]]]]);
  createFilePicker({ node, button, openModal: dialog => { dialog.open = true; } })({ ...choice, act: async () => {} });
  const warning = document.querySelector('.pick-warning');
  assert.match(warning.textContent, /이름을 바꾼 파일의 한쪽입니다. 다른 쪽\(guide\/new\.md\)은 이 커밋에 담기지 않습니다/u);
  document.querySelector('.pick-box').checked = false;
  await document.querySelector('form').dispatch('input');
  assert.equal(warning.textContent, '');
});

// 500번째와 501번째에 걸린 이름 바꾸기는 새 이름만 커밋됐습니다.
test('한 번에 담는 수를 넘으면 이름을 바꾼 파일을 반으로 나누지 않고, 창이 고른 수와 버튼의 수가 같다', () => {
  const plain = Array.from({ length: commitMax - 1 }, (_, at) => ({ path: `a/${String(at).padStart(3, '0')}.js`, after: ' M' }));
  const found = { files: [...plain, ...renamed(), { path: 'z.md', after: ' M' }] };
  const choice = commitChoices(found);
  const [, group] = choice.groups;
  const paths = group.files.filter(({ checked }) => checked).flatMap(row => row.paths);
  assert.equal(paths.length, commitMax - 1, '한 이름만 들어갈 자리에는 넣지 않는다');
  assert.deepEqual(['docs/old.md', 'guide/new.md'].map(path => paths.includes(path)), [false, false]);
  assert.equal(group.rest, 2);
  assert.match(choice.notes[0], /한 번에 500개까지/u);
});

test('이미 커밋한 실행의 남은 파일에는 앞 커밋의 초안을 쓰지 않고, 쓰던 메시지가 있으면 그것을 둔다', () => {
  const found = { files: [{ path: 'a.js', after: ' M' }] };
  const message = options => commitChoices(found, { tasks: ['할인 고침'], ...options }).message.value;
  assert.deepEqual([message(), message({ again: true }), message({ again: true, message: '쓰던 글' })], ['할인 고침', '', '쓰던 글']);
});

test('실행 전부터 있던 변경과 직접 고친 내용이 섞인 파일은 그 줄에 적는다', () => {
  const found = { files: [{ path: 'a.js', after: ' M' }, { path: 'b.js', after: ' M' }, { path: 'c.js', after: ' M' }] };
  const [, group] = commitChoices(found, { own: own({ path: 'a.js', earlier: true }, { path: 'b.js', mixed: true }, 'c.js') }).groups;
  assert.deepEqual(group.files.map(({ note, checked }) => [note, checked]), [
    ['이 실행 전부터 있던 변경도 함께 커밋됩니다.', true], ['직접 고친 내용도 함께 커밋될 수 있습니다.', true], ['', true],
  ]);
});

test('제목 아래 한 줄은 몇 개를 커밋할 수 있는지 세고, 모두 커밋할 수 있으면 비운다', () => {
  assert.equal(commitLine({ total: 15, ready: 12, check: 2, secret: 1 }), '15개 중 12개 커밋 가능 · 2개 확인 필요 · 1개 비밀 파일');
  assert.equal(commitLine({ total: 3, ready: 3 }), '');
  assert.equal(commitLine({ total: 60, ready: 58, committed: 2 }), '60개 중 2개 커밋함 · 58개 커밋 가능');
  assert.equal(commitLine({ total: 0 }), '');
});

// 스테이징한 새 숨김 파일을 '변경 · 새 숨김 파일'이라고 적어, 이미 스테이징했다는 것도 새 파일이라는 것도 알 수 없었습니다.
test('커밋할 파일의 줄은 스테이징한 파일이면 그렇다고 적고, 스테이징한 새 파일을 변경이라고 하지 않는다', () => {
  const label = extra => commitChoices({ leftOut: [{ path: '.tool/state.json', before: '', ...extra }] }).groups.flatMap(group => group.files)[0].label;
  const hidden = { reason: 'unfamiliar', label: '새 숨김 파일' };
  assert.equal(label({ after: 'A ', staged: true, ...hidden }), '새 숨김 파일 · 스테이징됨');
  assert.equal(label({ after: '??', staged: false, ...hidden }), '새 숨김 파일', '새 파일이라는 말을 두 번 적지 않는다');
  assert.equal(label({ after: 'A ', staged: true }), '새 파일 · 스테이징됨');
  assert.equal(label({ after: 'MM', staged: true }), '변경 · 스테이징됨');
  assert.equal(label({ after: 'D ', staged: true, reason: 'automation', label: '자동 실행 설정' }), '삭제 · 자동 실행 설정 · 스테이징됨');
  assert.equal(label({ after: 'AD', staged: true, reason: 'staged', label: '스테이징에만 있는 변경' }), '삭제 · 스테이징에만 있는 변경');
  assert.equal(label({ after: ' M' }), '변경', '알려 주지 않는 호스트에서는 짐작하지 않는다');
  assert.deepEqual([label({ status: ' M' }), label({ status: '??' })], ['변경', '새 파일'], 'Node 호스트는 상태를 다른 이름으로 준다');
});

test('고르기 창은 고른 파일만 넘기고, 실패하면 닫지 않고 까닭을 보인다', async t => {
  const document = installDom(t);
  const sent = [];
  let fail = true;
  const open = createFilePicker({ node, button, openModal: dialog => { dialog.open = true; } });
  open({ ...undoChoices({ files: [file('a.js'), file('b.js'), file('mine.md', { maybeMine: true })] }), async act(picked) {
    sent.push(picked.files);
    if (fail) throw Error('그사이 파일이 바뀌었습니다.');
  } });
  const dialog = document.querySelector('dialog');
  const box = path => dialog.querySelectorAll('.pick-box').find(item => item.value === path);
  const send = dialog.querySelector('.primary');
  assert.equal(send.textContent, '파일 2개 되돌리기');
  assert.equal(send.className, 'primary is-danger', '되돌리기는 커밋과 다른 색이다');
  assert.equal(dialog.querySelector('.pick-chosen').textContent, '3개 중 2개 선택');
  box('b.js').checked = false;
  await dialog.querySelector('form').dispatch('input');
  assert.equal(send.textContent, '파일 1개 되돌리기');
  await dialog.querySelector('form').dispatch('submit');
  assert.deepEqual(sent, [['a.js']]);
  assert.equal(document.querySelector('dialog'), dialog, '실패하면 창이 남는다');
  assert.equal(dialog.querySelector('.form-error').textContent, '되돌리지 못했습니다그사이 파일이 바뀌었습니다.');
  box('a.js').checked = false;
  await dialog.querySelector('form').dispatch('input');
  assert.equal(send.disabled, true, '고른 파일이 없으면 보낼 수 없다');
  await dialog.querySelector('.pick-all').click();
  assert.equal(send.textContent, '파일 2개 되돌리기');
  assert.equal(box('mine.md').checked, false, '모두 선택은 그 묶음에만 듣는다');
  fail = false;
  await dialog.querySelector('form').dispatch('submit');
  assert.deepEqual(sent.at(-1), ['a.js', 'b.js']);
  assert.equal(document.querySelector('dialog'), null, '끝나면 창을 치운다');
});

// 긴 목록 맨 아래에 '모두 빼기'가 있어 무엇을 빼는지 알 수 없었고, 파일마다 얼마나 바뀌었는지도 적지 않았습니다.
test('묶음의 제목과 같은 줄에서 모두 고르거나 빼고, 줄마다 늘고 준 줄 수를 적는다', async t => {
  const document = installDom(t);
  const files = [{ path: 'a.js', after: ' M', added: 12, removed: 3 }, { path: 'b.js', after: ' M', added: 1, removed: 0 }, { path: '.env', after: ' M', hidden: true, reason: 'secret' }];
  createFilePicker({ node, button, openModal: dialog => { dialog.open = true; } })({ ...commitChoices({ branch: 'main', files }, { tasks: ['할인 고침'] }), act: async () => {} });
  const [mine, locked] = document.querySelectorAll('.pick-group');
  const [title, toggle] = mine.querySelector('.pick-head').children;
  assert.deepEqual([mine.children[0], title.textContent, toggle.textContent, mine.getAttribute('role'), mine.getAttribute('aria-labelledby')], [mine.querySelector('.pick-head'), '커밋하지 않은 변경 2개', '모두 선택 해제', 'group', title.id]);
  assert.equal(locked.querySelector('.pick-head').children.length, 1, '고를 것이 없으면 제목만 있다');
  assert.notEqual(locked.getAttribute('aria-labelledby'), title.id);
  await toggle.click();
  assert.deepEqual([toggle.textContent, mine.querySelectorAll('.pick-box').map(box => box.checked)], ['모두 선택', [false, false]]);
  assert.deepEqual(document.querySelectorAll('.pick-counts').map(item => item.textContent), ['+12−3', '+1', '']);
  assert.equal(document.querySelector('.pick-branch').textContent, 'main');
});

test('창의 두 버튼은 32px이고, 휴대폰에서는 까닭과 알림, 버튼이 창의 글과 같은 세로줄에 선다', () => {
  const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
  assert.match(css, /\n\.pick-form > \.dialog-actions > button \{ min-height: var\(--field-h\); \}/u);
  const [phone] = css.match(/@media \(max-width: 620px\) \{\n  \/\*[^*]*\*\/\n  \.pick-failure[\s\S]*?\n\}/u);
  assert.match(phone, /\.pick-failure, \.pick-warning \{ margin-inline: 16px; \}\n  \.pick-form > \.dialog-actions \{ padding-inline: 16px; \}/u);
  assert.match(css, /\.dialog-content, \.task-messages \{ padding: 12px 16px; \}/u);
  assert.match(css, /\n\.pick-progress:empty \{ position: absolute; \}/u, '빈 칸이 고른 수를 밀지 않는다');
  assert.match(css, /\.pick-form > \.dialog-actions > \.primary \{ flex: 1 0 auto; max-width: 100%; \}/u);
});

// 파일이 많으면 창의 마지막 버튼이 아래 띠의 커밋이나 되돌리기와 겹쳐, 같은 자리를 다시 누르면 보기도 전에 커밋하거나 되돌렸습니다.
test('휴대폰에서 고르기 창은 그 창을 연 아래 띠보다 위에서 끝난다', () => {
  const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
  assert.match(css, /--changes-foot-h: calc\(54px \+ max\(10px, env\(safe-area-inset-bottom, 0px\)\)\);/u);
  assert.match(css, /\n  \.changes-foot:not\(\[hidden\]\) \{[^}]*height: var\(--changes-foot-h\);/u, '띠의 높이와 창이 비키는 높이가 같은 값이다');
  assert.match(css, /\n  \.file-picker \{ --dialog-top: 12px; max-height: calc\(100dvh - var\(--dialog-top\) - var\(--space-2\) - var\(--changes-foot-h\)\); \}/u);
});

test('브랜치를 대는 버튼은 긴 이름의 가운데를 줄인다', () => {
  assert.equal(commitText(3, 'feature/room'), 'feature/room에 파일 3개 커밋');
  assert.equal(commitText(0, 'feature/checkout-discount-rounding'), 'feature/chec…nt-rounding에 커밋');
  assert.equal(commitText(3), '파일 3개 커밋');
});

test('커밋 메시지가 비면 커밋할 수 없다', async t => {
  const document = installDom(t);
  createFilePicker({ node, button, openModal: dialog => { dialog.open = true; } })({ ...commitChoices({ files: [{ path: 'a.js', after: ' M' }] }), act: async () => {} });
  const dialog = document.querySelector('dialog');
  const progress = () => dialog.querySelector('.pick-progress').textContent;
  assert.deepEqual([dialog.querySelector('.primary').disabled, progress()], [true, '커밋 메시지를 적으면 커밋할 수 있습니다.']);
  dialog.querySelector('[name="message"]').value = '할인 고침';
  await dialog.querySelector('form').dispatch('input');
  assert.deepEqual([dialog.querySelector('.primary').disabled, dialog.querySelector('.primary').className, progress()], [false, 'primary', '']);
  dialog.querySelector('.pick-box').checked = false;
  await dialog.querySelector('form').dispatch('input');
  assert.deepEqual([dialog.querySelector('.primary').disabled, progress()], [true, '고른 파일이 없습니다.']);
});

// 체크 상자에서 누른 Enter가 창을 보내, 파일을 빼려던 사람이 커밋이나 되돌리기를 해 버렸습니다.
for (const [name, choice] of [
  ['커밋', () => commitChoices({ files: [{ path: 'a.js', after: ' M' }, { path: 'b.js', after: ' M' }] }, { tasks: ['할인 고침'] })],
  ['되돌리기', () => undoChoices({ files: [file('a.js'), file('b.js')] })],
]) test(name + ' 창의 체크 상자에서 Enter는 고르거나 뺄 뿐이고, ⌘Enter만 보낸다', async t => {
  const document = installDom(t);
  const sent = [];
  createFilePicker({ node, button, openModal: dialog => { dialog.open = true; } })({ ...choice(), act: async ({ files }) => { sent.push(files); } });
  const dialog = document.querySelector('dialog');
  const form = dialog.querySelector('form');
  const [box] = dialog.querySelectorAll('.pick-box');
  const press = async extra => {
    let kept = true;
    await form.dispatch('keydown', { key: 'Enter', target: box, preventDefault: () => { kept = false; }, ...extra });
    return kept;
  };
  assert.equal(await press(), false, '브라우저가 양식을 보내지 않게 한다');
  assert.deepEqual([box.checked, dialog.querySelector('.pick-chosen').textContent, sent], [false, '2개 중 1개 선택', []]);
  await press({ repeat: true });
  assert.equal(box.checked, false, '누르고 있어도 한 번만 바뀐다');
  await press();
  assert.equal(box.checked, true);
  assert.equal(await press({ target: dialog.querySelector('.quiet-button') }), true, '버튼의 Enter는 그 버튼을 누른다');
  assert.deepEqual(sent, []);
  await press();
  await press({ ctrlKey: true });
  await new Promise(setImmediate);
  assert.deepEqual(sent, [['b.js']], '고른 파일만 간다');
});

test('이름을 바꾼 파일 한 줄을 고르면 두 이름을 함께 보낸다', async t => {
  const document = installDom(t);
  const sent = [];
  createFilePicker({ node, button, openModal: dialog => { dialog.open = true; } })({ ...commitChoices({ files: renamed() }, { tasks: ['이름 바꾸기'] }), act: async ({ files }) => { sent.push(files); } });
  assert.equal(document.querySelector('.primary').textContent, '파일 1개 커밋');
  await document.querySelector('form').dispatch('submit');
  assert.deepEqual(sent, [['guide/new.md', 'docs/old.md']]);
});

// 창을 연 뒤에 바뀐 파일은 사용자가 본 내용이 아닙니다. 호스트가 거절하면 그 파일만 빼고 다시 고르게 합니다.
test('거절되면 바뀐 줄마다 다시 바뀜이라고 적어 빼고, 바뀐 내용을 보러 갈 수 있다', async t => {
  const document = installDom(t);
  const looked = [];
  createFilePicker({ node, button, openModal: dialog => { dialog.open = true; } })({
    ...commitChoices({ files: ['a.js', 'b.js', 'c.js', 'd.js'].map(path => ({ path, after: ' M' })) }, { tasks: ['할인 고침'] }),
    act: async () => { throw Object.assign(Error('창을 연 뒤에 파일 2개가 다시 바뀌어 선택에서 뺐습니다.'), { changed: ['b.js', 'c.js'], gone: ['d.js'], look: { label: '바뀐 내용 보기', act: text => looked.push(text) } }); },
  });
  const dialog = document.querySelector('dialog');
  dialog.querySelectorAll('.pick-box')[2].checked = false;
  document.activeElement = document.body;
  await dialog.querySelector('form').dispatch('submit');
  assert.deepEqual(dialog.querySelectorAll('.pick-row').map(row => [row.querySelector('.pick-box').value, row.querySelector('.pick-box').checked, row.querySelector('.pick-box').disabled, row.querySelector('.is-check').textContent]),
    [['a.js', true, false, ''], ['b.js', false, false, '다시 바뀜'], ['c.js', false, false, '다시 바뀜'], ['d.js', false, true, '변경이 없어짐']], '고르지 않은 줄도 바뀌었으면 그렇다고 적는다');
  assert.equal(dialog.querySelector('.primary').textContent, '파일 1개 커밋');
  assert.equal(document.activeElement, dialog.querySelector('.primary'), '초점이 사라졌으면 다시 누를 버튼이 받는다');
  const said = dialog.querySelector('.form-error').textContent;
  assert.equal(said.match(/다시 바뀌어/gu).length, 1, '같은 말을 두 번 하지 않는다');
  dialog.querySelector('textarea').value = '쓰던 글';
  await dialog.querySelector('.form-error').querySelector('button').click();
  assert.deepEqual([looked, document.querySelector('dialog')], [['쓰던 글'], null]);
});

test('고른 파일이 없으면 버튼 옆에 한 번만 말한다', async t => {
  const document = installDom(t);
  createFilePicker({ node, button, openModal: dialog => { dialog.open = true; } })({ ...commitChoices({ files: [{ path: 'a.js', after: ' M' }] }, { tasks: ['할인 고침'] }), act: async () => {} });
  document.querySelector('.pick-box').checked = false;
  await document.querySelector('form').dispatch('input');
  assert.deepEqual([document.querySelector('.pick-progress').textContent, document.querySelector('.pick-chosen').textContent], ['고른 파일이 없습니다.', '']);
});

// 두 번 누르기의 둘째 누름이 막 나타난 되돌리기를 눌렀고, 떼지 않은 Enter가 메시지의 첫 줄을 지웠습니다.
// 창은 Git을 읽은 뒤에야 열리므로 연 누름과 시간이 떨어져 있습니다. 화면의 누름 지킴이(press-guard.js)는 창이 알려 준 때부터 셉니다.
test('커밋 창과 되돌리기 창은 열렸을 때와 거절당했을 때 지킴이에게 쉬라고 알린다', async t => {
  const document = installDom(t);
  let now = 1000;
  const guard = pressGuard(() => now);
  const press = (target, at = [50, 50]) => !guard.ignore({ type: 'click', target, isTrusted: true, detail: 1, clientX: at[0], clientY: at[1], pointerType: 'mouse', timeStamp: now });
  const key = (target, extra) => !guard.ignore({ type: 'keydown', key: 'Enter', target, isTrusted: true, timeStamp: now, ...extra });
  const show = createFilePicker({ node, button, openModal: dialog => { dialog.open = true; }, pause: guard.restWindow });
  for (const choice of [commitChoices({ files: [{ path: 'a.js', after: ' M' }, { path: 'b.js', after: ' M' }] }, { tasks: ['할인 고침'] }), undoChoices({ files: [file('a.js'), file('b.js')] })]) {
    const opener = button('primary', '파일 고르기');
    document.body.append(opener);
    assert.ok(press(opener));
    now += 900;
    show({ ...choice, act: async () => { throw Error('다시 읽어야 합니다.'); } });
    const dialog = document.querySelector('dialog');
    const [send, box] = [dialog.querySelector('[type="submit"]') || dialog.querySelector('.primary'), dialog.querySelector('.pick-box')];
    now += 499;
    assert.deepEqual([press(send), press(box, [400, 300]), key(send), key(box)], [false, false, false, false], '늦게 열려도 창 전체가 쉰다');
    assert.ok(press(opener, [700, 700]), '창 밖은 막지 않는다');
    now += 1000;
    assert.ok(press(send));
    await dialog.querySelector('form').dispatch('submit');
    now += 200;
    assert.deepEqual([press(send), key(send)], [false, false], '거절을 읽기 전에 다시 보내지 않는다');
    now += 1000;
    assert.ok(press(send), '읽고 나서 누르면 보낸다');
    now += 100;
    assert.ok(press(box, [52, 60]), '파일은 잇따라 고르고 뺄 수 있다');
    now += 100;
    assert.ok(press(dialog.querySelectorAll('.pick-box')[1], [52, 80]));
    await dialog.close();
    document.body.replaceChildren();
    now += 5000;
  }
});

test('보내는 동안에는 고른 것과 쓴 글을 바꿀 수 없고, 창을 먼저 닫으면 실패를 따로 알린다', async t => {
  const document = installDom(t);
  let refuse;
  const lost = [];
  createFilePicker({ node, button, openModal: dialog => { dialog.open = true; } })({
    ...commitChoices({ files: [{ path: 'a.js', after: ' M' }] }, { tasks: ['할인 고침'] }),
    act: () => new Promise((resolve, reject) => { refuse = reject; }), lost: error => lost.push(error.message),
  });
  const dialog = document.querySelector('dialog');
  const sending = dialog.querySelector('form').dispatch('submit');
  await new Promise(setImmediate);
  assert.deepEqual([dialog.querySelector('.pick-box').disabled, dialog.querySelector('textarea').readOnly, dialog.querySelector('form').className, dialog.querySelector('.dialog-actions .quiet-button').textContent],
    [true, true, 'pick-form is-busy', '창 닫기']);
  await dialog.close();
  refuse(Error('커밋 훅이 거절했습니다.'));
  await sending;
  assert.deepEqual(lost, ['커밋 훅이 거절했습니다.']);
});

test('커밋 창은 첫 줄의 끝에 커서를 두고 열리고, ⌘Enter로 커밋하며, 실패하면 쓴 글과 까닭이 남는다', async t => {
  const document = installDom(t);
  const sent = [];
  let answer;
  const show = canType => createFilePicker({ node, button, openModal: dialog => { dialog.open = true; dialog.focus(); }, canType: () => canType, commandKey: 'Ctrl+' })({
    ...commitChoices({ files: [{ path: 'a.js', after: ' M' }] }, { tasks: ['할인 계산 순서 수정', '테스트 추가'] }),
    act(picked) { sent.push(picked.message); return new Promise((resolve, reject) => { answer = { resolve, reject }; }); },
  });
  show(true);
  const dialog = document.querySelector('dialog');
  const field = dialog.querySelector('textarea');
  assert.deepEqual([document.activeElement, field.selection], [field, [11, 11]]);
  assert.equal(field.value, '할인 계산 순서 수정\n\n테스트 추가');
  assert.equal(dialog.querySelector('.pick-keys').textContent, 'Ctrl+Enter로 커밋');
  const press = extra => dialog.querySelector('form').dispatch('keydown', { key: 'Enter', target: field, ...extra });
  await press();
  await press({ metaKey: true, isComposing: true });
  assert.deepEqual(sent, [], '그냥 Enter는 줄을 바꾸고, 한글을 조합하는 동안에는 보내지 않는다');
  const done = press({ metaKey: true });
  await new Promise(setImmediate);
  assert.equal(dialog.querySelector('.pick-progress').textContent, '커밋하는 중입니다…');
  assert.equal(dialog.querySelector('.pick-keys').hidden, true);
  answer.reject(Error('다른 프로그램이 Git을 쓰고 있습니다.'));
  await done;
  await new Promise(setImmediate);
  assert.deepEqual([sent.length, field.value, dialog.querySelector('.form-error').textContent, dialog.querySelector('.pick-progress').textContent],
    [1, '할인 계산 순서 수정\n\n테스트 추가', '커밋하지 못했습니다다른 프로그램이 Git을 쓰고 있습니다.', '']);
  await dialog.close();
  show(false);
  const phone = document.querySelector('dialog');
  assert.deepEqual([document.activeElement, phone.querySelector('.pick-keys').textContent], [phone, ''], '휴대폰에서는 자판을 띄우지 않는다');
});
