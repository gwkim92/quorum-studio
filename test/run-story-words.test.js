// 상태 하나는 어디서나 같은 말·그림·색으로 보입니다(사이드바, 확인할 세션, 상태 줄, 작업, 기록, 탭 제목, 프로젝트 현황).
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { RUN_STATES, runStageText, stageText } from '../public/run-state.js';
import { runStrip, stateLine } from '../public/layout-rules.js';
import { runLabel, taskStates } from '../public/ui-format.js';
import { pageTitle } from '../public/page-title.js';
import { runStatusLabels } from '../public/metrics-ui.js';
import { boardLabel, boardState, stepLabel } from '../public/project-board.js';
import { collectNeedsYouItems } from '../public/needs-you-ui.js';
import { createSidebarController } from '../public/sidebar-ui.js';
import { createStateMark, createStatusIcon } from '../public/uistacks-ui.js';
import { button, installDom, node } from './fixtures/mini-dom.js';

const outcomeRun = state => ({ id: 'r', status: state === 'failed' ? 'error' : 'done', stage: 'review', workflowId: 'w', outcome: { version: 1, state } });
const ended = ['done', 'unverified', 'accepted', 'needs_fix', 'blocked', 'failed', 'stopped', 'interrupted', 'answered', 'reverted', 'merge_pending'];

globalThis.requestAnimationFrame = run => run();
// 사이드바는 그린 목록에서 그 세션의 줄을 찾습니다.
function sidebarRow(value) {
  const list = node('nav'), filter = node('button');
  createSidebarController({ $: id => (id === 'rooms' ? list : filter), node, button, t: key => key, pathBase: path => path, relativeAge: () => '방금', agentIds: [],
    collapsedProjects: new Set(), projectKeyForRoom: () => '__general__', getRooms: () => [value], getRoom: () => null, selectRoom() {} }).renderRooms();
  return list.querySelector('.room-link');
}

test('실행 기록과 상태 줄은 서버가 보낸 결과를 같은 말로 적는다', () => {
  for (const state of ended) {
    const word = RUN_STATES[state].word;
    assert.equal(runLabel(outcomeRun(state)), word, state + ' 실행 기록');
    assert.deepEqual(stateLine(state), [{ text: word, error: RUN_STATES[state].tone === 'danger' }], state + ' 상태 줄');
  }
  assert.deepEqual(stateLine('idle'), [{ text: '', error: false }]);
});

test('서버가 완료라고 적은 기록이라도 스스로 돌린 검사가 통과하지 못했으면 완료로 읽히지 않는다', () => {
  const word = run => runLabel({ id: 'r', status: 'done', stage: '완료', ...run });
  assert.equal(word({ verification: { ok: true, status: 'passed' } }), RUN_STATES.done.word);
  assert.equal(word({ verification: { ok: false, status: 'failed' } }), RUN_STATES.needs_fix.word);
  assert.equal(word({ verification: { ok: false, status: 'not_run' } }), RUN_STATES.unverified.word);
  assert.equal(word({ quality: { ok: false } }), RUN_STATES.needs_fix.word, '필수 결과물이 빠졌다');
  assert.equal(word({ status: 'partial', verification: { ok: true, status: 'passed' } }), RUN_STATES.needs_fix.word, '일부만 끝났다');
  assert.equal(word({ verification: { ok: false, status: 'failed' }, outcome: { version: 1, state: 'accepted' } }), RUN_STATES.accepted.word, '서버의 결과가 있으면 그 말을 따른다');
});

test('상태 줄은 작업이 둘 이상일 때만 끝낸 수를 붙인다', () => {
  const text = (key, statuses) => stateLine(key, statuses.map(status => ({ status }))).map(part => part.text).join(' · ');
  assert.equal(text('done', ['done']), '완료');
  assert.equal(text('stopped', ['done', 'stopped', 'blocked']), '중단함 · 끝낸 작업 1/3');
  assert.equal(text('failed', ['done', 'done', 'error']), '실패 · 끝낸 작업 2/3');
});

test('단계 id는 어느 화면에도 영어로 나오지 않는다', () => {
  assert.equal(runStrip({ run: { status: 'running', stage: 'decide' } }).title, stageText('decide'));
  assert.equal(runStrip({ run: { status: 'running', stage: 'something-new' } }).title, '진행 중');
  assert.equal(pageTitle({ name: '결제', state: 'running', stage: runStageText({ status: 'running', stage: 'work' }) }), '작업 중 · 결제 · Quorum');
});

test('작업 상태도 같은 이름표에서 읽는다', () => {
  assert.equal(taskStates.done, RUN_STATES.step_done.word);
  assert.equal(taskStates.error, RUN_STATES.failed.word);
  assert.equal(taskStates.blocked, RUN_STATES.blocked.word);
  assert.equal(taskStates.stopped, RUN_STATES.stopped.word);
  assert.equal(taskStates.running, RUN_STATES.running.word);
  assert.equal(taskStates.waiting, RUN_STATES.queued.word, '다시 맡긴 작업은 서버가 waiting으로 적습니다');
  assert.equal(runStatusLabels.error, RUN_STATES.failed.word);
  assert.equal(runStatusLabels.stopped, RUN_STATES.stopped.word);
});

// 같은 것을 가리키는 옛말입니다. 앞은 화면에 쓰는 말, 뒤는 쓰지 않는 말입니다. '검증 안 됨'은 끝난 일의 상태 이름이고, 에이전트가 하는 일은 검토입니다.
const retired = {
  에이전트: /참여자|담당자/u, 세션: /채팅방|워크스페이스|현재 방/u, 작업: /(선행|남은|완료한|보류된|이) 단계|단계 완료|하위 작업|과제/u,
  검토: /리뷰|검증(?! 안 됨)/u, '변경 내용': /\bDiff\b|작업 트리/u, '테스트·빌드 실행': /테스트 셸/u, '전체 권한': /'전체 접근'/u,
  'Mac에서 직접 실행': /호스트|Mac 실행/u, Quorum: /쿠우룸/u, '프로젝트 폴더': /작업 폴더/u, '이어서 지시': /후속 지시/u,
};
const appSource = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
const between = (from, to) => appSource.slice(appSource.indexOf(from), appSource.indexOf(to));
const spoken = source => (source.replace(/^\s*(\/\/|\*|\/\*).*$/gmu, '').replace(/ \/\/ .*$/gmu, '')
  .match(/'(?:[^'\\\n]|\\.)*'|`[^`]*`/gu) || []).filter(text => /[가-힣]/u.test(text));

test('실행 화면은 한 가지를 한 이름으로 부른다', () => {
  const files = ['run-card', 'run-state', 'layout-rules', 'ui-format', 'page-title', 'quota-ui', 'project-recovery', 'diff-rail-ui', 'diff-review-ui', 'diff', 'project-board'];
  const sources = [...files.map(name => [name, readFileSync(new URL(`../public/${name}.js`, import.meta.url), 'utf8')]),
    ['app.js 계획·작업', between('const planDetail =', '// 요청한 에이전트가 이번 실행에서')], ['app.js 계획 확인', between('function inlinePlanExecutionMeta(', 'function syncInlinePlanControls(')],
    ['app.js 승인 카드', between('// 요청한 에이전트가 이번 실행에서', '// 계속 허용 목록의 표시 이름입니다')], ['app.js 작업 대화', between('function renderSplitTask(', 'function renderTaskReadOnly(')]];
  // 서버가 보낸 근거를 견주는 값은 화면에 쓰지 않습니다.
  const data = ["'선행 작업과 분리 검증'"];
  for (const [name, source] of sources) {
    for (const text of spoken(source)) {
      if (data.includes(text)) continue;
      for (const [use, old] of Object.entries(retired)) assert.doesNotMatch(text, old, `${name}: ${text} → ${use}`);
    }
  }
});

test('프로젝트 현황은 단계 id와 에이전트 id를 이름으로 적는다', () => {
  assert.equal(boardLabel('failed'), RUN_STATES.failed.word);
  assert.equal(boardLabel('error'), RUN_STATES.failed.word);
  assert.equal(boardLabel('stopped'), RUN_STATES.stopped.word);
  assert.equal(boardLabel('approval'), RUN_STATES.approval.word);
  assert.equal(boardLabel('waiting'), '응답 대기', '에이전트가 지금 하는 일');
  assert.equal(boardLabel('partial'), RUN_STATES.needs_fix.word, '실행 기록과 같은 말');
  assert.equal(boardLabel('a_new_state'), '알 수 없음');
  assert.equal(boardLabel(undefined), '');
  assert.equal(stepLabel('waiting'), RUN_STATES.queued.word, '계획의 작업');
  assert.equal(stepLabel('done'), RUN_STATES.step_done.word);
  assert.equal(boardLabel('done'), RUN_STATES.done.word, '세션의 결과');
  // 현황 자료에는 결과가 없어 같은 세션의 목록 줄을 함께 봅니다. 목록에 없으면 현황 자료만으로 정합니다.
  const row = { id: 'r', status: 'blocked', attention: 'blocked' };
  assert.equal(boardState(row, [{ id: 'other', state: 'done' }, { id: 'r', status: 'blocked', state: 'needs_fix' }]), 'needs_fix');
  assert.equal(boardState(row, []), 'blocked');
  const source = readFileSync(new URL('../public/project-board.js', import.meta.url), 'utf8');
  assert.match(source, /stageText\(r\.stage/u);
  assert.doesNotMatch(source, /\[a\.id, model/u);
});

test('사이드바는 실패를 연 뒤에도 실패로 보이고, 확인할 세션과 같은 말을 쓴다', t => {
  installDom(t);
  // 세션을 한 번 열면 attention이 비지만 결과는 그대로입니다.
  const opened = { id: 'a', name: '결제', status: 'error', attention: null };
  const row = sidebarRow(opened);
  assert.equal(row.querySelector('.us-status-icon').getAttribute('data-icon'), RUN_STATES.failed.icon);
  for (const state of ['needs_fix', 'unverified', 'blocked', 'merge_pending', 'interrupted']) {
    const value = { id: 'b', name: '환불', status: 'done', state, attention: 'review' };
    const line = sidebarRow(value);
    assert.match(line.textContent, new RegExp(RUN_STATES[state].short || RUN_STATES[state].word, 'u'), state);
    const [item] = collectNeedsYouItems([value]);
    assert.equal(item.kind, state);
  }
  assert.equal(collectNeedsYouItems([opened]).length, 0, '본 결과는 상태만 남고 확인할 세션에서는 빠진다');
  assert.equal(collectNeedsYouItems([{ id: 'c', name: '끝', status: 'done', state: 'done' }]).length, 0);
  assert.equal(collectNeedsYouItems([{ id: 'd', name: '답', status: 'done', state: 'answered' }]).length, 0);
});

test('상태 표시는 그림과 색만이 아니라 말도 함께 담는다', t => {
  installDom(t);
  for (const [key, info] of Object.entries(RUN_STATES)) {
    const mark = createStateMark(key);
    assert.equal(mark.dataset.state, key);
    assert.equal(mark.dataset.tone, info.tone);
    assert.equal(mark.textContent, info.word);
    assert.equal(createStatusIcon(key).getAttribute('data-icon'), info.icon);
  }
  // 색을 구분하지 못해도 모양으로 구분됩니다.
  const shape = key => createStatusIcon(key).querySelectorAll('path, circle, rect').map(part => [...part.attributes].join()).join('|');
  const icons = [...new Set(Object.values(RUN_STATES).map(info => info.icon))];
  const keyOf = icon => Object.keys(RUN_STATES).find(key => RUN_STATES[key].icon === icon);
  assert.equal(new Set(icons.map(icon => shape(keyOf(icon)))).size, icons.length);
});
