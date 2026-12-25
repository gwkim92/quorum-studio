// 코드 탭의 Git 칸과 서버·결과물 줄: 커밋은 변경 보기와 같은 창을 열고, 실패는 그 자리에서 말한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { createCodeController } from '../public/code-ui.js';
import { fakeDocument, runPart } from './fixtures/dom.js';
import { countChanges } from './fixtures/page-parts.js';

const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
const settle = () => new Promise(resolve => setImmediate(resolve));
const file = (path, after = ' M') => ({ path, after, before: '', status: after.trim() });

// 코드 탭에서 Git·서버·결과물 쪽 자리만 둔 화면입니다.
function codeTab({ room = {}, git = {}, answer = {} } = {}) {
  const doc = fakeDocument();
  globalThis.document = doc;
  for (const [tag, ids] of [
    ['section', ['code-git-section', 'code-daemons-section', 'code-artifacts-section']], ['details', ['code-git-details']],
    ['input', ['code-git-pr-title']], ['textarea', ['code-git-pr-body']],
    ['button', ['code-git-commit-btn', 'code-git-pr-btn']],
    ['div', ['code-git-pr-box']], ['p', ['code-git-badge', 'code-git-note', 'code-git-pr-note', 'code-git-status']],
    ['ul', ['code-tree-list', 'code-daemons-list', 'code-artifacts-list']],
  ]) for (const id of ids) doc.body.append(doc.element(tag, { id }));
  const state = {
    room: { id: 'a', workspace: '/p', run: null, history: [], ...room },
    git: { isGit: true, branch: 'feature/cart', hasChanges: true, files: [], hasRemote: false, draft: { message: 'Update all' }, ...git },
    running: false, sent: [], read: [], fail: {}, opened: 0,
  };
  const code = createCodeController({
    $: doc.getElementById, node: doc.node, button: doc.button, statusText: (item, text) => { item.textContent = text; },
    route: id => '/' + id, getRoom: () => state.room, isRunning: () => state.running, isSending: () => false, agentName: id => ({ codex: '코덱' })[id],
    onCommit: () => { state.opened += 1; }, countChanges,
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
  return { doc, state, code, text, commit: doc.getElementById('code-git-commit-btn') };
}

// 코드 탭은 따로 고르는 목록을 두어, 같은 파일을 변경 보기의 창과 다르게 골라 두고 다른 수를 적었습니다.
test('코드 탭의 커밋은 변경 보기와 같은 창을 열고, 그 창이 골라 둘 파일의 수를 적는다', async () => {
  const tab = codeTab({ git: {
    files: [file('src/cart.js'), file('docs/guide.md'), file('notes.txt', '??')], changedCount: 3, skippedSensitive: 2,
    leftOut: [{ path: '.env', after: ' M', hidden: true, reason: 'secret' }, { path: '.npmrc', after: '??', reason: 'unfamiliar' }],
  } });
  await tab.code.refreshGitWorkflow();
  assert.deepEqual([tab.text('code-git-badge'), tab.commit.textContent, tab.commit.disabled], ['feature/cart · 변경 5개', '파일 3개 커밋', false]);
  assert.equal(tab.text('code-git-note'), '5개 중 3개 커밋 가능 · 1개 확인 필요 · 1개 비밀 파일');
  tab.commit.click();
  assert.equal(tab.state.opened, 1);
  assert.deepEqual(tab.state.sent, [], '이 버튼은 커밋하지 않는다');
});

test('커밋할 수 없으면 버튼을 끄고 까닭을 말한다', async () => {
  const tab = codeTab({ git: { files: [file('a.js'), file('b.js')] } });
  tab.state.running = true;
  await tab.code.refreshGitWorkflow();
  assert.deepEqual([tab.commit.disabled, tab.text('code-git-note')], [true, '실행이 끝나면 커밋할 수 있습니다.']);
  tab.state.running = false;
  await tab.code.refreshGitWorkflow();
  assert.deepEqual([tab.commit.disabled, tab.commit.textContent, tab.doc.getElementById('code-git-note').hidden], [false, '파일 2개 커밋', true]);
  tab.state.git = { ...tab.state.git, files: [], changedCount: 0 };
  await tab.code.refreshGitWorkflow();
  assert.deepEqual([tab.commit.disabled, tab.commit.textContent, tab.text('code-git-note')], [true, '커밋', '커밋할 변경이 없습니다.']);
  tab.state.git = { ...tab.state.git, leftOut: [{ path: '.npmrc', after: '??', reason: 'unfamiliar' }], skippedSensitive: 1 };
  await tab.code.refreshGitWorkflow();
  assert.deepEqual([tab.commit.disabled, tab.commit.textContent], [false, '커밋'], '확인할 파일만 있으면 창에서 직접 고른다');
});

test('Git 상태를 한 번 읽지 못해도 보이던 상태와 쓰던 PR 제목이 남는다', async () => {
  const tab = codeTab({ git: { files: [file('a.js')] } });
  tab.state.fail['git-workflow'] = '연결할 수 없습니다.';
  await tab.code.refreshGitWorkflow();
  assert.equal(tab.doc.getElementById('code-git-section').hidden, true, '한 번도 읽지 못했으면 보일 것이 없다');
  tab.state.fail = {};
  await tab.code.refreshGitWorkflow();
  tab.doc.getElementById('code-git-pr-title').value = '쓰던 제목';
  tab.state.fail['git-workflow'] = '연결할 수 없습니다.';
  await tab.code.refreshGitWorkflow();
  assert.equal(tab.doc.getElementById('code-git-section').hidden, false);
  assert.deepEqual([tab.doc.getElementById('code-git-pr-title').value, tab.commit.textContent], ['쓰던 제목', '파일 1개 커밋']);
  assert.equal(tab.text('code-git-status'), 'Git 상태를 새로 읽지 못했습니다. 연결할 수 없습니다.');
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
  assert.equal(tab.commit.disabled, false, '실행이 끝나면 다시 읽는다');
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

test('Git 칸은 까닭, 버튼, 결과를 두는 자리가 있고, 따로 고르는 목록과 메시지 칸은 없다', () => {
  for (const id of ['code-git-note', 'code-git-commit-btn', 'code-git-status']) assert.match(html, new RegExp('id="' + id + '"'));
  assert.doesNotMatch(html, /code-git-(?:files|msg|draft-btn)/);
});
