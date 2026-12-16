import { saveProjectBrief, projectBoard } from '../lib/project-board.js';
import test from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { setTimeout as wait } from 'node:timers/promises';
import { createCollaboration } from '../lib/collaboration.js';
import { createHangWatchdog } from '../lib/hang-watchdog.js';
import { createClaudeWireHandler, createAntiWireHandler, createCodexWireHandler } from '../lib/provider-wire.js';
import { projectHandoffPrompt, recordWorkflowHandoff } from '../lib/project-memory.js';
import { removeTaskWorktree } from '../lib/git-checkpoints.js';
import { parallelWave } from '../lib/workflow-execution.js';
import { openStore, workflow } from '../scripts/workflow-test-env.mjs';
import { failedReport, passedReport, passedVerification } from './fixtures/verification.js';

const step = (id, agent = 'codex', dependsOn = [], phase = 'implement') =>
  ({ stepId: id, title: id, instruction: id, agent, dependsOn, phase });
const done = '근거 확인\nHABLYU_RESULT done';

async function setup(t, work, settings = {}, extra = {}) {
  const base = await mkdtemp(join(tmpdir(), 'quorum-flow-'));
  const workspace = await mkdtemp(join(tmpdir(), 'quorum-repo-'));
  const store = openStore(base);
  const room = {
    id: 'r', name: '테스트', workspace, sessions: {}, tasks: [], messages: [], run: null,
    coordinator: 'codex', enabledAgents: ['codex', 'claude'], autoSessionMemory: false, ...settings,
  };
  store.data.rooms.push(room);
  const calls = [];
  const app = createCollaboration({
    store, workflow, emptyWorkspace: base, publish() {}, ...extra,
    async provider(id, opts) {
      if (opts.stage === 'summary') return '{"message":"정리 완료"}';
      if (opts.stage !== 'work') return '확인했습니다.';
      calls.push({ id, ...opts });
      return await work?.(id, opts, calls.length) ?? done;
    },
  });
  const git = (...args) => execFileSync('git', args, { cwd: workspace, encoding: 'utf8' }).trim();
  t.after(async () => {
    await app.stopAll();
    for (const task of room.tasks) if (task.worktree) await removeTaskWorktree(workspace, task.worktree);
    for (const dir of [base, workspace]) await rm(dir, { force: true, recursive: true });
  });
  async function settle() {
    for (let n = 0; app.isActive(room.id) && n < 1200; n++) await wait(10);
    assert.equal(app.isActive(room.id), false);
  }
  return { room, app, calls, git, workspace, base, store, settle, async run(selection, options = {}) {
    app.start(room, { mode: 'work', text: '기능 구현 후 검증해 줘', selection, ...options });
    await settle();
  } };
}

test('3사 계획 스트림은 상위 세션과 실제 도구 결과를 기준으로 체크리스트를 갱신한다', () => {
  const updates = [];
  const onPlan = plan => updates.push(plan);
  const codex = createCodexWireHandler({ onPlan });
  codex.setThreadId('main');
  codex.notify('turn/plan/updated', { threadId: 'other', plan: [] });
  codex.notify('turn/plan/updated', { threadId: 'main', plan: [{ step: '코드', status: 'inProgress' }] });
  const anti = createAntiWireHandler({ onPlan });
  anti.setReceiving(true);
  anti.notify('session/update', { update: { sessionUpdate: 'plan', entries: [{ content: '확인', status: 'completed' }, null] } });
  const claude = createClaudeWireHandler({ onPlan });
  function tool(id, name, input, content = 'OK', is_error = false) {
    claude.onLine({ type: 'assistant', message: { content: [{ type: 'tool_use', name, input, id }] } });
    claude.onLine({ type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: id, content, is_error }] } });
  }
  tool('a', 'TaskCreate', { subject: '테스트' }, 'Task #8 created successfully');
  tool('b', 'TaskUpdate', { taskId: '8', status: 'completed' }, 'failed', true);
  tool('c', 'TaskUpdate', { taskId: '8', status: 'in_progress' });
  tool('d', 'TodoWrite', { todos: [{ content: '수정', status: 'completed' }] });
  assert.deepEqual(updates.flat().map(t => [t.title, t.status]), [
    ['코드', 'running'], ['확인', 'done'], ['테스트', 'pending'], ['테스트', 'running'], ['수정', 'done'],
  ]);
});

test('첫 응답 정체는 같은 단계 한 번만 재연결하며 내부 계획의 완료는 작업 성공으로 간주하지 않는다', async t => {
  let now = 0;
  const hangWatchdog = createHangWatchdog({ now: () => now, checkIntervalMs: 0, stallAfterMs: 100 });
  const ctx = await setup(t, (id, opts, index) => {
    if (index === 1) {
      opts.onSession('session-A');
      now += 110;
      hangWatchdog.sweep();
      opts.signal.throwIfAborted();
    }
    opts.onPlan([{ title: '내부 검토', status: 'done' }]);
    return '권한 필요\nHABLYU_RESULT blocked external';
  }, {}, { hangWatchdog });
  await ctx.run([step('a'), step('b', 'codex', ['a'])], { requestedMode: 'auto', text: '배포해' });
  assert.equal(ctx.calls.length, 2);
  assert.equal(ctx.calls[1].session, 'session-A');
  assert.equal(ctx.room.tasks[0].recoveries, 1);
  assert.equal(ctx.room.tasks[0].agentPlan[0].status, 'done');
  assert.deepEqual(ctx.room.tasks.map(t => t.status), ['blocked', 'blocked', 'blocked']);
  assert.equal(hangWatchdog.stats().activeTurns, 0);
});

test('반복 무응답도 무한 재시도하지 않으며 실행 중 명령과 사용자 중단은 재생하지 않는다', async t => {
  let now = 0;
  const hangWatchdog = createHangWatchdog({ now: () => now, checkIntervalMs: 0, stallAfterMs: 10 });
  const ctx = await setup(t, (id, opts, index) => {
    if (index === 3) opts.onActivity('executing');
    if (index === 4) ctx.app.stop(ctx.room);
    now += 20;
    hangWatchdog.sweep();
    opts.signal.throwIfAborted();
  }, {}, { hangWatchdog });
  await ctx.run([step('a'), step('b'), step('c')], { requestedMode: 'auto' });
  assert.equal(ctx.calls.length, 4);
  assert.equal(ctx.room.tasks[0].status, 'error');
  assert.equal(ctx.room.tasks[1].status, 'done');
  assert.equal(ctx.room.run.status, 'stopped');
});

test('검증 FIX는 해당 선행 구현만 한 번 수정하고 재검증이 통과한 뒤 다음 단계를 연다', async t => {
  const ctx = await setup(t, (id, opts, index) => {
    if (index === 2) return failedReport('check', '계산 오류') + '\nHABLYU_RESULT done';
    if (index === 4) return passedVerification('calculation', '테스트 5개 통과');
  });
  await ctx.run([step('a'), step('b', 'claude', ['a'], 'verify'), step('c', 'codex', ['b'])]);
  assert.deepEqual(ctx.calls.map(c => c.id), ['codex', 'claude', 'codex', 'claude', 'codex']);
  assert.match(ctx.calls[2].prompt, /계산 오류/);
  assert.equal(ctx.room.run.status, 'done');
});

test('검증이 다시 실패하면 수정 반복 없이 후속 단계를 보류한다', async t => {
  const ctx = await setup(t, id => id === 'claude' ? failedReport('check', '잘못된 경로') + '\nHABLYU_RESULT blocked tool' : done);
  await ctx.run([step('a'), step('b', 'claude', ['a'], 'verify'), step('c', 'codex', ['b'])]);
  assert.equal(ctx.calls.length, 4);
  assert.deepEqual(ctx.room.tasks.map(t => t.status), ['done', 'blocked', 'blocked']);
});

test('검증 명령 실패가 완료로 표시되지 않고 재개하면 완료한 구현을 건너뛴다', async t => {
  let ok = false;
  let checks = 0;
  const ctx = await setup(t, null, { verifyCommand: 'npm test', enabledAgents: ['codex'] }, {
    verifyRunner: async () => { checks++; return { ok, exitCode: ok ? 0 : 1, output: '테스트 결과' }; },
  });
  await ctx.run([step('구현')]);
  const gate = ctx.room.tasks.at(-1);
  assert.equal(checks, 3);
  assert.equal(gate.commandGate, true);
  assert.equal(gate.status, 'blocked');
  assert.equal(ctx.room.run.status, 'partial');
  const writes = ctx.calls.length;
  ok = true;
  ctx.app.retryTask(ctx.room, gate.id);
  await ctx.settle();
  assert.equal(ctx.calls.length, writes);
  assert.equal(checks, 4);
  assert.equal(ctx.room.tasks.length, 2);
  assert.equal(ctx.room.run.status, 'done');
});

test('같은 담당자·선행 미완료·검증 단계는 병렬 실행하지 않는다', () => {
  const tasks = [step('a'), step('b'), step('c', 'claude', ['a']), step('v', 'claude', [], 'verify')];
  for (const t of tasks) t.status = 'queued';
  assert.deepEqual(parallelWave(tasks, tasks, ['claude', 'codex']), []);
});

for (const conflict of [false, true]) test('실제 Git 격리 병렬 실행 · ' + (conflict ? '충돌 시 원본과 사본 보존' : '통합 후 검증'), async t => {
  let active = 0;
  let simultaneous = 0;
  const ctx = await setup(t, async (agent, opts) => {
    if (opts.cwd === ctx.workspace) return passedVerification('merge', '통합 파일 2개 확인');
    active++;
    simultaneous = Math.max(active, simultaneous);
    await wait(50);
    await writeFile(join(opts.cwd, conflict ? 'shared' : agent), agent);
    active--;
  }, { parallelWorktrees: true });
  ctx.git('init', '-q');
  await writeFile(join(ctx.workspace, 'shared'), 'original');
  ctx.git('add', 'shared');
  ctx.git('-c', 'user.name=Tester', '-c', 'user.email=test@example.org', 'commit', '-qm', 'base');
  await ctx.run([step('a'), step('b', 'claude'), step('v', 'codex', ['a', 'b'], 'verify')]);
  assert.equal(simultaneous, 2);
  assert.notEqual(ctx.calls[0].cwd, ctx.calls[1].cwd);
  assert.equal(ctx.git('rev-list', '--count', 'HEAD'), '1');
  if (conflict) {
    assert.equal(ctx.calls.length, 2);
    assert.equal(ctx.room.tasks[1].blockedReason, 'conflict');
    assert.equal(await readFile(join(ctx.workspace, 'shared'), 'utf8'), 'codex');
    assert.equal(await readFile(join(ctx.room.tasks[1].worktree, 'shared'), 'utf8'), 'claude');
    assert.throws(() => ctx.app.retryTask(ctx.room, ctx.room.tasks[2].id), /작업 사본/);
  } else {
    assert.equal(ctx.calls[2].cwd, ctx.workspace);
    for (const id of ['codex', 'claude']) assert.equal(await readFile(join(ctx.workspace, id), 'utf8'), id);
    assert.equal(ctx.room.run.status, 'done');
    assert.equal(ctx.git('worktree', 'list').split('\n').length, 1);
  }
});

test('프로젝트 인수인계는 같은 경로에서만 복원되고 비밀 값과 비활성화한 방을 제외한다', async t => {
  const ctx = await setup(t, null, { autoSessionMemory: true });
  await ctx.run([step('저장소 확인'), step('token=abc123')]);
  const old = openStore(ctx.base).data.rooms.find(r => r.id === 'r');
  const room = { id: 'next', workspace: ctx.workspace };
  const prompt = () => projectHandoffPrompt([old], room);
  assert.match(prompt(), /저장소 확인/);
  assert.doesNotMatch(prompt(), /abc123/);
  recordWorkflowHandoff(old, old.run, new Date().toISOString());
  assert.equal(old.handoffs.length, 1);
  room.workspace += '/another';
  assert.equal(prompt(), '');
  room.workspace = ctx.workspace;
  room.autoSessionMemory = false;
  assert.equal(prompt(), '');
  room.autoSessionMemory = true;
  old.autoSessionMemory = false;
  assert.equal(prompt(), '');
});

test('작업 폴더 전용이 아니면 첫 응답이 늦어도 자동 재연결하지 않는다', async t => {
  let now = 0;
  const hangWatchdog = createHangWatchdog({ now: () => now, checkIntervalMs: 0, stallAfterMs: 10 });
  const ctx = await setup(t, (id, opts) => {
    assert.equal(opts.workspaceOnly, false);
    now += 15;
    hangWatchdog.sweep();
    opts.signal.throwIfAborted();
  }, { fullAccess: true }, { hangWatchdog });
  await ctx.run([step('a')]);
  assert.equal(ctx.calls.length, 1);
  assert.equal(ctx.room.tasks[0].recoveries, undefined);
});

test('첫 응답 일부 또는 도구 실행 신호를 받은 뒤 모델 대기 상태로 바뀌어도 다시 실행하지 않는다', async t => {
  let now = 0;
  const hangWatchdog = createHangWatchdog({ now: () => now, checkIntervalMs: 0, stallAfterMs: 10 });
  const ctx = await setup(t, (id, opts, index) => {
    if (index === 1) opts.onText('구현 중');
    else if (index === 2) opts.onActivity('executing');
    else if (index === 3) opts.onCommandResult({ ok: true, exitCode: 0 }, 'shell');
    else return passedVerification('check', '작업 확인');
    opts.onActivity('waiting');
    now += 15;
    hangWatchdog.sweep();
    opts.signal.throwIfAborted();
  }, {}, { hangWatchdog });
  await ctx.run([step('a'), step('b'), step('c')], { requestedMode: 'auto' });
  assert.equal(ctx.calls.length, 4);
  assert.equal(ctx.room.run.status, 'done');
});

test('검증에서 외부 조건을 보고하면 수정 턴을 실행하지 않는다', async t => {
  const ctx = await setup(t, id => id === 'claude' ? failedReport('check', '계정 필요') + '\nHABLYU_RESULT blocked external' : done);
  await ctx.run([step('a'), step('v', 'claude', ['a'], 'verify'), step('b', 'codex', ['v'])]);
  assert.equal(ctx.calls.length, 2);
  assert.equal(ctx.room.tasks[1].blockedReason, 'external');
  assert.equal(ctx.room.tasks[2].blockedReason, 'dependency');
});

test('프로젝트 설정으로 명령을 해제해도 실패했던 검증을 수동으로 통과시키지 않는다', async t => {
  const ctx = await setup(t, null, { verifyCommand: 'npm test' }, {
    verifyRunner: async () => ({ ok: false, exitCode: 1 }),
  });
  await ctx.run([step('코드')]);
  const gate = ctx.room.tasks.at(-1);
  delete ctx.room.verifyCommand;
  assert.throws(() => ctx.app.resolveTask(ctx.room, gate.id), /검증 명령/);
  ctx.app.retryTask(ctx.room, gate.id);
  await ctx.settle();
  assert.equal(gate.status, 'blocked');
  assert.match(gate.waitingFor, /검증 명령/);
  assert.equal(ctx.room.tasks[0].status, 'done');
});

test('격리 사본을 만들 수 없는 프로젝트는 같은 순서로 안전하게 실행한다', async t => {
  const ctx = await setup(t, null, { parallelWorktrees: true });
  await ctx.run([step('a'), step('b', 'claude')]);
  assert.deepEqual(ctx.calls.map(call => call.cwd), [ctx.workspace, ctx.workspace]);
  assert.equal(ctx.room.run.status, 'done');
});

test('첫 검증에서 수정한 뒤 근거 없이 완료만 보고하면 후속 단계를 실행하지 않는다', async t => {
  const ctx = await setup(t, (id, opts, index) => {
    if (index === 2) return failedReport('check', '오류 발견') + '\nHABLYU_RESULT done';
    if (index === 4) return '완료\nHABLYU_RESULT done';
  });
  await ctx.run([step('a'), step('v', 'claude', ['a'], 'verify'), step('b', 'codex', ['v'])]);
  assert.equal(ctx.calls.length, 4);
  assert.equal(ctx.room.tasks[1].status, 'unverified');
  assert.equal(ctx.room.tasks[2].blockedReason, 'dependency');
});

test('검증 결과가 불명확하면 첫 실행과 재시도, 수동 완료 모두 후속 단계를 열지 않는다', async t => {
  const responses = ['테스트를 실행하지 못했습니다.', '완료\nVERIFY_VERDICT PASS', passedReport('retry', '검사 2건 성공')];
  const ctx = await setup(t, id => id === 'claude' ? responses.shift() + '\nHABLYU_RESULT done' : done);
  await ctx.run([step('a'), step('v', 'claude', ['a'], 'verify'), step('b', 'codex', ['v'])]);
  const check = ctx.room.tasks[1];
  for (let i = 0; i < 2; i++) {
    assert.equal(ctx.room.run.status, 'partial');
    assert.equal(check.status, 'unverified');
    assert.equal(ctx.room.tasks[2].blockedReason, 'dependency');
    assert.throws(() => ctx.app.resolveTask(ctx.room, check.id), /검증 단계/);
    ctx.app.retryTask(ctx.room, check.id);
    await ctx.settle();
  }
  assert.equal(ctx.room.run.status, 'done');
  assert.deepEqual(ctx.calls.map(c => c.id), ['codex', 'claude', 'claude', 'claude', 'codex']);
});

test('수정 이후 같은 구현을 의존하는 검사만 다시 하고 다른 구현과 검사는 유지한다', async t => {
  const order = [];
  const ctx = await setup(t, (id, opts) => {
    const title = /배정된 작업은 "([^"]+)"/u.exec(opts.prompt)?.[1] || 'repair';
    order.push(title);
    if (title === 'v2' && !order.includes('repair')) return failedReport('check', '계산 오류') + '\nHABLYU_RESULT done';
    if (title.startsWith('v')) return passedVerification(title, '검사 3개 통과');
    return done;
  });
  await ctx.run([step('a'), step('b'), step('v0','claude',['b'],'verify'), step('v1','claude',['a'],'verify'),
    step('v2','claude',['a'],'verify'), step('last','codex',['v1','v2'])]);
  assert.equal(ctx.room.run.status, 'done');
  assert.deepEqual(order, ['a','b','v0','v1','v2','repair','v1','v2','last']);
});

test('명령 실패를 수정한 뒤 이전 통과 기록을 다시 확인하고 검증이 실패하면 중단한다', async t => {
  let checks = 0;
  const ctx = await setup(t, id => id === 'claude' ?
    ++checks === 1 ? passedVerification('initial', '검사 4개 통과') : done : done,
    { verifyCommand: 'npm test' }, { verifyRunner: async () => ({ok: false, exitCode: 1}) });
  await ctx.run([step('a'), step('v','claude',['a'],'verify')]);
  assert.equal(checks, 2);
  assert.equal(ctx.room.run.status, 'partial');
  assert.equal(ctx.room.tasks[1].status, 'unverified');
  assert.equal(ctx.room.tasks[2].status, 'blocked');
});

test('세션 자동 기록을 끄면 직접 쓴 메모만 전달한다', async t => {
  const ctx = await setup(t);
  const { mkdir } = await import('node:fs/promises');
  await mkdir(join(ctx.workspace,'.quorum'));
  await writeFile(join(ctx.workspace,'.quorum/memory.md'), 'MANUAL_ONLY\n<!-- quorum:auto-memory:start -->\nAUTO_ONLY\n<!-- quorum:auto-memory:end -->\n');
  await ctx.run([step('a')]);
  assert.match(ctx.calls[0].prompt, /MANUAL_ONLY/);
  assert.doesNotMatch(ctx.calls[0].prompt, /AUTO_ONLY/);
});

test('승인 대기 시간 제외, 경고와 정체 표시, 새 신호 수신 시 정상 복귀', async t => {
  let now = 0, paused = true;
  const watch = createHangWatchdog({ now: () => now, checkIntervalMs: 0, warnAfterMs: 40, stallAfterMs: 100 });
  const turn = watch.track('paused', {}, { paused: () => paused });
  now += 101; watch.sweep();
  paused = false; watch.sweep();
  assert.equal(watch.stats().warnings + watch.stats().stalls, 0);
  turn.finish();
  const states = [];
  const ctx = await setup(t, (id, opts) => {
    opts.onActivity('executing');
    now += 45; watch.sweep();
    states.push(ctx.room.run.progress[id].health);
    now += 60; watch.sweep();
    states.push(ctx.room.run.progress[id].health);
    opts.onTrace({kind: 'executing', label: '결과', detail: '확인'});
    states.push(ctx.room.run.progress[id].health);
    return done;
  }, {}, { hangWatchdog: watch });
  await ctx.run([step('a')]);
  assert.deepEqual(states, ['delayed','stalled',undefined]);
  assert.equal(ctx.calls.length, 1);
});

test('MCP의 검증 판정을 보존하고 최종 응답과 서로 다른 판정이면 보류한다', async t => {
  let report;
  const protocol = { open({tools}) {
    report = undefined;
    return {tools, snapshot: () => ({result: report}), close() {}};
  } };
  const ctx = await setup(t, id => {
    if (id !== 'claude') return done;
    report = {status: 'done', visible: passedReport('run', '실행 검사 6건 통과')};
    return '확인했습니다.';
  }, {}, {protocol});
  await ctx.run([step('a'),step('v','claude',['a'],'verify')]);
  assert.equal(ctx.room.tasks[1].status, 'done');
  assert.match(ctx.room.tasks[1].messages.at(-1).text, /6건/);
  const conflict = await setup(t, id => {
    if (id !== 'claude') return done;
    report = {status: 'done', visible: failedReport('run', '버그 발견')};
    return passedVerification('run', '실행 검사 6건 통과');
  }, {}, {protocol});
  await conflict.run([step('a'),step('v','claude',['a'],'verify')]);
  assert.equal(conflict.room.tasks[1].status, 'unverified');
});

test('필수 결과물이 잘못된 JSON이면 수정 후 검증 명령과 산출물 해시를 다시 확인한다', async t => {
  let commands = 0;
  const ctx = await setup(t, async (id, opts, n) => {
    await writeFile(join(opts.cwd,'out.json'), n === 1 ? '{broken' : '{"ok":true}');
    return done;
  }, {outputFiles:['out.json'],verifyCommand:'npm test'}, {
    verifyRunner: async () => { commands++; return {ok:true,exitCode:0,output:'passed'}; },
  });
  await ctx.run([step('build')]);
  assert.equal(commands,2);
  assert.equal(ctx.calls.length,2);
  assert.match(ctx.calls[1].prompt,/JSON 문법 오류/);
  assert.equal(ctx.room.run.status,'done');
  assert.match(ctx.room.run.quality.files[0].sha256,/^[a-f0-9]{64}$/u);
});

test('결과물 누락은 보류하고 재개할 때 완료한 구현을 유지한다', async t => {
  const ctx = await setup(t,null,{outputFiles:['out.txt']});
  await ctx.run([step('build')]);
  assert.equal(ctx.room.run.status,'partial');
  assert.equal(ctx.calls.length,3);
  const gate = ctx.room.tasks.at(-1);
  assert.equal(gate.status,'blocked');
  await writeFile(join(ctx.workspace,'out.txt'),'final');
  ctx.app.retryTask(ctx.room,gate.id);
  await ctx.settle();
  assert.equal(ctx.room.run.status,'done');
  assert.equal(ctx.calls.length,3);
});

test('실패한 단계만 롤백하며 기존 미추적 파일, 스테이지, 완료 단계, 로컬 환경을 유지한다', async t => {
  const ctx = await setup(t,async (id,opts,n) => {
    await writeFile(join(opts.cwd,'main.txt'),n === 1 ? 'first' : 'partial');
    if (n === 1) return done;
    await writeFile(join(opts.cwd,'draft.txt'),'changed');
    await writeFile(join(opts.cwd,'created.txt'),'new');
    await writeFile(join(opts.cwd,'.env'),'preserve');
    return '연결 필요\nHABLYU_RESULT blocked external';
  });
  ctx.git('init','-q');
  await writeFile(join(ctx.workspace,'main.txt'),'base');
  ctx.git('add','main.txt');
  ctx.git('-c','user.name=Tester','-c','user.email=t@example.org','commit','-qm','base');
  await writeFile(join(ctx.workspace,'main.txt'),'staged');
  ctx.git('add','main.txt');
  await writeFile(join(ctx.workspace,'draft.txt'),'private draft');
  await ctx.run([step('a'),step('b','codex',['a'])]);
  const run = ctx.room.run;
  assert.deepEqual(run.resumePoint.files,['created.txt','draft.txt','main.txt']);
  await writeFile(join(ctx.workspace,'main.txt'),'later user edit');
  await assert.rejects(ctx.app.restoreStep(ctx.room,run.id),/변경되어/);
  await writeFile(join(ctx.workspace,'main.txt'),'partial');
  await ctx.app.restoreStep(ctx.room,run.id);
  assert.equal(await readFile(join(ctx.workspace,'main.txt'),'utf8'),'first');
  assert.equal(await readFile(join(ctx.workspace,'draft.txt'),'utf8'),'private draft');
  assert.equal(await readFile(join(ctx.workspace,'.env'),'utf8'),'preserve');
  await assert.rejects(readFile(join(ctx.workspace,'created.txt')), {code:'ENOENT'});
  assert.equal(ctx.git('show',':main.txt'),'staged');
  assert.equal(ctx.room.tasks[0].status,'done');
  await assert.rejects(ctx.app.restoreStep(ctx.room,run.id),/되돌릴/);
});

test('앱 재시작 시 중단된 단계를 찾아 완료한 단계 다음부터 한 번 실행한다', async t => {
  const ctx = await setup(t,null);
  await ctx.run([step('a'),step('b','codex',['a']),step('c','codex',['b'])]);
  const saved = openStore(ctx.base);
  const room = saved.data.rooms.find(r => r.id === 'r');
  room.history = [];
  room.run.status = 'running';
  room.tasks[1].status = 'running';
  room.tasks[2].status = 'queued';
  saved.save();
  saved.close();
  const restored = openStore(ctx.base);
  t.after(()=>restored.close());
  const actual = restored.data.rooms.find(r=>r.id==='r');
  assert.equal(actual.run.interrupted,true);
  assert.equal(actual.run.resumePoint.taskId,actual.tasks[1].id);
  const calls = [];
  const app = createCollaboration({workflow,store:restored,emptyWorkspace:ctx.base,publish(){},async provider(id,opts){
    if (opts.stage === 'summary') return '{"message":"정리 완료"}';
    calls.push(opts.prompt);
    return done;
  }});
  app.retryTask(actual,actual.run.resumePoint.taskId);
  for (let n=0; app.isActive(actual.id) && n<500; n++) await wait(10);
  assert.equal(actual.run.status,'done');
  assert.equal(calls.length,2);
  assert.match(calls[0],/배정된 작업은 "b"/);
});

test('실행 통계와 장기 기록은 저장되고 다른 작업 폴더나 공유 해제 방에는 노출되지 않는다', async t => {
  const {relevantJournal, rememberProject} = await import('../lib/project-memory.js');
  const ctx = await setup(t,(id,opts,n)=>{
    opts.onContext({limit:4000,used:150});
    return n===1 ? done : '승인 필요\nHABLYU_RESULT blocked permission';
  },{autoSessionMemory:true});
  rememberProject(ctx.room,{kind:'decision',title:'빌드 정책',detail:'토큰 제외'});
  rememberProject(ctx.room,{kind:'decision',title:'token=abcdef'});
  await ctx.run([step('a'),step('b','codex',['a'])]);
  const store = openStore(ctx.base);
  t.after(()=>store.close());
  const old = store.data.rooms.find(r=>r.id==='r');
  const next = {id:'next',workspace:ctx.workspace};
  assert.equal(old.routingSamples.length,1);
  assert.equal(old.routingSamples[0].tokens,150);
  const list = relevantJournal([old],next,'빌드');
  assert.equal(list[0].kind,'decision');
  assert.ok(list.some(x=>x.kind==='failure' && x.detail==='권한 필요'));
  assert.ok(list.some(x=>x.kind==='result' && x.title==='a'));
  assert.doesNotMatch(JSON.stringify(list),/abcdef/);
  assert.deepEqual(relevantJournal([old],{...next,workspace:ctx.base}),[]);
  old.autoSessionMemory = false;
  assert.deepEqual(relevantJournal([old],next),[]);
});

test('다중 에이전트 실행 중 기준이 수정돼도 모든 단계는 시작 시점의 기준과 보고된 모델을 기록한다', async t => {
  const ctx = await setup(t, (id, opts, index) => {
    opts.onModel({ id: 'new-' + id, basis: 'reported' });
    if (index === 1) saveProjectBrief(ctx.store, ctx.room, { ...input, revision: 1, goal: '수정된 목표' });
    return done;
  }, { lastObservedModels: { codex: 'old-codex' } });
  const input = { workspace: ctx.workspace, revision: 0, goal: '초기 목표', decisions: '', criteria: '검증' };
  saveProjectBrief(ctx.store, ctx.room, input);
  await ctx.run([step('a'), step('b', 'claude', ['a'])]);
  assert.equal(ctx.calls.length, 2);
  for (const call of ctx.calls) {
    assert.match(call.prompt, /초기 목표/);
    assert.doesNotMatch(call.prompt, /수정된 목표/);
  }
  const state = projectBoard(ctx.store.data, ctx.room).rooms.find(item => item.id === ctx.room.id);
  assert.equal(state.stale, true);
  assert.equal(state.revision, 1);
  assert.ok(state.steps.every(step => step.revision === 1));
  assert.equal(state.agents.find(a => a.id === 'codex').changed.from, 'old-codex');
});

test('프로젝트에서 비활성 담당자를 교체해도 완료 단계는 유지되고 세션과 이전 답변은 재사용하지 않는다', async t => {
  let retry = false;
  const ctx = await setup(t, (id, opts) => {
    if (!retry && id === 'claude') {
      opts.onSession('old-session');
      opts.onModel({ id: 'legacy', basis: 'reported' });
      return '이전 실패 내용\nHABLYU_RESULT blocked external';
    }
    return retry ? done : '이전 작업의 본문\nHABLYU_RESULT done';
  });
  await ctx.run([step('준비'), step('작성', 'claude', ['준비']), step('마감', 'codex', ['작성'])]);
  const { room, app } = ctx;
  const workflowId = room.run.workflowId;
  assert.deepEqual(room.tasks.map(t => t.status), ['done', 'blocked', 'blocked']);
  const original = structuredClone(room.tasks[0]);
  room.tasks[1].accountSessions = { alt: 'other-account' };
  room.enabledAgents = ['codex'];
  room.run = { id: 'later-chat', status: 'done' };
  const state = projectBoard(ctx.store.data, room).rooms.find(r => r.id === room.id);
  assert.equal(state.unfinished[0].id, workflowId);
  const preview = app.previewRecovery(room, workflowId);
  assert.equal(preview.steps[1].suggested, 'codex');
  assert.deepEqual(preview.steps[2].waiting, ['작성']);
  assert.doesNotMatch(JSON.stringify(preview), /old-session|other-account|이전 실패 내용|이전 작업의 본문/);
  retry = true;
  const assignments = preview.steps.filter(s => !s.fixed).map(s => ({ id: s.id, agent: s.suggested, fresh: false }));
  const input = { workflowId, key: preview.key, assignments };
  app.resumeWorkflow(room, input);
  assert.throws(() => app.resumeWorkflow(room, input), { status: 409 });
  await ctx.settle();
  assert.deepEqual(room.tasks.map(t => t.status), ['done','done','done']);
  assert.deepEqual(room.tasks[0], original);
  assert.equal(ctx.calls.length, 4);
  assert.equal(ctx.calls[2].id, 'codex');
  assert.ok(!ctx.calls[2].session);
  assert.match(ctx.calls[2].prompt, /준비/);
  assert.doesNotMatch(ctx.calls[2].prompt, /이전 작업의 본문|이전 실패 내용/);
  assert.equal(room.tasks[1].accountSessions, undefined);
  assert.equal(room.tasks[1].transfers[0].from, 'claude');
  assert.equal(room.tasks[1].transfers[0].previousModel, 'legacy');
  assert.equal(room.run.projectRecovery, true);
  assert.throws(() => app.resumeWorkflow(room, input), { status: 409 });
});

test('재배정 확인 뒤 기준 변경, 임의 담당자, 완료 단계 변경과 저장 실패는 원래 상태를 보존한다', async t => {
  const ctx = await setup(t, id => id === 'claude' ? '보류\nHABLYU_RESULT blocked external' : done);
  await ctx.run([step('a'), step('b', 'claude', ['a'])]);
  const { room, app, store } = ctx;
  const workflowId = room.run.workflowId;
  const preview = app.previewRecovery(room, workflowId);
  const input = { workflowId, key: preview.key, assignments: [{ id: room.tasks[1].id, agent: 'codex', fresh: true }] };
  saveProjectBrief(store, room, { workspace: ctx.workspace, revision: 0, goal: '새 기준', decisions: '', criteria: '' });
  assert.throws(() => app.resumeWorkflow(room, input), { status: 409 });
  const newer = app.previewRecovery(room, workflowId);
  assert.equal(newer.steps[0].stale, true);
  input.key = newer.key;
  const before = structuredClone(room.tasks);
  for (const change of [{agent:'fake'}, {id: room.tasks[0].id}, {fresh:'yes'}]) {
    assert.throws(() => app.resumeWorkflow(room, { ...input, assignments: [{ ...input.assignments[0], ...change }] }), { status: 400 });
  }
  const save = store.save;
  store.save = () => { throw Error('disk full'); };
  try { assert.throws(() => app.resumeWorkflow(room, input), /disk full/); }
  finally { store.save = save; }
  assert.deepEqual(room.tasks, before);
  assert.equal(app.isActive(room.id), false);
  room.tasks[1].pendingIntegration = true;
  assert.throws(() => app.previewRecovery(room, workflowId), /사본/);
});

test('새 CLI 세션을 선택하면 같은 담당자의 오래된 모델 세션도 비우고 새 모델로 재개한다', async t => {
  const ctx = await setup(t, (id, opts, n) => {
    if (n === 1) {
      opts.onSession('session-before');
      opts.onModel({id: 'before', basis:'reported'});
      return '보류\nHABLYU_RESULT blocked external';
    }
    opts.onModel({id:'after', basis:'reported'});
    return done;
  });
  await ctx.run([step('작성')]);
  const { room, app } = ctx;
  room.preferredModels = { codex: 'after' };
  const workflowId = room.run.workflowId;
  const preview = app.previewRecovery(room, workflowId);
  app.resumeWorkflow(room, { key: preview.key, workflowId, assignments: [{ id: room.tasks[0].id, agent: 'codex', fresh: true }] });
  await ctx.settle();
  assert.ok(!ctx.calls[1].session);
  assert.equal(ctx.calls[1].preferredModel, 'after');
  assert.equal(room.tasks[0].model.id, 'after');
  assert.equal(room.tasks[0].transfers[0].selectedModel, 'after');
});

test('재개 전에 컴퓨터 사용을 끄면 이전 단계의 허용 기록으로 다시 켜지지 않는다', async t => {
  const ctx = await setup(t, (id, opts, index) => index === 1 ? '외부 조건\nHABLYU_RESULT blocked external' : done);
  await ctx.run([step('검수')]);
  const { app, room } = ctx;
  room.computerUse = false;
  room.tasks[0].computerUse = true;
  const workflowId = room.run.workflowId;
  const preview = app.previewRecovery(room, workflowId);
  assert.equal(preview.computerUse, false);
  app.resumeWorkflow(room, { workflowId, key: preview.key, assignments: [{ id: room.tasks[0].id, agent: 'codex', fresh: false }] });
  await ctx.settle();
  assert.equal(ctx.calls[1].computerUse, false);
  assert.equal(room.run.status, 'done');
});

test('선행 세션 완료 전 쓰기는 거절하고 대화는 허용하며 변경된 파일은 작업자 호출 전에 차단한다',async t=>{
  const {checkOutputs}=await import('../lib/output-checks.js');
  const ctx=await setup(t,null,{prerequisites:['source']});
  const {room,app,store,workspace}=ctx;
  const parent={id:'source',name:'데이터 가공',workspace,tasks:[],messages:[],outputFiles:['input.txt'],
    run:{id:'p1',mode:'work',status:'running'}};
  store.data.rooms.push(parent);
  assert.throws(()=>app.start(room,{mode:'work',text:'보고서 작성'}),/작업 중/);
  assert.equal(room.run,null);
  app.start(room,{mode:'discuss',text:'보고서 구성 논의'});
  await ctx.settle();
  assert.equal(room.run.status,'done');
  const file=join(workspace,'input.txt');
  await writeFile(file,'verified');
  parent.run.status='done';
  parent.run.quality=await checkOutputs(workspace,parent.outputFiles);
  await writeFile(file,'changed');
  room.plan={id:'pending',workspace,status:'pending',request:'보고서 작성',tasks:[{...step('write'),id:'draft'}]};
  const approve=()=>app.approvePlan(room,{planId:'pending',tasks:[{id:'draft',instruction:'보고서 작성'}]});
  approve();
  await ctx.settle();
  assert.equal(room.run.inputBlocked,true);
  assert.equal(room.plan.status,'pending');
  assert.equal(ctx.calls.length,0);
  await writeFile(file,'verified');
  approve();
  await ctx.settle();
  assert.equal(room.run.status,'done');
  assert.deepEqual(room.run.inputRuns,[{id:'source',runId:'p1'}]);
  assert.equal(ctx.calls.length,1);
});

test('후속 계획은 검사 중 변조된 파일을 보류하고 재승인한 한 건만 실행 기록과 함께 저장한다', async t => {
  const { createFollowupQueue } = await import('../lib/project-followups.js');
  const { checkOutputs } = await import('../lib/output-checks.js');
  const { room, app, store, workspace, settle, calls, base } = await setup(t, null, { prerequisites: ['a'] });
  const file = join(workspace, 'source.txt');
  await writeFile(file, 'expected');
  store.data.rooms.push({ id: 'a', name: '원본', workspace, outputFiles: ['source.txt'], tasks: [], messages: [],
    run: { id: 'a1', mode: 'work', status: 'done', quality: await checkOutputs(workspace, ['source.txt']) } });
  room.plan = { id: 'p', workspace, status: 'pending', request: '보고서 작성', tasks: [{ ...step('write'), id: 't' }] };
  const queue = createFollowupQueue({ store, collaboration: app, publish() {}, checkWorkspace() {}, profiles: () => [] });
  const approve = () => queue.schedule(room, { key: queue.preview(room).key, trigger: 'ready', approvePlan: true });
  approve();
  await writeFile(file, 'drift');
  await queue.tick();
  assert.equal(room.followup.status, 'held');
  assert.match(room.followup.reason, /내용 변경/);
  assert.equal(room.run, null);
  assert.equal(room.plan.status, 'pending');
  assert.equal(calls.length, 0);
  await writeFile(file, 'expected');
  const job = approve();
  await Promise.all([queue.tick(), queue.tick()]);
  await settle();
  await queue.tick();
  assert.equal(calls.length, 1);
  assert.equal(room.run.followupId, job.id);
  assert.equal(room.plan.executionId, room.run.id);
  assert.equal(room.followup.status, 'done');
  const saved = JSON.parse(await readFile(join(base, 'rooms.json'), 'utf8')).rooms.find(r => r.id === room.id);
  assert.equal(saved.followup.runId, saved.run.id);
  assert.deepEqual(saved.run.inputRuns, [{ id: 'a', runId: 'a1' }]);
});

test('직접 요청을 시작하면 같은 세션의 후속 예약을 함께 취소한다', async t => {
  const { createFollowupQueue } = await import('../lib/project-followups.js');
  const { room, app, store, workspace, settle, calls } = await setup(t, null, { prerequisites: ['a'] });
  const source = { id: 'a', name: '원본', workspace, tasks: [], messages: [] };
  store.data.rooms.push(source);
  const queue = createFollowupQueue({ store, collaboration: app, publish() {}, checkWorkspace() {}, profiles: () => [] });
  queue.schedule(room, { key: queue.preview(room).key, trigger: 'ready', text: '기존 작업' });
  app.start(room, { mode: 'discuss', text: '방향 변경' });
  await settle();
  source.run = { id: 'a1', status: 'done', mode: 'work' };
  await queue.tick();
  assert.equal(room.followup.status, 'cancelled');
  assert.equal(calls.length, 0);
});

test('필수 명령이 스킵되면 수정 권한을 주지 않고 같은 검증만 재개한다', async t => {
  let skipped = true;
  const ctx = await setup(t, null, { verifyCommand: 'npm test', outputFiles: ['proof.txt'] }, {
    verifyRunner: async () => ({ ok: true, exitCode: 0, skipped }),
  });
  await writeFile(join(ctx.workspace, 'proof.txt'), 'verified');
  await ctx.run([step('implementation')]);
  assert.equal(ctx.calls.length, 1);
  assert.equal(ctx.room.run.status, 'partial');
  assert.equal(ctx.room.run.verification.status, 'not_run');
  const gate = ctx.room.tasks.at(-1);
  assert.equal(gate.status, 'blocked');
  skipped = false;
  ctx.app.retryTask(ctx.room, gate.id);
  await ctx.settle();
  assert.equal(ctx.calls.length, 1);
  assert.equal(ctx.room.run.status, 'done');
  assert.equal(ctx.room.run.verification.status, 'passed');
});

test('실제 명령 실패는 성공 보고보다 우선하며 통과하지 못한 단계는 후속 작업을 열지 않는다', async t => {
  const ctx = await setup(t, (agent, opts) => {
    if (opts.taskPhase !== 'verify') return done;
    opts.onCommandResult({ ok: false, exitCode: 2 }, 'run', 'npm test');
    return passedVerification('check', '검사 결과 확인');
  });
  await ctx.run([step('a'), step('check', 'claude', ['a'], 'verify'), step('next', 'codex', ['check'])]);
  assert.deepEqual(ctx.room.tasks.map(t => t.status), ['done', 'unverified', 'blocked']);
  assert.equal(ctx.calls.length, 2);
});

test('근거 없는 FIX와 두 보고 채널의 충돌은 구현 수정 권한을 주지 않는다', async t => {
  for (const withTool of [false, true]) {
    let report;
    const ctx = await setup(t, (agent, opts) => {
      if (opts.taskPhase !== 'verify') return done;
      if (!withTool) return 'fix it\nVERIFY_VERDICT FIX\nHABLYU_RESULT done';
      report = { status: 'done', visible: failedReport('check', 'A') };
      return failedReport('check', 'B') + '\nHABLYU_RESULT blocked external';
    }, {}, { protocol: { open({ tools }) { return { tools, snapshot: () => ({ result: report }), close() {} }; } } });
    await ctx.run([step('a'), step('check', 'claude', ['a'], 'verify'), step('next', 'codex', ['check'])]);
    assert.deepEqual(ctx.room.tasks.map(t => t.status), ['done', withTool ? 'blocked' : 'unverified', 'blocked']);
    assert.equal(ctx.calls.length, 2);
  }
});
