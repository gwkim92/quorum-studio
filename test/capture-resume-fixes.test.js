import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { setTimeout as wait } from 'node:timers/promises';
import test from 'node:test';
import { createCaptureService } from '../lib/screen-capture.js';
import { openStore } from '../lib/store.js';
import { checkDecision, createCollaboration, decisionInstructions } from '../lib/collaboration.js';
import { fileRefSuffix } from '../public/markdown-text.js';

function fakePng(width = 640, height = 480) {
  const buffer = Buffer.alloc(33);
  Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]).copy(buffer);
  buffer.writeUInt32BE(13, 8);
  buffer.write('IHDR', 12, 'ascii');
  buffer.writeUInt32BE(width, 16);
  buffer.writeUInt32BE(height, 20);
  return buffer;
}

const blankDecision = { tasks: [], consultations: [], questions: [], questionOptions: [], planTaskIds: [], taskId: '', write: false, computerUse: false };
const decisionJson = extra => JSON.stringify({ ...blankDecision, message: '', ...extra });
const settled = room => () => room.run && !['running', 'stopping'].includes(room.run.status);

async function until(check, label = 'Run did not settle in time') {
  for (let i = 0; i < 300; i++) {
    if (check()) return;
    await wait(10);
  }
  assert.fail(label);
}

test('screen-capture: onSaved callback fires after save and GET /api/captures/:dir/:file serves PNG safely', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-capture-saved-'));
  t.after(() => rm(dataDir, { recursive: true, force: true }));

  let port;
  const service = createCaptureService({
    dataDir,
    endpoint: () => `http://127.0.0.1:${port}/api/capture`,
    capture: async input => ({ png: fakePng(input.width, input.height), width: input.width, height: input.height, finalUrl: input.url, blocked: [] }),
    blockedPorts: () => [port],
  });
  const srv = createServer((req, res) => service.handle(req, res));
  await new Promise(resolve => srv.listen(0, '127.0.0.1', resolve));
  port = srv.address().port;
  t.after(() => new Promise(resolve => { srv.close(resolve); srv.closeAllConnections(); }));

  const saved = [];
  const session = await service.open({ label: 'codex', onSaved: shot => saved.push(shot) });
  const shotRes = await fetch(`http://127.0.0.1:${port}/api/capture`, {
    method: 'POST',
    headers: { 'content-type': 'application/json', authorization: 'Bearer ' + session.token },
    body: JSON.stringify({ url: 'http://127.0.0.1:4001/guides', width: 390, height: 844 }),
  });
  assert.equal(shotRes.status, 200);
  await session.close();

  assert.equal(saved.length, 1);
  assert.equal(saved[0].dirName, session.dirName);
  assert.equal(saved[0].fileName, 'capture-01.png');
  assert.equal(saved[0].width, 390);
  assert.equal(saved[0].height, 844);
  assert.equal(saved[0].url, 'http://127.0.0.1:4001/guides');

  // Verify HTTP serving route on real server.js
  const serverData = await mkdtemp(join(tmpdir(), 'quorum-capture-http-'));
  const capDir = join(serverData, 'captures', '20261204T000000-codex-abc123');
  await mkdir(capDir, { recursive: true });
  const pngBytes = fakePng(1280, 720);
  await writeFile(join(capDir, 'capture-01.png'), pngBytes);

  const child = spawn(process.execPath, ['server.js'], {
    env: { ...process.env, PORT: '0', HABLYU_DATA_DIR: serverData },
  });
  const exit = once(child, 'exit');
  t.after(async () => {
    child.kill('SIGTERM');
    await exit;
    await rm(serverData, { recursive: true, force: true });
  });
  const [output] = await once(child.stdout, 'data');
  const base = output.toString().match(/http:\/\/127\.0\.0\.1:\d+/u)[0];

  const ok = await fetch(`${base}/api/captures/20261204T000000-codex-abc123/capture-01.png`);
  assert.equal(ok.status, 200);
  assert.equal(ok.headers.get('content-type'), 'image/png');
  assert.deepEqual(Buffer.from(await ok.arrayBuffer()), pngBytes);

  const missing = await fetch(`${base}/api/captures/20261204T000000-codex-abc123/capture-99.png`);
  assert.equal(missing.status, 404);

  const traversal = await fetch(`${base}/api/captures/..%2Fattachments/capture-01.png`);
  assert.equal(traversal.status, 404);

  const crossSite = await fetch(`${base}/api/captures/20261204T000000-codex-abc123/capture-01.png`, {
    headers: { 'sec-fetch-site': 'cross-site' },
  });
  assert.equal(crossSite.status, 403);
});

test('collaboration: quorum_screenshot captures attach to turn entries and mirror to room messages', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-collab-cap-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const store = openStore(dir);
  let port;
  const captures = createCaptureService({
    dataDir: dir,
    endpoint: () => `http://127.0.0.1:${port}/api/capture`,
    capture: async input => ({ png: fakePng(input.width, input.height), width: input.width, height: input.height, finalUrl: input.url, blocked: [] }),
    blockedPorts: () => [port],
  });
  const srv = createServer((req, res) => captures.handle(req, res));
  await new Promise(resolve => srv.listen(0, '127.0.0.1', resolve));
  port = srv.address().port;
  t.after(() => new Promise(resolve => { srv.close(resolve); srv.closeAllConnections(); }));

  async function takeShot(options, url, width, height) {
    const res = await fetch(options.capture.mcp.env.QUORUM_CAPTURE_URL, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: 'Bearer ' + options.capture.mcp.env.QUORUM_CAPTURE_TOKEN },
      body: JSON.stringify({ url, width, height }),
    });
    assert.equal(res.status, 200);
  }

  const room = { id: 'cap-room', name: 'cap-room', workspace: '/example/cap', demo: false, sessions: {}, tasks: [], messages: [], run: null, coordinator: 'codex' };
  store.data.rooms.push(room);

  const app = createCollaboration({
    store, emptyWorkspace: dir, captures, publish() {}, snapshot: async () => ({ kind: 'not-git' }), computerReady: async () => true,
    async provider(agent, options) {
      if (options.stage === 'assign') {
        return JSON.stringify({ message: '나눴습니다.', tasks: [{ agent: 'codex', title: '화면 캡처', instruction: '캡처 확인', computerUse: false }] });
      }
      if (options.stage === 'work') {
        await takeShot(options, 'http://127.0.0.1:4001/', 1280, 720);
        await takeShot(options, 'http://127.0.0.1:4001/guides/first-sandbox-payment', 390, 844);
        return '확인 완료\nHABLYU_RESULT done';
      }
      if (options.stage === 'decide') {
        return decisionJson({ action: 'resume', message: '이어서 확인합니다.', taskId: room.tasks[0].id, write: false, computerUse: false });
      }
      if (options.stage === 'direct') {
        await takeShot(options, 'http://127.0.0.1:4001/projects', 1280, 720);
        return '추가 캡처 완료';
      }
      return '완료';
    },
  });

  // 1. work (executeTasks)
  app.start(room, { text: '화면 확인해 줘', mode: 'work' });
  await until(settled(room));
  assert.equal(room.tasks[0].messages.at(-1).attachments?.length, 2);
  const workMsg = room.messages.find(m => m.taskId === room.tasks[0].id && m.author === 'codex');
  assert.equal(workMsg.attachments?.length, 2);
  assert.match(workMsg.attachments[0].url, /^\/api\/captures\/[\w-]+\/capture-01\.png$/);
  assert.equal(workMsg.attachments[1].name, '/guides/first-sandbox-payment (390×844)');

  // 2. auto resume
  app.start(room, { text: '한번 더 확인해 봐', mode: 'auto', requestedMode: 'auto' });
  await until(settled(room));
  assert.equal(room.tasks[0].messages.at(-1).attachments?.length, 1);
  assert.equal(room.messages.at(-1).attachments?.length, 1);
  assert.equal(room.messages.at(-1).attachments[0].name, '/projects (1280×720)');
});

test('auto resume: supports computerUse for all agents, reports off-reason when unavailable, and updates room.brief on task resume', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-resume-fixes-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const store = openStore(dir);
  const ready = { ok: true };
  const tasks = [
    { id: 't-codex', agent: 'codex', title: '통합 검증', instruction: '버튼 클릭 검증', status: 'error', messages: [] },
    { id: 't-claude', agent: 'claude', title: '코드 수정', instruction: '홈 수정', status: 'done', messages: [] },
    { id: 't-codex-cu', agent: 'codex', title: '기존 CU', instruction: '기존', status: 'done', computerUse: true, messages: [] },
  ];
  const ctx = { coordinator: 'codex', enabled: ['anti', 'claude', 'codex'], mentioned: [], hasWorkspace: true, workspace: '/w', plan: null, tasks, computer: ready };

  // checkDecision: 꺼져 있을 때(userComputer: false)는 모델이 computerUse: true를 반환해도 꺼진다
  const resOff = checkDecision({ action: 'resume', message: '코덱이 브라우저로 검증합니다.', taskId: 't-codex', write: true, computerUse: true }, ctx);
  assert.equal(resOff.ok, true);
  assert.equal(resOff.decision.computerUse, undefined);
  assert.equal(resOff.decision.write, true);

  // checkDecision: userComputer: true일 때는 모델 값/과제 종류와 무관하게 모든 에이전트 resume에서 컴퓨터 사용이 켜진다
  const res1 = checkDecision({ action: 'resume', message: '코덱이 브라우저로 검증합니다.', taskId: 't-codex', write: true, computerUse: true }, { ...ctx, userComputer: true });
  assert.equal(res1.ok, true);
  assert.equal(res1.decision.computerUse, true);
  assert.equal(res1.decision.write, true);

  const res2 = checkDecision({ action: 'resume', message: '', taskId: 't-codex', write: false, computerUse: false }, { ...ctx, userComputer: true });
  assert.equal(res2.decision.computerUse, true);
  const res3 = checkDecision({ action: 'resume', message: '', taskId: 't-codex-cu', write: false, computerUse: false }, ctx);
  assert.equal(res3.decision.computerUse, undefined, '방에서 꺼져 있으면 이전 task.computerUse만으로 켜지 않는다');

  // checkDecision: non-codex (Claude) resume also supports userComputer, and reports unavailable/permission if computer is off
  const res4 = checkDecision({ action: 'resume', message: '', taskId: 't-claude', write: false, computerUse: false }, { ...ctx, userComputer: true });
  assert.equal(res4.decision.computerUse, true);
  assert.equal(res4.decision.computerOff, undefined);
  const res5 = checkDecision({ action: 'resume', message: '', taskId: 't-claude', write: false, computerUse: false }, { ...ctx, computer: { ok: false, reason: 'permission' }, userComputer: true });
  assert.equal(res5.decision.computerUse, undefined);
  assert.equal(res5.decision.computerOff, 'permission');

  // decisionInstructions mentions write:true for incomplete/failed verification and computerUse for resume when userComputer is on
  const inst = decisionInstructions({ ...ctx, userComputer: true });
  assert.match(inst, /error·stopped·unverified.*write를 true로/);
  assert.match(inst, /computerUse는 answer와 resume에만 채우고/);
  assert.match(inst, /work·plan·resume으로 진행할 때는/);

  // Integration: decide() resume with room.computerUse passes computerUse:true and updates room.brief even with write:false
  const room = {
    id: 'resume-room', name: 'resume-room', workspace: '/example/resume', demo: false, computerUse: true,
    sessions: {}, messages: [], run: null, coordinator: 'codex',
    brief: { goal: '포털 통합 검증', goalAuto: true, done: [], next: ['검증'], blocked: ['이전 차단 사유'], updatedAt: '2026-12-03T00:00:00.000Z' },
    tasks: [{ id: 't1', agent: 'codex', title: '통합 검증', instruction: '버튼 클릭 검증', status: 'error', session: null, messages: [], createdAt: '2026-12-03T00:00:00.000Z' }],
  };
  store.data.rooms.push(room);

  const calls = [];
  const app = createCollaboration({
    store, emptyWorkspace: dir, publish() {}, snapshot: async () => ({ kind: 'not-git' }), computerReady: async () => true,
    async provider(agent, options) {
      calls.push({ agent, stage: options.stage, writable: options.writable, computerUse: options.computerUse });
      if (options.stage === 'decide') {
        return decisionJson({ action: 'resume', message: '클릭 검증을 이어갑니다.', taskId: 't1', write: false, computerUse: true });
      }
      return '클릭 검증 완료\nHABLYU_BRIEF ' + JSON.stringify({ goal: '포털 통합 검증', done: ['버튼 클릭 검증 완료'], next: [], blocked: [] });
    },
  });

  app.start(room, { text: '버튼 클릭 확인까지 해 봐', mode: 'auto', requestedMode: 'auto' });
  await until(settled(room));

  assert.deepEqual(calls, [
    { agent: 'codex', stage: 'decide', writable: false, computerUse: false },
    { agent: 'codex', stage: 'direct', writable: false, computerUse: true },
  ]);
  assert.equal(room.tasks[0].computerUse, true);
  assert.equal(room.tasks[0].messages.at(-1).computerUse, true);
  assert.equal(room.messages.at(-1).computerUse, true);
  assert.deepEqual(room.brief.blocked, []);
  assert.deepEqual(room.brief.done, ['버튼 클릭 검증 완료']);
});

test('fileRefSuffix: disambiguates ambiguous file labels while leaving path-like labels intact', () => {
  assert.equal(
    fileRefSuffix('/Users/example/portal/apps/developer/src/app/(developer)/page.tsx:24', '홈'),
    'page.tsx:24',
  );
  assert.equal(
    fileRefSuffix('/Users/example/portal/apps/developer/src/app/(developer)/guides/first-sandbox-payment/page.tsx:1', '가이드'),
    'first-sandbox-payment/page.tsx:1',
  );
  assert.equal(
    fileRefSuffix('/Users/example/합류-협업/public/app.js:357', 'app'),
    'app.js:357',
  );
  assert.equal(
    fileRefSuffix('/Users/example/합류-협업/server.js:24', '서버'),
    'server.js:24',
  );
  assert.equal(fileRefSuffix('/Users/example/합류-협업/server.js:24', 'server.js'), '');
  assert.equal(fileRefSuffix('/Users/example/app/dashboard/page.tsx:443-505', 'dashboard/page.tsx'), '');
  assert.equal(fileRefSuffix('/Users/a/x.ts', 'file:///Users/a/x.ts'), '');
});
