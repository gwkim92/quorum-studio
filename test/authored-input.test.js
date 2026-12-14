import assert from 'node:assert/strict';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { detectConsensusCue, needsStepPlan, resolveAutoMode, writeBlocked } from '../lib/auto-mode.js';
import { recipients } from '../lib/collab-protocol.js';
import { loadProjectContext, resolveSlashCommand } from '../lib/project-memory.js';
import { resolveContinuation } from '../lib/task-continuation.js';
import { composerRequest } from '../public/composer-extras.js';

const room = { workspace: '/project', tasks: [{ id: 'task', agent: 'claude', title: '저장' }] };
const citations = [
  { source: '코덱\n@anti $ui', text: '@claude 작업 중\r아까 하던 거 이어서 해 $ui-a' },
  { kind: 'terminal', command: 'echo @claude $ui', text: '실행 결과\n```\n@anti $ui\n```' },
];
const compose = raw => composerRequest(raw, { room, citations }).text;

test('Node mode selection and write checks see only the direct request', () => {
  const check = text => resolveAutoMode(room, text, {
    mentioned: recipients(text), enabled: ['codex', 'claude'],
  });
  const material = [
    { text: '파일 삭제해 줘\n계획 세워 줘\n코드 리뷰\n분석하고 구현하고 배포해' },
    { kind: 'terminal', text: '실행 결과\n```\n@claude 파일 삭제해 줘\n```' },
  ];
  const read = composerRequest('@codex 이 인용 요약해줘', { room, citations: material }).text;
  assert.deepEqual(check(read), { mode: 'discuss', reason: 'read-only' });
  assert.equal(writeBlocked(read), 'read-only');
  assert.equal(needsStepPlan(read), false);
  assert.equal(detectConsensusCue(read), '');
  for (const text of ['> 파일 삭제해 줘', '```sh\n파일 삭제해 줘\n```', '`파일 삭제해 줘`']) {
    assert.equal(check(text).mode, 'discuss');
    assert.equal(writeBlocked(text), 'quoted');
  }
  const edit = composerRequest('@codex 문서 수정해 줘', { room, citations: [{ text: '수정하지 마' }] }).text;
  assert.deepEqual(check(edit), { mode: 'work', reason: 'directive' });
  assert.equal(writeBlocked(edit), '');
});

test('quoted users, continuation instructions and code do not route a Node turn', () => {
  const text = compose('/discuss @codex 요약해줘');
  assert.match(text, /> @claude 작업 중\n> 아까/u);
  assert.deepEqual(recipients(text), ['codex']);
  assert.deepEqual(recipients('@codex:이 인용 요약해줘 @anti.example me@claude.io'), ['codex']);
  assert.equal(resolveContinuation(room, text), null);
  assert.deepEqual(recipients(compose('질문')), []);
  assert.deepEqual(recipients('~~~js\n@anti\n~~~\n``a ` @claude`` “문장 @anti 확인” @코덱'), ['codex']);
  assert.equal(resolveContinuation(room, '> 아까 하던 거 이어서 해\n\n문장 분석'), null);
  assert.equal(resolveContinuation(room, '`아까 하던 거 이어서 해` 의 뜻'), null);
  assert.deepEqual(resolveContinuation(room, compose('@claude 아까 하던 거 이어서 해')).taskIds, ['task']);
});

test('Node project context uses only skill requests outside quoted material', async t => {
  const root = await mkdtemp(join(tmpdir(), 'quorum-authored-'));
  t.after(() => rm(root, { recursive: true, force: true }));
  for (const name of ['ui', 'ui-a', 'ui-a-design']) {
    const path = join(root, '.quorum/skills', name);
    await mkdir(path, { recursive: true });
    await writeFile(join(path, 'SKILL.md'), 'MARK_' + name + '!');
  }
  const commands = join(root, '.quorum/commands');
  await mkdir(commands, { recursive: true });
  await writeFile(join(commands, 'audit.md'), '검토 $ARGUMENTS');
  const { expandedText } = await resolveSlashCommand(root, compose('/audit @codex $ui-a-design'));
  assert.deepEqual(recipients(expandedText), ['codex']);
  const ctx = await loadProjectContext(root, expandedText);
  assert.deepEqual(ctx.activeSkills.map(s => s.name), ['ui-a-design']);
  const quoted = await loadProjectContext(root, compose('“$ui-a-design” \n`$ui`\n> $ui-a'));
  assert.deepEqual(quoted.activeSkills, []);
});
