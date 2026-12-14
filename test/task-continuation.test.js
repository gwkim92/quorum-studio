import assert from 'node:assert/strict';
import test from 'node:test';
import { resolveContinuation as resolve } from '../lib/task-continuation.js';
import { workflow } from '../scripts/workflow-test-env.mjs';
const resolveContinuation = (room, text) => resolve(room, text, workflow?.session);

const known = { id: 'search', agent: 'codex', title: '실행 기록 검색', messages: [] };
const other = { id: 'draft', agent: 'claude', title: '작업 초안 저장', messages: [] };
const recent = { taskIds: [known.id], startedAt: '2026-12-02T01:00:00Z' };
const request = '아까 하던 거 이어서 해';

test('one recent session is reused through an intervening group discussion', () => {
  const room = { tasks: [known, other], history: [recent], run: { taskIds: [], startedAt: '2026-12-02T01:04:00Z' } };
  assert.deepEqual(resolveContinuation(room, request), { mode: 'work', taskIds: [known.id], ambiguous: false });
  assert.deepEqual(resolveContinuation(room, '@클로 아까 하던 거 이어서 해'), { mode: 'work', taskIds: [other.id], ambiguous: false });
  assert.deepEqual(resolveContinuation(room, '아까 작업 초안 저장 이어서 설명해줘'), { mode: 'discuss', taskIds: [other.id], ambiguous: false });
  assert.equal(resolveContinuation(room, '아까 하던 거 이어서 해. 새 작업을 만들지 마.').ambiguous, false);
});

test('parallel assignments and conflicting references require a choice', () => {
  const room = { tasks: [known, other], history: [{ ...recent, taskIds: ['search', 'draft'] }] };
  assert.deepEqual(resolveContinuation(room, request), { mode: 'work', taskIds: ['search', 'draft'], ambiguous: true });
  assert.equal(resolveContinuation(room, '@클로 실행 기록 검색을 이어서 해').ambiguous, true);
  assert.equal(resolveContinuation(room, '“파일 업로드” 작업을 이어서 해').ambiguous, true);
  assert.deepEqual(resolveContinuation({ tasks: [] }, request), { mode: 'work', taskIds: [], ambiguous: true });
});

test('the last direct work conversation resolves a previous multi-task ambiguity', () => {
  const room = {
    tasks: [known, { ...other, messages: [{ author: 'user', at: '2026-12-02T01:30:00Z' }] }],
    history: [{ ...recent, taskIds: [known.id, other.id] }],
  };
  assert.deepEqual(resolveContinuation(room, request), { mode: 'work', taskIds: [other.id], ambiguous: false });
});

test('following up on a shared discussion stays in the room', () => {
  assert.equal(resolveContinuation({ tasks: [], run: { mode: 'discuss' } }, request), null);
  const room = { tasks: [known, other], history: [recent], run: { mode: 'discuss' } };
  assert.equal(resolveContinuation(room, '아까 하던 논의를 이어서 해 줘'), null);
  assert.equal(resolveContinuation(room, '아까 질문 이어서 논의해 줘'), null);
  assert.deepEqual(resolveContinuation(room, request), { mode: 'work', taskIds: [known.id], ambiguous: false });
});

test('quoted examples, negative instructions and unrelated discussion stay in the room', () => {
  const room = { tasks: [known, other], run: recent };
  for (const text of [
    '‘아까 하던 거 이어서 해’라는 문구를 보여줘',
    '아까 하던 거 이어서 하지 마',
    '기존 작업은 이어서 하지 말고 처음부터 시작해',
    '두 번째 항목도 이어서 설명해줘',
    '이전 작업 내용을 참고해서 회의록을 써 줘',
    '왜 테스트가 계속하면 실패할 수 있다는 거야?',
    '서버마저 오류가 나',
    '계속 진행 상황이 어떤지 궁금해',
  ]) assert.equal(resolveContinuation(room, text), null, text);
});
