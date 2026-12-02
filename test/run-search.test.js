import assert from 'node:assert/strict';
import test from 'node:test';
import { MAX_PATHS, MAX_QUERY, MAX_REQUEST, MAX_RESULTS, searchMessages, searchQuery, searchRuns } from '../lib/run-search.js';

const run = (id, request, startedAt, paths = [], extra = {}) => ({
  id, request, startedAt, status: 'done', mode: 'work',
  changes: { kind: 'git', files: paths.map(path => ({ path, before: '', after: ' M' })) },
  ...extra,
});

const rooms = () => [
  { id: 'room-a', name: '디자인 방', history: [run('run-a1', '로그인 화면 고치기', '2026-11-01T10:00:00.000Z', ['public/login.css'])] },
  { id: 'room-b', name: 'Server Room', history: [
    run('run-b1', '로그인 화면 고치기', '2026-11-02T10:00:00.000Z', ['server.js', 'lib/Auth.js']),
    run('run-b2', '문서 정리', '2026-10-01T10:00:00.000Z'),
  ] },
  { id: 'legacy', name: '옛 방' },
  { id: 'legacy-2', name: '옛 방 2', history: [{ id: 'old-run', request: '로그인 화면 고치기 예전 기록' }] },
];

test('같은 문구는 각 방의 정확한 방·실행 id로 최신순 검색된다', () => {
  const { results } = searchRuns(rooms(), '  로그인   화면 ');
  assert.deepEqual(results.map(item => [item.roomId, item.runId]), [
    ['room-b', 'run-b1'], ['room-a', 'run-a1'], ['legacy-2', 'old-run'],
  ]);
  assert.deepEqual(Object.keys(results[0]).sort(), ['matchedPaths', 'mode', 'request', 'roomId', 'roomName', 'runId', 'startedAt', 'status'].sort());
  assert.equal(results[0].roomName, 'Server Room');
  assert.deepEqual(results[0].matchedPaths, []);
  assert.equal(results[2].status, '');
});

test('변경 파일명은 대소문자 없이 검색되고 일치한 경로만 돌려준다', () => {
  const { results } = searchRuns(rooms(), 'AUTH');
  assert.equal(results.length, 1);
  assert.equal(results[0].runId, 'run-b1');
  assert.deepEqual(results[0].matchedPaths, ['lib/Auth.js']);
  assert.equal(searchRuns(rooms(), 'server room').results.length, 2);
});

test('한글 NFD 입력도 NFC 기록과 일치한다', () => {
  assert.equal(searchRuns(rooms(), '디자인'.normalize('NFD')).results[0]?.runId, 'run-a1');
});

test('빈 검색과 잘못된 입력은 빈 결과이며 기록을 바꾸지 않는다', () => {
  const data = rooms();
  const before = JSON.stringify(data);
  for (const q of ['', '   ', null, undefined, 42]) assert.deepEqual(searchRuns(data, q), { results: [] });
  assert.deepEqual(searchRuns(undefined, '로그인'), { results: [] });
  searchRuns(data, '로그인');
  assert.equal(JSON.stringify(data), before);
});

test('검색어, 본문, 경로, 결과 수를 제한한다', () => {
  assert.equal(Array.from(searchQuery('가'.repeat(500))).length, MAX_QUERY);
  const paths = Array.from({ length: 12 }, (_, i) => `src/match-${i}.js`);
  const history = Array.from({ length: 40 }, (_, i) =>
    run(`r${i}`, 'match ' + 'x'.repeat(1000), new Date(Date.UTC(2026, 0, 1, 0, i)).toISOString(), paths));
  const { results } = searchRuns([{ id: 'big', name: 'big', history }], 'MATCH');
  assert.equal(results.length, MAX_RESULTS);
  assert.equal(results[0].runId, 'r39');
  assert.ok(Array.from(results[0].request).length <= MAX_REQUEST);
  assert.equal(results[0].matchedPaths.length, MAX_PATHS);
});

test('searchMessages는 여러 방의 일반 대화 메시지를 최신순으로 찾고 시스템·오류 메시지는 제외한다', () => {
  const data = [
    {
      id: 'r1', name: '알파',
      messages: [
        { id: 'm1', author: 'user', text: '결제 웹훅 검증 추가', at: '2026-12-01T10:00:00.000Z' },
        { id: 'm2', author: 'system', text: '결제 웹훅 시스템 안내', at: '2026-12-02T10:00:00.000Z' },
        { id: 'm3', author: 'codex', text: '결제 웹훅 오류', error: true, at: '2026-12-02T11:00:00.000Z' },
      ],
    },
    {
      id: 'r2', name: '베타',
      messages: [
        { id: 'm4', author: 'claude', text: '결제 웹훅 테스트 통과', at: '2026-12-02T09:00:00.000Z' },
      ],
    },
  ];
  const { results } = searchMessages(data, '웹훅');
  assert.deepEqual(results.map(item => [item.roomId, item.messageId]), [['r2', 'm4'], ['r1', 'm1']]);
});

test('searchMessages 조각은 마크다운 기호를 걷어내고 일치한 위치를 포함한다', () => {
  const long = '**앞부분** 설명입니다. '.repeat(40) + '`결제` **웹훅**을 [검증](file:///a/(b)/c.ts#L1)했습니다. ' + '뒷부분 '.repeat(80);
  const data = [{
    id: 'r1', name: '알파',
    messages: [{ id: 'm1', author: 'codex', text: long, at: '2026-12-01T10:00:00.000Z' }],
  }];
  const [result] = searchMessages(data, '웹훅'.normalize('NFD')).results;
  assert.ok(result.text.includes('결제 웹훅을 검증했습니다.'), result.text);
  assert.doesNotMatch(result.text, /\*\*|`|\]\(/u);
  assert.ok(result.text.startsWith('…') && result.text.endsWith('…'));
  assert.ok(Array.from(result.text).length <= MAX_REQUEST);
});
