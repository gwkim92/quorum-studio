// 되돌리거나 커밋할 파일 고르기: 내가 쓴 것을 모르고 지우거나 커밋하지 않게 하는 규칙을 확인한다.
import test from 'node:test';
import assert from 'node:assert/strict';
import { commitChoices, commitMessage, createFilePicker, finishedTitles, undoChoices, wholeRunChoice } from '../public/diff-review-ui.js';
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

// 이름을 바꾼 파일은 새 파일만 골라지고 지운 파일은 '그 밖의 변경'에 까닭 없이 섞여, 반만 커밋한 것을 알 수 없었습니다.
test('에이전트가 바꿨다는 기록이 없는 파일은 커밋 창에서도 까닭과 함께 따로 보이고 골라 두지 않는다', () => {
  const found = { files: [{ path: 'docs/new.md', after: '??' }, { path: 'docs/old.md', after: ' D' }, { path: 'notes.txt', after: ' M' }] };
  const choice = commitChoices(found, { paths: ['docs/new.md'], maybeMine: ['docs/old.md'] });
  assert.deepEqual(choice.groups.map(({ title, files }) => [title, files.map(file => [file.path, file.checked])]), [
    ['이 실행이 바꾼 파일', [['docs/new.md', true]]], ['내가 바꿨을 수 있는 파일', [['docs/old.md', false]]], ['그 밖의 변경', [['notes.txt', false]]],
  ]);
  assert.match(choice.groups[1].hint, /기록이 없어 골라 두지 않았습니다/u);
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
