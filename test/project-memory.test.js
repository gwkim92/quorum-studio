import assert from 'node:assert/strict';
import { mkdir, mkdtemp, readFile, rm, symlink, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import {
  appendSessionMemoryNote, buildSessionMemoryMarkdown, compactRoomContext,
  formatSharedSessionMemoryPrompt, loadProjectContext, shouldAutoCompact,
  syncSessionMemoryToWorkspace, updateRoomSessionMemory,
} from '../lib/project-memory.js';

test('loadProjectContext loads AGENTS.md, CLAUDE.md, skills, triggers $skill, and blocks escapes/.env', async t => {
  const work = await mkdtemp(join(tmpdir(), 'quorum-mem-'));
  const outside = await mkdtemp(join(tmpdir(), 'quorum-outside-'));
  t.after(async () => {
    await rm(work, { recursive: true, force: true });
    await rm(outside, { recursive: true, force: true });
  });

  await writeFile(join(work, 'AGENTS.md'), 'Always run tests before replying.\n');
  await writeFile(join(work, 'CLAUDE.md'), 'Keep CSS strict.\n');
  await writeFile(join(work, '.env'), 'SECRET=nope\n');
  await mkdir(join(work, '.quorum/skills/deploy-check'), { recursive: true });
  await writeFile(join(work, '.quorum/skills/deploy-check/SKILL.md'), `---\nname: deploy-check\ndescription: Check build before release\n---\n\nRun npm test and verify build output.`);
  await writeFile(join(outside, 'secret.md'), 'OUTSIDE');
  await mkdir(join(work, '.quorum'), { recursive: true });
  await symlink(join(outside, 'secret.md'), join(work, '.quorum/rules.md'));

  const ctx = await loadProjectContext(work, '배포 전에 $deploy-check 실행해서 확인해줘');
  assert.deepEqual(ctx.files.map(f => f.path), ['AGENTS.md', 'CLAUDE.md']);
  assert.equal(ctx.skills.length, 1);
  assert.equal(ctx.skills[0].name, 'deploy-check');
  assert.equal(ctx.activeSkills.length, 1);
  assert.match(ctx.promptText, /Always run tests/);
  assert.match(ctx.promptText, /\[활성 스킬: deploy-check/);
  assert.doesNotMatch(ctx.promptText, /OUTSIDE/);
});

test('compactRoomContext summarizes older turns without mutating messages and triggers via shouldAutoCompact', () => {
  const room = {
    demo: false,
    brief: { goal: '결제 시스템 개선' },
    messages: Array.from({ length: 26 }, (_, i) => ({
      id: `m-${i}`,
      author: i % 2 === 0 ? 'user' : 'codex',
      coordinator: i % 2 === 1,
      text: `메시지 내용 ${i}`,
    })),
    history: [{ changes: { files: [{ path: 'src/pay.js' }] } }],
  };
  assert.equal(shouldAutoCompact(room), true);
  const compacted = compactRoomContext(room, { keepRecent: 12 });
  assert.equal(compacted.coveredCount, 14);
  assert.equal(room.messages.length, 26);
  assert.match(compacted.summary, /결제 시스템 개선/);
  assert.match(compacted.summary, /src\/pay\.js/);
  assert.equal(shouldAutoCompact(room), false);
});

test('loadProjectContext loads global skills via symlink when includeGlobalSkills is true and prioritizes local skills', async t => {
  const work = await mkdtemp(join(tmpdir(), 'quorum-work-'));
  const globalRoot = await mkdtemp(join(tmpdir(), 'quorum-global-'));
  const linkedTarget = await mkdtemp(join(tmpdir(), 'quorum-linked-skill-'));
  t.after(async () => {
    await rm(work, { recursive: true, force: true });
    await rm(globalRoot, { recursive: true, force: true });
    await rm(linkedTarget, { recursive: true, force: true });
  });

  await mkdir(join(work, '.quorum/skills/shared-skill'), { recursive: true });
  await writeFile(
    join(work, '.quorum/skills/shared-skill/SKILL.md'),
    '---\nname: shared-skill\ndescription: Local wins\n---\n\nLocal body.'
  );

  await mkdir(join(globalRoot, 'shared-skill'), { recursive: true });
  await writeFile(
    join(globalRoot, 'shared-skill/SKILL.md'),
    '---\nname: shared-skill\ndescription: Global loses\n---\n\nGlobal body.'
  );

  await writeFile(
    join(linkedTarget, 'SKILL.md'),
    '---\nname: global-only\ndescription: Linked global skill\n---\n\nRun global workflow.'
  );
  await symlink(linkedTarget, join(globalRoot, 'global-only'));

  const localOnly = await loadProjectContext(work, '$global-only 실행');
  assert.equal(localOnly.skills.length, 1);
  assert.equal(localOnly.activeSkills.length, 0);

  const withGlobal = await loadProjectContext(work, '$global-only 실행', {
    includeGlobalSkills: true,
    globalSkillRoots: [globalRoot],
  });
  assert.equal(withGlobal.skills.length, 2);
  const shared = withGlobal.skills.find(s => s.name === 'shared-skill');
  const globalOnly = withGlobal.skills.find(s => s.name === 'global-only');
  assert.equal(shared.description, 'Local wins');
  assert.equal(globalOnly.scope, 'global');
  assert.equal(withGlobal.activeSkills.length, 1);
  assert.equal(withGlobal.activeSkills[0].name, 'global-only');
  assert.match(withGlobal.promptText, /Run global workflow\./);
});

test('loadProjectContext auto-selects matching global skills without explicit $skill and avoids false positives', async t => {
  const work = await mkdtemp(join(tmpdir(), 'quorum-autowork-'));
  const globalRoot = await mkdtemp(join(tmpdir(), 'quorum-autoglobal-'));
  t.after(async () => {
    await rm(work, { recursive: true, force: true });
    await rm(globalRoot, { recursive: true, force: true });
  });

  const skillDefs = [
    ['archify', 'Archify instructions'],
    ['archify-pr', 'Archify PR instructions'],
    ['ui-ux-pro-max', 'UI UX Pro Max instructions'],
    ['lumina-sfx', 'Lumina SFX instructions'],
    ['ga-start', 'GA Start instructions'],
    ['game-anything', 'Game Anything instructions'],
    ['ga-mod', 'GA Mod instructions'],
    ['mcpfs', 'MCPFS instructions'],
  ];

  for (const [name, body] of skillDefs) {
    await mkdir(join(globalRoot, name), { recursive: true });
    await writeFile(join(globalRoot, name, 'SKILL.md'), `---\nname: ${name}\ndescription: ${name} desc\n---\n\n${body}`);
  }

  const cases = [
    ['이 서비스의 아키텍처 다이어그램을 그려줘', ['archify']],
    ['이번 PR 변경사항을 워크스루 다이어그램으로 설명해줘', ['archify-pr', 'archify']],
    ['SaaS 대시보드 UI 디자인과 색상 팔레트를 새로 설계해줘', ['ui-ux-pro-max']],
    ['버튼 클릭음과 발소리 효과음을 WAV로 만들어줘', ['lumina-sfx']],
    ['정렬 알고리즘을 플레이하며 배우는 학습 게임을 만들어줘', ['ga-start']],
    ['마인크래프트용 공급망 학습 모드를 만들어줘', ['ga-mod']],
    ['MCP 서버를 파일시스템으로 마운트해서 툴을 확인하고 싶어', ['mcpfs']],
  ];

  for (const [prompt, expected] of cases) {
    const ctx = await loadProjectContext(work, prompt, {
      includeGlobalSkills: true,
      globalSkillRoots: [globalRoot],
    });
    assert.deepEqual(ctx.activeSkills.map(s => s.name), expected, `Failed for prompt: ${prompt}`);
    assert.ok(ctx.activeSkills.every(s => s.reason === 'auto'));
    assert.match(ctx.promptText, /\[자동 선택 스킬:/);
  }

  for (const nonMatching of ['README 오타 수정해줘', '스킬 설치해줘', 'Unity 3D 카메라 버그 고쳐줘']) {
    const ctx = await loadProjectContext(work, nonMatching, {
      includeGlobalSkills: true,
      globalSkillRoots: [globalRoot],
    });
    assert.deepEqual(ctx.activeSkills, [], `Expected no auto-skill for: ${nonMatching}`);
  }

  const explicit = await loadProjectContext(work, '$mcpfs 로 아키텍처 다이어그램도 같이 봐줘', {
    includeGlobalSkills: true,
    globalSkillRoots: [globalRoot],
  });
  assert.equal(explicit.activeSkills[0].name, 'mcpfs');
  assert.equal(explicit.activeSkills[0].reason, 'explicit');
  assert.equal(explicit.activeSkills[1].name, 'archify');
  assert.equal(explicit.activeSkills[1].reason, 'auto');
});

test('appendSessionMemoryNote deduplicates, caps at 24, blocks secrets, and builds shared markdown', () => {
  const room = { id: 'r1', name: '삼국지', brief: { goal: '출시 점검', done: ['방정식 검증'], next: ['Mac 빌드'] } };
  const first = appendSessionMemoryNote(room, { text: '결제는 한국 원화만 우선 지원한다.', category: 'decision', author: 'codex' });
  assert.equal(first.added, true);
  assert.equal(first.count, 1);

  const dup = appendSessionMemoryNote(room, { text: '결제는 한국 원화만 우선 지원한다.', category: 'decision', author: 'claude' });
  assert.equal(dup.duplicate, true);
  assert.equal(dup.count, 1);

  assert.throws(() => appendSessionMemoryNote(room, { text: '키 ghp_1234567890abcdef1234 저장' }), /보안상 토큰이나 비밀키/);

  for (let i = 0; i < 30; i++) {
    appendSessionMemoryNote(room, { text: `결정 항목 번호 ${i}`, category: 'fact', author: 'anti' });
  }
  assert.equal(room.sessionMemory.notes.length, 24);
  const prompt = formatSharedSessionMemoryPrompt(room);
  assert.match(prompt, /\[공용 세션 메모리 — 안티·클로·코덱 자동 공유 \(\.quorum\/memory\.md\)\]/);
  assert.match(prompt, /핵심 목표: 출시 점검/);
  assert.match(prompt, /완료된 주요 작업:/);
});

test('syncSessionMemoryToWorkspace preserves manual notes outside markers and writes idempotently', async t => {
  const work = await mkdtemp(join(tmpdir(), 'quorum-sync-mem-'));
  t.after(() => rm(work, { recursive: true, force: true }));

  await mkdir(join(work, '.quorum'), { recursive: true });
  await writeFile(join(work, '.quorum/memory.md'), '# Project Memory\n\n## 수동 메모\n- 내가 직접 적은 규칙은 유지되어야 한다.\n');

  const room = {
    id: 'r-sync',
    name: '구직 지원',
    brief: { goal: '강남/원격 공고 5건 정리', done: ['이력 대조 완료'] },
  };
  appendSessionMemoryNote(room, { text: '연봉 6천만 원 미만 제외', category: 'constraint', author: 'user' });
  updateRoomSessionMemory(room);

  const first = await syncSessionMemoryToWorkspace(work, room);
  assert.equal(first.synced, true);
  const content = await readFile(join(work, '.quorum/memory.md'), 'utf8');
  assert.match(content, /내가 직접 적은 규칙은 유지되어야 한다\./);
  assert.match(content, /<!-- quorum:auto-memory:start -->/);
  assert.match(content, /연봉 6천만 원 미만 제외/);
  assert.match(content, /<!-- quorum:auto-memory:end -->/);

  const second = await syncSessionMemoryToWorkspace(work, room);
  assert.equal(second.synced, false);
  assert.equal(second.unchanged, true);

  appendSessionMemoryNote(room, { text: '안티는 국내 채용 위주 탐색', category: 'preference', author: 'claude' });
  const third = await syncSessionMemoryToWorkspace(work, room);
  assert.equal(third.synced, true);
  const updated = await readFile(join(work, '.quorum/memory.md'), 'utf8');
  assert.match(updated, /내가 직접 적은 규칙은 유지되어야 한다\./);
  assert.match(updated, /안티는 국내 채용 위주 탐색/);
  assert.equal(updated.match(/<!-- quorum:auto-memory:start -->/g)?.length, 1);
  assert.ok(buildSessionMemoryMarkdown(room).includes('안티는 국내 채용 위주 탐색'));
});


