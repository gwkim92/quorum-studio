import assert from 'node:assert/strict';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { pickEscalationAgent } from '../lib/verify-loop.js';
import { loadProjectHooks, runProjectHooks } from '../lib/project-hooks.js';
import { removeArtifact, upsertArtifact } from '../lib/artifacts.js';
import { createCollaboration } from '../lib/collaboration.js';
import { openStore } from '../lib/store.js';
import { passedReview } from './fixtures/verification.js';

test('pickEscalationAgent chooses a distinct agent not in failedAgents', () => {
  assert.equal(pickEscalationAgent(['anti', 'claude', 'codex'], ['claude'], 'codex'), 'codex');
  assert.equal(pickEscalationAgent(['anti', 'claude', 'codex'], ['claude', 'codex'], 'codex'), 'anti');
  assert.equal(pickEscalationAgent(['claude'], ['claude'], 'claude'), null);
});

test('loadProjectHooks and runProjectHooks run allowlisted commands and skip unsafe ones', async t => {
  const work = await mkdtemp(join(tmpdir(), 'quorum-hooks-'));
  t.after(() => rm(work, { recursive: true, force: true }));

  await mkdir(join(work, '.quorum'), { recursive: true });
  await writeFile(join(work, '.quorum/hooks.json'), JSON.stringify({
    postEdit: ['node --check app.js', 'sudo rm -rf /', 'npm run custom-script'],
  }));
  await writeFile(join(work, 'app.js'), 'export const x = 1;\n');

  const loaded = await loadProjectHooks(work);
  assert.equal(loaded.postEdit.length, 3);

  const ranCommands = [];
  const res = await runProjectHooks(work, 'postEdit', {
    async runCommand(cmd) {
      ranCommands.push(cmd);
      return { ok: true, exitCode: 0, output: 'ok' };
    },
  });
  assert.deepEqual(ranCommands, ['node --check app.js']);
  assert.equal(res.ran.length, 1);
  assert.equal(res.skipped.length, 2);
});

test('upsertArtifact and removeArtifact enforce limits and update matching run artifacts', () => {
  const room = { id: 'r1', artifacts: [] };
  const a1 = upsertArtifact(room, { kind: 'verify', title: '검증', content: 'v1', runId: 'run1', author: 'system' });
  const a1Updated = upsertArtifact(room, { kind: 'verify', title: '검증', content: 'v2', runId: 'run1', author: 'system' });
  assert.equal(a1.id, a1Updated.id);
  assert.equal(a1Updated.content, 'v2');

  for (let i = 0; i < 15; i += 1) {
    upsertArtifact(room, { kind: 'summary', title: `sum-${i}`, content: `content-${i}`, runId: `r-${i}` });
  }
  assert.equal(room.artifacts.length, 12);
  assert.equal(removeArtifact(room, room.artifacts[0].id), true);
  assert.equal(room.artifacts.length, 11);
});

test('executeTasks escalates to peer agent on 2nd failed verify attempt, runs postEdit hook, and records verify + review artifacts', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-stage2-data-'));
  const workDir = await mkdtemp(join(tmpdir(), 'quorum-stage2-work-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(workDir, { recursive: true, force: true });
  });

  await mkdir(join(workDir, '.quorum'), { recursive: true });
  await writeFile(join(workDir, '.quorum/hooks.json'), JSON.stringify({
    postEdit: ['node --check app.js'],
  }));
  await writeFile(join(workDir, 'app.js'), 'export const a = 1;\n');

  const store = openStore(dataDir);
  const workWriters = [];
  let verifyAttempts = 0;
  const hookRan = [];

  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: async () => ({ kind: 'git', files: [{ path: 'app.js', before: ' M', after: ' M' }] }),
    async verifyRunner(cmd) {
      if (cmd === 'node --check app.js') {
        hookRan.push(cmd);
        return { ok: true, exitCode: 0, output: 'checked' };
      }
      verifyAttempts += 1;
      // Fail twice so attempt 1 goes to original writer (claude), attempt 2 escalates to codex, then pass on check 3
      if (verifyAttempts < 3) return { ok: false, exitCode: 1, output: `Syntax error attempt ${verifyAttempts}` };
      return { ok: true, exitCode: 0, output: 'all tests passed' };
    },
    async provider(id, opts) {
      if (opts.stage === 'work') {
        workWriters.push(id);
        return JSON.stringify({ message: `${id} 수정 완료`, status: 'done', brief: { goal: '테스트', done: [id], next: [], blocked: [] } });
      }
      if (opts.stage === 'review') {
        return passedReview('app', '교차 리뷰 결과: app.js 구문 검사 통과');
      }
      return JSON.stringify({ message: '확인', brief: { goal: '테스트', done: [], next: [], blocked: [] } });
    },
  });

  const room = {
    id: 'r-esc', name: 'esc', workspace: workDir, demo: false, coordinator: 'codex',
    enabledAgents: ['claude', 'codex', 'anti'], verifyCommand: 'npm test', autoReview: true,
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: '@클로 app.js 버그 고쳐줘', mode: 'work' });
  while (collab.isActive(room.id)) await new Promise(r => setTimeout(r, 25));

  assert.deepEqual(workWriters, ['claude', 'claude', 'codex']);
  assert.deepEqual(hookRan, ['node --check app.js']);
  assert.ok(room.messages.some(m => m.author === 'system' && m.text.includes('크로스-모델 에스컬레이션')));
  assert.ok(room.artifacts.some(a => a.kind === 'verify' && a.content.includes('자동 검증 통과')));
  assert.ok(room.artifacts.some(a => a.kind === 'review' && a.content.includes('교차 리뷰 결과')));
});
