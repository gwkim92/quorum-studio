import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { PAGE_CAUSES, RUN_ACTIONS, RUN_CAUSES, RUN_STATES, isCheck, isOpen, isSettled, isUnread, needsLook, needsUser, openStateKey, pastStateKey, renamed, runStateKey, rowIcon, runStageText, sessionSide, sessionStateKey, stageText, stateInfo } from '../public/run-state.js';

test('실행 단계 값은 화면에 영어로 나오지 않는다', () => {
  assert.equal(stageText('work'), '작업 중');
  assert.equal(stageText('decide'), '할 일 정하는 중');
  assert.equal(stageText('완료 · 일부 확인 필요'), '완료 · 일부 확인 필요');
  assert.equal(stageText('something-new'), '진행 중');
  assert.equal(stageText('something-new', { ended: true }), '');
  assert.equal(stageText(''), '');
});

test('Rust 호스트가 쓰는 단계 값에는 모두 이름이 있다', () => {
  const root = new URL('../crates/quorum-native/src/studio', import.meta.url).pathname;
  const files = readdirSync(decodeURIComponent(root), { recursive: true }).filter(file => file.endsWith('.rs'));
  const missing = new Set();
  for (const file of files) {
    const source = readFileSync(join(decodeURIComponent(root), file), 'utf8');
    for (const match of source.matchAll(/\["stage"\] = json!\("([^"]+)"\)|\b(?:stage\(shared, \w+, |begins\()"([^"]+)"\)/gu)) {
      const id = match[1] || match[2];
      if (stageText(id) === '진행 중') missing.add(id);
    }
  }
  assert.deepEqual([...missing], []);
});

test('상태는 한 규칙으로 정하고 예전 기록도 읽는다', () => {
  assert.equal(runStateKey({ status: 'done' }), 'done');
  assert.equal(runStateKey({ status: 'done', outcome: { state: 'unverified' } }), 'unverified');
  assert.equal(runStateKey({ status: 'error', outcome: { state: '모르는 값' } }), 'failed');
  assert.equal(runStateKey({ status: 'running', stage: 'queued' }), 'queued');
  assert.equal(runStateKey({ status: 'running' }, { approval: true }), 'approval');
  assert.equal(sessionStateKey({ status: 'error', attention: null }), 'failed');
  assert.equal(sessionStateKey({ status: 'done', openRun: { status: 'error', outcome: { state: 'needs_fix' } } }), 'needs_fix');
  assert.equal(sessionStateKey({ status: 'running', openRun: { status: 'error' } }), 'running');
  assert.equal(needsUser('unverified'), true);
  assert.equal(needsUser('done'), false);
});

// 새 호스트도 예전에 저장한 실행은 결과 없이 '완료'라고만 알려 줍니다. 카드는 '고칠 것 있음'인데 상단 바는 '완료'였습니다.
test('열린 세션의 상태는 결과가 없는 예전 실행에서도 카드와 같은 말을 한다', () => {
  const old = extra => ({ id: 'r', state: 'done', run: { id: 'a', status: 'done', ...extra } });
  for (const run of [{ verification: { ok: false } }, { verification: { status: 'not_run' } }, { quality: { ok: false } }, {}]) assert.equal(sessionStateKey(old(run)), runStateKey(old(run).run), JSON.stringify(run));
  assert.equal(sessionStateKey(old({ verification: { ok: false } })), 'needs_fix');
  assert.equal(sessionStateKey(old({ verification: { ok: false }, outcome: { state: 'done' } })), 'done', '결과를 보내는 실행은 호스트의 말을 따른다');
  assert.equal(sessionStateKey({ ...old({}), state: 'reply' }), 'reply');
  assert.equal(sessionStateKey({ ...old({ verification: { ok: false } }), state: 'accepted' }), 'accepted');
});

test('한도로 멈춘 세션은 실패가 아니라 한도 도달로, 풀리면 이어서 할 수 있는 일로 적는다', () => {
  const at = minutes => new Date(Date.now() + minutes * 60_000).toISOString();
  const run = (minutes, extra) => ({ id: 'a', status: 'error', outcome: { state: 'failed', cause: 'quota', resetAt: at(minutes), ...extra } });
  assert.deepEqual([openStateKey(run(-1)), openStateKey(run(1)), openStateKey(run(-1, { resetAt: null }))], ['limit_over', 'limited', 'limited']);
  assert.deepEqual([pastStateKey(run(-1)), pastStateKey(run(1))], ['limited', 'limited'], '지난 기록에서는 풀렸는지가 뜻이 없다');
  assert.equal(pastStateKey({ id: 'old', status: 'error', error: 'QUOTA_LIMIT' }), 'limited', '결과를 보내지 않는 호스트');
  for (const key of [openStateKey, pastStateKey]) assert.equal(key(run(-1, { cause: 'timeout' })), 'failed');
  assert.deepEqual([stateInfo('limited').word, stateInfo('limited').tone, needsUser('limited')], ['한도 도달', 'attention', true]);
  assert.equal(openStateKey(run(-1, { state: 'unverified' })), 'unverified', '일이 끝난 결과의 상태는 그대로');
  // 목록의 한 줄에는 호스트가 한도라는 표시와 풀리는 때만 함께 보냅니다.
  const row = extra => ({ id: 'r', name: '정산 배치', state: 'failed', status: 'error', attention: 'failed', ...extra });
  assert.deepEqual([sessionStateKey(row({ resetAt: at(-1) })), sessionStateKey(row({ resetAt: at(1) })), sessionStateKey(row({ limited: true })), sessionStateKey(row())], ['limit_over', 'limited', 'limited', 'failed']);
  assert.equal(sessionStateKey(row({ state: 'running', status: 'running', resetAt: at(-1) })), 'running');
  const { text, tone } = sessionSide(row({ resetAt: at(-1) }));
  assert.deepEqual([text, tone, isOpen(row({ resetAt: at(-1) }))], ['이어서 가능', 'attention', true]);
  // 열린 세션은 결과를 직접 봅니다. 질문 뒤에 남은 일도 같습니다.
  const answered = { id: 'b', status: 'done', outcome: { state: 'answered' } };
  assert.equal(sessionStateKey({ id: 'r', state: 'failed', run: run(-1) }), 'limit_over');
  assert.equal(sessionStateKey({ id: 'r', state: 'failed', run: answered, openRun: run(-1) }), 'limit_over');
  assert.equal(sessionStateKey({ id: 'r', state: 'failed', run: run(-1, { cause: 'timeout' }), openRun: run(-1) }), 'failed', '지금 막은 것은 한도가 아니다');
});

// 화면만 쓰는 까닭을 같은 표에 두면 호스트의 이름과 견주는 검사(outcome/tests.rs)가 어긋납니다.
test('까닭의 표에는 호스트가 보내는 이름만 있다', () => {
  const host = readFileSync(new URL('../crates/quorum-native/src/studio/classic/workflow/outcome.rs', import.meta.url), 'utf8');
  const names = /const CAUSES: \[&str; \d+\] = \[([^\]]+)\]/u.exec(host)[1].match(/[a-z_]+/gu);
  assert.deepEqual(Object.keys(RUN_CAUSES).sort(), names.sort());
  assert.ok(Object.keys(PAGE_CAUSES).every(key => !Object.hasOwn(RUN_CAUSES, key)));
});

test('이름표에는 빈 말과 오류 코드가 없다', () => {
  for (const [key, value] of Object.entries(RUN_STATES)) if (key !== 'idle') assert.match(value.word, /[가-힣]/u, key);
  for (const [key, value] of Object.entries({ ...RUN_CAUSES, ...PAGE_CAUSES })) {
    assert.match(value.title, /[가-힣]/u, key);
    assert.doesNotMatch(value.title + value.next, /[A-Z]{3,}_/u, key);
  }
  for (const [key, value] of Object.entries(RUN_ACTIONS)) assert.match(value.label, /[가-힣]/u, key);
  assert.equal(stateInfo('없는 값'), RUN_STATES.idle);
});

const openRows = [
  { state: 'approval', status: 'running', attention: 'approval' }, { state: 'reply', status: 'done', attention: 'reply' }, { state: 'plan', status: 'done', pendingPlan: true },
  { state: 'failed', status: 'error', attention: 'failed' }, { state: 'needs_fix', status: 'done', attention: 'review' }, { state: 'merge_pending', status: 'done', attention: 'review' },
  { state: 'blocked', status: 'blocked', attention: 'blocked' }, { state: 'interrupted', status: 'stopped' }, { state: 'unverified', status: 'done', attention: 'review' },
];
test('해결하지 않은 일은 열어 봐도 남고, 정리하거나 끝나야 빠진다', () => {
  for (const row of openRows) {
    const { state } = row;
    assert.equal(isOpen({ ...row, seen: false }), true, state);
    assert.equal(isOpen({ ...row, seen: true }), true, state);
    assert.equal(isOpen({ ...row, seen: true, settled: true }), false, state);
    assert.equal(isOpen({ ...row, demo: true }), false, state);
    // 앱 아이콘의 수는 새로 볼 것만 셉니다. 답할 것은 답할 때까지 새것입니다.
    assert.equal(needsLook({ ...row, seen: false }), true, state);
    assert.equal(needsLook({ ...row, seen: true }), ['approval', 'reply', 'plan'].includes(state), state);
  }
  for (const state of ['done', 'accepted', 'answered', 'stopped', 'reverted']) {
    assert.equal(isOpen({ state, status: 'done', seen: false }), false, state);
    assert.equal(isSettled(state), true, state);
  }
  assert.equal(isSettled('running') || isSettled('failed'), false);
  // 질문만 주고받은 뒤에도 그 전에 남은 일은 남습니다.
  assert.equal(isOpen({ state: 'failed', status: 'done', seen: true, openRun: { id: 'a' } }), true);
  // 본 것을 적어 두지 않는 호스트는 예전처럼 attention만으로 셉니다.
  assert.equal(isOpen({ status: 'error', attention: 'failed' }), true);
  assert.equal(isOpen({ status: 'stopped', state: 'interrupted' }), false);
});

test('읽지 않은 세션은 표시를 시작한 뒤에 끝났고 아직 열지 않은 것이다', () => {
  const since = '2026-01-01T00:00:00.000Z', after = '2026-01-01T00:00:01.123456Z';
  assert.equal(isUnread({ status: 'done', seen: false, updatedAt: after }, since), true);
  assert.equal(isUnread({ status: 'done', seen: true, updatedAt: after }, since), false);
  assert.equal(isUnread({ status: 'done', updatedAt: after }, since), false, '본 것을 적어 두지 않는 호스트');
  assert.equal(isUnread({ status: 'running', seen: false, updatedAt: after }, since), false);
  assert.equal(isUnread({ status: 'done', seen: false, updatedAt: since }, since), false, '업데이트하기 전에 끝난 결과');
  assert.equal(isUnread({ status: 'done', seen: false, updatedAt: after }, null), false);
});

test('초록 완료는 요청의 결과에만 쓰고, 에이전트가 맡은 작업 하나는 회색으로 끝났다고 적는다', () => {
  assert.deepEqual(Object.entries(RUN_STATES).filter(([, { tone }]) => tone === 'good').map(([key]) => key), ['accepted', 'done']);
  assert.deepEqual([stateInfo('step_done').word, stateInfo('step_done').tone], ['작업 끝남', 'quiet']);
});

test('검증하지 못한 결과를 부르는 말은 한곳에서 정하고, 호스트가 적어 둔 예전 기록도 그 말로 보인다', () => {
  const { word, short } = RUN_STATES.unverified;
  assert.deepEqual([word, short], ['완료 · 검증 안 됨', '검증 안 됨']);
  assert.equal(sessionSide({ state: 'unverified', status: 'done', attention: 'verify', name: '정산' }).text, short, '좁은 목록의 말');
  assert.equal(renamed('구현 완료 · 미확인'), '구현 완료 · ' + short);
  assert.equal(renamed('미확인 · 결과를 확인하지 못했습니다.'), short + ' · 결과를 확인하지 못했습니다.');
  for (const text of ['미확인된 값이 있습니다', '모델 미확인', '구현 완료', '']) assert.equal(renamed(text), text);
  assert.equal(renamed(undefined), '');
  // 호스트는 화면의 파일을 읽지 못하므로 같은 말을 따로 갖고 있습니다.
  const host = readFileSync(new URL('../crates/quorum-native/src/studio/classic/rooms.rs', import.meta.url), 'utf8');
  assert.equal(host.match(/const UNCHECKED: &str = "([^"]*)";/u)?.[1], short);
});

test('기다리는 세션의 줄은 시각 대신 까닭을 말하고 시각은 도움말로 간다', () => {
  for (const row of openRows) {
    const side = sessionSide({ ...row, name: '정산', seen: true }, { time: '3시간' });
    const { word, short = word, tone } = stateInfo(row.state);
    assert.equal(side.text, short);
    assert.equal(side.title, `정산 · ${word} · 3시간`);
    assert.equal(side.tone, tone);
  }
  const done = { state: 'done', status: 'done', name: '정산' };
  assert.deepEqual(sessionSide(done, { time: '3시간' }), { text: '3시간', title: '정산 · 완료', tone: 'quiet' });
  assert.equal(sessionSide(done, { filtered: true, time: '3시간' }).text, '완료');
  assert.equal(sessionSide({ ...openRows[3], settled: true, name: '정산' }, { time: '3시간' }).text, '3시간');
  assert.equal(sessionSide({ demo: true, state: 'answered', name: '예시' }, { time: '방금' }).text, '데모');
  // 검토는 통과했고 테스트 결과만 없는 세션은 볼 일이 아니지만 검증했다고 읽히지 않게, 그 말을 조용히 적습니다.
  const calm = { state: 'unverified', status: 'done', attention: null, settled: true, quiet: true, name: '정산' };
  assert.equal(isOpen(calm) || needsLook({ ...calm, seen: false }), false);
  assert.deepEqual(sessionSide(calm, { time: '3시간' }), { text: '검증 안 됨', title: `정산 · ${stateInfo('unverified').word} · 3시간`, tone: 'quiet' });
  // 테스트 결과가 없다는 말이 커밋보다 먼저이고, 도움말에는 둘 다 있습니다.
  assert.deepEqual(sessionSide({ ...calm, uncommitted: 2 }, { time: '3시간' }), { text: '검증 안 됨', title: `정산 · ${stateInfo('unverified').word} · 커밋하지 않은 파일 2개 · 3시간`, tone: 'quiet' });
});

const running = (progress, more = {}) => ({ id: 'r', name: '초성 검색', state: 'running', status: 'running', progress, ...more });
const told = { person: id => ({ claude: '클로', codex: '코덱' })[id] || '', elapsed: at => (at ? '2분 12초' : '') };

test('실행 중인 줄은 하는 단계를 정해 둔 일곱 가지 말로만 적는다', () => {
  const root = new URL('../crates/quorum-native/src/studio', import.meta.url).pathname;
  const sources = readdirSync(decodeURIComponent(root), { recursive: true }).filter(file => file.endsWith('.rs')).map(file => readFileSync(join(decodeURIComponent(root), file), 'utf8'));
  const sent = new Set(['plan', 'discuss', 'consensus', 'something-new']);
  for (const source of sources) for (const [, a, b] of source.matchAll(/\["stage"\] = json!\("([^"]+)"\)|\b(?:stage\(shared, \w+, |begins\()"([^"]+)"\)/gu)) sent.add(a || b);
  const allowed = ['준비 중', '계획 중', '작업 중', '검토 중', '검사 중', '정리 중', '대기 중'];
  for (const stage of sent) assert.ok(allowed.includes(sessionSide(running({ stage })).text), stage);
  const words = Object.fromEntries(['preparing', 'decide', 'baseline', 'work', 'verification', 'review', 'cleanup', 'queued'].map(stage => [stage, sessionSide(running({ stage })).text]));
  assert.deepEqual(words, { preparing: '준비 중', decide: '계획 중', baseline: '검사 중', work: '작업 중', verification: '검사 중', review: '검토 중', cleanup: '정리 중', queued: '대기 중' });
  assert.equal(sessionSide(running({ stage: 'work' }, { status: 'stopping', state: 'stopping' })).text, '정리 중');
  const one = running({ stage: 'work', title: '할인 계산 수정', agent: 'claude', startedAt: '2026-01-01T00:00:00Z' });
  assert.deepEqual(sessionSide(one, { ...told, time: '방금' }), { text: '작업 중', title: '초성 검색 · 작업 중 · 할인 계산 수정 · 클로 · 2분 12초', tone: 'quiet' });
});

test('작업이 여럿이면 몇 번째인지를 적고, 도움말이 나머지를 말한다', () => {
  const row = running({ stage: 'work', index: 1, count: 3, title: '초성 추출', agent: 'claude', startedAt: '2026-01-01T00:00:00Z' });
  assert.deepEqual(sessionSide(row, told), { text: '작업 1/3', title: '초성 검색 · 작업 1/3 · 초성 추출 · 클로 · 2분 12초', tone: 'quiet' });
  // 작업이 모두 끝나고 검토하는 동안에는 일의 이름이 없으므로 단계를 말합니다.
  const review = running({ stage: 'review', index: 3, count: 3, agent: 'codex' });
  assert.deepEqual(sessionSide(review, told), { text: '작업 3/3', title: '초성 검색 · 작업 3/3 · 검토 중 · 코덱', tone: 'quiet' });
  // 열이 넘으면 수만 적어 이름의 자리를 지킵니다. 팀은 셋까지라 두 자리 수는 팀의 수로 읽히지 않습니다.
  const many = running({ stage: 'work', index: 3, count: 14 });
  assert.deepEqual(sessionSide(many, told), { text: '3/14', title: '초성 검색 · 작업 3/14 · 작업 중', tone: 'quiet' });
});

test('호스트가 검사하는 동안에는 작업이 여럿이어도 검사 중이라고 적고, 도움말이 명령과 걸린 시간을 말한다', () => {
  const check = { command: 'npm test', startedAt: '2026-01-01T00:00:00Z' };
  for (const stage of ['baseline', 'verification']) {
    assert.deepEqual(sessionSide(running({ stage, ...check }), told), { text: '검사 중', title: '초성 검색 · 검사 중 · npm test · 2분 12초', tone: 'quiet' });
    const many = running({ stage, ...check, index: 1, count: 3 });
    assert.deepEqual(sessionSide(many, told), { text: '검사 중', title: '초성 검색 · 작업 1/3 · 검사 중 · npm test · 2분 12초', tone: 'quiet' });
  }
});

test('검사인지는 한 함수가 정하고, 문장으로 온 단계도 검사로 읽는다', () => {
  for (const stage of ['baseline', 'verification', 'verify', '검사 중 · npm test · 1분 경과 (최대 5분)']) {
    assert.equal(isCheck(stage), true, stage);
    assert.equal(sessionSide(running({ stage })).text, '검사 중', stage);
  }
  for (const stage of ['work', 'review', '작업 중', '', undefined]) assert.equal(isCheck(stage), false, stage);
});

test('탭과 표시줄은 검사가 1분을 넘으면 명령과 지난 시간을 적고, 검사가 끝나면 적지 않는다', () => {
  const check = { command: 'npm test', limit: 5 };
  const text = (stage, more) => runStageText({ stage, mode: 'work', check: { ...check, ...more } });
  assert.equal(text('verification'), '검사 중');
  assert.equal(text('verification', { minutes: 2 }), '검사 중 · npm test · 2분 경과 (최대 5분)');
  assert.equal(text('baseline'), '작업 전 검사 중');
  assert.equal(text('review', { minutes: 2 }), '검토 중');
});

test('답을 기다리는 줄은 하던 말을 지키고, 응답이 끊긴 줄은 주의색으로 알린다', () => {
  const quiet = running({ stage: 'work', index: 2, count: 3, title: '결과 순서', agent: 'codex', quietSince: '2026-01-01T00:00:00Z' });
  assert.deepEqual(sessionSide(quiet, told), { text: '응답 없음', title: '초성 검색 · 작업 2/3 · 결과 순서 · 코덱 · 2분 12초째 응답이 없습니다', tone: 'attention' });
  assert.equal(sessionSide({ ...quiet, attention: 'approval' }, told).text, '승인 필요');
  assert.equal(isOpen(quiet), false, '확인 필요에는 세지 않는다');
  assert.deepEqual([quiet, { ...quiet, attention: 'approval' }, running({ stage: 'work' })].map(rowIcon), ['review', 'approval', 'running'], '돌아가는 그림은 일하는 중이라는 뜻이다');
  // progress를 보내지 않는 호스트의 줄은 예전처럼 시각을 적습니다.
  assert.deepEqual(sessionSide(running(undefined), { time: '방금' }), { text: '방금', title: '초성 검색 · 진행 중', tone: 'quiet' });
});

test("커밋하지 않은 파일은 볼 일이 없는 세션에만 '커밋 전'으로 적는다", () => {
  const row = { id: 'r', name: '정산', state: 'done', status: 'done', uncommitted: 4 };
  assert.deepEqual(sessionSide(row, { time: '10시간 전' }), { text: '커밋 전', title: '정산 · 완료 · 커밋하지 않은 파일 4개 · 10시간 전', tone: 'quiet' });
  assert.equal(sessionSide(row, { filtered: true, time: '10시간 전' }).text, '완료');
  assert.equal(sessionSide({ ...row, state: 'needs_fix', attention: 'review' }, { time: '10시간 전' }).text, '고칠 것 있음');
  for (const uncommitted of [0, undefined]) assert.equal(sessionSide({ ...row, uncommitted }, { time: '10시간 전' }).text, '10시간 전');
});
