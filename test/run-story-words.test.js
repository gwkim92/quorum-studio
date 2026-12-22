// 상태 하나는 어디서나 같은 말·그림·색으로 보입니다(사이드바, 확인할 세션, 상태 줄, 작업, 기록, 탭 제목, 프로젝트 현황).
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { RUN_STATES, runStageText, stageText } from '../public/run-state.js';
import { composeStage, runStrip } from '../public/layout-rules.js';
import { runLabel, taskStates } from '../public/ui-format.js';
import { pageTitle } from '../public/page-title.js';
import { runStatusLabels } from '../public/metrics-ui.js';
import { boardLabel } from '../public/project-board.js';
import { collectNeedsYouItems } from '../public/needs-you-ui.js';
import { createSidebarController } from '../public/sidebar-ui.js';
import { createStateMark, createStatusIcon } from '../public/uistacks-ui.js';
import { button, installDom, node } from './fixtures/mini-dom.js';

const outcomeRun = state => ({ id: 'r', status: state === 'failed' ? 'error' : 'done', stage: 'review', workflowId: 'w', outcome: { version: 1, state } });
const ended = ['done', 'unverified', 'accepted', 'needs_fix', 'blocked', 'failed', 'stopped', 'interrupted', 'answered', 'reverted', 'merge_pending'];

const sidebar = createSidebarController({ node, button, relativeAge: () => '방금', getRoom: () => null, selectRoom() {} });
const sidebarRow = value => sidebar.renderSessionLink(value);

test('실행 기록과 상태 줄은 서버가 보낸 결과를 같은 말로 적는다', () => {
  for (const state of ended) {
    const word = RUN_STATES[state].word;
    assert.equal(runLabel(outcomeRun(state)), word, state + ' 실행 기록');
    const line = composeStage({ run: outcomeRun(state), tasks: [{ status: 'done', stepId: 'a' }] });
    assert.ok(line.text.startsWith(word), state + ' 상태 줄: ' + line.text);
  }
});

test('실패로 끝난 실행을 상태 줄이 완료로 적지 않는다', () => {
  // 검토 단계는 작업이 아니라서 작업 수만 세면 "1/1단계 완료"만 남습니다.
  const line = composeStage({ run: { id: 'r', status: 'error', error: 'REVIEW_BLOCKED', stage: 'review', workflowId: 'w' }, tasks: [{ status: 'done', stepId: 'a' }] });
  assert.match(line.text, /^실패/u);
  assert.equal(line.failed, true);
});

test('단계 id는 어느 화면에도 영어로 나오지 않는다', () => {
  assert.equal(runStrip({ run: { status: 'running', stage: 'decide' } }).title, stageText('decide'));
  assert.equal(runStrip({ run: { status: 'running', stage: 'something-new' } }).title, '진행 중');
  assert.equal(pageTitle({ name: '결제', state: 'running', stage: runStageText({ status: 'running', stage: 'work' }) }), '작업 중 · 결제 · Quorum');
  assert.equal(composeStage({ run: { status: 'done', stage: 'done', requestedMode: 'auto', mode: 'discuss' } }).text, '자동 · 논의 · 완료');
  assert.doesNotMatch(composeStage({ run: { status: 'done', stage: 'done', requestedMode: 'auto', mode: 'plan' } }).text, /done/u);
});

test('작업 상태도 같은 이름표에서 읽는다', () => {
  assert.equal(taskStates.done, RUN_STATES.done.word);
  assert.equal(taskStates.error, RUN_STATES.failed.word);
  assert.equal(taskStates.blocked, RUN_STATES.blocked.word);
  assert.equal(taskStates.stopped, RUN_STATES.stopped.word);
  assert.equal(taskStates.running, RUN_STATES.running.word);
  assert.equal(runStatusLabels.error, RUN_STATES.failed.word);
  assert.equal(runStatusLabels.stopped, RUN_STATES.stopped.word);
});

test('프로젝트 현황은 단계 id와 에이전트 id를 이름으로 적는다', () => {
  assert.equal(boardLabel('failed'), RUN_STATES.failed.word);
  assert.equal(boardLabel('error'), RUN_STATES.failed.word);
  assert.equal(boardLabel('stopped'), RUN_STATES.stopped.word);
  assert.equal(boardLabel('approval'), RUN_STATES.approval.word);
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
    const value = { id: 'b', name: '환불', status: 'done', state };
    const line = sidebarRow(value);
    assert.match(line.textContent, new RegExp(RUN_STATES[state].word, 'u'), state);
    const [item] = collectNeedsYouItems([value]);
    assert.equal(item.label, RUN_STATES[state].word, state);
  }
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
