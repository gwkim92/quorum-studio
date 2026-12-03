// Phase 4 4단계: 공용 채팅의 참여자 의견을 진행자 결론 앞에 모으는 순수 판단.
import assert from 'node:assert/strict';
import test from 'node:test';
import { opinionGroups, opinionSummary } from '../public/feed-groups.js';

const names = { anti: '안티', claude: '클로', codex: '코덱' };
const nameOf = author => names[author];
const user = (id, runId) => ({ id, author: 'user', text: '요청', ...(runId && { runId }) });
const lead = (id, runId, extra = {}) => ({ id, author: 'codex', text: '진행자', coordinator: true, ...(runId && { runId }), ...extra });
const opinion = (id, author, runId, extra = {}) => ({ id, author, text: '의견', opinion: true, ...(runId && { runId }), ...extra });
const shape = ({ units }, entries) => units.map(unit => (unit.kind === 'group'
  ? ['group', unit.runId, unit.indexes.map(index => entries[index].id)]
  : entries[unit.index].id));

test('결론이 있는 실행은 의견을 결론 바로 앞의 접힌 묶음으로 모으고, 진행자의 중간 메시지는 그대로 둔다', () => {
  const entries = [
    user('u', 'r1'), lead('mid', 'r1'), opinion('a', 'anti', 'r1'), opinion('c', 'claude', 'r1'),
    { id: 's', author: 'system', text: '안내', runId: 'r1' }, opinion('a2', 'anti', 'r1'), lead('end', 'r1'),
  ];
  const result = opinionGroups(entries);
  assert.deepEqual(shape(result, entries), ['u', 'mid', 's', ['group', 'r1', ['a', 'c', 'a2']], 'end']);
  const group = result.groups.get('r1');
  assert.equal(group.concluded, true);
  assert.equal(group.running, false);
  assert.equal(group.defaultOpen, false, '끝난 실행은 기본으로 접는다');
  assert.deepEqual(group.authors, ['anti', 'claude']);
  assert.equal(opinionSummary(group, nameOf), '참여자 의견 3건 · 안티, 클로');
});

test('진행 중인 실행은 결론 전에도 첫 의견 자리에 펼친 묶음으로 모으고, 결론이 와도 진행 중이면 펼쳐 둔다', () => {
  const before = [user('u', 'r1'), lead('mid', 'r1'), opinion('a', 'anti', 'r1'), opinion('c', 'claude', 'r1')];
  const waiting = opinionGroups(before, { activeRunId: 'r1' });
  assert.deepEqual(shape(waiting, before), ['u', 'mid', ['group', 'r1', ['a', 'c']]]);
  assert.equal(waiting.groups.get('r1').defaultOpen, true);
  assert.equal(waiting.groups.get('r1').concluded, false);

  const streaming = [...before, lead('end', 'r1', { pending: true })];
  const live = opinionGroups(streaming, { activeRunId: 'r1' });
  assert.deepEqual(shape(live, streaming), ['u', 'mid', ['group', 'r1', ['a', 'c']], 'end']);
  assert.equal(live.groups.get('r1').defaultOpen, true, '결론을 쓰는 중에도 진행 중이면 펼친다');

  const done = opinionGroups(streaming.map(item => ({ ...item, pending: false })));
  assert.equal(done.groups.get('r1').defaultOpen, false, '실행이 끝나면 접는다');
});

test('계획·작업 모드: 첫 의견(propose)은 배정 메시지 앞에 모으고, 배정이 끝나면 실행이 이어져도 접는다', () => {
  // 서버는 propose 메시지에 opinion, assign 메시지에 coordinator를 남깁니다. 배정 뒤 하위 작업 결과는 taskId가 붙어 묶음 밖에 남습니다.
  const entries = [
    user('u', 'w1'), opinion('pa', 'anti', 'w1'), opinion('pc', 'claude', 'w1'), opinion('pd', 'codex', 'w1'),
    lead('assign', 'w1', { pending: true }),
  ];
  const assigning = opinionGroups(entries, { activeRunId: 'w1' });
  assert.deepEqual(shape(assigning, entries), ['u', ['group', 'w1', ['pa', 'pc', 'pd']], 'assign']);
  assert.equal(assigning.groups.get('w1').defaultOpen, true, '배정을 쓰는 중에는 펼친다');

  const working = [...entries.slice(0, -1), lead('assign', 'w1'), { id: 't', author: 'claude', text: '결과', runId: 'w1', taskId: 't1' }];
  const afterAssign = opinionGroups(working, { activeRunId: 'w1' });
  assert.deepEqual(shape(afterAssign, working), ['u', ['group', 'w1', ['pa', 'pc', 'pd']], 'assign', 't']);
  assert.equal(afterAssign.groups.get('w1').running, true);
  assert.equal(afterAssign.groups.get('w1').defaultOpen, false, '배정이 끝나면 하위 작업이 진행 중이어도 접는다');

  const failedAssign = [...entries.slice(0, -1), lead('assign', 'w1', { error: true })];
  assert.deepEqual(shape(opinionGroups(failedAssign), failedAssign), ['u', 'pa', 'pc', 'pd', 'assign'], '배정이 실패하면 묶지 않는다');
  const onlyProposals = entries.slice(0, -1);
  assert.deepEqual(shape(opinionGroups(onlyProposals), onlyProposals), ['u', 'pa', 'pc', 'pd'], '첫 의견만 있고 끝난 실행은 묶지 않는다');
});

test('결론 없이 끝난 실행(직접 부른 답, 실패한 결론, 중단)은 접지 않는다', () => {
  const direct = [user('u', 'r1'), { id: 'd', author: 'claude', text: '직접 답', runId: 'r1' }];
  assert.deepEqual(shape(opinionGroups(direct), direct), ['u', 'd']);

  const failedLead = [user('u', 'r2'), lead('mid', 'r2'), opinion('a', 'anti', 'r2'), lead('end', 'r2', { error: true })];
  assert.deepEqual(shape(opinionGroups(failedLead), failedLead), ['u', 'mid', 'a', 'end'], '의견보다 앞선 중간 메시지는 결론이 아니다');

  const stopped = [user('u', 'r3'), opinion('a', 'anti', 'r3'), lead('end', 'r3', { interrupted: true })];
  assert.deepEqual(shape(opinionGroups(stopped), stopped), ['u', 'a', 'end']);
});

test('실패한 의견은 요약에 실패 건수를 덧붙인다', () => {
  const entries = [
    user('u', 'r1'), opinion('a', 'anti', 'r1', { error: true, failure: { kind: 'connection', retryable: false } }),
    opinion('c', 'claude', 'r1'), lead('end', 'r1'),
  ];
  const group = opinionGroups(entries).groups.get('r1');
  assert.equal(group.failed, 1);
  assert.equal(opinionSummary(group, nameOf), '참여자 의견 2건 · 실패 1건 · 안티, 클로');
  assert.equal(opinionSummary({ ...group, authors: [] }), '참여자 의견 2건 · 실패 1건');
});

test('runId가 없는 예전 메시지, 하위 작업 결과, 사용자·시스템·진행자 메시지는 의견으로 보지 않는다', () => {
  const entries = [
    user('u'), opinion('old', 'anti'), { id: 'plain', author: 'claude', text: '예전 의견', runId: 'r1' },
    opinion('task', 'claude', 'r1', { taskId: 't1' }), opinion('self', 'codex', 'r1', { coordinator: true }),
    { id: 'sys', author: 'system', text: '안내', opinion: true, runId: 'r1' }, { id: 'me', author: 'user', text: '나', opinion: true, runId: 'r1' },
    lead('end', 'r1'),
  ];
  const result = opinionGroups(entries);
  assert.equal(result.groups.size, 0);
  assert.deepEqual(shape(result, entries), entries.map(item => item.id));
});

test('실행마다 따로 모으고, 다른 실행의 결론으로 묶지 않는다', () => {
  const entries = [
    user('u1', 'r1'), opinion('a1', 'anti', 'r1'), lead('end1', 'r1'),
    user('u2', 'r2'), opinion('c2', 'claude', 'r2'), lead('end2', 'r2', { error: true }),
    user('u3', 'r3'), opinion('a3', 'anti', 'r3'), lead('other', 'r9'),
  ];
  const result = opinionGroups(entries);
  assert.deepEqual(shape(result, entries), [
    'u1', ['group', 'r1', ['a1']], 'end1', 'u2', 'c2', 'end2', 'u3', 'a3', 'other',
  ], '다른 실행의 진행자 메시지는 r3의 결론이 아니다');
  assert.equal(opinionGroups([]).units.length, 0);
  assert.equal(opinionGroups(undefined).units.length, 0);
});

test('형식을 읽지 못한 진행자 메시지(unparsed)는 결론이 아니므로 의견을 접지 않고, 표시가 없는 예전 메시지는 지금처럼 접는다', () => {
  const entries = [user('u', 'w1'), opinion('pa', 'anti', 'w1'), opinion('pc', 'claude', 'w1'), lead('assign', 'w1', { unparsed: true }),
    { id: 's', author: 'system', text: '담당 배정을 읽지 못했습니다.', runId: 'w1' }];
  assert.deepEqual(shape(opinionGroups(entries), entries), ['u', 'pa', 'pc', 'assign', 's']);
  const running = opinionGroups(entries, { activeRunId: 'w1' });
  assert.equal(running.groups.get('w1').defaultOpen, true, '실행이 이어지는 동안에도 펼쳐 둔다');
  assert.equal(running.groups.get('w1').conclusion, -1);

  const legacy = entries.map(({ unparsed, ...item }) => item);
  const old = opinionGroups(legacy);
  assert.deepEqual(shape(old, legacy), ['u', ['group', 'w1', ['pa', 'pc']], 'assign', 's']);
  assert.equal(old.groups.get('w1').conclusion, 3, '묶음은 연결된 결론의 index를 알려 준다');
});
