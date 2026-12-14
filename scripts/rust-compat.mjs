// Cross-language checks are opt-in. The normal app and npm test never invoke Cargo.
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { rustBinary } from './rust-binary.mjs';
import { createHash } from 'node:crypto';
import { mkdtempSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test, { before } from 'node:test';
import { fileURLToPath } from 'node:url';
import { createAntiWireHandler, createClaudeWireHandler, createCodexWireHandler, replayJsonl } from '../lib/provider-wire.js';
import { openStore, readBackup, restoreBackupToDirectory } from '../lib/store.js';
import { completionPlan } from '../lib/completion-plan.js';
import { runTasks, workflowProgress } from '../public/layout-rules.js';

const root = fileURLToPath(new URL('../', import.meta.url));
let binary;
before(() => {
  binary = rustBinary('quorum-compat');
});

function invoke(args, input, reject = false) {
  const child = spawnSync(binary, args, {
    input, encoding: 'utf8', timeout: 10_000, env: {}, maxBuffer: 4 * 1024 * 1024,
  });
  if (child.error) throw child.error;
  assert.equal(child.signal, null);
  if (reject) {
    assert.equal(child.status, 1);
    assert.equal(child.stdout, '');
    assert.match(child.stderr, /^quorum-compat: /);
    assert.doesNotMatch(child.stderr, /PRIVATE_SAMPLE|panicked/);
    return;
  }
  assert.equal(child.status, 0, child.stderr);
  assert.equal(child.stderr, '');
  return child.stdout.trimEnd();
}

// Exercise the application handlers, so changes on either side break the test.
function referenceTurn(provider, recording, threadId) {
  const result = { model: null, context: null, text: '' };
  const handlers = {
    onModel: model => { result.model = model.id; },
    onContext: context => { result.context = context; },
    onText: text => { result.text = text; },
  };
  if (provider === 'claude') {
    const wire = createClaudeWireHandler(handlers);
    result.events = replayJsonl(recording, wire.onLine);
    const final = wire.finish();
    const { answer } = wire.getState();
    result.text ||= answer.result || '';
    result.finalResult = answer.structured_output == null ? final : JSON.parse(final);
  } else {
    const wire = provider === 'codex'
      ? createCodexWireHandler({ ...handlers, computerUse: true, legacyComputer: true })
      : createAntiWireHandler(handlers);
    if (provider === 'codex') wire.setThreadId(threadId);
    else wire.setReceiving(true);
    result.events = replayJsonl(recording, e => wire.notify(e.method, e.params));
    result.text = wire.getState().text;
  }
  return result;
}

function compareTurn(provider, recording, threadId) {
  const expected = referenceTurn(provider, recording, threadId);
  const args = ['replay', provider];
  if (threadId) args.push(threadId);
  const actual = JSON.parse(invoke(args, recording));
  assert.deepEqual(actual, expected);
  return actual;
}

for (const [provider, count] of [['codex', 7], ['anti', 7], ['claude', 6]]) {
  test(provider + ' 녹화 기록의 본문, 모델, 사용량과 이벤트 수가 일치한다', () => {
    const raw = readFileSync(join(root, 'test/fixtures/replay', provider + '-turn.jsonl'), 'utf8');
    const turn = compareTurn(provider, raw, provider === 'codex' ? 'codex-thread-1' : undefined);
    assert.equal(turn.events, count);
    assert.ok(turn.text && turn.model && turn.context.used);
  });
}

test('다른 Codex 스레드의 메시지를 무시하고 마지막 본문과 모델 변경을 반영한다', () => {
  const raw = [
    { method: 'item/agentMessage/delta', params: { threadId: 'here', delta: '작성 중' } },
    { method: 'item/completed', params: { threadId: 'here', item: { type: 'agentMessage', text: '최종 🧭' } } },
    { method: 'model/rerouted', params: { threadId: 'here', toModel: 'vendor/future-v1' } },
    { method: 'item/agentMessage/delta', params: { threadId: 'elsewhere', delta: 'PRIVATE_SAMPLE' } },
  ].map(e => JSON.stringify(e)).join('\r\n\r\n');
  assert.equal(compareTurn('codex', raw, 'here').text, '최종 🧭');
});

test('스트림 없는 Claude 결과와 미지의 Antigravity 이벤트를 처리한다', () => {
  compareTurn('claude', JSON.stringify({ type: 'result', result: '다음 단계' }));
  compareTurn('anti', JSON.stringify({ method: 'session/update', params: { update: { sessionUpdate: 'future' } } }));
});

test('Claude의 실시간 미리보기와 실행을 결정하는 최종 구조화 응답을 구분한다', () => {
  const final = { action: 'work', tasks: [{ agent: 'codex', instruction: '구현' }] };
  const preview = { type: 'content_block_delta', delta: { type: 'text_delta', text: '배정 중' } };
  const raw = [
    { type: 'stream_event', event: preview },
    { type: 'result', result: '배정 완료', structured_output: final },
  ].map(e => JSON.stringify(e)).join('\n');
  assert.deepEqual(compareTurn('claude', raw).finalResult, final);
  compareTurn('claude', JSON.stringify({ type: 'result', structured_output: final }));
});

test('실패한 응답이나 깨진 입력을 성공으로 보고하거나 출력하지 않는다', () => {
  invoke(['replay', 'anti'], '{"method":"session/update"}\n{"PRIVATE_SAMPLE":', true);
  invoke(['replay', 'claude'], '{"type":"result","is_error":true,"result":"PRIVATE_SAMPLE"}', true);
  invoke(['replay', 'codex', 't'], '{"method":"turn/completed","params":{"threadId":"t","turn":{"status":"failed"}}}', true);
  invoke(['replay', 'codex', 't'], '{"method":"item/agentMessage/delta","params":{"threadId":"other","delta":"PRIVATE_SAMPLE"}}', true);
  invoke(['backup'], Buffer.from([0xff]), true);
});

function sandbox(t) {
  const dir = mkdtempSync(join(tmpdir(), 'quorum-rust-compat-'));
  t.after(() => rmSync(dir, { force: true, recursive: true }));
  return dir;
}

function sample(dir) {
  const workspace = join(dir, 'original');
  const store = openStore(workspace);
  try {
    const tasks = completionPlan([
      { agent: 'codex', title: '조사', stepId: 'inspect', instruction: '조사' },
      { agent: 'codex', title: '구현', stepId: 'edit', dependsOn: ['inspect'], instruction: '구현' },
    ]).map((step, i) => ({
      ...step, id: 'task-' + i, workflowId: 'current', messages: [], status: i ? 'blocked' : 'done',
      ...(i > 0 && { blockedReason: i === 1 ? 'permission' : 'dependency' }),
    }));
    store.data.rooms.push({
      id: 'sample', name: '세션 🧭', messages: [{ text: '한글\n"인용"\\경로\t🧪' }],
      tasks, sessions: { codex: 'offline-session' }, history: [{ id: 'prior' }],
      run: { status: 'partial', workflowId: 'current', taskIds: tasks.map(t => t.id) },
      // Preserve unknown fields and JS property order, including integer keys.
      extra: { z: 1e-7, a: 1e21, '10': 1e-6, '2': 0.30000000000000004, nested: [null, true, 1e20] },
    });
    store.save();
    return { backup: store.exportBackup(), store: readFileSync(join(workspace, 'rooms.json'), 'utf8') };
  } finally {
    store.close();
  }
}

test('JS가 저장한 백업과 rooms.json을 Rust로 검사한 뒤 원래 앱에서 복원하고 검증 대기를 유지한다', t => {
  const dir = sandbox(t);
  const samples = sample(dir);
  const expected = JSON.parse(samples.backup).data;
  for (const kind of ['backup', 'store']) {
    assert.deepEqual(JSON.parse(invoke([kind], samples[kind])), { rooms: expected.rooms.length });
    const output = invoke([kind, '--emit-json'], samples[kind]);
    assert.equal(output, samples[kind], kind + ' serialization differs');
    const target = join(dir, kind);
    if (kind === 'backup') {
      const path = join(dir, 'backup.json');
      writeFileSync(path, output);
      assert.deepEqual(readBackup(path).data, expected);
      restoreBackupToDirectory(path, target);
    } else {
      mkdirSync(target);
      writeFileSync(join(target, 'rooms.json'), output);
    }
    const reopened = openStore(target);
    try {
      assert.deepEqual(reopened.data, expected);
      const room = reopened.data.rooms.find(r => r.id === 'sample');
      const plan = workflowProgress(runTasks(room.run, room.tasks));
      assert.deepEqual(plan.steps.map(step => step.state), ['done', 'blocked', 'waiting']);
      assert.equal(plan.steps.at(-1).task.automaticCheck, true);
    } finally {
      reopened.close();
    }
  }
});

test('체크섬 불일치, 미래 버전, 중복 세션을 양쪽에서 거부한다', t => {
  const dir = sandbox(t);
  const samples = sample(dir);
  for (const kind of ['backup', 'store']) {
    for (const defect of ['tamper', 'future', 'duplicate']) {
      const value = JSON.parse(samples[kind]);
      const data = kind === 'backup' ? value.data : value;
      data.rooms.at(-1).name = 'PRIVATE_SAMPLE';
      if (defect === 'future') data.version++;
      if (defect === 'duplicate') data.rooms.push(data.rooms.at(-1));
      if (defect !== 'tamper') {
        // A valid checksum alone must not make an incompatible session valid.
        delete data.checksum;
        const digest = createHash('sha256').update(JSON.stringify(data)).digest('hex');
        if (kind === 'backup') value.sha256 = digest;
        else value.checksum = digest;
      }
      const input = JSON.stringify(value);
      invoke([kind, '--emit-json'], input, true);
      if (kind === 'backup') {
        const path = join(dir, 'invalid.json');
        writeFileSync(path, input);
        assert.throws(() => readBackup(path));
      } else {
        const target = join(dir, defect);
        mkdirSync(target);
        writeFileSync(join(target, 'rooms.json'), input);
        assert.throws(() => openStore(target));
      }
    }
  }
});
