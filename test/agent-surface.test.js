// 에이전트 실행 표면: 턴 토큰을 프로세스 인자에 넣지 않기, 명령을 알 수 없는 안티 실행 요청은 묻기,
// 경로 없이 작업 폴더 코드를 실행하는 프로젝트 MCP 설정의 경고와 해시.
import test from 'node:test';
import assert from 'node:assert/strict';
import { chmod, mkdir, mkdtemp, readFile, realpath, rm, symlink, utimes, writeFile } from 'node:fs/promises';
import { existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import {
  antigravityCommand, antigravityCommandCwd, antigravityMcpCall, antigravityUnknownCommand, claudeArgs, claudeMcpConfig, codexConfigArgs, codexMcpSecretEnv, runProvider,
} from '../lib/providers.js';
import { analyzeServerRunner, openProjectMcpApprovals } from '../lib/project-mcp-approval.js';
import { opaqueShape } from '../public/project-mcp-ui.js';

const turnToken = 'turn-token-' + 'a'.repeat(40);
const sharedSecret = 'shared-secret-' + 'b'.repeat(24);
const shell = { mcp: { command: process.execPath, args: ['/app/lib/quorum-mcp.js'], script: '/app/lib/quorum-mcp.js', env: { QUORUM_SHELL_URL: 'http://127.0.0.1:9/api/shell', QUORUM_SHELL_TOKEN: turnToken } } };
const sharedMcps = [{ name: 'docs', transport: 'stdio', command: 'docs-mcp', args: [], env: { DOCS_API_KEY: sharedSecret } }];
const noop = () => {};
const baseOptions = { onSession: noop, onModel: noop, onContext: noop, onText: noop, onActivity: noop, onTrace: noop };

async function tempDir(t, prefix) {
  const dir = await mkdtemp(join(tmpdir(), prefix));
  t.after(() => rm(dir, { recursive: true, force: true }));
  return dir;
}

function withBin(t, key, file) {
  const previous = process.env[key];
  process.env[key] = file;
  t.after(() => {
    if (previous === undefined) delete process.env[key];
    else process.env[key] = previous;
  });
}

test('Claude MCP config goes through a private temporary file, not the process arguments', async t => {
  const dir = await tempDir(t, 'quorum-surface-claude-');
  const report = join(dir, 'report.json');
  const fake = join(dir, 'claude');
  await writeFile(fake, `#!/usr/bin/env node
const fs = require('node:fs');
let input = ''; process.stdin.on('data', c => input += c);
process.stdin.on('end', () => {
  const at = process.argv.indexOf('--mcp-config');
  const path = at > 0 ? process.argv[at + 1] : '';
  const stat = path && fs.existsSync(path) ? fs.statSync(path) : null;
  fs.writeFileSync(${JSON.stringify(report)}, JSON.stringify({
    argv: process.argv.slice(2), path, mode: stat ? (stat.mode & 0o777) : null,
    dirMode: stat ? (fs.statSync(require('node:path').dirname(path)).mode & 0o777) : null,
    config: stat ? JSON.parse(fs.readFileSync(path, 'utf8')) : null,
  }));
  console.log(JSON.stringify({ type: 'system', subtype: 'init', session_id: 's1', model: 'claude-sonnet' }));
  console.log(JSON.stringify({ type: 'result', session_id: 's1', result: '확인했습니다.' }));
});
`, { mode: 0o700 });
  withBin(t, 'CLAUDE_BIN', fake);
  // 서버가 멈춰 남은 오래된 설정 폴더는 첫 Claude 턴에서 지웁니다. 최근 것은 그대로 둡니다.
  const stale = await mkdtemp(join(tmpdir(), 'quorum-mcp-'));
  const fresh = await mkdtemp(join(tmpdir(), 'quorum-mcp-'));
  t.after(() => Promise.all([rm(stale, { recursive: true, force: true }), rm(fresh, { recursive: true, force: true })]));
  const old = new Date(Date.now() - 3 * 24 * 60 * 60 * 1000);
  await utimes(stale, old, old);
  await runProvider('claude', { ...baseOptions, cwd: dir, signal: new AbortController().signal, prompt: '확인', writable: false, shell, sharedMcps });
  const seen = JSON.parse(await readFile(report, 'utf8'));
  const argv = seen.argv.join('\n');
  assert.equal(argv.includes(turnToken), false, 'turn token is not in the arguments');
  assert.equal(argv.includes(sharedSecret), false, 'shared MCP secret is not in the arguments');
  assert.equal(seen.mode, 0o600);
  assert.equal(seen.dirMode, 0o700);
  assert.equal(seen.config.mcpServers.quorum.env.QUORUM_SHELL_TOKEN, turnToken);
  assert.equal(seen.config.mcpServers.docs.env.DOCS_API_KEY, sharedSecret);
  assert.equal(existsSync(seen.path), false, 'the config file is removed after the turn');
  assert.equal(existsSync(stale), false, 'a stale config folder is swept');
  assert.equal(existsSync(fresh), true, 'a recent config folder is kept');

  // 인자 모양: 파일 경로를 주면 그 경로만 들어갑니다.
  const args = claudeArgs({ writable: false, shell, mcpConfigFile: '/tmp/x/mcp.json' });
  assert.equal(args[args.indexOf('--mcp-config') + 1], '/tmp/x/mcp.json');
  assert.equal(claudeMcpConfig({ writable: false }), null);
});

test('Codex receives turn tokens through env_vars and its environment, not the arguments', async t => {
  const args = await codexConfigArgs({ writable: false, shell });
  const joined = args.join('\n');
  assert.equal(joined.includes(turnToken), false);
  const server = args.find(item => item.startsWith('mcp_servers.quorum='));
  assert.match(server, /env_vars=\["QUORUM_SHELL_TOKEN"\]/u);
  assert.match(server, /"QUORUM_SHELL_URL"="http:\/\/127\.0\.0\.1:9\/api\/shell"/u);
  assert.deepEqual(codexMcpSecretEnv({ shell }), { QUORUM_SHELL_TOKEN: turnToken });
  assert.deepEqual(codexMcpSecretEnv({}), {});
  // 전체 권한에서는 에이전트 명령이 app-server 환경을 물려받으므로 턴 토큰을 빼도록 설정합니다.
  const fullArgs = await codexConfigArgs({ writable: true, fullAccess: true, shell });
  assert.equal(fullArgs.join('\n').includes(turnToken), false);
  assert.ok(fullArgs.includes('shell_environment_policy.exclude=["QUORUM_*_TOKEN"]'));

  const dir = await tempDir(t, 'quorum-surface-codex-');
  const report = join(dir, 'report.json');
  const fake = join(dir, 'codex');
  await writeFile(fake, `#!/usr/bin/env node
require('node:fs').writeFileSync(${JSON.stringify(report)}, JSON.stringify({ argv: process.argv.slice(2), token: process.env.QUORUM_SHELL_TOKEN || '' }));
process.exit(3);
`, { mode: 0o700 });
  withBin(t, 'CODEX_BIN', fake);
  await runProvider('codex', { ...baseOptions, cwd: dir, signal: new AbortController().signal, prompt: '확인', writable: false, shell }).catch(() => {});
  const seen = JSON.parse(await readFile(report, 'utf8'));
  assert.equal(seen.argv.join('\n').includes(turnToken), false);
  assert.equal(seen.token, turnToken, 'the app-server process gets the token as an environment variable');
});

test('Antigravity execute requests without a real command are asked, never auto-allowed', async t => {
  assert.equal(antigravityCommand({ title: 'Run ls', rawInput: {} }), '');
  assert.equal(antigravityCommand({ title: 'Run ls', rawInput: { command: ['ls'] } }), '');
  assert.equal(antigravityCommand({ rawInput: { command: '  ls -la ' } }), 'ls -la');
  assert.equal(antigravityCommand({ rawInput: { CommandLine: 'git status' } }), 'git status');
  assert.equal(antigravityCommand({ rawInput: { command: '   ' } }), '');
  // 명령 필드가 서로 다르거나 문자열이 아닌 값이 섞이면 명령을 모르는 것으로 봅니다(묻기).
  assert.equal(antigravityCommand({ rawInput: { command: 'ls', CommandLine: 'other' } }), '');
  assert.equal(antigravityCommand({ rawInput: { command: 'ls', CommandLine: ['other'] } }), '');
  assert.equal(antigravityCommand({ rawInput: { command: 'ls', CommandLine: ' ls ' } }), 'ls');
  assert.deepEqual(antigravityUnknownCommand({ title: 'Run ls\nmore' }), { kind: 'shell', server: '명령 실행 · 내용 확인 못 함', tool: '표시된 이름: Run ls more', commandUnknown: true });
  assert.equal('toolId' in antigravityUnknownCommand({ title: 'Run ls' }), false, 'cannot be remembered as always allowed');

  const dir = await tempDir(t, 'quorum-surface-agy-');
  const modeFile = join(dir, 'mode.json');
  const log = join(dir, 'log.jsonl');
  const fake = join(dir, 'agy');
  await writeFile(fake, `#!/usr/bin/env node
const fs = require('node:fs');
const readline = require('node:readline');
const rl = readline.createInterface({ input: process.stdin });
const send = value => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', ...value }) + '\\n');
let promptId = null;
rl.on('line', line => {
  const msg = JSON.parse(line);
  if (msg.method === 'initialize') send({ id: msg.id, result: { protocolVersion: 1, agentCapabilities: {} } });
  else if (msg.method === 'session/new') send({ id: msg.id, result: { sessionId: 's1' } });
  else if (msg.method === 'session/prompt') {
    promptId = msg.id;
    const toolCall = JSON.parse(fs.readFileSync(${JSON.stringify(modeFile)}, 'utf8'));
    send({ id: 900, method: 'session/request_permission', params: { sessionId: 's1', toolCall, options: [{ optionId: 'yes', kind: 'allow_once' }, { optionId: 'no', kind: 'reject_once' }] } });
  } else if (msg.id === 900) {
    fs.appendFileSync(${JSON.stringify(log)}, JSON.stringify(msg.result) + '\\n');
    send({ method: 'session/update', params: { update: { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: '끝' } } } });
    send({ id: promptId, result: { stopReason: 'end_turn' } });
  }
});
`, { mode: 0o700 });
  await chmod(fake, 0o755);
  withBin(t, 'AGY_BIN', fake);
  const run = async (toolCall, options, answer) => {
    await writeFile(modeFile, JSON.stringify(toolCall));
    const asked = [];
    await runProvider('anti', {
      ...baseOptions, cwd: dir, signal: new AbortController().signal, prompt: '확인', writable: true, allowTestShell: true, ...options,
      onMcpPermission: async request => { asked.push(request); return answer; },
    });
    const lines = (await readFile(log, 'utf8')).trim().split('\n');
    return { outcome: JSON.parse(lines.at(-1)).outcome.optionId, asked };
  };
  // 제목만 있는 실행 요청: 묻고, 사용자가 거절하면 거절합니다.
  let result = await run({ kind: 'execute', title: 'Run ls' }, {}, false);
  assert.equal(result.outcome, 'no');
  assert.equal(result.asked.length, 1);
  assert.equal(result.asked[0].server, '명령 실행 · 내용 확인 못 함');
  // 전체 권한에서도 명령을 알 수 없으면 묻습니다. 허용하면 그대로 허용합니다.
  result = await run({ kind: 'execute', title: 'Run ls', rawInput: {} }, { fullAccess: true }, true);
  assert.equal(result.outcome, 'yes');
  assert.equal(result.asked.length, 1);
  // 실제 명령이 있으면 예전처럼 명령 정책으로 판정합니다(자동 허용 목록의 명령은 묻지 않음).
  result = await run({ kind: 'execute', title: 'Run something else', rawInput: { command: 'ls' } }, {}, false);
  assert.equal(result.outcome, 'yes');
  assert.equal(result.asked.length, 0);
  // 실행 폴더를 작업 폴더로 고른 요청도 같습니다.
  result = await run({ kind: 'execute', rawInput: { command: 'ls', Cwd: dir } }, {}, false);
  assert.equal(result.outcome, 'yes');
  assert.equal(result.asked.length, 0);
});

test('Antigravity auto-allowed commands must stay inside the workspace by real location', async t => {
  assert.equal(antigravityCommandCwd({ rawInput: { command: 'ls' } }), '');
  assert.equal(antigravityCommandCwd({ rawInput: { command: 'ls', Cwd: '/w' } }), '/w');
  assert.equal(antigravityCommandCwd({ rawInput: { command: 'ls', cwd: '/w', Cwd: '/x' } }), null, '엇갈리는 실행 폴더');
  assert.equal(antigravityCommandCwd({ rawInput: { command: 'ls', Cwd: ['/w'] } }), null);

  const dir = await tempDir(t, 'quorum-surface-agy-path-');
  const outside = await tempDir(t, 'quorum-surface-agy-out-');
  await writeFile(join(outside, 'note.txt'), 'x');
  await symlink(outside, join(dir, 'out'));
  await writeFile(join(dir, 'a.txt'), 'a');
  const modeFile = join(dir, 'mode.json');
  const log = join(dir, 'log.jsonl');
  const fake = join(dir, 'agy');
  await writeFile(fake, `#!/usr/bin/env node
const fs = require('node:fs');
const readline = require('node:readline');
const rl = readline.createInterface({ input: process.stdin });
const send = value => process.stdout.write(JSON.stringify({ jsonrpc: '2.0', ...value }) + '\\n');
let promptId = null;
rl.on('line', line => {
  const msg = JSON.parse(line);
  if (msg.method === 'initialize') send({ id: msg.id, result: { protocolVersion: 1, agentCapabilities: {} } });
  else if (msg.method === 'session/new') send({ id: msg.id, result: { sessionId: 's1' } });
  else if (msg.method === 'session/prompt') {
    promptId = msg.id;
    const toolCall = JSON.parse(fs.readFileSync(${JSON.stringify(modeFile)}, 'utf8'));
    send({ id: 900, method: 'session/request_permission', params: { sessionId: 's1', toolCall, options: [{ optionId: 'yes', kind: 'allow_once' }, { optionId: 'no', kind: 'reject_once' }] } });
  } else if (msg.id === 900) {
    fs.appendFileSync(${JSON.stringify(log)}, JSON.stringify(msg.result) + '\\n');
    send({ method: 'session/update', params: { update: { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: '끝' } } } });
    send({ id: promptId, result: { stopReason: 'end_turn' } });
  }
});
`, { mode: 0o700 });
  await chmod(fake, 0o755);
  withBin(t, 'AGY_BIN', fake);
  const run = async (rawInput, options = {}) => {
    await writeFile(modeFile, JSON.stringify({ kind: 'execute', title: 'Run', rawInput }));
    const asked = [];
    await runProvider('anti', {
      ...baseOptions, cwd: dir, signal: new AbortController().signal, prompt: '확인', writable: true, allowTestShell: true, ...options,
      onMcpPermission: async request => { asked.push(request); return false; },
    });
    const lines = (await readFile(log, 'utf8')).trim().split('\n');
    return { outcome: JSON.parse(lines.at(-1)).outcome.optionId, asked };
  };
  // 작업 폴더 안 경로는 그대로 자동 허용합니다(절대 경로로 적어도 작업 폴더 안이면 같음).
  for (const command of ['cat a.txt', `cat ${join(dir, 'a.txt')}`]) {
    const result = await run({ command });
    assert.deepEqual([result.outcome, result.asked.length], ['yes', 0], command);
  }
  // 링크를 따라간 실제 위치가 밖이거나, 실행 폴더가 작업 폴더가 아니거나, 밖의 절대 경로면 묻습니다.
  for (const rawInput of [
    { command: 'cat out/note.txt' },
    { command: 'ls out' },
    { command: 'ls', Cwd: outside },
    { command: 'ls', Cwd: 'out' },
    { command: 'ls', cwd: dir, Cwd: outside },
    { command: `cat ${join(outside, 'note.txt')}` },
  ]) {
    const result = await run(rawInput);
    assert.deepEqual([result.outcome, result.asked.length], ['no', 1], JSON.stringify(rawInput));
    assert.equal(result.asked[0].kind, 'shell');
    // 이번만 허용할 수 있는 요청이다(승인 기억 키 없음). 실행 폴더가 다르면 그 폴더를 따로 싣는다.
    // 밖의 절대 경로를 글자로 적은 명령은 일반 승인 명령이라 똑같은 명령에 한해 계속 허용할 수 있다.
    if (rawInput.command.startsWith('cat /')) {
      assert.equal(result.asked[0].toolId, `run:${rawInput.command}`);
      continue;
    }
    assert.equal('toolId' in result.asked[0], false, JSON.stringify(rawInput));
    assert.ok(['outside', 'cwd-other', 'cwd-unknown'].includes(result.asked[0].onceReason), JSON.stringify(rawInput));
    if (rawInput.Cwd === outside && !rawInput.cwd) assert.equal(result.asked[0].runDir, await realpath(outside));
  }
  // 전체 권한에서는 이전처럼 차단 목록만 적용합니다.
  const full = await run({ command: 'cat out/note.txt' }, { fullAccess: true });
  assert.deepEqual([full.outcome, full.asked.length], ['yes', 0]);
});

test('runner analysis recognizes configs that run workspace code without a path', () => {
  const reasons = (command, args = [], env) => [...analyzeServerRunner({ transport: 'stdio', command, args, env }).reasons];
  assert.deepEqual(reasons('npm', ['run', 'mcp']), ['script']);
  assert.deepEqual(reasons('/usr/bin/env', ['A=1', 'pnpm', 'start']), ['script']);
  assert.deepEqual(reasons('yarn', ['dlx', 'some-server']), []);
  assert.deepEqual(reasons('python3', ['-m', 'tools.server']), ['module']);
  assert.deepEqual(reasons('uv', ['run', 'server']), ['project']);
  assert.deepEqual(reasons('bash', ['-lc', 'npm start']), ['shell', 'script']);
  assert.deepEqual(reasons('node', ['-e', 'require("./a")']), ['inline']);
  assert.deepEqual(reasons('node', ['server.js'], { NODE_OPTIONS: '--require ./hook.js' }), ['env']);
  assert.deepEqual(reasons('npx', ['-y', '@scope/server']), [], 'npx alone is checked against the workspace install later');
  assert.deepEqual(reasons('docs-mcp', ['--stdio']), []);
  // 흔한 다른 표기와 감싸는 명령도 알아봅니다.
  assert.deepEqual(reasons('node', ['--run', 'start']), ['script']);
  assert.deepEqual(reasons('corepack', ['pnpm', 'start']), ['script']);
  assert.deepEqual(reasons('npx', ['-c', 'node tool.js']), ['shell']);
  assert.deepEqual(reasons('node', ['--eval=require("./t.js")']), ['inline']);
  assert.deepEqual(reasons('python3', ['-Im', 'srv']), ['module']);
  assert.deepEqual(reasons('python3', ['-W', 'ignore', '-m', 'srv']), ['module']);
  assert.deepEqual(reasons('python3', ['-Ic', 'import x']), ['inline']);
  assert.deepEqual(reasons('perl', ['-we', 'print 1']), ['inline']);
  for (const [command, args] of [['env', ['-u', 'NAME', 'npm', 'start']], ['sudo', ['-u', 'me', 'npm', 'start']], ['nice', ['-n', '5', 'npm', 'start']], ['timeout', ['10', 'npm', 'start']], ['op', ['run', '--', 'npm', 'start']]]) {
    assert.deepEqual(reasons(command, args), ['script'], command);
  }
  assert.deepEqual(reasons('node', ['server.js'], { LOG_FILE: 'server.log' }), [], 'only loader variables are warned about');
  // 값을 받는 옵션 뒤에 오는 코드 옵션도 찾습니다.
  assert.deepEqual(reasons('node', ['-r', './hook.js', '-e', 'run()']), ['inline']);
  assert.deepEqual(reasons('ruby', ['-I', 'lib', '-e', 'run']), ['inline']);
  assert.deepEqual(reasons('perl', ['-x', '-e', 'print 1']), ['inline'], 'attached-only options do not swallow the next argument');
  assert.deepEqual(reasons('perl', ['-x', '-we', 'print 1']), ['inline']);
  assert.deepEqual(reasons('ruby', ['-x', '-we', 'run']), ['inline']);
  const envCandidates = env => analyzeServerRunner({ transport: 'stdio', command: 'srv', args: [], env }).candidates;
  assert.deepEqual(envCandidates({ PLUGIN: './plugins/extra.js', LOG_FILE: 'server.log', DATA_DIR: 'data' }), ['./plugins/extra.js'], 'code-like env paths are hashed');
  const probes = (command, args) => analyzeServerRunner({ transport: 'stdio', command, args }).probes;
  assert.deepEqual(probes('npm', ['--prefix', 'sub', 'start']), ['sub/package.json']);
  assert.deepEqual(probes('pnpm', ['-C', 'dir', 'start']), ['dir/package.json']);
  assert.deepEqual(probes('yarn', ['--cwd=sub', 'start']), ['sub/package.json']);
  assert.deepEqual(probes('uv', ['--directory', 'sub', 'run', 'x']), ['sub/pyproject.toml']);
  assert.deepEqual(probes('bash', ['-c', 'cd x && FOO=1 npm start']), ['x/package.json']);
  assert.deepEqual([...analyzeServerRunner({ transport: 'stdio', command: 'npm', args: 'run x' }).reasons], ['script'], 'odd input does not throw');
});

test('bundled short options are read per interpreter, without a length limit', () => {
  const reasons = (command, args) => [...analyzeServerRunner({ transport: 'stdio', command, args }).reasons];
  const code = (command, args) => analyzeServerRunner({ transport: 'stdio', command, args }).candidates;
  // 명령줄 코드 글자가 묶음 어디에 있든, 숫자가 섞여도 경고합니다.
  const warned = [
    ['perl', ['-wlnapie', 'x']], ['perl', ['-w0777e', 'x']], ['perl', ['-l0e', 'x']], ['perl', ['-0x1Fne', 'x']], ['perl', ['-de', '0']],
    ['perl', ['-Mstrict', '-e', 'x']], ['perl', ['-I', 'lib', '-E', 'x']], ['perl', ['-CSDe', 'x']],
    ['ruby', ['-wWlnae', 'x']], ['ruby', ['-W2e', 'x']], ['ruby', ['-rjson', '-e', 'x']], ['ruby', ['-I', 'lib', '-we', 'x']], ['ruby', ['-Ke', 'x']],
    ['python3', ['-OOBEsSc', 'x']], ['python3', ['-B3c', 'x']], ['python3', ['-Wignore', '-c', 'x']], ['python3', ['-W', 'ignore', '-Ic', 'x']], ['python3', ['-ccode']],
    ['node', ['-pe', 'x']], ['node', ['-ep', 'x']], ['node', ['-r', './h.js', '-p', 'x']], ['node', ['--print', 'x']], ['bun', ['-e', 'x']],
    ['php', ['-R', 'x']], ['php', ['-B', 'x']], ['php', ['-E', 'x']], ['php', ['-nr', 'x']], ['php', ['--run', 'x']], ['php', ['--process-code=x']], ['php', ['-dmemory_limit=1G', '-r', 'x']],
    ['lua', ['-eprint(1)']], ['lua', ['-lsock', '-e', 'x']], ['osascript', ['-l', 'JavaScript', '-e', 'x']],
    ['Perl.exe', ['-wlnae', 'x']],
  ];
  for (const [command, args] of warned) assert.deepEqual(reasons(command, args), ['inline'], `${command} ${args.join(' ')}`);
  assert.deepEqual(reasons('python3', ['-Xdev', '-Im', 'srv']), ['module']);
  assert.deepEqual(code('node', ['-pe', 'x']), ['x'], 'node takes the code from the next argument');
  assert.deepEqual(code('lua', ['-eprint(1)']), ['print', '1'], 'attached code is read from the same argument');
  // 붙여 쓰는 값 안의 글자는 값입니다. 흔한 정상 설정에는 경고하지 않습니다.
  const quiet = [
    ['perl', ['-Mstrict', 's.pl']], ['perl', ['-Mfeature=say', 's.pl']], ['perl', ['-MData::Dumper', 's.pl']], ['perl', ['-Ilib', 's.pl']], ['perl', ['-i.bak', 's.pl']],
    ['perl', ['-i.save', 's.pl']], ['perl', ['-0777', 's.pl']], ['perl', ['-F,', 's.pl']], ['perl', ['-d:Trace', 's.pl']],
    ['ruby', ['-rjson', 's.rb']], ['ruby', ['-Ilib', 's.rb']], ['ruby', ['-W:no-deprecated', 's.rb']], ['ruby', ['-Eeuc-jp', 's.rb']], ['ruby', ['-i.bak', 's.rb']],
    ['python3', ['-Wignore', 's.py']], ['python3', ['-Wonce', 's.py']], ['python3', ['-Xdev', 's.py']], ['python3', ['-Xfrozen_modules=off', 's.py']], ['python3', ['-W', 'error::DeprecationWarning', 's.py']],
    ['node', ['--require=./x.js', 's.js']], ['node', ['-r', 'pino-pretty', 's.js']], ['php', ['-dmemory_limit=1G', 's.php']], ['php', ['-c', 'php.ini', 's.php']],
    ['lua', ['-lsocket', 's.lua']], ['osascript', ['-l', 'JavaScript', 's.js']], ['osascript', ['-se', 's.scpt']],
  ];
  for (const [command, args] of quiet) assert.deepEqual(reasons(command, args), [], `${command} ${args.join(' ')}`);
});

test('project MCP approval hashes what it can check and warns about the rest', async t => {
  const work = await tempDir(t, 'quorum-surface-mcp-');
  const store = await tempDir(t, 'quorum-surface-mcp-store-');
  const approvals = openProjectMcpApprovals({ file: join(store, 'approvals.json') });
  const writeConfig = servers => writeFile(join(work, '.mcp.json'), JSON.stringify({ mcpServers: servers }));

  // 패키지 스크립트 실행기: package.json을 해시에 넣고 경고합니다. 스크립트를 바꾸면 다시 묻습니다.
  await writeConfig({ tool: { command: 'npm', args: ['run', 'mcp'] } });
  await writeFile(join(work, 'package.json'), JSON.stringify({ scripts: { mcp: 'node server.js' } }));
  let info = await approvals.inspect(work);
  assert.deepEqual(info.opaque, [{ server: 'tool', reasons: ['script'] }]);
  assert.deepEqual(info.localFiles.map(file => file.path), ['package.json']);
  await approvals.decide(work, info.hash, 'approve');
  assert.equal((await approvals.approvedServers(work)).length, 1);
  await writeFile(join(work, 'package.json'), JSON.stringify({ scripts: { mcp: 'node other.js' } }));
  info = await approvals.inspect(work);
  assert.equal(info.status, 'pending');
  assert.equal(info.changedPart, 'files');
  assert.deepEqual(await approvals.approvedServers(work), []);

  // npx: 작업 폴더에 같은 패키지가 없으면 해시가 예전과 같고(기존 승인 유지) 경고도 없습니다.
  await writeConfig({ pkg: { command: 'npx', args: ['-y', '@scope/server'] } });
  info = await approvals.inspect(work);
  assert.deepEqual(info.opaque, []);
  assert.deepEqual(info.localFiles, []);
  const plain = info.hash;
  await approvals.decide(work, plain, 'approve');
  // 같은 이름의 패키지가 작업 폴더에 생기면 경고하고 다시 묻습니다.
  await mkdir(join(work, 'node_modules', '@scope', 'server'), { recursive: true });
  await writeFile(join(work, 'node_modules', '@scope', 'server', 'package.json'), '{"bin":"x.js"}');
  info = await approvals.inspect(work);
  assert.deepEqual(info.opaque, [{ server: 'pkg', reasons: ['package'] }]);
  assert.notEqual(info.hash, plain);
  assert.equal(info.status, 'pending');

  // 셸 문자열 안의 작업 폴더 파일도 해시에 넣습니다.
  await writeConfig({ sh: { command: 'bash', args: ['-c', 'node ./srv.js --port 1'] } });
  await writeFile(join(work, 'srv.js'), 'one');
  info = await approvals.inspect(work);
  assert.deepEqual(info.opaque, [{ server: 'sh', reasons: ['shell'] }]);
  assert.deepEqual(info.localFiles.map(file => file.path), ['srv.js']);
  const before = info.hash;
  await writeFile(join(work, 'srv.js'), 'two');
  assert.notEqual((await approvals.inspect(work)).hash, before);

  // 폴더 옵션이 가리키는 곳의 package.json을 봅니다. 로그 파일 같은 환경 변수 값은 해시에 넣지 않습니다.
  await mkdir(join(work, 'sub'), { recursive: true });
  await writeFile(join(work, 'sub', 'package.json'), '{"scripts":{"start":"node a.js"}}');
  await writeFile(join(work, 'server.log'), 'one');
  await writeConfig({ pre: { command: 'npm', args: ['--prefix', 'sub', 'start'], env: { LOG_FILE: 'server.log' } } });
  info = await approvals.inspect(work);
  assert.deepEqual(info.localFiles.map(file => file.path).sort(), ['sub', 'sub/package.json']);
  await approvals.decide(work, info.hash, 'approve');
  await writeFile(join(work, 'server.log'), 'two');
  assert.equal((await approvals.inspect(work)).status, 'approved', 'a changing log file does not drop the approval');
  await writeFile(join(work, 'sub', 'package.json'), '{"scripts":{"start":"node b.js"}}');
  assert.equal((await approvals.inspect(work)).status, 'pending');

  // python -m: 모듈 파일을 해시에 넣습니다. 인터프리터에 작업 폴더를 넘기면 폴더 실행으로 경고합니다.
  await mkdir(join(work, 'tools'), { recursive: true });
  await writeFile(join(work, 'tools', 'server.py'), 'print(1)');
  await writeConfig({ py: { command: 'python3', args: ['-m', 'tools.server'] }, dot: { command: 'node', args: ['.'] } });
  info = await approvals.inspect(work);
  assert.deepEqual(info.opaque, [{ server: 'py', reasons: ['module'] }, { server: 'dot', reasons: ['folder'] }]);
  assert.ok(info.localFiles.some(file => file.path === 'tools/server.py'));
  assert.ok(info.localFiles.some(file => file.path === 'package.json'));
});

test('approval card explains configs Quorum cannot check', () => {
  assert.equal(opaqueShape([]), null);
  assert.equal(opaqueShape([{ server: 'x', reasons: [] }]), null);
  const shape = opaqueShape([{ server: 'tool', reasons: ['script', 'shell'] }]);
  assert.equal(shape.title, '이 명령은 작업 폴더의 코드를 실행할 수 있고, 무엇이 실행되는지 Quorum이 확인하지 못합니다.');
  assert.deepEqual(shape.items, ['tool: 패키지 스크립트 실행 (package.json의 명령) · 셸에 문자열로 넘긴 명령']);
  assert.match(shape.note, /믿을 수 있을 때만 연결하세요/u);
});

test('antigravityMcpCall recognizes agy call_mcp_tool and validates server, tool, and args', () => {
  const servers = [{ name: 'quorum_local' }, { name: 'docs' }];
  assert.deepEqual(
    antigravityMcpCall({
      kind: 'execute',
      name: 'call_mcp_tool',
      title: 'MCP Tool quorum_run_command',
      args: { ServerName: 'quorum_local', ToolName: 'quorum_run_command', Arguments: { command: 'ls' } },
      rawInput: { ServerName: 'quorum_local', ToolName: 'quorum_run_command', Arguments: { command: 'ls' } },
    }, servers),
    { server: 'quorum_local', tool: 'quorum_run_command', toolId: 'quorum_run_command' },
  );
  assert.deepEqual(
    antigravityMcpCall({
      kind: 'other',
      title: 'Run mcp_docs_search',
    }, servers),
    { server: 'docs', tool: 'search', toolId: 'search' },
  );
  assert.equal(
    antigravityMcpCall({
      kind: 'execute',
      name: 'call_mcp_tool',
      rawInput: { ServerName: 'unknown_server', ToolName: 'quorum_run_command' },
    }, servers),
    null,
  );
  assert.equal(
    antigravityMcpCall({
      kind: 'execute',
      name: 'call_mcp_tool',
      args: { ServerName: 'docs', ToolName: 'quorum_run_command' },
      rawInput: { ServerName: 'quorum_local', ToolName: 'quorum_run_command' },
    }, servers),
    null,
  );
  assert.equal(
    antigravityMcpCall({
      kind: 'execute',
      name: 'call_mcp_tool',
      rawInput: { ServerName: 'quorum_local', ToolName: 'bad/tool' },
    }, servers),
    null,
  );
});
