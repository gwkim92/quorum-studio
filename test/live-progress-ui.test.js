// 진행 중 과제 표시의 화면 규칙: 줄 문구 조립(제목·활동·대상·차례)과 카드 상태 전환을 DOM 없이 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import {
  activityParts, activityTarget, activityText, previewTail, runTasks, taskCard, taskCount, taskRow, taskState, visibleTaskRows,
} from '../public/layout-rules.js';

const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');

const task = (status, extra = {}) => ({ id: 't-' + status, agent: 'claude', title: '대시보드 정리', status, attempts: status === 'queued' ? 0 : 1, ...extra });

test('활동 대상: 파일은 이름만 보이고 전체 경로는 title, 명령·검색어는 그대로 둔다', () => {
  assert.deepEqual(activityTarget('/repo/app/dashboard/page.tsx', 'editing'), { text: 'page.tsx', title: '/repo/app/dashboard/page.tsx' });
  assert.deepEqual(activityTarget('src/a.js', 'reading'), { text: 'a.js', title: 'src/a.js' });
  assert.deepEqual(activityTarget('npm test -- --grep live', 'executing'), { text: 'npm test -- --grep live', title: 'npm test -- --grep live' });
  assert.deepEqual(activityTarget('useTaskStatus', 'searching'), { text: 'useTaskStatus', title: 'useTaskStatus' });
  // 빈칸이 든 대상(ACP 제목 등)은 경로로 보지 않는다. 끝의 / 는 떼고 폴더 이름을 쓴다.
  assert.equal(activityTarget('Read file a.js', 'reading').text, 'Read file a.js');
  assert.equal(activityTarget('src/components/', 'reading').text, 'components');
  assert.equal(activityTarget('  ', 'editing'), null);
  assert.equal(activityTarget(undefined, 'editing'), null);
});

test('지금 하는 일: 같은 활동이면 [활동 대상], 활동이 바뀌었으면 [대상 ~후 활동], 끝난 활동에는 대상을 붙이지 않는다', () => {
  const editing = { kind: 'editing', label: '파일 수정 중', detail: '/repo/page.tsx', detailKind: 'editing' };
  assert.equal(activityText(activityParts(editing)), '파일 수정 중 page.tsx');
  const thinking = { ...editing, kind: 'thinking', label: '생각 중' };
  assert.equal(activityText(activityParts(thinking)), 'page.tsx 수정 후 생각 중');
  assert.equal(activityParts(thinking).target.title, '/repo/page.tsx');
  const command = { kind: 'waiting', label: '모델 응답 대기', detail: 'npm test', detailKind: 'executing' };
  assert.equal(activityText(activityParts(command)), 'npm test 실행 후 모델 응답 대기');
  assert.equal(activityText(activityParts({ kind: 'thinking', label: '생각 중' })), '생각 중', '대상이 없는 예전 진행 상태');
  assert.equal(activityText(activityParts({ ...editing, kind: 'done', label: '응답 완료' })), '응답 완료');
  assert.equal(activityText(activityParts({ ...editing, kind: 'queued', label: '차례 대기' })), '차례 대기');
  assert.equal(activityParts(undefined), null);
});

test('이번 실행이 나눈 과제만 순서대로 고른다(이미 있던 하위 세션에 이어서 지시한 실행은 빼고)', () => {
  const run = { startedAt: '2026-12-03T01:00:00.000Z', taskIds: ['b', 'a', 'old', 'gone'] };
  const tasks = [
    { id: 'a', createdAt: '2026-12-03T01:00:02.000Z' },
    { id: 'b', createdAt: '2026-12-03T01:00:01.000Z' },
    { id: 'old', createdAt: '2026-12-02T09:00:00.000Z' },
  ];
  assert.deepEqual(runTasks(run, tasks).map(item => item.id), ['b', 'a']);
  assert.deepEqual(runTasks({ taskIds: [] }, tasks), []);
  assert.deepEqual(runTasks(null, tasks), []);
});

test('과제 상태: 실행 중이면 그대로, 실행이 끝났는데 시작하지 못한 과제는 시작 전 중단', () => {
  assert.equal(taskState(task('queued')), 'queued');
  assert.equal(taskState(task('queued'), false), 'skipped');
  assert.equal(taskState(task('stopped', { attempts: 0 })), 'skipped');
  assert.equal(taskState(task('stopped')), 'stopped');
  assert.equal(taskState(task('running')), 'running');
  assert.equal(taskState(task('running'), false), 'stopped');
  assert.equal(taskState(task('error')), 'failed');
  assert.equal(taskState(task('unverified')), 'unverified');
  assert.equal(taskState(task('done')), 'done');
});

test('머리줄의 전체 진행은 과제가 둘 이상일 때 도는 과제의 차례를 보인다', () => {
  const list = statuses => statuses.map(status => ({ status }));
  assert.equal(taskCount(list(['running'])), '');
  assert.equal(taskCount(list(['queued', 'queued', 'queued'])), '과제 1/3');
  assert.equal(taskCount(list(['running', 'queued', 'queued'])), '과제 1/3');
  assert.equal(taskCount(list(['done', 'running', 'queued'])), '과제 2/3');
  assert.equal(taskCount(list(['done', 'queued', 'queued'])), '과제 1/3', '과제 사이 잠깐은 끝낸 수');
  assert.equal(taskCount(list(['done', 'error', 'done'])), '과제 3/3', '결과 정리 중');
});

test('상태 상자의 과제 줄: 진행 중은 지금 하는 일, 대기는 차례, 끝난 과제는 상태와 걸린 시간', () => {
  const running = task('running');
  const progress = { kind: 'editing', label: '파일 수정 중', taskId: running.id, detail: 'app/page.tsx', detailKind: 'editing', updatedAt: 'x' };
  const row = taskRow({ task: running, order: 1, progress });
  assert.equal(row.title, '대시보드 정리');
  assert.equal(activityText(row.activity), '파일 수정 중 page.tsx');
  assert.equal(row.signal, true);
  // 다른 과제의 진행 상태(같은 담당자의 다음 과제 등)는 쓰지 않는다.
  const other = taskRow({ task: running, order: 1, progress: { ...progress, taskId: 'another' } });
  assert.equal(activityText(other.activity), '진행 중');
  assert.equal(other.signal, false);
  assert.deepEqual(pick(taskRow({ task: task('queued'), order: 3 })), { state: 'queued', status: '3번째 차례', note: '' });
  assert.deepEqual(pick(taskRow({ task: task('done'), order: 1, duration: '2분 13초' })), { state: 'done', status: '완료 2분 13초', note: '' });
  assert.deepEqual(pick(taskRow({ task: task('error'), order: 2, duration: '40초' })), { state: 'failed', status: '실패 40초', note: '' });
  assert.deepEqual(pick(taskRow({ task: task('stopped'), order: 2, duration: '5초' })), { state: 'stopped', status: '중단됨 5초', note: '' });
  assert.equal(taskRow({ task: task('done'), order: 1 }).status, '완료', '걸린 시간을 모르면 상태만');
  assert.deepEqual(pick(taskRow({ task: task('stopped', { attempts: 0 }), order: 3 })), { state: 'skipped', status: '시작 전 중단', note: '' });
});
const pick = ({ state, status, note }) => ({ state, status, note });

test('상태 상자 줄이 많으면 끝난 과제부터 빼고, 그래도 많으면 뒤쪽 대기 과제를 뺀다', () => {
  assert.deepEqual(visibleTaskRows(['done', 'running', 'queued']), { indexes: [0, 1, 2], hidden: 0 });
  assert.deepEqual(visibleTaskRows(['done', 'done', 'running', 'queued', 'queued']), { indexes: [1, 2, 3, 4], hidden: 1 });
  assert.deepEqual(visibleTaskRows(['running', 'queued', 'queued', 'queued', 'queued', 'queued']), { indexes: [0, 1, 2, 3], hidden: 2 });
});

test('쓰는 중인 글은 끝부분만 남기고 앞을 줄인다', () => {
  assert.equal(previewTail('  짧은\n글  '), '짧은 글');
  const long = '가'.repeat(100) + '나'.repeat(100);
  const tail = previewTail(long, 50);
  assert.equal(tail.length, 50);
  assert(tail.startsWith('…') && tail.endsWith('나'));
  assert.equal(previewTail(undefined), '');
});

test('과제 카드는 대기 → 진행 중 → (결과 메시지로 바뀜) 순서로 바뀌고, 시작 못 한 과제는 시작 전 중단으로 남는다', () => {
  const trace = [1, 2, 3, 4, 5].map(n => ({ kind: n === 5 ? 'editing' : 'reading', label: n % 2 ? '파일 확인 중' : '파일 확인', detail: '/repo/f' + n + '.js', at: '2026-12-03T01:00:0' + n + '.000Z' }));
  const queued = taskCard({ task: task('queued'), order: 2, total: 3, live: true });
  assert.deepEqual([queued.state, queued.badge, queued.order, queued.active, queued.trace.length, queued.preview], ['queued', '대기 · 2번째 차례', '2/3', false, 0, '']);

  const running = task('running');
  const progress = { kind: 'executing', label: '명령 실행 중', taskId: running.id };
  const card = taskCard({ task: running, order: 1, total: 3, progress, entry: { trace, text: '결과를 쓰는 중입니다.', pending: true } });
  assert.equal(card.state, 'running');
  assert.equal(card.badge, '명령 실행 중');
  assert.equal(card.active, true);
  // 최근 활동은 마지막 네 줄을 시각 순(오래된 것부터)으로 둔다.
  assert.deepEqual(card.trace.map(item => item.target.text), ['f2.js', 'f3.js', 'f4.js', 'f5.js']);
  assert.equal(card.trace[0].target.title, '/repo/f2.js');
  // 지난 활동은 provider와 상관없이 '중' 없이 쓴다.
  assert.deepEqual([...new Set(card.trace.map(item => item.label))], ['파일 확인']);
  assert.equal(card.openable, true);
  assert.equal(queued.openable, false, '시작 전 과제는 스플릿 보기가 없다');
  assert.equal(card.preview, '결과를 쓰는 중입니다.');
  // 진행 상태를 아직 못 받았거나 다른 과제의 것이면 '진행 중'.
  assert.equal(taskCard({ task: running, order: 1, total: 3, progress: { ...progress, taskId: 'x' } }).badge, '진행 중');

  // 결과 메시지가 올라오면 카드는 없다(결과 메시지가 그 자리를 대신한다).
  assert.equal(taskCard({ task: task('done'), order: 1, total: 3, resulted: true }), null);
  assert.equal(taskCard({ task: task('error'), order: 1, total: 3, resulted: true }), null);
  // 결과 메시지가 아직 없는 짧은 틈에는 완료로 보인다.
  assert.equal(taskCard({ task: task('done'), order: 1, total: 3 }).badge, '완료');

  const skipped = taskCard({ task: task('stopped', { attempts: 0 }), order: 3, total: 3, live: false });
  assert.deepEqual([skipped.state, skipped.badge, skipped.active, skipped.openable], ['skipped', '시작 전 중단', false, false]);
  assert.equal(taskCard({ task: task('queued'), order: 3, total: 3, live: false }).badge, '시작 전 중단');
  assert.equal(taskCard({ task: task('running'), order: 1, total: 1 }).order, '', '과제 하나면 차례를 쓰지 않는다');
});

test('화면 구조: 상태 상자 머리줄의 과제 수, 대화 아래 과제 카드 자리, 읽기 프로그램 구성은 그대로', () => {
  assert.match(html, /<strong id="run-live-stage" role="status"><\/strong>\s*<span id="run-live-count" class="run-live-count" hidden><\/span>/);
  assert.match(html, /<div id="messages"[^>]*><\/div>\s*<div id="live-tasks" class="messages live-tasks" role="group" aria-label="진행 중인 과제" hidden><\/div>/);
  // 참여자 줄 목록과 과제 카드에는 aria-live를 두지 않는다(활동이 바뀔 때마다 통째로 읽히지 않게).
  assert.doesNotMatch(html, /id="run-live-agents"[^>]*aria-live/);
  assert.doesNotMatch(html, /id="live-tasks"[^>]*aria-live/);
  // 경로·명령은 textContent로만 넣는다.
  const block = app.slice(app.indexOf('function appendActivity'), app.indexOf('function renderLiveTasks'));
  assert.doesNotMatch(block, /innerHTML|insertAdjacentHTML/);
  // 줄은 한 줄로 말줄임한다. 390px에서는 도는 과제 줄만 두 줄(제목 / 지금 하는 일)이다.
  assert.match(css, /\.run-live-activity \{ display: flex; min-width: 0; overflow: hidden; white-space: nowrap; \}/);
  assert.match(css, /\.run-live-agent\.is-running \.run-live-activity \{ flex-wrap: wrap; \}/);
  // 실시간 갱신은 200ms 간격으로 모아 그린다.
  assert.match(app, /Math\.max\(0, 200 - \(performance\.now\(\) - liveRenderAt\)\)/);
});
