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
import { cleanupCompletedWorktrees, createTaskWorktree, removeTaskWorktree } from '../lib/git-checkpoints.js';
import { snapshotProject } from '../lib/project-changes.js';
import { openStore } from '../lib/store.js';
import { parseReviewVerdict } from '../lib/verify-loop.js';
import { failedReport, passedReport, passedVerification } from './fixtures/verification.js';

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

test('느린 체크아웃도 8초 후 중단하지 않고 격리된 사본에서 작업한다', async t => {
  const repo = await mkdtemp(join(tmpdir(), 'quorum-slow-checkout-'));
  let wt;
  t.after(async () => {
    if (wt) await removeTaskWorktree(repo, wt.root, wt.branch);
    await rm(repo, { recursive: true, force: true });
  });
  await initRepo(repo);
  await git(repo, 'config', 'core.hooksPath', join(repo, '.git', 'hooks'));
  await writeFile(join(repo, '.git', 'hooks', 'post-checkout'),
    '#!/bin/sh\nsleep 9\necho ready > checkout-ready\n', { mode: 0o755 });
  wt = await createTaskWorktree(repo, 'slow');
  assert.equal((await readFile(join(wt.path, 'checkout-ready'), 'utf8')).trim(), 'ready');
  assert.equal(existsSync(join(repo, 'checkout-ready')), false);
});

test('중단한 요청은 작업 사본을 만들지 않고 잘못된 기준 커밋은 오류로 보고한다', async t => {
  const repo = await mkdtemp(join(tmpdir(), 'quorum-cancel-checkout-'));
  t.after(() => rm(repo, { recursive: true, force: true }));
  await initRepo(repo);
  await assert.rejects(createTaskWorktree(repo, 'stop', { signal: AbortSignal.abort() }), { name: 'AbortError' });
  await assert.rejects(createTaskWorktree(repo, 'invalid', { baseCommit: 'deadbeef' }), /기준 스냅샷/);
  assert.equal((await git(repo, 'branch', '--list', 'quorum/*')).trim(), '');
});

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
  assert.match(prompt, /커밋·푸시·배포·외부 전송은 작업 지시에 넣지 마세요/);
});

test('Part B: parseReviewVerdict and stripInternalTags handle FIX/PASS and untagged reviews safely', () => {
  assert.deepEqual(parseReviewVerdict('문제 없습니다'), {
    verdict: 'unverified',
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
        return failedReport('boundary', `경계 조건 누락 (${reviewCalls}차)`, 'REVIEW_VERDICT');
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
  assert.equal(room.run.status, 'partial', '해소되지 않은 FIX는 완료가 아니다');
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
        return failedReport('check', 'ready 값이 false로 고정되어 있습니다.') + '\nHABLYU_RESULT done';
      }
      if (opts.stage === 'review' && id === 'anti') {
        return passedReport('ready', '수정 후 ready=true 확인했습니다.');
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
  assert.equal(room.run.status, 'done');
  assert.equal(room.tasks.find(item => item.phase === 'verify').status, 'done');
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

test('Part D: only explicit work mode injects pre-deploy instructions and cleans merged worktrees', async t => {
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
        if (opts.taskPhase === 'verify') {
          const merged = await git(opts.cwd, 'show', 'HEAD:m.js');
          assert.equal(merged, 'export const m = 1;\n');
          return passedVerification('merge', 'HEAD의 m.js에서 병합된 m = 1 확인');
        }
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

  assert.equal(room.run.status, 'done');
  assert.equal(workPrompts.length, 2);
  assert.doesNotMatch(workPrompts[0], /\[배포 직전 필수 절차\]/);
  assert.match(workPrompts[0], /작업 폴더 안의 편집과 로컬 검증만 허용/);
  assert.equal(existsSync(join(repoDir, '.worktrees/merged-wt')), true);
  assert.doesNotMatch(workPrompts[1], /\[배포 직전 필수 절차\]/);
  assert.match(workPrompts[1], /외부로 전송·배포하지 마세요/);
  assert.equal(room.tasks.at(-1).phase, 'verify');

  collab.start(room, { text: '@코덱 지금 dev 배포해줘', mode: 'work' });
  await waitUntil(() => !collab.isActive(room.id));
  assert.equal(room.run.status, 'done');
  assert.match(workPrompts.at(-1), /\[배포 직전 필수 절차\]/);
  assert.match(workPrompts.at(-1), /커밋하고.*병합\(merge\).*워크트리/);
  assert.equal(existsSync(join(repoDir, '.worktrees/merged-wt')), false, '병합 완료된 깨끗한 워크트리는 자동 삭제된다');
  assert.equal(existsSync(join(repoDir, '.worktrees/unmerged-wt')), true, '미병합 워크트리는 보존된다');
  assert.equal(existsSync(join(repoDir, '.worktrees/dirty-wt')), true, '미커밋 변경이 있는 워크트리는 보존된다');

  // Direct unit check on cleanupCompletedWorktrees idempotency
  const secondCleanup = await cleanupCompletedWorktrees(repoDir);
  assert.equal(secondCleanup.removed.length, 0);
});

test('Cross-room concurrency: read-only rooms never block or get blocked by write rooms on the same workspace', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-rw-conc-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-rw-conc-repo-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });
  await initRepo(repoDir);

  let releaseWriter;
  const writerGate = new Promise(resolve => { releaseWriter = resolve; });
  const store = openStore(dataDir);

  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    async provider(id, opts) {
      if (opts.writable) {
        await writerGate;
        await writeFile(join(opts.cwd, 'main-edit.js'), 'export const w = 1;\n');
        return JSON.stringify({ message: '쓰기 완료', status: 'done' });
      }
      if (opts.stage === 'decide') {
        return JSON.stringify({
          action: 'answer', message: '읽기 전용 설계 분석 완료',
          tasks: [], consultations: [], questions: [], questionOptions: [], planTaskIds: [], taskId: '', write: false, computerUse: false, preset: '',
        });
      }
      return JSON.stringify({ message: `${id} 읽기 응답`, questions: [], consultations: [] });
    },
  });

  const writeRoom = {
    id: 'r-write-lock', name: '개발방', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], autoReview: false, notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  const readRoomA = {
    id: 'r-read-auto', name: '설계 점검방', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], autoReview: false, notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  const readRoomB = {
    id: 'r-read-discuss', name: '기획 논의방', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], autoReview: false, notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(writeRoom, readRoomA, readRoomB);

  collab.start(writeRoom, { text: '@코덱 기능 구현해', mode: 'work' });
  await waitUntil(() => collab.isActive(writeRoom.id));

  // While writeRoom is running, both auto(answer) and discuss must start without 409 and finish done
  collab.start(readRoomA, { text: '구조 설계 점검해줘', mode: 'auto', requestedMode: 'auto' });
  collab.start(readRoomB, { text: '아키텍처 논의해줘', mode: 'discuss' });
  await waitUntil(() => !collab.isActive(readRoomA.id) && !collab.isActive(readRoomB.id));

  assert.equal(readRoomA.run.status, 'done');
  assert.equal(readRoomB.run.status, 'done');
  assert.equal(collab.isActive(writeRoom.id), true, '읽기 방이 끝나는 동안에도 쓰기 방은 계속 진행 중');

  releaseWriter();
  await waitUntil(() => !collab.isActive(writeRoom.id));
  assert.equal(writeRoom.run.status, 'done');
});

test('Cross-room write isolation: concurrent second write room auto-isolates in Git worktree and merges or preserves safely', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-ww-iso-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-ww-iso-repo-'));
  t.after(async () => {
    await git(repoDir, 'worktree', 'prune').catch(() => {});
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });
  await initRepo(repoDir);

  let releaseA;
  const gateA = new Promise(resolve => { releaseA = resolve; });
  let releaseB;
  const gateB = new Promise(resolve => { releaseB = resolve; });
  const cwds = {};

  const store = openStore(dataDir);
  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    async provider(id, opts) {
      if (opts.stage === 'decide') {
        return JSON.stringify({
          action: 'work',
          message: '격리 작업 실행',
          tasks: [{ agent: 'codex', title: 'B 작성', instruction: 'b.js 작성', computerUse: false, phase: 'implement' }],
          consultations: [], questions: [], questionOptions: [], planTaskIds: [], taskId: '', write: false, computerUse: false, preset: '',
        });
      }
      if (opts.taskPhase === 'verify') {
        cwds.verifyB = opts.cwd;
        assert.equal(await readFile(join(opts.cwd, 'b-room.js'), 'utf8'), 'export const b = 2;\n');
        return passedVerification('isolated', '격리 사본의 b-room.js에서 b = 2 확인');
      }
      if (opts.writable) {
        if (opts.request.includes('방 A')) {
          cwds.A = opts.cwd;
          await gateA;
          await writeFile(join(opts.cwd, 'a-room.js'), 'export const a = 1;\n');
          return JSON.stringify({ message: '방 A 완료', status: 'done' });
        }
        cwds.B = opts.cwd;
        await gateB;
        await writeFile(join(opts.cwd, 'b-room.js'), 'export const b = 2;\n');
        return JSON.stringify({ message: '방 B 완료', status: 'done' });
      }
      return 'ok';
    },
  });

  const roomA = {
    id: 'r-ww-a', name: '방A', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['codex'], autoReview: false, notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  const roomB = {
    id: 'r-ww-b', name: '방B', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['codex'], autoReview: false, notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(roomA, roomB);

  // Start Room A writing in main repo, then Room B in auto mode transitioning to work
  collab.start(roomA, { text: '@코덱 방 A 작업해', mode: 'work' });
  await waitUntil(() => Boolean(cwds.A));
  assert.equal(cwds.A, repoDir);

  collab.start(roomB, { text: '방 B 수정해', mode: 'auto', requestedMode: 'auto' });
  await waitUntil(() => Boolean(cwds.B));
  assert.notEqual(cwds.B, repoDir, '두 번째 쓰기 방은 409 대신 별도 Git worktree로 자동 격리된다');
  assert.ok(roomB.messages.some(m => m.author === 'system' && m.text.includes('격리된 작업 사본')));

  // Subcase: Room A finishes first -> Room B then finishes, auto-merges into repoDir and cleans worktree
  releaseA();
  await waitUntil(() => !collab.isActive(roomA.id));
  assert.equal(existsSync(join(repoDir, 'a-room.js')), true);

  releaseB();
  await waitUntil(() => !collab.isActive(roomB.id));
  assert.equal(roomB.run.status, 'done');
  assert.equal(cwds.verifyB, cwds.B, '검증은 병합 전의 같은 작업 사본에서 진행한다');
  assert.equal(existsSync(join(repoDir, 'b-room.js')), true, '앞선 방 종료 후 격리 작업 사본이 자동 병합·반영된다');
  assert.equal(roomB.run.worktree, undefined, '자동 병합 후 run.worktree 참조가 정리된다');
  const wtList = await git(repoDir, 'worktree', 'list', '--porcelain');
  assert.equal((wtList.match(/^worktree /gmu) || []).length, 1, '임시 worktree가 자동 삭제된다');

  // Subcase 3b: Room C finishes WHILE Room A2 is still active -> preserves commit safely in isolated worktree
  let releaseA2;
  const gateA2 = new Promise(resolve => { releaseA2 = resolve; });
  let releaseC;
  const gateC = new Promise(resolve => { releaseC = resolve; });
  const cwds2 = {};
  const collab2 = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    async provider(id, opts) {
      if (opts.writable) {
        if (opts.request.includes('A2')) {
          cwds2.A2 = opts.cwd;
          await gateA2;
          await writeFile(join(opts.cwd, 'a2-room.js'), 'export const a2 = 1;\n');
          return JSON.stringify({ message: 'A2 완료', status: 'done' });
        }
        cwds2.C = opts.cwd;
        await gateC;
        await writeFile(join(opts.cwd, 'c-room.js'), 'export const c = 1;\n');
        return JSON.stringify({ message: 'C 완료', status: 'done' });
      }
      return 'ok';
    },
  });
  const roomA2 = {
    id: 'r-ww-a2', name: '방A2', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['codex'], autoReview: false, notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  const roomC = {
    id: 'r-ww-c', name: '방C', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['codex'], autoReview: false, notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(roomA2, roomC);

  collab2.start(roomA2, { text: '@코덱 A2 작업', mode: 'work' });
  await waitUntil(() => Boolean(cwds2.A2));
  collab2.start(roomC, { text: '@코덱 C 작업', mode: 'work' });
  await waitUntil(() => Boolean(cwds2.C));
  assert.notEqual(cwds2.C, repoDir);

  releaseC();
  await waitUntil(() => !collab2.isActive(roomC.id));
  assert.equal(existsSync(join(repoDir, 'c-room.js')), false, '메인 방이 작업 중이면 메인 작업 트리에 자동 병합하지 않는다');
  assert.ok(roomC.run.worktree, '보존된 작업 사본 경로가 run.worktree에 남는다');
  assert.ok(roomC.messages.some(m => m.author === 'system' && m.text.includes('커밋해 보존했습니다')));

  releaseA2();
  await waitUntil(() => !collab2.isActive(roomA2.id));
});

test('Handoff cleanup: parallel worktree handoff clears worktree metadata from both original failed and handed-off tasks', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-handoff-wt-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-handoff-wt-repo-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });
  await initRepo(repoDir);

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
          message: '병렬 작업 + 인계',
          tasks: [
            { agent: 'claude', title: 'X 구현', instruction: 'x.js 작성', computerUse: false, phase: 'implement' },
            { agent: 'codex', title: 'Y 구현', instruction: 'y.js 작성', computerUse: false, phase: 'implement' },
          ],
        });
      }
      if (opts.stage === 'work' && id === 'claude') {
        const err = new Error('5-hour usage limit reached');
        err.quotaLimited = true;
        throw err;
      }
      if (opts.stage === 'work') {
        const file = opts.prompt.includes('"x.js 작성"') ? 'x.js' : 'y.js';
        await writeFile(join(opts.cwd, file), `export const ok = true;\n`);
        return JSON.stringify({ message: `${file} 완료`, status: 'done' });
      }
      if (opts.stage === 'summary') return JSON.stringify({ message: '요약 완료' });
      return 'ok';
    },
  });

  const room = {
    id: 'r-handoff-wt', name: 'handoff-wt', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], parallelWorktrees: true, autoReview: false,
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: '병렬로 x.js와 y.js 구현해줘', mode: 'work' });
  await waitUntil(() => !collab.isActive(room.id));

  assert.equal(existsSync(join(repoDir, 'x.js')), true);
  assert.equal(existsSync(join(repoDir, 'y.js')), true);
  assert.equal(room.tasks.every(task => !task.worktree), true, '실패 후 인계된 원본 태스크까지 worktree 메타데이터가 모두 정리된다');
});

test('Shared quota limit + no auto-switch + cross-room peer handoff (discuss, work, direct)', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-shared-lim-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-shared-lim-repo-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });
  await initRepo(repoDir);

  let activeClaudeProfile = 'default';
  let claudeCalls = 0;
  const store = openStore(dataDir);
  const futureReset = new Date(Date.now() + 60 * 60 * 1000).toISOString();

  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    account(agentId) {
      if (agentId === 'claude') return { profile: activeClaudeProfile, env: {} };
      return { profile: 'default', env: {} };
    },
    async provider(id, opts) {
      if (id === 'claude') {
        claudeCalls += 1;
        if (activeClaudeProfile === 'default') {
          const err = new Error('5-hour limit reached');
          err.quotaLimited = true;
          err.usageLimitResetAt = futureReset;
          throw err;
        }
        return opts.writable ? '개인계정 클로 완료\nHABLYU_RESULT done' : JSON.stringify({ message: '개인계정 클로 의견', questions: [] });
      }
      if (opts.stage === 'decide') {
        if (opts.request.includes('구조 분석')) {
          return JSON.stringify({
            action: 'consult',
            message: '안티·클로에게 확인합니다.',
            consultations: [
              { agent: 'anti', question: '화면 분석' },
              { agent: 'claude', question: '설계 분석' },
            ],
            tasks: [], questions: [], questionOptions: [], planTaskIds: [], taskId: '', write: false, computerUse: false, preset: '',
          });
        }
        return JSON.stringify({
          action: 'work',
          message: '작업 실행',
          tasks: [{ agent: 'claude', title: '클로 몫 수정', instruction: 'shared.js 작성', computerUse: false, phase: 'implement' }],
          consultations: [], questions: [], questionOptions: [], planTaskIds: [], taskId: '', write: false, computerUse: false, preset: '',
        });
      }
      if (opts.stage === 'coordinate' || opts.stage === 'conclude') {
        return JSON.stringify({ message: `${id} 최종 분석 결론`, questions: [], consultations: [] });
      }
      if (opts.stage === 'consult') {
        return JSON.stringify({ message: `${id} 의견 분석`, questions: [] });
      }
      if (opts.taskPhase === 'verify') {
        const writer = roomB.tasks.find(task => task.phase !== 'verify').agent;
        assert.notEqual(writer, 'claude');
        assert.equal(await readFile(join(opts.cwd, 'shared.js'), 'utf8'), `export const by = ${JSON.stringify(writer)};\n`);
        return passedVerification('handoff', `shared.js에서 인계 담당자 ${writer} 일치 확인`);
      }
      if (opts.writable) {
        await writeFile(join(opts.cwd, 'shared.js'), `export const by = ${JSON.stringify(id)};\n`);
        return JSON.stringify({ message: `${id} 인계 구현 완료`, status: 'done' });
      }
      return `${id} 응답`;
    },
  });

  const roomA = {
    id: 'r-lim-a', name: 'A방', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], autoReview: false, notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  const roomB = {
    id: 'r-lim-b', name: 'B방', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], autoReview: false, notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(roomA, roomB);

  // 1) Room A hits quotaLimited on claude (profile: default); no auto account switch happens!
  collab.start(roomA, { text: '@클로 응답해봐', mode: 'discuss' });
  await waitUntil(() => !collab.isActive(roomA.id));
  assert.equal(activeClaudeProfile, 'default', '한도가 걸려도 계정을 자동 교체하지 않는다');
  assert.ok(store.data.limitedProfiles?.['claude:default'], '공유 프로필 한도 캐시에 기록된다');
  assert.equal(roomA.run.status, 'done', '유효한 다른 참여자가 이어받아 완료된다');
  const callsAfterRoomA = claudeCalls;

  // 2) Brand-new Room B immediately knows claude:default is limited across rooms:
  //    - consult skips claude without wasting a CLI call and completes cleanly
  collab.start(roomB, { text: '구조 분석해줘', mode: 'auto', requestedMode: 'auto' });
  await waitUntil(() => !collab.isActive(roomB.id));
  assert.equal(claudeCalls, callsAfterRoomA, '새 방에서는 한도 도달한 클로 계정을 재호출하지 않는다');
  assert.equal(roomB.run.status, 'done');

  //    - pre-flight work task assigned to claude automatically hands off to codex/anti
  collab.start(roomB, { text: '수정 진행해', mode: 'auto', requestedMode: 'auto' });
  await waitUntil(() => !collab.isActive(roomB.id));
  assert.equal(claudeCalls, callsAfterRoomA);
  assert.equal(roomB.run.status, 'done');
  assert.equal(existsSync(join(repoDir, 'shared.js')), true);
  assert.equal(roomB.tasks.at(-1).phase, 'verify');
  assert.notEqual(roomB.tasks.at(-1).agent, 'claude');

  // 3) Manual profile switch to 7cc4d74b unblocks claude immediately without auto-switching
  activeClaudeProfile = '7cc4d74b';
  collab.start(roomB, { text: '@클로 이제 돼?', mode: 'discuss' });
  await waitUntil(() => !collab.isActive(roomB.id));
  assert.equal(claudeCalls, callsAfterRoomA + 1, '수동 계정 전환 후 새 프로필로 클로가 즉시 호출된다');
  assert.equal(roomB.messages.at(-1).author, 'claude');
});
