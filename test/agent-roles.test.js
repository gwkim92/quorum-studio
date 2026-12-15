import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import assert from 'node:assert/strict';
import { cleanAgentRoles, roleSystemPrompt } from '../lib/collab-protocol.js';
import { decisionInstructions } from '../lib/collab-decision.js';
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
