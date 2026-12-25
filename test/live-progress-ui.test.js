// 실행 중 화면의 규칙: 입력창 위 표시줄 한 곳이 몇 번째 작업인지, 누가 무엇을 하는지, 얼마나 지났는지 말한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { activityFile, followReply, resultBadge, runStrip, runTasks, taskCount } from '../public/layout-rules.js';
import { runStageText, stageText } from '../public/run-state.js';
import { isUnreadableYet } from '../public/run-card.js';

const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');

const workspace = '/Users/me/shop';
const live = extra => ({ id: 'r', status: 'running', stage: 'work', mode: 'work', ...extra });
const at = '2026-12-23T01:00:00.000Z';

test('표시줄은 도는 작업의 차례와 제목, 담당자가 지금 만지는 파일을 보인다', () => {
  const tasks = [{ id: 'a', status: 'done', title: '원인 조사' }, { id: 'b', agent: 'claude', status: 'running', title: '할인 순서 수정' }, { id: 'c', status: 'queued', title: '검수' }];
  const strip = runStrip({ run: live({ progress: {
    codex: { kind: 'done', label: '완료', updatedAt: at }, anti: { kind: 'queued', label: '대기 중', updatedAt: at },
    claude: { kind: 'editing', label: '파일 수정', detail: workspace + '/src/cart.js', updatedAt: at },
  } }), tasks, agents: ['anti', 'claude', 'codex'], workspace });
  assert.deepEqual([strip.state, strip.count, strip.title, strip.note], ['running', '작업 2/3', '할인 순서 수정', '']);
  assert.deepEqual(strip.doings, [{ agent: 'claude', text: '파일 수정', file: 'src/cart.js', at, tone: '' }], '쉬는 에이전트는 적지 않는다');
});

test('작업이 없으면 지금 단계를 사람 말로 적고, 서버의 단계 이름과 가짜 단계는 보이지 않는다', () => {
  const title = extra => runStrip({ run: live(extra) }).title;
  assert.equal(title({ stage: 'decide', mode: 'auto' }), '할 일 정하는 중');
  assert.equal(title({ stage: 'review' }), '검토 중');
  assert.equal(title({ stage: 'brand-new-stage' }), '진행 중');
  // 서버는 논의와 계획도 work 단계로 보낸다.
  assert.equal(title({ mode: 'discuss', progress: { claude: {}, codex: {} } }), '의견 나누는 중');
  assert.equal(title({ mode: 'discuss', progress: { claude: {} } }), '답변 준비 중', '혼자 답할 때도 파일을 읽는 동안은 아직 쓰는 중이 아니다');
  assert.equal(title({ mode: 'plan' }), '계획 세우는 중');
  assert.equal(runStageText(live()), '작업 중');
  // 예전 호스트가 문장으로 보내는 단계에 남은 '하위 세션'은 화면에서 쓰는 말로 바꾼다.
  assert.equal(stageText('하위 세션에서 작업 중'), '작업 중');
  assert.equal(stageText('하위 세션 준비 중'), '작업 준비 중');
  assert.equal(stageText('참여자 의견 듣는 중'), '참여자 의견 듣는 중');
  assert.doesNotMatch(app, /renderGenerationRail/u, '계획이 없는 실행에 정해 둔 다섯 단계를 그리지 않는다');
});

test('요청을 보낸 직후와 승인을 기다릴 때, 멈출 때를 구분한다', () => {
  assert.equal(runStrip().title, '요청을 보내는 중');
  assert.equal(runStrip({ accepted: true }).title, '실행을 시작하는 중');
  const asking = runStrip({ run: live({ mcpPermissions: [{ agent: 'codex' }], progress: { codex: { kind: 'working', label: '진행 중' } } }) });
  assert.equal(asking.state, 'approval');
  assert.match(asking.note, /위 요청/u);
  assert.deepEqual(asking.doings, [], '답을 기다리는 동안에는 할 일만 적는다');
  // 둘이 함께 일하면 표시줄은 먼저 시작한 작업이 아니라 묻고 있는 작업을 말한다.
  const both = [{ id: 'a', status: 'running', title: '환불 API' }, { id: 'b', status: 'running', title: '환불 화면' }];
  const second = runStrip({ run: live({ mcpPermissions: [{ agent: 'claude', taskId: 'b' }] }), tasks: both });
  assert.deepEqual([second.count, second.title], ['작업 2/2', '환불 화면']);
  assert.equal(runStrip({ run: live({ status: 'stopping' }) }).state, 'stopping');
  const queued = runStrip({ run: live({ stage: 'queued' }) });
  assert.deepEqual([queued.state, queued.title, queued.note], ['queued', '차례 기다리는 중', '']);
  // 같은 폴더를 고치는 다른 세션을 기다리면 어느 세션인지 말합니다.
  const other = { id: 'x', name: '장바구니 할인' };
  const waits = strip => [strip.waitsFor, strip.note, strip.doings.length];
  const busy = { waitingFor: other, progress: { codex: { kind: 'working', label: '진행 중' } } };
  assert.deepEqual(waits(runStrip({ agents: ['codex'], run: live({ stage: 'queued', ...busy }) })), ['장바구니 할인', '작업이 끝나면 시작합니다.', 0]);
  assert.deepEqual(waits(runStrip({ agents: ['codex'], run: live({ stage: 'mergeWait', ...busy }) })), ['장바구니 할인', '작업이 끝나면 변경을 합칩니다.', 0]);
  assert.deepEqual(waits(runStrip({ agents: ['codex'], run: live({ stage: 'work', ...busy }) })), ['', '', 1], '차례가 왔으면 하는 일을 적는다');
  assert.deepEqual(waits(runStrip({ run: live({ stage: 'queued', waitingFor: { id: 'x', name: null } }) })), ['', '', 0], '이름을 모르면 지어내지 않는다');
  assert.deepEqual(waits(runStrip({ run: live({ status: 'stopping', stage: 'queued', waitingFor: other }) })), ['', '하던 작업을 정리하고 있습니다.', 0]);
});

test('수정 전후에 프로젝트 검사를 돌리는 동안에는 에이전트를 기다린다고 하지 않는다', () => {
  const tasks = [{ id: 'a', status: 'running', title: '할인 순서 수정' }];
  const progress = { codex: { kind: 'waiting', label: '응답을 기다리는 중', updatedAt: at } };
  const strip = extra => runStrip({ run: live({ stage: 'baseline', progress, ...extra }), tasks, agents: ['codex'] });
  assert.deepEqual([strip().state, strip().title, strip().doings], ['running', '작업 전 검사 중', []]);
  const after = strip({ stage: 'verification' });
  assert.deepEqual([after.title, after.doings], ['검사 중', []], '수정한 뒤의 검사도 Quorum이 돌린다');
  const long = strip({ stage: 'verification', check: { command: 'npm test', minutes: 1, limit: 5 } });
  assert.deepEqual([long.title, long.doings], ['검사 중 · npm test · 1분 경과 (최대 5분)', []], '1분이 지나도 기다리는 에이전트는 없다');
  const working = strip({ stage: 'work' });
  assert.deepEqual([working.title, working.doings.length], ['할인 순서 수정', 1], '검사가 끝나면 작업을 말한다');
  assert.equal(strip({ status: 'stopping' }).state, 'stopping');
});

test('응답이 늦거나 멈춘 에이전트는 활동 대신 그 사실을 알린다', () => {
  const run = live({ progress: {
    codex: { kind: 'executing', label: '명령 실행', health: 'stalled', updatedAt: at }, claude: { kind: 'editing', label: '파일 수정', health: 'delayed', updatedAt: at },
    anti: { kind: 'working', label: '진행 중', updatedAt: at },
  } });
  const strip = runStrip({ run, agents: ['anti', 'claude', 'codex'] });
  assert.deepEqual(strip.doings.map(item => [item.agent, item.tone, item.health, item.text]), [
    ['anti', '', undefined, '응답을 기다리는 중'], ['claude', 'attention', 'delayed', ''], ['codex', 'attention', 'stalled', ''],
  ]);
});

test('파일은 프로젝트 기준 경로로, 밖의 파일은 이름만 보이고 명령과 검색어는 적지 않는다', () => {
  const file = (detail, kind = 'editing', extra) => activityFile({ kind, detail, ...extra }, workspace);
  assert.equal(file(workspace + '/src/pages/cart.js'), 'src/pages/cart.js');
  assert.equal(file('src/cart.js', 'reading'), 'src/cart.js');
  assert.equal(file(workspace + '/내 문서/요금표.md', 'reading'), '내 문서/요금표.md');
  assert.equal(file('/etc/hosts', 'reading'), 'hosts');
  assert.equal(file('/Users/me/shop-old/src/cart.js'), 'cart.js', '이름이 비슷한 다른 폴더는 프로젝트가 아니다');
  assert.equal(file('curl -H "Authorization: secret" https://example.com', 'executing'), '');
  assert.equal(file('customer-name', 'searching'), '');
  assert.equal(file('Read file a.js', 'reading'), '', '문장은 경로가 아니다');
  assert.equal(file('/etc/hosts', 'thinking', { detailKind: 'editing' }), '', '이미 다른 일로 넘어갔으면 앞선 파일을 적지 않는다');
  assert.equal(activityFile(undefined, workspace), '');
  // 예전 호스트가 80자에서 자른 경로는 끝이 잘렸음을 알린다.
  const long = 'src/' + 'a'.repeat(76);
  assert.equal(file(long), long + '…');
});

test('아직 읽을 수 있는 글이 아닌 답은 형식 문자열 대신 쓰는 중이라고만 알린다', () => {
  assert.equal(isUnreadableYet({ pending: true, text: '{"message":"할인' }), true);
  assert.equal(isUnreadableYet({ pending: true, composing: true, text: '' }), true);
  assert.equal(isUnreadableYet({ pending: true, text: '할인은' }), false);
  assert.equal(isUnreadableYet({ pending: true, composing: true, text: '할인은' }), false, '글이 표시보다 먼저 바뀌어도 읽을 수 있는 글은 보인다');
  assert.equal(isUnreadableYet({ text: '{"a":1}' }), false, '다 쓴 답이 JSON이면 그것이 답이다');
  const run = live({ progress: { codex: { kind: 'editing', label: '파일 수정', detail: 'a.js', updatedAt: at } } });
  assert.deepEqual(runStrip({ run, agents: ['codex'], reply: () => ({ trace: [], writing: true, at: '' }) }).doings, [{ agent: 'codex', text: '답을 쓰는 중', file: '', at, tone: '' }]);
});

// 호스트는 마지막으로 시작한 도구만 알리므로, 답을 쓰는 동안에도 '파일 확인 · 40초 전'이나 '응답을 기다리는 중'으로 보였습니다.
test('도구를 쓴 뒤에 글이 늘면 답을 쓰는 중이고, 다시 도구를 쓰면 그 일을 한다', () => {
  const read = { kind: 'reading', label: '파일 확인' };
  const trace = [{ ...read, at: '2026-12-23T01:00:00Z' }];
  const clock = seconds => new Date(Date.UTC(2026, 11, 23, 1, 0, seconds));
  const silent = { kind: 'working', label: '진행 중' };
  assert.equal(followReply(undefined, { text: '' }, silent, clock(1)).at, '', '아직 아무것도 오지 않았다');
  assert.equal(followReply(undefined, { text: '할인은', trace: null }, silent, clock(1)).at, clock(1).toISOString(), '도구 없이 바로 쓰는 답(호스트는 기록이 없으면 null을 보낸다)');
  let seen = followReply(undefined, { text: '먼저 파일을', trace }, read, clock(2));
  assert.equal(seen.at, '', '처음 볼 때는 무엇이 나중인지 모르므로 호스트가 알린 일을 믿는다');
  seen = followReply(seen, { text: '먼저 파일을 봅니다', trace }, read, clock(3));
  assert.equal(seen.at, clock(3).toISOString());
  seen = followReply(seen, { text: '먼저 파일을 봅니다', trace }, read, clock(9));
  assert.equal(seen.at, clock(3).toISOString(), '글이 멈추면 멈춘 때를 그대로 둔다');
  // 세션을 열거나 새로고침한 직후에는 글이 언제 늘었는지 모른다. 3분째 조용한 에이전트를 0초부터 세지 않고 호스트가 아는 시각을 쓴다.
  const quiet = { ...silent, health: 'delayed', updatedAt: '2026-12-23T00:57:08Z' };
  const opened = followReply(undefined, { text: '할인은', trace: [] }, quiet, clock(0));
  assert.equal(opened.at, quiet.updatedAt);
  assert.equal(followReply(opened, { text: '할인은', trace: [] }, quiet, clock(5)).at, quiet.updatedAt);
  assert.equal(followReply(opened, { text: '할인은 상품', trace: [] }, quiet, clock(5)).at, clock(5).toISOString(), '글이 다시 늘면 그때부터 센다');
  // 기록은 80개까지만 오므로 개수가 아니라 마지막 것의 시각으로도 새 일을 알아본다.
  seen = followReply(seen, { text: '먼저 파일을 봅니다', trace: [{ ...read, at: '2026-12-23T01:00:10Z' }] }, read, clock(10));
  assert.equal(seen.at, '');
});

test('도구 하나가 실패하거나 승인을 받아도 일하는 에이전트는 표시줄에 남아 하던 일을 보인다', () => {
  const command = { kind: 'executing', label: '명령 실행', at };
  const strip = (activity, reply) => runStrip({ agents: ['codex'], workspace, reply: () => reply, run: live({ progress: { codex: { updatedAt: at, ...activity } } }) }).doings;
  const failed = { kind: 'failed', label: '도구 실행 실패' };
  const reply = { trace: [command, { ...failed, at }], writing: false, at: '' };
  assert.deepEqual(strip(failed, reply), [{ agent: 'codex', text: '명령 실행', file: '', at, tone: '' }]);
  assert.equal(strip({ kind: 'approval', label: '실행 허용' }, { ...reply, trace: [command, { kind: 'approval', label: '실행 허용' }] })[0].text, '명령 실행');
  assert.equal(strip({ ...failed, health: 'stalled' }, reply)[0].health, 'stalled', '실패한 도구 뒤에 응답이 끊긴 것도 알린다');
  assert.equal(strip({ kind: 'blocked', label: '보류' }, { trace: [], writing: false, at: '' })[0].text, '응답을 기다리는 중', '앞 작업이 보류됐어도 다음 작업을 하고 있다');
  assert.equal(strip({ kind: 'failed', label: '도구 실행 실패' }, { ...reply, writing: true, at: '2026-12-23T01:00:05Z' })[0].text, '답을 쓰는 중');
  assert.deepEqual(strip(failed), [], '쓰고 있는 답이 없으면 끝난 에이전트다');
  assert.deepEqual(strip({ kind: 'done', label: '완료' }, reply), []);
  // 예전 호스트가 알리는 '답변 작성 중'도 같은 말로 적는다.
  assert.equal(strip({ kind: 'replying', label: '답변 작성 중' }, { trace: [], writing: false, at: '' })[0].text, '답을 쓰는 중');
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

test('머리줄의 전체 진행은 과제가 둘 이상일 때 도는 과제의 차례를 보인다', () => {
  const list = statuses => statuses.map(status => ({ status }));
  assert.equal(taskCount(list(['running'])), '');
  assert.equal(taskCount(list(['queued', 'queued', 'queued'])), '작업 1/3');
  assert.equal(taskCount(list(['running', 'queued', 'queued'])), '작업 1/3');
  assert.equal(taskCount(list(['done', 'running', 'queued'])), '작업 2/3');
  assert.equal(taskCount(list(['done', 'queued', 'queued'])), '작업 1/3', '과제 사이 잠깐은 끝낸 수');
  assert.equal(taskCount(list(['done', 'error', 'done'])), '작업 3/3', '결과 정리 중');
});

test('결과 메시지 표시: 과제 차례와 상태 · 걸린 시간, 실행 기록이 없으면 상태만', () => {
  assert.deepEqual(resultBadge({ entry: { taskId: 'a' }, order: 1, total: 3, duration: '15초' }), { order: '작업 1/3', badge: '작업 끝남 · 15초', state: 'step_done' });
  assert.deepEqual(resultBadge({ entry: { error: true }, task: { status: 'error' }, order: 3, total: 3, duration: '40초' }), { order: '작업 3/3', badge: '실패 · 40초', state: 'failed' });
  assert.equal(resultBadge({ entry: { failure: { kind: 'stopped' } } }).state, 'stopped');
  assert.equal(resultBadge({ entry: { error: true }, task: { status: 'unverified' }, order: 2, total: 3 }).badge, '완료 · 검증 안 됨');
  assert.equal(resultBadge({ entry: { failure: { kind: 'stopped' } }, order: 2, total: 3, duration: '5초' }).badge, '중단함 · 5초');
  // 예전 기록(실행을 찾지 못함)과 과제 하나뿐인 실행에는 차례를 쓰지 않는다.
  assert.deepEqual(resultBadge({ entry: {}, order: 0, total: 0 }), { order: '', badge: '작업 끝남', state: 'step_done' });
  assert.equal(resultBadge({ entry: {}, order: 1, total: 1, duration: '3초' }).order, '');
});

test('화면 구조: 진행 중 표시는 표시줄 하나이고, 활동이 바뀔 때마다 통째로 읽히지 않는다', () => {
  const strip = html.match(/<section id="room-progress"[\s\S]*?<\/section>/u)[0];
  assert.match(strip, /<strong id="run-live-stage"[^>]* role="status"><\/strong>/u, '하는 일이 바뀔 때만 알린다');
  assert.match(strip, /<ul id="run-live-agents"[^>]* aria-label="에이전트별 활동"><\/ul>/u);
  assert.equal(strip.match(/role="status"/gu).length, 1);
  assert.doesNotMatch(strip, /aria-live/u);
  // 대화에는 작업마다 답 하나만 둔다. 두 번째 카드 자리는 없다.
  assert.doesNotMatch(html + css + app, /live-task|renderLiveTasks/u);
  assert.doesNotMatch(css, /run-live-(?:heading|agent|age|doing|target|words|title|more|signal)|run-health/u, '쓰지 않는 모양을 남기지 않는다');
  // 움직이는 표시는 진행 중 그림 하나뿐이다.
  assert.doesNotMatch(css, /\.message-activity::before/u);
  assert.match(css, /\.composer-area:has\(> \.run-strip:not\(\[hidden\]\)\) > \.composer-meta:not\(:has\(\.status-line\.error\)\) \{ display: none; \}/u, '진행 중에는 입력창 아래 줄을 접되 오류는 남긴다');
  // 배지는 모든 폭에서 이름 묶음 바로 뒤, 시각 앞이다(좁은 화면에서도 둘째 줄로 보내지 않는다).
  assert.match(app, /head\.append\(activity, time\)/u);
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
