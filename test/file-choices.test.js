// 되돌리거나 커밋할 파일 고르기: 내가 쓴 것을 모르고 지우거나 커밋하지 않게 하는 규칙을 확인한다.
import test from 'node:test';
import assert from 'node:assert/strict';
import { commitChoices, commitMessage, createFilePicker, undoChoices, wholeRunChoice } from '../public/diff-review-ui.js';
import { button, installDom, node } from './fixtures/mini-dom.js';

const file = (path, extra) => ({ path, kind: 'modify', undone: false, touched: true, maybeMine: false, changedSince: false, added: 2, removed: 1, ...extra });
const rows = choice => choice.groups.flatMap(group => group.files.map(({ path, checked, disabled }) => [path, checked, disabled]));

test('되돌리기는 에이전트가 바꾼 파일만 골라 두고, 내가 바꿨을 수 있는 파일은 따로 보인다', () => {
  const choice = undoChoices({ files: [file('src/cart.js'), file('docs/memo.md', { maybeMine: true, touched: false }), file('src/new.js', { kind: 'add' }), file('src/old.js', { undone: true })] });
  assert.deepEqual(rows(choice), [['src/cart.js', true, false], ['src/new.js', true, false], ['docs/memo.md', false, false]]);
  assert.deepEqual(choice.groups.map(group => group.title), ['이 실행이 바꾼 파일', '내가 바꿨을 수 있는 파일']);
  assert.match(choice.groups[0].files[1].label, /되돌리면 삭제/u, '새 파일은 되돌리면 지워진다고 알린다');
  assert.match(choice.lead, /되돌리기 취소/u);
});

test('실행 뒤에 다시 바뀐 파일은 고를 수 없고 까닭을 적는다', () => {
  const [row] = undoChoices({ files: [file('src/cart.js', { changedSince: true })] }).groups[0].files;
  assert.equal(row.checked, false);
  assert.equal(row.disabled, true);
  assert.match(row.note, /다시 바뀌어/u);
});

// 여러 번에 걸쳐 바뀐 파일에는 에이전트가 고친 내용과 직접 고친 내용이 섞일 수 있습니다. 짝지은 기기의 요청에는 Mac의 확인 창이 이것을 말하는데, 이 화면은 알리지 않았습니다.
test('직접 고친 내용까지 되돌아갈 수 있는 파일과, 실행 뒤에 바뀐 커밋을 알린다', () => {
  const choice = undoChoices({ files: [file('src/cart.js', { mixed: true }), file('src/button.js', { mixed: false }), file('src/late.js', { mixed: true, changedSince: true })], moved: true });
  const [cart, plain, late] = choice.groups[0].files;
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

test('커밋 메시지는 요청의 첫 줄에서 만들고 길면 줄인다', () => {
  assert.equal(commitMessage('\n  할인을 고쳐줘 \n둘째 줄'), '할인을 고쳐줘');
  assert.equal(commitMessage('가'.repeat(100)).length, 72);
  assert.equal(commitMessage(undefined), '');
  assert.equal(commitMessage('> 부분 환불을 허용할까요?\n\n전액만 허용'), '전액만 허용', '인용한 글은 내 말이 아니다');
});

test('커밋은 이 실행이 바꾼 파일만 골라 두고, 비밀 파일은 고를 수 없다', () => {
  const found = {
    branch: 'main', files: [{ path: 'src/cart.js', after: ' M' }, { path: 'notes.txt', after: '??' }],
    leftOut: [{ path: '.env', after: ' M', hidden: true, reason: 'secret', label: '비밀 파일' }, { path: 'dist/app.js', after: '??', reason: 'output', label: '빌드 결과' }, { path: 'link', after: ' M', reason: 'foreign', label: '프로젝트 밖' }],
  };
  const choice = commitChoices(found, { paths: ['src/cart.js'], request: '할인을 고쳐줘', earlier: true });
  assert.deepEqual(rows(choice), [['src/cart.js', true, false], ['notes.txt', false, false], ['.env', false, true], ['dist/app.js', false, false], ['link', false, true]]);
  assert.equal(choice.message.value, '할인을 고쳐줘');
  assert.match(choice.lead, /main/u);
  assert.match(choice.notes[0], /예전 변경도 함께/u);
  assert.deepEqual(rows(commitChoices(found)).filter(([, checked]) => checked).map(([path]) => path), ['src/cart.js', 'notes.txt'], '실행 없이 부르면 보통 파일을 모두 고른다');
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
  box('b.js').checked = false;
  await dialog.querySelector('form').dispatch('input');
  assert.equal(send.textContent, '파일 1개 되돌리기');
  await dialog.querySelector('form').dispatch('submit');
  assert.deepEqual(sent, [['a.js']]);
  assert.equal(document.querySelector('dialog'), dialog, '실패하면 창이 남는다');
  assert.match(dialog.querySelector('.form-error').textContent, /그사이 파일이/u);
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
  assert.equal(dialog.querySelector('.primary').disabled, true);
  dialog.querySelector('input[name="message"]').value = '할인 고침';
  await dialog.querySelector('form').dispatch('input');
  assert.equal(dialog.querySelector('.primary').disabled, false);
});
