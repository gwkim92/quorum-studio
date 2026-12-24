import assert from 'node:assert/strict';
import test from 'node:test';
import { connectPreflight } from '../public/project-recovery.js';
import { failureKind, runLabel } from '../public/ui-format.js';
import { composeStage, resultBadge } from '../public/layout-rules.js';
import { retryGroups, retrySummary } from '../public/feed-groups.js';

// Exercise the controller with a tiny DOM and the same GET/POST boundary as the native app.
function fixture(enabled = true) {
  const node = (tag, cls, textContent = '') => ({
    tag, cls, textContent, children: [], open: false,
    classList: { add() {}, remove() {}, toggle() {} },
    append(...items) { this.children.push(...items); },
    replaceChildren(...items) { this.children = items; },
    close() { this.open = false; },
  });
  const byId = {};
  const $ = id => byId[id] ??= node(id);
  const button = (cls, text, click) => ({ ...node('button', cls, text), click });
  const room = {
    id: 'local', name: '게임', workspace: '/game', run: { id: 'run', status: 'blocked' },
    tasks: [{ id: 'step1', title: 'Unity 실행', agent: 'codex', canRetryHost: true }, { id: 'step2' }],
  };
  const info = {
    workspace: room.workspace, runId: room.run.id, canSetHost: true,
    agents: [
      { id: 'codex', access: 'workspace', testShell: true }, { id: 'anti', access: 'host', detail: '명령 도구만 허용' },
      { id: 'claude', access: 'unavailable', detail: '로그인 확인' },
    ],
    checks: [{ label: 'Git', status: 'missing', required: true, detail: 'HEAD를 확인하세요.' }],
  };
  const calls = [], accepted = [];
  const state = { busy: false, get: () => info };
  const ui = connectPreflight({
    $, node, button, enabled, getRoom: () => room, busy: () => state.busy, openModal: dialog => { dialog.open = true; },
    route: id => '/rooms/' + id, accepted: (...args) => accepted.push(args),
    async api(path, body) {
      calls.push([path, body]);
      if (!body) return state.get();
      if (body.nativeConfirmHost) return { runId: 'next' };
      if ('alwaysHost' in body) info.alwaysHost = body.alwaysHost;
      if ('watch' in body) info.watching = body.watch;
    },
  });
  const contents = item => [item, ...item.children.flatMap(contents)];
  const all = () => contents($('preflight-results'));
  const find = text => all().find(el => el.textContent === text);
  return { ui, room, info, state, $, calls, accepted, find, text: () => all().map(el => el.textContent).join(' ') };
}

test('점검은 로컬 프로젝트에만 요청하고 권한, 필수 항목과 해결 방법을 표시한다', async () => {
  const remote = fixture(false);
  await remote.ui.sync();
  await remote.ui.open();
  assert.deepEqual(remote.calls, []);
  const { ui, room, $, text, calls } = fixture();
  room.demo = true;
  await ui.sync();
  room.demo = false;
  room.nativePreflightAvailable = false;
  await ui.sync();
  assert.equal(ui.available(), false);
  room.nativePreflightAvailable = true;
  room.workspace = '';
  await ui.sync();
  assert.deepEqual(calls, []);
  room.workspace = '/game';
  await ui.sync();
  await ui.sync();
  assert.equal(calls.length, 1);
  assert.match($('open-preflight').textContent, /필수 1건/);
  await $('open-preflight').onclick();
  assert.match(text(), /Codex 프로젝트 안에서 실행 · 테스트·빌드 실행 허용/);
  assert.match(text(), /Antigravity 호스트 실행 명령 도구만 허용/);
  assert.match(text(), /Claude Code 사용 불가 로그인 확인/);
  assert.match(text(), /Git 필수 · 누락 HEAD를 확인하세요/);
  await $('preflight-refresh').onclick();
  assert.equal(calls.length, 3);
  assert.ok(calls.every(([path, body]) => path === '/rooms/local/preflight' && !body));
});

test('고른 MCP 서버를 자동 작업에 연결하지 않으면 이유와 함께 알린다', async () => {
  const { ui, info, text, $ } = fixture();
  info.mcp = { connected: false, detail: '명령 없이 보낸 요청에는 연결하지 않습니다.' };
  await ui.sync();
  await ui.open();
  assert.match(text(), /MCP 서버 연결 안 함 명령 없이 보낸 요청에는 연결하지 않습니다/);
  assert.match($('open-preflight').textContent, /필수 1건/, 'it is information, not something to fix');
  info.mcp = null;
  await $('preflight-refresh').onclick();
  assert.doesNotMatch(text(), /MCP 서버/);
});

test('항상 허용은 현재 세션과 프로젝트에 명시적인 별도 확인을 요구하고 해제할 수 있다', async () => {
  const { ui, room, calls, find, text, $ } = fixture();
  await ui.sync();
  await ui.open();
  assert.equal(find('이 세션에서 Mac 실행 항상 허용').tag, 'summary');
  assert.match(text(), /네트워크, 셸에 전체 접근/);
  assert.equal(ui.alwaysHost(), false);
  const allow = find('항상 허용 확정');
  await allow.click();
  await allow.click();
  assert.equal(ui.alwaysHost(), true);
  assert.match($('open-preflight').textContent, /Mac 항상 허용/);
  assert.equal(find('이 작업에 한 번 허용하고 재시도'), undefined);
  await find('항상 허용 해제').click();
  assert.equal(ui.alwaysHost(), false);
  assert.deepEqual(calls.filter(([, body]) => body), [true, false].map(alwaysHost => [
    '/rooms/local/preflight', { alwaysHost, confirmRoom: room.id, workspace: room.workspace },
  ]));
});

test('호스트 재시도는 서버가 허용한 한 작업과 실행에만 승인을 전달한다', async () => {
  const { ui, info, calls, accepted, find, state, $ } = fixture();
  const label = '이 작업에 한 번 허용하고 재시도';
  info.canSetHost = false;
  await ui.sync();
  await ui.open('step2');
  assert.equal(find(label), undefined);
  assert.equal(find('항상 허용 확정'), undefined);
  await ui.open('step1');
  state.busy = true;
  await find(label).click();
  assert.equal(calls.some(([, body]) => body), false);
  state.busy = false;
  await find(label).click();
  assert.deepEqual(calls.at(-1), ['/rooms/local/retry-task', {
    taskId: 'step1', runId: 'run', workspace: '/game', nativeConfirmHost: 'local',
  }]);
  assert.deepEqual(accepted, [['local', 'next']]);
  assert.equal($('preflight-dialog').open, false);
});

test('자동 재개는 서버에서 점검 가능한 조건이 있을 때만 설정하거나 취소할 수 있다', async () => {
  const { ui, info, calls, find, $ } = fixture();
  await ui.sync();
  await ui.open();
  assert.equal(find('조건 충족 시 한 번 재개'), undefined);
  info.canWatch = true;
  await $('preflight-refresh').onclick();
  await find('조건 충족 시 한 번 재개').click();
  assert.match($('open-preflight').textContent, /자동 재개 대기/);
  assert.equal(find('이 작업에 한 번 허용하고 재시도'), undefined);
  await find('자동 재개 취소').click();
  assert.doesNotMatch($('open-preflight').textContent, /자동 재개 대기/);
  assert.deepEqual(calls.map(([, body]) => body).filter(Boolean), [{ runId: 'run', watch: true }, { runId: 'run', watch: false }]);
});

test('세션 변경 후 이전 점검 응답과 승인 버튼을 무시하고 현 프로젝트를 재확인한다', async () => {
  const { ui, room, state, info, find, $, calls } = fixture();
  await ui.sync();
  await ui.open();
  const allow = find('항상 허용 확정');
  let resolve;
  state.get = () => new Promise(done => { resolve = done; });
  const slow = $('preflight-refresh').onclick();
  room.id = 'next';
  room.workspace = '/next';
  state.get = () => ({ ...info, workspace: '/next', checks: [] });
  await ui.sync();
  resolve({ ...info, alwaysHost: true });
  await slow;
  await allow.click();
  assert.equal($('preflight-dialog').open, false);
  assert.equal(ui.alwaysHost(), false);
  assert.equal($('open-preflight').textContent, '실행 환경');
  assert.equal(calls.some(([, body]) => body), false);
  state.get = () => info;
  await ui.open();
  assert.match($('preflight-error').textContent, /프로젝트가 변경/);
  assert.equal(find('항상 허용 확정'), undefined);
});

test('이전 승인 오류도 원인에 따라 외부 조건, 계획 오류, 권한 대기로 구분한다', () => {
  const entry = { author: 'codex', runId: 'run', error: true, failure: { kind: 'approval' }, text: '안내 (TASK_BLOCKED)', blockedReason: 'external' };
  assert.equal(failureKind(entry), 'external');
  assert.equal(resultBadge({ entry }).state, 'blocked');
  const retry = retryGroups([entry, { author: 'system', retryOf: 'run' }]);
  assert.match(retrySummary(retry.groups[0]), /보류/);
  assert.equal(failureKind({ ...entry, text: '안내 (INVALID_PLAN)' }), 'plan');
  assert.equal(failureKind({ ...entry, text: '안내 (PROJECT_ACCESS)' }), 'permission');
  assert.equal(failureKind({ text: '안내 (INVALID_PLAN)' }), undefined);
  assert.equal(failureKind({ ...entry, author: 'user' }), 'approval');
  assert.equal(failureKind({ ...entry, error: false }), 'approval');
  assert.equal(runLabel({ status: 'error', failure: { kind: 'plan' } }), '계획 오류');
  const run = { status: 'blocked', failure: { kind: 'project' } };
  assert.equal(runLabel(run), '보류 · 프로젝트 점검 필요');
  assert.deepEqual(composeStage({ run }), { text: '보류 · 프로젝트 점검 필요', held: true, error: false });
  assert.match(composeStage({ run, tasks: [{ status: 'blocked' }] }).text, /프로젝트 점검 필요/);
});
