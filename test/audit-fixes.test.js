import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { once } from 'node:events';
import { access, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { promisify } from 'node:util';
import { createCollaboration } from '../lib/collaboration.js';
import { createDaemonService } from '../lib/daemon-service.js';
import { commitWorktreeChanges, createTaskWorktree, mergeWorktree, removeTaskWorktree, worktreeMergeStatus } from '../lib/git-checkpoints.js';
import { snapshotProject } from '../lib/project-changes.js';
import { openStore } from '../lib/store.js';
import { passedReview } from './fixtures/verification.js';

const execFileAsync = promisify(execFile);

async function git(cwd, ...args) {
  const { stdout } = await execFileAsync('git', args, { cwd });
  return stdout;
}

async function initRepo(dir) {
  await git(dir, 'init', '-b', 'main');
  await git(dir, 'config', 'user.name', 'Test User');
  await git(dir, 'config', 'user.email', 'test@example.com');
  await writeFile(join(dir, 'README.md'), 'init\n');
  await git(dir, 'add', '.');
  await git(dir, 'commit', '-m', 'initial');
}

async function waitUntil(pred, timeoutMs = 12000, describe = () => '') {
  const deadline = Date.now() + timeoutMs;
  while (!pred()) {
    if (Date.now() > deadline) {
      const detail = typeof describe === 'function' ? describe() : describe;
      throw new Error(`Timed out waiting for condition${detail ? ': ' + detail : ''}`);
    }
    await new Promise(r => setTimeout(r, 20));
  }
}

test('parallelWorktrees auto-merge computes gitRangeChanges and passes merged diffs to autoReview', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-audit-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-audit-repo-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });

  await initRepo(repoDir);
  const store = openStore(dataDir);
  let reviewPrompt = '';

  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    async provider(id, opts) {
      if (opts.stage === 'propose') return `${id} 의견`;
      if (opts.stage === 'assign') {
        return JSON.stringify({
          message: '병렬 작업 배정',
          tasks: [
            { agent: 'claude', title: '파일 A 추가', instruction: 'a.js 작성' },
            { agent: 'codex', title: '파일 B 추가', instruction: 'b.js 작성' },
          ],
        });
      }
      if (opts.stage === 'work') {
        const file = id === 'claude' ? 'a.js' : 'b.js';
        await writeFile(join(opts.cwd, file), `export const from_${id} = true;\n`);
        return JSON.stringify({ message: `${file} 작성 완료`, status: 'done', brief: { goal: '병렬 작성', done: [file], next: [], blocked: [] } });
      }
      if (opts.stage === 'review') {
        reviewPrompt = opts.prompt;
        return passedReview('merge', '교차 리뷰: a.js와 b.js의 병합된 변경 모두 이상 없습니다.');
      }
      if (opts.stage === 'summary') {
        return JSON.stringify({ message: '작업 취합 완료', brief: { goal: '병렬 작성', done: ['a.js', 'b.js'], next: [], blocked: [] } });
      }
      return 'ok';
    },
  });

  const room = {
    id: 'r-pw-review', name: 'pw', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], parallelWorktrees: true, autoReview: true,
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: 'a.js와 b.js를 나눠서 만들어줘', mode: 'work' });
  await waitUntil(() => !collab.isActive(room.id));

  assert.equal(await readFile(join(repoDir, 'a.js'), 'utf8'), 'export const from_claude = true;\n');
  assert.equal(await readFile(join(repoDir, 'b.js'), 'utf8'), 'export const from_codex = true;\n');
  assert.equal(room.history.at(-1).changes.kind, 'git');
  const changedPaths = room.history.at(-1).changes.files.map(f => f.path);
  assert.ok(changedPaths.includes('a.js'), JSON.stringify(changedPaths));
  assert.ok(changedPaths.includes('b.js'), JSON.stringify(changedPaths));
  assert.ok(reviewPrompt.includes('a.js') && reviewPrompt.includes('b.js'), reviewPrompt);
  assert.ok(reviewPrompt.includes('Diff 발췌:'), reviewPrompt);
  assert.ok(room.artifacts.some(a => a.kind === 'review' && a.content.includes('교차 리뷰')));
});

test('parallelWorktrees cleans up temporary worktrees and branches when aborted mid-run', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-audit-abort-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-audit-abort-repo-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });

  await initRepo(repoDir);
  const store = openStore(dataDir);
  const startedCwds = [];

  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    async provider(id, opts) {
      if (opts.stage === 'propose') return `${id} 의견`;
      if (opts.stage === 'assign') {
        return JSON.stringify({
          message: '배정',
          tasks: [
            { agent: 'claude', title: 'T1', instruction: 'T1' },
            { agent: 'codex', title: 'T2', instruction: 'T2' },
          ],
        });
      }
      if (opts.stage === 'work') {
        await writeFile(join(opts.cwd, `${id}.txt`), 'dirty\n');
        await new Promise((_, reject) => {
          if (opts.signal.aborted) return reject(Object.assign(Error('aborted'), { name: 'AbortError' }));
          opts.signal.addEventListener('abort', () => reject(Object.assign(Error('aborted'), { name: 'AbortError' })), { once: true });
          startedCwds.push(opts.cwd);
        });
      }
      return 'ok';
    },
  });

  const room = {
    id: 'r-pw-abort', name: 'abort', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['claude', 'codex'], parallelWorktrees: true,
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: '병렬 중단 테스트', mode: 'work' });
  await waitUntil(() => startedCwds.length === 2, 4000, () => `cwds=${startedCwds.length} stage=${room.run?.stage}`);
  collab.stop(room);
  await waitUntil(() => !collab.isActive(room.id), 4000, () => `stop cleanup stage=${room.run?.stage}`);

  for (const wtPath of startedCwds) {
    await assert.rejects(() => access(wtPath));
  }
  const branches = (await git(repoDir, 'branch', '--list', 'quorum/task-*')).trim();
  assert.equal(branches, '');
  const worktrees = (await git(repoDir, 'worktree', 'list', '--porcelain')).trim();
  assert.equal(worktrees.split('\n\n').length, 1);
});

test('concurrent parallelWorktrees turns keep independent daemon hooks and cross-turn daemon visibility', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-audit-daemon-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-audit-daemon-repo-'));
  let apiPort = 0;
  const daemonService = createDaemonService({
    endpoint: () => `http://127.0.0.1:${apiPort}/api/daemon`,
    blockedPorts: () => [apiPort],
  });
  const srv = createServer((req, res) => daemonService.handle(req, res));
  srv.listen(0, '127.0.0.1');
  await once(srv, 'listening');
  apiPort = srv.address().port;

  t.after(async () => {
    await daemonService.closeAll().catch(() => {});
    srv.closeAllConnections?.();
    srv.close();
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });

  await writeFile(join(repoDir, 'srv.mjs'), "console.log('SRV_UP'); setInterval(() => {}, 1000);\n");
  await initRepo(repoDir);
  const store = openStore(dataDir);

  let releaseClaude;
  const claudeFinished = new Promise(r => { releaseClaude = r; });
  let seenFromCodex = [];
  let approvalTargetDone = false;

  const callDaemon = (token, tool, args = {}) => fetch(`http://127.0.0.1:${apiPort}/api/daemon`, {
    method: 'POST',
    headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
    body: JSON.stringify({ tool, args }),
  }).then(async r => ({ status: r.status, body: await r.json() }));

  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    daemon: daemonService,
    async provider(id, opts) {
      if (opts.stage === 'propose') return `${id} 의견`;
      if (opts.stage === 'assign') {
        return JSON.stringify({
          message: '배정',
          tasks: [
            { agent: 'claude', title: '서버 시작', instruction: '서버 시작' },
            { agent: 'codex', title: '목록 및 승인 서버', instruction: '목록 및 승인 서버' },
          ],
        });
      }
      if (opts.stage === 'work' && id === 'claude') {
        const res = await callDaemon(opts.daemon.mcp.env.QUORUM_DAEMON_TOKEN, 'quorum_daemon_start', {
          name: 'srv-claude', command: 'node srv.mjs', readyPattern: 'SRV_UP', waitMs: 3000,
        });
        assert.equal(res.status, 200);
        releaseClaude();
        return JSON.stringify({ message: '서버 시작함', status: 'done' });
      }
      if (opts.stage === 'work' && id === 'codex') {
        // Wait until claude starts its server AND finishes its turn
        await claudeFinished;
        await new Promise(r => setTimeout(r, 80));
        const listRes = await callDaemon(opts.daemon.mcp.env.QUORUM_DAEMON_TOKEN, 'quorum_daemon_list');
        seenFromCodex = listRes.body.daemons.map(d => d.name);
        // Now trigger an approval-required daemon command AFTER claude finished — must hit codex's hook, NOT null!
        const pendingApproval = callDaemon(opts.daemon.mcp.env.QUORUM_DAEMON_TOKEN, 'quorum_daemon_start', {
          name: 'srv-codex', command: 'node srv.mjs && echo approved', readyPattern: 'SRV_UP', waitMs: 3000,
        });
        await waitUntil(() => (room.run?.mcpPermissions || []).length === 1, 4000, () => `mcpPerms=${JSON.stringify(room.run?.mcpPermissions)}`);
        const perm = room.run.mcpPermissions[0];
        assert.equal(perm.agent, 'codex');
        collab.decideMcpPermission(room, perm.id, true, false);
        const started = await pendingApproval;
        assert.equal(started.status, 200, JSON.stringify(started.body));
        approvalTargetDone = true;
        return JSON.stringify({ message: '승인 후 서버 시작함', status: 'done' });
      }
      if (opts.stage === 'summary') return JSON.stringify({ message: '요약 완료' });
      return 'ok';
    },
  });

  const room = {
    id: 'r-daemon-par', name: 'daemon-par', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['claude', 'codex'], parallelWorktrees: true, allowTestShell: true,
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: '병렬 데몬 실행 테스트', mode: 'work' });
  await waitUntil(() => !collab.isActive(room.id), 30000, () => `active stage=${room.run?.stage} msgs=${room.messages.map(m => m.text).join('|')}`);

  assert.equal(approvalTargetDone, true);
  assert.ok(seenFromCodex.includes('srv-claude'), JSON.stringify(seenFromCodex));
  for (const task of room.tasks) {
    const msg = task.messages.find(m => m.author === task.agent);
    assert.ok(msg?.trace?.some(tr => tr.kind === 'daemon'), `missing daemon trace for ${task.agent}`);
  }
  assert.equal(daemonService.listByRoom(room.id).filter(d => d.status === 'running').length, 0);
});

test('createTaskWorktree, worktreeMergeStatus, and removeTaskWorktree support subdirectory workspace', async t => {
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-sub-repo-'));
  t.after(() => rm(repoDir, { recursive: true, force: true }));

  const subDir = join(repoDir, 'packages', 'app');
  await mkdir(subDir, { recursive: true });
  await writeFile(join(subDir, 'index.js'), 'export const v = 1;\n');
  await initRepo(repoDir);

  const wt = await createTaskWorktree(subDir, 'sub-task');
  assert.ok(wt.root);
  assert.ok(wt.path.endsWith(join('packages', 'app')));
  assert.notEqual(wt.path, wt.root);

  await writeFile(join(wt.path, 'index.js'), 'export const v = 2;\n');
  const committed = await commitWorktreeChanges(wt.path, 'Subdir update');
  assert.equal(committed.committed, true);

  const status = await worktreeMergeStatus(subDir, wt.root);
  assert.equal(status.canMerge, true);
  assert.equal(status.aheadCount, 1);

  const merged = await mergeWorktree(subDir, wt.root);
  assert.equal(merged.merged, true);
  assert.equal(await readFile(join(subDir, 'index.js'), 'utf8'), 'export const v = 2;\n');

  await removeTaskWorktree(subDir, wt.root, wt.branch);
  await assert.rejects(() => access(wt.root));
  assert.equal((await git(repoDir, 'branch', '--list', wt.branch)).trim(), '');
});

test('steer-followup and verify onFix mirror child-task replies to main room messages', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-mirror-data-'));
  const workDir = await mkdtemp(join(tmpdir(), 'quorum-mirror-work-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(workDir, { recursive: true, force: true });
  });

  const store = openStore(dataDir);
  let verifyCount = 0;
  let releaseFix;
  const fixStarted = new Promise(r => { releaseFix = r; });

  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: async () => ({ kind: 'git', files: [] }),
    async verifyRunner() {
      verifyCount += 1;
      if (verifyCount === 1) return { ok: false, exitCode: 1, output: 'fail once' };
      return { ok: true, exitCode: 0, output: 'ok' };
    },
    async provider(id, opts) {
      if (opts.stage === 'work' && !opts.prompt.includes('자동 검증 명령')) {
        return JSON.stringify({ message: '초기 작업 완료', status: 'done' });
      }
      if (opts.stage === 'work' && opts.prompt.includes('자동 검증 명령')) {
        releaseFix();
        await new Promise(r => setTimeout(r, 60));
        return JSON.stringify({ message: '검증 실패 수정 완료', status: 'done' });
      }
      if (opts.stage === 'steer-followup') {
        return JSON.stringify({ message: '실시간 개입 반영 완료', status: 'done' });
      }
      return JSON.stringify({ message: 'ok' });
    },
  });

  const room = {
    id: 'r-mirror', name: 'mirror', workspace: workDir, demo: false, coordinator: 'codex',
    enabledAgents: ['claude', 'codex'], verifyCommand: 'npm test',
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: '@클로 버그 수정해줘', mode: 'work' });
  await fixStarted;
  collab.steer(room, '주석도 같이 정리해줘');
  await waitUntil(() => !collab.isActive(room.id));

  const taskId = room.tasks[0].id;
  const taskFeedTexts = room.messages.filter(m => m.taskId === taskId).map(m => m.text);
  assert.ok(taskFeedTexts.some(txt => txt.includes('초기 작업 완료')), JSON.stringify(taskFeedTexts));
  assert.ok(taskFeedTexts.some(txt => txt.includes('검증 실패 수정 완료')), JSON.stringify(taskFeedTexts));
  assert.ok(taskFeedTexts.some(txt => txt.includes('실시간 개입 반영 완료')), JSON.stringify(taskFeedTexts));
});
