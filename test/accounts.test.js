import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { existsSync, readdirSync, realpathSync } from 'node:fs';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { setTimeout as wait } from 'node:timers/promises';
import test from 'node:test';
import { loginCommand, openAccounts } from '../lib/accounts.js';
import { setSharedSession, setTaskSession, sharedSession, taskSession } from '../lib/account-sessions.js';
import { accountEnv, connections, loginStatus, runProvider } from '../lib/providers.js';
import { openStore } from '../lib/store.js';
import { createCollaboration } from '../lib/collaboration.js';
import { createAccountController } from '../public/account-ui.js';

async function temp(t, prefix) {
  const dir = await mkdtemp(join(tmpdir(), prefix));
  t.after(() => rm(dir, { recursive: true, force: true }));
  return dir;
}

async function until(check, label = 'condition') {
  for (let i = 0; i < 200; i++) {
    if (await check()) return;
    await wait(30);
  }
  assert.fail(label + ' did not settle in time');
}

function setEnv(t, values) {
  for (const [key, value] of Object.entries(values)) {
    const previous = process.env[key];
    t.after(() => {
      if (previous === undefined) delete process.env[key];
      else process.env[key] = previous;
    });
    if (value === undefined) delete process.env[key];
    else process.env[key] = value;
  }
}

// 홈 폴더를 임시 폴더로 바꿔 사용자의 실제 홈과 설정 폴더를 건드리지 않습니다.
async function accountsSandbox(t) {
  const root = await temp(t, 'quorum-accounts-');
  const home = join(root, 'home');
  const dataDir = join(root, 'data');
  const appRoot = join(root, 'app');
  await Promise.all([home, dataDir, appRoot, join(home, '.claude'), join(home, '.codex'), join(home, '.ssh')].map(dir => mkdir(dir, { recursive: true })));
  return { root, home, dataDir, appRoot, open: () => openAccounts({ dataDir, appRoot, home, onWarning() {} }) };
}

test('profiles are stored separately, survive a reload and keep the default profile implicit', async t => {
  const box = await accountsSandbox(t);
  const accounts = box.open();
  assert.deepEqual(accounts.runtime('claude'), { profile: 'default' });
  assert.equal(existsSync(join(box.dataDir, 'accounts.json')), false);

  const work = accounts.add('claude', { name: ' 회사 ' });
  assert.equal(work.name, '회사');
  assert.equal(work.managed, true);
  assert.equal(work.dir, join(box.dataDir, 'accounts', 'claude', work.id));
  assert(existsSync(work.dir), 'managed folder is created');
  assert.deepEqual(accounts.runtime('claude'), { profile: 'default' }, 'adding does not switch');

  accounts.activate('claude', work.id);
  assert.deepEqual(accounts.runtime('claude'), { profile: work.id, env: { CLAUDE_CONFIG_DIR: work.dir } });
  assert.deepEqual(accounts.runtime('codex'), { profile: 'default' }, 'other agents stay on their own profile');
  assert.deepEqual(accounts.envs(), { claude: { CLAUDE_CONFIG_DIR: work.dir } });

  const saved = JSON.parse(await readFile(join(box.dataDir, 'accounts.json'), 'utf8'));
  assert.equal(saved.version, 1);
  assert.equal(saved.agents.claude.active, work.id);
  assert.deepEqual(saved.agents.claude.profiles.map(item => item.name), ['회사']);
  assert(!JSON.stringify(saved).includes('@'), 'no email or token is stored');
  assert.equal(readdirSync(box.dataDir).filter(name => name.endsWith('.part')).length, 0, 'atomic write leaves no temporary file');

  const reopened = box.open();
  assert.equal(reopened.runtime('claude').profile, work.id);
  const view = reopened.list();
  assert.deepEqual(view.claude.profiles.map(item => [item.id, item.name, item.active]), [['default', '기본', false], [work.id, '회사', true]]);
  assert.equal(view.claude.profiles[0].loginCommand, 'claude auth login');
  assert.equal(view.claude.profiles[1].loginCommand, `CLAUDE_CONFIG_DIR='${work.dir}' claude auth login`);
  assert.equal(view.anti.supported, false);
  assert.match(view.anti.reason, /설정 폴더/);
});

test('renaming, deleting and switching follow the profile rules', async t => {
  const box = await accountsSandbox(t);
  const accounts = box.open();
  const first = accounts.add('codex', { name: '개인' });
  const second = accounts.add('codex', { name: '회사' });
  assert.throws(() => accounts.add('codex', { name: '회사' }), { status: 400 });
  assert.throws(() => accounts.add('codex', { name: '기본' }), { status: 400 });
  assert.throws(() => accounts.add('codex', { name: '' }), { status: 400 });
  assert.throws(() => accounts.add('codex', { name: 'x'.repeat(33) }), { status: 400 });
  assert.throws(() => accounts.add('codex', { name: '줄\n바꿈' }), { status: 400 });
  assert.throws(() => accounts.add('anti', { name: '회사' }), error => error.status === 400 && /지원하지 않습니다/.test(error.message));
  assert.throws(() => accounts.add('unknown', { name: '회사' }), { status: 400 });

  assert.throws(() => accounts.rename('codex', 'default', '새 이름'), { status: 400 });
  assert.throws(() => accounts.rename('codex', second.id, '개인'), { status: 400 });
  assert.equal(accounts.rename('codex', second.id, '회사 2').name, '회사 2');

  accounts.activate('codex', first.id);
  assert.throws(() => accounts.remove('codex', first.id), { status: 409 });
  assert.throws(() => accounts.remove('codex', 'default'), { status: 400 });
  assert.throws(() => accounts.activate('codex', 'missing'), { status: 404 });
  const removed = accounts.remove('codex', second.id);
  assert.equal(removed.dir, second.dir);
  assert(existsSync(second.dir), 'deleting a profile keeps its folder');
  assert.deepEqual(accounts.list().codex.profiles.map(item => item.id), ['default', first.id]);
  accounts.activate('codex', 'default');
  assert.deepEqual(accounts.runtime('codex'), { profile: 'default' });
});

test('an existing folder must be an absolute folder inside home and not a protected or shared one', async t => {
  const box = await accountsSandbox(t);
  const accounts = box.open();
  const existing = join(box.home, 'accounts', 'claude-work');
  await mkdir(existing, { recursive: true });
  for (const dir of [
    'relative/path', join(box.home, 'missing'), box.home, box.root, join(box.home, '.claude'), join(box.home, '.codex'),
    join(box.home, '.ssh'), box.appRoot, box.dataDir, '/etc', 'x'.repeat(1025), 'a\u0000b',
  ]) {
    assert.throws(() => accounts.add('claude', { name: '시험', dir }), { status: 400 }, dir);
  }
  await writeFile(join(box.home, 'file.txt'), 'x');
  assert.throws(() => accounts.add('claude', { name: '시험', dir: join(box.home, 'file.txt') }), { status: 400 });
  const custom = accounts.add('claude', { name: '회사', dir: existing + '/' });
  assert.equal(custom.managed, false);
  assert.equal(custom.dir.endsWith('claude-work'), true);
  assert.throws(() => accounts.add('codex', { name: '같은 폴더', dir: existing }), { status: 400 });
  const tilde = join(box.home, 'other');
  await mkdir(tilde);
  assert.equal(accounts.add('codex', { name: '물결', dir: '~/other' }).dir.endsWith('/other'), true);
  // 지운 프로필의 앱 폴더는 다시 등록할 수 있습니다.
  const managed = accounts.add('codex', { name: '앱 폴더' });
  accounts.remove('codex', managed.id);
  assert.equal(accounts.add('codex', { name: '되살림', dir: managed.dir }).dir, realpathSync(managed.dir));
  // 직접 지정한 폴더가 사라지면 전환을 거부합니다.
  const gone = join(box.home, 'gone');
  await mkdir(gone);
  const vanishing = accounts.add('claude', { name: '사라짐', dir: gone });
  await rm(gone, { recursive: true });
  assert.throws(() => accounts.activate('claude', vanishing.id), { status: 409 });
});

test('a broken or partly invalid accounts.json never stops the app and the broken file is kept aside', async t => {
  const box = await accountsSandbox(t);
  await writeFile(join(box.dataDir, 'accounts.json'), '{ not json');
  const warnings = [];
  const accounts = openAccounts({ dataDir: box.dataDir, appRoot: box.appRoot, home: box.home, onWarning: text => warnings.push(text) });
  assert.deepEqual(accounts.runtime('claude'), { profile: 'default' });
  assert.equal(warnings.length, 1);
  const aside = readdirSync(box.dataDir).filter(name => name.startsWith('accounts-broken-'));
  assert.equal(aside.length, 1);
  assert.equal(await readFile(join(box.dataDir, aside[0]), 'utf8'), '{ not json');
  assert.equal(accounts.add('claude', { name: '새 계정' }).name, '새 계정');

  await writeFile(join(box.dataDir, 'accounts.json'), JSON.stringify({
    version: 1,
    agents: {
      claude: {
        active: 'missing',
        profiles: [
          { id: 'good0001', name: '정상', dir: '/abs/good', managed: false },
          { id: 'default', name: '기본 흉내', dir: '/abs/x' },
          { id: 'bad id', name: '형식', dir: '/abs/y' },
          { id: 'good0002', name: '정상', dir: '/abs/dup-name' },
          { id: 'good0003', name: '상대', dir: 'relative' },
          'not an object',
        ],
      },
      codex: 'broken entry',
      anti: { active: 'x', profiles: [{ id: 'anti0001', name: '안티', dir: '/abs/anti' }] },
    },
  }));
  const partial = box.open();
  assert.deepEqual(partial.list().claude.profiles.map(item => item.id), ['default', 'good0001']);
  assert.equal(partial.runtime('claude').profile, 'default', 'an unknown active profile falls back to default');
  assert.deepEqual(partial.list().codex.profiles.map(item => item.id), ['default']);
  assert.deepEqual(partial.runtime('anti'), { profile: 'default' });

  await writeFile(join(box.dataDir, 'accounts.json'), JSON.stringify({ version: 99, agents: {} }));
  assert.deepEqual(box.open().runtime('claude'), { profile: 'default' }, 'an unknown file version is set aside, not trusted');
});

test('login commands quote the folder for a shell', () => {
  assert.equal(loginCommand('codex', { id: 'a1', dir: "/Users/me/it's here" }), `CODEX_HOME='/Users/me/it'\\''s here' codex login`);
  assert.equal(loginCommand('codex', { id: 'default' }), 'codex login');
  assert.equal(loginCommand('anti', { id: 'a1', dir: '/x' }), '');
});

test('account environment variables reach only the CLI of that agent', async t => {
  const dir = await temp(t, 'quorum-account-env-');
  const claudeBin = join(dir, 'fake-claude');
  const codexBin = join(dir, 'fake-codex');
  // 가짜 CLI는 받은 설정 폴더 변수를 그대로 돌려줍니다. 실제 계정·모델에는 닿지 않습니다.
  await writeFile(claudeBin, `#!/usr/bin/env node
    const seen = { claude: process.env.CLAUDE_CONFIG_DIR || '', codex: process.env.CODEX_HOME || '', extra: process.env.QUORUM_ACCOUNT_LEAK || '' };
    const args = process.argv.slice(2);
    if (args[0] === '--version') { console.log('9.9.9 (Claude Code)'); process.exit(0); }
    if (args[0] === 'auth') { console.log(JSON.stringify({ loggedIn: Boolean(seen.claude), authMethod: seen.claude ? 'claude.ai' : 'none' })); process.exit(0); }
    if (args.includes('--no-session-persistence')) process.exit(0);
    process.stdout.write(JSON.stringify({ type: 'system', subtype: 'init', session_id: 'env-session' }) + '\\n');
    process.stdout.write(JSON.stringify({ type: 'result', result: JSON.stringify(seen), session_id: 'env-session' }) + '\\n');
  `, { mode: 0o700 });
  await writeFile(codexBin, `#!/usr/bin/env node
    const args = process.argv.slice(2);
    if (args[0] === '--version') { console.log('codex-cli 9.9.9'); process.exit(0); }
    if (args[0] === 'login') {
      if (process.env.CODEX_HOME) { console.log('Logged in using ChatGPT'); process.exit(0); }
      console.log('Not logged in'); process.exit(1);
    }
    process.exit(1);
  `, { mode: 0o700 });
  setEnv(t, { CLAUDE_BIN: claudeBin, CODEX_BIN: codexBin, AGY_BIN: join(dir, 'missing-agy'), CLAUDE_CONFIG_DIR: undefined, CODEX_HOME: undefined });
  const profileDir = join(dir, 'claude-profile');
  const base = { cwd: dir, prompt: 'env check', onModel() {}, onSession() {}, onContext() {}, onText() {}, onActivity() {} };

  const withProfile = JSON.parse(await runProvider('claude', {
    ...base, signal: new AbortController().signal,
    accountEnv: { CLAUDE_CONFIG_DIR: profileDir, QUORUM_ACCOUNT_LEAK: 'no' },
  }));
  assert.deepEqual(withProfile, { claude: profileDir, codex: '', extra: '' }, 'only the allowed variable is added');
  const withoutProfile = JSON.parse(await runProvider('claude', { ...base, signal: new AbortController().signal }));
  assert.deepEqual(withoutProfile, { claude: '', codex: '', extra: '' });
  assert.equal(accountEnv({ CLAUDE_CONFIG_DIR: 'relative' }).CLAUDE_CONFIG_DIR, undefined, 'relative paths are ignored');

  const links = await connections(dir, false, { claude: { CLAUDE_CONFIG_DIR: profileDir } });
  assert.equal(links.find(item => item.id === 'claude').loggedIn, true);
  assert.equal(links.find(item => item.id === 'codex').loggedIn, false, 'the claude profile does not leak into codex');
  assert.equal(links.find(item => item.id === 'anti').installed, false);
  const swapped = await connections(dir, false, { codex: { CODEX_HOME: join(dir, 'codex-profile') } });
  assert.equal(swapped.find(item => item.id === 'claude').loggedIn, false);
  assert.equal(swapped.find(item => item.id === 'codex').loggedIn, true);

  assert.equal(await loginStatus('claude', { CLAUDE_CONFIG_DIR: profileDir }), true);
  assert.equal(await loginStatus('claude'), false);
  assert.equal(await loginStatus('codex'), false);
  assert.equal(await loginStatus('anti'), null);
});

test('session helpers keep the legacy fields as the default profile', () => {
  const room = { sessions: { claude: 'legacy' } };
  assert.equal(sharedSession(room, 'claude'), 'legacy');
  assert.equal(sharedSession(room, 'claude', 'work'), undefined);
  setSharedSession(room, 'claude', 'work', 'work-1');
  assert.deepEqual(room, { sessions: { claude: 'legacy' }, accountSessions: { claude: { work: 'work-1' } } });
  setSharedSession(room, 'claude', 'work', null);
  assert.deepEqual(room, { sessions: { claude: 'legacy' } });
  const task = { session: 'task-legacy' };
  assert.equal(taskSession(task), 'task-legacy');
  assert.equal(taskSession(task, 'work'), null);
  setTaskSession(task, 'work', 'task-work');
  assert.deepEqual(task, { session: 'task-legacy', accountSessions: { work: 'task-work' } });
  setTaskSession(task, 'work', null);
  assert.deepEqual(task, { session: 'task-legacy' });
});

async function collaborationSandbox(t, profiles) {
  const dir = await temp(t, 'quorum-account-room-');
  const store = openStore(dir);
  const calls = [];
  let counter = 0;
  const app = createCollaboration({
    store, emptyWorkspace: dir, publish() {},
    account: agent => profiles[agent] && profiles[agent] !== 'default'
      ? { profile: profiles[agent], env: { CLAUDE_CONFIG_DIR: '/profiles/' + profiles[agent] } }
      : { profile: 'default' },
    async provider(agent, options) {
      calls.push({ agent, stage: options.stage, session: options.session, accountEnv: options.accountEnv });
      if (options.session === 'stale') {
        options.onSessionReset();
      }
      if (!options.session || options.session === 'stale') options.onSession(`${profiles[agent] || 'default'}-${++counter}`);
      return '확인했습니다.';
    },
  });
  return { dir, store, app, calls };
}

test('switching profiles keeps every session id and resumes the original one on the way back', async t => {
  const profiles = { claude: 'default' };
  const { dir, store, app, calls } = await collaborationSandbox(t, profiles);
  // 프로필 개념이 없던 기존 방입니다. 기존 세션은 '기본' 프로필의 세션으로 이어집니다.
  const room = { id: 'legacy', name: 'legacy', workspace: '', demo: false, sessions: { claude: 'legacy-claude', codex: 'legacy-codex' }, tasks: [], messages: [], run: null };
  store.data.rooms.push(room);
  const send = async text => {
    app.start(room, { text, mode: 'discuss' });
    await until(() => room.run.status === 'done', 'run');
  };

  await send('@클로 첫 질문');
  assert.equal(calls.at(-1).session, 'legacy-claude');
  assert.equal(calls.at(-1).accountEnv, undefined);

  profiles.claude = 'work';
  await send('@클로 다른 계정에서');
  assert.equal(calls.at(-1).session, undefined, 'the new profile starts a new session');
  assert.deepEqual(calls.at(-1).accountEnv, { CLAUDE_CONFIG_DIR: '/profiles/work' });
  assert.deepEqual(room.sessions, { claude: 'legacy-claude', codex: 'legacy-codex' }, 'legacy sessions are untouched');
  const workSession = room.accountSessions.claude.work;
  assert.match(workSession, /^work-/);

  await send('@클로 같은 계정에서 이어서');
  assert.equal(calls.at(-1).session, workSession);

  profiles.claude = 'default';
  await send('@클로 원래 계정으로');
  assert.equal(calls.at(-1).session, 'legacy-claude', 'returning resumes the original session');
  assert.equal(calls.at(-1).accountEnv, undefined);

  profiles.claude = 'work';
  await send('@클로 다시 회사 계정');
  assert.equal(calls.at(-1).session, workSession);

  // rooms.json에는 기존 필드와 덧붙인 필드가 함께 저장됩니다.
  const saved = JSON.parse(await readFile(join(dir, 'rooms.json'), 'utf8'));
  const stored = saved.rooms.find(item => item.id === 'legacy');
  assert.deepEqual(stored.sessions, { claude: 'legacy-claude', codex: 'legacy-codex' });
  assert.deepEqual(stored.accountSessions, { claude: { work: workSession } });
});

test('a stale session in one profile clears only that profile, and reset clears every profile', async t => {
  const profiles = { claude: 'work' };
  const { store, app, calls } = await collaborationSandbox(t, profiles);
  const room = { id: 'stale', name: 'stale', workspace: '', demo: false, sessions: { claude: 'base' }, accountSessions: { claude: { work: 'stale', home: 'home-1' } }, tasks: [], messages: [], run: null };
  store.data.rooms.push(room);
  app.start(room, { text: '@클로 이어서', mode: 'discuss' });
  await until(() => room.run.status === 'done', 'run');
  assert.equal(calls.at(-1).session, 'stale');
  assert.equal(room.sessions.claude, 'base');
  assert.equal(room.accountSessions.claude.home, 'home-1');
  assert.match(room.accountSessions.claude.work, /^work-/);

  app.resetSession(room, { agent: 'claude' });
  assert.equal(room.sessions.claude, undefined);
  assert.equal(room.accountSessions, undefined);

  room.sessions.codex = 'codex-base';
  room.accountSessions = { codex: { work: 'codex-work' } };
  const task = { id: 't1', agent: 'claude', title: '작업', session: 'task-base', accountSessions: { work: 'task-work' }, messages: [], status: 'done' };
  room.tasks.push(task);
  app.resetSession(room, { taskId: 't1' });
  assert.equal(task.session, null);
  assert.equal(task.accountSessions, undefined);
  app.resetSession(room, { agent: 'all' });
  assert.deepEqual(room.sessions, {});
  assert.equal(room.accountSessions, undefined);
});

test('busy agents are reported while a run is active so switching can be refused', async t => {
  const profiles = {};
  const { store, app } = await collaborationSandbox(t, profiles);
  const room = { id: 'busy', name: 'busy', workspace: '', demo: false, sessions: {}, tasks: [], messages: [], run: null };
  store.data.rooms.push(room);
  assert.deepEqual([...app.busyAgents()], []);
  app.start(room, { text: '@코덱 오래 걸리는 질문', mode: 'discuss' });
  assert.deepEqual([...app.busyAgents()], ['codex']);
  await until(() => room.run.status === 'done', 'run');
  assert.deepEqual([...app.busyAgents()], []);
});

test('busyAgents ignores agents whose progress in an active room is already finished unless queued in tasks', async t => {
  const dir = await temp(t, 'quorum-busy-finished-');
  const store = openStore(dir);
  let releaseCodex;
  const codexWait = new Promise(resolve => { releaseCodex = resolve; });
  const app = createCollaboration({
    store,
    emptyWorkspace: dir,
    publish() {},
    async provider(agent, options) {
      if (options.stage === 'consult' && agent === 'claude') return '의견을 마쳤습니다.';
      await codexWait;
      return JSON.stringify({ message: '정리했습니다.', questions: [], questionOptions: [], consultations: [] });
    },
  });
  const room = { id: 'busy-partial', name: 'busy-partial', workspace: '', demo: false, sessions: {}, tasks: [], messages: [], run: null };
  store.data.rooms.push(room);
  app.start(room, { text: '@코덱 @클로 같이 확인해 줘', mode: 'discuss' });
  await until(() => room.run?.progress?.claude?.kind === 'done' && room.run?.status === 'running', 'claude done while codex pending');
  assert.equal(app.busyAgents().has('claude'), false, 'already finished claude can switch accounts');
  assert.equal(app.busyAgents().has('codex'), true, 'still-running codex stays busy');
  releaseCodex();
  await until(() => room.run.status === 'done', 'run done');
  assert.deepEqual([...app.busyAgents()], []);
});

test('attaching a folder later moves profile sessions into the previous-session record', async t => {
  const { store, app } = await collaborationSandbox(t, {});
  const room = { id: 'attach', name: 'attach', workspace: '', demo: false, sessions: { claude: 'base' }, accountSessions: { claude: { work: 'work-1' } }, tasks: [], messages: [{ id: 'm', author: 'user', text: '안녕', at: '2026-12-03T00:00:00.000Z' }], run: null };
  store.data.rooms.push(room);
  const folder = await temp(t, 'quorum-attach-');
  app.saveSettings(room, { name: 'attach', workspace: folder, notes: '', confirmNewSessions: true });
  assert.deepEqual(room.sessions, {});
  assert.equal(room.accountSessions, undefined);
  assert.deepEqual(room.previousSessions.at(-1).sessions, { claude: 'base' });
  assert.deepEqual(room.previousSessions.at(-1).accountSessions, { claude: { work: 'work-1' } });
});

const authVariables = ['ANTHROPIC_AUTH_TOKEN', 'ANTHROPIC_API_KEY', 'CLAUDE_CODE_OAUTH_TOKEN', 'CODEX_API_KEY', 'OPENAI_API_KEY'];
// 시험 서버에는 실행한 사람의 인증 변수를 넘기지 않고, 시험이 지정한 가짜 값만 넘깁니다.
function serverEnv(extra) {
  const env = { ...process.env };
  for (const name of authVariables) delete env[name];
  return { ...env, ...extra };
}

async function startServer(t, data, extraEnv) {
  const child = spawn(process.execPath, ['server.js'], {
    env: serverEnv({ PORT: '0', HABLYU_DATA_DIR: data, QUORUM_DATA_DIR: data, ...extraEnv }),
  });
  const exit = once(child, 'exit');
  let stopped = false;
  const stop = async () => {
    if (stopped) return;
    stopped = true;
    child.kill('SIGTERM');
    await exit;
  };
  t.after(stop);
  const [output] = await once(child.stdout, 'data');
  const base = output.toString().match(/http:\/\/127\.0\.0\.1:\d+/u)[0];
  return { base, stop };
}

test('account API validates input, refuses changes while the agent runs and feeds the connection view', async t => {
  const dir = await temp(t, 'quorum-account-http-');
  const data = join(dir, 'data');
  await mkdir(data);
  const claudeBin = join(dir, 'fake-claude');
  // 실제 턴은 멈춰 있다가 중단 신호로 끝납니다. 상태 명령은 설정 폴더 변수가 있을 때만 로그인됨을 돌려줍니다.
  await writeFile(claudeBin, `#!/usr/bin/env node
    const args = process.argv.slice(2);
    if (args[0] === '--version') { console.log('9.9.9 (Claude Code)'); process.exit(0); }
    if (args[0] === 'auth') { console.log(JSON.stringify({ loggedIn: Boolean(process.env.CLAUDE_CONFIG_DIR) })); process.exit(0); }
    if (args.includes('--no-session-persistence')) process.exit(0);
    process.stdout.write(JSON.stringify({ type: 'system', subtype: 'init', session_id: 'held-session' }) + '\\n');
    setInterval(() => {}, 1000);
  `, { mode: 0o700 });
  const env = { CLAUDE_BIN: claudeBin, CODEX_BIN: join(dir, 'missing-codex'), AGY_BIN: join(dir, 'missing-agy') };
  const { base, stop } = await startServer(t, data, env);
  const post = (path, payload, headers = {}) => fetch(base + path, {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json', ...headers },
    body: typeof payload === 'string' ? payload : JSON.stringify(payload),
  });

  const initial = await (await fetch(base + '/api/accounts')).json();
  assert.deepEqual(initial.claude.profiles.map(item => item.id), ['default']);
  assert.equal(initial.anti.supported, false);

  assert.equal((await post('/api/accounts/claude/profiles', { name: '회사' }, { origin: 'https://outside.example' })).status, 403);
  assert.equal((await post('/api/accounts/claude/profiles', { name: '회사' }, { 'content-type': 'text/plain' })).status, 415);
  assert.equal((await post('/api/accounts/claude/profiles', { name: 'x'.repeat(60000) })).status, 413);
  assert.equal((await post('/api/accounts/claude/profiles', { name: '' })).status, 400);
  assert.equal((await post('/api/accounts/claude/profiles', { name: '회사', dir: 'relative' })).status, 400);
  assert.equal((await post('/api/accounts/claude/profiles', { name: '회사', dir: '/etc' })).status, 400);
  assert.equal((await post('/api/accounts/claude/profiles', { name: '회사', dir: 42 })).status, 400);
  assert.equal((await post('/api/accounts/claude/profiles', { name: '회사', dir: '../../../etc' })).status, 400);
  assert.equal((await post('/api/accounts/anti/profiles', { name: '회사' })).status, 400);
  assert.equal((await post('/api/accounts/unknown/profiles', { name: '회사' })).status, 404);
  assert.equal((await fetch(base + '/api/accounts/claude/profiles')).status, 405);
  assert.equal((await post('/api/accounts/claude/profiles/default/rename', { name: '바꿈' })).status, 400);
  assert.equal((await post('/api/accounts/claude/profiles/default/delete', {})).status, 400);
  assert.equal((await post('/api/accounts/claude/activate', { profileId: 7 })).status, 400);
  assert.equal((await post('/api/accounts/claude/activate', { profileId: 'missing' })).status, 404);

  const created = await post('/api/accounts/claude/profiles', { name: '회사' });
  assert.equal(created.status, 201);
  const createdBody = await created.json();
  const { profile } = createdBody;
  const createdView = createdBody.accounts.claude.profiles.find(item => item.id === profile.id);
  assert.equal(createdView.loginCommand, `CLAUDE_CONFIG_DIR='${profile.dir}' claude auth login`, 'the login command is known right after adding');
  assert.equal('loggedIn' in createdView, false, 'login state is unknown, not failed, until it is checked');
  const quick = (await (await fetch(base + '/api/connections')).json()).find(item => item.id === 'claude');
  assert.equal('loggedIn' in quick.profiles.find(item => item.id === profile.id), false, 'inactive profiles are not checked without details');
  assert.deepEqual(quick.accountSwitch.overrides, [], 'no auth variable is set for this server');
  assert.equal(profile.dir, join(data, 'accounts', 'claude', profile.id));

  const before = await (await fetch(base + '/api/connections?details=yes')).json();
  const claudeBefore = before.find(item => item.id === 'claude');
  assert.equal(claudeBefore.loggedIn, false, 'default profile has no config dir in the fake');
  assert.deepEqual(claudeBefore.profile, { id: 'default', name: '기본' });
  assert.deepEqual(claudeBefore.accountSwitch, { supported: true, overrides: [] });
  assert.equal(claudeBefore.profiles.find(item => item.id === profile.id).loggedIn, true, 'inactive profile is checked with its own folder');
  assert.equal(before.find(item => item.id === 'anti').accountSwitch.supported, false);

  const activated = await post('/api/accounts/claude/activate', { profileId: profile.id });
  assert.equal(activated.status, 200);
  const after = await (await fetch(base + '/api/connections')).json();
  const claudeAfter = after.find(item => item.id === 'claude');
  assert.deepEqual(claudeAfter.profile, { id: profile.id, name: '회사' }, 'the cache was cleared after switching');
  assert.equal(claudeAfter.loggedIn, true);
  assert.equal((await post('/api/accounts/claude/profiles/' + profile.id + '/delete', {})).status, 409, 'active profile cannot be deleted');

  // 클로가 실행 중이면 전환·삭제를 거부합니다.
  const room = await (await post('/api/rooms', { name: '실행 중' })).json();
  const spare = await (await post('/api/accounts/claude/profiles', { name: '개인' })).json();
  assert.equal((await post('/api/rooms/' + room.id + '/message', { text: '@클로 기다려 줘', mode: 'discuss' })).status, 202);
  await until(async () => (await (await fetch(base + '/api/rooms/' + room.id)).json()).accountSessions?.claude?.[profile.id] === 'held-session', 'running state');
  const refused = await post('/api/accounts/claude/activate', { profileId: 'default' });
  assert.equal(refused.status, 409);
  assert.match((await refused.json()).error, /클로가 실행 중/);
  assert.equal((await post('/api/accounts/claude/profiles/' + spare.profile.id + '/delete', {})).status, 409);
  assert.equal((await post('/api/accounts/claude/profiles', { name: '실행 중 추가' })).status, 201, 'adding is still allowed');
  await post('/api/rooms/' + room.id + '/stop', {});
  await until(async () => !['running', 'stopping'].includes((await (await fetch(base + '/api/rooms/' + room.id)).json()).run?.status), 'stopped run');
  const stored = await (await fetch(base + '/api/rooms/' + room.id)).json();
  assert.equal(stored.sessions.claude, undefined, 'the default-profile slot is untouched');
  assert.equal(stored.accountSessions.claude[profile.id], 'held-session', 'the session is kept under the active profile');
  assert.equal((await post('/api/accounts/claude/activate', { profileId: 'default' })).status, 200);
  assert.equal((await post('/api/accounts/claude/profiles/' + spare.profile.id + '/rename', { name: '개인 2' })).status, 200);
  const deleted = await post('/api/accounts/claude/profiles/' + spare.profile.id + '/delete', {});
  assert.equal(deleted.status, 200);
  assert.equal((await deleted.json()).removed.dir, spare.profile.dir);

  // 다시 시작해도 프로필 목록과 활성 프로필이 남고, 깨진 파일로는 서버가 죽지 않습니다.
  await post('/api/accounts/claude/activate', { profileId: profile.id });
  await stop();
  const second = await startServer(t, data, env);
  const reloaded = await (await fetch(second.base + '/api/accounts')).json();
  assert.equal(reloaded.claude.active, profile.id);
  await second.stop();
  await writeFile(join(data, 'accounts.json'), '{broken');
  const third = await startServer(t, data, env);
  const recovered = await (await fetch(third.base + '/api/accounts')).json();
  assert.equal(recovered.claude.active, 'default');
  assert(readdirSync(data).some(name => name.startsWith('accounts-broken-')));
});

test('auth variables that override a stored login are reported by name only', async t => {
  const box = await accountsSandbox(t);
  const secret = 'dummy-value-not-a-key';
  const accounts = openAccounts({
    dataDir: box.dataDir, appRoot: box.appRoot, home: box.home, onWarning() {},
    env: { ANTHROPIC_API_KEY: secret, CLAUDE_CODE_OAUTH_TOKEN: '  ', CODEX_API_KEY: secret, OPENAI_API_KEY: secret },
  });
  const view = accounts.list();
  assert.deepEqual(view.claude.overrides, ['ANTHROPIC_API_KEY'], 'blank values do not count');
  assert.deepEqual(view.codex.overrides, [], 'codex variables are not documented to override a stored login');
  assert(!JSON.stringify(view).includes(secret));

  const dir = await temp(t, 'quorum-account-override-');
  const data = join(dir, 'data');
  await mkdir(data);
  const { base } = await startServer(t, data, {
    CLAUDE_BIN: join(dir, 'missing-claude'), CODEX_BIN: join(dir, 'missing-codex'), AGY_BIN: join(dir, 'missing-agy'),
    ANTHROPIC_API_KEY: secret, CLAUDE_CODE_OAUTH_TOKEN: secret,
  });
  const listText = await (await fetch(base + '/api/accounts')).text();
  const connectionText = await (await fetch(base + '/api/connections?details=yes')).text();
  for (const text of [listText, connectionText]) assert(!text.includes(secret), 'values never leave the server');
  assert.deepEqual(JSON.parse(listText).claude.overrides, ['ANTHROPIC_API_KEY', 'CLAUDE_CODE_OAUTH_TOKEN']);
  const claude = JSON.parse(connectionText).find(item => item.id === 'claude');
  assert.deepEqual(claude.accountSwitch.overrides, ['ANTHROPIC_API_KEY', 'CLAUDE_CODE_OAUTH_TOKEN']);
  assert.deepEqual(JSON.parse(connectionText).find(item => item.id === 'codex').accountSwitch.overrides, []);
});

test('single-agent connections?agent=claude&details=yes returns plan metadata and skips re-probing other agents', async t => {
  const dir = await temp(t, 'quorum-single-agent-conn-');
  const data = join(dir, 'data');
  await mkdir(data);
  const codexCountFile = join(dir, 'codex-calls.txt');
  const claudeBin = join(dir, 'fake-claude');
  const codexBin = join(dir, 'fake-codex');
  await writeFile(claudeBin, `#!/usr/bin/env node
    const args = process.argv.slice(2);
    if (args[0] === '--version') { console.log('2.1.327 (Claude Code)'); process.exit(0); }
    if (args[0] === 'auth') {
      const isAlt = Boolean(process.env.CLAUDE_CONFIG_DIR);
      console.log(JSON.stringify({
        loggedIn: true,
        authMethod: 'claude.ai',
        email: 'user@example.com',
        orgName: 'Org',
        planTier: isAlt ? 'max_20x' : 'other',
        subscriptionType: isAlt ? 'max' : 'team',
      }));
      process.exit(0);
    }
    if (args.includes('--no-session-persistence')) process.exit(0);
  `, { mode: 0o700 });
  await writeFile(codexBin, `#!/usr/bin/env node
    const fs = require('node:fs');
    const args = process.argv.slice(2);
    if (args[0] === '--version') { fs.appendFileSync(${JSON.stringify(codexCountFile)}, 'call\\n'); console.log('0.174.0'); process.exit(0); }
    if (args[0] === 'login') { console.log('Logged in using ChatGPT'); process.exit(0); }
    process.exit(0);
  `, { mode: 0o700 });

  const { base } = await startServer(t, data, {
    CLAUDE_BIN: claudeBin,
    CODEX_BIN: codexBin,
    AGY_BIN: join(dir, 'missing-agy'),
  });
  const post = (path, payload) => fetch(base + path, {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify(payload),
  });
  const created = await (await post('/api/accounts/claude/profiles', { name: '개인계정' })).json();
  const full = await (await fetch(base + '/api/connections?details=yes')).json();
  const fullClaude = full.find(x => x.id === 'claude');
  assert.equal(fullClaude.profiles.find(p => p.id === 'default').plan, 'team');
  assert.equal(fullClaude.profiles.find(p => p.id === created.profile.id).plan, 'max_20x');
  const codexCallsAfterFull = (await readFile(codexCountFile, 'utf8')).trim().split('\n').filter(Boolean).length;

  await post('/api/accounts/claude/activate', { profileId: created.profile.id });
  const onlyClaude = await (await fetch(base + '/api/connections?refresh=yes&details=yes&agent=claude')).json();
  const updatedClaude = onlyClaude.find(x => x.id === 'claude');
  assert.equal(updatedClaude.profile.id, created.profile.id);
  assert.equal(updatedClaude.account.plan, 'max_20x');
  const codexCallsAfterSingle = (await readFile(codexCountFile, 'utf8')).trim().split('\n').filter(Boolean).length;
  assert.equal(codexCallsAfterSingle, codexCallsAfterFull, 'other agents were served from snapshot without re-probing');
});

test('createAccountController polls target profile loggedIn and refreshes only switched agent', async t => {
  const links = [{
    id: 'claude',
    loggedIn: true,
    profile: { id: 'default', name: '기본' },
    account: { email: 'user@example.com', plan: 'team' },
    quota: [{ period: '주간', remaining: 80 }],
    profiles: [
      { id: 'default', name: '기본', active: true, loggedIn: true, plan: 'team', email: 'user@example.com' },
      { id: 'alt1', name: '새계정', active: false, loggedIn: false },
    ],
  }];
  const accountUi = {};
  const loginLive = {};
  const refreshCalls = [];
  const toasts = [];
  let altLoggedIn = false;
  const dialogEl = { open: true };
  const ctrl = createAccountController({
    $: id => (id === 'connection-dialog' ? dialogEl : null),
    people: { claude: { name: '클로' } },
    getLinks: () => links,
    accountState: id => (accountUi[id] ??= { mode: '', name: '', dir: '', rename: '', message: '', error: '', busy: false, open: false }),
    loginLive,
    isChecking: () => false,
    setAccountFocus() {},
    renderEngineStrip() {},
    async refreshConnections(refresh, details, opts) {
      refreshCalls.push({ refresh, details, opts });
      if (altLoggedIn) links[0].profiles[1].loggedIn = true;
    },
    renderConnections() {},
    showAppToast(toast) { toasts.push(toast); },
    byId: (arr, id) => arr.find(x => x.id === id),
    node: (tag, cls, text) => ({ tag, className: cls, textContent: text || '', dataset: {}, append() {}, setAttribute() {}, addEventListener() {} }),
    button: () => ({}),
    async api(path) {
      if (path.endsWith('/login')) return { status: 'pending', url: 'https://claude.ai/oauth', message: '진행 중' };
      if (path.endsWith('/activate')) {
        return {
          accounts: {
            claude: {
              active: 'alt1',
              profiles: [
                { id: 'default', name: '기본', active: false },
                { id: 'alt1', name: '새계정', active: true },
              ],
            },
          },
        };
      }
      return {};
    },
    t: k => k,
  });

  // Switching account calls refreshConnections with { agent: 'claude' } and preserves target status
  await ctrl.switchProfile('claude', { id: 'alt1', name: '새계정', loggedIn: true });
  assert.deepEqual(refreshCalls.at(-1), { refresh: true, details: true, opts: { agent: 'claude' } });
  assert.equal(links[0].profile.id, 'alt1');

  // Target profile login tracks by profile key and does not false-complete when only active profile is logged in
  links[0].loggedIn = true;
  links[0].profiles[1].loggedIn = false;
  await ctrl.startOneClickLogin('claude', { id: 'alt1', name: '새계정' });
  assert.equal(loginLive['claude:alt1']?.status, 'pending');
  assert.equal(loginLive['claude:default'], undefined);
  ctrl.stopLoginPolling();
});
