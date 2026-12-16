import assert from 'node:assert/strict';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { connections, failureKind, loginStatus, runProvider } from '../lib/providers.js';
import { failureKindOf } from '../lib/collab-protocol.js';
import { createAntiWireHandler, createClaudeWireHandler } from '../lib/provider-wire.js';
import { antiFailure } from '../lib/provider-failure.js';

test('provider and collaboration classify the same structured errors and standalone legacy CLI notices', () => {
  for (const classify of [failureKind, failureKindOf]) {
    for (const message of [
      'connect ECONNREFUSED 127.0.0.1:429', 'port 1429', '429', 'quota', 'disk quota exceeded',
      'Failed to query rate limits or credit balance', 'Maximum token limit exceeded', '사용 한도 확인 오류',
      'Invalid API key, unable to check quota', 'test fixture: rate limit exceeded (429)', 'login.js:401', 'OAuth test',
      'HTTP 429 handling test failed', 'status 429 is the expected test response',
    ]) {
      assert.notEqual(classify(Error(message)), 'quota', message);
    }
    for (const message of [
      '429 usage limit', 'API Error: 429 Too Many Requests', 'rate limit exceeded (429)',
      "You've hit your 5-hour limit · resets 4am (Asia/Seoul)", 'Claude AI usage limit reached|1736000000',
      'Usage limit reached · resets at 4:30pm (UTC)', 'Credit balance is too low', 'Quota exceeded for this account',
    ]) assert.equal(classify(Error(message)), 'quota', message);
    for (const details of [{ code: 429 }, { statusCode: '429' }, { code: 'rate_limit_error' }, { code: 'insufficient_quota' }]) {
      assert.equal(classify({ ...details, message: 'No conversation found' }), 'quota');
    }
    for (const details of [{ status: 503 }, { code: 403 }, { code: -32603 }, { code: 'invalid_request_error' }]) {
      assert.notEqual(classify({ ...details, message: 'HTTP 429 Too Many Requests' }), 'quota');
    }
    assert.equal(classify({ code: 'authentication_failed', message: 'Usage limit reached' }), 'connection');
    assert.equal(classify({ status: 401, message: 'HTTP 429' }), 'connection');
    assert.equal(classify(Error('login.js:401')), 'unknown');
  }
});

test('Antigravity accepts a standalone ACP notice and leaves quoted notices alone', () => {
  const example = '⚠️ RESOURCE_EXHAUSTED (code 8): Resource has been exhausted.';
  const previews = [];
  const wire = createAntiWireHandler({ onText: text => previews.push(text) });
  wire.setReceiving(true);
  for (const text of [example.slice(0, 5), example.slice(5)]) {
    wire.notify('session/update', { update: { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text } } });
  }
  assert.deepEqual(previews, []);
  assert.equal(failureKind(antiFailure(wire.getState().text)), 'quota');
  assert.equal(failureKind(antiFailure('⚠ UNAUTHENTICATED (code 16): quota')), 'connection');
  assert.equal(antiFailure('Example\n' + example), null);
  assert.equal(antiFailure('⚠ Individual quota reached.\nExample error output.'), null);
});

test('Claude uses only terminal failures, prioritizing their status over earlier events, results or stderr', () => {
  const result = { type: 'result', is_error: true };
  const rejected = { type: 'rate_limit_event', rate_limit_info: { status: 'rejected' } };
  const assistant = { type: 'assistant', error: 'rate_limit' };
  const fail = (kind, ...events) => {
    const wire = createClaudeWireHandler();
    events.forEach(wire.onLine);
    assert.throws(() => wire.finish(1, 'API Error: 429 Too Many Requests'), error => failureKind(error) === kind);
  };
  fail('connection', rejected, assistant, { ...result, api_error_status: 401, result: 'Usage limit reached' });
  fail('connection', { ...assistant, error: 'authentication_failed' }, { ...result, result: 'HTTP 429' });
  fail('quota', { ...result, api_error_status: 429, result: 'Authentication required' });
  fail('quota', assistant, result);
  fail('quota', rejected, result);
  fail('unknown', { ...assistant, parent_tool_use_id: 'child' }, result);
  fail('unknown', { ...rejected, rate_limit_info: { status: 'allowed_warning' } }, result);
  fail('unknown', { ...result, result: 'Failed to fetch quota' });
  const success = createClaudeWireHandler();
  success.onLine(rejected);
  success.onLine({ type: 'result', is_error: false, result: 'Usage limit reached' });
  assert.equal(success.finish(), 'Usage limit reached');
});

async function fixture(t, key, script) {
  const cwd = await mkdtemp(join(tmpdir(), 'quorum-provider-status-'));
  const bin = join(cwd, 'fake-cli');
  const previous = process.env[key];
  t.after(async () => {
    if (previous === undefined) delete process.env[key];
    else process.env[key] = previous;
    await rm(cwd, { recursive: true, force: true });
  });
  await writeFile(bin, '#!/usr/bin/env node\n' + script, { mode: 0o700 });
  process.env[key] = bin;
  return { cwd, prompt: 'p', signal: AbortSignal.timeout(30_000), onSession() {}, onActivity() {}, onText() {} };
}

test('Claude propagates quota flags and reset only for an actual limit and never retries 401 as a missing session', async t => {
  const reset = Math.floor(Date.now() / 1000) + 3600;
  const args = await fixture(t, 'CLAUDE_BIN', `
    const status = Number(require('node:fs').readFileSync(0, 'utf8'));
    if (!process.argv.includes('--resume')) throw Error('unexpected retry');
    if (status === 429) console.log(JSON.stringify({type:'rate_limit_event',rate_limit_info:{status:'rejected',resetsAt:${reset}}}));
    console.log(JSON.stringify({type:'result',is_error:true,api_error_status:status,
      result:status === 401 ? 'Session expired. Unable to check quota. Try again in 1h' : 'disk quota exceeded'}));
  `);
  const run = status => runProvider('claude', { ...args, session: 'existing', prompt: String(status) });
  await assert.rejects(run(401), err => err.kind === 'connection' && !err.quotaLimited && !err.usageLimitResetAt);
  await assert.rejects(run(500), err => err.kind === 'unknown' && !err.quotaLimited && !err.usageLimitResetAt);
  await assert.rejects(run(429), { kind: 'quota', quotaLimited: true, usageLimitResetAt: new Date(reset * 1000).toISOString() });
});

test('Codex keeps the JSON-RPC status and turn error metadata without exposing diagnostics', async t => {
  const args = await fixture(t, 'CODEX_BIN', `
    const send = row => console.log(JSON.stringify(row));
    require('node:readline').createInterface({input:process.stdin}).on('line', line => {
      const {id, method, params} = JSON.parse(line);
      if (method === 'initialize') send({id,result:{}});
      if (method === 'thread/start') send({id,result:{thread:{id:'th'},model:'demo'}});
      if (method !== 'turn/start') return;
      const {rpc, ...error} = JSON.parse(params.input[0].text);
      if (rpc) return send({id,error});
      send({id,result:{}});
      send({method:'turn/completed',params:{threadId:'th',turn:{status:'failed',error}}});
    });
  `);
  const run = details => runProvider('codex', { ...args, prompt: JSON.stringify(details) });
  for (const details of [
    { rpc: true, code: -32001, data: { httpStatusCode: 429 } },
    { codexErrorInfo: 'usageLimitExceeded' },
    { codexErrorInfo: { httpConnectionFailed: { httpStatusCode: 429 } } },
  ]) {
    await assert.rejects(run({ ...details, message: 'private test text' }), err =>
      err.quotaLimited === true && err.kind === 'quota' && !err.message.includes('private'));
  }
  for (const details of [
    { rpc: true, code: -32000, data: { httpStatusCode: 401 } },
    { codexErrorInfo: 'unauthorized' },
    { codexErrorInfo: { httpConnectionFailed: { httpStatusCode: 503 } } },
  ]) {
    await assert.rejects(run({ ...details, message: 'API Error: 429 Too Many Requests' }), err =>
      err.kind !== 'quota' && !err.quotaLimited && !err.usageLimitResetAt);
  }
});

test('probe warnings and invalid status fields do not establish login state', async t => {
  await fixture(t, 'CODEX_BIN', "console.error('Optional integration not logged in');process.exitCode = 1");
  await fixture(t, 'CLAUDE_BIN', "console.log(JSON.stringify({loggedIn:'false'}))");
  const { cwd } = await fixture(t, 'AGY_BIN', "console.log('WARNING:   Could not retrieve models')");
  assert.equal(await loginStatus('codex'), null);
  assert.equal(await loginStatus('claude'), null);
  for (const link of await connections(cwd)) assert.equal(link.loggedIn, null, link.id);
});
