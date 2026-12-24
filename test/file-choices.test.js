// 되돌리거나 커밋할 파일 고르기: 내가 쓴 것을 모르고 지우거나 커밋하지 않게 하는 규칙을 확인한다.
import test from 'node:test';
import assert from 'node:assert/strict';
import { commitChoices, commitCounts, commitLine, commitMessage, commitRows, createFilePicker, finishedTitles, undoChoices, wholeRunChoice } from '../public/diff-review-ui.js';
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

test('이름을 바꾼 파일은 되돌릴 때도 두 이름을 함께 골라 둔다', () => {
  const pair = (old, fresh) => undoChoices({ files: [file('new.md', { kind: 'add', renamedFrom: 'old.md', ...fresh }), file('old.md', { kind: 'delete', renamedTo: 'new.md', ...old }), file('src/a.js')] });
  const choice = pair({ maybeMine: true });
  assert.deepEqual(choice.groups[1].files.map(({ path, twin, checked }) => [path, twin, checked]), [['old.md', 'new.md', true], ['new.md', 'old.md', true], ['src/a.js', undefined, true]]);
  assert.match(choice.groups[1].files[1].note, /old\.md에서 이름을 바꿨습니다/u);
  assert.deepEqual(rows(pair({ maybeMine: true }, { maybeMine: true })).map(([, checked]) => checked), [false, false, true]);
  assert.deepEqual(rows(pair({ changedSince: true })).slice(0, 2), [['new.md', false, false], ['old.md', false, true]], '옛 이름을 되돌릴 수 없으면 새 이름을 골라 두지 않는다');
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
  assert.match(choice.lead, /main/u);
  assert.match(choice.notes[0], /예전 변경도 함께/u);
  assert.deepEqual(rows(commitChoices(found)).filter(([, checked]) => checked).map(([path]) => path), ['src/cart.js', 'notes.txt'], '실행 없이 부르면 보통 파일을 모두 고른다');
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

test('보던 화면보다 새로운 파일은 골라 두지 않는다', () => {
  const found = { files: [{ path: 'src/a.js', after: ' M', stamp: '1' }, { path: 'src/b.js', after: ' M', stamp: '3' }, { path: 'src/c.js', after: ' D' }, { path: 'src/d.js', after: '??', stamp: '4' }] };
  const choice = commitChoices(found, { shown: new Map([['src/a.js', '1'], ['src/b.js', '2'], ['src/c.js', null]]) });
  assert.deepEqual(shown(choice), [
    ['확인이 필요한 파일', [['src/b.js', false, false], ['src/d.js', false, false]]], ['커밋하지 않은 변경', [['src/a.js', true, false], ['src/c.js', true, false]]],
  ]);
});

// 이름을 바꾼 파일의 반쪽만 커밋하면 옛 이름의 파일이 남거나 새 파일이 빠집니다.
test('내용이 같은 지운 파일과 새 파일은 이름을 바꾼 한 파일로 함께 골라 둔다', () => {
  const found = { files: [{ path: 'docs/old.md', after: ' D', renamedTo: 'guide/new.md' }, { path: 'guide/new.md', after: '??', renamedFrom: 'docs/old.md' }, { path: 'src/a.js', after: ' M' }] };
  const mine = [{ path: 'docs/old.md', maybeMine: true }, { path: 'guide/new.md' }];
  const [group] = commitChoices(found, { own: mine }).groups.filter(({ files }) => files.length);
  assert.deepEqual(group.files.map(({ path, twin, label, checked }) => [path, twin, label, checked]), [
    ['docs/old.md', 'guide/new.md', '이름 바꿈', true], ['guide/new.md', 'docs/old.md', '이름 바꿈', true],
  ], '두 줄은 붙어 있다');
  assert.match(group.files[1].note, /docs\/old\.md에서 이름을 바꿨습니다/u);
  const later = commitRows(found, { own: [{ path: 'docs/old.md' }, { path: 'guide/new.md', later: true }] });
  assert.deepEqual(later.slice(0, 2).map(({ why }) => why), ['later', 'later'], '한쪽을 확인해야 하면 둘 다 확인한다');
  const apart = commitRows(found, { own: [{ path: 'guide/new.md' }] });
  assert.deepEqual([apart[0].own, apart[0].twin, apart[1].twin], [false, undefined, undefined], '실행이 바꾸지 않은 파일을 끌어들이지 않는다');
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
  assert.equal(box('mine.md').checked, false, '모두 고르기는 그 묶음에만 듣는다');
  fail = false;
  await dialog.querySelector('form').dispatch('submit');
  assert.deepEqual(sent.at(-1), ['a.js', 'b.js']);
  assert.equal(document.querySelector('dialog'), null, '끝나면 창을 치운다');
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

test('이름을 바꾼 파일의 두 줄은 함께 고르고 뺀다', async t => {
  const document = installDom(t);
  const found = { files: [{ path: 'old.md', after: ' D', renamedTo: 'new.md' }, { path: 'new.md', after: '??', renamedFrom: 'old.md' }] };
  createFilePicker({ node, button, openModal: dialog => { dialog.open = true; } })({ ...commitChoices(found, { tasks: ['이름 바꾸기'] }), act: async () => {} });
  const form = document.querySelector('form');
  const [first, second] = document.querySelectorAll('.pick-box');
  first.checked = false;
  await form.dispatch('input', { target: first });
  assert.equal(second.checked, false);
  await form.dispatch('keydown', { key: 'Enter', target: second });
  assert.deepEqual([first.checked, second.checked], [true, true]);
});

// 창을 연 뒤에 바뀐 파일은 사용자가 본 내용이 아닙니다. 호스트가 거절하면 그 파일만 빼고 다시 고르게 합니다.
test('고른 뒤에 바뀐 파일이 있어 거절되면 그 파일을 빼고 나머지는 둔다', async t => {
  const document = installDom(t);
  createFilePicker({ node, button, openModal: dialog => { dialog.open = true; } })({
    ...commitChoices({ files: [{ path: 'a.js', after: ' M' }, { path: 'b.js', after: ' M' }] }, { tasks: ['할인 고침'] }),
    act: async () => { throw Object.assign(Error('창을 연 뒤에 다시 바뀐 파일이 있습니다.'), { untick: ['b.js'] }); },
  });
  const dialog = document.querySelector('dialog');
  document.activeElement = document.body;
  await dialog.querySelector('form').dispatch('submit');
  assert.deepEqual(dialog.querySelectorAll('.pick-box').map(box => [box.value, box.checked, box.disabled]), [['a.js', true, false], ['b.js', false, false]]);
  assert.equal(dialog.querySelector('.primary').textContent, '파일 1개 커밋');
  assert.equal(document.activeElement, dialog.querySelector('.primary'), '초점이 사라졌으면 다시 누를 버튼이 받는다');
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

test('커밋 창은 첫 줄을 골라 둔 채 열리고, ⌘Enter로 커밋하며, 실패하면 쓴 글과 까닭이 남는다', async t => {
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
  assert.deepEqual([document.activeElement, field.selection], [field, [0, 11]]);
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
