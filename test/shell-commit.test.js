// 코드 탭의 커밋 양식과 서버·결과물 줄: 고른 파일만 커밋하고, 실패는 그 자리에서 말한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { createCodeController } from '../public/code-ui.js';
import { fakeDocument, runPart } from './fixtures/dom.js';

const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
const settle = () => new Promise(resolve => setImmediate(resolve));
const file = (path, after = ' M') => ({ path, after, before: '', status: after.trim() });
const changed = (...paths) => ({ kind: 'git', files: paths.map(path => file(path)) });

// 코드 탭에서 Git·서버·결과물 쪽 자리만 둔 화면입니다.
function codeTab({ room = {}, git = {}, answer = {}, canType = true } = {}) {
  const doc = fakeDocument();
  globalThis.document = doc;
  for (const [tag, ids] of [
    ['section', ['code-git-section', 'code-daemons-section', 'code-artifacts-section']], ['details', ['code-git-details']],
    ['input', ['code-git-msg', 'code-git-pr-title']], ['textarea', ['code-git-pr-body']],
    ['button', ['code-git-draft-btn', 'code-git-commit-btn', 'code-git-pr-btn']],
    ['div', ['code-git-files', 'code-git-pr-box']], ['p', ['code-git-badge', 'code-git-note', 'code-git-pr-note', 'code-git-status']],
    ['ul', ['code-tree-list', 'code-daemons-list', 'code-artifacts-list']],
  ]) for (const id of ids) doc.body.append(doc.element(tag, { id }));
  const state = {
    room: { id: 'a', workspace: '/p', run: null, history: [], ...room },
    git: { isGit: true, branch: 'feature/cart', hasChanges: true, files: [], hasRemote: false, draft: { message: 'Update all' }, ...git },
    running: false, sent: [], read: [], fail: {},
  };
  const code = createCodeController({
    $: doc.getElementById, node: doc.node, button: doc.button, statusText: (item, text) => { item.textContent = text; },
    route: id => '/' + id, getRoom: () => state.room, isRunning: () => state.running, isSending: () => false, canType: () => canType, agentName: id => ({ codex: '코덱' })[id],
    api: async (path, body) => {
      const action = path.split('?')[0].split('/').slice(2).join('/');
      if (body) state.sent.push([action, body]);
      else state.read.push(action);
      if (state.fail[action]) throw new Error(state.fail[action]);
      if (action === 'git-workflow') return state.git;
      return typeof answer[action] === 'function' ? answer[action](path) : answer[action] || {};
    },
  });
  code.bind();
  const text = id => doc.getElementById(id).textContent;
  const row = path => doc.getElementById('code-git-files').querySelectorAll('.code-git-file').find(item => item.textContent.includes(path));
  const tick = (box, checked = !box.checked) => { box.checked = checked; box.dispatch('change'); };
  return { doc, state, code, text, row, box: path => row(path).querySelector('input'), tick, commit: doc.getElementById('code-git-commit-btn'), message: doc.getElementById('code-git-msg') };
}

test('커밋은 고른 파일만 담는다: 이 세션이 바꾼 파일은 골라 두고, 그 밖의 변경은 사용자가 골라야 들어간다', async () => {
  const tab = codeTab({
    room: { run: { request: '할인 계산을 고쳐 주세요', changes: changed('src/cart.js') }, history: [{ request: '안내문 추가', changes: changed('docs/guide.md') }] },
    git: { files: [file('README.md'), file('notes.txt', '??'), file('src/cart.js'), file('docs/guide.md')] },
    answer: { 'git-commit': { sha: 'abc1234', filesCommitted: ['src/cart.js', 'docs/guide.md', 'README.md'] } },
  });
  await tab.code.refreshGitWorkflow();
  const groups = tab.doc.getElementById('code-git-files').querySelectorAll('.code-git-group').map(item => item.textContent);
  assert.deepEqual(groups, ['이 세션에서 바꾼 파일 2', '그 밖의 변경 2']);
  assert.deepEqual(['src/cart.js', 'docs/guide.md', 'README.md', 'notes.txt'].map(path => tab.box(path).checked), [true, true, false, false]);
  assert.match(tab.row('notes.txt').textContent, /새 파일/);
  assert.equal(tab.commit.textContent, '파일 2개 커밋');

  tab.tick(tab.box('README.md'));
  assert.equal(tab.commit.textContent, '파일 3개 커밋');
  await tab.code.refreshGitWorkflow();
  assert.equal(tab.box('README.md').checked, true, '다시 읽어도 고른 것은 남는다');
  tab.message.value = '할인 계산과 안내문';
  tab.commit.click();
  await settle();
  assert.deepEqual(tab.state.sent, [['git-commit', { message: '할인 계산과 안내문', files: ['src/cart.js', 'docs/guide.md', 'README.md'] }]]);
  assert.equal(tab.text('code-git-status'), '파일 3개를 커밋했습니다: abc1234');
});

// 호스트가 뺀 파일을 모두 .env라고 불러, .env가 없는 프로젝트에서도 '.env 3건 제외'라고 적었습니다.
test('목록에 넣지 않은 파일은 무엇인지 짐작하지 않고 몇 개인지만 적는다', async () => {
  const groups = [{ reason: 'automation', label: '자동 실행 설정', count: 1 }, { reason: 'unfamiliar', label: '새 숨김 파일', count: 2 }];
  for (const [git, text] of [
    [{ skippedSensitive: 3, groups }, 'feature/cart · 변경 1개 · 따로 확인할 파일 3개'],
    [{ skippedSensitive: 1 }, 'feature/cart · 변경 1개 · 따로 확인할 파일 1개'],
    [{ skippedSensitive: 0, groups: [] }, 'feature/cart · 변경 1개'],
    [{}, 'feature/cart · 변경 1개'],
  ]) {
    const tab = codeTab({ git: { files: [file('a.js')], ...git } });
    await tab.code.refreshGitWorkflow();
    assert.equal(tab.text('code-git-badge'), text);
  }
});

test('커밋이 끝나 단추가 꺼지면 초점은 다음 커밋 메시지를 쓸 자리로 간다', async () => {
  for (const [canType, moved, expected] of [[true, false, 'code-git-msg'], [true, true, 'code-git-pr-title'], [false, false, '']]) {
    const tab = codeTab({
      canType, git: { files: [file('a.js')] },
      // 브라우저는 꺼진 단추에서 초점을 거둔다. 그사이 사용자가 다른 칸으로 옮겼을 수도 있다.
      answer: { 'git-commit': () => { tab.doc.activeElement = moved ? tab.doc.getElementById('code-git-pr-title') : tab.doc.body; tab.state.git = { ...tab.state.git, files: [] }; return { sha: 'abc1234', filesCommitted: ['a.js'] }; } },
    });
    await tab.code.refreshGitWorkflow();
    tab.tick(tab.box('a.js'));
    tab.message.value = '첫 커밋';
    tab.commit.focus();
    tab.commit.click();
    await settle();
    assert.equal(tab.commit.disabled, true);
    assert.equal(tab.doc.activeElement.id, expected);
  }
});

test('묶음 이름의 상자는 그 묶음을 한 번에 고르고, 아무것도 고르지 않으면 커밋할 수 없는 까닭을 말한다', async () => {
  const tab = codeTab({ git: { files: [file('a.js'), file('b.js')] } });
  await tab.code.refreshGitWorkflow();
  const group = tab.doc.getElementById('code-git-files').querySelector('.code-git-group');
  assert.equal(group.textContent, '바뀐 파일 2');
  assert.equal(tab.commit.disabled, true);
  assert.equal(tab.commit.textContent, '커밋');
  assert.equal(tab.text('code-git-note'), '커밋할 파일을 고르세요.');
  tab.tick(tab.box('a.js'));
  assert.equal(group.querySelector('input').indeterminate, true);
  tab.tick(group.querySelector('input'), true);
  assert.deepEqual([tab.box('a.js').checked, tab.box('b.js').checked, tab.commit.disabled], [true, true, false]);
  assert.equal(tab.doc.getElementById('code-git-note').hidden, true);
  tab.state.running = true;
  await tab.code.refreshGitWorkflow();
  assert.equal(tab.commit.disabled, true);
  assert.equal(tab.text('code-git-note'), '실행이 끝나면 커밋할 수 있습니다.');
  tab.state.running = false;
  tab.state.git = { ...tab.state.git, files: [], hasChanges: false };
  await tab.code.refreshGitWorkflow();
  assert.equal(tab.text('code-git-files'), '');
  assert.equal(tab.text('code-git-note'), '커밋할 변경이 없습니다.');
});

test('목록에 담지 못한 파일은 커밋되지 않고, 그 수를 말한다', async () => {
  const tab = codeTab({ git: { files: Array.from({ length: 230 }, (_, index) => file('f' + index)) } });
  await tab.code.refreshGitWorkflow();
  assert.equal(tab.doc.getElementById('code-git-files').querySelectorAll('.code-git-file').length, 200);
  assert.match(tab.text('code-git-files'), /나머지 30개는 여기서 고를 수 없습니다\. 터미널에서 커밋하세요\./);
});

test('커밋 메시지 초안은 시킨 말에서 만들고, 사용자가 쓴 메시지는 바꾸지 않는다', async () => {
  const tab = codeTab({
    room: { run: { request: '@클로 할인 계산을 고쳐 주세요\n배송비는 빼고요', changes: changed('src/cart.js') } },
    git: { files: [file('src/cart.js'), file('README.md'), file('b/c.js')] },
  });
  await tab.code.refreshGitWorkflow();
  assert.equal(tab.message.value, '할인 계산을 고쳐 주세요');
  tab.tick(tab.box('README.md'));
  assert.equal(tab.message.value, 'cart.js, README.md 변경', '다른 파일을 더하면 시킨 말만으로는 설명이 되지 않는다');
  tab.tick(tab.box('c.js'));
  assert.equal(tab.message.value, 'cart.js, README.md 외 1개 변경');
  tab.message.value = '직접 쓴 메시지';
  tab.tick(tab.box('README.md'));
  await tab.code.refreshGitWorkflow();
  assert.equal(tab.message.value, '직접 쓴 메시지');
  tab.doc.getElementById('code-git-draft-btn').click();
  await settle();
  assert.equal(tab.message.value, 'cart.js, c.js 변경');
  tab.message.value = ' ';
  tab.commit.click();
  assert.equal(tab.doc.activeElement, tab.message, '메시지가 비었으면 쓸 자리로 옮긴다');
  assert.deepEqual(tab.state.sent, []);
});

test('Git 상태를 한 번 읽지 못해도 쓰던 메시지와 고른 파일이 화면에 남는다', async () => {
  const tab = codeTab({ git: { files: [file('a.js')] } });
  tab.state.fail['git-workflow'] = '연결할 수 없습니다.';
  await tab.code.refreshGitWorkflow();
  assert.equal(tab.doc.getElementById('code-git-section').hidden, true, '한 번도 읽지 못했으면 보일 것이 없다');
  tab.state.fail = {};
  await tab.code.refreshGitWorkflow();
  tab.tick(tab.box('a.js'));
  tab.message.value = '쓰던 메시지';
  tab.state.fail['git-workflow'] = '연결할 수 없습니다.';
  await tab.code.refreshGitWorkflow();
  assert.equal(tab.doc.getElementById('code-git-section').hidden, false);
  assert.equal(tab.box('a.js').checked, true);
  assert.equal(tab.text('code-git-status'), 'Git 상태를 새로 읽지 못했습니다. 연결할 수 없습니다.');
});

test('커밋이 거절되면 까닭을 말하고 고른 파일과 메시지를 그대로 둔다', async () => {
  const tab = codeTab({ git: { files: [file('a.js')] } });
  await tab.code.refreshGitWorkflow();
  tab.tick(tab.box('a.js'));
  tab.message.value = '메시지';
  tab.state.fail['git-commit'] = '파일이 그사이 바뀌었습니다.';
  tab.commit.click();
  await settle();
  assert.equal(tab.text('code-git-status'), '파일이 그사이 바뀌었습니다.');
  assert.deepEqual([tab.message.value, tab.box('a.js').checked, tab.commit.disabled], ['메시지', true, false]);
});

test('서버를 끄지 못하거나 결과물을 지우지 못하면 그 줄에서 까닭을 말하고, 지우기 전에 묻는다', async t => {
  const tab = codeTab({
    room: { artifacts: [{ id: 'p1', kind: 'plan', title: '할인 계획', content: '1. 합계' }] },
    answer: { daemons: { daemons: [{ id: 'd1', name: 'dev', command: 'npm run dev', status: 'running' }] } },
  });
  tab.state.fail = { 'daemons/stop': '서버를 끄지 못했습니다.', 'artifacts/delete': '저장하지 못했습니다.' };
  await tab.code.refreshDaemons();
  const servers = tab.doc.getElementById('code-daemons-list');
  servers.querySelector('button').click();
  await settle();
  assert.match(servers.textContent, /서버를 끄지 못했습니다\./);
  assert.equal(servers.querySelector('button').disabled, false, '다시 끌 수 있다');

  const asked = [];
  globalThis.window = { confirm: text => { asked.push(text); return asked.length > 1; } };
  t.after(() => { delete globalThis.window; });
  tab.code.sync('team');
  const artifacts = tab.doc.getElementById('code-artifacts-list');
  artifacts.querySelector('button').click();
  assert.deepEqual(tab.state.sent.map(([action]) => action), ['daemons/stop'], '취소하면 보내지 않는다');
  artifacts.querySelector('button').click();
  await settle();
  assert.deepEqual(asked, Array(2).fill('‘할인 계획’ 결과물을 삭제할까요? 삭제하면 되돌릴 수 없습니다.'));
  assert.match(artifacts.textContent, /저장하지 못했습니다\./);
  assert.equal(artifacts.querySelector('button').disabled, false);
});

test('에이전트가 작업을 마치고도 켜 둔 프로그램은 누가 남겼는지 적고, 서버와 같은 단추로 끈다', async () => {
  const tab = codeTab({ answer: { daemons: { daemons: [
    { id: 'd1', name: 'dev', command: 'npm run dev', status: 'running' },
    { id: 'd2', name: 'watch', command: 'node watch.js', status: 'running', agent: 'codex', logsTail: [] },
  ] } } });
  await tab.code.refreshDaemons();
  const [server, left] = tab.doc.getElementById('code-daemons-list').children;
  assert.doesNotMatch(server.textContent, /작업이 끝난 뒤/u);
  assert.match(left.textContent, /watch.*node watch\.js.*코덱의 작업이 끝난 뒤에도 켜져 있는 프로그램입니다\./su);
  left.querySelector('button').click();
  await settle();
  assert.deepEqual(tab.state.sent, [['daemons/stop', { id: 'd2' }]]);
  const named = runPart(app.slice(app.indexOf('createCodeController({')).match(/agentName: (.+),\n/u)[1], { people: { codex: { name: '코덱' } } });
  assert.deepEqual([named('codex'), named('new-agent')], ['코덱', 'new-agent'], '모르는 에이전트가 있어도 목록은 그린다');
});

test('펼쳐 둔 결과물과 서버 출력은 화면을 새로 그려도 접히지 않는다', async () => {
  const tab = codeTab({
    room: { artifacts: [{ id: 'p1', kind: 'plan', title: '할인 계획', content: '1. 합계' }] },
    answer: { daemons: { daemons: [{ id: 'd1', name: 'dev', command: 'npm run dev', status: 'running', logsTail: ['ready'] }] } },
  });
  tab.code.sync('team');
  await tab.code.refreshDaemons();
  const opened = id => tab.doc.getElementById(id).querySelector('details');
  opened('code-artifacts-list').open = true;
  Object.assign(opened('code-daemons-list'), { open: true }).dispatch('toggle');
  tab.code.sync('team');
  await tab.code.refreshDaemons();
  assert.deepEqual([opened('code-artifacts-list').open, opened('code-daemons-list').open], [true, true]);
});

test('다른 탭을 보는 동안 세션이 바뀌거나 실행이 끝나도, 코드 탭은 지금 세션의 파일과 Git 상태를 보인다', async () => {
  const tab = codeTab({
    git: { files: [file('a.js')] },
    answer: { tree: path => ({ entries: [{ name: path.startsWith('/a/') ? 'cart.js' : 'pay.js', path: 'x', kind: 'file' }] }) },
  });
  tab.code.sync('code');
  await settle();
  assert.equal(tab.text('code-tree-list'), 'cart.js');
  tab.state.room = { ...tab.state.room, id: 'b' };
  tab.code.sync('team');
  await settle();
  assert.equal(tab.text('code-tree-list'), '', '앞 세션의 파일을 남기지 않는다');
  tab.code.sync('code');
  await settle();
  assert.equal(tab.text('code-tree-list'), 'pay.js');
  assert.equal(tab.doc.getElementById('code-git-section').hidden, false);

  tab.state.running = true;
  tab.code.sync('code');
  await settle();
  assert.equal(tab.text('code-git-note'), '실행이 끝나면 커밋할 수 있습니다.');
  tab.state.running = false;
  tab.code.sync('code');
  await settle();
  assert.equal(tab.text('code-git-note'), '커밋할 파일을 고르세요.', '실행이 끝나면 다시 읽는다');
  const before = tab.state.read.length;
  tab.code.sync('code');
  await settle();
  assert.equal(tab.state.read.length, before, '달라진 것이 없으면 다시 읽지 않는다');
});

test('실행 중에 화면이 자주 바뀌어도 Git 상태를 읽는 요청은 쌓이지 않는다', async () => {
  const tab = codeTab({ git: { files: [file('a.js')] } });
  for (let index = 0; index < 20; index += 1) tab.code.refreshGitWorkflow();
  await tab.code.refreshGitWorkflow();
  assert.ok(tab.state.read.length <= 2, String(tab.state.read.length));
});

test('커밋 양식은 파일 목록, 까닭, 결과를 두는 자리가 있다', () => {
  for (const id of ['code-git-files', 'code-git-note', 'code-git-status']) assert.match(html, new RegExp('id="' + id + '"'));
  assert.match(html, /id="code-git-files"[^>]*role="group" aria-label="커밋할 파일"/);
});
