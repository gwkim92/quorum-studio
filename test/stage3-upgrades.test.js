import assert from 'node:assert/strict';
import { execFile, spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, mkdtemp, readFile, rm, symlink, writeFile } from 'node:fs/promises';
import { createServer } from 'node:http';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { promisify } from 'node:util';
import { classifyCommand } from '../lib/command-policy.js';
import { createBrowserService } from '../lib/browser-control.js';
import { createCollaboration } from '../lib/collaboration.js';
import { createSafeCommit, createGitHubPr, generateCommitDraft, getGitWorkflowStatus } from '../lib/git-workflow.js';
import { createTaskWorktree } from '../lib/git-checkpoints.js';
import { buildCompactionPrompt, loadProjectCommands, resolveSlashCommand, saveProjectMemory } from '../lib/project-memory.js';
import { openStore } from '../lib/store.js';

const execFileAsync = promisify(execFile);

async function git(cwd, ...args) {
  const { stdout } = await execFileAsync('git', args, { cwd });
  return stdout;
}

async function initRepo(dir) {
  await git(dir, 'init', '-b', 'main');
  await git(dir, 'config', 'user.name', 'Repo Owner');
  await git(dir, 'config', 'user.email', 'owner@example.com');
  await writeFile(join(dir, 'README.md'), 'init\n');
  await git(dir, 'add', '.');
  await git(dir, 'commit', '-m', 'initial commit');
}

async function waitUntil(pred, timeoutMs = 12000) {
  const deadline = Date.now() + timeoutMs;
  while (!pred()) {
    if (Date.now() > deadline) throw new Error('Timed out waiting for condition');
    await new Promise(r => setTimeout(r, 20));
  }
}

test('classifyCommand blocks rg/cat/redirection reading .env variants while allowing .env.example and bun test', () => {
  assert.equal(classifyCommand('rg SECRET .env').decision, 'block');
  assert.equal(classifyCommand('rg -n KEY .env.staging').decision, 'block');
  assert.equal(classifyCommand('cat .env.prod').decision, 'block');
  assert.equal(classifyCommand('head -n 5 config/.env.secret').decision, 'block');
  assert.equal(classifyCommand('grep FOO < .env.local').decision, 'block');
  assert.equal(classifyCommand('cat .env.example').decision, 'approve');
  assert.equal(classifyCommand('bun test').decision, 'allow');
  assert.equal(classifyCommand('bun run typecheck').decision, 'allow');
});

test('collaboration executeTasks runs preVerify and postRun hooks around verification', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-hooks3-data-'));
  const workDir = await mkdtemp(join(tmpdir(), 'quorum-hooks3-work-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(workDir, { recursive: true, force: true });
  });

  await mkdir(join(workDir, '.quorum'), { recursive: true });
  await writeFile(join(workDir, '.quorum/hooks.json'), JSON.stringify({
    postEdit: ['node --check app.js'],
    preVerify: ['npm run lint'],
    postRun: ['npm run check'],
  }));
  await writeFile(join(workDir, 'app.js'), 'export const a = 1;\n');

  const store = openStore(dataDir);
  const eventsOrder = [];

  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: async () => ({ kind: 'git', files: [] }),
    async verifyRunner(cmd) {
      eventsOrder.push(cmd);
      return { ok: true, exitCode: 0, output: 'ok' };
    },
    async provider(id, opts) {
      if (opts.stage === 'work') return JSON.stringify({ message: '작업 완료', status: 'done' });
      return JSON.stringify({ message: 'ok' });
    },
  });

  const room = {
    id: 'r-hooks3', name: 'hooks3', workspace: workDir, demo: false, coordinator: 'codex',
    enabledAgents: ['claude', 'codex'], verifyCommand: 'npm test',
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: '@클로 app.js 확인', mode: 'work' });
  await waitUntil(() => !collab.isActive(room.id));

  assert.deepEqual(eventsOrder, ['node --check app.js', 'npm run lint', 'npm test', 'npm run check']);
});

test('createBrowserService.closeAll aborts and clears active sessions cleanly', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-brw-close-'));
  t.after(() => rm(dataDir, { recursive: true, force: true }));

  const svc = createBrowserService({
    dataDir,
    endpoint: () => 'http://127.0.0.1:49999/api/browser',
    blockedPorts: () => [49999],
  });
  await svc.open({ label: 'one' });
  await svc.open({ label: 'two' });
  assert.equal(svc.active(), 2);

  await svc.closeAll();
  assert.equal(svc.active(), 0);
});

test('LLM compaction, fallback, and saveProjectMemory persist to .quorum/memory.md safely', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-comp-data-'));
  const workDir = await mkdtemp(join(tmpdir(), 'quorum-comp-work-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(workDir, { recursive: true, force: true });
  });

  const store = openStore(dataDir);
  const messages = Array.from({ length: 16 }, (_, i) => ({
    id: `m-${i}`, author: i % 2 === 0 ? 'user' : 'codex', text: `대화 ${i}`,
  }));
  const room = {
    id: 'r-comp', name: '메모리 방', workspace: workDir, demo: false, coordinator: 'codex',
    enabledAgents: ['claude', 'codex'], brief: { goal: 'API 안정화' },
    notes: '', sessions: {}, tasks: [], messages, run: null, history: [{ changes: { files: [{ path: 'server.js' }] } }],
  };
  store.data.rooms.push(room);

  const prompt = buildCompactionPrompt(room, { keepRecent: 12 });
  assert.match(prompt, /API 안정화/);
  assert.match(prompt, /server\.js/);

  // 1) LLM compaction + saveToFile
  const collabLlm = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    async provider(id, opts) {
      assert.equal(opts.stage, 'compact');
      assert.equal(opts.writable, false);
      return JSON.stringify({ message: '## 요약\n- API 라우트 정리 완료' });
    },
  });
  const res1 = await collabLlm.compactMemory(room, { useLlm: true, saveToFile: true });
  assert.equal(res1.compacted.mode, 'llm');
  assert.match(res1.compacted.summary, /API 라우트 정리 완료/);
  assert.equal(res1.savedToFile, true);
  const memContent = await readFile(join(workDir, '.quorum/memory.md'), 'utf8');
  assert.match(memContent, /API 라우트 정리 완료/);

  // 2) Fallback when provider fails
  const collabFallback = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    async provider() { throw new Error('provider offline'); },
  });
  const res2 = await collabFallback.compactMemory(room, { useLlm: true, saveToFile: false });
  assert.equal(res2.compacted.mode, 'rule');
  assert.equal(res2.savedToFile, false);
  assert.match(res2.compacted.summary, /API 안정화/);

  // 3) Reject symlink escape on saveProjectMemory
  const outside = await mkdtemp(join(tmpdir(), 'quorum-comp-out-'));
  t.after(() => rm(outside, { recursive: true, force: true }));
  const escapeFile = join(outside, 'escape.md');
  await writeFile(escapeFile, 'nope');
  await rm(join(workDir, '.quorum/memory.md'));
  await symlink(escapeFile, join(workDir, '.quorum/memory.md'));
  await assert.rejects(() => saveProjectMemory(workDir, 'test'));
});

test('git-workflow handles status, draft, safe commits excluding .env, and PR branch guard', async t => {
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-gitwf-'));
  t.after(() => rm(repoDir, { recursive: true, force: true }));
  await initRepo(repoDir);

  await writeFile(join(repoDir, 'feature.js'), 'export const ok = true;\n');
  await writeFile(join(repoDir, '.env'), 'SECRET=123\n');
  await writeFile(join(repoDir, '.env.example'), 'SECRET=\n');

  const status = await getGitWorkflowStatus(repoDir);
  assert.equal(status.isGit, true);
  assert.equal(status.branch, 'main');
  assert.equal(status.skippedSensitive, 1);
  assert.ok(status.files.some(f => f.path === 'feature.js'));
  assert.ok(status.files.some(f => f.path === '.env.example'));
  assert.ok(!status.files.some(f => f.path === '.env'));

  const draft = await generateCommitDraft(repoDir);
  assert.match(draft.message, /Update/);

  await assert.rejects(() => createSafeCommit(repoDir, { message: 'try env', files: ['.env'] }), /보안 정책/);

  // Accidentally pre-staging .env must NOT cause createSafeCommit to include .env
  await git(repoDir, 'add', '-f', '.env');
  const committed = await createSafeCommit(repoDir, { message: 'Add feature module' });
  assert.equal(committed.committed, true);
  assert.ok(committed.sha);
  assert.ok(committed.filesCommitted.includes('feature.js'));
  assert.ok(!committed.filesCommitted.includes('.env'));
  const headFiles = (await git(repoDir, 'show', '--name-only', '--format=', 'HEAD')).trim().split('\n');
  assert.ok(!headFiles.includes('.env'));
  const authorEmail = (await git(repoDir, 'log', '-1', '--format=%ae')).trim();
  assert.equal(authorEmail, 'owner@example.com');

  await assert.rejects(() => createGitHubPr(repoDir, { title: 'Test PR' }), /main 브랜치/);
});

test('loadProjectCommands & resolveSlashCommand expand $ARGUMENTS, mention @agent, and reject symlinks', async t => {
  const workDir = await mkdtemp(join(tmpdir(), 'quorum-cmd-'));
  const outside = await mkdtemp(join(tmpdir(), 'quorum-cmd-out-'));
  t.after(async () => {
    await rm(workDir, { recursive: true, force: true });
    await rm(outside, { recursive: true, force: true });
  });

  await mkdir(join(workDir, '.quorum/commands'), { recursive: true });
  await writeFile(join(workDir, '.quorum/commands/review.md'), `---\ndescription: Code review helper\nmode: discuss\nagent: claude\n---\n\n다음 대상의 버그와 보안을 리뷰하세요: $ARGUMENTS`);
  await writeFile(join(outside, 'bad.md'), 'escape');
  await symlink(join(outside, 'bad.md'), join(workDir, '.quorum/commands/bad.md'));

  const list = await loadProjectCommands(workDir);
  assert.deepEqual(list.map(c => c.name), ['review']);

  const resolved = await resolveSlashCommand(workDir, '/review server.js 보안');
  assert.ok(resolved);
  assert.equal(resolved.suggestedMode, 'discuss');
  assert.match(resolved.expandedText, /^@클로 /);
  assert.match(resolved.expandedText, /server\.js 보안/);
  assert.equal(await resolveSlashCommand(workDir, '/unknown arg'), null);
});

test('HTTP endpoints support /git-workflow, /git-commit, /memory, /compact, and /worktree-remove', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-stage3-http-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-stage3-repo-'));
  await initRepo(repoDir);
  await mkdir(join(repoDir, '.quorum/commands'), { recursive: true });
  await writeFile(join(repoDir, '.quorum/commands/audit.md'), `---\ndescription: Quick audit\nmode: discuss\n---\n\nCheck $ARGUMENTS`);
  await git(repoDir, 'add', '.');
  await git(repoDir, 'commit', '-m', 'add command');

  const child = spawn(process.execPath, ['server.js'], {
    env: { ...process.env, PORT: '0', QUORUM_DATA_DIR: dataDir },
  });
  const exit = once(child, 'exit');
  t.after(async () => {
    child.kill('SIGTERM');
    await exit;
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });

  const [output] = await once(child.stdout, 'data');
  const base = output.toString().match(/http:\/\/127\.0\.0\.1:\d+/u)[0];

  const created = await fetch(base + '/api/rooms', {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ name: 'stage3', workspace: repoDir }),
  }).then(r => r.json());

  const memGet = await fetch(`${base}/api/rooms/${created.id}/memory`).then(r => r.json());
  assert.ok(memGet.commands.some(c => c.name === 'audit'));
  assert.ok(memGet.commands.some(c => c.name === 'review' && c.builtIn));

  const memSave = await fetch(`${base}/api/rooms/${created.id}/memory`, {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ content: '테스트 메모리 기록', heading: '검증' }),
  });
  assert.equal(memSave.status, 200);
  assert.match(await readFile(join(repoDir, '.quorum/memory.md'), 'utf8'), /테스트 메모리 기록/);

  const wfRes = await fetch(`${base}/api/rooms/${created.id}/git-workflow`).then(r => r.json());
  assert.equal(wfRes.isGit, true);
  assert.equal(wfRes.hasChanges, true);

  const commitRes = await fetch(`${base}/api/rooms/${created.id}/git-commit`, {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ message: 'Save project memory' }),
  });
  assert.equal(commitRes.status, 200);
  const commitBody = await commitRes.json();
  assert.equal(commitBody.committed, true);

  const wt = await createTaskWorktree(repoDir, 'wt-http');
  const rmRes = await fetch(`${base}/api/rooms/${created.id}/worktree-remove`, {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ worktree: wt.root }),
  });
  assert.equal(rmRes.status, 200);
  const rmBody = await rmRes.json();
  assert.equal(rmBody.removed, true);
});
