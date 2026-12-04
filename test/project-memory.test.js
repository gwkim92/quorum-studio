import assert from 'node:assert/strict';
import { mkdir, mkdtemp, rm, symlink, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { compactRoomContext, loadProjectContext, shouldAutoCompact } from '../lib/project-memory.js';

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
