import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { spawn } from 'node:child_process';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { createTurnProtocolService, protocolClaudeTool } from '../lib/turn-protocol-mcp.js';
import { claudeArgs, isCaptureCall, withCaptureServer } from '../lib/providers.js';
import { createCollaboration, checkDecision, sanitizeVisibleReply, stripInternalTags, unwrapProtocolJson } from '../lib/collaboration.js';
import { openStore } from '../lib/store.js';
import { captureScript } from '../lib/screen-capture.js';
import { passedResult } from './fixtures/verification.js';

const until = async (fn, ms = 5000) => {
  const start = Date.now();
  while (!fn()) {
    if (Date.now() - start > ms) throw new Error('Timed out waiting');
    await new Promise(r => setTimeout(r, 15));
  }
};

test('createTurnProtocolService validates, records decision/result/brief, and enforces tool scope & auth', async t => {
  let port = 0;
  const actions = [];
  const service = createTurnProtocolService({ endpoint: () => `http://127.0.0.1:${port}/api/protocol` });
  const srv = createServer((req, res) => service.handle(req, res));
  srv.listen(0, '127.0.0.1');
  await once(srv, 'listening');
  port = srv.address().port;
  t.after(() => srv.close());

  const ctx = {
    coordinator: 'codex',
    enabled: ['codex', 'claude'],
    mentioned: [],
    hasWorkspace: true,
    workspace: '/tmp/w',
    plan: null,
    tasks: [],
  };
  const session = service.open({
    tools: ['quorum_submit_decision', 'quorum_update_brief'],
    validateDecision: args => checkDecision(args, ctx),
    onAction: ev => actions.push(ev),
  });
  const call = (body, headers = {}) => fetch(`http://127.0.0.1:${port}/api/protocol`, {
    method: 'POST',
    headers: { 'content-type': 'application/json', authorization: `Bearer ${session.token}`, ...headers },
    body: JSON.stringify(body),
  });

  // Origin header rejected (browser cannot call)
  assert.equal((await call({ tool: 'quorum_update_brief', args: { goal: 'x' } }, { origin: 'http://127.0.0.1' })).status, 403);
  // Tool not opened for this turn is rejected
  assert.equal((await call({ tool: 'quorum_report_result', args: { status: 'done' } })).status, 403);
  // Invalid decision returns HTTP 400 so LLM can retry
  const badDec = await call({ tool: 'quorum_submit_decision', args: { action: 'work', message: 'go', tasks: [] } });
  assert.equal(badDec.status, 400);
  // Valid decision succeeds and updates brief
  const okDec = await call({
    tool: 'quorum_submit_decision',
    args: {
      action: 'work',
      message: '배포 작업을 시작합니다.',
      tasks: [{ agent: 'codex', title: '배포 실행', instruction: 'dev 배포', computerUse: false }],
      brief: { goal: 'dev 서버 배포 마무리', next: ['CI 확인'] },
    },
  });
  assert.equal(okDec.status, 200);
  assert.equal(session.hasReport(), true);
  assert.equal(session.snapshot().decision.action, 'work');
  assert.equal(session.snapshot().brief.goal, 'dev 서버 배포 마무리');
  assert.deepEqual(actions, [{ tool: 'quorum_submit_decision', detail: 'work' }]);

  await session.close();
  assert.equal((await call({ tool: 'quorum_update_brief', args: { goal: 'y' } })).status, 401);
});

test('quorum-mcp lists only turn-allowed protocol tools under 4KB and executes calls', async t => {
  let port = 0;
  const service = createTurnProtocolService({ endpoint: () => `http://127.0.0.1:${port}/api/protocol` });
  const srv = createServer((req, res) => service.handle(req, res));
  srv.listen(0, '127.0.0.1');
  await once(srv, 'listening');
  port = srv.address().port;

  const session = service.open({ tools: ['quorum_report_result', 'quorum_update_brief'] });
  const child = spawn(process.execPath, [captureScript], {
    env: { ...process.env, ...session.mcp.env },
    stdio: ['pipe', 'pipe', 'pipe'],
  });
  t.after(async () => {
    await session.close();
    child.kill('SIGKILL');
    srv.close();
  });

  const pending = new Map();
  let buf = '';
  child.stdout.on('data', chunk => {
    buf += chunk.toString();
    for (let nl = buf.indexOf('\n'); nl >= 0; nl = buf.indexOf('\n')) {
      const msg = JSON.parse(buf.slice(0, nl));
      buf = buf.slice(nl + 1);
      pending.get(msg.id)?.(msg);
    }
  });
  let seq = 1;
  const rpc = (method, params) => new Promise(resolve => {
    const id = seq++;
    pending.set(id, resolve);
    child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
  });

  await rpc('initialize', { protocolVersion: '2025-06-18' });
  const list = await rpc('tools/list', {});
  assert.deepEqual(list.result.tools.map(item => item.name), ['quorum_report_result', 'quorum_update_brief']);
  assert.ok(Buffer.byteLength(JSON.stringify(list.result.tools), 'utf8') < 4096, 'Protocol MCP schema must remain compact');

  const callRes = await rpc('tools/call', {
    name: 'quorum_report_result',
    arguments: { status: 'done', message: 'MCP 결과 보고', brief: { done: ['배포 확인 완료'] } },
  });
  assert.equal(callRes.result.isError, undefined);
  assert.match(callRes.result.content[0].text, /done/);
  assert.equal(session.snapshot().result.status, 'done');
  assert.deepEqual(session.snapshot().brief.done, ['배포 확인 완료']);

  // Provider allowlist checks
  const cArgs = claudeArgs({ writable: false, protocol: { mcp: session.mcp, tools: session.tools } });
  const allowedStr = cArgs[cArgs.indexOf('--allowedTools') + 1];
  assert.ok(allowedStr.includes(protocolClaudeTool('quorum_report_result')));
  assert.equal(
    isCaptureCall(
      { threadId: 't1', serverName: 'quorum', _meta: { codex_approval_kind: 'mcp_tool_call', tool_name: 'quorum_report_result' } },
      't1', undefined, undefined, undefined, undefined, { mcp: session.mcp, tools: session.tools },
    ),
    true,
  );
});

test('createCollaboration completes decide -> work -> brief via MCP protocol tools without HABLYU_* text tags', async t => {
  const root = await mkdtemp(join(tmpdir(), 'quorum-proto-collab-'));
  const work = join(root, 'repo');
  await mkdir(work, { recursive: true });
  const store = openStore(root);
  const room = {
    id: 'proto-room',
    name: 'Protocol Room',
    workspace: work,
    demo: false,
    coordinator: 'codex',
    notes: '',
    sessions: {},
    tasks: [],
    messages: [],
    run: null,
    history: [],
  };
  store.data.rooms.push(room);

  let port = 0;
  const protocol = createTurnProtocolService({ endpoint: () => `http://127.0.0.1:${port}/api/protocol` });
  const srv = createServer((req, res) => protocol.handle(req, res));
  srv.listen(0, '127.0.0.1');
  await once(srv, 'listening');
  port = srv.address().port;
  t.after(async () => {
    srv.close();
    await rm(root, { recursive: true, force: true });
  });

  const collab = createCollaboration({
    store,
    emptyWorkspace: join(root, 'empty'),
    publish() {},
    publishDelta() {},
    snapshot: async () => ({ kind: 'not-git' }),
    protocol,
    async provider(agent, opts) {
      assert.ok(opts.protocol?.mcp?.env?.QUORUM_PROTOCOL_TOKEN);
      const token = opts.protocol.mcp.env.QUORUM_PROTOCOL_TOKEN;
      const post = body => fetch(`http://127.0.0.1:${port}/api/protocol`, {
        method: 'POST',
        headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
        body: JSON.stringify(body),
      });
      if (!opts.writable) {
        await post({
          tool: 'quorum_submit_decision',
          args: {
            action: 'work',
            message: '코덱에게 바로 맡깁니다.',
            tasks: [{ agent: 'codex', title: '테스트 수정', instruction: 'fix it', computerUse: false }],
            brief: { goal: '테스트 수정', next: ['검증 실행'] },
          },
        });
        return '판단을 마쳤습니다.';
      }
      await post({
        tool: 'quorum_report_result',
        args: {
          ...(opts.taskPhase === 'verify' ? passedResult('login', '로그인 회귀 테스트 2건 통과') : { status: 'done', message: '테스트 수정 완료' }),
          brief: { goal: '테스트 수정', done: ['수정 및 통과'], next: [] },
        },
      });
      return '모든 테스트를 통과했습니다.';
    },
  });

  collab.start(room, { text: '테스트 고쳐줘', mode: 'auto', requestedMode: 'auto' });
  await until(() => room.run?.status === 'done');

  assert.equal(room.run.action, 'work');
  assert.deepEqual(room.tasks.map(t => t.phase || 'implement'), ['implement','verify']);
  assert.equal(room.tasks[1].messages.at(-1).text, '로그인 회귀 테스트 2건 통과');
  assert.equal(room.tasks[0].status, 'done');
  assert.equal(room.tasks[0].messages.at(-1).text, '모든 테스트를 통과했습니다.');
  assert.equal(room.brief.goal, '테스트 수정');
  assert.deepEqual(room.brief.done, ['수정 및 통과']);
});

test('POST /api/rooms/:id/message in auto mode routes continuation phrasing to coordinator instead of regex 409', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-no-regex-hijack-'));
  const data = join(dir, 'data');
  const work = join(dir, 'repo');
  await mkdir(data, { recursive: true });
  await mkdir(work, { recursive: true });
  const fakeCodex = join(dir, 'codex');
  await writeFile(fakeCodex, `#!/usr/bin/env node
import { createInterface } from 'node:readline';
const args = process.argv.slice(2);
if (args[0] === '--version') { console.log('codex-cli 1.0.0'); process.exit(0); }
if (args[0] === 'login') { console.log('Logged in using ChatGPT'); process.exit(0); }
const rl = createInterface({ input: process.stdin });
rl.on('line', line => {
  const msg = JSON.parse(line);
  if (msg.method === 'initialize') return process.stdout.write(JSON.stringify({ id: msg.id, result: {} }) + '\\n');
  if (msg.method === 'thread/start') return process.stdout.write(JSON.stringify({ id: msg.id, result: { thread: { id: 't-1' }, model: 'gpt-6.2-sol' } }) + '\\n');
  if (msg.method === 'turn/start') {
    process.stdout.write(JSON.stringify({ id: msg.id, result: {} }) + '\\n');
    const decision = JSON.stringify({ action: 'answer', message: '진행자가 직접 이어갈 대상을 확인했습니다.', tasks: [], consultations: [], questions: [], questionOptions: [], planTaskIds: [], taskId: '', write: false });
    process.stdout.write(JSON.stringify({ method: 'item/completed', params: { threadId: 't-1', item: { type: 'agentMessage', text: decision } } }) + '\\n');
    process.stdout.write(JSON.stringify({ method: 'turn/completed', params: { threadId: 't-1', turn: { status: 'completed' } } }) + '\\n');
  }
});
`, { mode: 0o700 });

  const child = spawn(process.execPath, ['server.js'], {
    env: { ...process.env, PORT: '0', HABLYU_DATA_DIR: data, CODEX_BIN: fakeCodex, CLAUDE_BIN: join(dir, 'no-claude'), AGY_BIN: join(dir, 'no-agy') },
  });
  const exit = once(child, 'exit');
  t.after(async () => {
    child.kill('SIGTERM');
    await exit;
    await rm(dir, { recursive: true, force: true });
  });
  const [output] = await once(child.stdout, 'data');
  const base = output.toString().match(/http:\/\/127\.0\.0\.1:\d+/u)[0];

  const created = await fetch(base + '/api/rooms', {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ name: '자동 라우팅 방', workspace: work }),
  }).then(r => r.json());

  // Even when phrased like continuation ("아까 하던 거 이어서 해") with 0 tasks, auto mode delegates to coordinator (202) instead of regex 409!
  const msgRes = await fetch(base + `/api/rooms/${created.id}/message`, {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ text: '아까 하던 거 이어서 해', mode: 'auto' }),
  });
  assert.equal(msgRes.status, 202);
  const body = await msgRes.json();
  assert.equal(body.mode, 'auto');
  assert.equal(body.requestedMode, 'auto');
});

test('MCP 프로토콜 도구와 outputSchema JSON 응답이 겹쳐도 원본 JSON 대신 마크다운 본문만 저장한다', async t => {
  const root = await mkdtemp(join(tmpdir(), 'quorum-proto-unwrap-'));
  const work = join(root, 'repo');
  await mkdir(work, { recursive: true });
  const store = openStore(root);
  const room = {
    id: 'unwrap-room',
    name: 'Unwrap Room',
    workspace: work,
    demo: false,
    coordinator: 'codex',
    notes: '',
    sessions: {},
    tasks: [],
    messages: [],
    run: null,
    history: [],
  };
  store.data.rooms.push(room);

  let port = 0;
  const protocol = createTurnProtocolService({ endpoint: () => `http://127.0.0.1:${port}/api/protocol` });
  const srv = createServer((req, res) => protocol.handle(req, res));
  srv.listen(0, '127.0.0.1');
  await once(srv, 'listening');
  port = srv.address().port;
  t.after(async () => {
    srv.close();
    await rm(root, { recursive: true, force: true });
  });

  const collab = createCollaboration({
    store,
    emptyWorkspace: join(root, 'empty'),
    publish() {},
    publishDelta() {},
    snapshot: async () => ({ kind: 'not-git' }),
    protocol,
    async provider(agent, opts) {
      const token = opts.protocol.mcp.env.QUORUM_PROTOCOL_TOKEN;
      const post = payload => fetch(`http://127.0.0.1:${port}/api/protocol`, {
        method: 'POST',
        headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
        body: JSON.stringify(payload),
      });
      if (opts.stage === 'decide') {
        await post({
          tool: 'quorum_submit_decision',
          args: {
            action: 'work',
            message: '',
            tasks: [{ agent: 'codex', title: 'Sandbox 검증', instruction: 'verify', computerUse: false }],
          },
        });
        return JSON.stringify({
          action: 'work',
          message: '검증을 바로 시작합니다.',
          tasks: [{ agent: 'codex', title: 'Sandbox 검증', instruction: 'verify', computerUse: false }],
          consultations: [],
          questions: [],
          questionOptions: [],
          planTaskIds: [],
          taskId: '',
          write: false,
          computerUse: false,
        });
      }
      await post({
        tool: 'quorum_report_result',
        args: {
          ...(opts.taskPhase === 'verify' ? passedResult('sandbox', 'Sandbox 응답 코드 200 확인') : { status: 'done', message: '짧은 요약' }),
          brief: { goal: '검증', done: ['검증 완료'], next: [] },
        },
      });
      return JSON.stringify({
        message: '**검증 완료**\n- 정상 확인',
        status: 'done',
        brief: { goal: '검증', done: ['검증 완료'], next: [], blocked: [] },
      });
    },
  });

  collab.start(room, { text: '계속 진행해', mode: 'auto', requestedMode: 'auto' });
  await until(() => room.run?.status === 'done');

  const taskReply = room.tasks[0].messages.at(-1);
  assert.equal(taskReply.text, '**검증 완료**\n- 정상 확인');
  assert.doesNotMatch(taskReply.text, /^\s*\{.*"message"/s);
  const mirrorReply = room.messages.findLast(m => m.taskId === room.tasks[0].id && m.author === 'codex');
  assert.equal(mirrorReply.text, '**검증 완료**\n- 정상 확인');
  const decideMsg = room.messages.find(m => m.author === 'codex' && !m.taskId);
  assert.doesNotMatch(decideMsg.text, /^\s*\{/s);
  assert.equal(decideMsg.text, '작업을 맡겨 바로 진행합니다.');
  assert.deepEqual(room.brief.done, ['검증 완료']);
});

test('단일 출력 정제기: direct 턴의 프로토콜 JSON·태그 누수는 제거하고 일반 JSON 예시는 유지한다', async t => {
  assert.equal(
    unwrapProtocolJson('```json\n{"message":"**정리 완료**","status":"done","brief":{"done":["끝"]}}\n```'),
    '**정리 완료**',
  );
  const apiSample = '{"id":1,"message":"ok"}';
  assert.equal(unwrapProtocolJson(apiSample), apiSample, '일반 API 응답 JSON은 건드리지 않는다');
  assert.equal(
    stripInternalTags('확인했습니다.\n\nHABLYU_BRIEF {"done":["a"]}\nHABLYU_RESULT done'),
    '확인했습니다.',
  );
  assert.equal(
    sanitizeVisibleReply('{"message":"작업 완료\\nHABLYU_TASKS []","status":"done"}'),
    '작업 완료',
  );

  const root = await mkdtemp(join(tmpdir(), 'quorum-sanitize-direct-'));
  const work = join(root, 'repo');
  await mkdir(work, { recursive: true });
  const store = openStore(root);
  const room = {
    id: 'sanitize-room', name: 'Sanitize Room', workspace: work, demo: false,
    coordinator: 'codex', notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);
  t.after(async () => rm(root, { recursive: true, force: true }));

  const collab = createCollaboration({
    store,
    emptyWorkspace: join(root, 'empty'),
    publish() {},
    snapshot: async () => ({ kind: 'not-git' }),
    async provider() {
      return '{"message":"읽기 전용 응답입니다.","status":"done"}\nHABLYU_BRIEF {"done":["ok"]}';
    },
  });

  collab.start(room, { text: '@코덱 상태 확인', mode: 'discuss' });
  await until(() => room.run?.status === 'done');
  const reply = room.messages.findLast(m => m.author === 'codex');
  assert.equal(reply.text, '읽기 전용 응답입니다.');
});

test('withCaptureServer forwards protocol MCP tools to Antigravity sessions', () => {
  const service = createTurnProtocolService({ endpoint: () => 'http://127.0.0.1:4387/api/protocol' });
  const protoSession = service.open({ tools: ['quorum_report_result', 'quorum_update_brief'] });
  const servers = withCaptureServer([], null, null, null, null, null, protoSession);
  const quorum = servers.find(s => s.name === 'quorum');
  assert.ok(quorum);
  const envMap = Object.fromEntries(quorum.env.map(item => [item.name, item.value]));
  assert.equal(envMap.QUORUM_PROTOCOL_URL, 'http://127.0.0.1:4387/api/protocol');
  assert.equal(envMap.QUORUM_PROTOCOL_TOOLS, 'quorum_report_result,quorum_update_brief');
  assert.ok(envMap.QUORUM_PROTOCOL_TOKEN);
});

test('quorum_save_memory rejects secrets and shares auto-updated session memory across all 3 agents and .quorum/memory.md', async t => {
  let port = 0;
  const savedNotes = [];
  const protocolService = createTurnProtocolService({ endpoint: () => `http://127.0.0.1:${port}/api/protocol` });
  let activeStore = null;
  let broadcastCount = 0;

  const root = await mkdtemp(join(tmpdir(), 'quorum-shared-mem-'));
  const work = join(root, 'repo');
  await mkdir(join(work, '.quorum'), { recursive: true });
  await writeFile(join(work, '.quorum/memory.md'), '# Project Memory\n\n## 사용자 수동 메모\n- 절대 지우지 말 것\n');
  t.after(async () => {
    srv.close();
    await rm(root, { recursive: true, force: true });
  });

  const store = openStore(root);
  activeStore = store;
  const room = {
    id: 'shared-mem-room',
    name: '3사 공용 메모리 방',
    workspace: work,
    demo: false,
    coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'],
    notes: '',
    sessions: {},
    tasks: [],
    messages: [],
    run: null,
    history: [],
  };
  store.data.rooms.push(room);

  const prompts = [];
  const srv = createServer((req, res) => {
    if (req.url === '/api/protocol') return protocolService.handle(req, res);
    res.writeHead(404).end();
  });
  srv.listen(0, '127.0.0.1');
  await once(srv, 'listening');
  port = srv.address().port;

  const collab = createCollaboration({
    store: activeStore,
    emptyWorkspace: join(root, 'empty'),
    publish() { broadcastCount += 1; },
    snapshot: async () => ({ kind: 'not-git' }),
    protocol: protocolService,
    async provider(agent, opts) {
      prompts.push({ agent, stage: opts.stage, prompt: opts.prompt, tools: opts.protocol?.tools || [] });
      if (opts.stage === 'decide') {
        assert.ok(opts.protocol?.tools?.includes('quorum_save_memory'));
        return JSON.stringify({
          action: 'work',
          message: '코덱이 구현하고 안티와 클로가 확인합니다.',
          tasks: [
            { agent: 'codex', title: '스펙 확정', instruction: '스펙 결정 후 공용 메모리에 기록', computerUse: false, phase: 'implement', dependsOn: [] },
            { agent: 'anti', title: '화면 확인', instruction: '공용 메모리 기준으로 확인', computerUse: false, phase: 'verify', dependsOn: [] },
            { agent: 'claude', title: '최종 점검', instruction: '공용 메모리 기준으로 최종 점검', computerUse: false, phase: 'verify', dependsOn: [] },
          ],
          consultations: [], questions: [], questionOptions: [], planTaskIds: [], taskId: '', write: false, computerUse: false, preset: '',
        });
      }
      if (opts.stage === 'work' && agent === 'codex') {
        // Rejects secret via MCP endpoint
        const secretRes = await fetch(`http://127.0.0.1:${port}/api/protocol`, {
          method: 'POST',
          headers: { 'content-type': 'application/json', authorization: `Bearer ${opts.protocol.mcp.env.QUORUM_PROTOCOL_TOKEN}` },
          body: JSON.stringify({ tool: 'quorum_save_memory', args: { note: '토큰 sk-secretsecret12345678', category: 'constraint' } }),
        });
        assert.equal(secretRes.status, 400);

        // Saves real shared memory via quorum_save_memory
        const okRes = await fetch(`http://127.0.0.1:${port}/api/protocol`, {
          method: 'POST',
          headers: { 'content-type': 'application/json', authorization: `Bearer ${opts.protocol.mcp.env.QUORUM_PROTOCOL_TOKEN}` },
          body: JSON.stringify({ tool: 'quorum_save_memory', args: { note: 'API 응답은 항상 한국어 UTC ISO 형식으로 통일', category: 'decision' } }),
        });
        assert.equal(okRes.status, 200);
        savedNotes.push('saved');
        return JSON.stringify({
          message: '스펙 확정 완료',
          status: 'done',
          brief: { goal: 'API 스펙 통일', done: ['응답 포맷 확정'], next: ['화면 검증'] },
        });
      }
      if (opts.stage === 'summary') return JSON.stringify({ message: '전체 요약 완료' });
      if (opts.taskPhase === 'verify') {
        assert.match(opts.prompt, /API 응답은 항상 한국어 UTC ISO 형식으로 통일/);
        return JSON.stringify(passedResult('memory', '공용 세션 메모리의 API 응답 규칙 일치'));
      }
      return JSON.stringify({ message: `${agent} 확인 완료`, status: 'done' });
    },
  });

  collab.start(room, { text: '스펙 정하고 3사 공유해줘', mode: 'auto', requestedMode: 'auto' });
  await until(() => room.run && !['running', 'stopping'].includes(room.run.status));

  assert.equal(room.run.status, 'done');
  assert.equal(savedNotes.length, 1);
  assert.ok(broadcastCount > 0);
  const antiWork = prompts.find(p => p.agent === 'anti' && p.stage === 'work');
  const claudeWork = prompts.find(p => p.agent === 'claude' && p.stage === 'work');
  assert.ok(antiWork && claudeWork);
  assert.match(antiWork.prompt, /\[공용 세션 메모리 — 안티·클로·코덱 자동 공유/, '안티가 공용 세션 메모리를 받는다');
  assert.match(antiWork.prompt, /API 응답은 항상 한국어 UTC ISO 형식으로 통일/, '안티가 코덱이 저장한 메모리를 바로 본다');
  assert.match(claudeWork.prompt, /API 응답은 항상 한국어 UTC ISO 형식으로 통일/, '클로도 코덱이 저장한 메모리를 바로 본다');

  const diskMemory = await readFile(join(work, '.quorum/memory.md'), 'utf8');
  assert.match(diskMemory, /절대 지우지 말 것/, '사용자 수동 메모는 보존된다');
  assert.match(diskMemory, /API 응답은 항상 한국어 UTC ISO 형식으로 통일/, '디스크 .quorum/memory.md에도 자동 동기화된다');
});
