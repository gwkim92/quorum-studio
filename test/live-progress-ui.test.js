// 진행 중 과제 표시의 화면 규칙: 줄 문구 조립(제목·활동·대상·차례)과 카드 상태 전환을 DOM 없이 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import {
  activityParts, activityTarget, activityText, composeStage, fitTail, liveStageText, previewText, resultBadge, runTasks, taskCard,
  taskCount, taskRow, taskState, visibleTaskRows,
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
  // 서버가 80자에서 자른 명령은 끝에 …를 붙여 잘렸음을 보인다.
  const long = 'npm test -- --test-name-pattern="live progress shows task rows and cards in order"'.slice(0, 80);
  assert.equal(activityTarget(long, 'executing').text, long + '…');
  assert.equal(activityTarget('npm test', 'executing').text, 'npm test');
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
  assert.equal(taskCount(list(['queued', 'queued', 'queued'])), '작업 1/3');
  assert.equal(taskCount(list(['running', 'queued', 'queued'])), '작업 1/3');
  assert.equal(taskCount(list(['done', 'running', 'queued'])), '작업 2/3');
  assert.equal(taskCount(list(['done', 'queued', 'queued'])), '작업 1/3', '과제 사이 잠깐은 끝낸 수');
  assert.equal(taskCount(list(['done', 'error', 'done'])), '작업 3/3', '결과 정리 중');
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
  // 대기 과제: 바로 다음이면 '다음 차례', 그 뒤는 머리줄 '작업 3/3'과 같은 번호.
  assert.deepEqual(pick(taskRow({ task: task('queued'), order: 2, next: true })), { state: 'queued', status: '다음 차례', note: '' });
  assert.deepEqual(pick(taskRow({ task: task('queued'), order: 3 })), { state: 'queued', status: '3번째 차례', note: '' });
  assert.deepEqual(pick(taskRow({ task: task('done'), order: 1, duration: '2분 13초' })), { state: 'done', status: '2분 13초 만에 완료', note: '' });
  assert.deepEqual(pick(taskRow({ task: task('error'), order: 2, duration: '40초' })), { state: 'failed', status: '40초 만에 실패', note: '' });
  assert.deepEqual(pick(taskRow({ task: task('stopped'), order: 2, duration: '5초' })), { state: 'stopped', status: '5초 만에 중단', note: '' });
  assert.equal(taskRow({ task: task('unverified'), order: 2, duration: '9초' }).status, '9초 만에 끝남 · 확인 필요');
  assert.equal(taskRow({ task: task('done'), order: 1 }).status, '완료', '걸린 시간을 모르면 상태만');
  assert.deepEqual(pick(taskRow({ task: task('stopped', { attempts: 0 }), order: 3 })), { state: 'skipped', status: '시작 전 중단', note: '' });
});
const pick = ({ state, status, note }) => ({ state, status, note });

test('상태 상자 줄이 많으면 끝난 과제부터 빼고, 그래도 많으면 뒤쪽 대기 과제를 뺀다', () => {
  assert.deepEqual(visibleTaskRows(['done', 'running', 'queued']), { indexes: [0, 1, 2], hidden: 0 });
  assert.deepEqual(visibleTaskRows(['done', 'done', 'running', 'queued', 'queued']), { indexes: [1, 2, 3, 4], hidden: 1 });
  assert.deepEqual(visibleTaskRows(['running', 'queued', 'queued', 'queued', 'queued', 'queued']), { indexes: [0, 1, 2, 3], hidden: 2 });
});

test('쓰는 중인 글은 칸에 들어가는 끝부분만 보이고, 넘칠 때만 단어 경계에서 자르고 …를 붙인다', () => {
  assert.equal(previewText('  짧은\n글  '), '짧은 글');
  assert.equal(previewText(undefined), '');
  // 아주 긴 글은 끝쪽만(단어 경계에서) 남긴다.
  const words = Array.from({ length: 300 }, (_, index) => '단어' + index).join(' ');
  const kept = previewText(words, 100);
  assert(kept.length <= 100 && kept.endsWith('단어299') && kept.startsWith('단어'));

  // 칸 폭은 화면이 잰다. 여기서는 글자 수로 흉내 낸다.
  const within = max => text => text.length <= max;
  assert.equal(fitTail('짧은 글', within(20)), '짧은 글', '들어가면 그대로, …도 없다');
  const fitted = fitTail('진행 상태 갱신 테스트를 보강하고 결과를 정리하는 중입니다', within(20));
  assert.equal(fitted, '…보강하고 결과를 정리하는 중입니다');
  assert(fitted.length <= 20);
  // 단어 중간에서 끊지 않는다: … 뒤는 원래 글의 단어 시작이다.
  assert(' 진행 상태 갱신 테스트를 보강하고 결과를 정리하는 중입니다'.includes(' ' + fitted.slice(1)));
  // 마지막 단어 하나도 안 들어가면 그 단어를 글자 단위로 자른다.
  assert.equal(fitTail('npm test -- --test-name-pattern=진행상태갱신', within(10)), '…' + '--test-name-pattern=진행상태갱신'.slice(-9));
  assert.equal(fitTail('', within(5)), '');
});

test('결과 메시지 표시: 과제 차례와 상태 · 걸린 시간, 실행 기록이 없으면 상태만', () => {
  assert.deepEqual(resultBadge({ entry: { taskId: 'a' }, order: 1, total: 3, duration: '15초' }), { order: '작업 1/3', badge: '완료 · 15초', state: 'done' });
  assert.deepEqual(resultBadge({ entry: { error: true }, task: { status: 'error' }, order: 3, total: 3, duration: '40초' }), { order: '작업 3/3', badge: '실패 · 40초', state: 'failed' });
  assert.equal(resultBadge({ entry: { failure: { kind: 'stopped' } } }).state, 'stopped');
  assert.equal(resultBadge({ entry: { error: true }, task: { status: 'unverified' }, order: 2, total: 3 }).badge, '완료 · 미확인');
  assert.equal(resultBadge({ entry: { failure: { kind: 'stopped' } }, order: 2, total: 3, duration: '5초' }).badge, '중단함 · 5초');
  // 예전 기록(실행을 찾지 못함)과 과제 하나뿐인 실행에는 차례를 쓰지 않는다.
  assert.deepEqual(resultBadge({ entry: {}, order: 0, total: 0 }), { order: '', badge: '완료', state: 'done' });
  assert.equal(resultBadge({ entry: {}, order: 1, total: 1, duration: '3초' }).order, '');
});

test('입력창 아래 표시는 끝난 실행의 과제 수를 적고, 상태 상자 머리줄은 화면에 보이는 말로 쓴다', () => {
  const tasks = ['done', 'done', 'done'].map(status => ({ status }));
  assert.equal(composeStage({ run: { status: 'done', stage: '작업 완료' }, tasks }).text, '이번 실행: 작업 3개 완료');
  assert.equal(composeStage({ run: { status: 'done', stage: '작업 완료' }, tasks }).failed, false);
  // 실패·중단으로 끝나도 같은 자리에 요약을 남긴다. 실패가 대화에 이미 있어도 비우지 않는다(과제가 있는 실행).
  const failedRun = { id: 'r', status: 'partial', stage: '작업 일부 완료' };
  const failure = composeStage({ run: failedRun, entries: [{ runId: 'r', error: true }], tasks: [...tasks.slice(0, 2), { status: 'error' }] });
  assert.equal(failure.text, '이번 실행: 작업 2개 완료 · 1개 실패');
  assert.equal(failure.failed, true);
  assert.deepEqual(failure.parts.filter(part => part.error).map(part => part.text), ['1개 실패'], '실패 조각만 위험 색');
  const stopped = composeStage({ run: { id: 'r', status: 'stopped', stage: '중단됨' }, entries: [{ runId: 'r', interrupted: true }],
    tasks: [{ status: 'stopped' }, { status: 'stopped' }, { status: 'queued' }] });
  assert.equal(stopped.text, '이번 실행: 작업 0개 완료 · 중단함');
  assert.equal(stopped.failed, false);
  // 과제가 없는 실행은 예전 규칙 그대로(실패가 대화에 있으면 비운다).
  assert.equal(composeStage({ run: failedRun, entries: [{ runId: 'r', error: true }] }).text, '');
  assert.equal(composeStage({ run: { status: 'done', stage: '작업 완료', requestedMode: 'auto', mode: 'work' }, tasks }).text, '자동 · 작업 · 이번 실행: 작업 3개 완료');
  assert.equal(composeStage({ run: { status: 'done', stage: '작업 완료' } }).text, '작업 완료', '과제가 없으면 그대로');
  assert.equal(liveStageText('하위 세션에서 작업 중'), '나눠서 작업 중');
  assert.equal(liveStageText('하위 세션 준비 중'), '작업 준비 중');
  assert.equal(liveStageText('하위 세션 응답 중'), '작업 대화에서 답하는 중');
  assert.equal(liveStageText('진행자가 판단 중'), '진행자가 판단 중');
  assert.equal(liveStageText(undefined), '');
});

test('과제 카드는 대기 → 진행 중 → (결과 메시지로 바뀜) 순서로 바뀌고, 시작 못 한 과제는 시작 전 중단으로 남는다', () => {
  const trace = [1, 2, 3, 4, 5].map(n => ({ kind: n === 5 ? 'editing' : 'reading', label: n % 2 ? '파일 확인 중' : '파일 확인', detail: '/repo/f' + n + '.js', at: '2026-12-03T01:00:0' + n + '.000Z' }));
  const queued = taskCard({ task: task('queued'), order: 2, total: 3, next: true, live: true });
  assert.deepEqual([queued.state, queued.badge, queued.order, queued.active, queued.trace.length, queued.preview], ['queued', '대기 · 다음 차례', '2/3', false, 0, '']);
  assert.equal(taskCard({ task: task('queued'), order: 3, total: 3, live: true }).badge, '대기 · 3번째 차례');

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
  // 줄은 한 줄로 말줄임한다. 390px에서는 도는 과제 줄만 두 줄(제목 / 지금 하는 일 · 마지막 활동 시각)이다.
  assert.match(css, /\.run-live-activity \{ display: flex; min-width: 0; overflow: hidden; white-space: nowrap; \}/);
  assert.match(css, /\.run-live-agent\.is-task\.is-running \.run-live-activity \{ flex-wrap: wrap; \}/);
  // 시간 문구는 모든 폭에서 같다: 머리줄 '전체 N초', 줄 '마지막 활동 N초 전', 카드 'N초째'. 줄인 문구는 없다.
  assert.match(app, /run: '전체 ' \+ elapsed/);
  assert.match(app, /signal: '마지막 활동 ' \+ elapsed \+ ' 전'/);
  assert.doesNotMatch(app, /signal-short|최근 신호/);
  // 배지는 모든 폭에서 이름 묶음 바로 뒤, 시각 앞이다(좁은 화면에서도 둘째 줄로 보내지 않는다).
  assert.match(app, /head\.append\(activity, time\)/);
  assert.doesNotMatch(css, /\.message-head > :is\([^)]*\.message-activity[^)]*\) \{ order: 2; \}/);
  // 대기 카드에는 스플릿 보기가 없고, 620px 이하에서는 머리 줄 한 줄이다.
  assert.match(css, /\.live-task\.is-queued :is\(\.live-task-box, \.message-task\) \{ display: none; \}/);
  // 620px 이하에서 마지막 활동 시각은 머리줄('전체 23초 · 활동 0초 전')로 올리고, 줄에는 두지 않는다.
  assert.match(html, /<span id="run-live-elapsed"><\/span>\s*<span id="run-live-signal" class="run-live-signal" hidden><\/span>/);
  assert.match(app, /'signal-head': '활동 ' \+ elapsed \+ ' 전'/);
  assert.match(app, /function placeAge\(row, age\) \{\n  if \(!narrowScreen\.matches\) row\.append\(age\);/);
  // 폭이 모자라면 대상(파일 이름·명령)만 말줄임하고 활동 낱말은 늘 다 보인다(줄여서 '수정 …'이 되지 않게).
  assert.match(css, /\.run-live-doing\.has-target > \.run-live-target \{ flex: 0 1 auto; min-width: 2\.5em; overflow: hidden; text-overflow: ellipsis; \}/);
  assert.match(css, /\.run-live-doing\.has-target > \.run-live-words \{ flex: none; white-space: pre; \}/);
  assert.match(css, /\.run-live-doing\.has-target \{ display: flex; \}/);
  // 카드의 상태 낱말은 배지 하나뿐: 미리보기 머리말은 이름이다.
  assert.match(app, /'지금까지 쓴 글'/);
  assert.doesNotMatch(app, /'작성 중'/);
  // 끝난 상태는 모양으로도 나뉜다(완료 체크, 실패 × 위험 색, 대기 속 빈 원, 중단 네모). 새 색 값 없이 기존 토큰만 쓴다.
  for (const state of ['done', 'failed', 'queued', 'stopped']) assert(css.includes('[data-state="' + state + '"]'), state);
  assert.match(css, /\.message-activity\.is-idle\[data-state="failed"\] \{ color: var\(--red\); background: var\(--paper\);/);
  // 넓은 화면의 에이전트 메시지 동작 묶음은 자기 머리 줄 오른쪽 끝에 흐름 밖으로 띄워(앞 메시지 바닥글처럼 읽히지 않게),
  // 보이지 않는 묶음이 머리 줄을 두 줄로 만들지 않는다. 머리 줄 글을 덮어도 읽히게 기존 표면색·선·모서리로 한 덩어리이고,
  // 보이지 않을 때는 누름을 받지 않는다.
  const agentActions = css.match(/\.message:not\(\.user\) \.message-actions:not\(:popover-open\) \{([^}]*)\}/)[1];
  assert.match(agentActions, /position: absolute; top: 1px; right: 0;/);
  assert.match(agentActions, /border: 1px solid var\(--line-strong\); border-radius: 8px; background: var\(--surface\);/);
  assert.match(agentActions, /pointer-events: none;/);
  assert.doesNotMatch(agentActions, /top: -/);
  assert.match(css, /\.message:not\(\.user\):is\(:hover, :focus-within\) \.message-actions:not\(:popover-open\) \{ pointer-events: auto; \}/);
  // 입력창 아래 상태 글은 모든 폭에서 오른쪽이다.
  assert.match(css, /\.status-line \{ margin-left: auto;/);
  // 실시간 갱신은 200ms 간격으로 모아 그린다.
  assert.match(app, /Math\.max\(0, 200 - \(performance\.now\(\) - liveRenderAt\)\)/);
});
