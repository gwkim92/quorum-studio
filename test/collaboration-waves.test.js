import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { existsSync } from 'node:fs';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { promisify } from 'node:util';
import {
  createCollaboration, decisionInstructions, recentSoloStreak,
} from '../lib/collaboration.js';
import { snapshotProject } from '../lib/project-changes.js';
import { openStore } from '../lib/store.js';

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
          return JSON.stringify({ message: 'a.js·b.js 통합 확인 완료', status: 'done' });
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
      if (opts.stage === 'work' || opts.stage === 'direct') {
        const filename = runPhase === 1 ? 'app.js' : 'patch.js';
        await writeFile(join(opts.cwd, filename), `export const v = ${runPhase};\n`);
        await git(opts.cwd, 'add', filename);
        await git(opts.cwd, 'commit', '-m', `commit ${runPhase}`);
        return JSON.stringify({ message: `${filename} 커밋 완료`, status: 'done' });
      }
      if (opts.stage === 'review') {
        reviews.push({ id, prompt: opts.prompt });
        return `${id} 교차 리뷰 완료`;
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
  assert.equal(reviews.length, 1, '직접 커밋한 work도 autoReview가 돈다');
  assert.match(reviews[0].prompt, /app\.js/);
  assert.match(reviews[0].prompt, /Diff 발췌:/);

  runPhase = 2;
  collab.start(room, { text: '방금 작업에 patch.js도 이어서 추가해', mode: 'auto', requestedMode: 'auto' });
  await waitUntil(() => !collab.isActive(room.id));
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
