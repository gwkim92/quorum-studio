import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { existsSync } from 'node:fs';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { promisify } from 'node:util';
import {
  activeLimitedAgents, activeRejoinedAgents, buildExecutionWaves, createCollaboration, decisionInstructions, recentSoloStreak,
} from '../lib/collaboration.js';
import { snapshotProject } from '../lib/project-changes.js';
import { createTaskWorktree, mergeWorktree, removeTaskWorktree, worktreeMergeStatus } from '../lib/git-checkpoints.js';
import { openStore } from '../lib/store.js';
import { passedResult, passedReview } from './fixtures/verification.js';

const execFileAsync = promisify(execFile);

async function git(cwd, ...args) {
  const { stdout } = await execFileAsync('git', args, { cwd });
  return stdout;
}

async function verifyOutput(cwd, filename, expected, { committed = false } = {}) {
  assert.equal(await readFile(join(cwd, filename), 'utf8'), expected);
  if (committed) assert.equal(await git(cwd, 'show', 'HEAD:' + filename), expected);
  return JSON.stringify(passedResult('file', `${filename} 파일에서 ${expected.trim()} 확인`));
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

test('two-wave execution: implement tasks run in parallel worktrees & merge BEFORE sequential verify runs in workspace', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-waves-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-waves-repo-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });

  await initRepo(repoDir);
  const store = openStore(dataDir);
  const timeline = [];
  let antiPrompt = '';
  let antiSawBothMergedFiles = false;
  let antiRanInMainWorkspace = false;

  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    async provider(id, opts) {
      if (opts.stage === 'propose') return `${id} 의견`;
      if (opts.stage === 'assign') {
        return JSON.stringify({
          message: '구현 병렬 실행 후 순차 검증으로 나눕니다.',
          tasks: [
            { agent: 'claude', title: '파일 A 구현', instruction: 'a.js 작성', computerUse: false, phase: 'implement' },
            { agent: 'codex', title: '파일 B 구현', instruction: 'b.js 작성', computerUse: false, phase: 'implement' },
            { agent: 'anti', title: '통합 검증', instruction: 'a.js와 b.js 동작 확인', computerUse: false, phase: 'verify' },
          ],
        });
      }
      if (opts.stage === 'work') {
        timeline.push(`${id}:start`);
        if (id === 'claude' || id === 'codex') {
          const file = id === 'claude' ? 'a.js' : 'b.js';
          await new Promise(r => setTimeout(r, 40));
          await writeFile(join(opts.cwd, file), `export const ${id} = true;\n`);
          timeline.push(`${id}:end`);
          return JSON.stringify({ message: `${file} 구현 완료`, status: 'done' });
        }
        if (id === 'anti') {
          antiPrompt = opts.prompt;
          antiRanInMainWorkspace = opts.cwd === repoDir;
          antiSawBothMergedFiles = existsSync(join(opts.cwd, 'a.js')) && existsSync(join(opts.cwd, 'b.js'));
          timeline.push('anti:end');
          assert.ok(antiSawBothMergedFiles);
          return JSON.stringify(passedResult('merge', 'a.js·b.js 통합 확인 완료'));
        }
      }
      if (opts.stage === 'summary') return JSON.stringify({ message: '전체 작업 취합 완료' });
      return 'ok';
    },
  });

  const room = {
    id: 'r-waves', name: 'waves', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], parallelWorktrees: true, autoReview: false,
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: 'a.js와 b.js를 구현하고 통합 확인해 줘', mode: 'work' });
  await waitUntil(() => !collab.isActive(room.id));

  assert.equal(room.run.status, 'done');
  assert.equal(antiRanInMainWorkspace, true, 'verify 과제는 격리 사본이 아닌 메인 작업 폴더에서 실행된다');
  assert.equal(antiSawBothMergedFiles, true, 'verify 과제는 implement 병합이 끝난 뒤 병합된 파일을 본다');
  assert.match(antiPrompt, /앞서 끝난 작업 결과/, 'verify 과제에 implement 단계 결과가 전달된다');
  assert.match(antiPrompt, /같은 합류 방의 직전 참여자 턴이 남긴 미커밋 기록/, '공유 체크아웃에서 직전 동료의 미커밋 기록으로 중단하지 않도록 안내한다');
  const antiStart = timeline.indexOf('anti:start');
  assert.ok(antiStart > timeline.indexOf('claude:end'), timeline.join(', '));
  assert.ok(antiStart > timeline.indexOf('codex:end'), timeline.join(', '));
  assert.equal(room.tasks.find(item => item.agent === 'anti').phase, 'verify');
});

test('autoReview triggers across direct git commits during work and write:true resume', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-rev-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-rev-repo-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });

  await initRepo(repoDir);
  const store = openStore(dataDir);
  const reviews = [];
  let runPhase = 1;

  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    async provider(id, opts) {
      if (opts.stage === 'decide') {
        if (runPhase === 1) {
          return JSON.stringify({
            action: 'work', message: '코덱이 먼저 수정합니다.',
            tasks: [{ agent: 'codex', title: '커밋 포함 수정', instruction: 'app.js 작성 후 커밋', computerUse: false, phase: 'implement' }],
            consultations: [], questions: [], questionOptions: [], planTaskIds: [], taskId: '', write: false, computerUse: false, preset: '',
          });
        }
        return JSON.stringify({
          action: 'resume', message: '추가 수정 이어갑니다.',
          tasks: [], consultations: [], questions: [], questionOptions: [], planTaskIds: [],
          taskId: room.tasks[0].id, write: true, computerUse: false, preset: '',
        });
      }
      const filename = runPhase === 1 ? 'app.js' : 'patch.js';
      if (opts.taskPhase === 'verify') {
        return verifyOutput(opts.cwd, filename, `export const v = ${runPhase};\n`, { committed: true });
      }
      if (opts.stage === 'work' || opts.stage === 'direct') {
        await writeFile(join(opts.cwd, filename), `export const v = ${runPhase};\n`);
        await git(opts.cwd, 'add', filename);
        await git(opts.cwd, 'commit', '-m', `commit ${runPhase}`);
        return JSON.stringify({ message: `${filename} 커밋 완료`, status: 'done' });
      }
      if (opts.stage === 'review') {
        reviews.push({ id, prompt: opts.prompt });
        return passedReview('commit', `${id}이 ${filename} 커밋의 변경분 검토 완료`);
      }
      return 'ok';
    },
  });

  const room = {
    id: 'r-rev', name: 'rev', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], autoReview: true,
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: 'app.js 수정해서 커밋해줘', mode: 'auto', requestedMode: 'auto' });
  await waitUntil(() => !collab.isActive(room.id));
  assert.equal(room.run.status, 'done');
  assert.equal(reviews.length, 1, '직접 커밋한 work도 autoReview가 돈다');
  assert.match(reviews[0].prompt, /app\.js/);
  assert.match(reviews[0].prompt, /Diff 발췌:/);

  runPhase = 2;
  collab.start(room, { text: '방금 작업에 patch.js도 이어서 추가해', mode: 'auto', requestedMode: 'auto' });
  await waitUntil(() => !collab.isActive(room.id));
  assert.equal(room.run.status, 'done');
  assert.equal(reviews.length, 2, 'write:true resume 완료 후에도 autoReview가 돈다');
  assert.match(reviews[1].prompt, /patch\.js/);
});

test('recentSoloStreak & decisionInstructions: detects consecutive solo runs and includes anti-monopoly guidance', () => {
  const history = [
    { taskIds: [], agents: { codex: '답변' } },
    { taskIds: ['t1'], agents: { codex: '완료' } },
    { taskIds: ['t2'], agents: { codex: '완료' } },
    { taskIds: ['t3'], agents: { codex: '완료' } },
  ];
  assert.deepEqual(recentSoloStreak(history, ['anti', 'claude', 'codex']), { agent: 'codex', count: 3 });
  assert.equal(recentSoloStreak(history, ['codex']), null, '단일 참여자 방은 제외');
  assert.equal(
    recentSoloStreak([...history, { taskIds: ['t4', 't5'], agents: { anti: '완료', codex: '완료' } }], ['anti', 'claude', 'codex']),
    null,
  );

  const inst = decisionInstructions({
    coordinator: 'codex',
    enabled: ['anti', 'claude', 'codex'],
    mentioned: [],
    hasWorkspace: true,
    plan: null,
    tasks: [],
    recentSolo: { agent: 'codex', count: 3 },
  });
  assert.match(inst, /최근 3회 연속으로 코덱 단독 작업/);
  assert.match(inst, /안티·클로/);
  assert.match(inst, /"phase":"implement"/);
});

test('runTeam: skips redundant inspect turn when a recent message already observed via computerUse', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-team-lite-'));
  t.after(() => rm(dataDir, { recursive: true, force: true }));
  const store = openStore(dataDir);
  const stages = [];

  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: async () => ({ kind: 'not-git' }),
    computerReady: async () => true,
    async provider(id, opts) {
      stages.push(`${id}:${opts.stage}`);
      if (opts.stage === 'consult') return `${id} 의견입니다.`;
      if (opts.stage === 'team-assign') {
        return JSON.stringify({
          message: '의견에 따라 나눠 진행합니다.',
          tasks: [
            { agent: 'codex', title: '코드 수정', instruction: '수정', computerUse: false, phase: 'implement' },
            { agent: 'anti', title: '화면 확인', instruction: '브라우저 확인', computerUse: true, phase: 'verify' },
          ],
          questions: [],
          questionOptions: [],
        });
      }
      if (opts.taskPhase === 'verify') return JSON.stringify(passedResult('portal', '포털 화면에서 변경 문구 확인'));
      if (opts.stage === 'work') return JSON.stringify({ message: `${id} 완료`, status: 'done' });
      if (opts.stage === 'summary') return JSON.stringify({ message: '정리 완료' });
      return 'ok';
    },
  });

  const room = {
    id: 'r-team-lite', name: 'team-lite', workspace: dataDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], computerUse: true,
    notes: '', sessions: {}, tasks: [],
    messages: [{ id: 'prev-obs', author: 'codex', text: '직전 턴에서 Chrome으로 포털 화면을 확인했습니다.', computerUse: true }],
    run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: '방금 확인한 포털 동선을 함께 고치고 검증하자', mode: 'team' });
  await waitUntil(() => !collab.isActive(room.id));

  assert.equal(room.run.status, 'done');
  assert.equal(stages.some(s => s.endsWith(':inspect')), false, '직전 관찰이 있으면 중복 inspect를 건너뛴다');
  assert.ok(stages.includes('anti:consult') && stages.includes('claude:consult'));
});

test('autoReview & snapshotProject handle repos with >160 preexisting untracked files cleanly', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-many-untracked-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-many-untracked-repo-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });

  await initRepo(repoDir);
  await writeFile(join(repoDir, 'tracked.js'), 'export const n = 1;\n');
  await git(repoDir, 'add', 'tracked.js');
  await git(repoDir, 'commit', '-m', 'add tracked.js');
  for (let i = 0; i < 170; i++) {
    await writeFile(join(repoDir, `shot-${i}.png`), 'fake-png');
  }

  const snap = await snapshotProject(repoDir);
  assert.equal(snap.kind, 'git');
  assert.equal(snap.untrackedOmitted, true);
  assert.ok(snap.head);

  const store = openStore(dataDir);
  const reviews = [];
  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    async provider(id, opts) {
      if (opts.stage === 'decide') {
        return JSON.stringify({
          action: 'work', message: '코덱이 tracked.js를 고칩니다.',
          tasks: [{ agent: 'codex', title: 'tracked.js 수정', instruction: 'tracked.js 수정 후 커밋', computerUse: false, phase: 'implement' }],
          consultations: [], questions: [], questionOptions: [], planTaskIds: [], taskId: '', write: false, computerUse: false, preset: '',
        });
      }
      if (opts.taskPhase === 'verify') {
        return verifyOutput(opts.cwd, 'tracked.js', 'export const n = 2;\n', { committed: true });
      }
      if (opts.stage === 'work') {
        await writeFile(join(opts.cwd, 'tracked.js'), 'export const n = 2;\n');
        await git(opts.cwd, 'add', 'tracked.js');
        await git(opts.cwd, 'commit', '-m', 'update tracked');
        return JSON.stringify({ message: 'tracked.js 수정 완료', status: 'done' });
      }
      if (opts.stage === 'review') {
        reviews.push({ id, prompt: opts.prompt });
        return passedReview('tracked', `${id}이 tracked.js 변경분의 n = 2 확인`);
      }
      return 'ok';
    },
  });

  const room = {
    id: 'r-many-untracked', name: 'many', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], autoReview: true,
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: 'tracked.js 고쳐서 커밋해줘', mode: 'auto', requestedMode: 'auto' });
  await waitUntil(() => !collab.isActive(room.id));

  assert.equal(room.run.status, 'done');
  assert.equal(reviews.length, 1, '미추적 파일이 160개를 넘어도 autoReview가 동작한다');
  assert.match(reviews[0].prompt, /tracked\.js/);
  assert.doesNotMatch(reviews[0].prompt, /shot-0\.png/, '기존 미추적 파일은 리뷰 대상에 섞지 않는다');
  assert.deepEqual(room.history.at(-1).changes.files.map(f => f.path), ['tracked.js']);
});

test('parallelWorktrees + computerUse: implement wave isolates worktrees & auto-merges while verify wave owns browser', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-cu-pw-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-cu-pw-repo-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });

  await initRepo(repoDir);
  const store = openStore(dataDir);
  const observed = [];

  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    computerReady: async () => true,
    async provider(id, opts) {
      if (opts.stage === 'propose') return `${id} 의견`;
      if (opts.stage === 'assign') {
        return JSON.stringify({
          message: '구현 병렬 + 검증 전용 브라우저',
          tasks: [
            { agent: 'claude', title: 'A 구현', instruction: 'a.js', computerUse: true, phase: 'implement' },
            { agent: 'codex', title: 'B 구현', instruction: 'b.js', computerUse: true, phase: 'implement' },
            { agent: 'anti', title: '브라우저 검증', instruction: '화면 확인', computerUse: true, phase: 'verify' },
          ],
        });
      }
      if (opts.stage === 'work') {
        observed.push({ id, cu: Boolean(opts.computerUse), cwd: opts.cwd });
        if (id === 'claude' || id === 'codex') {
          const file = id === 'claude' ? 'a.js' : 'b.js';
          await writeFile(join(opts.cwd, file), `export const ${id} = 1;\n`);
          return JSON.stringify({ message: `${file} 완료`, status: 'done' });
        }
        return JSON.stringify(passedResult('browser', '브라우저에서 A와 B 모두 표시됨'));
      }
      if (opts.stage === 'summary') return JSON.stringify({ message: '요약 완료' });
      return 'ok';
    },
  });

  const room = {
    id: 'r-cu-pw', name: 'cu-pw', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], parallelWorktrees: true, computerUse: true, autoReview: false,
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: '구현 나누고 브라우저로 검증해줘', mode: 'work' });
  await waitUntil(() => !collab.isActive(room.id));

  assert.equal(room.run.status, 'done');
  const claudeRun = observed.find(o => o.id === 'claude');
  const codexRun = observed.find(o => o.id === 'codex');
  const antiRun = observed.find(o => o.id === 'anti');
  assert.equal(claudeRun.cu, false);
  assert.equal(codexRun.cu, false);
  assert.notEqual(claudeRun.cwd, repoDir, 'implement 과제는 병렬 격리 worktree에서 실행된다');
  assert.notEqual(codexRun.cwd, repoDir, 'implement 과제는 병렬 격리 worktree에서 실행된다');
  assert.equal(antiRun.cu, true, 'verify 과제는 전용 브라우저를 사용한다');
  assert.equal(antiRun.cwd, repoDir, 'verify 과제는 병합된 메인 폴더에서 실행된다');
  assert.equal(existsSync(join(repoDir, 'a.js')), true);
  assert.equal(existsSync(join(repoDir, 'b.js')), true);
});

test('git-checkpoints: preexisting untracked files in main checkout do not block createTaskWorktree or mergeWorktree', async t => {
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-wt-untracked-'));
  t.after(() => rm(repoDir, { recursive: true, force: true }));
  await initRepo(repoDir);
  await writeFile(join(repoDir, 'qa-screenshot.png'), 'untracked');

  const wt = await createTaskWorktree(repoDir, 'wt-untracked');
  t.after(() => removeTaskWorktree(repoDir, wt.root, wt.branch));
  await writeFile(join(wt.path, 'feature.js'), 'export const ok = true;\n');
  await git(wt.root, 'add', 'feature.js');
  await git(wt.root, 'commit', '-m', 'add feature');

  const mergeState = await worktreeMergeStatus(repoDir, wt.root);
  assert.equal(mergeState.dirtyMain, false);
  assert.equal(mergeState.canMerge, true);
  const merged = await mergeWorktree(repoDir, wt.root);
  assert.equal(merged.merged, true);
  assert.equal(existsSync(join(repoDir, 'feature.js')), true);

  // Dirty tracked file still safely blocks createTaskWorktree
  await writeFile(join(repoDir, 'README.md'), 'dirty tracked edit\n');
  await assert.rejects(() => createTaskWorktree(repoDir, 'wt-dirty'), /커밋되지 않은 변경/);
});

test('Wave 1 failure gate: holds verify wave when implement task fails', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-wave1-gate-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-wave1-gate-repo-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });
  await initRepo(repoDir);
  const store = openStore(dataDir);
  const called = [];

  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    async provider(id, opts) {
      called.push(`${id}:${opts.stage}`);
      if (opts.stage === 'assign') {
        return JSON.stringify({
          message: '구현 후 검증',
          tasks: [
            { agent: 'claude', title: 'P2 구현', instruction: 'p2 구현', computerUse: false, phase: 'implement' },
            { agent: 'anti', title: 'Chrome 검증', instruction: '회귀 검증', computerUse: false, phase: 'verify' },
          ],
        });
      }
      if (opts.stage === 'work' && id !== 'anti') {
        throw Object.assign(new Error('연결 끊김'), { kind: 'connection' });
      }
      if (opts.stage === 'summary') return JSON.stringify({ message: '요약: 구현 실패로 검증 보류' });
      return 'ok';
    },
  });

  const room = {
    id: 'r-wave1-gate', name: 'gate', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], autoReview: false,
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: '@클로 p2 구현해 @안티 검증해', mode: 'work' });
  await waitUntil(() => !collab.isActive(room.id));

  assert.equal(called.includes('anti:work'), false, 'Wave 1이 실패하면 Wave 2 verify는 실행되지 않는다');
  const antiTask = room.tasks.find(item => item.agent === 'anti');
  assert.equal(antiTask.status, 'stopped');
  assert.ok(room.messages.some(m => m.author === 'system' && m.text.includes('후속 검증·배포 단계를 보류했습니다')));
  assert.notEqual(room.run.status, 'done');
});

test('autoReview detects changes inside manual registered .worktrees/* mentioned by writer', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-manual-wt-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-manual-wt-repo-'));
  t.after(async () => {
    await git(repoDir, 'worktree', 'remove', '--force', '.worktrees/manual-fix').catch(() => {});
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });
  await initRepo(repoDir);
  await git(repoDir, 'worktree', 'add', '-b', 'fix/manual-wt', '.worktrees/manual-fix', 'HEAD');

  const store = openStore(dataDir);
  const reviews = [];
  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    async provider(id, opts) {
      if (opts.stage === 'decide') {
        return JSON.stringify({
          action: 'work', message: '수동 worktree 변경도 교차 리뷰합니다.',
          tasks: [{ agent: 'codex', title: '수동 사본 수정', instruction: 'fix.js 수정', computerUse: false, phase: 'implement' }],
          consultations: [], questions: [], questionOptions: [], planTaskIds: [], taskId: '', write: false, computerUse: false, preset: '',
        });
      }
      if (opts.taskPhase === 'verify') {
        return verifyOutput(join(opts.cwd, '.worktrees/manual-fix'), 'fix.js', 'export const fixed = true;\n', { committed: true });
      }
      if (opts.stage === 'work' && id === 'codex') {
        const wtFile = join(repoDir, '.worktrees/manual-fix', 'fix.js');
        await writeFile(wtFile, 'export const fixed = true;\n');
        await git(join(repoDir, '.worktrees/manual-fix'), 'add', 'fix.js');
        await git(join(repoDir, '.worktrees/manual-fix'), 'commit', '-m', 'manual wt commit');
        return JSON.stringify({ message: '.worktrees/manual-fix/fix.js 수정 완료', status: 'done' });
      }
      if (opts.stage === 'review') {
        reviews.push({ id, prompt: opts.prompt });
        return passedReview('fix', `${id}이 fix.js 변경분의 fixed = true 확인`);
      }
      return 'ok';
    },
  });

  const room = {
    id: 'r-manual-wt', name: 'manual-wt', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], autoReview: true,
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: 'fix.js 수정해', mode: 'auto', requestedMode: 'auto' });
  await waitUntil(() => !collab.isActive(room.id));

  assert.equal(room.run.status, 'done');
  assert.equal(reviews.length, 1, '에이전트 답변에 언급된 등록 .worktrees/* 변경도 autoReview가 검증한다');
  assert.match(reviews[0].prompt, /fix\.js/);
  assert.match(reviews[0].prompt, /Diff 발췌:/);
});

test('normal work run without verifyCommand records model reputation automatically', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-rep-work-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-rep-work-repo-'));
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
      if (opts.stage === 'decide') {
        return JSON.stringify({
          action: 'work', message: '작업 진행',
          tasks: [{ agent: 'codex', title: '일반 작업', instruction: '완료 보고', computerUse: false, phase: 'implement' }],
          consultations: [], questions: [], questionOptions: [], planTaskIds: [], taskId: '', write: false, computerUse: false, preset: '',
        });
      }
      if (opts.taskPhase === 'verify') return verifyOutput(opts.cwd, 'report.txt', '완료 보고\n');
      if (opts.stage === 'work') {
        opts.onModel?.({ id: 'gpt-6.2-sol', basis: 'reported' });
        await writeFile(join(opts.cwd, 'report.txt'), '완료 보고\n');
        return JSON.stringify({ message: '작업 완료', status: 'done' });
      }
      return 'ok';
    },
  });

  const room = {
    id: 'r-rep-work', name: 'rep-work', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], autoReview: false,
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: '간단한 작업 해줘', mode: 'auto', requestedMode: 'auto' });
  await waitUntil(() => !collab.isActive(room.id));

  assert.equal(room.run.status, 'done');
  assert.equal(store.data.reputation?.['gpt-6.2-sol']?.events?.verifyPass, 1);
  assert.ok(store.data.reputation?.['gpt-6.2-sol']?.score > 0);
});

test('Wave 1 quota limit automatically hands off to healthy peer and proceeds to Wave 2 verify', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-handoff-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-handoff-repo-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });
  await initRepo(repoDir);
  const store = openStore(dataDir);
  const futureReset = new Date(Date.now() + 2 * 60 * 60 * 1000).toISOString();
  const called = [];

  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    async provider(id, opts) {
      called.push(`${id}:${opts.stage}`);
      if (opts.stage === 'assign') {
        return JSON.stringify({
          message: '구현 후 브라우저 검증',
          tasks: [
            { agent: 'claude', title: 'P2 구현', instruction: 'dashboard.js 완성', computerUse: false, phase: 'implement' },
            { agent: 'anti', title: 'Chrome 검증', instruction: '동작 검증', computerUse: false, phase: 'verify' },
          ],
        });
      }
      if (opts.stage === 'work' && id === 'claude') {
        throw Object.assign(new Error("You've hit your 5-hour limit · resets 4am (Asia/Seoul)"), {
          kind: 'connection',
          quotaLimited: true,
          usageLimitResetAt: futureReset,
        });
      }
      if (opts.stage === 'work' && id === 'codex') {
        assert.match(opts.prompt, /중단되어 아래 작업을 당신에게 인계합니다/);
        return JSON.stringify({ message: '클로 작업 이어받아 dashboard.js 완료', status: 'done' });
      }
      if (opts.stage === 'work' && id === 'anti') {
        return JSON.stringify(passedResult('dashboard', 'Chrome에서 대시보드 표시 확인'));
      }
      if (opts.stage === 'summary') return JSON.stringify({ message: '요약: 코덱 인계 후 완료 및 검증 통과' });
      return 'ok';
    },
  });

  const room = {
    id: 'r-handoff', name: 'handoff', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], autoReview: false,
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: '@클로 p2 구현 @안티 검증', mode: 'work' });
  await waitUntil(() => !collab.isActive(room.id));

  assert.equal(room.run.status, 'done', '인계 후 Wave 2 검증까지 완료되어야 한다');
  assert.equal(room.limitedAgents?.claude?.resetAt, futureReset);
  assert.ok(called.includes('codex:work'), '건강한 동료 코덱에게 자동 인계되어야 한다');
  assert.ok(called.includes('anti:work'), '인계 후 Wave 2 verify가 실행되어야 한다');
  assert.ok(room.messages.some(m => m.author === 'system' && m.text.includes('작업을 자동 인계합니다')));
  const handoffTask = room.tasks.find(item => item.agent === 'codex' && item.handoffFrom);
  assert.ok(handoffTask && handoffTask.status === 'done');
});

test('activeLimitedAgents expires after resetAt and decisionInstructions warns coordinator while active', () => {
  const now = Date.parse('2026-12-08T01:30:00.000Z');
  const room = {
    limitedAgents: {
      claude: { at: '2026-12-08T01:00:00.000Z', resetAt: '2026-12-08T03:00:00.000Z', reason: '5-hour limit' },
    },
  };
  const active = activeLimitedAgents(room, now);
  assert.equal(active.length, 1);
  assert.equal(active[0].agent, 'claude');

  const prompt = decisionInstructions({
    coordinator: 'codex',
    enabled: ['anti', 'claude', 'codex'],
    mentioned: [],
    hasWorkspace: true,
    workspace: '/tmp/repo',
    plan: null,
    tasks: [],
    limitedAgents: active,
  });
  assert.match(prompt, /주의\(사용 한도 도달\):.*클로/);
  assert.match(prompt, /안티·코덱/);

  const expired = activeLimitedAgents(room, Date.parse('2026-12-08T03:05:00.000Z'));
  assert.equal(expired.length, 0);
  assert.equal(room.limitedAgents.claude, undefined);
});

test('activeRejoinedAgents emits coordinator rejoin prompt and notifyAgentRecovered injects live update', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-rejoin-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-rejoin-repo-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });
  await initRepo(repoDir);
  const store = openStore(dataDir);

  const now = Date.parse('2026-12-08T04:05:00.000Z');
  const rejoinedRoom = {
    rejoinedAgents: {
      claude: { at: '2026-12-08T04:00:00.000Z', previousResetAt: '2026-12-08T04:00:00.000Z', via: 'reset' },
    },
  };
  const activeRejoined = activeRejoinedAgents(rejoinedRoom, now);
  assert.equal(activeRejoined.length, 1);
  const prompt = decisionInstructions({
    coordinator: 'codex',
    enabled: ['anti', 'claude', 'codex'],
    mentioned: [],
    hasWorkspace: true,
    workspace: repoDir,
    plan: null,
    tasks: [],
    rejoinedAgents: activeRejoined,
  });
  assert.match(prompt, /안내\(참여자 복귀\):.*클로.*자동 편입/);

  let notifyPrompt = '';
  let notifiedOnce = false;
  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    async provider(id, opts) {
      if (opts.stage === 'decide') {
        assert.match(opts.prompt, /안내\(참여자 복귀\):.*클로/);
        return JSON.stringify({
          action: 'work', message: '복귀한 클로와 코덱이 함께 작업합니다.',
          tasks: [
            { agent: 'claude', title: '클로 복귀 작업', instruction: '작업 완료', computerUse: false, phase: 'implement' },
            { agent: 'codex', title: '코덱 후속 작업', instruction: '마무리', computerUse: false, phase: 'verify' },
          ],
          consultations: [], questions: [], questionOptions: [], planTaskIds: [], taskId: '', write: false, computerUse: false, preset: '',
        });
      }
      if (opts.stage === 'work' && id === 'claude' && !notifiedOnce) {
        notifiedOnce = true;
        assert.equal(collab.notifyAgentRecovered(room, ['anti']), true);
        await writeFile(join(opts.cwd, 'rejoined.txt'), 'claude\n');
        return JSON.stringify({ message: '클로 완료', status: 'done' });
      }
      if (opts.taskPhase === 'verify' && id === 'codex') {
        notifyPrompt = opts.prompt;
        return verifyOutput(opts.cwd, 'rejoined.txt', 'claude\n');
      }
      if (opts.stage === 'summary') return JSON.stringify({ message: '모두 완료' });
      return 'ok';
    },
  });

  const room = {
    id: 'r-rejoin', name: 'rejoin', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], autoReview: false,
    rejoinedAgents: {
      claude: { at: new Date().toISOString(), previousResetAt: '', via: 'reset' },
    },
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: '남은 작업 이어서 진행해', mode: 'auto', requestedMode: 'auto' });
  await waitUntil(() => !collab.isActive(room.id));

  assert.equal(room.run.status, 'done');
  assert.equal(room.rejoinedAgents?.claude, undefined, '정상 응답한 참여자는 rejoinedAgents 목록에서 정리된다');
  assert.match(notifyPrompt, /\[실시간 팀 상태 알림\][\s\S]*안티의 사용 한도가 해제되어 팀에 자동 편입/);
});

test('advisory autoReview quota failure falls back or skips gracefully without failing a completed run', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-review-quota-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-review-quota-repo-'));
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
      if (opts.stage === 'decide') {
        return JSON.stringify({
          action: 'work', message: '구현 진행',
          tasks: [{ agent: 'codex', title: '파일 수정', instruction: 'app.js 수정', computerUse: false, phase: 'implement' }],
          consultations: [], questions: [], questionOptions: [], planTaskIds: [], taskId: '', write: false, computerUse: false, preset: '',
        });
      }
      if (opts.taskPhase === 'verify') return verifyOutput(opts.cwd, 'app.js', 'export const ok = 1;\n');
      if (opts.stage === 'work' && id === 'codex') {
        await writeFile(join(repoDir, 'app.js'), 'export const ok = 1;\n');
        return JSON.stringify({ message: 'app.js 수정 완료', status: 'done' });
      }
      if (opts.stage === 'review') {
        throw Object.assign(new Error("You've hit your 5-hour limit · resets 4am (Asia/Seoul)"), {
          kind: 'connection',
          quotaLimited: true,
        });
      }
      return 'ok';
    },
  });

  const room = {
    id: 'r-review-quota', name: 'review-quota', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], autoReview: true,
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: 'app.js 추가해줘', mode: 'auto', requestedMode: 'auto' });
  await waitUntil(() => !collab.isActive(room.id));

  assert.equal(room.run.status, 'done', '작업이 모두 완료됐는데 부가 교차 리뷰 한도 때문에 partial 실패가 나지 않는다');
  assert.equal(room.tasks.at(-1).phase, 'verify');
  assert.equal(room.tasks.at(-1).status, 'done');
  assert.ok(room.messages.some(m => m.author === 'system' && m.text.includes('교차 리뷰를 건너뛰었습니다')));
});

test('buildExecutionWaves: splits tasks into waves by dependsOn and guards against cycles', () => {
  const waves = buildExecutionWaves([
    { agent: 'codex', title: '1' },
    { agent: 'anti', title: '2', dependsOn: ['missing'] },
    { agent: 'claude', title: '3', dependsOn: ['codex', 'anti'] },
  ]);
  assert.deepEqual(waves.map(w => w.map(t => t.agent)), [['codex', 'anti'], ['claude']]);

  const cyclic = buildExecutionWaves([
    { agent: 'codex', dependsOn: ['claude'] },
    { agent: 'claude', dependsOn: ['codex'] },
  ]);
  assert.equal(cyclic.flat().length, 2, 'cycle still schedules all items without hanging');
});

test('parallel verify wave + dependsOn: independent verify tasks run concurrently and synthesis waits for both', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-pverify-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-pverify-repo-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });

  await initRepo(repoDir);
  const store = openStore(dataDir);
  const timeline = [];
  let claudePrompt = '';

  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    computerReady: async () => true,
    async provider(id, opts) {
      if (opts.stage === 'propose') return `${id} 의견`;
      if (opts.stage === 'assign') {
        return JSON.stringify({
          message: '독립 검수 2건 병렬 + 취합 1건 후속 진행',
          tasks: [
            { agent: 'codex', title: '수치 방정식 검증', instruction: '방정식 검증', computerUse: false, phase: 'verify', dependsOn: [] },
            { agent: 'anti', title: 'Unity 화면 검수', instruction: '화면 검수', computerUse: true, phase: 'verify', dependsOn: [] },
            { agent: 'claude', title: '최종 출시 판정', instruction: '결과 취합 판정', computerUse: false, phase: 'verify', dependsOn: ['codex', 'anti'] },
          ],
        });
      }
      if (opts.stage === 'work') {
        timeline.push(`${id}:start`);
        if (id === 'codex' || id === 'anti') {
          await new Promise(r => setTimeout(r, 80));
          timeline.push(`${id}:end`);
          const evidence = id === 'codex' ? '방정식 계산값과 기대값 일치' : 'Unity 화면에서 계산값 표시 확인';
          return JSON.stringify(passedResult(id, evidence, `${id} 검수 완료`));
        }
        claudePrompt = opts.prompt;
        timeline.push(`${id}:end`);
        return JSON.stringify(passedResult('release', '수치와 화면 검수 결과 모두 일치', '최종 출시 판정 완료'));
      }
      if (opts.stage === 'summary') return JSON.stringify({ message: '검수 종료' });
      return 'ok';
    },
  });

  const room = {
    id: 'r-pverify', name: 'pverify', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], parallelWorktrees: false, computerUse: true, autoReview: false,
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: '게임 수치/화면/출시 검수해줘', mode: 'work', computerUse: true });
  await waitUntil(() => !collab.isActive(room.id));

  assert.equal(room.run.status, 'done');
  const codexStart = timeline.indexOf('codex:start');
  const codexEnd = timeline.indexOf('codex:end');
  const antiStart = timeline.indexOf('anti:start');
  const antiEnd = timeline.indexOf('anti:end');
  const claudeStart = timeline.indexOf('claude:start');
  // codex(비-GUI)와 anti(GUI)는 동시에 시작해야 한다
  assert.ok(codexStart < antiEnd && antiStart < codexEnd, `expected concurrent start/overlap: ${timeline.join(', ')}`);
  // claude는 codex와 anti가 모두 끝난 뒤에 시작한다
  assert.ok(claudeStart > codexEnd && claudeStart > antiEnd, `expected synthesis after both: ${timeline.join(', ')}`);
  assert.match(claudePrompt, /codex 검수 완료/);
  assert.match(claudePrompt, /anti 검수 완료/);
  assert.equal(room.tasks.find(x => x.agent === 'codex').computerUse, undefined);
  assert.equal(room.tasks.find(x => x.agent === 'anti').computerUse, true);
  assert.equal(room.tasks.find(x => x.agent === 'claude').computerUse, undefined);
});

test('computerUse mutex in parallel verify wave serializes GUI tasks while non-GUI task runs concurrently', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-cu-mutex-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-cu-mutex-repo-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });

  await initRepo(repoDir);
  const store = openStore(dataDir);
  let activeGui = 0;
  let maxConcurrentGui = 0;
  const guiWindows = [];
  let claudeWindow = null;

  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    computerReady: async () => true,
    async provider(id, opts) {
      if (opts.stage === 'propose') return `${id} 의견`;
      if (opts.stage === 'assign') {
        return JSON.stringify({
          message: 'GUI 2개 + 비-GUI 1개',
          tasks: [
            { agent: 'anti', title: 'GUI 1', instruction: '화면 1 확인', computerUse: true, phase: 'verify', dependsOn: [] },
            { agent: 'codex', title: 'GUI 2', instruction: '화면 2 확인', computerUse: true, phase: 'verify', dependsOn: [] },
            { agent: 'claude', title: '비-GUI 검증', instruction: '로그 분석', computerUse: false, phase: 'verify', dependsOn: [] },
          ],
        });
      }
      if (opts.stage === 'work') {
        const start = Date.now();
        if (opts.computerUse) {
          activeGui += 1;
          maxConcurrentGui = Math.max(maxConcurrentGui, activeGui);
          await new Promise(r => setTimeout(r, 80));
          activeGui -= 1;
          guiWindows.push({ id, start, end: Date.now() });
        } else {
          await new Promise(r => setTimeout(r, 80));
          claudeWindow = { start, end: Date.now() };
        }
        const evidence = opts.computerUse ? `${id} 화면의 기대값 일치` : '로그에서 정상 종료 확인';
        return JSON.stringify(passedResult(id, evidence, `${id} 완료`));
      }
      if (opts.stage === 'summary') return JSON.stringify({ message: '요약 완료' });
      return 'ok';
    },
  });

  const room = {
    id: 'r-cu-mutex', name: 'cu-mutex', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'], parallelWorktrees: false, computerUse: true, autoReview: false,
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: '동시 검증 테스트', mode: 'work', computerUse: true });
  await waitUntil(() => !collab.isActive(room.id));

  assert.equal(room.run.status, 'done');
  assert.equal(maxConcurrentGui, 1, 'computerUse 과제끼리는 뮤텍스로 동시에 1개만 실행된다');
  assert.ok(claudeWindow && guiWindows.length === 2);
  const overlapped = guiWindows.some(w => claudeWindow.start < w.end && w.start < claudeWindow.end);
  assert.equal(overlapped, true, '비-computerUse 과제는 GUI 과제와 동시에 실행된다');
});

