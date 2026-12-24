// An agent that says nothing for a long time. The host limit is short here, so
// that these checks need no real waiting time. It counts from the start of the
// turn, and on a busy machine the fake agent can need more than a second for it.
import assert from 'node:assert/strict';
import {readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';

const LIMIT = 3000;
const LONGER = LIMIT + 1000;
const partial = '첫째 파일은 확인했습니다. 할인 순서가 바뀌어 있습니다.';
const cli = `#!${process.execPath}
import {existsSync, readFileSync, writeFileSync} from 'node:fs';
const print = row => console.log(JSON.stringify(row));
if (process.argv.includes('--print')) {
  const again = existsSync('prompt');
  writeFileSync('prompt', readFileSync(0));
  const plan = readFileSync('plan', 'utf8');
  if (plan === 'command') {
    print({type: 'assistant', message: {content: [{type: 'tool_use', id: 'c', name: 'Bash', input: {}}]}});
    setTimeout(() => {
      print({type: 'user', message: {content: [{type: 'tool_result', tool_use_id: 'c', content: 'ok'}]}});
      print({type: 'result', result: '테스트를 마쳤습니다.'});
    }, ${LONGER});
  } else if (again) {
    print({type: 'result', result: '둘째 파일까지 확인했습니다.'});
  } else {
    print({type: 'stream_event', event: {type: 'content_block_delta', delta: {type: 'text_delta', text: '${partial}'}}});
    setInterval(() => {}, 1000);
  }
}`;

async function setup(t, plan) {
  const {home, projects, start} = fixture(t, {env: {QUORUM_SILENCE_LIMIT: String(LIMIT)}});
  const root = projects[0].root;
  writeFileSync(join(home, 'claude'), cli, {mode: 0o700});
  writeFileSync(join(root, 'plan'), plan);
  const {classic} = await start();
  const path = 'rooms/' + (await classic('rooms', {body: {name: '무응답', workspace: root}, status: 201})).id;
  const settled = async runId => {
    for (let i = 0; i < 400; i++) {
      const view = await classic(path);
      if (view.run?.id === runId && !['running', 'stopping'].includes(view.run.status)) return view;
      await delay(40);
    }
    assert.fail('the run did not end');
  };
  const ask = async () => (await classic(path + '/message', {body: {text: '@클로 파일을 확인해줘', mode: 'discuss'}, status: 202})).runId;
  return {classic, path, ask, settled, prompt: () => readFileSync(join(root, 'prompt'), 'utf8')};
}

test('a silent turn ends at the chosen limit, keeps its text and goes on from it', async t => {
  const {classic, path, ask, settled, prompt} = await setup(t, 'silent');
  const ended = await settled(await ask());
  assert.equal(ended.run.status, 'error');
  const kept = ended.messages.at(-1);
  assert.ok(kept.text.startsWith(partial + '\n\n'), kept.text);
  assert.match(kept.text, /오래 응답하지 않아 멈췄습니다/u);
  assert.equal(kept.failure.kind, 'timeout');
  assert.ok(!prompt().includes(partial));

  const {runId} = await classic(path + '/retry-message', {body: {messageId: kept.id}, status: 202});
  const done = await settled(runId);
  assert.equal(done.run.status, 'done');
  assert.equal(done.messages.at(-1).text, '둘째 파일까지 확인했습니다.');
  assert.ok(prompt().includes(partial));
  assert.ok(!prompt().includes('오래 응답하지 않아'));
});

test('a command that prints nothing is not the silence of the agent', async t => {
  const {ask, settled} = await setup(t, 'command');
  const view = await settled(await ask());
  assert.equal(view.run.status, 'done', view.run.error);
  assert.equal(view.messages.at(-1).text, '테스트를 마쳤습니다.');
});

test('a room decides about the limit by itself', async t => {
  const {classic, path, ask, settled} = await setup(t, 'silent');
  assert.equal((await classic(path)).silenceLimit, 1);
  const set = (silenceLimit, status) => classic(path + '/settings', {body: {name: '무응답', silenceLimit}, status});
  await set(4, 400);
  assert.equal((await set(10)).silenceLimit, 10);
  assert.equal((await set(0)).silenceLimit, 0);
  const runId = await ask();
  await delay(LONGER);
  const {run} = await classic(path);
  assert.deepEqual([run.id, run.status], [runId, 'running']);
  await classic(path + '/stop', {body: {}});
  assert.equal((await settled(runId)).run.status, 'stopped');
});
