// 결과(outcome)를 보내지 않는 호스트의 실패한 실행에 에이전트가 보고한 까닭을 붙입니다. 결과 카드의 한 줄로만 보입니다.
import assert from 'node:assert/strict';
import test from 'node:test';
import { failureKind, isBlockedFailure, reportedCause } from '../public/ui-format.js';

const run = { id: 'now', status: 'error', error: 'REVIEW_BLOCKED' };
const step = { author: 'anti', stepId: 'review', runId: run.id };
const reply = { ...step, taskStatus: 'unverified', text:
  '검토 보류. `example.test.mjs` 파일을 읽는 중 dataless 오류 (Resource deadlock avoided). Git mmap failed. SOURCE_NOT_STABLE' };
const notice = { ...step, error: true, text: '검토 결과를 확인하세요. (REVIEW_BLOCKED)', failure: { kind: 'unknown', retryable: true } };

test('a legacy review failure names the unreadable file without changing retry or status', () => {
  const entries = [reply, notice];
  const saved = structuredClone(entries);
  assert.match(reportedCause(entries, run), /^example\.test\.mjs · 이 기기에 파일 내용이 없어/);
  assert.deepEqual(entries, saved);
  assert.equal(failureKind(notice), 'unknown');
  assert.equal(isBlockedFailure(notice), false);
});

test('an explicitly reported task blocker takes precedence over secondary issues and strips unrelated prose', () => {
  const task = { author: 'codex', taskId: 'id', runId: run.id, stepId: 'execute' };
  const report = { ...task, taskStatus: 'blocked', text: '작업 보고\n\n**남은 차단 조건**은 세션 복원 문제와 실행 시간 초과입니다. 자료 보관은 dataless, mmap failed.\nQUORUM_MEDIA local.png' };
  const error = { ...task, error: true, failure: { code: 'TASK_BLOCKED', kind: 'external', retryable: false } };
  assert.equal(reportedCause([report, error], { ...run, status: 'blocked', error: 'TASK_BLOCKED' }), '세션 복원 문제와 실행 시간 초과입니다.');
  assert.equal(error.failure.retryable, false);
});

test('same author, run, task and step are required and a reply cannot be consumed twice', () => {
  for (const change of [{ runId: 'old' }, { stepId: 'write' }, { taskId: 'other' }, { author: 'claude' },
    { author: 'system' }, { author: 'user' }, { pending: true }, { interrupted: true }, { taskStatus: 'done' }]) {
    assert.equal(reportedCause([{ ...reply, ...change }, notice], run), '', JSON.stringify(change));
  }
  assert.equal(reportedCause([reply, { ...reply, taskStatus: 'done' }, notice], run), '');
  assert.equal(reportedCause([reply, notice, { ...notice }], run), '');
  for (const change of [{ id: 'later' }, { status: 'running' }, { status: 'done' }, { error: 'TIMEOUT' }]) {
    assert.equal(reportedCause([reply, notice], { ...run, ...change }), '', JSON.stringify(change));
  }
});

test('concurrent steps use the matching report even with interleaved errors', () => {
  const other = { ...reply, stepId: 'other', text: 'SKIPPED_TESTS' };
  const otherNotice = { ...notice, stepId: 'other' };
  assert.match(reportedCause([reply, other, notice, otherNotice], run), /건너뛴/);
  assert.match(reportedCause([reply, other, otherNotice, notice], run), /example\.test\.mjs/);
});

test('an explicit host reason works without any report, source instability alone does not imply missing files', () => {
  assert.match(reportedCause([notice], { ...run, reviewStop: 'source_unreadable' }), /읽지 못했/);
  assert.match(reportedCause([notice], { ...run, verification: { reason: 'SOURCE_NOT_STABLE' } }), /같은 소스/);
  assert.equal(reportedCause([notice], run), '');
});

test('plain chat, sensitive text and instructions are not promoted to a cause', () => {
  assert.equal(reportedCause([reply, { ...notice, error: false }], run), '');
  for (const text of ['보류 사유: api_key=secret', 'Blocked by: https://local.test', 'Blocker: <img>', '실패 원인: QUORUM_MEDIA path']) {
    assert.equal(reportedCause([{ ...reply, text }, notice], run), '', text);
  }
  assert.equal(reportedCause([{ ...reply, text: 'Blocker: ' + 'x'.repeat(250) }, notice], run).length, 140);
});

test('a precise host decision is not replaced by other problems mentioned in the report', () => {
  assert.equal(reportedCause([reply, notice], { ...run, reviewStop: 'browser' }), '');
});
