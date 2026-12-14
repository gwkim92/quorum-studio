import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { mkdtemp, readFile, rm, symlink, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { claudeArgs, codexConfigArgs, extractAntiEditPaths, isAllowedAntiEditPath } from '../lib/providers.js';
import { openStore } from '../lib/store.js';
import { createCollaboration } from '../lib/collaboration.js';
import { classifyCommand, createShellService, scrubbedEnv } from '../lib/command-policy.js';
import { createDaemonService } from '../lib/daemon-service.js';

const until = async (fn, ms = 4000) => {
  const start = Date.now();
  while (!fn()) {
    if (Date.now() - start > ms) throw new Error('Timed out waiting');
    await new Promise(r => setTimeout(r, 15));
  }
};

test('claudeArgs and codexConfigArgs switch cleanly between safe sandbox and fullAccess mode', async () => {
  const safeClaude = claudeArgs({ writable: true, allowTestShell: false, fullAccess: false });
  assert.equal(safeClaude[safeClaude.indexOf('--permission-mode') + 1], 'acceptEdits');
  assert.ok(!safeClaude[safeClaude.indexOf('--tools') + 1].includes('Bash'));

  const localClaude = claudeArgs({ writable: true, allowTestShell: true, fullAccess: false, workspaceOnly: true });
  assert.ok(localClaude.includes('--strict-mcp-config'));
  assert.ok(!localClaude[localClaude.indexOf('--tools') + 1].includes('Bash'));
  assert.ok(!localClaude.includes('bypassPermissions'));

  const fullClaude = claudeArgs({ writable: true, allowTestShell: false, fullAccess: true });
  assert.equal(fullClaude[fullClaude.indexOf('--permission-mode') + 1], 'bypassPermissions');
  assert.ok(fullClaude[fullClaude.indexOf('--tools') + 1].includes('Bash'));

  const readOnlyFullClaude = claudeArgs({ writable: false, fullAccess: true });
  assert.equal(readOnlyFullClaude[readOnlyFullClaude.indexOf('--permission-mode') + 1], 'dontAsk');

  const safeCodex = await codexConfigArgs({ writable: true, fullAccess: false });
  assert.ok(safeCodex.includes('default_permissions="hablyu_local"'));
  assert.ok(safeCodex.some(arg => arg.includes('permissions.hablyu_local.filesystem')));
  assert.ok(!safeCodex.some(arg => arg.includes('danger-full-access')));

  const fullCodex = await codexConfigArgs({ writable: true, fullAccess: true });
  assert.ok(fullCodex.includes('sandbox_mode="danger-full-access"'));
  assert.ok(fullCodex.includes('shell_environment_policy.inherit="all"'));
  assert.ok(!fullCodex.some(arg => arg.includes('permissions.hablyu_local')));
});

test('workspace checks keep local test commands but exclude GitHub access and inherited credentials', () => {
  const local = { workspaceOnly: true };
  assert.equal(classifyCommand('npm test', local).decision, 'allow');
  assert.equal(classifyCommand('git status', local).decision, 'allow');
  assert.equal(classifyCommand('git push', local).decision, 'block');
  assert.equal(classifyCommand('git status && gh run list', local).decision, 'block');
  const parent = { GH_TOKEN: 'a', GITHUB_TOKEN: 'b', SSH_AUTH_SOCK: '/test', PATH: '/usr/bin' };
  const child = scrubbedEnv(parent, true);
  for (const key of ['GH_TOKEN', 'GITHUB_TOKEN', 'SSH_AUTH_SOCK']) assert.equal(child[key], undefined);
  assert.equal(child.GH_CONFIG_DIR, '/dev/null');
  assert.equal(child.PATH, parent.PATH);
  assert.deepEqual(scrubbedEnv(parent), parent);
});

test('room fullAccess auto-approves non-blocked shell & daemon calls while keeping catastrophic command blocks', async t => {
  const root = await mkdtemp(join(tmpdir(), 'quorum-full-access-'));
  const work = join(root, 'repo');
  await mkdtemp(join(root, 'sub-'));
  const store = openStore(root);
  const room = {
    id: 'full-room',
    name: 'Full Room',
    workspace: work,
    demo: false,
    fullAccess: true,
    notes: '',
    sessions: {},
    tasks: [],
    messages: [],
    run: null,
    history: [],
  };
  store.data.rooms.push(room);

  let port = 0;
  let shell;
  let daemon;
  const srv = createServer((req, res) => {
    if (req.url === '/api/shell') return shell.handle(req, res);
    if (req.url === '/api/daemon') return daemon.handle(req, res);
    res.writeHead(404).end();
  });
  srv.listen(0, '127.0.0.1');
  await once(srv, 'listening');
  port = srv.address().port;

  shell = createShellService({ endpoint: () => `http://127.0.0.1:${port}/api/shell`, blockedPorts: () => [port] });
  daemon = createDaemonService({ endpoint: () => `http://127.0.0.1:${port}/api/daemon`, blockedPorts: () => [port] });

  t.after(async () => {
    await daemon.closeAll().catch(() => {});
    srv.closeAllConnections?.();
    srv.close();
    await rm(root, { recursive: true, force: true });
  });

  // Create workspace dir
  const { mkdir } = await import('node:fs/promises');
  await mkdir(work, { recursive: true });

  let observedPrompt = '';
  let observedFullAccess = false;
  let approvalCardCount = 0;
  let shellAllowedRes = null;
  let shellBlockedRes = null;

  const collab = createCollaboration({
    store,
    emptyWorkspace: join(root, 'empty'),
    publish(r) {
      if (r.run?.mcpPermissions?.length) approvalCardCount += r.run.mcpPermissions.length;
    },
    publishDelta() {},
    snapshot: async () => ({ kind: 'not-git' }),
    shell,
    daemon,
    async provider(_agent, opts) {
      observedFullAccess = Boolean(opts.fullAccess);
      observedPrompt = opts.prompt;
      // Call host shell endpoints using turn token: safe/custom allowed without UI prompt, sudo still blocked!
      const token = opts.shell.mcp.env.QUORUM_SHELL_TOKEN;
      const callShell = async cmd => {
        const r = await fetch(`http://127.0.0.1:${port}/api/shell`, {
          method: 'POST',
          headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
          body: JSON.stringify({ command: cmd }),
        });
        return { status: r.status, body: await r.json() };
      };
      shellAllowedRes = await callShell('echo full-access-ok');
      shellBlockedRes = await callShell('sudo id');
      return '완료\nHABLYU_RESULT done';
    },
  });

  collab.start(room, { text: '@코덱 전체 권한 테스트', mode: 'work' });
  await until(() => room.run?.status === 'done');

  assert.equal(observedFullAccess, true);
  assert.match(observedPrompt, /전체 권한 모드/);
  assert.equal(approvalCardCount, 0);
  assert.equal(shellAllowedRes.status, 200);
  assert.match(shellAllowedRes.body.text, /full-access-ok/);
  assert.equal(shellBlockedRes.status, 403);
});

test('fullAccess / ghAccount room exposes read-only shell MCP in discuss turns with masked GH_TOKEN', async t => {
  const root = await mkdtemp(join(tmpdir(), 'quorum-ro-discuss-'));
  const work = join(root, 'repo');
  const { mkdir } = await import('node:fs/promises');
  await mkdir(work, { recursive: true });
  const store = openStore(root);
  const room = {
    id: 'ro-room',
    name: 'RO Room',
    workspace: work,
    demo: false,
    fullAccess: true,
    ghAccount: 'example-reader',
    notes: '',
    sessions: {},
    tasks: [],
    messages: [],
    run: null,
    history: [],
  };
  store.data.rooms.push(room);

  let port = 0;
  const shell = createShellService({ endpoint: () => `http://127.0.0.1:${port}/api/shell` });
  const srv = createServer((req, res) => shell.handle(req, res));
  srv.listen(0, '127.0.0.1');
  await once(srv, 'listening');
  port = srv.address().port;
  t.after(async () => {
    srv.close();
    await rm(root, { recursive: true, force: true });
  });

  let readOkRes;
  let mutBlockedRes;
  let sawReadOnlyInstruction = false;
  const collab = createCollaboration({
    store,
    emptyWorkspace: join(root, 'empty'),
    publish() {},
    publishDelta() {},
    snapshot: async () => ({ kind: 'not-git' }),
    shell,
    resolveGhToken: async acct => (acct === 'example-reader' ? 'gho_secret_ro_token_1234' : ''),
    async provider(_agent, opts) {
      assert.equal(opts.writable, false);
      assert.ok(opts.shell?.mcp?.env?.QUORUM_SHELL_TOKEN, 'expected read-only shell MCP token in discuss turn');
      sawReadOnlyInstruction = /quorum_run_command/.test(opts.prompt);
      const token = opts.shell.mcp.env.QUORUM_SHELL_TOKEN;
      const callShell = async cmd => {
        const r = await fetch(`http://127.0.0.1:${port}/api/shell`, {
          method: 'POST',
          headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
          body: JSON.stringify({ command: cmd }),
        });
        return { status: r.status, body: await r.json() };
      };
      readOkRes = await callShell('pwd');
      mutBlockedRes = await callShell('git push origin dev');
      return '조회 완료';
    },
  });

  collab.start(room, { text: '@코덱 배포 확인', mode: 'discuss' });
  await until(() => room.run?.status === 'done');

  assert.equal(sawReadOnlyInstruction, true);
  assert.equal(readOkRes.status, 200);
  assert.match(readOkRes.body.text, /exit 0/);
  assert.equal(mutBlockedRes.status, 403);
});

test('fullAccess UI preserves strict CSP and exposes matching DOM IDs', async () => {
  const [html, app] = await Promise.all([
    readFile(new URL('../public/index.html', import.meta.url), 'utf8'),
    readFile(new URL('../public/app.js', import.meta.url), 'utf8'),
  ]);
  for (const id of [
    'permission-menu',
    'team-full-access-wrap',
    'team-full-access',
    'settings-full-access',
    'composer-full-access',
    'composer-full-access-label',
  ]) {
    assert.ok(html.includes(`id="${id}"`), `index.html missing #${id}`);
  }
  assert.ok(!html.includes('id="full-access-pill"'), 'index.html should not keep disappearing #full-access-pill');
  assert.match(html, /id="composer-full-access"[^>]*popovertarget="permission-menu"/);
  assert.match(html, /id="permission-menu"[\s\S]*data-permission="safe"[\s\S]*data-permission="full"/);
  assert.match(app, /permission-menu/);
  assert.match(app, /team-full-access/);
  assert.match(app, /composer-full-access/);
  assert.match(app, /fullAccess/);
  const saveFnMatch = app.match(/async function saveRoomSettings\(patch\)\s*\{([\s\S]*?)\n\}/);
  assert.ok(saveFnMatch, 'saveRoomSettings function not found');
  assert.doesNotMatch(saveFnMatch[1], /running\(\)/, 'saveRoomSettings must allow toggling while a run is active');
  assert.ok(!html.includes('id="quorum-preset-bar"'), 'permissions remain available without the old preset bar');
  const toolbar = html.slice(html.indexOf('<div class="composer-toolbar">'), html.indexOf('</form>', html.indexOf('<div class="composer-toolbar">')));
  assert.ok(
    toolbar.indexOf('id="composer-tools-trigger"') < toolbar.indexOf('id="composer-full-access"') &&
    toolbar.indexOf('id="composer-full-access"') < toolbar.indexOf('class="send-controls"'),
    '#composer-full-access must be inside .composer-toolbar between + trigger and .send-controls'
  );
});

test('isAllowedAntiEditPath allows multi-level nonexistent nested directories while blocking symlink escapes and outside paths', async t => {
  const root = await mkdtemp(join(tmpdir(), 'quorum-anti-path-'));
  const work = join(root, 'repo');
  const outside = join(root, 'outside');
  const { mkdir } = await import('node:fs/promises');
  await mkdir(work, { recursive: true });
  await mkdir(outside, { recursive: true });
  t.after(() => rm(root, { recursive: true, force: true }));

  await writeFile(join(work, 'app.js'), 'export const a = 1;\n');
  await symlink(outside, join(work, 'escape-link'));

  assert.equal(await isAllowedAntiEditPath(work, join(work, 'app.js')), true);
  assert.equal(
    await isAllowedAntiEditPath(work, join(work, 'Evidence', 'ui-playtest-20261208', 'nested', 'run-qa-world.mjs'), { full: false }),
    true,
    'multi-level nonexistent nested dir inside workspace must be allowed',
  );
  assert.equal(
    await isAllowedAntiEditPath(work, join(work, 'Evidence', 'ui-playtest-20261208', 'nested', 'run-qa-world.mjs'), { full: true }),
    true,
  );
  assert.equal(
    await isAllowedAntiEditPath(work, join(work, 'escape-link', 'new-subdir', 'evil.js'), { full: true }),
    false,
    'symlink escape through nonexistent nested dir must be blocked even in fullAccess mode',
  );
  assert.equal(await isAllowedAntiEditPath(work, join(work, '.env'), { full: false }), false);
  assert.equal(await isAllowedAntiEditPath(work, join(work, '.env'), { full: true }), true);
  assert.equal(await isAllowedAntiEditPath(work, join(work, '.git', 'hooks', 'pre-commit'), { full: false }), false);
  assert.equal(await isAllowedAntiEditPath(work, join(outside, 'secret.txt'), { full: true }), false);

  assert.deepEqual(extractAntiEditPaths({ locations: [{ path: '/a/b.js' }], rawInput: { Path: '/ignored.js' } }), ['/a/b.js']);
  assert.deepEqual(extractAntiEditPaths({ rawInput: { TargetFile: '/a/new/c.js' } }), ['/a/new/c.js']);
});
