// Phase 4 4단계: 공용 채팅의 참여자 의견을 진행자 결론 앞에 모으는 순수 판단.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import {
  opinionGroups, opinionPreview, opinionSummary, retryGroups, retryNoteText, retrySummary, splitFailureText, withRetryGroups,
} from '../public/feed-groups.js';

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
  assert.equal(opinionSummary(group, nameOf), '에이전트 의견 3건 · 안티, 클로');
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
  assert.equal(opinionSummary(group, nameOf), '에이전트 의견 2건 · 실패 1건 · 안티, 클로');
  assert.equal(opinionSummary({ ...group, authors: [] }), '에이전트 의견 2건 · 실패 1건');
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

test('재시도 중과 결론 후 모두 같은 요청에서 완료된 의견만 모으고 실행 ID를 보존한다', () => {
  const lineage = { lineageId: 'request' };
  const entries = [
    opinion('other', 'anti', 'old', { lineageId: 'other' }),
    opinion('a', 'claude', 'first', lineage),
    opinion('failed', 'anti', 'first', { ...lineage, error: true }),
    opinion('partial', 'anti', 'first', { ...lineage, interrupted: true }),
    opinion('b', 'anti', 'second', lineage),
    lead('unrelated', 'other-run', { lineageId: 'other' }),
  ];
  const live = opinionGroups(entries, { activeRunId: 'third', activeLineageId: 'request' });
  assert.deepEqual(live.groups.get('third')?.indexes, [1, 4]);
  assert.equal(live.groups.get('third').defaultOpen, true);
  const done = [...entries, lead('end', 'third', lineage)];
  const result = opinionGroups(done);
  assert.deepEqual(shape(result, done), [
    'failed', 'partial', ['group', 'other-run', ['other']], 'unrelated',
    ['group', 'third', ['a', 'b']], 'end',
  ]);
  assert.equal(result.groups.get('third').defaultOpen, false);
  assert.equal(entries[1].runId, 'first');
  assert.equal(opinionGroups([entries[1], lead('legacy', 'request')]).groups.size, 0);
  const mixed = [entries[1], lead('legacy', 'first')];
  assert.deepEqual(opinionGroups(mixed).groups.get('first').indexes, [0]);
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

// Phase 5 G4: 이미 다시 시도한 실패를 한 줄로 접는 판단과 실패 글 나누기.
const fail = (id, extra = {}) => ({ id, author: 'codex', text: '실패', error: true, failure: { kind: 'timeout', retryable: false }, ...extra });
const stop = (id, extra = {}) => ({ id, author: 'claude', text: '받은 내용\n\n요청을 중단했습니다.', interrupted: true, failure: { kind: 'stopped', retryable: false }, ...extra });
test('Rust 재시도는 이전 실행의 실패만 접고 예전 안내 문구도 인식한다', () => {
  for (const text of [
    '이전 결과를 유지하고 남은 단계부터 다시 시작합니다.',
    '사용 한도가 회복되어 중단된 단계부터 이어갑니다.',
    '사용 한도가 회복되어 전송하지 못한 요청을 시작합니다.',
  ]) {
    const entries = [fail('a'), { author: 'system', text }, fail('b')];
    assert.deepEqual(retryGroups(entries).groups[0].indexes, [0, 1]);
  }
  const entries = [fail('a', { runId: 'old' }), fail('b', { runId: 'other' }),
    { author: 'system', retryOf: 'old', text: '재시도' }, reply('ok')];
  assert.deepEqual(retryGroups(entries).groups[0].indexes, [0, 2]);
});

const retry = id => ({ id, author: 'system', text: retryNoteText });
const reply = id => ({ id, author: 'codex', text: '답변' });
const unitShape = (units, entries) => units.map(unit => (unit.kind === 'retries'
  ? ['retries', unit.attempts, unit.indexes.map(index => entries[index].id)]
  : unit.kind === 'group' ? ['group', unit.runId] : entries[unit.index].id));
const entryUnits = entries => entries.map((_, index) => ({ kind: 'entry', index }));

test('다시 시도 알림 앞의 실패와 그 알림을 한 줄로 접고, 마지막 시도의 결과는 접지 않는다', () => {
  const entries = [user('u1'), fail('f1'), retry('s1'), reply('ok'), user('u2'), fail('f2'), retry('s2'), fail('f3'), retry('s3'), fail('f4', { failure: { kind: 'timeout', retryable: true } })];
  const result = retryGroups(entries);
  assert.equal(result.groups.length, 2);
  assert.deepEqual(unitShape(withRetryGroups(entryUnits(entries), result), entries), [
    'u1', ['retries', 1, ['f1', 's1']], 'ok',
    'u2', ['retries', 2, ['f2', 's2', 'f3', 's3']], 'f4',
  ]);
  assert.equal(retrySummary(result.groups[0]), '이전 시도 1건 실패');
  assert.equal(retrySummary(result.groups[1]), '이전 시도 2건 실패');
  assert.equal(result.groups[1].key, 'retry:f2', '묶음 key는 처음 접힌 메시지 id로 정해 다시 그려도 같다');
});

test('다시 시도하지 않은 실패, 성공한 응답, 사용자 메시지 뒤의 다른 요청은 접지 않는다', () => {
  const entries = [user('u1'), reply('a'), fail('f1'), user('u2'), retry('s-late'), reply('b')];
  const result = retryGroups(entries);
  assert.equal(result.groups.length, 0, '사용자 메시지가 구간을 나누므로 앞 요청의 실패는 다음 요청의 다시 시도 알림과 묶이지 않는다');
  assert.equal(withRetryGroups(entryUnits(entries), result).length, entries.length);

  const mixed = [user('u'), reply('ok-opinion'), fail('f'), retry('s'), reply('end')];
  assert.deepEqual(unitShape(withRetryGroups(entryUnits(mixed), retryGroups(mixed)), mixed), ['u', 'ok-opinion', ['retries', 1, ['f', 's']], 'end']);
  assert.equal(retryGroups([]).groups.length, 0);
  assert.equal(retryGroups(undefined).groups.length, 0);
  assert.equal(retryGroups([user('u'), { ...fail('p'), pending: true }, retry('s')]).groups.length, 0, '아직 답하는 중인 메시지는 실패가 아니다');
});

test('사용자가 멈춘 응답만 다시 시도했으면 중단으로 적고, 의견 묶음에 든 메시지는 건드리지 않는다', () => {
  const stopped = [user('u'), stop('st'), retry('s'), reply('end')];
  const group = retryGroups(stopped).groups[0];
  assert.equal(group.stopped, true);
  assert.equal(retrySummary(group), '이전 시도 1건 중단');

  const entries = [user('u', 'r1'), opinion('op', 'anti', 'r1', { error: true, failure: { kind: 'timeout', retryable: false } }), fail('lead-fail', { runId: 'r1' }), retry('s'), lead('end', 'r2')];
  const result = retryGroups(entries, { skip: new Map([[1, 'r1']]) });
  assert.deepEqual(result.groups[0].indexes.map(index => entries[index].id), ['lead-fail', 's'], '의견 묶음에 든 실패 의견은 이전 시도 묶음으로 옮기지 않는다');
  assert.deepEqual(retryGroups(entries).groups[0].indexes.map(index => entries[index].id), ['op', 'lead-fail', 's'], '묶음이 없는 실패 의견은 함께 접는다');
});

test('실패한 응답의 글은 받은 내용(본문)과 오류·중단 문구(안내)로 나눈다', () => {
  assert.deepEqual(splitFailureText(fail('a', { text: '테스트 12건 중 8건\n\n- 항목\n\n응답 제한 시간(10분)을 넘겼습니다.' })),
    { body: '테스트 12건 중 8건\n\n- 항목', notice: '응답 제한 시간(10분)을 넘겼습니다.' });
  assert.deepEqual(splitFailureText(fail('b', { text: 'Codex CLI를 실행하지 못했습니다.' })), { body: '', notice: 'Codex CLI를 실행하지 못했습니다.' });
  assert.deepEqual(splitFailureText(stop('c')), { body: '받은 내용', notice: '요청을 중단했습니다.' });
  assert.deepEqual(splitFailureText(reply('d')), { body: '답변', notice: '' }, '실패가 아니면 글 전체가 본문');
  assert.deepEqual(splitFailureText({ ...fail('e'), pending: true, text: '쓰는 중\n\n둘째 문단' }), { body: '쓰는 중\n\n둘째 문단', notice: '' });
});

test('다시 시도 알림 문구는 서버가 남기는 문구와 같다', () => {
  const server = readFileSync(new URL('../lib/collaboration.js', import.meta.url), 'utf8');
  assert.ok(server.includes(`note('system', '${retryNoteText}')`), 'lib/collaboration.js의 다시 시도 알림 문구가 바뀌면 화면의 묶음 판단도 함께 고쳐야 한다');
});

test('opinionPreview: 오류가 아닌 참여자 의견의 첫 줄을 한 줄 미리보기로 만든다', () => {
  const entries = [
    user('u', 'r1'),
    opinion('a', 'anti', 'r1', { text: '## 화면 동선 점검\n상세 내용' }),
    opinion('b', 'claude', 'r1', { error: true, text: '실패 메시지' }),
    opinion('c', 'codex', 'r1', { text: '- API 응답 코드 정리 필요' }),
    lead('end', 'r1'),
  ];
  const group = opinionGroups(entries).groups.get('r1');
  assert.equal(opinionPreview(entries, group, nameOf), '안티: 화면 동선 점검 · 코덱: API 응답 코드 정리 필요');
  assert.equal(opinionPreview(entries, { indexes: [2] }, nameOf), '');
});
