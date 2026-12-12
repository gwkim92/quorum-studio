import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { createCheckpoint, mergeWorktree, pruneCheckpoints, rollbackCheckpoint, worktreeMergeStatus } from '../lib/git-checkpoints.js';
import { createCollaboration } from '../lib/collaboration.js';
import { openStore } from '../lib/store.js';

function gitSync(cwd, ...args) {
  return execFileSync('git', args, { cwd, encoding: 'utf8' });
}

test('createCheckpoint and rollbackCheckpoint restore tracked edits, remove new files, and keep preexisting untracked + .env', async t => {
  const repo = await mkdtemp(join(tmpdir(), 'quorum-cp-'));
  t.after(() => rm(repo, { recursive: true, force: true }));

  gitSync(repo, 'init');
  gitSync(repo, 'config', 'user.name', 'Test User');
  gitSync(repo, 'config', 'user.email', 'test@example.com');
  await writeFile(join(repo, 'app.js'), 'export const v = 1;\n');
  await writeFile(join(repo, 'keep-untracked.txt'), 'keep me\n');
  await writeFile(join(repo, '.env'), 'SECRET=123\n');
  gitSync(repo, 'add', 'app.js');
  gitSync(repo, 'commit', '-m', 'init');

  // Pre-existing dirty edit before turn begins
  await writeFile(join(repo, 'app.js'), 'export const v = 2;\n');
  const cp = await createCheckpoint(repo, 'before-turn');
  assert.ok(cp?.id);
  assert.equal(cp.hadDirty, true);

  // Simulated agent changes
  await writeFile(join(repo, 'app.js'), 'export const v = 999;\n');
  await writeFile(join(repo, 'created-by-agent.js'), 'bad file\n');

  const res = await rollbackCheckpoint(repo, cp);
  assert.equal(res.rolledBack, true);
  assert.equal(res.removedUntracked, 1);
  assert.equal(await readFile(join(repo, 'app.js'), 'utf8'), 'export const v = 2;\n');
  assert.equal(await readFile(join(repo, 'keep-untracked.txt'), 'utf8'), 'keep me\n');
  assert.equal(await readFile(join(repo, '.env'), 'utf8'), 'SECRET=123\n');
  await assert.rejects(readFile(join(repo, 'created-by-agent.js'), 'utf8'));
});

test('worktreeMergeStatus detects clean merge vs conflicts and mergeWorktree merges clean branch', async t => {
  const root = await mkdtemp(join(tmpdir(), 'quorum-wt-'));
  const repo = join(root, 'main');
  const wtClean = join(root, 'wt-clean');
  const wtConflict = join(root, 'wt-conflict');
  t.after(() => rm(root, { recursive: true, force: true }));

  await writeFile(join(root, '.keep'), '');
  gitSync(root, 'init', 'main');
  gitSync(repo, 'config', 'user.name', 'Test');
  gitSync(repo, 'config', 'user.email', 'test@example.com');
  await writeFile(join(repo, 'shared.txt'), 'base line\n');
  gitSync(repo, 'add', 'shared.txt');
  gitSync(repo, 'commit', '-m', 'base');

  gitSync(repo, 'worktree', 'add', '-b', 'feat-clean', wtClean);
  await writeFile(join(wtClean, 'feature.txt'), 'new feature\n');
  gitSync(wtClean, 'add', 'feature.txt');
  gitSync(wtClean, 'commit', '-m', 'add feature');

  const cleanStatus = await worktreeMergeStatus(repo, wtClean);
  assert.equal(cleanStatus.canMerge, true);
  assert.equal(cleanStatus.aheadCount, 1);
  assert.deepEqual(cleanStatus.conflicts, []);

  // Prepare conflict worktree
  gitSync(repo, 'worktree', 'add', '-b', 'feat-conflict', wtConflict);
  await writeFile(join(wtConflict, 'shared.txt'), 'worktree change\n');
  gitSync(wtConflict, 'add', 'shared.txt');
  gitSync(wtConflict, 'commit', '-m', 'wt edit');

  // Now merge clean worktree and also create diverging commit on main for conflict
  const merged = await mergeWorktree(repo, wtClean);
  assert.equal(merged.merged, true);
  assert.equal(await readFile(join(repo, 'feature.txt'), 'utf8'), 'new feature\n');

  await writeFile(join(repo, 'shared.txt'), 'main diverging edit\n');
  gitSync(repo, 'add', 'shared.txt');
  gitSync(repo, 'commit', '-m', 'main edit');

  const conflictStatus = await worktreeMergeStatus(repo, wtConflict);
  assert.equal(conflictStatus.canMerge, false);
  assert.ok(conflictStatus.conflicts.includes('shared.txt'));
  await assert.rejects(() => mergeWorktree(repo, wtConflict), /충돌/);
});

test('collaboration.steer records steering message and passes it into subsequent turns', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-steer-'));
  const work = await mkdtemp(join(tmpdir(), 'quorum-steer-work-'));
  t.after(async () => {
    await rm(dir, { recursive: true, force: true });
    await rm(work, { recursive: true, force: true });
  });

  const store = openStore(dir);
  const prompts = [];
  let releaseFirst;
  const firstTurnGate = new Promise(r => { releaseFirst = r; });

  const collab = createCollaboration({
    store,
    emptyWorkspace: dir,
    publish: () => {},
    snapshot: async () => ({ kind: 'git', files: [] }),
    async provider(id, opts) {
      prompts.push({ id, stage: opts.stage, prompt: opts.prompt });
      if (prompts.length === 1) await firstTurnGate;
      if (opts.outputSchema?.properties?.tasks) {
        return JSON.stringify({
          message: '업무를 나눕니다.',
          tasks: [{ agent: 'codex', title: '수정', instruction: '고치세요', computerUse: false }],
          brief: { goal: '테스트', done: [], next: [], blocked: [] },
        });
      }
      if (opts.writable) return JSON.stringify({ message: '수정 완료', status: 'done', brief: { goal: '테스트', done: ['수정'], next: [], blocked: [] } });
      return JSON.stringify({ message: '좋습니다.', questions: [], questionOptions: [], consultations: [], brief: { goal: '테스트', done: [], next: [], blocked: [] } });
    },
  });

  const room = { id: 'r-steer', name: 'steer', workspace: work, demo: false, coordinator: 'codex', notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [] };
  store.data.rooms.push(room);
  collab.start(room, { text: '협업으로 진행해줘', mode: 'team' });

  // Wait briefly until first turn started, then steer before letting turn 1 finish
  await new Promise(r => setTimeout(r, 30));
  const steered = collab.steer(room, '테마 색상도 다크 기준으로 맞춰주세요');
  assert.equal(steered.steered, true);
  assert.ok(room.messages.some(m => m.steering && m.text.includes('다크 기준')));
  releaseFirst();

  while (collab.isActive(room.id)) await new Promise(r => setTimeout(r, 20));
  assert.ok(prompts.some(p => p.prompt.includes('테마 색상도 다크 기준으로 맞춰주세요')));
});

test('single-turn steering triggers automatic steer-followup turn so instructions are never dropped', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-single-steer-'));
  const work = await mkdtemp(join(tmpdir(), 'quorum-single-steer-work-'));
  t.after(async () => {
    await rm(dir, { recursive: true, force: true });
    await rm(work, { recursive: true, force: true });
  });

  const store = openStore(dir);
  const prompts = [];
  const started = Promise.withResolvers();
  let releaseTurn;
  const gate = new Promise(r => { releaseTurn = r; });
  const collab = createCollaboration({
    store,
    emptyWorkspace: dir,
    publish: () => {},
    snapshot: async () => ({ kind: 'not-git' }),
    async provider(id, opts) {
      prompts.push({ id, stage: opts.stage, prompt: opts.prompt });
      if (prompts.length === 1) {
        started.resolve();
        await gate;
      }
      return '후속 지시 반영 완료';
    },
  });

  const room = { id: 'r-ssteer', name: 'ssteer', workspace: work, demo: false, coordinator: 'codex', notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [] };
  store.data.rooms.push(room);
  collab.start(room, { text: '@클로 파일 하나 설명해줘', mode: 'discuss' });

  await started.promise;
  collab.steer(room, '핵심 함수 이름도 같이 적어줘');
  releaseTurn();

  while (collab.isActive(room.id)) await new Promise(r => setTimeout(r, 20));
  assert.equal(prompts.length, 2);
  assert.equal(prompts[1].stage, 'steer-followup');
  assert.match(prompts[1].prompt, /핵심 함수 이름도 같이 적어줘/);
});

test('rollbackCheckpoint restores pre-checkpoint deletions and pruneCheckpoints trims old refs', async t => {
  const repo = await mkdtemp(join(tmpdir(), 'quorum-cp-del-'));
  t.after(() => rm(repo, { recursive: true, force: true }));

  gitSync(repo, 'init');
  gitSync(repo, 'config', 'user.name', 'Test User');
  gitSync(repo, 'config', 'user.email', 'test@example.com');
  await writeFile(join(repo, 'keep.txt'), 'v1\n');
  await writeFile(join(repo, 'deleted-before.txt'), 'bye\n');
  gitSync(repo, 'add', '.');
  gitSync(repo, 'commit', '-m', 'init');

  // Pre-checkpoint deletion
  await rm(join(repo, 'deleted-before.txt'));
  const cp = await createCheckpoint(repo, 'del-test');
  assert.equal(cp.hadDirty, true);

  // Simulate agent restoring deleted-before.txt
  await writeFile(join(repo, 'deleted-before.txt'), 'restored by mistake\n');
  await rollbackCheckpoint(repo, cp);
  await assert.rejects(readFile(join(repo, 'deleted-before.txt'), 'utf8'));

  // Prune refs down to keep=1
  await writeFile(join(repo, 'keep.txt'), 'v2\n');
  await createCheckpoint(repo, 'cp2');
  await writeFile(join(repo, 'keep.txt'), 'v3\n');
  await createCheckpoint(repo, 'cp3');
  await pruneCheckpoints(repo, 1);
  const refs = gitSync(repo, 'for-each-ref', '--format=%(refname)', 'refs/quorum/checkpoints').trim().split('\n').filter(Boolean);
  assert.equal(refs.length, 1);
});

test('parallelWorktrees runs multi-task agents in isolated worktrees and merges clean branches into main', async t => {
  const root = await mkdtemp(join(tmpdir(), 'quorum-pwt-'));
  const repo = join(root, 'repo');
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-pwt-data-'));
  t.after(async () => {
    await rm(root, { recursive: true, force: true });
    await rm(dataDir, { recursive: true, force: true });
  });

  gitSync(root, 'init', 'repo');
  gitSync(repo, 'config', 'user.name', 'Test User');
  gitSync(repo, 'config', 'user.email', 'test@example.com');
  await writeFile(join(repo, 'README.md'), '# Repo\n');
  gitSync(repo, 'add', '.');
  gitSync(repo, 'commit', '-m', 'init');

  const store = openStore(dataDir);
  const taskCwds = new Map();
  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    async provider(id, opts) {
      if (opts.stage === 'team-assign') {
        return JSON.stringify({
          message: '병렬 작업을 시작합니다.',
          tasks: [
            { agent: 'claude', title: '파일 A 작성', instruction: 'a.txt 작성', computerUse: false },
            { agent: 'codex', title: '파일 B 작성', instruction: 'b.txt 작성', computerUse: false },
          ],
          questions: [],
          questionOptions: [],
          brief: { goal: '병렬 작업', done: [], next: [], blocked: [] },
        });
      }
      if (opts.writable && opts.stage === 'work') {
        taskCwds.set(id, opts.cwd);
        await writeFile(join(opts.cwd, `${id}.txt`), `written by ${id}\n`);
        return JSON.stringify({ message: `${id} 완료`, status: 'done', brief: { goal: '병렬 작업', done: [id], next: [], blocked: [] } });
      }
      if (opts.stage === 'summary') {
        return JSON.stringify({ message: '요약 완료', brief: { goal: '병렬 작업', done: ['모두 완료'], next: [], blocked: [] } });
      }
      return JSON.stringify({ message: '의견 좋습니다.', questions: [], questionOptions: [], consultations: [], brief: { goal: '병렬 작업', done: [], next: [], blocked: [] } });
    },
  });

  const room = {
    id: 'r-pwt', name: 'pwt', workspace: repo, demo: false, coordinator: 'codex',
    enabledAgents: ['claude', 'codex'], parallelWorktrees: true,
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);
  collab.start(room, { text: '병렬로 파일 두 개 만들어줘', mode: 'team' });

  while (collab.isActive(room.id)) await new Promise(r => setTimeout(r, 25));
  assert.notEqual(taskCwds.get('claude'), repo);
  assert.notEqual(taskCwds.get('codex'), repo);
  assert.notEqual(taskCwds.get('claude'), taskCwds.get('codex'));
  assert.equal(await readFile(join(repo, 'claude.txt'), 'utf8'), 'written by claude\n');
  assert.equal(await readFile(join(repo, 'codex.txt'), 'utf8'), 'written by codex\n');
});
