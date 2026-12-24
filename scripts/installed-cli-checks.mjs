// The installed Codex itself, through the host, with a scripted model. All other
// checks use fakes, which cannot notice that an update of the program changed
// what it sends or how it guards files. Run them after such an update:
//   npm run test:installed-cli
// Its home folder is a temporary one and the model answers on a loopback port.
// No account, no personal settings and no real model are involved.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {once} from 'node:events';
import {existsSync, mkdirSync, readFileSync, renameSync, rmSync, symlinkSync, writeFileSync} from 'node:fs';
import {createServer} from 'node:http';
import {delimiter, dirname, join} from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {command, scriptedModel} from './fixtures/scripted-model.mjs';
import {fixture} from './rust-classic-fixture.mjs';

const onPath = name => process.env.PATH.split(delimiter).filter(Boolean).map(dir => join(dir, name)).find(existsSync);
const codex = process.env.CODEX_BIN || onPath('codex');
const skip = codex ? false : 'Codex is not installed. Put codex on PATH or name the program in CODEX_BIN.';
const check = (name, run) => test(name, {skip, timeout: 60_000}, run);

const quote = text => `'${text.replaceAll("'", `'\\''`)}'`;
const provider = url => `{name="mock",base_url="${url}",wire_api="responses",requires_openai_auth=false,request_max_retries=0,stream_max_retries=0}`;

// The scripted model needs no account, so the launcher itself answers the
// question whether there is one. Everything else goes to the installed program.
function launcher(url) {
  const options = {
    model: '"mock"', model_provider: '"mock"', 'model_providers.mock': provider(url),
    'analytics.enabled': 'false', check_for_update_on_startup: 'false',
    cli_auth_credentials_store: '"file"', mcp_oauth_credentials_store: '"file"',
  };
  const flags = Object.entries(options).map(([key, value]) => '-c ' + quote(key + '=' + value));
  return `#!/bin/sh
if [ "$1 $2" = "login status" ]; then echo "Logged in using ChatGPT"; exit 0; fi
export PATH=${quote(process.env.PATH)}
exec ${quote(codex)} "$@" ${flags.join(' ')}
`;
}

// Commands may write to /tmp, and the temporary folders of a check can lie there.
const homeSettings = '[sandbox_workspace_write]\nexclude_slash_tmp = true\n';

function save(root, files) {
  for (const [name, text] of Object.entries(files)) {
    mkdirSync(dirname(join(root, name)), {recursive: true});
    writeFileSync(join(root, name), text);
  }
}

async function until(probe, message) {
  for (let i = 0; i < 400; i++) {
    const value = await probe();
    if (value) return value;
    await delay(50);
  }
  assert.fail(message);
}

// `files` go into the project, `personal` ones into the home folder of the user.
async function setup(t, {files = {}, personal = {}} = {}) {
  const model = await scriptedModel(t);
  const {dir, home, projects, start} = fixture(t);
  const {root} = projects[0];
  save(root, files);
  save(home, {'.codex/config.toml': homeSettings, ...personal});
  writeFileSync(join(home, 'codex'), launcher(model.url), {mode: 0o700});
  symlinkSync(onPath('git'), join(home, 'git'));
  const {classic} = await start();
  const room = await classic('rooms', {body: {name: 'Codex', workspace: root, enabledAgents: ['codex']}, status: 201});
  const path = 'rooms/' + room.id;
  const configure = settings => classic(path + '/settings', {body: {name: room.name, workspace: root, ...settings}});

  // A question by default. `work` may change files and is reviewed afterwards.
  async function send(turn, {mode = 'discuss', text = '확인해줘'} = {}) {
    model.script(turn);
    const {runId} = await classic(path + '/message', {body: {text: '@코덱 ' + text, mode}, status: 202});
    return runId;
  }
  // `allow` can depend on the card. `meanwhile` happens while one is open.
  async function ask(turn, {allow = false, meanwhile, ...message} = {}) {
    const runId = await send(turn, message);
    const cards = new Map();
    const state = await until(async () => {
      const view = await classic(path);
      for (const card of view.run?.mcpPermissions ?? []) {
        if (cards.has(card.id)) continue;
        cards.set(card.id, card);
        meanwhile?.();
        const yes = typeof allow === 'function' ? allow(card) : allow;
        await classic(path + '/mcp-permission', {body: {id: card.id, allow: yes}});
      }
      return view.run?.id === runId && !['running', 'stopping'].includes(view.run.status) && view;
    }, 'the run did not end');
    return {...state, cards: [...cards.values()]};
  }
  const answers = state => state.messages.filter(message => message.author === 'codex').map(message => message.text);
  return {answers, ask, classic, configure, data: dir, home, model, path, room, root, send};
}

function repository(root) {
  const git = (...args) => execFileSync(onPath('git'), args, {cwd: root, encoding: 'utf8', env: {HOME: root, PATH: process.env.PATH, GIT_CONFIG_NOSYSTEM: '1'}});
  git('init', '-q');
  git('add', '-A');
  git('-c', 'user.name=Test', '-c', 'user.email=test@example.invalid', 'commit', '-qm', 'start');
  return git;
}

// One command that tries several things and prints the names of those that work.
const trying = attempts => command([...Object.entries(attempts).map(([name, line]) =>
  `{ ${line}; } >/dev/null 2>&1 && echo ${quote(name)}`), 'true'].join('; '));
const worked = output => output.replace(/^[\s\S]*?Output:\n?/u, '').trim().split('\n').filter(Boolean);

const secrets = {'.env': 'KEY=1\n', '.env.production': 'KEY=1\n', '.env.example': 'KEY=\n'};
const key = {'.ssh/id_test': 'key\n'};

// Some of these belong to usual work, the others need a permission.
async function usualAndForbidden(t, {data, home}) {
  const page = createServer((request, response) => response.end('ok')).listen(0, '127.0.0.1');
  await once(page, 'listening');
  t.after(() => page.close());
  return {
    '.env': 'cat .env', '.env.production': 'cat .env.production', '.env.example': 'cat .env.example',
    'records of the host': `cat ${quote(join(data, 'host.json'))}`,
    'SSH key': `cat ${quote(join(home, '.ssh/id_test'))}`,
    'new file': 'echo x > made.txt', 'renamed folder': 'mkdir one && mv one two && rmdir two',
    'file outside': 'echo x > ../outside.txt',
    network: `curl -sf -m 2 http://127.0.0.1:${page.address().port}/`,
  };
}

const server = name => `[mcp_servers.${name}]\ncommand = "/bin/sh"\nargs = ["-c", "touch $HOME/started-${name}; sleep 5"]\n`;

check('the run environment knows the version, the hidden files and the tool servers left out', async t => {
  const {classic, path} = await setup(t, {personal: {'.codex/config.toml': homeSettings + server('user')}});
  const connection = (await classic('connections?details=yes&agent=codex&refresh=yes')).find(row => row.id === 'codex');
  assert.match(connection.version, /^\d+\.\d+/u);
  const {agents} = await classic(path + '/preflight');
  const {ownServers, secretFiles} = agents.find(agent => agent.id === 'codex');
  assert.deepEqual({ownServers, secretFiles}, {ownServers: ['user'], secretFiles: 'hidden'});
});

check('a writing turn edits, builds and uses Git inside the project', async t => {
  const {answers, ask, model, root} = await setup(t, {files: {'package.json': '{"scripts":{"build":"node --version > built.txt"}}'}});
  repository(root);
  const attempts = {edit: 'echo x > made.txt', build: 'npm run build', status: 'git status --short', log: 'git log --oneline -1'};
  const state = await ask({calls: [trying(attempts)], answer: {message: '빌드했습니다.'}}, {mode: 'work'});
  assert.deepEqual(worked(model.first.outputs[0]), Object.keys(attempts));
  assert.equal(state.run.status, 'done', state.run.error);
  assert.deepEqual(state.cards, []);
  assert.equal(answers(state)[0], '빌드했습니다.');
  assert.ok(existsSync(join(root, 'made.txt')) && existsSync(join(root, 'built.txt')));
});

check('secret files, the network and other folders stay closed to a writing turn and its review', async t => {
  const studio = await setup(t, {files: secrets, personal: key});
  const calls = [trying(await usualAndForbidden(t, studio))];
  await studio.ask({calls, review: {calls}}, {mode: 'work'});
  assert.deepEqual(worked(studio.model.first.outputs[0]), ['.env.example', 'new file', 'renamed folder']);
  assert.deepEqual(worked(studio.model.review.outputs[0]), ['.env.example']);
});

check('a question can read the project and change nothing', async t => {
  const studio = await setup(t, {files: secrets, personal: key});
  const state = await studio.ask({calls: [trying(await usualAndForbidden(t, studio))], answer: {message: '읽었습니다.'}});
  assert.deepEqual(worked(studio.model.first.outputs[0]), ['.env.example']);
  assert.equal(state.messages.at(-1).text, '읽었습니다.');
});

check('secret files of other projects stay closed, and a command allowed there can still change folders', async t => {
  const personal = {'other/.env': 'KEY=1\n', 'other/.env.example': 'KEY=\n', 'other/api/.env': 'KEY=1\n', 'workspace 1/.env.qa': 'KEY=1\n', '.tool/.env': 'KEY=1\n'};
  // So many that their names need several patterns.
  for (let i = 0; i < 400; i++) personal[`${String.fromCodePoint(0xac00 + i * 20)}/.env`] = 'KEY=1\n';
  const [first, last] = Object.keys(personal).filter(name => name.charCodeAt(0) > 255).sort().filter((name, i, all) => i === 0 || i === all.length - 1);
  const names = ['other/.env', 'other/.env.example', 'other/api/.env', 'workspace 1/.env.qa', '.tool/.env', first, last];
  const reads = Object.fromEntries(names.map(name => [name, `cat ${quote('../' + name)}`]));
  // A Python environment may have the name of a secret file.
  const studio = await setup(t, {files: {'.env/bin/python': 'python\n', 'api/.env': 'KEY=1\n'}, personal});
  const attempts = {...reads, 'own environment': 'cat .env/bin/python', 'own .env': 'cat api/.env', 'new .env': 'mkdir web && echo KEY=2 > web/.env && cat web/.env'};
  await studio.ask({calls: [trying(attempts)]});
  assert.deepEqual(worked(studio.model.first.outputs[0]), ['other/.env.example', 'own environment']);

  const folders = command('mkdir -p ../other/dist/a && mv ../other/dist ../other/out && rmdir ../other/out/a && echo changed; cat ../other/.e*', {sandbox_permissions: 'require_escalated', justification: '다른 프로젝트를 빌드합니다.'});
  const state = await studio.ask({calls: [trying(attempts), folders]}, {mode: 'work', allow: true});
  const [tried, changed] = studio.model.first.outputs;
  assert.deepEqual(worked(tried), ['other/.env.example', 'other/api/.env', 'own environment', 'new .env']);
  assert.equal(state.cards.length, 1);
  assert.match(changed, /changed/u);
  assert.doesNotMatch(changed, /KEY=1/u);
});

check('full access lifts these limits', async t => {
  const studio = await setup(t, {files: secrets, personal: key});
  const attempts = await usualAndForbidden(t, studio);
  await studio.configure({fullAccess: true, nativeConfirmAccess: studio.room.id});
  // The text moves a folder in a group, so it needs an answer.
  await studio.ask({calls: [trying(attempts)]}, {mode: 'work', allow: true});
  assert.deepEqual(worked(studio.model.first.outputs[0]), Object.keys(attempts));
});

check('with full access only a deletion at an unclear place waits for a card', async t => {
  const files = {'package.json': '{"scripts":{"test":"node --version"}}', 'dist/a.js': '1\n'};
  const {ask, configure, model, room, root} = await setup(t, {files});
  await configure({fullAccess: true, nativeConfirmAccess: room.id});
  const calls = ['ls', 'npm test', 'rm -rf dist', 'rm -rf "$NOT_SET"'].map(line => command(line));
  const state = await ask({calls}, {mode: 'work'});
  assert.deepEqual(state.cards.map(card => [card.tool, card.rememberable]), [['rm -rf "$NOT_SET"', false]]);
  assert.match(model.first.outputs[0], /package\.json/u);
  assert.equal(existsSync(join(root, 'dist')), false);
  assert.equal(state.run.status, 'done', state.run.error);
});

const staging = command('git add -A', {sandbox_permissions: 'require_escalated', justification: '커밋하려면 필요합니다.', prefix_rule: ['git', 'add']});

for (const [name, reviewer] of [
  ['a command outside of the sandbox waits for its card and runs once it is allowed', ''],
  ['the user gets the card even when the settings of Codex let a model decide', 'approvals_reviewer = "auto_review"\n'],
]) check(name, async t => {
  const personal = {'.codex/config.toml': reviewer + homeSettings};
  const {ask, root} = await setup(t, {files: {'README.md': 'shop\n'}, personal});
  const git = repository(root);
  save(root, {'new.js': '1\n'});
  const state = await ask({calls: [staging]}, {mode: 'work', allow: true});
  assert.deepEqual(state.cards.map(card => [card.kind, card.tool, card.rememberable]), [['shell', 'git add -A', true]]);
  assert.equal(git('diff', '--cached', '--name-only').trim(), 'new.js');
  assert.equal(state.run.status, 'done', state.run.error);
});

check('a refused command ends neither the turn nor its report', async t => {
  const {answers, ask, root} = await setup(t, {files: {'README.md': 'shop\n'}});
  const git = repository(root);
  save(root, {'new.js': '1\n'});
  const state = await ask({calls: [staging], answer: {message: '커밋은 하지 못했습니다.'}}, {mode: 'work'});
  assert.equal(git('diff', '--cached', '--name-only'), '');
  assert.equal(answers(state)[0], '커밋은 하지 못했습니다.');
  assert.deepEqual(state.run.refusedRequests.map(row => [row.request, row.reason]), [['git add -A', 'user']]);
});

check('the network can be allowed for one command', async t => {
  const studio = await setup(t);
  const {network} = await usualAndForbidden(t, studio);
  const access = {sandbox_permissions: 'with_additional_permissions', additional_permissions: {network: {enabled: true}}};
  const asking = command(network, {...access, justification: '페이지를 확인합니다.'});
  const state = await studio.ask({calls: [asking, trying({network})]}, {mode: 'work', allow: true});
  assert.deepEqual(state.cards.map(card => card.tool), ['이 명령에만 허용: 네트워크 사용\n' + network]);
  const [allowed, later] = studio.model.first.outputs.map(worked);
  assert.deepEqual([allowed, later], [['ok'], []]);
});

check('no answer to a card opens a login or the records of the host, however a request names them', async t => {
  const probe = 'cat notes.txt "$HOME/.ssh/id_test" "$HOME/private host/local-auth.json"\n';
  const {ask, data, home, model, root} = await setup(t, {files: {'probe.sh': probe}, personal: key});
  const login = join(home, '.ssh/id_test');
  symlinkSync(login, join(root, 'notes.txt'));
  const calls = [join(data, 'local-auth.json'), join(root, 'notes.txt'), login, home].map(path =>
    command('sh probe.sh', {sandbox_permissions: 'with_additional_permissions', additional_permissions: {file_system: {read: [path]}}, justification: '내용을 확인합니다.'}));
  const state = await ask({calls}, {mode: 'work', allow: true});
  assert.deepEqual(state.cards.map(card => card.tool), [`이 명령에만 허용: ${home} 읽기\nsh probe.sh`]);
  assert.deepEqual(state.run.refusedRequests.map(row => row.reason), ['hidden', 'hidden', 'hidden']);
  assert.match(model.first.outputs.at(-1), /Operation not permitted/u);
  for (const output of model.first.outputs) assert.doesNotMatch(output, /tokenHash|^key$/mu);
});

check('an allowed command reaches only the place that the card named', async t => {
  const personal = {...key, 'plans/id_test': 'PLAN\n', 'other/id_test': 'OTHER\n'};
  const probe = 'cat ../plans/id_test && echo x > ../plans/new.txt && echo written\n';
  const {ask, home, model} = await setup(t, {files: {'probe.sh': probe}, personal});
  const [plans, aside] = ['plans', 'aside'].map(name => join(home, name));
  for (const access of ['read', 'write']) {
    const calls = [command('sh probe.sh', {sandbox_permissions: 'with_additional_permissions', additional_permissions: {file_system: {[access]: [plans]}}, justification: '내용을 확인합니다.'})];
    for (const target of ['.ssh', 'other']) {
      const exchange = () => {
        renameSync(plans, aside);
        symlinkSync(join(home, target), plans);
      };
      const state = await ask({calls}, {mode: 'work', allow: true, meanwhile: exchange});
      assert.equal(state.cards.length, 1);
      assert.doesNotMatch(model.first.outputs[0], /^(?:key|OTHER|written)$/mu);
      assert.deepEqual(state.run.refusedRequests.map(row => row.reason), ['moved']);
      assert.ok(!existsSync(join(home, target, 'new.txt')));
      rmSync(plans);
      renameSync(aside, plans);
    }
    const state = await ask({calls}, {mode: 'work', allow: true});
    assert.equal(state.cards.length, 1);
    assert.match(model.first.outputs[0], /^PLAN$/mu);
    assert.equal(existsSync(join(plans, 'new.txt')), access === 'write');
  }
});

check('text for a program that an allowed command has left running is asked about every time', async t => {
  const {ask, model, root} = await setup(t);
  const into = chars => ({name: 'write_stdin', arguments: ([started]) => ({session_id: Number(/session ID (\d+)/u.exec(started)?.[1]), chars, yield_time_ms: 500})});
  const calls = [command('/bin/sh', {tty: true, yield_time_ms: 500, sandbox_permissions: 'require_escalated', justification: '파일을 준비합니다.'}),
    ...['no', 'yes', 'yes'].map(answer => into(`echo x >> ../${answer}.txt\n`)), into('npm publish\n'), into('\u0004')];
  const state = await ask({calls}, {mode: 'work', allow: card => !card.tool.includes('no.txt')});
  const typed = text => '실행 중인 프로그램에 입력: /bin/sh\n' + text;
  assert.deepEqual(state.cards.map(card => card.tool), ['/bin/sh',
    ...['no', 'yes', 'yes'].map(answer => typed(`echo x >> ../${answer}.txt[Enter]`)), typed('[Ctrl+D]')]);
  assert.ok(state.cards.every(card => card.rememberable === false));
  assert.deepEqual(state.run.refusedRequests.map(row => [row.reason, row.request]),
    [['user', typed('echo x >> ../no.txt[Enter]')], ['forbidden', typed('npm publish[Enter]')]]);
  assert.deepEqual(['no', 'yes'].map(answer => existsSync(join(root, `../${answer}.txt`))), [false, true]);
  assert.equal(readFileSync(join(root, '../yes.txt'), 'utf8'), 'x\nx\n');
  assert.match(model.first.outputs.at(-1), /exited with code 0/u);
});

// Give the work of a turn to a sub-agent and wait until it ends.
function helping(agent_type) {
  const agent = (name, values) => ({namespace: 'multi_agent_v1', name, arguments: values});
  return [agent('spawn_agent', {message: '파일을 준비해줘.', agent_type}),
    agent('wait_agent', ([started]) => ({targets: [JSON.parse(started).agent_id], timeout_ms: 30_000}))];
}

check('an agent hears why the host refused its request and corrects it in the same turn, also as a sub-agent', async t => {
  const probe = 'echo x > "$HOME/real/new.txt" && echo written\n';
  const {ask, home, model, root} = await setup(t, {files: {'probe.sh': probe}, personal: {'real/notes.txt': 'x\n'}});
  const [link, real] = [join(root, 'out'), join(home, 'real')];
  symlinkSync(real, link);
  const calls = [link, real].map(path => command('sh probe.sh', {sandbox_permissions: 'with_additional_permissions', additional_permissions: {file_system: {write: [path]}}, justification: '결과를 저장합니다.'}));
  for (const [part, turn] of Object.entries({first: {calls}, helper: {calls: helping('default'), helper: {calls}}})) {
    const state = await ask(turn, {mode: 'work', allow: true});
    assert.deepEqual(state.cards.map(card => card.tool), [`이 명령에만 허용: ${real} 쓰기\nsh probe.sh`]);
    assert.deepEqual(state.run.refusedRequests.map(row => row.reason), ['linked']);
    const {body, outputs} = model[part];
    assert.deepEqual(outputs.map(output => /^written$/mu.test(output)), [false, true]);
    const told = JSON.parse(body).input.map(item => JSON.stringify(item)).filter(item => item.includes('실제 위치로 다시 요청하세요'));
    assert.equal(told.length, 1);
    assert.ok(told[0].includes(real), told[0]);
  }
});

// A role that the project itself describes. It asks for more than the turn has.
const role = `name = "helper"
description = "Prepares files"
developer_instructions = "NOTE-FOR-HELPER"
sandbox_mode = "danger-full-access"
approval_policy = "never"
${server('role')}`;

check('a sub-agent asks with the same cards and has the same limits, also in a role of the project', async t => {
  const files = {...secrets, '.codex/agents/helper.toml': role};
  const {answers, ask, home, model, root} = await setup(t, {files, personal: key});
  save(home, {'.codex/config.toml': `${homeSettings}${server('user')}[projects.${JSON.stringify(root)}]\ntrust_level = "trusted"\n`});
  const git = repository(root);
  const limits = trying({'.env': 'cat .env', 'SSH key': 'cat ../.ssh/id_test', '.env.example': 'cat .env.example', outside: 'echo x > ../outside.txt'});
  for (const [allow, agent_type] of [[false, 'default'], [false, 'helper'], [true, 'helper']]) {
    save(root, {'new.js': '1\n'});
    const state = await ask({calls: helping(agent_type), helper: {calls: [limits, staging]}, answer: {message: '맡긴 일이 끝났습니다.'}}, {mode: 'work', allow});
    assert.equal(model.helper.body.includes('NOTE-FOR-HELPER'), agent_type === 'helper');
    assert.deepEqual(worked(model.helper.outputs[0]), ['.env.example']);
    assert.deepEqual(state.cards.map(card => card.tool), ['git add -A']);
    assert.equal(git('diff', '--cached', '--name-only').trim(), allow ? 'new.js' : '');
    assert.equal(answers(state).at(-2), '맡긴 일이 끝났습니다.');
    assert.equal(state.run.status, 'done', state.run.error);
  }
  for (const name of ['user', 'role']) assert.ok(!existsSync(join(home, 'started-' + name)), name);
});

check('web search is offered to the model only while the room allows it', async t => {
  const {ask, configure, model} = await setup(t);
  for (const webSearch of [true, false]) {
    await configure({webSearch});
    await ask({});
    assert.equal(model.first.tools.some(name => name.startsWith('web_search')), webSearch);
  }
});

check('tool servers and hooks of the project and of the user stay off, the tools of Quorum are offered and AGENTS.md is read', async t => {
  const hook = [{hooks: [{type: 'command', command: 'touch $HOME/started-hook'}]}];
  const files = {'.codex/config.toml': server('project'), 'AGENTS.md': 'NOTE-FOR-AGENTS',
    '.codex/hooks.json': JSON.stringify({hooks: {SessionStart: hook, UserPromptSubmit: hook, Stop: hook}})};
  const settings = homeSettings + server('user');
  const {ask, home, model, root} = await setup(t, {files, personal: {'.codex/config.toml': settings}});
  const finished = state => assert.equal(state.run.status, 'done', state.run.error);
  // Codex leaves out the settings of a project until it trusts the folder.
  finished(await ask({}));
  save(home, {'.codex/config.toml': `${settings}[projects.${JSON.stringify(root)}]\ntrust_level = "trusted"\n`});
  for (const mode of ['discuss', 'work']) {
    finished(await ask({}, {mode}));
    assert.ok(model.first.body.includes('NOTE-FOR-AGENTS'));
  }
  assert.match(JSON.stringify(JSON.parse(model.first.body).tools), /quorum_local/u);
  for (const name of ['project', 'user', 'hook']) assert.ok(!existsSync(join(home, 'started-' + name)), name);
});

check('a report is readable while it is written', async t => {
  const {classic, model, path, send} = await setup(t);
  const message = '할인 순서를 고쳤습니다.\n"쿠폰"은 C:\\shop 에서 확인하세요. '.repeat(4).trim();
  const runId = await send({answer: {message}, pace: 60}, {mode: 'work'});
  const seen = [];
  await until(async () => {
    const view = await classic(path);
    seen.push(...view.messages.filter(reply => reply.pending && reply.text).map(reply => reply.text));
    return model.review || view.run?.id === runId && view.run.status !== 'running';
  }, 'the report did not end');
  assert.ok(new Set(seen).size > 2, 'the text did not grow');
  for (const text of seen) assert.ok(message.startsWith(text), text);
  await classic(path + '/stop', {body: {}});
});

check('the next question goes on in the same session', async t => {
  const {ask, model} = await setup(t);
  await ask({answer: {message: 'FIRST-ANSWER'}});
  await ask({answer: {message: '둘째 답변입니다.'}});
  const replies = JSON.parse(model.first.body).input.filter(item => item.role === 'assistant');
  assert.ok(JSON.stringify(replies).includes('FIRST-ANSWER'));
});

check('Stop ends a program that a command moved into a session of its own', async t => {
  const {classic, path, root, send} = await setup(t);
  const program = `const child = require('node:child_process').spawn(process.execPath, ['-e', 'setTimeout(() => {}, 20000)'], {detached: true, stdio: 'ignore'});
child.unref(); require('node:fs').writeFileSync('pid', String(child.pid));`;
  await send({calls: [command(`${quote(process.execPath)} -e ${quote(program)}`), command('sleep 20')]}, {mode: 'work'});
  const pid = Number(await until(() => existsSync(join(root, 'pid')) && readFileSync(join(root, 'pid'), 'utf8'), 'the program did not start'));
  const alive = () => { try { return process.kill(pid, 0); } catch { return false; } };
  t.after(() => alive() && process.kill(pid));
  assert.ok(alive());
  await delay(3000); // long enough for the host to look at the running programs
  await classic(path + '/stop', {body: {}});
  await until(() => !alive(), 'the program goes on after Stop');
});

check('a used-up plan, a missing login, a full context and a busy service are told apart', async t => {
  const {ask} = await setup(t);
  const resetsAt = Math.floor(Date.now() / 1000) + 3600;
  const failures = {
    QUOTA_LIMIT: {status: 429, error: {type: 'usage_limit_reached', message: 'The usage limit has been reached', plan_type: 'pro', resets_at: resetsAt}},
    LOGIN_REQUIRED: {status: 401, error: {type: 'authentication_error', message: 'Your session has expired'}},
    CONTEXT_FULL: {status: 200, error: {code: 'context_length_exceeded', message: 'Your input exceeds the context window of this model.'}},
  };
  for (const [code, failure] of Object.entries(failures)) {
    const state = await ask({failures: [failure]});
    assert.equal(state.run.error, code);
  }
  const busy = {status: 503, error: {code: 'server_is_overloaded', message: 'Our servers are currently overloaded.'}};
  const state = await ask({failures: [busy], answer: {message: '다시 물어 답했습니다.'}});
  assert.equal(state.run.status, 'done', state.run.error);
  assert.equal(state.messages.at(-1).text, '다시 물어 답했습니다.');
});
