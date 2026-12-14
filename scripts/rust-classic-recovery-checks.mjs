// An installed host on a private loopback port. No homes, providers or
// credentials outside the fixture are used.
import assert from 'node:assert/strict';
import {once} from 'node:events';
import {existsSync, readFileSync, writeFileSync} from 'node:fs';
import {createServer} from 'node:net';
import {join} from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';

async function host(t, mode = 'discuss') {
  const {home, config, start, projects} = fixture(t);
  const workspace = projects[mode === 'discuss' ? 1 : 0].root;
  const step = { stepId: 'edit', agent: 'claude', title: '문서 수정', instruction: '문서 수정', write: true, dependsOn: [] };
  const plan = JSON.stringify({type:'result',result:JSON.stringify({summary:'수정',tasks:[step],reviewer:'claude'})});
  const server = createServer();
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const port = server.address().port;
  server.close();
  await once(server, 'close');
  writeFileSync(config, JSON.stringify({port, projects}));
  writeFileSync(join(home, 'claude'), String.raw`#!/bin/sh
case "$*" in
  "--version") printf 'fixture 1.0.0\n' ;;
  "auth status --json") printf '%s\n' '{"loggedIn":true,"planTier":"max"}' ;;
  "--print --input-format stream-json "*)
    IFS= read -r first || exit 1
    printf '%s\n' '{"type":"control_response","response":{"request_id":"1","subtype":"success","response":{"models":[{"value":"demo"}]}}}'
    IFS= read -r second || exit 1
    used=100
    if [ -f "$HOME/restored" ]; then used=2; fi
    printf '%s\n' "$used" >> "$HOME/probes"
    printf '{"type":"control_response","response":{"request_id":"2","subtype":"success","response":{"rate_limits_available":true,"rate_limits":{"five_hour":{"utilization":%s}}}}}\n' "$used"
    ;;
  "--print --verbose "*)
    printf '%s\n' "$*" >> "$HOME/calls"
    /bin/cat > "$HOME/prompt"
    if [ -f "$HOME/pause-once" ] && [ ! -f "$HOME/first-prompt" ]; then
      /bin/cp "$HOME/prompt" "$HOME/first-prompt"
      printf '%s\n' '{"type":"stream_event","event":{"delta":{"type":"text_delta","text":"첫 단락을 검토했습니다."}}}'
      printf '%s\n' '{"type":"result","is_error":true,"error":{"type":"usage_limit_reached"}}'
      exit 1
    fi
    case "$(/bin/cat "$HOME/prompt")" in
      *"작업 계획만 작성"*) printf '%s\n' '${plan}';;
      *"VERIFY_VERDICT"*) printf '%s\n' '{"type":"result","result":"문서 변경 확인\nVERIFY_VERDICT PASS"}';;
      *) printf '%s\n' '{"type":"result","result":"처음 전송한 답변"}';;
    esac
    ;;
  *) exit 8;;
esac
`, {mode: 0o700});
  const {classic, close} = await start();
  const name = '한도 대기';
  const room = await classic('rooms', {body: {name, workspace, autoResumeOnLimit: true}, status: 201});
  assert.equal(room.autoResumeOnLimit, false);
  const path = 'rooms/' + room.id;
  const settings = autoResumeOnLimit => classic(path + '/settings', {
    body: {name, workspace, enabledAgents: ['claude'], autoResumeOnLimit},
  });
  const details = await classic('connections?details=yes&refresh=yes');
  assert.equal(details.find(a => a.id === 'claude').quota[0].remaining, 0);
  const dispatch = async (text = mode === 'discuss' ? '문서 위치 확인' : '문서 수정') => {
    const request = await classic(path + '/message', {body: {text, mode}, status: 202});
    return request.runId;
  };
  const restore = () => writeFileSync(join(home, 'restored'), '1');
  const calls = () => existsSync(join(home, 'calls')) ? readFileSync(join(home, 'calls'), 'utf8').trim().split('\n') : [];
  return {classic, close, start, home, path, settings, dispatch, restore, calls};
}

async function poll(classic, path, done) {
  let room;
  for (let i = 0; i < 125; i++) {
    room = await classic(path);
    if (done(room)) return room;
    await delay(40);
  }
  assert.fail('Last observed run ' + JSON.stringify(room?.run));
}

test('quota refresh dispatches an opted-in, unstarted read-only request exactly once', async t => {
  const {classic, home, path, settings, dispatch, restore, calls} = await host(t);
  const opted = await settings(true);
  assert.equal(opted.autoResumeOnLimit, true);
  // The original cached quota is still 0. Only the next live probe sees 98%.
  restore();
  const first = await dispatch();
  const result = await poll(classic, path, r => r.run?.id !== first && r.run?.status === 'done');
  assert.equal(result.limitRecovery.runId, first);
  assert.deepEqual(result.limitRecovery.recoveredAgents, ['claude']);
  assert.equal(result.history.find(r => r.id === first).lastErrorClass, 'usage_limit');
  assert.equal(result.messages.filter(m => m.author === 'user').length, 1);
  const failure = result.messages.find(m => m.runId === first && m.failure);
  assert.equal(failure.failure.retryable, false);
  assert.equal(result.run.write, false);
  assert.equal(result.messages.at(-1).text, '처음 전송한 답변');
  assert.match(readFileSync(join(home, 'prompt'), 'utf8'), /문서 위치 확인/u);
  assert.ok(!JSON.stringify(result).includes('nativeResumeRequest'));
  await classic(path + '/retry-message', {body: {messageId: failure.id}, status: 409});
  await delay(1100);
  assert.equal(calls().length, 1);
  assert.doesNotMatch(calls()[0], /Bash|Write|Edit|bypassPermissions/u);
});

test('later opt-in and toggling consent never re-arm an old request', async t => {
  const {classic, path, settings, dispatch, restore, calls} = await host(t);
  await settings(false);
  await dispatch();
  const old = await poll(classic, path, r => r.run?.status === 'error');
  assert.equal(old.run.error, 'QUOTA_LIMIT');
  await settings(true);
  const current = await dispatch();
  await poll(classic, path, r => r.run?.id === current && r.run.status === 'error');
  await settings(false);
  await settings(true);
  restore();
  await delay(1300);
  assert.deepEqual(calls(), []);
  assert.equal((await classic(path)).run.id, current);
});

test('restarting a host cannot automatically dispatch an earlier pending prompt', async t => {
  const {classic, close, start, path, settings, dispatch, restore, calls} = await host(t);
  await settings(true);
  const current = await dispatch();
  await poll(classic, path, r => r.run?.id === current && r.run.status === 'error');
  await close();
  restore();
  const restarted = await start();
  await delay(1200);
  assert.equal((await restarted.classic(path)).run.status, 'error');
  assert.deepEqual(calls(), []);
});


test('quota recovery of an explicitly requested edit starts before planning and never repeats a completed step', async t => {
  const {classic, path, settings, dispatch, restore, calls} = await host(t, 'work');
  await settings(true);
  restore();
  const id = await dispatch();
  const room = await poll(classic, path, r => r.run?.id !== id && ['done','error'].includes(r.run?.status));
  assert.equal(room.run.status, 'done', room.run.error);
  assert.equal(room.run.mode, 'work');
  assert.equal(room.run.write, true);
  assert.equal(room.limitRecovery.runId, id);
  assert.equal(room.messages.filter(m => m.author === 'user').length, 1);
  assert.equal(calls().filter(c => c.includes('Edit,Write')).length, 1);
  assert.equal(calls().length, 3);
  assert.doesNotMatch(calls().join(' '), /Bash|bypassPermissions/);
});

test('a named reader waits for its own recovered account without widening the provider pool', async t => {
  const {classic, home, path, settings, dispatch, restore, calls} = await host(t);
  await settings(true);
  restore();
  const id = await dispatch('@클로 문서 위치 확인');
  const room = await poll(classic, path, r => r.run?.id !== id && r.run?.status === 'done');
  assert.equal(room.limitRecovery.runId, id);
  assert.deepEqual(room.limitRecovery.recoveredAgents, ['claude']);
  assert.equal(calls().length, 1);
  assert.match(readFileSync(join(home, 'prompt'), 'utf8'), /@클로 문서 위치 확인/u);
  assert.doesNotMatch(calls()[0], /Bash|Write|Edit|bypassPermissions/u);
});

for (const [scenario, starts, delivered, status] of [
  ['disconnect-once', 2, 1, 'done'],
  ['disconnect-always', 2, 0, 'error'],
  ['disconnect-after-prompt', 1, 1, 'error'],
]) {
  test('classic named request gates retries at the first prompt byte · ' + scenario, async t => {
    const {home, start, projects} = fixture(t);
    const workspace = projects[1].root;
    writeFileSync(join(workspace, '.fixture'), scenario);
    const fake = readFileSync(new URL('./fixtures/provider-cli.mjs', import.meta.url), 'utf8')
      .replace('#!/usr/bin/env node', '#!' + process.execPath);
    writeFileSync(join(home, 'codex'), fake, {mode: 0o700});
    const {classic} = await start();
    const room = await classic('rooms', {body: {name: '재연결', workspace}, status: 201});
    const path = 'rooms/' + room.id;
    const {runId} = await classic(path + '/message', {body: {text: '@코덱 확인해 줘', mode: 'discuss'}, status: 202});
    const done = await poll(classic, path, r => r.run?.id === runId && ['done', 'error'].includes(r.run.status));
    const calls = readFileSync(join(workspace, 'calls.jsonl'), 'utf8').trim().split('\n').map(line => JSON.parse(line));
    assert.equal(calls.filter(row => row.method === 'thread/start').length, starts);
    assert.equal(calls.filter(row => row.method === 'turn/start').length, delivered);
    assert.equal(done.run.status, status, done.run.error);
  });
}

test('an interrupted quota-limited turn receives a fresh continuation once', async t => {
  const {classic, home, path, settings, dispatch, restore, calls} = await host(t);
  await settings(true);
  restore();
  const refreshed = await classic('connections?details=yes&refresh=yes');
  assert.ok(refreshed.find(a => a.id === 'claude').quota[0].remaining > 0);
  writeFileSync(join(home, 'pause-once'), '1');
  const id = await dispatch('@클로 문서 전체를 검토해 줘');
  const room = await poll(classic, path, r => r.run?.id !== id && r.run?.status === 'done');
  assert.equal(room.limitRecovery.runId, id);
  assert.deepEqual(room.limitRecovery.recoveredAgents, ['claude']);
  assert.equal(room.messages.filter(m => m.author === 'user').length, 1);
  assert.ok(room.messages.some(m => m.runId === id && m.text.includes('첫 단락을 검토했습니다.')));
  const first = readFileSync(join(home, 'first-prompt'), 'utf8');
  const second = readFileSync(join(home, 'prompt'), 'utf8');
  assert.notEqual(first, second);
  assert.match(second, /중단된 지점에서 남은 작업만/u);
  assert.match(second, /첫 단락을 검토했습니다/u);
  assert.doesNotMatch(second, /한도를 모두 소진했습니다/u);
  assert.equal(calls().length, 2);
  assert.doesNotMatch(calls().join(' '), /Bash|Write|Edit|bypassPermissions/u);
});
