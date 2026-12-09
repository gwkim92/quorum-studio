import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { existsSync } from 'node:fs';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { promisify } from 'node:util';
import {
  createCollaboration, decisionInstructions, hasDeployIntent, recentDiscussionGap, stripInternalTags,
} from '../lib/collaboration.js';
import { cleanupCompletedWorktrees, createTaskWorktree } from '../lib/git-checkpoints.js';
import { snapshotProject } from '../lib/project-changes.js';
import { openStore } from '../lib/store.js';
import { parseReviewVerdict } from '../lib/verify-loop.js';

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

async function waitUntil(pred, timeoutMs = 12000) {
  const deadline = Date.now() + timeoutMs;
  while (!pred()) {
    if (Date.now() > deadline) throw new Error('Timed out waiting for run');
    await new Promise(r => setTimeout(r, 20));
  }
}

test('Part A: decisionInstructions promotes team/consensus, recentDiscussionGap, and pre-deploy rules', () => {
  assert.equal(hasDeployIntent('구현하고 dev 배포까지 해줘'), true);
  assert.equal(hasDeployIntent('deploy to staging'), true);
  assert.equal(hasDeployIntent('운영 반영 진행'), true);
  assert.equal(hasDeployIntent('이 함수 동작 설명해줘'), false);

  const historyWithoutDiscussion = [
    { mode: 'work', action: 'work' },
    { mode: 'work', action: 'resume' },
    { mode: 'work', action: 'work' },
  ];
  const gap = recentDiscussionGap(historyWithoutDiscussion, ['anti', 'claude', 'codex']);
  assert.deepEqual(gap, { count: 3, missing: true });

  const historyWithTeam = [
    { mode: 'work', action: 'work' },
    { mode: 'team', action: 'team' },
    { mode: 'work', action: 'work' },
  ];
  assert.equal(recentDiscussionGap(historyWithTeam, ['anti', 'claude', 'codex']), null);

  const prompt = decisionInstructions({
    coordinator: 'codex',
    enabled: ['anti', 'claude', 'codex'],
    hasWorkspace: true,
    plan: null,
    tasks: [],
    discussionGap: gap,
  });
  assert.match(prompt, /consensus를 우선 선택/);
  assert.match(prompt, /team을 우선 선택해 3자 의견을 먼저 모은 뒤/);
  assert.match(prompt, /주의\(사전 논의 부족\): 최근 3회 연속으로/);
  assert.match(prompt, /배포\(dev·staging·prod·릴리즈\)를 요청한 경우, 배포 직전에 반드시 \(1\) 검증된 모든 변경 커밋/);
});

test('Part B: parseReviewVerdict and stripInternalTags handle FIX/PASS and untagged reviews safely', () => {
  assert.deepEqual(parseReviewVerdict('문제 없습니다'), {
    verdict: 'PASS',
    explicit: false,
    cleanText: '문제 없습니다',
  });
  assert.deepEqual(parseReviewVerdict('버그 1건 발견\nREVIEW_VERDICT FIX\n'), {
    verdict: 'FIX',
    explicit: true,
    cleanText: '버그 1건 발견',
  });
  assert.deepEqual(parseReviewVerdict('검증 통과\n**VERIFY_VERDICT PASS**'), {
    verdict: 'PASS',
    explicit: true,
    cleanText: '검증 통과',
  });
  assert.equal(stripInternalTags('결과 본문\nREVIEW_VERDICT FIX\nHABLYU_RESULT done'), '결과 본문');
});

test('Part B: autoReview REVIEW_VERDICT FIX triggers bounded 1-round auto-fix + confirmation re-review', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-b-review-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-b-review-repo-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });
  await initRepo(repoDir);

  const store = openStore(dataDir);
  let codexWorkCalls = 0;
  let reviewCalls = 0;
  let verifyCmdCalls = 0;
  const visibleReviewPrompts = [];

  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    verifyRunner: async () => {
      verifyCmdCalls += 1;
      return { ok: true, exitCode: 0, output: 'ok', durationMs: 5 };
    },
    async provider(id, opts) {
      if (opts.stage === 'decide') {
        return JSON.stringify({
          action: 'work',
          message: '코덱이 구현하고 교차 리뷰를 진행합니다.',
          tasks: [{ agent: 'codex', title: 'app.js 작성', instruction: 'app.js 구현', computerUse: false, phase: 'implement' }],
          consultations: [], questions: [], questionOptions: [], planTaskIds: [], taskId: '', write: false, computerUse: false, preset: '',
        });
      }
      if (opts.stage === 'work' && id === 'codex') {
        codexWorkCalls += 1;
        await writeFile(join(opts.cwd, 'app.js'), codexWorkCalls === 1 ? 'export const v = 0;\n' : 'export const v = 2;\n');
        return JSON.stringify({ message: codexWorkCalls === 1 ? '초기 구현 완료' : '리뷰 지적 수정 완료', status: 'done' });
      }
      if (opts.stage === 'review') {
        reviewCalls += 1;
        visibleReviewPrompts.push(opts.prompt);
        // Even if the 2nd review still returns FIX, it must never trigger a 2nd fix loop.
        return `경계 조건 누락 (${reviewCalls}차)\nREVIEW_VERDICT FIX`;
      }
      return 'ok';
    },
  });

  const room = {
    id: 'r-b-review', name: 'b-review', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], autoReview: true, verifyCommand: 'npm test',
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: 'app.js 구현해줘', mode: 'auto', requestedMode: 'auto' });
  await waitUntil(() => !collab.isActive(room.id));

  assert.equal(codexWorkCalls, 2, '초기 구현 1회 + 자동 수정 1회만 실행된다');
  assert.equal(reviewCalls, 2, '초기 교차 리뷰 1회 + 수정 후 확인 리뷰 1회로 제한된다');
  assert.equal(verifyCmdCalls, 2, '초기 검증 1회 + 수정 후 재검증 1회 실행된다');
  assert.match(visibleReviewPrompts[0], /REVIEW_VERDICT FIX/);
  assert.equal(room.messages.some(m => m.text.includes('REVIEW_VERDICT')), false, '태그 줄은 채팅 메시지에 노출되지 않는다');
  assert.ok(room.messages.some(m => m.author === 'system' && m.text.includes('자동 1회 수정 및 재검증')));
  assert.equal(await readFile(join(repoDir, 'app.js'), 'utf8'), 'export const v = 2;\n');
});

test('Part B: Wave 2 VERIFY_VERDICT FIX triggers bounded 1-round fix + recheck before summary', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-b-verify-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-b-verify-repo-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });
  await initRepo(repoDir);

  const store = openStore(dataDir);
  const trace = [];
  let codexCount = 0;

  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    async provider(id, opts) {
      trace.push(`${id}:${opts.stage}`);
      if (opts.stage === 'assign') {
        return JSON.stringify({
          message: '구현 및 검증',
          tasks: [
            { agent: 'codex', title: '기능 구현', instruction: 'feature.js 작성', computerUse: false, phase: 'implement' },
            { agent: 'anti', title: '통합 검증', instruction: 'feature.js 확인', computerUse: false, phase: 'verify' },
          ],
        });
      }
      if (opts.stage === 'work' && id === 'codex') {
        codexCount += 1;
        await writeFile(join(opts.cwd, 'feature.js'), `export const ready = ${codexCount > 1};\n`);
        return JSON.stringify({ message: codexCount === 1 ? '초안 완료' : '결함 수정 완료', status: 'done' });
      }
      if (opts.stage === 'work' && id === 'anti') {
        return 'ready 값이 false로 고정되어 있습니다.\nVERIFY_VERDICT FIX\nHABLYU_RESULT done';
      }
      if (opts.stage === 'review' && id === 'anti') {
        return '수정 후 ready=true 확인했습니다.\nVERIFY_VERDICT PASS';
      }
      if (opts.stage === 'summary') {
        return JSON.stringify({ message: '수정 및 재확인 완료 요약' });
      }
      return 'ok';
    },
  });

  const room = {
    id: 'r-b-verify', name: 'b-verify', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], autoReview: false, parallelWorktrees: false,
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: '@코덱 기능 구현 @안티 검증해', mode: 'work' });
  await waitUntil(() => !collab.isActive(room.id));

  assert.deepEqual(trace.slice(0, 2).sort(), ['anti:propose', 'codex:propose']);
  assert.deepEqual(trace.slice(2), [
    'codex:assign', 'codex:work', 'anti:work', 'codex:work', 'anti:review', 'codex:summary',
  ]);
  assert.equal(room.messages.some(m => m.text.includes('VERIFY_VERDICT')), false);
  assert.equal(await readFile(join(repoDir, 'feature.js'), 'utf8'), 'export const ready = true;\n');
});

test('Part C: dirty main checkout runs parallel worktrees, preserves existing edits, handles agent git commit, and keeps conflicts safe', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-c-dirty-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-c-dirty-repo-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });
  await initRepo(repoDir);
  // Pre-existing uncommitted tracked edit in main checkout
  await writeFile(join(repoDir, 'README.md'), 'init\nuser uncommitted edit\n');

  const store = openStore(dataDir);
  const seenCwds = {};
  const seenReadme = {};

  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    async provider(id, opts) {
      if (opts.stage === 'propose') return `${id} 의견`;
      if (opts.stage === 'assign') {
        return JSON.stringify({
          message: 'dirty repo 병렬 구현',
          tasks: [
            { agent: 'claude', title: '모듈 A', instruction: 'a.js 작성', computerUse: false, phase: 'implement' },
            { agent: 'codex', title: '모듈 B', instruction: 'b.js 작성 및 직접 커밋', computerUse: false, phase: 'implement' },
          ],
        });
      }
      if (opts.stage === 'work') {
        seenCwds[id] = opts.cwd;
        seenReadme[id] = await readFile(join(opts.cwd, 'README.md'), 'utf8');
        if (id === 'claude') {
          await writeFile(join(opts.cwd, 'a.js'), 'export const a = 1;\n');
          return JSON.stringify({ message: 'a.js 작성', status: 'done' });
        }
        if (id === 'codex') {
          // Even when the agent commits inside its own worktree, Quorum still merges/applies the change!
          await writeFile(join(opts.cwd, 'b.js'), 'export const b = 2;\n');
          await git(opts.cwd, 'add', 'b.js');
          await git(opts.cwd, 'commit', '-m', 'agent self commit b.js');
          return JSON.stringify({ message: 'b.js 커밋 완료', status: 'done' });
        }
      }
      if (opts.stage === 'summary') return JSON.stringify({ message: '요약 완료' });
      return 'ok';
    },
  });

  const room = {
    id: 'r-c-dirty', name: 'c-dirty', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], parallelWorktrees: true, autoReview: false,
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: '병렬로 a.js와 b.js 만들어줘', mode: 'work' });
  await waitUntil(() => !collab.isActive(room.id));

  assert.notEqual(seenCwds.claude, repoDir);
  assert.notEqual(seenCwds.codex, repoDir);
  assert.notEqual(seenCwds.claude, seenCwds.codex);
  assert.equal(seenReadme.claude, 'init\nuser uncommitted edit\n', 'worktree가 메인 미커밋 변경 위에서 시작한다');
  assert.equal(seenReadme.codex, 'init\nuser uncommitted edit\n', 'worktree가 메인 미커밋 변경 위에서 시작한다');
  assert.equal(await readFile(join(repoDir, 'README.md'), 'utf8'), 'init\nuser uncommitted edit\n', '기존 미커밋 변경이 보존된다');
  assert.equal(await readFile(join(repoDir, 'a.js'), 'utf8'), 'export const a = 1;\n');
  assert.equal(await readFile(join(repoDir, 'b.js'), 'utf8'), 'export const b = 2;\n');

  const wtList = await git(repoDir, 'worktree', 'list', '--porcelain');
  assert.equal((wtList.match(/^worktree /gmu) || []).length, 1, '병렬 작업 후 임시 worktree가 모두 삭제된다');
  const branches = await git(repoDir, 'branch');
  assert.doesNotMatch(branches, /quorum\/task-/, '임시 quorum/task 브랜치도 삭제된다');

  // Default createTaskWorktree without baseCommit still rejects dirty tracked main repo
  await assert.rejects(() => createTaskWorktree(repoDir, 'direct-dirty'), /커밋되지 않은 변경/);
});

test('Part C: conflicting dirty-base parallel worktrees skip unsafe apply and preserve worktree + main edits', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-c-conflict-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-c-conflict-repo-'));
  let leftoverWt = '';
  t.after(async () => {
    if (leftoverWt) await git(repoDir, 'worktree', 'remove', '--force', leftoverWt).catch(() => {});
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });
  await initRepo(repoDir);
  await writeFile(join(repoDir, 'README.md'), 'init\nuser dirty line\n');

  const store = openStore(dataDir);
  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    async provider(id, opts) {
      if (opts.stage === 'propose') return `${id} 의견`;
      if (opts.stage === 'assign') {
        return JSON.stringify({
          message: '같은 줄 수정 충돌 테스트',
          tasks: [
            { agent: 'claude', title: 'README 1', instruction: 'README 수정', computerUse: false, phase: 'implement' },
            { agent: 'codex', title: 'README 2', instruction: 'README 수정', computerUse: false, phase: 'implement' },
          ],
        });
      }
      if (opts.stage === 'work') {
        await writeFile(join(opts.cwd, 'README.md'), `edited by ${id}\n`);
        return JSON.stringify({ message: `${id} 완료`, status: 'done' });
      }
      if (opts.stage === 'summary') return JSON.stringify({ message: '요약 완료' });
      return 'ok';
    },
  });

  const room = {
    id: 'r-c-conflict', name: 'c-conflict', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], parallelWorktrees: true, autoReview: false,
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: 'README.md 병렬 수정', mode: 'work' });
  await waitUntil(() => !collab.isActive(room.id));

  // First applies cleanly, second conflicts and skips without throwing or losing its worktree
  assert.equal(await readFile(join(repoDir, 'README.md'), 'utf8'), 'edited by claude\n');
  assert.ok(room.messages.some(m => m.author === 'system' && m.text.includes('자동 반영을 건너뛰었습니다')));
  const codexTask = room.tasks.find(item => item.agent === 'codex');
  leftoverWt = codexTask.worktree || '';
  assert.ok(codexTask.worktree, '충돌로 건너뛴 worktree는 수동 확인을 위해 보존된다');
});

test('Part D: deploy intent injects pre-deploy commit/merge/cleanup instructions and cleanupCompletedWorktrees deletes merged worktrees only', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-d-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-d-repo-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });
  await initRepo(repoDir);

  // Create 3 worktrees under .worktrees/: (1) merged clean, (2) unmerged clean, (3) merged dirty
  await git(repoDir, 'worktree', 'add', '-b', 'quorum/task-merged1', '.worktrees/merged-wt', 'HEAD');
  await writeFile(join(repoDir, '.worktrees/merged-wt', 'm.js'), 'export const m = 1;\n');
  await git(join(repoDir, '.worktrees/merged-wt'), 'add', 'm.js');
  await git(join(repoDir, '.worktrees/merged-wt'), 'commit', '-m', 'merged feature');
  await git(repoDir, 'merge', '--no-edit', 'quorum/task-merged1');

  await git(repoDir, 'worktree', 'add', '-b', 'quorum/task-unmerged1', '.worktrees/unmerged-wt', 'HEAD');
  await writeFile(join(repoDir, '.worktrees/unmerged-wt', 'u.js'), 'export const u = 1;\n');
  await git(join(repoDir, '.worktrees/unmerged-wt'), 'add', 'u.js');
  await git(join(repoDir, '.worktrees/unmerged-wt'), 'commit', '-m', 'unmerged commit');

  await git(repoDir, 'worktree', 'add', '-b', 'quorum/task-dirty1', '.worktrees/dirty-wt', 'HEAD');
  await writeFile(join(repoDir, '.worktrees/dirty-wt', 'dirty.js'), 'uncommitted\n');

  const store = openStore(dataDir);
  const workPrompts = [];
  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    async provider(id, opts) {
      if (opts.stage === 'decide') {
        return JSON.stringify({
          action: 'work',
          message: '배포 전 절차를 포함해 진행합니다.',
          tasks: [{ agent: 'codex', title: 'dev 배포 준비 및 반영', instruction: '변경 확인 후 dev 배포', computerUse: false, phase: 'implement' }],
          consultations: [], questions: [], questionOptions: [], planTaskIds: [], taskId: '', write: false, computerUse: false, preset: '',
        });
      }
      if (opts.stage === 'work') {
        workPrompts.push(opts.prompt);
        return JSON.stringify({ message: '배포 완료', status: 'done' });
      }
      return 'ok';
    },
  });

  const room = {
    id: 'r-d-deploy', name: 'd-deploy', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], autoReview: false,
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: '지금 dev 배포해줘', mode: 'auto', requestedMode: 'auto' });
  await waitUntil(() => !collab.isActive(room.id));

  assert.equal(workPrompts.length, 1);
  assert.match(workPrompts[0], /\[배포 직전 필수 절차\]/);
  assert.match(workPrompts[0], /커밋하고.*병합\(merge\).*워크트리/);

  assert.equal(existsSync(join(repoDir, '.worktrees/merged-wt')), false, '병합 완료된 깨끗한 워크트리는 자동 삭제된다');
  assert.equal(existsSync(join(repoDir, '.worktrees/unmerged-wt')), true, '미병합 워크트리는 보존된다');
  assert.equal(existsSync(join(repoDir, '.worktrees/dirty-wt')), true, '미커밋 변경이 있는 워크트리는 보존된다');

  // Direct unit check on cleanupCompletedWorktrees idempotency
  const secondCleanup = await cleanupCompletedWorktrees(repoDir);
  assert.equal(secondCleanup.removed.length, 0);
});
