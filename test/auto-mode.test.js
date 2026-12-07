import assert from 'node:assert/strict';
import test from 'node:test';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { setTimeout as wait } from 'node:timers/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { isBareDirective, refersToPrior, resolveAutoMode, stripQuestionReply, writeBlocked } from '../lib/auto-mode.js';
import { createCollaboration, recipients } from '../lib/collaboration.js';
import { openStore } from '../lib/store.js';
import { composeStage } from '../public/layout-rules.js';

const all = ['anti', 'claude', 'codex'];
const fresh = { run: null, plan: null };
const afterDiscussion = { run: { id: 'd1', mode: 'discuss', status: 'done' }, plan: null };
const pendingPlan = { run: { id: 'p1', mode: 'plan', status: 'done' }, plan: { status: 'pending' } };
const teamWaiting = { run: { id: 't1', mode: 'team', status: 'done', awaitingReply: true }, plan: null };

// [문장, 기대 모드, 방(기본 fresh), 선택 사항]
const cases = [
  // 실행 지시 → 쓰기 모드(켜진 참여자 셋이면 협업)
  ['진행해', 'team'],
  ['진행해줘', 'team'],
  ['진행해 주세요', 'team'],
  ['진행시켜', 'team'],
  ['그대로 진행해', 'team'],
  ['위에서 정한 대로 해', 'team'],
  ['그럼 시작해', 'team'],
  ['홈 화면 고쳐줘', 'team'],
  ['로그인 버튼 색 바꿔 줘', 'team'],
  ['설정 화면에 다크 모드 토글 추가해줘', 'team'],
  ['README에 설치 방법 반영해', 'team'],
  ['남은 테스트 마무리해', 'team'],
  ['배포까지 마무리해라', 'team'],
  ['푸시까지 끝내줘', 'team'],
  ['수정까지 마저 해줘', 'team'],
  ['작업까지 말끔히 끝내줘', 'team'],
  ['네 좋아요, 그렇게 해주세요', 'team'],
  ['ㄱㄱ', 'team'],
  ['고쳐', 'team'],
  ['이거 왜 이래? 고쳐줘', 'team'],
  ['API는 건드리지 말고 홈 화면만 고쳐 줘', 'team'],
  ['고치고 테스트 결과 확인해줘', 'team'],
  ['수정해서 결과 알려줘', 'team'],
  ['홈 화면 고쳐줄래?', 'team'],
  ['이거 고쳐 줄 수 있어?', 'team'],
  ['역할 나눠서 진행해', 'team'],
  ['go ahead', 'team'],
  ['Please fix the login bug', 'team'],
  ['implement the search page', 'team'],
  ['do it', 'team'],
  // 한 명 지목 → 그 사람의 작업
  ['@클로 가이드 수정해', 'work'],
  ['@코덱 테스트 고쳐줘', 'work'],
  ['@안티 진행해', 'work'],
  // 일부만 지목 → 부른 사람끼리 나누는 작업, 모두 지목 → 협업
  ['@클로 @코덱 같이 고쳐줘', 'work'],
  ['@클로 @코덱 @안티 같이 고쳐줘', 'team'],
  // 켜진 참여자가 한 명뿐 → 작업
  ['진행해', 'work', fresh, { enabled: ['codex'] }],
  ['홈 화면 고쳐줘', 'work', fresh, { enabled: ['claude'] }],
  // 질문 → 논의
  ['이거 왜 이래?', 'discuss'],
  ['이거 왜 이래', 'discuss'],
  ['이 함수는 뭐야?', 'discuss'],
  ['로그인이 왜 안 되지', 'discuss'],
  ['이거 어떻게 해', 'discuss'],
  ['진행해?', 'discuss'],
  ['홈 화면 고칠까?', 'discuss'],
  ['이렇게 고치면 어때', 'discuss'],
  ['What does this function do?', 'discuss'],
  ['고쳐줘. 근데 이거 왜 이래?', 'discuss'],
  // 읽기 전용·의견 → 논의
  ['어떻게 생각해?', 'discuss'],
  ['수정하지 말고 설명만 해줘', 'discuss'],
  ['코드 수정 없이 원인만 알려줘', 'discuss'],
  ['검토만 하고 진행해', 'discuss'],
  ['설명해줘', 'discuss'],
  ['이 구조 검토해 줘', 'discuss'],
  ['버그 원인 찾아줘', 'discuss'],
  ['설명 부탁해', 'discuss'],
  ['각자 의견 줘', 'discuss'],
  ['explain the build step', 'discuss'],
  ['what do you think? go ahead if fine', 'discuss'],
  // 부정문 → 논의
  ['수정하지 마', 'discuss'],
  ['배포하지 마', 'discuss'],
  ['건드리지 마세요', 'discuss'],
  ['아직 진행하지 마', 'discuss'],
  ['진행하지 말고 기다려', 'discuss'],
  ["don't change anything yet", 'discuss'],
  // 인용문·남의 말 → 논의
  ['아까 진행해라고 했잖아', 'discuss'],
  ['"진행해"라고 했어', 'discuss'],
  ['코덱이 고쳐 달라고 했는데', 'discuss'],
  ['클로가 “그대로 진행해”라고 하던데', 'discuss'],
  // 허락 질문 → 논의
  ['진행해도 돼?', 'discuss'],
  ['진행해도 돼', 'discuss'],
  ['이 파일 고쳐도 될까', 'discuss'],
  ['Can we fix this?', 'discuss'],
  // 지시가 아닌 말 → 논의
  ['진짜 고마워', 'discuss'],
  ['수정하고 싶어', 'discuss'],
  ['진행해서 문제가 생겼어', 'discuss'],
  ['좋네', 'discuss'],
  // 계획 신호 → 계획
  ['계획 세워줘', 'plan'],
  ['계획부터 세우자', 'plan'],
  ['설치 문서 보완 계획만 짜 줘', 'plan'],
  ['어떻게 나눌지 정해 줘', 'plan'],
  ['역할 분담 정해줘', 'plan'],
  ['make a plan for the refactor', 'plan'],
  ['계획대로 진행해', 'team'],
  ['계획 세워야 할까?', 'discuss'],
  // 검토 대기 계획이 있으면 계획으로 가지 않음
  ['계획 세워줘', 'discuss', pendingPlan],
  ['새 계획 세워서 진행해', 'team', pendingPlan],
  ['진행해', 'team', pendingPlan],
  // 협업 질문에 답하는 중이면 협업으로 이어감
  ['A안으로 해 주세요', 'team', teamWaiting],
  ['B안', 'team', teamWaiting],
  ['수정하지 마', 'discuss', teamWaiting],
  // 작업 세션 대상: 실행 지시면 이어가기(work), 아니면 논의. 계획·협업은 고르지 않음
  ['진행해', 'work', fresh, { taskId: 't' }],
  ['테스트 마저 고쳐줘', 'work', fresh, { taskId: 't' }],
  ['계획 세워줘', 'discuss', fresh, { taskId: 't' }],
  ['지금 상태 설명해줘', 'discuss', fresh, { taskId: 't' }],
  ['왜 실패했어?', 'discuss', fresh, { taskId: 't' }],
  ['진행해도 돼?', 'discuss', fresh, { taskId: 't' }],
  // 컴퓨터 사용: 지시면 협업, 아니면 논의(작업 세션 대상이면 지시 시 work)
  ['화면 보고 고쳐줘', 'team', fresh, { computerUse: true }],
  ['화면 확인해줘', 'discuss', fresh, { computerUse: true }],
  ['화면 보고 고쳐줘', 'work', fresh, { computerUse: true, taskId: 't' }],
];

test('resolveAutoMode 표: 실행 지시는 쓰기 모드, 질문·읽기 전용·부정문·인용·허락 질문은 논의', () => {
  assert(cases.length >= 50, '표 테스트는 50건 이상');
  const wrong = [];
  for (const [text, expected, room = fresh, options = {}] of cases) {
    const mentioned = options.taskId ? [] : recipients(text);
    const { mode, reason } = resolveAutoMode(room, text, { enabled: all, mentioned, ...options });
    assert.match(reason, /^[a-z-]+$/u, 'reason은 짧은 영문 코드');
    if (mode !== expected) wrong.push(`${text} → ${mode}(${reason}), 기대 ${expected}`);
  }
  assert.deepEqual(wrong, []);
});

test('resolveAutoMode는 판단 이유 코드를 남긴다', () => {
  const reason = text => resolveAutoMode(fresh, text, { enabled: all }).reason;
  assert.equal(reason('진행해'), 'directive');
  assert.equal(reason('이거 왜 이래?'), 'question');
  assert.equal(reason('수정하지 말고 설명만 해줘'), 'read-only');
  assert.equal(reason('계획 세워줘'), 'plan-cue');
  assert.equal(reason('진행해도 돼?'), 'permission');
  assert.equal(reason('진행해도 돼'), 'permission');
  assert.equal(reason('아까 진행해라고 했잖아'), 'quoted');
  assert.equal(reason('좋네'), 'default');
  assert.equal(resolveAutoMode(teamWaiting, 'B안', { enabled: all }).reason, 'team-reply');
  assert.equal(resolveAutoMode(fresh, '진행해', { enabled: all, taskId: 't' }).reason, 'task-directive');
  assert.equal(resolveAutoMode(fresh, '설명해줘', { enabled: all, taskId: 't' }).reason, 'task-read');
  assert.equal(resolveAutoMode(fresh, '고쳐줘', { enabled: all, computerUse: true }).reason, 'computer-use');
  assert.deepEqual(resolveAutoMode(fresh, '', { enabled: all }), { mode: 'discuss', reason: 'default' });
  assert.deepEqual(resolveAutoMode(fresh, null, { enabled: all }), { mode: 'discuss', reason: 'default' });
});

test('짧은 지시가 논의 직후에 오면 직전 논의 결론을 이어받는다(carry)', () => {
  for (const text of ['진행해', '진행해줘', '그대로 진행해', '위에서 정한 대로 해', '네 진행해 주세요', 'ㄱㄱ', 'go ahead', '이어서 진행해']) {
    assert.equal(isBareDirective(text), true, text);
    assert.equal(resolveAutoMode(afterDiscussion, text, { enabled: all }).carry, true, text);
  }
  assert.equal(isBareDirective('홈 화면 고쳐줘'), false);
  assert.equal(refersToPrior('A안으로 진행해'), true);
  assert.equal(resolveAutoMode(afterDiscussion, 'A안으로 진행해', { enabled: all }).carry, true);
  assert.equal(resolveAutoMode(afterDiscussion, '홈 화면 고쳐줘', { enabled: all }).carry, undefined, '구체적인 작업 내용이 있으면 붙이지 않는다');
  assert.equal(resolveAutoMode(fresh, '진행해', { enabled: all }).carry, undefined, '직전 실행이 논의가 아니면 붙이지 않는다');
  assert.equal(resolveAutoMode({ run: { mode: 'discuss', status: 'error' } }, '진행해', { enabled: all }).carry, undefined, '실패한 논의는 붙이지 않는다');
  assert.equal(resolveAutoMode(afterDiscussion, '이거 왜 이래?', { enabled: all }).carry, undefined);
});

test('writeBlocked는 까지+마무리·마쳐·말끔히 같은 실행 지시를 금지문으로 오탐하지 않는다', () => {
  for (const okText of ['배포까지 마무리해라', '커밋까지 마쳐줘', '수정까지 마저 해줘', '작업까지 말끔히 끝내줘']) {
    assert.equal(writeBlocked(okText), '', okText);
  }
  for (const blockedText of ['배포하지 마', '수정하지 말고 기다려', '건드리지 마세요']) {
    assert.equal(writeBlocked(blockedText), 'forbidden', blockedText);
  }
});

test('입력 상태 줄은 자동 실행이 실제로 고른 방식을 알린다', () => {
  const running = { id: 'r', mode: 'team', requestedMode: 'auto', status: 'running', stage: '요청 접수' };
  assert.deepEqual(composeStage({ run: running, busy: true }), { text: '자동 · 협업으로 진행 중', error: false });
  assert.deepEqual(composeStage({ run: { ...running, mode: 'discuss' }, busy: true }), { text: '자동 · 논의로 진행 중', error: false });
  assert.deepEqual(composeStage({ run: { ...running, status: 'done' }, busy: true }), { text: '', error: false }, '보내는 중에는 이전 실행을 쓰지 않는다');
  assert.deepEqual(composeStage({ run: { ...running, mode: 'team', status: 'done', stage: '협업 작업 완료' } }), { text: '자동 · 협업 작업 완료', error: false });
  assert.deepEqual(composeStage({ run: { ...running, mode: 'work', status: 'done', stage: '완료' } }), { text: '자동 · 작업 · 완료', error: false });
  assert.deepEqual(composeStage({ run: { ...running, mode: 'plan', status: 'done', stage: '검토할 계획 준비됨' } }), { text: '자동 · 검토할 계획 준비됨', error: false });
  const failed = { ...running, status: 'error', stage: '응답 실패' };
  assert.deepEqual(composeStage({ run: failed, entries: [{ runId: 'r', error: true }] }), { text: '자동 · 협업', error: false }, '실패는 목록이 알리고 고른 방식만 남긴다');
  assert.deepEqual(composeStage({ run: { id: 'x', mode: 'team', status: 'running', stage: '진행' }, busy: true }), { text: '', error: false }, '직접 고른 실행은 그대로');
});

async function until(check) {
  for (let i = 0; i < 150; i++) {
    if (check()) return;
    await wait(30);
  }
  assert.fail('Run did not settle in time');
}

async function sandbox(t) {
  const directory = await mkdtemp(join(tmpdir(), 'quorum-auto-'));
  t.after(() => rm(directory, { recursive: true, force: true }));
  return { store: openStore(directory), emptyWorkspace: directory };
}

function discussedRoom(store, id) {
  const conclusion = '결론: 클로가 홈 화면 문구를, 코덱이 테스트를 맡습니다. ' + '세부 기준 '.repeat(200) + '끝 문장: 배포는 하지 않습니다.';
  const room = {
    id, name: id, workspace: '/example', demo: false, sessions: {}, tasks: [],
    messages: [
      { id: 'u1', author: 'user', text: '홈 화면을 어떻게 나눌지 논의해 줘', at: '2026-12-01T00:00:00.000Z', runId: 'd1' },
      { id: 'o1', author: 'claude', text: '숨은 의견', at: '2026-12-01T00:00:01.000Z', runId: 'd1', opinion: true, relayed: true },
      { id: 'c1', author: 'codex', text: conclusion, at: '2026-12-01T00:00:02.000Z', runId: 'd1', coordinator: true },
    ],
    run: { id: 'd1', mode: 'discuss', status: 'done', stage: '논의 정리 완료', startedAt: '2026-12-01T00:00:00.000Z' },
  };
  store.data.rooms.push(room);
  return { room, conclusion };
}

const safety = '이 실행은 승인받은 범위의 로컬 작업입니다. 외부 전송, 커밋, 푸시, 배포는 별도 요청이 있을 때 진행합니다.';

test('직전 논의 결론은 원래 1,000자에서 잘려 전달되므로, 자동 짧은 지시의 배정 턴에 결론 전체를 따로 붙인다', async t => {
  const args = await sandbox(t);
  const { room, conclusion } = discussedRoom(args.store, 'auto-carry-team');
  const calls = [];
  const app = createCollaboration({ ...args, publish() {}, snapshot: async () => ({ kind: 'not-git' }), async provider(agent, options) {
    calls.push({ agent, ...options });
    if (options.stage === 'consult') return JSON.stringify({ message: '동의 ' + agent, questions: [] });
    if (options.stage === 'team-assign') {
      return JSON.stringify({ message: '나눴습니다.', tasks: [{ agent: 'claude', title: '문구', instruction: '홈 화면 문구' }], questions: [] });
    }
    return options.writable ? '완료했습니다.\nHABLYU_RESULT done' : '정리했습니다.';
  } });
  app.start(room, { text: '진행해', mode: 'team', requestedMode: 'auto', autoReason: 'directive', carry: true });
  await until(() => room.run.status === 'done');
  const assign = calls.find(call => call.stage === 'team-assign');
  // 원래 경로(관련 직전 대화)에도 결론 앞부분은 있지만 끝 문장은 잘린다.
  assert.match(assign.prompt, /관련 직전 대화 \(JSON 데이터\): .*결론: 클로가 홈 화면 문구를/u);
  const before = assign.prompt.slice(0, assign.prompt.indexOf('직전 논의 결론 (참고 데이터)'));
  assert(!before.includes('끝 문장: 배포는 하지 않습니다.'), '관련 직전 대화는 1,000자에서 잘린다');
  assert(assign.prompt.includes('직전 논의 결론 (참고 데이터): ' + JSON.stringify(conclusion.length > 2600 ? conclusion.slice(0, 2600) + '…' : conclusion)));
  assert(assign.prompt.includes('끝 문장: 배포는 하지 않습니다.'));
  assert(!assign.prompt.includes('숨은 의견'), '숨은 의견은 결론으로 쓰지 않는다');
  assert.equal(room.run.mode, 'team');
  assert.equal(room.run.requestedMode, 'auto');
  assert.equal(room.run.autoReason, 'directive');
  assert.equal(room.run.carriedFrom, 'd1');
  assert.equal(room.messages.find(item => item.author === 'user' && item.runId === room.run.id).text, '진행해', '사용자 메시지 원문은 그대로');
  assert(calls.filter(call => call.writable).every(call => call.prompt.includes(safety)));
});

test('자동이 고른 작업에도 협업과 같은 안전 문장이 들어가고, 직접 고른 작업 지시문은 그대로다', async t => {
  const args = await sandbox(t);
  const run = async (id, extra) => {
    const { room } = discussedRoom(args.store, id);
    const calls = [];
    const app = createCollaboration({ ...args, publish() {}, snapshot: async () => ({ kind: 'not-git' }), async provider(agent, options) {
      calls.push({ agent, ...options });
      if (options.stage === 'assign') return JSON.stringify({ message: '배정했습니다.', tasks: [{ agent: 'claude', title: '문구', instruction: '홈 화면 문구' }] });
      return options.writable ? '완료했습니다.\nHABLYU_RESULT done' : '정리했습니다.';
    } });
    app.start(room, { text: '진행해', mode: 'work', ...extra });
    await until(() => room.run.status === 'done');
    return { room, calls };
  };
  const auto = await run('auto-work', { requestedMode: 'auto', autoReason: 'directive', carry: true });
  assert(auto.calls.find(call => call.stage === 'assign').prompt.includes('직전 논의 결론 (참고 데이터)'));
  assert(auto.calls.find(call => call.writable).prompt.includes(safety));
  assert.equal(auto.room.history.at(-1).requestedMode, 'auto');
  const manual = await run('manual-work', {});
  assert(!manual.calls.find(call => call.stage === 'assign').prompt.includes('직전 논의 결론 (참고 데이터)'));
  assert(!manual.calls.find(call => call.writable).prompt.includes(safety), '직접 고른 작업의 지시문은 바뀌지 않는다');
  assert.equal(manual.room.run.requestedMode, undefined);
});

test('한 명만 지목한 자동 작업은 배정 턴이 없어 직전 논의 결론을 작업 턴에 붙인다', async t => {
  const args = await sandbox(t);
  const { room } = discussedRoom(args.store, 'auto-mention');
  const calls = [];
  const app = createCollaboration({ ...args, publish() {}, snapshot: async () => ({ kind: 'not-git' }), async provider(agent, options) {
    calls.push({ agent, ...options });
    return '완료했습니다.\nHABLYU_RESULT done';
  } });
  app.start(room, { text: '@클로 진행해', mode: 'work', requestedMode: 'auto', autoReason: 'directive', carry: true });
  await until(() => room.run.status === 'done');
  assert.deepEqual(calls.map(call => [call.agent, call.stage]), [['claude', 'work']]);
  assert(calls[0].prompt.includes('직전 논의 결론 (참고 데이터)'));
  assert(calls[0].prompt.includes(safety));
});

test('메시지 API: auto는 진행자 판단 턴으로 접수하고(CLI가 없으면 규칙 대체 경로), 대상을 직접 정한 경우는 규칙, 잘못된 모드는 400이다', async t => {
  const data = await mkdtemp(join(tmpdir(), 'quorum-auto-http-'));
  const workspace = await mkdtemp(join(tmpdir(), 'quorum-auto-ws-'));
  const child = spawn(process.execPath, ['server.js'], {
    env: {
      ...process.env, PORT: '0', HABLYU_DATA_DIR: data,
      CLAUDE_BIN: '/nonexistent/claude', CODEX_BIN: '/nonexistent/codex', AGY_BIN: '/nonexistent/agy',
    },
  });
  const exit = once(child, 'exit');
  t.after(async () => {
    child.kill('SIGTERM');
    await exit;
    await rm(data, { recursive: true, force: true });
    await rm(workspace, { recursive: true, force: true });
  });
  const [output] = await once(child.stdout, 'data');
  const base = output.toString().match(/http:\/\/127\.0\.0\.1:\d+/u)[0];
  const post = (path, body) => fetch(base + path, { method: 'POST', headers: { origin: base, 'content-type': 'application/json' }, body: JSON.stringify(body) });
  const room = await post('/api/rooms', { name: '자동 방', workspace }).then(r => r.json());
  const send = body => post('/api/rooms/' + room.id + '/message', body);
  const settle = async () => {
    for (let i = 0; i < 200; i++) {
      const current = await fetch(base + '/api/rooms/' + room.id).then(r => r.json());
      if (current.run && !['running', 'stopping'].includes(current.run.status)) return current;
      await wait(50);
    }
    assert.fail('run did not settle');
  };

  for (const mode of ['automatic', '', undefined, 'AUTO']) {
    assert.equal((await send({ text: '진행해', mode })).status, 400, String(mode));
  }
  // CLI를 막아 판단 턴이 실패하므로 규칙 결과로 이어서 진행하고, 대체 경로를 탔다는 표시(autoFallback)를 남긴다.
  // 접수 응답은 판단 전이라 mode가 'auto'다.
  const expected = [['진행해', 'team', 'directive'], ['이거 왜 이래?', 'discuss', 'question'], ['계획 세워줘', 'plan', 'plan-cue']];
  for (const [text, mode, reason] of expected) {
    const response = await send({ text, mode: 'auto' });
    assert.equal(response.status, 202, text);
    const accepted = await response.json();
    assert.equal(accepted.mode, 'auto', text);
    assert.equal(accepted.requestedMode, 'auto');
    const current = await settle();
    assert.equal(current.run.id, accepted.runId);
    assert.equal(current.run.mode, mode, text);
    assert.equal(current.run.requestedMode, 'auto');
    assert.equal(current.run.autoReason, reason);
    assert.equal(current.run.autoFallback, 'failed', text);
    assert.equal(current.messages.filter(item => item.author === 'user' && item.runId === accepted.runId).length, 1, '사용자 메시지는 한 번만 남는다');
  }
  // 컴퓨터 사용을 켠 자동 메시지도 판단 턴으로 접수한다. 판단 턴이 실패하면 규칙(computer-use)으로 이어간다.
  {
    const response = await send({ text: '화면 확인해줘', mode: 'auto', computerUse: true });
    assert.equal(response.status, 202);
    const accepted = await response.json();
    assert.equal(accepted.mode, 'auto');
    const current = await settle();
    assert.equal(current.run.mode, 'discuss');
    assert.equal(current.run.computerUse, true);
    assert.equal(current.run.autoReason, 'computer-use');
    assert.equal(current.run.autoFallback, 'failed');
  }
  // 대상을 직접 정한 경우(@이름 한 명)는 판단 턴 없이 규칙으로 정하고 접수 응답에 실제 모드를 준다.
  for (const [body, mode, reason] of [
    [{ text: '@클로 가이드 수정해', mode: 'auto' }, 'work', 'directive'],
  ]) {
    const response = await send(body);
    assert.equal(response.status, 202, body.text);
    const accepted = await response.json();
    assert.equal(accepted.mode, mode, body.text);
    const current = await settle();
    assert.equal(current.run.mode, mode);
    assert.equal(current.run.autoReason, reason);
    assert.equal(current.run.autoFallback, undefined);
  }
  // 예시 방도 규칙 그대로다.
  const demo = await post('/api/rooms/demo/message', { text: '진행해', mode: 'auto' });
  assert.equal(demo.status, 202);
  assert.equal((await demo.json()).mode, 'team');
  const direct = await send({ text: '진행해', mode: 'discuss' });
  assert.equal(direct.status, 202);
  const directBody = await direct.json();
  assert.equal(directBody.mode, 'discuss');
  assert.equal(directBody.requestedMode, undefined);
  const current = await settle();
  assert.equal(current.run.requestedMode, undefined, '직접 고른 모드는 그대로');

  // 폴더 없는 방에서도 판단 턴은 읽기 전용이라 접수한다. 쓰기 방식으로 이어지면 실행하지 않고 지금과 같은 안내를 남긴다.
  const bare = await post('/api/rooms', { name: '폴더 없음' }).then(r => r.json());
  const refused = await post('/api/rooms/' + bare.id + '/message', { text: '진행해', mode: 'auto' });
  assert.equal(refused.status, 202);
  let bareRoom;
  for (let i = 0; i < 200; i++) {
    bareRoom = await fetch(base + '/api/rooms/' + bare.id).then(r => r.json());
    if (bareRoom.run && !['running', 'stopping'].includes(bareRoom.run.status)) break;
    await wait(50);
  }
  assert.equal(bareRoom.messages.at(-1).author, 'system');
  assert.equal(bareRoom.messages.at(-1).text, '프로젝트 폴더를 지정한 뒤 작업을 요청하세요.');
  assert.equal(bareRoom.tasks.length, 0);
});

test('화면: 자동 칸이 맨 앞이고 기본 선택이며, 방을 바꾸거나 대상을 고르면 자동으로 돌아간다', async () => {
  const html = await readFile(new URL('../public/index.html', import.meta.url), 'utf8');
  const app = await readFile(new URL('../public/app.js', import.meta.url), 'utf8');
  const segment = html.slice(html.indexOf('<div class="mode-segment"'), html.indexOf('</div>', html.indexOf('<div class="mode-segment"')));
  const buttons = [...segment.matchAll(/data-mode="([a-z]+)"/g)].map(m => m[1]);
  assert.deepEqual(buttons, ['auto', 'discuss', 'team', 'plan', 'work']);
  assert.match(segment, /<button type="button" class="mode-seg-btn is-active" data-mode="auto" aria-pressed="true">자동<\/button>/);
  assert.match(html, /<select id="mode" class="sr-only" aria-describedby="mode-hint"><option value="auto" selected>자동<\/option>/);
  assert.match(html, /<span id="mode-hint">진행자가 내용을 보고 답하거나 일을 나눠 맡깁니다\.<\/span>/);
  assert.doesNotMatch(app, /\$\('mode'\)\.value = 'discuss'/, '기본값으로 되돌리는 곳은 모두 자동');
  assert.equal([...app.matchAll(/\$\('mode'\)\.value = 'auto'/g)].length, 3);
  assert.match(app, /if \(mode\.selectedOptions\[0\]\?\.disabled\) mode\.value = 'auto';/);
  assert.match(app, /btn\.setAttribute\('aria-pressed', String\(mode\.value === btn\.dataset\.mode\)\);/);
});

test('회귀 방지: 620px 이하 공용 대상에서는 모드 칸 다섯 개를 버튼 하나로 접어 보낼 대상 자리를 지킨다', async () => {
  const html = await readFile(new URL('../public/index.html', import.meta.url), 'utf8');
  const css = await readFile(new URL('../public/styles.css', import.meta.url), 'utf8');
  const app = await readFile(new URL('../public/app.js', import.meta.url), 'utf8');
  const narrow = css.slice(css.indexOf('@media (max-width: 620px)'));
  const shared = '.composer-toolbar:not(:has(#clear-target-task:not([hidden])))';
  // 다섯 칸(44px × 5)이 그대로 보이면 390px에서 '공용 채팅' 선택이 36px로 줄어 글자가 잘렸습니다(main 77px).
  assert(narrow.includes(shared + ' #mode-segment { display: none; }'), '좁은 화면 공용 대상에서는 모드 칸 묶음을 숨긴다');
  assert(narrow.includes(shared + ' .mode-menu-wrap { display: inline-flex; }'), '대신 접은 버튼 하나를 보인다');
  assert.match(css.slice(0, css.indexOf('@media (max-width: 620px)')), /\.mode-menu-wrap, \.mode-menu-title \{ display: none; \}/, '넓은 화면은 다섯 칸 그대로');
  assert.doesNotMatch(narrow, /:has\(#clear-target-task:not\(\[hidden\]\)\) #mode-segment \{ display: none/, '작업 세션 대상에서는 칸을 그대로 둔다');
  assert.match(html, /<button type="button" id="mode-menu-trigger" class="mode-menu-trigger mode-seg-btn is-active" popovertarget="mode-menu" aria-haspopup="menu" aria-expanded="false" aria-label="실행 방식: 자동">/);
  assert.match(html, /<div id="mode-menu" class="mode-menu" popover role="menu" aria-label="실행 방식">/);
  const items = [...html.matchAll(/class="mode-menu-item" role="menuitemradio" aria-checked="(true|false)" data-mode="([a-z]+)"/g)].map(m => [m[2], m[1]]);
  assert.deepEqual(items, [['auto', 'true'], ['discuss', 'false'], ['team', 'false'], ['plan', 'false'], ['work', 'false']]);
  assert.match(narrow, /\.mode-menu:popover-open \{ position: fixed; inset: auto 10px calc\(10px \+ env\(safe-area-inset-bottom, 0px\)\);/, '입력 도구 목록과 같은 아래 시트');
  assert.match(app, /\$\('mode-menu-trigger'\)\.setAttribute\('aria-expanded', String\(open\)\);/);
  assert.match(app, /\$\('mode-menu'\)\.hidePopover\(\);\n    \$\('mode-menu-trigger'\)\.focus\(\);/, '고르면 닫고 버튼으로 초점을 돌린다');
});

test('자동 규칙 폴백: 명시적 리뷰·설계검증·레드팀·정족수 합의 요청은 consensus + 해당 preset으로 라우팅한다', () => {
  assert.deepEqual(resolveAutoMode(fresh, '코드 리뷰해 줘', { enabled: all }), { mode: 'consensus', preset: 'review', reason: 'consensus-cue' });
  assert.deepEqual(resolveAutoMode(fresh, 'PR #42 리뷰 부탁해', { enabled: all }), { mode: 'consensus', preset: 'review', reason: 'consensus-cue' });
  assert.deepEqual(resolveAutoMode(fresh, '아키텍처 검증해 줘', { enabled: all }), { mode: 'consensus', preset: 'architecture', reason: 'consensus-cue' });
  assert.deepEqual(resolveAutoMode(fresh, '기획서 레드팀 돌려 줘', { enabled: all }), { mode: 'consensus', preset: 'redteam', reason: 'consensus-cue' });
  assert.deepEqual(resolveAutoMode(fresh, '정족수 합의로 결정하자', { enabled: all }), { mode: 'consensus', preset: 'general', reason: 'consensus-cue' });
  assert.equal(resolveAutoMode(fresh, '코드 리뷰해 줘', { enabled: ['codex'] }).mode, 'discuss', '참여자가 1명뿐이면 합의 대신 논의');
  assert.equal(resolveAutoMode(fresh, '코드 리뷰 하지 마', { enabled: all }).mode, 'discuss', '부정 명령은 합의 아님');
});

test('질문 카드 답변("질문? → 허용")은 앞의 허락 질문 접두어를 벗겨 writeBlocked/permission에 걸리지 않는다', () => {
  const reply = [
    '검증용 개발자 계정 1개와 Sandbox 프로젝트 1개를 dev에 만들어도 될까요? → 테스트 계정·프로젝트 생성 허용',
    '웹훅 수신에는 기존 사내 테스트 URL을 쓸까요, 외부 테스트 터널을 사용해도 될까요? → 외부 테스트 터널 허용',
  ].join('\n');
  assert.equal(stripQuestionReply(reply), '테스트 계정·프로젝트 생성 허용\n외부 테스트 터널 허용');
  assert.equal(writeBlocked(reply), '');
  assert.notEqual(resolveAutoMode(fresh, reply, { enabled: all }).reason, 'permission');
  assert.equal(stripQuestionReply('A → B로 진행해'), 'A → B로 진행해', '물음표 없는 일반 화살표 문장은 유지한다');
});
