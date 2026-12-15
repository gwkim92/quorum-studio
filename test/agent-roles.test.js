import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import assert from 'node:assert/strict';
import { cleanAgentRoles, decisionSchema, parseDecision, roleSystemPrompt, unwrapProtocolJson } from '../lib/collab-protocol.js';
import { checkDecision, decisionInstructions } from '../lib/collab-decision.js';
import { createCollaboration } from '../lib/collaboration.js';
import { openStore } from '../lib/store.js';

test('cleanAgentRoles normalizes whitespace, drops empties, and rejects invalid inputs', () => {
  assert.deepEqual(
    cleanAgentRoles({ codex: '  백엔드\n구현 ', claude: '', anti: null }),
    { codex: '백엔드 구현' },
  );
  assert.equal(cleanAgentRoles(null), null);
  assert.equal(cleanAgentRoles(['codex']), null);
  assert.equal(cleanAgentRoles({ unknown: 'x' }), null);
  assert.equal(cleanAgentRoles({ codex: 123 }), null);
  assert.equal(cleanAgentRoles({ codex: 'a'.repeat(161) }), null);
});

test('decisionInstructions preserves configured roles across subset pools, quota exhaustion, and recovery', () => {
  const agentRoles = {
    codex: '백엔드 구현',
    claude: '아키텍처 · 독립 검토',
    anti: 'UI · 프론트엔드',
  };

  // 1. Subset room (only 2 enabled providers) omits disabled anti from active prompt while noting scope.
  const subsetPrompt = decisionInstructions({
    coordinator: 'codex',
    enabled: ['codex', 'claude'],
    hasWorkspace: true,
    agentRoles,
  });
  assert.match(subsetPrompt, /세션 역할 분담: 코덱: 백엔드 구현, 클로: 아키텍처 · 독립 검토/u);
  assert.doesNotMatch(subsetPrompt, /UI · 프론트엔드/u);
  assert.match(subsetPrompt, /가용 참여자는 코덱·클로/u);

  // 2. When claude hits usage limit, healthy peers temporarily cover the role while preserving config.
  const limitedPrompt = decisionInstructions({
    coordinator: 'codex',
    enabled: ['codex', 'claude', 'anti'],
    hasWorkspace: true,
    agentRoles,
    limitedAgents: [{ agent: 'claude', resetAt: '16:30' }],
  });
  assert.match(limitedPrompt, /클로\(역할: 아키텍처 · 독립 검토\)\(해제 예정: 16:30\)/u);
  assert.match(limitedPrompt, /임시 대행/u);
  assert.match(limitedPrompt, /설정된 역할은 그대로 유지/u);

  // 3. When claude recovers from quota limit, coordinator prompt restores its configured role.
  const recoveredPrompt = decisionInstructions({
    coordinator: 'codex',
    enabled: ['codex', 'claude', 'anti'],
    hasWorkspace: true,
    agentRoles,
    rejoinedAgents: [{ agent: 'claude' }],
  });
  assert.match(recoveredPrompt, /안내\(참여자 복귀\): 클로\(역할: 아키텍처 · 독립 검토\)/u);
  assert.match(recoveredPrompt, /설정된 역할 분담.*다시 포함/u);

  // Sanity check parallel wave + cross-review guidance when >1 agent is enabled, and roleSystemPrompt base.
  assert.match(limitedPrompt, /병렬 실행\(Wave\)/u);
  assert.match(limitedPrompt, /교차 검증\(Verify\)/u);
  assert.match(roleSystemPrompt('codex'), /코덱/u);
});

test('saveSettings syncs coordinator when enabledAgents excludes the current coordinator', t => {
  const dir = mkdtempSync(join(tmpdir(), 'quorum-roles-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const store = openStore(dir);
  const collab = createCollaboration({ store, publish() {} });
  const room = {
    id: 'r1',
    name: '테스트',
    workspace: '',
    notes: '',
    coordinator: 'codex',
    sessions: {},
    tasks: [],
    messages: [],
    run: null,
    history: [],
  };
  collab.saveSettings(room, {
    name: '테스트',
    workspace: '',
    notes: '',
    coordinator: 'codex',
    enabledAgents: ['claude', 'anti'],
  });
  assert.deepEqual(room.enabledAgents, ['anti', 'claude']);
  assert.equal(room.coordinator, 'anti');
});

test('checkDecision validates participants and temporaryRoles and decisionSchema stays strict', () => {
  const ctx = {
    coordinator: 'codex',
    enabled: ['codex', 'claude', 'anti'],
    mentioned: [],
    hasWorkspace: true,
    workspace: '/tmp/ws',
    tasks: [],
  };
  const valid = checkDecision({
    action: 'consensus',
    preset: 'review',
    message: '코덱스와 안티만 교차 리뷰를 진행합니다.',
    participants: ['codex', 'anti'],
    temporaryRoles: { codex: '코드 리뷰', anti: '회귀 테스트', claude: '' },
  }, ctx);
  assert.equal(valid.ok, true);
  assert.equal(valid.decision.preset, 'review');
  assert.deepEqual(valid.decision.participants, ['codex', 'anti']);
  assert.deepEqual(valid.decision.temporaryRoles, { codex: '코드 리뷰', anti: '회귀 테스트' });

  // Single participant rejected for consensus; excluded participant rejected for temporaryRoles / tasks.
  assert.equal(checkDecision({
    action: 'consensus',
    preset: 'review',
    message: '혼자 리뷰',
    participants: ['codex'],
    temporaryRoles: { codex: '', claude: '', anti: '' },
  }, ctx).ok, false);

  assert.equal(checkDecision({
    action: 'consensus',
    preset: 'review',
    message: '제외 참여자 역할',
    participants: ['codex', 'anti'],
    temporaryRoles: { codex: '검토', anti: '검증', claude: '몰래 추가' },
  }, ctx).ok, false);

  assert.equal(checkDecision({
    action: 'work',
    message: '제외 참여자 배정',
    participants: ['codex', 'anti'],
    temporaryRoles: { codex: '구현', anti: '검토', claude: '' },
    tasks: [{ agent: 'claude', stepId: 's1', title: '수정', instruction: '수정', phase: 'implement', dependsOn: [] }],
  }, ctx).ok, false);

  // parseDecision and unwrapProtocolJson preserve/strip participants and temporaryRoles cleanly.
  const payload = {
    action: 'consensus',
    preset: 'review',
    message: '교차 리뷰',
    participants: ['codex', 'anti'],
    temporaryRoles: { codex: 'API 검토', anti: 'UI 검토', claude: '' },
  };
  const wrapped = '계획을 정리했습니다.\nHABLYU_DECISION ' + JSON.stringify(payload);
  const parsedDecision = parseDecision(wrapped);
  assert.equal(parsedDecision.valid, true);
  assert.deepEqual(parsedDecision.decision.participants, ['codex', 'anti']);
  assert.equal(parsedDecision.decision.temporaryRoles.codex, 'API 검토');
  assert.equal(unwrapProtocolJson(JSON.stringify(payload)), '교차 리뷰');

  // Strict Codex schema check for decisionSchema.
  const checkStrict = node => {
    if (!node || typeof node !== 'object') return;
    if (node.type === 'object' && node.properties) {
      assert.equal(node.additionalProperties, false);
      assert.deepEqual([...node.required].sort(), Object.keys(node.properties).sort());
      for (const prop of Object.values(node.properties)) checkStrict(prop);
    }
    if (node.items) checkStrict(node.items);
  };
  checkStrict(decisionSchema);
});
