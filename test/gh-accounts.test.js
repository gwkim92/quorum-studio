import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { listGhAccounts, maskSecret, parseGhAuthStatus, resolveGhToken, validGhAccount } from '../lib/gh-accounts.js';
import { createShellService, runShellCommand } from '../lib/command-policy.js';
import { accountEnv } from '../lib/providers.js';
import { createCollaboration } from '../lib/collaboration.js';
import { message } from '../lib/store.js';
import { createGhAccountController } from '../public/gh-account-ui.js';
import { installDom, node } from './fixtures/mini-dom.js';

const sampleAuthStatus = `
github.com
  ✓ Logged in to github.com account example-writer (keyring)
  - Active account: true
  - Git operations protocol: https
  - Token: gho_************************************

  ✓ Logged in to github.com account example-reader (keyring)
  - Active account: false
  - Git operations protocol: https
  - Token: gho_************************************
`;

test('parseGhAuthStatus extracts multi-account entries cleanly without tokens', () => {
  const parsed = parseGhAuthStatus(sampleAuthStatus);
  assert.deepEqual(parsed, [
    { account: 'example-writer', host: 'github.com', active: true },
    { account: 'example-reader', host: 'github.com', active: false },
  ]);
  assert.equal(validGhAccount('example-reader'), true);
  assert.equal(validGhAccount('example-writer'), true);
  assert.equal(validGhAccount('bad/name'), false);
  assert.equal(validGhAccount(''), false);
});

test('listGhAccounts and resolveGhToken handle missing CLI, stripped env, and invalid names safely', async () => {
  const missing = await listGhAccounts({ exec: async () => { throw Object.assign(Error('ENOENT'), { code: 'ENOENT' }); } });
  assert.deepEqual(missing, { available: false, accounts: [] });

  let capturedEnv;
  const listed = await listGhAccounts({
    exec: async (_cmd, _args, opts) => {
      capturedEnv = opts.env;
      return { stdout: sampleAuthStatus, stderr: '' };
    },
  });
  assert.equal(listed.available, true);
  assert.equal(listed.accounts.length, 2);
  assert.equal(capturedEnv.GH_TOKEN, undefined);

  assert.equal(await resolveGhToken('../evil', { exec: async () => { throw Error('should not run'); } }), '');
  const tok = await resolveGhToken('example-reader', { exec: async () => ({ stdout: 'gho_secret12345678\n' }) });
  assert.equal(tok, 'gho_secret12345678');
});

test('maskSecret and runShellCommand hide injected GH_TOKEN while accountEnv forwards GH_TOKEN safely', async t => {
  const secret = 'gho_test_secret_token_987654';
  assert.equal(maskSecret(`token=${secret}`, [secret]), 'token=***GH_TOKEN***');

  const work = await mkdtemp(join(tmpdir(), 'quorum-gh-shell-'));
  t.after(() => rm(work, { recursive: true, force: true }));
  const res = await runShellCommand('printf "tok=%s" "$GH_TOKEN"', {
    cwd: work,
    env: { GH_TOKEN: secret },
    secrets: [secret],
  });
  assert.equal(res.ok, true);
  assert.equal(res.output, 'tok=***GH_TOKEN***');

  const providerEnv = accountEnv({ GH_TOKEN: secret, EVIL_KEY: 'nope' });
  assert.equal(providerEnv.GH_TOKEN, secret);
  assert.equal(providerEnv.EVIL_KEY, undefined);
});

test('collaboration saveSettings persists ghAccount and turn injects GH_TOKEN into provider and shellService', async t => {
  const work = await mkdtemp(join(tmpdir(), 'quorum-gh-collab-'));
  const srv = createServer((req, res) => shellService.handle(req, res));
  let port = 0;
  const shellService = createShellService({ endpoint: () => `http://127.0.0.1:${port}/api/shell` });
  srv.listen(0, '127.0.0.1');
  await once(srv, 'listening');
  port = srv.address().port;
  t.after(async () => {
    srv.close();
    await rm(work, { recursive: true, force: true });
  });

  const room = {
    id: 'r-gh',
    name: '예시 개발',
    workspace: work,
    demo: false,
    notes: '',
    coordinator: 'codex',
    fullAccess: true,
    ghAccount: 'example-reader',
    sessions: {},
    tasks: [],
    messages: [],
    run: null,
    history: [],
    models: {},
    contexts: {},
  };
  const store = { data: { rooms: [room] }, save() {} };
  const providerCalls = [];
  const collab = createCollaboration({
    store,
    emptyWorkspace: `${work}-empty`,
    publish() {},
    publishDelta() {},
    snapshot: async () => ({ kind: 'not-git' }),
    shell: shellService,
    resolveGhToken: async acct => (acct === 'example-reader' ? 'gho_mock_reader_123456' : ''),
    provider: async (id, opts) => {
      providerCalls.push({ id, opts });
      const res = await fetch(`http://127.0.0.1:${port}/api/shell`, {
        method: 'POST',
        headers: { 'content-type': 'application/json', authorization: `Bearer ${opts.shell.mcp.env.QUORUM_SHELL_TOKEN}` },
        body: JSON.stringify({ command: 'printf "gh=%s" "$GH_TOKEN"' }),
      });
      const json = await res.json();
      return `done:${json.text}\nHABLYU_RESULT done`;
    },
  });

  collab.start(room, { text: '@코덱 확인해', mode: 'work' });
  const deadline = Date.now() + 10_000;
  while (Date.now() < deadline && !['done', 'partial', 'error'].includes(room.run?.status)) {
    await new Promise(r => setTimeout(r, 20));
  }
  assert.equal(room.run?.status, 'done');

  assert.ok(providerCalls.length >= 1);
  assert.equal(providerCalls[0].opts.accountEnv?.GH_TOKEN, 'gho_mock_reader_123456');
  assert.match(providerCalls[0].opts.prompt, /example-reader/);
  const taskReply = room.tasks.at(-1)?.messages?.findLast(m => m.author === 'codex' && !m.pending);
  assert.ok(taskReply?.text.includes('gh=***GH_TOKEN***'), `Expected masked output, got: ${taskReply?.text}`);

  collab.saveSettings(room, { name: room.name, workspace: work, notes: '', ghAccount: 'example-writer' });
  assert.equal(room.ghAccount, 'example-writer');
  collab.saveSettings(room, { name: room.name, workspace: work, notes: '', ghAccount: '' });
  assert.equal(room.ghAccount, undefined);
});

test('계정 목록은 달라졌을 때만 다시 만들고, 저장하지 않은 선택은 지우지 않는다', async t => {
  const document = installDom(t);
  const ids = ['team-gh-account-wrap', 'team-gh-account', 'gh-account-row', 'gh-account-choice', 'composer-gh-account', 'composer-gh-account-label', 'gh-account-menu', 'settings-gh-account', 'create-gh-account'];
  for (const id of ids) document.body.append(Object.assign(node('div'), { id }));
  const $ = document.getElementById;
  const dialog = node('dialog');
  document.body.append(dialog);
  dialog.append($('settings-gh-account'));
  $('settings-gh-account').form = {};
  let room = { id: 'r', workspace: '/tmp/shop', ghAccount: '' };
  let sending = false;
  let accounts = [{ account: 'example-reader', host: 'github.com', active: true }];
  const ui = createGhAccountController({ $, api: async () => ({ available: true, accounts }), getRoom: () => room, isSending: () => sending, saveRoomSettings() {} });
  await ui.loadGhAccounts();
  const lists = ['team-gh-account', 'gh-account-choice', 'gh-account-menu', 'settings-gh-account', 'create-gh-account'];
  const first = () => lists.map(id => $(id).children[0]);
  const before = first();
  ui.renderGhAccountControls();
  assert.deepEqual(first().map((item, index) => item === before[index]), lists.map(() => true));
  // 고르는 대로 저장하는 선택은 저장하지 못하면 세션의 값으로 돌아오고, 창에서 고르는 중인 값은 남습니다.
  $('gh-account-choice').value = 'example-reader';
  $('settings-gh-account').value = 'example-reader';
  dialog.open = true;
  ui.renderGhAccountControls();
  assert.deepEqual([$('gh-account-choice').value, $('settings-gh-account').value], ['', 'example-reader']);
  accounts = [...accounts, { account: 'example-release', host: 'github.com', active: false }];
  await ui.loadGhAccounts();
  assert.deepEqual([$('gh-account-choice').children.length, $('settings-gh-account').children.length, $('settings-gh-account').value], [3, 3, 'example-reader']);
  dialog.open = false;
  room = { ...room, ghAccount: 'example-release' };
  ui.renderGhAccountControls();
  assert.deepEqual([$('gh-account-choice').value, $('settings-gh-account').value], ['example-release', 'example-release']);
  assert.equal($('gh-account-menu').querySelector('[aria-checked="true"]').dataset.ghAccount, 'example-release');
  sending = true;
  ui.renderGhAccountControls();
  assert.equal($('gh-account-menu').querySelector('button').disabled, true);
});

test('ghAccount UI preserves strict CSP and renders selectors in all 4 locations', async () => {
  const [html, app] = await Promise.all([
    readFile(new URL('../public/index.html', import.meta.url), 'utf8'),
    readFile(new URL('../public/app.js', import.meta.url), 'utf8'),
  ]);
  for (const id of [
    'composer-gh-account',
    'composer-gh-account-label',
    'gh-account-menu',
    'team-gh-account-wrap',
    'team-gh-account',
    'gh-account-row',
    'gh-account-choice',
    'settings-gh-account-wrap',
    'settings-gh-account',
  ]) {
    assert.ok(html.includes(`id="${id}"`), `index.html missing #${id}`);
  }
  assert.match(html, /id="composer-gh-account"[^>]*popovertarget="gh-account-menu"/);
  assert.match(app, /\/api\/gh\/accounts/);
  assert.match(app, /ghAccount/);
  assert.doesNotMatch(app, /innerHTML\s*=/, 'UI must not use innerHTML under strict CSP');
});
