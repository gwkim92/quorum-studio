#!/usr/bin/env node
// Only run copies installed by rust-provider-checks.mjs in its temporary home.
import { appendFileSync, existsSync, readFileSync, writeFileSync } from 'node:fs';
import { basename, dirname } from 'node:path';
import { createInterface } from 'node:readline';

const [file, ...args] = process.argv.slice(1);
if (dirname(file) !== process.env.HOME || !existsSync('.fixture')) process.exit(2);
const provider = basename(file, '.mjs');
const acp = provider === 'anti';
const scenario = readFileSync('.fixture', 'utf8');
// It lies in the project. Only a log may grow there while a review reads.
const log = row => appendFileSync('calls.log', JSON.stringify(row) + '\n');
const send = row => process.stdout.write(JSON.stringify(acp ? { jsonrpc: '2.0', ...row } : row) + '\n');
const chunks = ['안녕 ', '🧭'];
const hang = () => new Promise(() => setInterval(() => {}, 60_000));
log({ provider, args, pid: process.pid, parent: process.ppid, profile: process.env.CODEX_HOME,
  hasHostState: ['QUORUM_DATA_DIR', 'HABLYU_DATA_DIR', 'QUORUM_AUTH_DIR', 'QUORUM_LOCAL_TOKEN', 'QUORUM_LOCAL_AUTH_DIALOG']
    .some(key => key in process.env),
  hasTurnToken: process.env.QUORUM_SHELL_TOKEN === 'temporary-mcp-secret' });

if (provider === 'claude') {
  const session = args.includes('--resume') ? args[args.indexOf('--resume') + 1] : 'new-session';
  log({ prompt: readFileSync(0, 'utf8'), session });
  if (scenario === 'hang') await hang();
  if (scenario === 'noisy') process.stderr.write('x'.repeat(200_000));
  if (session === 'expired') {
    process.stderr.write('No conversation found with session ID expired\n');
    process.exitCode = 1;
  } else {
    send({ type: 'system', subtype: 'init', model: 'fixture-v1', session_id: session });
    if (scenario !== 'after-open') {
      for (const text of chunks) send({ type: 'stream_event', event: { type: 'content_block_delta', delta: { type: 'text_delta', text } } });
    }
    if (scenario === 'partial' || scenario === 'after-open') send({ type: 'result', is_error: true, result: 'Session expired' });
    else if (scenario === 'workflow') {
      writeFileSync('fixture.txt', 'ready');
      send({ type: 'result', structured_output: { message: 'fixture.txt 저장', status: 'done', reason: 'none' } });
    } else send({ type: 'result', structured_output: { message: chunks.join('') } });
  }
} else {
  let unarchived = false;
  let pending;
  function complete(id, session, messages = chunks) {
    for (const text of messages) {
      if (acp) send({ method: 'session/update', params: { sessionId: session, update: {
        sessionUpdate: 'agent_message_chunk', content: { type: 'text', text },
      } } });
      else send({ method: 'item/agentMessage/delta', params: { threadId: session, delta: text } });
    }
    if (acp) send({ id, result: { stopReason: 'end_turn' } });
    else send({ method: 'turn/completed', params: { threadId: session, turn: { status: 'completed' } } });
  }

  for await (const line of createInterface({ input: process.stdin })) {
    const { id, method, params, result, error, jsonrpc } = JSON.parse(line);
    const reply = result => send({ id, result });
    const fail = message => send({ id, error: { code: -32001, message } });
    if (acp && jsonrpc !== '2.0') throw Error('Expected ACP JSON-RPC');
    if (method === 'fixture/latePermission') {
      send({ id: 'late', method: 'mcpServer/elicitation/request', params: {
        threadId: 'new-session', serverName: 'fixture', mode: 'form',
        _meta: { codex_approval_kind: 'mcp_tool_call', tool_name: 'example' },
      } });
      continue;
    }
    if (!method && id === 'late') {
      log({ lateReply: error || result });
      continue;
    }
    if (!method && id === 'ask') {
      log({ permission: result });
      complete(pending.id, pending.session);
      continue;
    }
    log({ method });
    if (method === 'initialize') {
      if (scenario === 'hang-init') await hang();
      const capabilities = scenario === 'legacy' ? { loadSession: true } : { sessionCapabilities: { resume: {} } };
      reply({ agentCapabilities: scenario === 'no-resume' ? {} : capabilities });
    } else if (method === 'thread/unarchive') {
      unarchived = true;
      reply({});
    } else if (['thread/start', 'thread/resume', 'session/new', 'session/load', 'session/resume'].includes(method)) {
      const session = params.threadId || params.sessionId || 'new-session';
      log({ session });
      if (scenario === 'disconnect-always' || (scenario === 'disconnect-once' && !existsSync('once'))) {
        writeFileSync('once', 'disconnected');
        process.exit(1);
      }
      if (session === 'expired') fail('Session not found');
      else if (session === 'archived' && !unarchived) fail('Thread archived');
      else if (acp) reply({ sessionId: session, models: { currentModelId: 'fixture-v1' } });
      else reply({ thread: { id: session }, model: 'fixture-v1' });
    } else if (method === 'turn/start' || method === 'session/prompt') {
      const session = params.threadId || params.sessionId;
      const prompt = (params.input || params.prompt)[0].text;
      log({ prompt });
      if (scenario === 'hang') await hang();
      if (scenario === 'disconnect-after-prompt') process.exit(1);
      if (scenario === 'after-open') {
        fail('Session expired');
        continue;
      }
      if (prompt === 'quota') {
        fail('429 usage limit');
        continue;
      }
      if (!acp) reply({});
      if (scenario === 'workflow') {
        const schema = params.outputSchema?.properties;
        const result = schema?.action ? {
          action: 'work', message: '두 단계로 진행합니다.', tasks: [
            { stepId: 'prepare', agent: 'codex', title: '준비', instruction: '값 결정', dependsOn: [] },
            { stepId: 'write', agent: 'claude', title: '저장', instruction: 'fixture.txt 저장', dependsOn: ['prepare'] },
          ],
        } : acp && readFileSync('fixture.txt', 'utf8') === 'ready'
          ? { message: 'fixture.txt의 ready 값 확인', status: 'done', reason: 'none', verdict: 'PASS',
            checks: [{ id: 'write', status: 'passed', evidence: 'fixture.txt contains ready', command: '' }] }
          : { message: '값을 ready로 결정했습니다.', status: 'done', reason: 'none' };
        complete(id, session, [JSON.stringify(result)]);
        continue;
      }
      if (prompt === 'permission') {
        pending = { id, session };
        if (acp) send({ id: 'ask', method: 'session/request_permission', params: {
          sessionId: session, toolCall: { kind: 'edit' },
          options: [{ optionId: 'yes', kind: 'allow_once' }, { optionId: 'no', kind: 'reject_once' }],
        } });
        else send({ id: 'ask', method: 'mcpServer/elicitation/request', params: {
          threadId: session, serverName: 'fixture', mode: 'form',
          _meta: { codex_approval_kind: 'mcp_tool_call', tool_name: 'example' },
        } });
      } else {
        complete(id, session);
        if (prompt === 'exit-after-turn') {
          process.stdin.destroy();
          break;
        }
      }
    } else if (id != null) reply({});
  }
}
