import test from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { clampDays, computeRunMetrics, localDateKey, runAgents } from '../lib/run-metrics.js';
import {
  actionLabel, agentTasksParts, causeRows, causesNote, chartScaleMax, completionSummary, dayBarSegments, failureKindLabel, loadFailureCause, minutesText,
  reasonLabel, runStatusLabels, statusCountsText, withHeldRuns,
} from '../public/metrics-ui.js';

// 2026-12-11 15:00 서버 로컬 시간을 "지금"으로 둡니다.
const now = new Date(2026, 11, 11, 15, 0, 0).getTime();
const at = (day, hour = 10, minute = 0) => new Date(2026, 11, day, hour, minute, 0).toISOString();
const run = (id, status, day, extra = {}) => ({
  id, status, mode: 'work', startedAt: at(day), endedAt: at(day, 10, 6), agents: { claude: '응답 완료' }, taskIds: [], ...extra,
});
const room = (id, history, extra = {}) => ({ id, name: id, messages: [], tasks: [], history, ...extra });

test('empty or malformed input yields zero totals and one byDay row per day', () => {
  for (const input of [undefined, null, [], [null, 'x', { id: 'r' }], [room('r', 'not-array')]]) {
    const metrics = computeRunMetrics(input, { now });
    assert.equal(metrics.days, 14);
    assert.equal(metrics.byDay.length, 14);
    assert.equal(metrics.totals.runs, 0);
    assert.equal(metrics.totals.completionRate, null);
    assert.deepEqual(metrics.causes, []);
    assert.deepEqual(metrics.byAction, []);
    assert.deepEqual(metrics.byAgent, []);
    assert.equal(metrics.retries, 0);
  }
  const metrics = computeRunMetrics([], { now, days: 7 });
  assert.equal(metrics.from, '2026-12-05');
  assert.equal(metrics.to, '2026-12-11');
  assert.equal(metrics.byDay[0].date, '2026-12-05');
  assert.equal(metrics.byDay.at(-1).date, '2026-12-11');
});

test('days are clamped and default to 14', () => {
  assert.equal(clampDays(undefined), 14);
  assert.equal(clampDays('abc'), 14);
  assert.equal(clampDays('0'), 14);
  assert.equal(clampDays('-3'), 14);
  assert.equal(clampDays('30'), 30);
  assert.equal(clampDays('9999'), 90);
});

test('local date boundaries: first day starts at local midnight, the day before is excluded', () => {
  const history = [
    { ...run('before', 'done', 4), startedAt: new Date(2026, 11, 4, 23, 59, 59).toISOString() },
    { ...run('first', 'done', 5), startedAt: new Date(2026, 11, 5, 0, 0, 0).toISOString() },
    { ...run('late', 'error', 10), startedAt: new Date(2026, 11, 10, 23, 59, 0).toISOString() },
    { ...run('today', 'partial', 11), startedAt: new Date(2026, 11, 11, 0, 1, 0).toISOString() },
  ];
  const metrics = computeRunMetrics([room('r', history)], { now, days: 7 });
  assert.equal(metrics.totals.runs, 3);
  const byDate = Object.fromEntries(metrics.byDay.map(day => [day.date, day]));
  assert.equal(byDate['2026-12-05'].done, 1);
  assert.equal(byDate['2026-12-10'].error, 1);
  assert.equal(byDate['2026-12-11'].partial, 1);
  assert.equal(localDateKey(Date.parse(history[2].startedAt)), '2026-12-10');
});

test('counts statuses, completion rate, byAction median, and ignores running or unknown statuses', () => {
  const history = [
    run('a', 'done', 9, { endedAt: at(9, 10, 2) }),
    run('b', 'done', 9, { endedAt: at(9, 10, 4) }),
    run('c', 'partial', 10, { endedAt: at(10, 10, 10) }),
    run('d', 'stopped', 10, { action: 'answer', mode: 'discuss', endedAt: undefined }),
    run('e', 'running', 10),
    run('f', 'weird', 10),
  ];
  const metrics = computeRunMetrics([room('r', history)], { now });
  assert.deepEqual(
    { runs: metrics.totals.runs, done: metrics.totals.done, partial: metrics.totals.partial, stopped: metrics.totals.stopped, error: metrics.totals.error },
    { runs: 4, done: 2, partial: 1, stopped: 1, error: 0 },
  );
  assert.equal(metrics.totals.completionRate, 0.5);
  const work = metrics.byAction.find(item => item.action === 'work');
  assert.deepEqual(work, { action: 'work', runs: 3, done: 2, medianMinutes: 4 });
  const answer = metrics.byAction.find(item => item.action === 'answer');
  assert.deepEqual(answer, { action: 'answer', runs: 1, done: 0, medianMinutes: null }, 'action wins over mode; no endedAt → no duration');
});

test('demo rooms are excluded', () => {
  const metrics = computeRunMetrics([
    room('demo', [run('x', 'error', 10)], { demo: true }),
    room('real', [run('y', 'done', 10)]),
  ], { now });
  assert.equal(metrics.totals.runs, 1);
  assert.equal(metrics.totals.done, 1);
  assert.deepEqual(metrics.causes, []);
});

test('causes: old records without reason are unclassified; reason and failure.kind are grouped', () => {
  const tasks = [
    { id: 't1', agent: 'claude', status: 'blocked', blockedReason: 'permission', messages: [] },
    { id: 't2', agent: 'codex', status: 'error', messages: [{ id: 'm1', author: 'codex', text: '비밀 본문', runId: 'r2', error: true, failure: { kind: 'timeout' } }] },
    { id: 't3', agent: 'anti', status: 'done', messages: [] },
    { id: 't4', agent: 'codex', status: 'error', messages: [{ id: 'm2', author: 'codex', text: '옛 실패', runId: 'r3', error: true }] },
    { id: 't5', agent: 'claude', status: 'done', messages: [] },
  ];
  const history = [
    run('r1', 'partial', 10, { taskIds: ['t1', 't3'], taskResults: [{ id: 't1', status: 'blocked' }, { id: 't3', status: 'done' }] }),
    run('r2', 'error', 10, { taskIds: ['t2'], taskResults: [{ id: 't2', status: 'error' }] }),
    run('r3', 'error', 10, { taskIds: ['t4'], taskResults: [{ id: 't4', status: 'error' }] }),
    run('r4', 'partial', 10, { taskIds: ['t5'], taskResults: [{ id: 't5', status: 'blocked', reason: 'external' }] }),
    run('r5', 'error', 10, { mode: 'consensus', request: '비밀 요청문' }),
  ];
  const messages = [{ id: 'm3', author: 'system', text: '요청을 처리하지 못했습니다.', runId: 'r5', error: true, failure: { kind: 'connection' } }];
  const metrics = computeRunMetrics([room('r', history, { tasks, messages })], { now });
  const key = item => `${item.reason}/${item.failureKind}`;
  assert.deepEqual(metrics.causes.map(item => [key(item), item.count]).toSorted(), [
    ['external/none', 1],
    ['permission/none', 1],
    ['unclassified/connection', 1],
    ['unclassified/timeout', 1],
    ['unclassified/unclassified', 1],
  ]);
  const json = JSON.stringify(metrics);
  assert.doesNotMatch(json, /비밀|옛 실패|요청을 처리하지/u, 'no message text or request in the output');
  const codex = metrics.byAgent.find(item => item.agent === 'codex');
  assert.deepEqual(codex.tasks, { error: 2 });
  const claude = metrics.byAgent.find(item => item.agent === 'claude');
  assert.deepEqual(claude.tasks, { blocked: 2 });
  assert.equal(claude.runs, 5, 'participation comes from run.agents');
});

test('runAgents accepts the stored object form and an array form', () => {
  assert.deepEqual(runAgents({ agents: { anti: '대기 중', codex: '응답 완료' } }), ['anti', 'codex']);
  assert.deepEqual(runAgents({ agents: ['claude', 'claude', '', 3] }), ['claude']);
  assert.deepEqual(runAgents({}), []);
  const metrics = computeRunMetrics([room('r', [run('a', 'done', 10, { agents: ['anti', 'codex'] })])], { now });
  assert.deepEqual(metrics.byAgent.map(item => item.agent), ['anti', 'codex']);
});

test('retries: resume right after an unfinished run in the same room', () => {
  const history = [
    run('r1', 'partial', 9, { taskIds: ['t1'], taskResults: [{ id: 't1', status: 'blocked' }] }),
    run('r2', 'done', 9, { action: 'resume', startedAt: at(9, 11), endedAt: at(9, 12) }),
    run('r3', 'done', 9, { action: 'resume', startedAt: at(9, 13), endedAt: at(9, 14) }),
    run('r4', 'error', 10, { taskIds: ['t2'], taskResults: [{ id: 't2', status: 'error' }] }),
    run('r5', 'done', 10, { taskIds: ['t2'], startedAt: at(10, 11), endedAt: at(10, 12) }),
    run('r6', 'stopped', 10, { startedAt: at(10, 13), endedAt: at(10, 14) }),
    run('r7', 'done', 10, { action: 'work', startedAt: at(10, 15), endedAt: at(10, 16) }),
  ].toReversed();
  const other = room('other', [run('o1', 'done', 10, { action: 'resume', startedAt: at(10, 14, 30) })]);
  const metrics = computeRunMetrics([room('r', history), other], { now });
  // r2(resume after partial) + r5(direct re-run of unfinished task t2) = 2. r3 follows done, r7 is new work, o1 is another room.
  assert.equal(metrics.retries, 2);
});

test('metrics-ui helpers format summary, labels and stacked bar segments', () => {
  assert.deepEqual(completionSummary({ totals: { runs: 20, done: 17 } }), { rate: '85%', detail: '실행 20건 중 17건 완료', smallSample: false, sample: '표본 20건' });
  assert.equal(completionSummary({ totals: { runs: 3, done: 1 } }).smallSample, true);
  assert.equal(completionSummary({ totals: { runs: 0, done: 0 } }).rate, '—');
  assert.equal(reasonLabel('permission'), '권한 없음');
  assert.equal(reasonLabel('unclassified'), '이유 기록 없음');
  assert.equal(runStatusLabels.partial, '확인 필요');
  assert.equal(failureKindLabel('timeout'), '시간 초과');
  assert.equal(minutesText(0.4), '1분 미만');
  assert.equal(minutesText(4.25), '4.3분');
  assert.equal(minutesText(125), '2시간 5분');
  assert.equal(minutesText(null), '—');
  assert.equal(statusCountsText({ done: 2, partial: 0, error: 1 }), '완료\u00a02 · 실패\u00a01');
  const segments = dayBarSegments({ runs: 4, done: 2, partial: 1, stopped: 0, error: 1 }, 4, 100);
  assert.deepEqual(segments.map(item => [item.status, item.height]), [['done', 50], ['partial', 25], ['error', 25]]);
  assert.equal(segments.at(-1).y, 0);
  assert.deepEqual(dayBarSegments({ runs: 0 }, 4, 100), []);
  // 틈(gap)은 위 조각의 높이에서만 빼고, 조각의 바닥 위치는 그대로 둡니다.
  const gapped = dayBarSegments({ runs: 2, done: 1, error: 1 }, 2, 100, 2);
  assert.deepEqual(gapped.map(item => [item.status, item.y, item.height]), [['done', 50, 50], ['error', 0, 48]]);
});

test('metrics-ui scale, cause rows, agent task totals and failure causes', () => {
  assert.equal(chartScaleMax(0), 2);
  assert.equal(chartScaleMax(1), 2);
  assert.equal(chartScaleMax(2), 4);
  assert.equal(chartScaleMax(3), 4);
  assert.equal(chartScaleMax(6), 8);
  assert.equal(chartScaleMax(8), 10);
  // 라이브 분포처럼 거의 모두 이유가 없는 경우: 이유 있는 행이 먼저, 이유 없는 행은 아래에 묶고, 이유·종류 모두 없는 건은 따로 셉니다.
  const rows = causeRows([
    { reason: 'unclassified', failureKind: 'unclassified', count: 20 },
    { reason: 'unclassified', failureKind: 'stopped', count: 9 },
    { reason: 'unclassified', failureKind: 'unknown', count: 6 },
    { reason: 'permission', failureKind: 'none', count: 1 },
    { reason: 'unclassified', failureKind: 'none', count: 2 },
  ]);
  assert.deepEqual(rows.classified.map(item => item.reason), ['permission']);
  assert.deepEqual(rows.unclassified.map(item => item.failureKind), ['stopped', 'unknown', 'none']);
  assert.equal(rows.missing, 20);
  assert.equal(rows.total, 38);
  assert.equal(rows.max, 20);
  assert.deepEqual(causeRows(undefined), { classified: [], unclassified: [], missing: 0, total: 0, max: 0 });
  // 원인 표 위 안내는 한 줄입니다. 모두 이유가 없으면 오류 종류로만 나눈다고 알립니다.
  assert.equal(causesNote(rows), '38건 중 37건은 이유가 남지 않았습니다.');
  assert.equal(causesNote(causeRows([{ reason: 'unclassified', failureKind: 'stopped', count: 9 }, { reason: 'unclassified', failureKind: 'unclassified', count: 20 }])), '29건 모두 이유가 남지 않아 오류 종류로만 나눕니다.');
  assert.equal(causesNote(causeRows([{ reason: 'permission', failureKind: 'none', count: 2 }])), '');
  assert.deepEqual(agentTasksParts({ done: 6, error: 2 }), { total: '작업 8건', detail: '끝남\u00a06 · 실패\u00a02' });
  assert.deepEqual(agentTasksParts({ blocked: 3, done: 6 }), { total: '작업 9건', detail: '끝남\u00a06 · 보류\u00a03' });
  assert.deepEqual(agentTasksParts({}), { total: '맡은 작업 없음', detail: '' });
  assert.match(loadFailureCause(new TypeError('Failed to fetch')), /앱 서버에 연결하지 못했습니다/u);
  assert.match(loadFailureCause({ status: 500 }), /\(500\)/u);
  assert.match(loadFailureCause({ status: 401, localAuthRequired: true }), /연결되지 않았습니다/u);
});

test('metrics-ui.js keeps strict CSP invariants', async () => {
  const source = await readFile(new URL('../public/metrics-ui.js', import.meta.url), 'utf8');
  assert.equal(source.includes('innerHTML'), false);
  assert.equal(source.includes('.style.'), false);
  assert.doesNotMatch(source, /style=/u);
});

test('GET /api/metrics returns the documented shape without demo rooms or text', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-metrics-http-'));
  const data = join(dir, 'data');
  await mkdir(data, { recursive: true });
  const today = new Date();
  const iso = (hour, minute = 0) => new Date(today.getFullYear(), today.getMonth(), today.getDate(), hour, minute).toISOString();
  const rooms = [
    {
      id: 'demo', name: '협업 예시', workspace: '', demo: true, sessions: {}, tasks: [], run: null, messages: [],
      history: [{ id: 'dx', status: 'error', mode: 'work', startedAt: iso(0, 10), endedAt: iso(0, 20), agents: { anti: '응답 완료' } }],
    },
    {
      id: 'real', name: '진짜 방', workspace: '', sessions: {}, run: null,
      messages: [{ id: 'm1', author: 'user', text: '숨겨야 할 요청문', at: iso(0, 1) }],
      tasks: [{ id: 't1', title: '작업', agent: 'codex', status: 'blocked', messages: [] }],
      history: [
        { id: 'h1', status: 'partial', mode: 'work', startedAt: iso(0, 1), endedAt: iso(0, 5), agents: { codex: '응답 완료' }, taskIds: ['t1'], taskResults: [{ id: 't1', status: 'blocked' }], request: '숨겨야 할 요청문' },
        { id: 'h2', status: 'done', mode: 'work', action: 'resume', startedAt: iso(0, 6), endedAt: iso(0, 9), agents: { codex: '응답 완료' }, taskIds: ['t1'] },
      ],
    },
  ];
  await writeFile(join(data, 'rooms.json'), JSON.stringify({ rooms }));
  const child = spawn(process.execPath, ['server.js'], {
    env: { ...process.env, PORT: '0', HABLYU_DATA_DIR: data, QUORUM_NO_KEEP_AWAKE: '1' },
  });
  const exit = once(child, 'exit');
  t.after(async () => {
    child.kill('SIGTERM');
    await exit;
    await rm(dir, { recursive: true, force: true });
  });
  const [output] = await once(child.stdout, 'data');
  const base = output.toString().match(/http:\/\/127\.0\.0\.1:\d+/u)[0];

  const response = await fetch(base + '/api/metrics');
  assert.equal(response.status, 200);
  const metrics = await response.json();
  for (const key of ['days', 'from', 'to', 'totals', 'byDay', 'causes', 'byAction', 'byAgent', 'retries']) assert.ok(key in metrics, key);
  assert.equal(metrics.days, 14);
  assert.equal(metrics.byDay.length, 14);
  for (const key of ['date', 'runs', 'done', 'partial', 'stopped', 'error']) assert.ok(key in metrics.byDay[0], key);
  assert.equal(metrics.totals.runs, 2, 'demo room excluded');
  assert.equal(metrics.totals.done, 1);
  assert.equal(metrics.totals.completionRate, 0.5);
  assert.deepEqual(metrics.causes, [{ reason: 'unclassified', failureKind: 'none', count: 1 }]);
  assert.deepEqual(metrics.byAction.map(item => item.action).toSorted(), ['resume', 'work']);
  assert.deepEqual(metrics.byAgent, [{ agent: 'codex', runs: 2, tasks: { blocked: 1 } }]);
  assert.equal(metrics.retries, 1);
  assert.doesNotMatch(JSON.stringify(metrics), /숨겨야|진짜 방/u);

  const week = await fetch(base + '/api/metrics?days=7').then(r => r.json());
  assert.equal(week.days, 7);
  assert.equal(week.byDay.length, 7);
  const asset = await fetch(base + '/metrics-ui.js');
  assert.equal(asset.status, 200);
  assert.match(asset.headers.get('content-type'), /text\/javascript/u);
});

test('실행 결과는 보류로 끝난 실행을 빼지 않고 그린다', () => {
  const metrics = withHeldRuns({
    totals: { runs: 5, done: 2, partial: 0, stopped: 0, blocked: 2, error: 1 },
    byDay: [{ date: '2026-12-23', runs: 5, done: 2, partial: 0, stopped: 0, blocked: 2, error: 1 }],
  });
  assert.equal(metrics.totals.partial, 2);
  assert.deepEqual(dayBarSegments(metrics.byDay[0], 5, 100).map(item => [item.status, item.count]), [['done', 2], ['partial', 2], ['error', 1]]);
  assert.equal(statusCountsText(metrics.byDay[0]), '완료\u00a02 · 확인 필요\u00a02 · 실패\u00a01');
  // 예전 앱 서버는 같은 결과를 partial로 셉니다.
  assert.equal(withHeldRuns({ totals: { runs: 1, partial: 1 } }).totals.partial, 1);
});

test('실행 결과의 이유와 종류는 화면 말로만 적는다', () => {
  for (const kind of ['permission', 'external', 'conflict', 'blocked', 'project', 'input', 'plan', 'a_new_kind']) {
    assert.doesNotMatch(failureKindLabel(kind), /[a-z]/u, kind);
  }
  for (const reason of ['dependency', 'project', 'a_new_reason']) assert.doesNotMatch(reasonLabel(reason), /[a-z]/u, reason);
  assert.equal(actionLabel('a_new_action'), '알 수 없음');
  // 같은 말로 적히는 줄은 한 줄로 합칩니다.
  const { unclassified } = causeRows([{ reason: 'unclassified', failureKind: 'quota', count: 2 }, { reason: 'unclassified', failureKind: 'usage_limit', count: 1 },
    { reason: 'unclassified', failureKind: 'unknown', count: 1 }, { reason: 'unclassified', failureKind: 'a_new_kind', count: 1 }]);
  assert.deepEqual(unclassified.map(item => [item.failureKind, item.count]), [['quota', 3], ['unknown', 2]]);
});
