import assert from 'node:assert/strict';
import test from 'node:test';
import { builtInConsensusCommands, matchConsensusSlash } from '../lib/consensus.js';
import { builtInAutopilotCommands, matchAutopilotSlash } from '../lib/ship-pipeline.js';
import { commandBodyStart, composerCommands, composerRequest } from '../public/composer-extras.js';
import { composeStage } from '../public/layout-rules.js';

const room = { workspace: '/project', enabledAgents: ['codex'] };
const commands = [...builtInConsensusCommands, ...builtInAutopilotCommands, { name: 'local', description: '프로젝트 명령' }];

test('자연어는 한 명, 여러 명, 직접 지목, 이어가기 모두 서버에서 판단한다', () => {
  for (const agents of [['codex'], ['codex', 'claude']]) {
    const current = { ...room, enabledAgents: agents, run: { mode: 'team', awaitingReply: true } };
    for (const text of ['코드 고치고 테스트해줘', '왜 그렇게 바꿨어?', '@코덱 다시 해줘', '계속', '  /Users/a/file.js 확인', '알려줘 /work', '/work-items', '/work/test']) {
      const request = composerRequest(text, { room: current });
      assert.equal(request.mode, 'auto');
      assert.equal(request.text, text.trim());
      assert.equal(request.allowComputer, true);
    }
    assert.equal(composerRequest('여기도 고쳐줘', { room: current, taskId: 'task' }).mode, 'auto');
  }
});

test('한 번의 명시적 명령은 초안과 함께 사라지고 다음 입력에 영향을 주지 않는다', () => {
  for (const name of ['plan', 'discuss', 'team', 'work']) {
    const request = composerRequest('  /' + name.toUpperCase() + ' 첫 줄\n둘째 줄', { room });
    assert.equal(request.mode, name);
    assert.equal(request.text, '첫 줄\n둘째 줄');
    assert.equal(request.allowComputer, name !== 'plan');
    assert.ok(request.hint);
    assert.equal(composerRequest('다음 지시', { room }).mode, 'auto');
    assert.ok(composerRequest('/' + name + ' ', { room }).error);
  }
  assert.ok(composerRequest('/discuss /ship 작업 실행', { room }).error);
  assert.ok(composerRequest('/plan /heal-ci', { room }).error);
  assert.equal(composerRequest('/work 수정', { room, override: 'discuss', taskId: 'task' }).mode, 'discuss');
  assert.equal(composerRequest('다시 확인', { room, override: 'consensus' }).allowComputer, false);
});

test('검색과 + 목록은 기존 명령만 교체하고 초안과 파일 경로를 그대로 둔다', () => {
  const list = composerCommands(room, commands);
  for (const sample of ['내용', '/Users/kim/test.js 검토', '/tmp 폴더', '/review/test 문서']) {
    assert.equal(commandBodyStart(sample, list), 0);
  }
  for (const c of list) {
    const value = '/' + c.name + ' 첫 줄\n둘째 줄';
    assert.equal(value.slice(commandBodyStart(value, list)), '첫 줄\n둘째 줄');
  }
});
test('폴더·대상·보류 계획에 맞춰 명령을 추천하고 직접 입력해도 제한을 유지한다', () => {
  const available = (current, taskId) => composerCommands(current, commands, taskId).map(c => c.name);
  assert.deepEqual(available(room), ['plan', 'discuss', 'team', 'work', 'consensus', 'review', 'arch', 'redteam', 'ship', 'heal-ci', 'local']);
  assert.deepEqual(available(room, 'task'), ['discuss', 'work']);
  assert.deepEqual(composerCommands(room, commands, 'task', true).map(c => c.name), ['discuss']);
  const pending = { ...room, plan: { status: 'pending' } };
  assert.ok(!available(pending).includes('plan'));
  assert.ok(composerRequest('/plan 검토', { room: pending }).error);
  assert.ok(composerRequest('/team 검토', { room, taskId: 'task' }).error);
  for (const name of ['plan', 'team', 'work']) {
    assert.ok(!available({}).includes(name));
    assert.ok(composerRequest('/' + name + ' 요청', { room: {} }).error);
  }
  assert.equal(composerRequest('/discuss 소개', { room: {} }).mode, 'discuss');
});

test('작업 후속 지시의 읽기 전용 제한과 프로젝트 명령의 템플릿을 지킨다', () => {
  const direct = { room, taskId: 'task' };
  assert.equal(composerRequest('이어서 구현해줘', direct).mode, 'auto');
  assert.equal(composerRequest('이어서 구현해줘', { ...direct, readOnly: true }).mode, 'discuss');
  assert.equal(composerRequest('이어서 구현해줘', { ...direct, readOnly: true, override: 'work' }).mode, 'discuss');
  assert.equal(composerRequest('이어서 구현해줘', { ...direct, room: {} }).mode, 'discuss');
  assert.ok(composerRequest('/work 수정', { ...direct, readOnly: true }).error);
  assert.equal(composerRequest('/discuss /tmp 경로 확인', direct).text, '/tmp 경로 확인');
  const custom = [{ name: 'plan', description: '기존 프로젝트 명령' }];
  assert.deepEqual(composerCommands(room, custom).filter(item => item.name === 'plan'), custom);
  const command = composerRequest('/plan 사용자 흐름', { room, commands: custom });
  assert.equal(command.mode, 'plan');
  assert.equal(command.text, '/plan 사용자 흐름');
});

test('인용문은 명령이 되지 않고 명시적 검토·자동화·프로젝트 명령은 서버까지 보존된다', () => {
  const citations = [{ text: '/ship 텍스트' }];
  const regular = composerRequest('질문', { room, citations });
  assert.equal(regular.mode, 'auto');
  assert.match(regular.text, /^\[인용\]\n> \/ship 텍스트\n\n질문$/);
  const plan = composerRequest('/plan 설계', { room, citations });
  assert.equal(plan.mode, 'plan');
  assert.match(plan.text, /^\[인용\]\n> \/ship 텍스트\n\n설계$/);
  for (const c of commands) {
    const request = composerRequest('/' + c.name + ' 요청', { room, citations });
    if (c.preset) {
      assert.equal(matchConsensusSlash(request.text).preset, c.preset);
      assert.equal(request.allowComputer, false);
    } else if (c.mode) {
      assert.equal(matchAutopilotSlash(request.text).mode, c.mode);
      assert.equal(request.allowComputer, false);
    }
    assert.ok(request.text.startsWith('/' + c.name + ' '));
    assert.match(request.text, /> \/ship 텍스트\n\n요청$/);
  }
  assert.equal(matchConsensusSlash(composerRequest('/review', { room, citations }).text).preset, 'review');
});

test('검증 시작·통과·보류·실패를 구분하고 단순 완료나 일부 성공을 통과로 표시하지 않는다', () => {
  const run = { mode: 'work', requestedMode: 'auto', workflowId: 'w', status: 'done', stage: '완료' };
  const implement = { stepId: 'a', status: 'done' };
  const check = { phase: 'verify', automaticCheck: true, stepId: 'b', dependsOn: ['a'] };
  const result = (status, patch = {}) => composeStage({ run: { ...run, ...patch }, tasks: [implement, { ...check, status }] });
  const busy = composeStage({ run: { ...run, status: 'running' }, tasks: [implement, { ...check, status: 'running' }], busy: true });
  assert.equal(busy.text, '결과 검증 중');
  assert.doesNotMatch(composeStage({ run, tasks: [implement] }).text, /검증 통과/);
  assert.equal(result('done').text, '2/2단계 완료 · 검증 통과');
  for (const status of ['queued', 'unverified', 'blocked', 'stopped']) {
    assert.match(result(status, { status: 'partial' }).text, /검증 미완료/);
  }
  assert.equal(result('error').failed, true);
  assert.match(result('done', { verification: { ok: false } }).text, /검증 실패/);
  assert.match(result('done', { quality: { ok: false } }).text, /검증 실패/);
  assert.match(result('done', { status: 'partial' }).text, /검증 미완료/);
  assert.equal(composeStage({ run: { ...run, verification: { ok: true } } }).text, '검증 통과');
});
