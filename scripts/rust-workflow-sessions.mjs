import test from 'node:test';
import assert from 'node:assert/strict';
import { usesCoordinator } from '../lib/auto-mode.js';
import { nodeSession, messageFacts } from '../lib/session-policy.js';
import { createRustWorkflow } from '../lib/rust-workflow.js';
import { rustLibrary } from './rust-binary.mjs';

const { session } = createRustWorkflow(rustLibrary('quorum-workflow'));
const agents = ['anti', 'claude', 'codex'];

test('세션 주소와 하위 리소스를 두 서버에서 동일하게 처리한다', () => {
  const id = 'f'.repeat(36);
  const paths = ['events', 'message', 'mail', 'stop', 'steer', 'settings', 'approve-plan', 'dismiss-plan',
    'retry-task', 'resolve-task', 'ack-failure', 'retry-message', 'mcp-permission', 'mcp-allowed',
    'project-mcp', 'reset-session', 'git-info', 'diff', 'delete', 'files', 'restore-file', 'rollback',
    'restore-step', 'worktree-merge', 'worktree-remove', 'git-workflow', 'git-commit', 'git-pr', 'decisions',
    'consensus-decide', 'memory', 'markdown-memory', 'external-sessions', 'adopt-session', 'automations',
    'rules', 'compact', 'tree', 'file', 'symbols', 'diagnostics', 'daemons', 'artifacts', 'attachments',
    'terminal', 'daemons/stop', 'artifacts/delete', 'automations/delete', 'automations/toggle',
    'automations/' + id + '/trigger', 'attachments/' + id + '.jpeg', 'mail/' + id];
  for (const tail of paths) {
    const path = '/api/rooms/r-1/' + tail;
    const expected = ['r-1', ...tail.split('/')];
    assert.deepEqual(session.route({ path }), expected);
    assert.deepEqual(nodeSession.route({ path }), expected);
  }
  for (const tail of ['unknown', 'message/' + id, 'automations/toggle/trigger', 'delete/' + id, 'mail/stop',
    'attachments/' + id + '.exe', 'events/', 'stop/delete', 'mail/' + id + '/trigger']) {
    const path = '/api/rooms/r-1/' + tail;
    assert.equal(session.route({ path }), null);
    assert.equal(nodeSession.route({ path }), null);
  }
});

test('메시지 실행 조건, 지목과 질문 대기 처리 결과가 일치한다', () => {
  for (const mode of ['auto','work','team','ship','heal-ci','plan','discuss','consensus','invalid',null]) {
    for (const fields of [{}, { taskId: '' }, { fromRoom: false }, { worktree: 'hidden' }, { taskId: 't1', fromRoom: true },
      { preset: 'valid' }, { preset: 'invalid' }, { computerUse: 1 }, { computerUse: true }]) {
      const facts = messageFacts({ mode, ...fields }, ['valid']);
      assert.equal(session.message(facts), nodeSession.message(facts));
    }
  }
  for (const mode of ['auto', 'work', 'discuss']) for (const task of [false, true])
  for (const teamReply of [false, true]) for (const demo of [true, false])
  for (const computer of [true, false]) for (const mentions of [0, 1, 2]) {
    const room = { demo, run: { mode: 'team', awaitingReply: teamReply } };
    const coordinator = mode === 'auto' && usesCoordinator(room, { taskId: task, mentioned: agents.slice(0, mentions) });
    const expected = coordinator ? 'coordinator' : !computer && !task && mode !== 'work' ? 'continuation' : 'direct';
    assert.equal(session.entry({ mode, task, demo, computer, teamReply, mentions }), expected);
  }
});

test('기본 진행자, 사용량 제한, 답변자, 세션 간 요청 및 지정 담당자를 유지한다', () => {
  for (const mode of ['auto','team','discuss','work','consensus']) for (const limited of [[], ['claude'], ['claude','codex'], agents])
  for (const extra of [{}, { mail: true }, { previous: 'anti' }, { computer: true, previous: 'anti' },
    { selection: ['claude','codex','claude'] }, { task: 'claude' }, { mentioned: ['anti'] }, { mentioned: agents.slice(1) }]) {
    const data = { enabled: agents, preferred: 'claude', limited, mentioned: [], computer: false, mail: false, mode, ...extra };
    assert.deepEqual(session.dispatch(data), nodeSession.dispatch(data));
  }
});

test('계획 승인 시 순서와 중복·누락·오래된 선택의 거부 결과가 일치한다', () => {
  for (const current of [true, false]) for (const choices of [[], [[0,2]], [[1,1],[0,2000]], [[1,0]], [[1,2001]],
    [[1,3],[1,5]], [[null,10]], [[5,10]], [[0,2],[1,2],[2,2]]]) {
    const input = { current, total: 2, choices };
    assert.deepEqual(session.approval(input), nodeSession.approval(input));
  }
});
