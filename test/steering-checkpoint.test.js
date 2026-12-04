import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { createCheckpoint, mergeWorktree, rollbackCheckpoint, worktreeMergeStatus } from '../lib/git-checkpoints.js';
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
