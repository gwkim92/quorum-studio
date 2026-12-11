import assert from 'node:assert/strict';
import { execFile, spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { promisify } from 'node:util';
import { cleanTaskTitle, createCollaboration } from '../lib/collaboration.js';
import { workspaceGitSummary } from '../lib/project-changes.js';
import { codexConfigArgs } from '../lib/providers.js';
import { openStore } from '../lib/store.js';
import { resultBadge } from '../public/layout-rules.js';

const exec = promisify(execFile);

const until = (check, limit = 3000) => new Promise((resolve, reject) => {
  const started = Date.now();
  const poll = () => {
    if (check()) return resolve();
    if (Date.now() - started > limit) return reject(new Error('timed out waiting for state'));
    setTimeout(poll, 10);
  };
  poll();
});

async function makeSandbox(t, withGit = false) {
  const root = await mkdtemp(join(tmpdir(), 'quorum-polish-session-'));
  const dataDir = join(root, 'data');
  const workspace = join(root, 'workspace');
  const emptyWorkspace = join(root, 'empty');
  await mkdir(dataDir, { recursive: true });
  await mkdir(workspace, { recursive: true });
  await mkdir(emptyWorkspace, { recursive: true });
  if (withGit) {
    await exec('git', ['init', '-b', 'feat/demo-fix'], { cwd: workspace });
    await exec('git', ['config', 'user.email', 'test@example.com'], { cwd: workspace });
    await exec('git', ['config', 'user.name', 'Test'], { cwd: workspace });
    await writeFile(join(workspace, 'a.txt'), 'hello\n');
    await exec('git', ['add', 'a.txt'], { cwd: workspace });
    await exec('git', ['commit', '-m', 'chore: patch cross-spawn'], { cwd: workspace });
  }
  const store = openStore(dataDir);
  const room = {
    id: 'room-1',
    name: 'Test Room',
    workspace,
    demo: false,
    coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'],
    sessions: {},
    tasks: [],
    messages: [],
    history: [],
    run: null,
  };
  store.data.rooms.push(room);
  store.save();
  t.after(() => rm(root, { recursive: true, force: true }));
  return { store, room, workspace, emptyWorkspace, dataDir };
}

test('cleanTaskTitle strips leading mentions and trims first line', () => {
  assert.equal(cleanTaskTitle('@코덱 전체 권한 모드가 켜졌습니다.\n두번째 줄'), '전체 권한 모드가 켜졌습니다.');
  assert.equal(cleanTaskTitle('@anti, @claude fix login'), 'fix login');
  assert.equal(cleanTaskTitle('@codex'), '@codex');
});

test('work question with non-empty coordinator reply suppresses empty-subtask notice', async t => {
  const { store, room, emptyWorkspace } = await makeSandbox(t);
  const app = createCollaboration({
    store,
    emptyWorkspace,
    publish() {},
    async provider(_agent, options) {
      if (options.stage === 'propose') return '네, 진행 현황 파악했습니다.';
      if (options.stage === 'assign') {
        return JSON.stringify({
          message: '아직 전부 끝난 건 아닙니다. 포털 37건은 통과했습니다.',
          tasks: [],
        });
      }
      return 'done\nHABLYU_RESULT done';
    },
  });
  app.start(room, { text: '다됐어?', mode: 'work' });
  await until(() => !room.run || ['done', 'error', 'partial'].includes(room.run.status));
  assert.equal(room.run.status, 'done');
  assert.equal(room.messages.some(m => m.text === '시작할 하위 작업이 없습니다.'), false);
  assert.equal(room.messages.some(m => m.text.includes('포털 37건은 통과했습니다')), true);
});

test('read-only propose and team consult prompts clarify intentional shell restriction', async t => {
  const { store, room, emptyWorkspace } = await makeSandbox(t);
  const prompts = [];
  const app = createCollaboration({
    store,
    emptyWorkspace,
    publish() {},
    async provider(agent, options) {
      prompts.push({ agent, stage: options.stage, prompt: options.prompt });
      if (options.stage === 'consult' || options.stage === 'propose') return '확인 계획 제안합니다.';
      if (options.stage === 'team-assign' || options.stage === 'assign') {
        return JSON.stringify({ message: '정리했습니다.', tasks: [] });
      }
      return 'done\nHABLYU_RESULT done';
    },
  });
  app.start(room, { text: '점검해줘', mode: 'team' });
  await until(() => !room.run || ['done', 'error', 'partial'].includes(room.run.status));
  const consultPrompts = prompts.filter(p => p.stage === 'consult');
  assert(consultPrompts.length >= 1);
  assert(consultPrompts.every(p => /셸 실행 도구가 의도적으로 비활성화/.test(p.prompt)));

  prompts.length = 0;
  app.start(room, { text: '@안티 @클로 작업해줘', mode: 'work' });
  await until(() => !room.run || ['done', 'error', 'partial'].includes(room.run.status));
  const proposePrompts = prompts.filter(p => p.stage === 'propose');
  assert(proposePrompts.length >= 2);
  assert(proposePrompts.every(p => /셸 실행 도구가 의도적으로 비활성화/.test(p.prompt)));
});

test('workspaceGitSummary returns branch/head/subject and turn injects fresh git HEAD', async t => {
  const { store, room, workspace, emptyWorkspace } = await makeSandbox(t, true);
  const summary = await workspaceGitSummary(workspace);
  assert.equal(summary.branch, 'feat/demo-fix');
  assert.match(summary.head, /^[0-9a-f]{7,}$/);
  assert.equal(summary.subject, 'chore: patch cross-spawn');

  let seenPrompt = '';
  const app = createCollaboration({
    store,
    emptyWorkspace,
    publish() {},
    async provider(_agent, options) {
      seenPrompt = options.prompt;
      return '완료\nHABLYU_RESULT done';
    },
  });
  app.start(room, { text: '@코덱 상태 확인', mode: 'work' });
  await until(() => room.run?.status === 'done');
  assert.match(seenPrompt, new RegExp(`브랜치 feat/demo-fix, 최신 커밋 ${summary.head}`));
});

test('blocked result snapshots taskStatus so badge stays blocked after later done, and resolveTask marks done via HTTP', async t => {
  const { store, room, emptyWorkspace } = await makeSandbox(t);
  let calls = 0;
  const app = createCollaboration({
    store,
    emptyWorkspace,
    publish() {},
    async provider() {
      calls++;
      if (calls === 1) return 'CI 조회가 막혔습니다.\nHABLYU_RESULT blocked';
      return 'CI 통과 확인!\nHABLYU_RESULT done';
    },
  });
  app.start(room, { text: '@코덱 CI 확인해', mode: 'work' });
  await until(() => room.run?.status === 'partial');
  const blockedMsg = room.messages.find(m => m.taskId && m.text.includes('CI 조회가 막혔습니다'));
  assert.equal(blockedMsg.taskStatus, 'blocked');
  assert.equal(room.tasks[0].status, 'blocked');

  app.retryTask(room, room.tasks[0].id);
  await until(() => room.run?.status === 'done');
  assert.equal(room.tasks[0].status, 'done');
  assert.equal(resultBadge({ entry: blockedMsg, task: room.tasks[0], order: 1, total: 1 }).state, 'blocked');

  const extraTask = { id: 'old-blocked-1', agent: 'codex', title: '옛 보류 작업', instruction: 'old', status: 'blocked', messages: [], createdAt: new Date().toISOString() };
  room.tasks.push(extraTask);
  store.save();

  const httpDataDir = await mkdtemp(join(tmpdir(), 'quorum-resolve-http-'));
  const httpStore = openStore(httpDataDir);
  httpStore.data.rooms.push({
    id: 'http-room-1',
    name: 'Resolve Test',
    workspace: '',
    demo: false,
    sessions: {},
    tasks: [{
      id: 'blocked-task-http',
      agent: 'codex',
      title: '보류된 작업',
      instruction: 'test',
      status: 'blocked',
      messages: [],
      createdAt: new Date().toISOString(),
    }],
    messages: [],
    run: null,
  });
  httpStore.save();
  const child = spawn(process.execPath, ['server.js'], {
    env: { ...process.env, PORT: '0', HABLYU_DATA_DIR: httpDataDir },
  });
  const exit = once(child, 'exit');
  t.after(async () => {
    child.kill('SIGTERM');
    await exit;
    await rm(httpDataDir, { recursive: true, force: true });
  });
  const [output] = await once(child.stdout, 'data');
  const base = output.toString().match(/http:\/\/127\.0\.0\.1:\d+/u)[0];

  const badRes = await fetch(`${base}/api/rooms/http-room-1/resolve-task`, {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ taskId: '' }),
  });
  assert.equal(badRes.status, 400);

  const okRes = await fetch(`${base}/api/rooms/http-room-1/resolve-task`, {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ taskId: 'blocked-task-http' }),
  });
  assert.equal(okRes.status, 200);
  const okBody = await okRes.json();
  const httpTask = okBody.tasks.find(item => item.id === 'blocked-task-http');
  assert.equal(httpTask.status, 'done');
  assert.equal(httpTask.resolvedManually, true);

  const resolved = app.resolveTask(room, 'old-blocked-1');
  assert.equal(resolved.status, 'done');
  assert.equal(resolved.resolvedManually, true);
});

test('codexConfigArgs sets tool_timeout_sec=960 for quorum MCP', async () => {
  const args = await codexConfigArgs({
    writable: true,
    fullAccess: false,
    shell: { mcp: { command: process.execPath, args: ['x.js'], env: {} } },
  });
  assert(args.some(arg => typeof arg === 'string' && arg.includes('tool_timeout_sec=960')));
});
