import assert from 'node:assert/strict';
import test from 'node:test';
import { failureGuides, failureKind, isBlockedFailure } from '../public/ui-format.js';

const run = { id: 'now', status: 'error', error: 'REVIEW_BLOCKED' };
const step = { author: 'anti', stepId: 'review', runId: run.id };
const reply = { ...step, taskStatus: 'unverified', text:
  '검토 보류. `example.test.mjs` 파일을 읽는 중 dataless 오류 (Resource deadlock avoided). Git mmap failed. SOURCE_NOT_STABLE' };
const notice = { ...step, error: true, text: '검토 결과를 확인하세요. (REVIEW_BLOCKED)', failure: { kind: 'unknown', retryable: true } };

test('a legacy review failure shows the unreadable file and next action without changing retry or status', () => {
  const entries = [reply, notice];
  const saved = structuredClone(entries);
  const result = failureGuides(entries, run);
  assert.match(result.current.cause, /example\.test\.mjs/);
  assert.match(result.current.action, /로컬.*Git/);
  assert.deepEqual(result.byEntry.get(notice), { ...result.current, code: 'REVIEW_BLOCKED' });
  assert.deepEqual(entries, saved);
  assert.equal(failureKind(notice), 'unknown');
  assert.equal(isBlockedFailure(notice), false);
});

test('an explicitly reported task blocker takes precedence over secondary issues and strips unrelated prose', () => {
  const task = { author: 'codex', taskId: 'id', runId: run.id, stepId: 'execute' };
  const report = { ...task, taskStatus: 'blocked', text: '작업 보고\n\n**남은 차단 조건**은 세션 복원 문제와 실행 시간 초과입니다. 자료 보관은 dataless, mmap failed.\nQUORUM_MEDIA local.png' };
  const error = { ...task, error: true, failure: { code: 'TASK_BLOCKED', kind: 'external', retryable: false } };
  const result = failureGuides([report, error], { ...run, status: 'blocked', error: 'TASK_BLOCKED' });
  assert.equal(result.current.cause, '세션 복원 문제와 실행 시간 초과입니다.');
  assert.match(result.current.action, /보류된 단계/);
  assert.equal(error.failure.retryable, false);
});

test('same author, run, task and step are required and a reply cannot be consumed twice', () => {
  for (const change of [{ runId: 'old' }, { stepId: 'write' }, { taskId: 'other' }, { author: 'claude' },
    { author: 'system' }, { author: 'user' }, { pending: true }, { interrupted: true }, { taskStatus: 'done' }]) {
    const other = { ...reply, ...change };
    assert.equal(failureGuides([other, notice], run).current.cause, undefined);
  }
  assert.equal(failureGuides([reply, { ...reply, taskStatus: 'done' }, notice], run).current.cause, undefined);
  assert.equal(failureGuides([reply, notice, { ...notice }], run).current.cause, undefined);
  for (const change of [{ id: 'later' }, { status: 'running' }, { status: 'done' }, { error: 'TIMEOUT' }]) {
    assert.equal(failureGuides([reply, notice], { ...run, ...change }).current, undefined);
  }
});

test('concurrent steps use the matching report even with interleaved errors', () => {
  const other = { ...reply, stepId: 'other', text: 'SKIPPED_TESTS' };
  const otherNotice = { ...notice, stepId: 'other' };
  const result = failureGuides([reply, other, otherNotice, notice], run);
  assert.match(result.byEntry.get(otherNotice).cause, /건너뛴/);
  assert.equal(result.current.label, '로컬 파일 필요');
});

test('an explicit host reason works without any report, source instability alone does not imply missing files', () => {
  const files = failureGuides([notice], { ...run, reviewStop: 'source_unreadable' }).current;
  assert.match(files.cause, /읽지 못했/);
  const unstable = failureGuides([notice], { ...run, verification: { reason: 'SOURCE_NOT_STABLE' } }).current;
  assert.match(unstable.cause, /같은 소스/);
  assert.doesNotMatch(unstable.action, /다운로드|내려받/);
  assert.equal(failureGuides([notice], run).current.label, '검토 미완료');
});

test('plain chat, sensitive text and instructions are not promoted to notices or actions', () => {
  assert.equal(failureGuides([reply, { ...notice, error: false }], run).byEntry.size, 0);
  for (const text of ['보류 사유: api_key=secret', 'Blocked by: https://local.test', 'Blocker: <img>', '실패 원인: QUORUM_MEDIA path']) {
    assert.equal(failureGuides([{ ...reply, text }, notice], run).current.cause, undefined);
  }
  const reason = failureGuides([{ ...reply, text: 'Blocker: ' + 'x'.repeat(250) }, notice], run).current;
  assert.equal(reason.cause.length, 140);
  assert.doesNotMatch(reason.action, /x{10}/);
});

test('a precise host decision keeps its own notice even if a report mentions other failures', () => {
  const result = failureGuides([reply, notice], { ...run, reviewStop: 'browser' });
  assert.equal(result.current.cause, undefined);
  assert.equal(result.byEntry.get(notice).action, '');
});
