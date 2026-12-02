import assert from 'node:assert/strict';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { runProvider } from '../lib/providers.js';

async function fixture(t, hang = false) {
  const cwd = await mkdtemp(join(tmpdir(), 'hablyu-timeout-'));
  t.after(() => rm(cwd, { recursive: true, force: true }));
  const bin = join(cwd, 'fixture-claude');
  const source = `#!/usr/bin/env node
    process.stdout.write(JSON.stringify({type: 'system', subtype: 'init', session_id: 'fixture-session'}) + '\\n');
    if (${hang}) setInterval(() => {}, 1000);
    else process.stdout.write(JSON.stringify({type: 'result', result: process.argv.includes('--max-turns') ? 'capped' : 'ready'}) + '\\n');
  `;
  await writeFile(bin, source, { mode: 0o700 });
  for (const key of ['CLAUDE_BIN', 'HABLYU_TURN_TIMEOUT']) {
    const previous = process.env[key];
    t.after(() => {
      if (previous === undefined) delete process.env[key];
      else process.env[key] = previous;
    });
  }
  process.env.CLAUDE_BIN = bin;
  delete process.env.HABLYU_TURN_TIMEOUT;
  return { cwd, prompt: 'fixture request', onModel() {}, onSession() {}, onContext() {}, onText() {}, onActivity() {} };
}

test('discussion and work start with the two-hour timeout without imposing a Claude turn cap', async t => {
  const options = await fixture(t);
  const timeout = t.mock.method(AbortSignal, 'timeout');
  for (const writable of [false, true]) {
    const signal = new AbortController().signal;
    assert.equal(await runProvider('claude', { ...options, signal, writable }), 'ready');
  }
  assert.deepEqual(timeout.mock.calls.map(call => call.arguments[0]), [7_200_000, 7_200_000]);
});

test('the configured deadline expires and user cancellation can stop a running provider', async t => {
  const options = await fixture(t, true);
  process.env.HABLYU_TURN_TIMEOUT = '100';
  await assert.rejects(runProvider('claude', { ...options, signal: new AbortController().signal }), /제한 시간 1초/);

  delete process.env.HABLYU_TURN_TIMEOUT;
  const controller = new AbortController();
  const stopped = new Error('사용자가 중단함');
  await assert.rejects(runProvider('claude', {
    ...options,
    signal: controller.signal,
    onSession() { controller.abort(stopped); },
  }), error => error === stopped);
});

test('runProvider resets stale session and retries once when resume fails', async t => {
  const cwd = await mkdtemp(join(tmpdir(), 'hablyu-resume-'));
  t.after(() => rm(cwd, { recursive: true, force: true }));
  const bin = join(cwd, 'fixture-claude-resume');
  await writeFile(bin, `#!/usr/bin/env node
    if (process.argv.includes('--resume')) {
      process.stderr.write('No conversation found with session ID stale-123\\n');
      process.exit(1);
    }
    process.stdout.write(JSON.stringify({ type: 'system', subtype: 'init', session_id: 'fresh-456' }) + '\\n');
    process.stdout.write(JSON.stringify({ type: 'result', result: 'recovered-ok', session_id: 'fresh-456' }) + '\\n');
  `, { mode: 0o700 });
  const prev = process.env.CLAUDE_BIN;
  t.after(() => {
    if (prev === undefined) delete process.env.CLAUDE_BIN;
    else process.env.CLAUDE_BIN = prev;
  });
  process.env.CLAUDE_BIN = bin;
  const events = [];
  let savedSession = 'stale-123';
  const result = await runProvider('claude', {
    cwd,
    prompt: 'hello',
    session: savedSession,
    signal: new AbortController().signal,
    onSession(id) { savedSession = id; events.push(['session', id]); },
    onSessionReset() { savedSession = null; events.push(['reset']); },
    onActivity(kind) { events.push(['activity', kind]); },
    onText() {},
    onModel() {},
    onContext() {},
  });
  assert.equal(result, 'recovered-ok');
  assert.equal(savedSession, 'fresh-456');
  assert(events.some(e => e[0] === 'reset'));
  assert(events.some(e => e[0] === 'activity' && e[1] === 'retrying'));
});

test('runProvider preserves structured outputs longer than 24000 characters without truncating JSON', async t => {
  const cwd = await mkdtemp(join(tmpdir(), 'hablyu-long-'));
  t.after(() => rm(cwd, { recursive: true, force: true }));
  const bin = join(cwd, 'fixture-claude-long');
  await writeFile(bin, `#!/usr/bin/env node
    const longText = 'A'.repeat(30000);
    const payload = JSON.stringify({ message: longText, consultations: [], questions: [] });
    process.stdout.write(JSON.stringify({ type: 'system', subtype: 'init', session_id: 'long-1' }) + '\\n');
    process.stdout.write(JSON.stringify({ type: 'result', result: payload, session_id: 'long-1' }) + '\\n');
  `, { mode: 0o700 });
  const prev = process.env.CLAUDE_BIN;
  t.after(() => {
    if (prev === undefined) delete process.env.CLAUDE_BIN;
    else process.env.CLAUDE_BIN = prev;
  });
  process.env.CLAUDE_BIN = bin;
  const output = await runProvider('claude', {
    cwd,
    prompt: 'long response',
    signal: new AbortController().signal,
    onSession() {},
    onActivity() {},
    onText() {},
    onModel() {},
    onContext() {},
  });
  const parsed = JSON.parse(output);
  assert.equal(parsed.message.length, 30000);
});

test('codex enables loopback network access and routes non-computer MCP approvals while gating cua_repl', async t => {
  const cwd = await mkdtemp(join(tmpdir(), 'hablyu-codex-mcp-'));
  t.after(() => rm(cwd, { recursive: true, force: true }));
  const bin = join(cwd, 'fixture-codex');
  await writeFile(bin, `#!/usr/bin/env node
    import readline from 'node:readline';
    const rl = readline.createInterface({ input: process.stdin });
    const send = msg => process.stdout.write(JSON.stringify(msg) + '\\n');
    let threadApproval;
    const decisions = {};
    rl.on('line', line => {
      if (!line.trim()) return;
      const msg = JSON.parse(line);
      if (msg.method === 'initialize') return send({ id: msg.id, result: {} });
      if (msg.method === 'thread/start') {
        threadApproval = msg.params?.approvalPolicy;
        return send({ id: msg.id, result: { thread: { id: 'thread-1' }, model: 'gpt-5.4' } });
      }
      if (msg.method === 'skills/list') return send({ id: msg.id, result: { data: [{ skills: [] }] } });
      if (msg.method === 'turn/start') {
        send({ id: msg.id, result: {} });
        send({
          id: 9001,
          method: 'mcpServer/elicitation/request',
          params: {
            threadId: 'thread-1',
            serverName: 'rea',
            mode: 'form',
            _meta: { codex_approval_kind: 'mcp_tool_call', tool_name: 'list_browser_targets' },
          },
        });
        send({
          id: 9002,
          method: 'mcpServer/elicitation/request',
          params: {
            threadId: 'thread-1',
            serverName: 'cua_repl',
            mode: 'form',
            requestedSchema: { properties: { confirm: { type: 'boolean' } } },
            _meta: { codex_approval_kind: 'mcp_tool_call', tool_params_display: [{ name: 'app', value: 'Chrome' }] },
          },
        });
        return;
      }
      if (msg.id === 9001 || msg.id === 9002) {
        decisions[msg.id] = msg.result;
        if (decisions[9001] && decisions[9002]) {
          send({
            method: 'item/completed',
            params: {
              threadId: 'thread-1',
              item: { type: 'agentMessage', text: JSON.stringify({ argv: process.argv, threadApproval, decisions }) },
            },
          });
          send({ method: 'turn/completed', params: { threadId: 'thread-1', turn: { status: 'completed' } } });
        }
      }
    });
  `, { mode: 0o700 });
  const prev = process.env.CODEX_BIN;
  t.after(() => {
    if (prev === undefined) delete process.env.CODEX_BIN;
    else process.env.CODEX_BIN = prev;
  });
  process.env.CODEX_BIN = bin;
  const requests = [];
  const output = await runProvider('codex', {
    cwd,
    prompt: 'check browser targets and local server',
    computerUse: false,
    signal: new AbortController().signal,
    onSession() {},
    onActivity() {},
    onText() {},
    onModel() {},
    onContext() {},
    async onMcpPermission(req) {
      requests.push(req);
      return true;
    },
  });
  const parsed = JSON.parse(output);
  assert(parsed.argv.includes('permissions.hablyu_local.network={enabled=true,allow_local_binding=true,domains={"localhost"="allow","127.0.0.1"="allow"}}'));
  assert.deepEqual(parsed.threadApproval, { granular: { mcp_elicitations: true, rules: false, sandbox_approval: false } });
  assert.deepEqual(requests, [{ kind: 'mcp', server: 'rea', tool: 'list_browser_targets', toolId: 'list_browser_targets' }]);
  assert.deepEqual(parsed.decisions['9001'], { action: 'accept', content: {} });
  assert.deepEqual(parsed.decisions['9002'], { action: 'decline' });
});
