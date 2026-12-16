import assert from 'node:assert/strict';
import test from 'node:test';
import { parseResult, reviewSchema, verificationSchema } from '../lib/collab-protocol.js';
import { createTurnProtocolService } from '../lib/turn-protocol-mcp.js';
import { verificationDecision, verificationObserver, verifiedPass, runVerifyLoop } from '../lib/verify-loop.js';
import { createAntiWireHandler, createClaudeWireHandler, createCodexWireHandler } from '../lib/provider-wire.js';
import { commandStatus } from '../lib/check-result.js';
import { passedReport, passedResult } from './fixtures/verification.js';

test('완료와 차단 사유가 충돌하면 텍스트·JSON·MCP 모두 정정 전까지 통과하지 않는다', async t => {
  const service = createTurnProtocolService({ endpoint: () => 'http://example.invalid' });
  const session = service.open({ tools: ['quorum_report_result'] });
  t.after(() => session.close());
  const submit = async args => {
    const req = [Buffer.from(JSON.stringify({ tool: 'quorum_report_result', args }))];
    req.method = 'POST';
    req.headers = { authorization: 'Bearer ' + session.token, 'content-type': 'application/json' };
    const res = { writeHead(status) { this.status = status; }, end() {} };
    await service.handle(req, res);
    return res.status;
  };
  const report = passedResult('local', '확인');
  for (const reason of ['permission', 'external', 'tool', 'conflict', 'other', 'invalid']) {
    const invalid = { ...report, reason };
    for (const text of ['확인\nHABLYU_RESULT done ' + reason, JSON.stringify(invalid)]) {
      const result = parseResult(text);
      assert.equal(result.status, 'unverified');
      assert.equal(result.conflict, true);
    }
    assert.equal(verifiedPass(invalid), false);
    assert.equal(await submit(invalid), 400);
    assert.equal(verificationDecision([session.snapshot().result, report]).verdict, 'unverified');
  }
  for (const value of [report, { ...report, reason: 'none' }]) {
    assert.equal(parseResult(JSON.stringify(value)).status, 'done');
    assert.equal(await submit(value), 200);
    assert.equal(verificationDecision([session.snapshot().result, report]).verdict, 'PASS');
  }
});

test('보조 보고에 판정 없이 결함·차단 사유가 남아 있으면 다른 채널도 통과하지 않는다', () => {
  const report = passedResult('review', '확인');
  for (const key of ['findings', 'blockers']) {
    for (const value of [['pending'], 'pending', null]) {
      const extra = { status: 'done', [key]: value };
      assert.equal(verificationDecision([extra, report]).verdict, 'unverified');
      assert.equal(verificationDecision([report, JSON.stringify(extra)]).verdict, 'unverified');
    }
    assert.equal(verificationDecision([report, { [key]: [] }]).verdict, 'PASS');
  }
});

test('설명 언어와 무관하게 실제 검사 항목과 명시 판정이 필요하다', () => {
  for (const evidence of ['ok', '失敗例の表示確認', '테스트 오류 1건', '10 failed, 2 skipped', 'erreur 2', '✅']) {
    assert.equal(verifiedPass(evidence + '\nVERIFY_VERDICT PASS'), false);
    assert.equal(verifiedPass(passedResult('ui', evidence)), true);
    assert.equal(verifiedPass(passedReport('ui', evidence)), true);
    assert.equal(verifiedPass(passedReport('ui', evidence, 'REVIEW_VERDICT')), true);
  }
  for (const schema of [reviewSchema, verificationSchema]) {
    for (const object of [schema, schema.properties.checks.items]) {
      assert.equal(object.additionalProperties, false);
      assert.deepEqual(new Set(object.required), new Set(Object.keys(object.properties)));
    }
  }
});

test('누락·중복·미실행이나 상충하는 판정은 완료 또는 자동 수정으로 승격하지 않는다', () => {
  const report = passedResult('auth', '401');
  const [check] = report.checks;
  for (const invalid of [
    { checks: undefined }, { checks: [] }, { checks: [null] },
    { checks: [check, { ...check, id: ' auth ' }] }, { checks: [{ ...check, id: '' }] },
    { checks: [{ ...check, evidence: ' ' }] }, { findings: ['must fix'] }, { blockers: ['pending'] },
    { verdict: 'NOT_RUN' }, { status: 'blocked' }, { verdict: 'FIX' },
    ...['not_run', 'skipped', 'failed', 'unknown', undefined].map(status => ({
      checks: [check, { id: 'integration', status, evidence: '✓' }],
    })),
  ]) {
    const value = { ...report, ...invalid };
    assert.equal(verifiedPass(value), false, JSON.stringify(value));
    assert.equal(verificationDecision([value, report], []).verdict, 'unverified', JSON.stringify(value));
  }
  for (const tail of ['REVIEW_VERDICT FIX', 'VERIFY_VERDICT PASS', 'VERIFY_VERDICT invalid', 'VERIFY_CHECKS []']) {
    assert.equal(verifiedPass(tail + '\n' + passedReport('ui', 'view')), false);
  }
  assert.equal(verificationDecision([report, 'short summary'], []).verdict, 'PASS');
  assert.equal(verificationDecision([report, { status: 'blocked', visible: 'not ready' }], []).verdict, 'unverified');
  assert.equal(verificationDecision(['bug\nVERIFY_VERDICT FIX'], ['not_run']).verdict, 'unverified');
  assert.equal(parseResult('memo\nHABLYU_RESULT blocked tool\nHABLYU_RESULT done').status, 'unverified');
});

const tap = (tests, pass, skipped) => [
  'TAP version 13', ...Array.from({ length: tests }, (_, i) => 'ok ' + (i + 1) + ' - test-' + i), '1..' + tests,
  '# tests ' + tests, '# pass ' + pass, '# fail 0', '# cancelled 0',
  '# skipped ' + skipped, '# todo 0',
].join('\n');

test('호스트의 명령 결과가 우선하며 미실행·중단·스킵으로 쓰기 재시도를 열지 않는다', async () => {
  const report = passedResult('test', '실행 확인');
  const completed = { ok: true, exitCode: 0 };
  for (const extra of [
    { exitCode: undefined }, { exitCode: '0' }, { ok: 'true' }, { denied: true, exitCode: 126 },
    { aborted: true }, { timedOut: true }, { skipped: 1 }, { executed: false }, { status: 'not_run' },
    { checks: [{ status: 'not_run' }] }, { output: tap(2, 1, 1) }, { output: tap(0, 0, 0) },
    { output: tap(4, 4, 0) + '\n' + tap(1, 0, 1) }, { output: 'TAP version 13\n1..0 # SKIP' },
  ]) {
    const result = { ...completed, ...extra };
    const run = await runVerifyLoop({
      command: 'fixture', runCommand: async () => result, onFix: () => assert.fail('재시도 금지'),
    });
    assert.equal(run.ok, false);
    assert.equal(verifiedPass(report, [commandStatus(result)]), false);
  }
  assert.equal(commandStatus({ ...completed, exitCode: 2 }), 'failed');
  assert.equal(commandStatus({ ...completed, output: tap(2, 2, 0) }), 'passed');
  assert.equal(commandStatus({ ...completed, output: 'Skipped label / 실패 예시' }), 'passed');
});

test('세 제공자의 미완료·실패·스킵 실행 결과를 전달하며 다른 세션은 제외한다', () => {
  const observed = new Map();
  const onCommandResult = (result, id) => observed.set(id, commandStatus(result));
  const codex = createCodexWireHandler({ onCommandResult });
  codex.setThreadId('main');
  const item = { type: 'commandExecution', id: 'codex' };
  codex.notify('item/started', { threadId: 'main', item });
  codex.notify('item/completed', { threadId: 'other', item: { ...item, status: 'completed', exitCode: 0 } });
  assert.equal(observed.get('codex'), 'not_run');
  codex.notify('item/completed', { threadId: 'main', item: { ...item, status: 'failed', exitCode: 1 } });
  const claude = createClaudeWireHandler({ onCommandResult });
  claude.onLine({ type: 'assistant', message: { content: [{ type: 'tool_use', id: 'claude', name: 'Bash' }] } });
  claude.onLine({ type: 'user', message: { content: [
    { type: 'tool_result', tool_use_id: 'claude', is_error: false, content: tap(2, 1, 1) },
  ] } });
  const anti = createAntiWireHandler({ onCommandResult });
  anti.setReceiving(true);
  anti.notify('session/update', { update: { toolCallId: 'anti', kind: 'execute', status: 'in_progress' } });
  anti.notify('session/update', { update: { toolCallId: 'anti', status: 'failed', rawOutput: { exitCode: 1 } } });
  assert.deepEqual([...observed.values()], ['failed', 'not_run', 'failed']);
});

test('수정은 명시적인 실패 항목에만 허용하며 경쟁 채널이 차단한 작업은 보류한다', () => {
  const result = passedResult('layout', '100 > 90');
  result.verdict = 'FIX';
  const defect = { ...result, checks: [{ ...result.checks[0], status: 'failed' }] };
  for (const item of ['bug\nVERIFY_VERDICT FIX', { ...result, checks: [] }, result,
    { ...result, checks: [{ id: 'check', status: 'failed', evidence: ' ' }] }]) {
    assert.equal(verificationDecision([item]).verdict, 'unverified');
  }
  assert.equal(verificationDecision([defect]).verdict, 'FIX');
  assert.equal(verificationDecision([defect, { status: 'blocked', reason: 'tool' }]).verdict, 'unverified');
  assert.equal(verificationDecision([{ ...defect, status: 'blocked', reason: 'permission' }]).verdict, 'unverified');
});

test('명령·작업 폴더가 일치하는 재검증만 실패를 해소하고 독립적인 조회는 판정과 분리한다', () => {
  const ledger = verificationObserver('/work');
  const report = passedResult('files', 'visible');
  const ok = { ok: true, exitCode: 0 };
  const fail = { ok: false, exitCode: 1 };
  const verdict = () => verificationDecision([report], ledger).verdict;
  ledger.record(fail, 1, 'git status');
  assert.equal(verdict(), 'PASS');
  report.checks[0].command = 'git status';
  assert.equal(verdict(), 'unverified');
  report.checks[0].command = 'npm test';
  assert.equal(verdict(), 'unverified');
  ledger.record(fail, 2, 'npm test');
  ledger.record(ok, 3, 'npm test', '/other');
  ledger.record(ok, 4, 'npm run lint');
  assert.equal(verdict(), 'unverified');
  ledger.record(null, 5, 'npm test');
  assert.equal(verdict(), 'unverified');
  ledger.record(ok, 5, 'npm test');
  assert.equal(verdict(), 'PASS');
});

test('자동 수정은 해당 명령의 실제 실패를 요구하고 다른 명령의 실패를 대신 쓰지 않는다', () => {
  const ledger = verificationObserver('/work');
  const report = { ...passedResult('checks', 'results'), verdict: 'FIX' };
  Object.assign(report.checks[0], { command: 'npm test', status: 'failed' });
  const decide = () => verificationDecision([report], ledger).verdict;
  assert.equal(verificationDecision([report], ['failed']).verdict, 'unverified');
  ledger.record({ ok: false, exitCode: 1 }, 1, 'npm run lint');
  assert.equal(decide(), 'unverified');
  ledger.record({ ok: true, exitCode: 0 }, 2, 'npm test');
  assert.equal(decide(), 'unverified');
  ledger.record({ ok: false, exitCode: 1 }, 3, 'npm test');
  assert.equal(decide(), 'FIX');
  ledger.record({ ok: true, exitCode: 0 }, 4, 'npm test');
  assert.equal(decide(), 'unverified');
});

test('공식 러너의 누락·생략·불완전 집계는 종료 코드 0만으로 통과하지 않는다', () => {
  const status = (command, output) => commandStatus({ ok: true, exitCode: 0, output }, command);
  assert.equal(status('node --test', ''), 'not_run');
  assert.equal(status('node --test', tap(1, 1, 0).replace('ok 1 - test-0', '')), 'not_run');
  assert.equal(status('node --test', tap(2, 2, 0)), 'passed');
  const rust = 'running 1 test\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s';
  assert.equal(status('cargo test', rust), 'passed');
  assert.equal(status('cargo test', rust.replace('0 ignored', '1 ignored')), 'not_run');
  assert.equal(status('npm test', 'Tests: 1 skipped, 2 passed, 3 total'), 'not_run');
  assert.equal(status('npx vitest', ' Tests  2 passed (2)'), 'passed');
  assert.equal(status('pytest -q', '2 passed, 1 skipped in 1.00s'), 'not_run');
  assert.equal(status('pytest -q', '2 passed in 1.00s'), 'passed');
});

test('Claude·ACP 도구 완료 알림만으로 누락된 명령 종료 코드를 0으로 만들지 않는다', () => {
  for (const [exitCode, expected] of [[undefined, 'not_run'], [null, 'not_run'], [0, 'passed'], [1, 'failed']]) {
    const observed = verificationObserver('/work');
    const onCommandResult = observed.record;
    const output = exitCode === undefined ? undefined : { exitCode };
    const claude = createClaudeWireHandler({ onCommandResult });
    claude.onLine({ type: 'assistant', message: { content: [
      { type: 'tool_use', id: 'claude', name: 'Bash', input: { command: 'npm test' } },
    ] } });
    claude.onLine({ type: 'user', tool_use_result: output, message: { content: [
      { type: 'tool_result', tool_use_id: 'claude', is_error: false, content: 'ok' },
    ] } });
    assert.deepEqual(observed.statuses(), [expected]);
    const anti = createAntiWireHandler({ onCommandResult });
    anti.setReceiving(true);
    anti.notify('session/update', { update: { kind: 'execute', toolCallId: 'anti', status: 'completed',
      rawInput: { command: 'npm test' }, rawOutput: output } });
    assert.deepEqual(observed.statuses(), [expected]);
  }
});

test('실행 불가·미수집과 직접 러너의 집계 누락은 자동 수정을 시작하지 않는다', async () => {
  for (const [command, exitCode, output] of [
    ['cat app.js', 126], ['npm test', 127], ['pytest -q', 5], ['python3 -m pytest', 5],
    ['jest', 0], ['vitest run', 0], ['npx jest', 0, 'Tests: 0 total'], ['npx vitest run', 0, 'Tests 0 passed (0)'],
    ['pnpm exec jest', 0], ['pytest', 0, 'no tests ran in 0.02s'], ['python -m pytest', 0],
  ]) {
    const result = await runVerifyLoop({
      command, runCommand: async () => ({ ok: exitCode === 0, exitCode, output }),
      onFix() { assert.fail(command); },
    });
    assert.equal(result.status, 'not_run', command);
  }
  assert.equal(commandStatus({ ok: true, exitCode: 0 }, 'npm test'), 'passed');
  assert.equal(commandStatus({ ok: true, exitCode: 0 }, 'npm run test'), 'passed');
  assert.equal(commandStatus({ ok: false, exitCode: 5 }, 'npm test'), 'failed');
  assert.equal(commandStatus({ ok: false, exitCode: 1 }, 'pytest'), 'failed');
  assert.equal(commandStatus({ ok: true, exitCode: 0, output: 'Tests: 2 passed, 2 total' }, 'jest'), 'passed');
});
