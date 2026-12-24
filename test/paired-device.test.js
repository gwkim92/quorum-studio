// 짝지은 기기(/studio)의 요청은 정해 둔 필드만 받습니다(web/remote_policy.rs). 그 밖의 필드가 하나라도 있으면 Mac에 묻지도 않고 거절되므로,
// 화면이 보내는 요청이 그 목록을 벗어나지 않는지 확인합니다.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import { composerRequest, inlinePlanSelection } from '../public/composer-extras.js';

const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
const policy = readFileSync(new URL('../crates/quorum-native/src/web/remote_policy.rs', import.meta.url), 'utf8').split('#[cfg(test)]')[0];
const part = (head, end) => {
  const from = app.indexOf(head);
  assert.notEqual(from, -1, head);
  return app.slice(from, app.indexOf(end, from) + end.length);
};
const plain = value => JSON.parse(JSON.stringify(value));
// 요청 하나에 받는 필드입니다. 동작의 이름과 설명 뒤에 필드 이름의 목록이 옵니다.
const accepted = action => /&\[([^\]]*)\]/u.exec(policy.slice(policy.lastIndexOf(`"${action}" => `)))[1].match(/\w+/gu);

// 확인을 기다리는 계획이 있으면 화면은 골라 둔 작업(planSelection)을 함께 보냈고, 짝지은 기기에서는 어떤 글도 보낼 수 없었습니다.
test('계획이 확인을 기다리는 동안에도 짝지은 기기의 글은 받아 주는 필드만 보낸다', async () => {
  const plan = { id: 'p1', status: 'pending', tasks: [{ id: 't1', instruction: '고치세요.' }] };
  const send = async studioPage => {
    const sent = [], fields = { draft: { value: '이 계획에서 무엇이 바뀌나요?' } };
    const scope = {
      room: { id: 'a', plan }, studioPage, sending: false, savingComputerUse: false, composerTaskId: '', composerError: '', inlinePlanId: 'p1',
      inlinePlanDrafts: new Map([['t1', { checked: true, instruction: '고치세요.' }]]), inlinePlanSelection, composerRequest, roomCommands: () => [],
      $: id => (fields[id] ??= { value: '', textContent: '', hidden: true }), running: () => false, awaitingRun: () => false, readOnlyTask: () => false,
      composerExtras: { isUploading: () => false, getOutgoingAttachments: () => [], hideMentionPopover() {}, clearAttachments() {} }, citationsUi: undefined, voiceUi: undefined,
      window: { quorumNativeClassic: true }, nativeBrowserRequest: () => false, clearContinuation() {}, nameFromRequest: async () => {}, route: id => '/api/rooms/' + id, draftScope: id => id, savedDraft: () => '', keepDraft() {},
      renderComposer() {}, renderTask() {}, render() {}, takeRoom() {}, api: async (path, body) => { if (body) sent.push(plain(body)); return { runId: 'r1' }; },
    };
    runInNewContext(part('async function sendMessage(', '\n}\n') + '\nglobalThis.send = sendMessage;', scope);
    await scope.send({ textarea: fields.draft });
    assert.equal(scope.composerError, '');
    return sent[0];
  };
  const [remote, local] = [await send(true), await send(false)];
  assert.deepEqual(local.planSelection, { planId: 'p1', taskIds: ['t1'] }, '이 Mac의 화면은 고른 작업을 알린다');
  assert.equal(remote.text, '이 계획에서 무엇이 바뀌나요?');
  const fields = accepted('message" | "messages');
  assert.deepEqual(Object.keys(remote).filter(key => !fields.includes(key)), []);
});

// 병합하면서 작업 사본까지 지우는 요청은 짝지은 기기에서 받지 않습니다. 병합만 하는 요청은 Mac에서 한 번 묻고 받습니다.
test('짝지은 기기에서는 작업 사본을 지우지 않고 병합만 한다', async () => {
  const merge = async studioPage => {
    const asked = [], sent = [];
    let click;
    runInNewContext(part('function agreeToMerge(', '\n}\n') + part("$('task-worktree-merge')?.addEventListener(", '\n});'), {
      studioPage, $: () => ({ addEventListener: (_, act) => { click = act; } }), window: { confirm: text => asked.push(text) },
      api: async (path, body) => { if (body) sent.push(plain(body)); return { canMerge: true, worktreeBranch: 'quorum/t1', aheadCount: 2, mainBranch: 'main' }; },
      room: { id: 'r1' }, sessionTaskId: 't1', taskById: () => ({ id: 't1', worktree: '/copies/t1' }), route: () => '/api/rooms/r1', running: () => false, sending: false,
      fetchGitInfo: async () => {}, render() {}, takeRoom() {}, statusText() {},
    });
    await click();
    return { asked: asked[0], sent };
  };
  const remote = await merge(true);
  assert.deepEqual(Object.keys(remote.sent[0]).filter(key => !accepted('worktree-merge').includes(key)), []);
  assert.doesNotMatch(remote.asked, /정리/u, '하지 않는 일을 묻지 않는다');
  assert.deepEqual((await merge(false)).sent, [{ worktree: '/copies/t1', cleanup: true }]);
  assert.match(part('function renderTask(', '\n}\n'), /\$\('task-worktree-remove'\)\.hidden = studioPage;/u);
});

// 화면이 스스로 보내는 요청입니다. 세션을 열 때마다 거절된 요청이 콘솔에 쌓였습니다.
test('Mac에서만 받는 요청은 짝지은 기기에서 보내지 않는다', async t => {
  const calls = [];
  const before = { location: globalThis.location, fetch: globalThis.fetch };
  t.after(() => Object.assign(globalThis, before));
  Object.assign(globalThis, { location: { pathname: '/studio', origin: 'https://mac.test' }, fetch: async path => { calls.push(path); return { ok: true, json: async () => ({}) }; } });
  const client = await import('../public/api-client.js?paired');
  client.startStudioSession('0'.repeat(32));
  for (const name of ['project-mcp', 'project-cli', 'daemons', 'seen', 'settings']) {
    assert.doesNotMatch(policy, new RegExp(`"${name}"`, 'u'), name + ': 이제 받는 요청이면 화면도 보내야 한다');
    await assert.rejects(client.api('/api/rooms/r1/' + name), { status: 403, message: /Mac에서 사용하세요/u });
  }
  assert.deepEqual(calls, []);
  await client.api('/api/rooms/r1/git-info');
  await client.api('/api/rooms/r1');
  assert.deepEqual(calls, ['/api/rooms/r1/git-info', '/api/rooms/r1']);
});
