import assert from 'node:assert/strict';
import { execFile, spawn } from 'node:child_process';
import { once } from 'node:events';
import { readdirSync, readFileSync } from 'node:fs';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { promisify } from 'node:util';
import { failedReport, passedReport } from './fixtures/verification.js';
import { createCollaboration } from '../lib/collaboration.js';
import { executeHealCiRun } from '../lib/collab-autopilot.js';
import { saveProjectRule } from '../lib/project-memory.js';
import { composerCommands } from '../public/composer-extras.js';
import { builtInAutopilotCommands, fetchLatestFailedCiLog, matchAutopilotSlash, parseShipReviewVerdict } from '../lib/ship-pipeline.js';
import { prerequisiteState } from '../lib/project-coordination.js';
import { openStore } from '../lib/store.js';

const exec = promisify(execFile);

const until = (check, limit = 4000) => new Promise((resolve, reject) => {
  const started = Date.now();
  const poll = () => {
    if (check()) return resolve();
    if (Date.now() - started > limit) return reject(new Error('timed out waiting for state'));
    setTimeout(poll, 10);
  };
  poll();
});

async function makeGitSandbox(t) {
  const root = await mkdtemp(join(tmpdir(), 'quorum-phase2-'));
  const dataDir = join(root, 'data');
  const workspace = join(root, 'workspace');
  const emptyWorkspace = join(root, 'empty');
  await mkdir(dataDir, { recursive: true });
  await mkdir(workspace, { recursive: true });
  await mkdir(emptyWorkspace, { recursive: true });
  await exec('git', ['init', '-b', 'feat/ship'], { cwd: workspace });
  await exec('git', ['config', 'user.email', 'test@example.com'], { cwd: workspace });
  await exec('git', ['config', 'user.name', 'Test'], { cwd: workspace });
  await writeFile(join(workspace, 'app.js'), 'export const v = 1;\n');
  await exec('git', ['add', 'app.js'], { cwd: workspace });
  await exec('git', ['commit', '-m', 'init'], { cwd: workspace });

  const store = openStore(dataDir);
  const room = {
    id: 'room-ship',
    name: 'Ship Room',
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

test('matchAutopilotSlash and parseShipReviewVerdict handle /ship, /heal-ci, PASS and FIX', () => {
  assert.deepEqual(matchAutopilotSlash('/ship 로그인 버그 수정'), { mode: 'ship', text: '로그인 버그 수정' });
  assert.equal(matchAutopilotSlash('/heal-ci').mode, 'heal-ci');
  assert.doesNotMatch(matchAutopilotSlash('/heal-ci').text, /푸시|push/iu);
  assert.deepEqual(matchAutopilotSlash('/heal-ci --push CI 수리'), { mode: 'heal-ci', text: 'CI 수리', pushRequested: true });
  for (const text of ['푸시해도 된다는 승인은 아직 없어', 'push 해줘', '--push-more', '고쳐 --push', '"--push"']) {
    assert.equal(matchAutopilotSlash('/heal-ci ' + text).pushRequested, undefined);
  }
  assert.equal(matchAutopilotSlash('/heal-ci\n--push').pushRequested, undefined);
  assert.equal(matchAutopilotSlash('그냥 대화'), null);

  const fix = parseShipReviewVerdict(failedReport('checks', '- 널 체크 누락\n- 테스트 미작성', 'SHIP_VERDICT'));
  assert.equal(fix.verdict, 'FIX');
  assert.equal(fix.blockers.length, 2);
  assert.doesNotMatch(fix.cleanText, /SHIP_VERDICT/);

  for (const raw of ['', '{}', '문제 없습니다.\nSHIP_VERDICT PASS', 'SHIP_VERDICT PASS\nSHIP_VERDICT FIX']) {
    assert.equal(parseShipReviewVerdict(raw).verdict, 'unverified');
  }
  const pass = parseShipReviewVerdict(passedReport('review', '변경 대상 확인', 'SHIP_VERDICT'));
  assert.equal(pass.verdict, 'PASS');
});

test('heal-ci checks the current SHA and latest attempt of every workflow before granting a push', async () => {
  const head = 'a'.repeat(40);
  const branch = 'feat/fix';
  const origin = 'git@github.com:owner/project.git';
  const pass = { workflowDatabaseId: 1, number: 4, attempt: 1, event: 'push', workflowName: 'Lint',
    databaseId: 90, status: 'completed', conclusion: 'success', headSha: head, headBranch: branch };
  const fail = { ...pass, workflowDatabaseId: 2, workflowName: 'Tests', databaseId: 91, conclusion: 'failure' };
  const pending = { ...fail, status: 'queued', conclusion: '', attempt: 2 };
  const step = { number: 1, status: 'completed', conclusion: 'failure' };
  const job = { databaseId: 92, status: 'completed', conclusion: 'failure', steps: [step] };
  const details = { ...fail, jobs: [job] };
  async function check(runs, { pushRequested = false, pushOrigin = origin, moved = false, log = 'Tests failed', view = details } = {}) {
    let headReads = 0;
    return fetchLatestFailedCiLog('/example/project', { pushRequested, async execFileImpl(cmd, args) {
      if (cmd === 'git') {
        if (args[0] === 'symbolic-ref') return { stdout: branch };
        if (args[0] === 'rev-parse') return { stdout: ++headReads > 1 && moved ? 'c'.repeat(40) : head };
        return { stdout: args.includes('--push') ? pushOrigin : origin };
      }
      assert.equal(cmd, 'gh');
      assert.deepEqual(args.slice(-2), ['--repo', 'owner/project']);
      if (args[1] === 'list') {
        assert.equal(args[args.indexOf('--commit') + 1], head);
        return { stdout: JSON.stringify(runs) };
      }
      assert.deepEqual(args.slice(0, 5), ['run', 'view', '91', '--attempt', '1']);
      if (args[5] === '--json') {
        assert.equal(args[6], 'databaseId,attempt,headSha,headBranch,status,conclusion,jobs');
        return { stdout: JSON.stringify(view) };
      }
      assert.equal(args[5], '--log-failed');
      return { stdout: log };
    } });
  }
  const failed = await check([pass, fail]);
  assert.equal(failed.status, 'failed');
  assert.equal(failed.run.databaseId, 91);
  assert.deepEqual(failed.run.failedJobs, [{ id: 92, steps: [1] }]);
  assert.match(failed.logSnippet, /Tests failed/);
  assert.equal(failed.canPush, false);
  assert.equal((await check([pass, fail], { pushRequested: true })).canPush, true);
  assert.equal((await check([pass, fail], { pushRequested: true, pushOrigin: 'git@github.com:other/project.git' })).canPush, false);
  assert.equal((await check([pass, fail], { pushRequested: true, moved: true })).ok, false);
  for (const log of ['', '검사가 중단되었습니다', 'No errors']) {
    assert.equal((await check([pass, fail], { pushRequested: true, log })).canPush, true);
  }
  for (const view of [
    null, { ...details, databaseId: 92 }, { ...details, attempt: 2 }, { ...details, headSha: 'b'.repeat(40) },
    { ...details, headBranch: 'other' }, { ...details, status: 'queued' }, { ...details, conclusion: 'success' },
    { ...details, jobs: [] }, { ...details, jobs: [job, job] }, { ...details, jobs: [{ ...job, steps: [] }] },
    { ...details, jobs: [{ ...job, conclusion: 'action_required' }] },
    { ...details, jobs: [{ ...job, steps: [{ ...step, status: 'in_progress' }] }] },
    { ...details, jobs: [{ ...job, steps: [{ ...step, conclusion: 'skipped' }] }] },
  ]) {
    const result = await check([fail], { view, pushRequested: true });
    assert.equal(result.status, 'incomplete');
    assert.equal(result.canPush, false);
    assert.equal(result.run, undefined);
  }
  for (const conclusion of ['startup_failure', 'action_required', 'timed_out']) {
    const result = await check([{ ...fail, conclusion }], { pushRequested: true });
    assert.equal(result.status, 'incomplete');
    assert.equal(result.canPush, false);
    const mixed = await check([fail, { ...pass, conclusion }], { pushRequested: true });
    assert.equal(mixed.status, 'failed');
    assert.equal(mixed.canPush, false);
  }
  assert.equal((await check([pass, pending, fail])).status, 'pending');
  assert.equal((await check([pass, fail, { ...fail, attempt: 2, conclusion: 'success' }])).status, 'observed');
  assert.equal((await check([pass, { ...fail, event: 'pull_request', workflowDatabaseId: 1 }])).status, 'failed');
  assert.equal((await check([{ ...fail, headSha: 'b'.repeat(40) }])).status, 'none');
  assert.equal((await check([pass, { ...fail, conclusion: 'cancelled' }])).status, 'incomplete');
  assert.equal((await check(new Array(1000).fill(pass))).status, 'incomplete');
});

test('heal-ci never substitutes a default account for a missing or changed selection', async () => {
  for (const scenario of ['missing', 'lookupFailed', 'changed']) {
    const room = { fullAccess: true, ghAccount: 'selected', messages: [] };
    const runState = {};
    let lookups = 0;
    const result = await executeHealCiRun({
      room, runState, pushRequested: true, beginWriting() {}, refresh() {}, commit() {},
      note: (author, text, flags) => ({ author, text, ...flags }),
      async resolveGhToken() {
        if (scenario === 'lookupFailed') throw Error('auth unavailable');
        return scenario === 'missing' ? '' : 'mock-token';
      },
      async ciFetcher() {
        lookups++;
        room.ghAccount = 'another';
        return { ok: true, status: 'passing' };
      },
    });
    assert.deepEqual(result, [false]);
    assert.equal(runState.ciStatus, 'error');
    assert.equal(lookups, scenario === 'changed' ? 1 : 0);
    assert.equal(room.messages[0].error, true);
  }
});

test('CI 조회와 검증되지 않은 수리는 후속 세션의 선행 결과로 인정하지 않는다', () => {
  const run = { id: 'check', status: 'done', mode: 'heal-ci' };
  const source = { id: 'source', run, workspace: '/project' };
  const target = { id: 'target', workspace: '/project', prerequisites: ['source'], protectOutputs: true };
  const data = { rooms: [source, target] };
  for (const status of ['observed', 'passing', 'pending', 'none', 'failed']) {
    run.ciStatus = status;
    assert.match(prerequisiteState(data, target).blocked, /CI 수리 결과 검증 필요/);
  }
});

test('mode=ship runs implement -> cross-review (FIX) -> auto-fix and saves ship artifact', async t => {
  const { store, room, workspace, emptyWorkspace } = await makeGitSandbox(t);
  const stages = [];
  const app = createCollaboration({
    store,
    emptyWorkspace,
    publish() {},
    async provider(agent, options) {
      stages.push({ agent, stage: options.stage, prompt: options.prompt });
      if (options.stage === 'work' && stages.filter(s => s.stage === 'work').length === 1) {
        await writeFile(join(workspace, 'app.js'), 'export const v = 2;\n');
        return '1단계 구현 완료\nHABLYU_RESULT done';
      }
      if (options.stage === 'review') {
        assert.notEqual(agent, 'codex');
        return stages.filter(s => s.stage === 'review').length === 1
          ? failedReport('exception', '예외 처리가 필요합니다.', 'SHIP_VERDICT')
          : passedReport('review', '예외 처리 재확인', 'SHIP_VERDICT');
      }
      return '리뷰 지적 수정 완료\nHABLYU_RESULT done';
    },
  });

  app.start(room, { text: 'v2 업데이트', mode: 'ship' });
  await until(() => room.run?.status === 'done');
  assert.equal(room.run.stage, 'Ship 오토파일럿 완료');
  assert.deepEqual(stages.map(s => s.stage), ['work', 'review', 'work', 'review']);
  const shipArtifact = room.artifacts.find(a => a.kind === 'ship');
  assert.ok(shipArtifact);
  assert.match(shipArtifact.content, /FIX/);
  assert.match(shipArtifact.content, /app\.js/);
});

test('heal-ci verifies the selected account again before dispatching a push-capable writer', async t => {
  const { store, room, emptyWorkspace } = await makeGitSandbox(t);
  room.fullAccess = true;
  room.ghAccount = 'selected';
  let lookups = 0;
  let dispatched = false;
  const app = createCollaboration({
    store, emptyWorkspace, publish() {},
    async resolveGhToken() { return ++lookups === 1 ? 'fixture-token' : ''; },
    async ciFetcher() {
      return { ok: true, status: 'failed', canPush: true, branch: 'feat/ship', repo: 'org/project', head: 'a'.repeat(40),
        run: { databaseId: 99, workflowName: 'CI', failedJobs: [{ id: 100, steps: [1] }] } };
    },
    async provider() { dispatched = true; return 'done\nHABLYU_RESULT done'; },
  });
  app.start(room, matchAutopilotSlash('/heal-ci --push'));
  await until(() => room.run?.status === 'error');
  assert.equal(lookups, 2);
  assert.equal(dispatched, false);
  assert.equal(room.run.ciCanPush, false);
  assert.doesNotMatch(JSON.stringify(room), /fixture-token/);
});

test('mode=heal-ci handles passing and failed CI runs with mocked ciFetcher', async t => {
  const { store, room, emptyWorkspace } = await makeGitSandbox(t);
  let mode = 'passing';
  room.fullAccess = true;
  const prompts = [];
  const grants = [];
  const app = createCollaboration({
    store,
    emptyWorkspace,
    publish() {},
    ciFetcher: async (_workspace, { pushRequested }) => (
      mode === 'passing'
        ? { ok: true, status: 'passing', branch: 'feat/ship', run: { workflowName: 'CI' } }
        : { ok: true, status: mode, branch: 'feat/ship', repo: 'org/repo', head: 'a'.repeat(40), canPush: pushRequested,
            run: { databaseId: 99, workflowName: 'CI', url: 'https://github.com/org/repo/actions/runs/99' }, logSnippet: 'ERR cross-spawn 7.1.0 vulnerable' }
    ),
    async provider(_agent, options) {
      prompts.push(options.prompt);
      grants.push(options.fullAccess);
      if (options.fullAccess) app.steer(room, '검증 결과도 다시 확인해 줘');
      return '의존성 패치 후 CI 수리 완료\nHABLYU_RESULT done';
    },
  });

  app.start(room, { text: 'CI 확인', mode: 'heal-ci' });
  await until(() => room.run?.status === 'done');
  assert.equal(prompts.length, 0);
  assert.ok(room.messages.some(m => m.text.includes('이미 통과 상태')));
  for (mode of ['none', 'pending', 'incomplete']) {
    app.start(room, { text: 'CI 확인', mode: 'heal-ci' });
    await until(() => room.run?.status === 'error');
    assert.equal(prompts.length, 0);
  }

  mode = 'failed';
  app.start(room, { text: 'CI 고쳐줘', mode: 'heal-ci' });
  await until(() => room.run?.status === 'done');
  assert.equal(prompts.length, 1);
  assert.match(prompts[0], /ERR cross-spawn 7\.1\.0 vulnerable/);
  assert.match(prompts[0], /커밋·푸시·배포·외부 전송은 금지/);
  assert.equal(room.run.stage, 'CI 자동 수리 완료');
  assert.ok(room.artifacts.some(a => a.kind === 'ci-heal'));
  app.start(room, matchAutopilotSlash('/heal-ci --push'));
  await until(() => room.run?.status === 'done');
  assert.match(prompts[1], /해당 브랜치로의 일반 푸시를 허용/);
  room.fullAccess = false;
  app.start(room, matchAutopilotSlash('/heal-ci --push'));
  await until(() => room.run?.status === 'done');
  assert.match(prompts[2], /커밋·푸시·배포·외부 전송은 금지/);
  assert.match(prompts[3], /커밋·푸시·배포·외부 전송은 금지/);
  assert.deepEqual(grants, [false, true, false, false]);
});

test('saveProjectRule writes deduplicated rules, rejects secrets, and works over HTTP /rules', async t => {
  const { workspace, dataDir } = await makeGitSandbox(t);
  const first = await saveProjectRule(workspace, '4001번 포트는 절대 건드리지 말 것');
  assert.equal(first.duplicate, false);
  assert.equal(first.path, '.quorum/rules.md');

  const dup = await saveProjectRule(workspace, '4001번 포트는 절대 건드리지 말 것');
  assert.equal(dup.duplicate, true);
  const rulesText = await readFile(join(workspace, '.quorum/rules.md'), 'utf8');
  assert.equal(rulesText.match(/4001번 포트/g).length, 1);

  await assert.rejects(() => saveProjectRule(workspace, '토큰 ghp_1234567890abcdef1234567890 사용'), err => err.status === 400);

  const child = spawn(process.execPath, ['server.js'], {
    env: { ...process.env, PORT: '0', QUORUM_DATA_DIR: dataDir, QUORUM_NO_OS_NOTIFY: '1' },
  });
  const exit = once(child, 'exit');
  t.after(async () => {
    child.kill('SIGTERM');
    await exit;
  });
  const [output] = await once(child.stdout, 'data');
  const base = output.toString().match(/http:\/\/127\.0\.0\.1:\d+/u)[0];

  const voiceJs = await fetch(`${base}/voice-ui.js`);
  assert.equal(voiceJs.status, 200);
  assert.match(voiceJs.headers.get('content-type'), /javascript/);

  const res = await fetch(`${base}/api/rooms/room-ship/rules`, {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ rule: 'pnpm 8.15 버전만 사용할 것' }),
  });
  assert.equal(res.status, 200);
  const body = await res.json();
  assert.equal(body.saved, true);
  const updatedRules = await readFile(join(workspace, '.quorum/rules.md'), 'utf8');
  assert.match(updatedRules, /pnpm 8\.15/);
});

test('Phase 2 UI assets preserve strict CSP (zero inline styles/handlers or .style.*)', () => {
  const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
  for (const id of ['voice-input-btn', 'voice-live-bar', 'image-compare-canvas', 'image-compare-slider', 'image-pin-toggle']) {
    assert.ok(html.includes(`id="${id}"`), `index.html missing #${id}`);
  }
  const commands = composerCommands({ workspace: '/project' }, builtInAutopilotCommands);
  for (const name of ['ship', 'heal-ci']) assert.ok(commands.some(c => c.name === name));
  assert.doesNotMatch(html, /\sstyle=|\sonclick=/i);

  const publicDir = new URL('../public/', import.meta.url);
  for (const file of readdirSync(publicDir).filter(f => f.endsWith('.js'))) {
    const content = readFileSync(new URL(file, publicDir), 'utf8');
    assert.doesNotMatch(content, /\.style\./, `${file} must not mutate DOM .style.* under strict CSP`);
  }
});
