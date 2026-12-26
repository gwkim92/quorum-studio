// A renamed, unplugged or unreadable project folder is an everyday event. It
// must never keep the app from starting or cost a conversation.
import assert from 'node:assert/strict';
import {execFileSync, spawnSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {
  chmodSync, cpSync, existsSync, mkdirSync, readFileSync, readdirSync, renameSync, rmSync,
  symlinkSync, writeFileSync,
} from 'node:fs';
import {dirname, join} from 'node:path';
import test from 'node:test';
import {rustBinary} from './rust-binary.mjs';
import {fixture} from './rust-classic-fixture.mjs';
import {studio} from './rust-classic-sessions-fixture.mjs';

const mac = process.platform === 'darwin';
const hash = text => createHash('sha256').update(text).digest('hex');
const json = path => JSON.parse(readFileSync(path, 'utf8'));
const store = (f, root) => join(f.dir, 'projects', hash(root), 'native-rooms.json');
const names = list => list.map(room => room.name).sort();
const combined = f => names(json(join(f.dir, 'rooms.json')).rooms);
const seal = ({checksum, ...data}) => JSON.stringify({...data, checksum: hash(JSON.stringify(data))});
const edit = (path, change) => {
  const data = json(path);
  change(data);
  writeFileSync(path, seal(data), {mode: 0o600});
};
const until = async (label, probe) => {
  for (let i = 0; i < 100; i++) {
    const value = await probe();
    if (value) return value;
    await new Promise(done => setTimeout(done, 50));
  }
  assert.fail('no result: ' + label);
};

// One conversation in each of the two projects, then the app is closed.
async function used(t) {
  const f = fixture(t);
  const [healthy, other] = f.projects.map(project => project.root);
  const host = await f.start();
  const create = (name, workspace) => host.classic('rooms', {body: {name, workspace}, status: 201});
  const near = await create('near', healthy);
  const far = await create('far', other);
  await host.close();
  return {...f, healthy, other, near, far, moved: join(dirname(other), 'renamed project')};
}
const listed = async (host, root) => (await host.classic('projects/list')).projects
  .find(project => project.path === root);

test('a renamed project folder never stops the app and keeps its conversations', async t => {
  const f = await used(t);
  renameSync(f.other, f.moved);
  const host = await f.start();
  const rooms = await host.classic('rooms');
  assert.deepEqual(names(rooms), ['far', 'near']);
  assert.equal(rooms.find(room => room.id === f.far.id).projectStatus, 'missing');
  assert.equal(rooms.find(room => room.id === f.near.id).projectStatus, undefined);
  assert.equal((await host.classic('rooms/' + f.far.id)).name, 'far');

  const row = await listed(host, f.other);
  assert.equal(row.status, 'missing');
  assert.equal(row.reason, 'moved');
  assert.equal(row.rooms, 1);
  assert.deepEqual(row.actions, ['relocate', 'remove']);
  if (mac) assert.equal(row.movedTo, f.moved);
  assert.equal((await listed(host, f.healthy)).status, 'ready');

  // Later saves keep the conversations of the missing project everywhere.
  await host.classic('rooms', {body: {name: 'later', workspace: f.healthy}, status: 201});
  assert.deepEqual(combined(f), ['far', 'later', 'near']);
  assert.deepEqual(names(json(store(f, f.other)).rooms), ['far']);
  assert.equal(existsSync(f.other), false);

  // A message says what is wrong instead of blaming the agent program.
  await host.classic('rooms/' + f.far.id + '/message', {body: {text: '안녕'}, status: 202});
  const failed = await until('failed run', async () => {
    const {run} = await host.classic('rooms/' + f.far.id);
    return run?.status === 'error' && run;
  });
  assert.match(JSON.stringify(failed), /프로젝트 폴더를 찾을 수 없습니다/u);

  renameSync(f.moved, f.other);
  const back = await host.classic('rooms');
  assert.equal(back.find(room => room.id === f.far.id).projectStatus, undefined);
  assert.equal((await listed(host, f.other)).status, 'ready');
});

test('a project that can be used comes first, also for requests that name none', async t => {
  const f = await used(t);
  renameSync(f.healthy, f.moved);
  const host = await f.start();
  const {projects} = await host.classic('projects/list');
  assert.deepEqual(projects.map(row => [row.path, row.status]), [[f.other, 'ready'], [f.healthy, 'missing']]);
  assert.deepEqual(names((await host.request('state')).rooms), ['far']);
});

test('a folder that disappears while the app runs is named in the failed run', async t => {
  const f = await used(t);
  const host = await f.start();
  renameSync(f.healthy, f.moved);
  await host.classic('rooms/' + f.near.id + '/message', {body: {text: '안녕'}, status: 202});
  await until('missing folder', async () => {
    const {run} = await host.classic('rooms/' + f.near.id);
    return run?.status === 'error' && /프로젝트 폴더를 찾을 수 없습니다/u.test(JSON.stringify(run));
  });
  const rooms = await host.classic('rooms');
  assert.equal(rooms.find(room => room.id === f.near.id).projectStatus, 'missing');
});

test('opening a session tells whether its folder is there, before anybody writes', async t => {
  const f = await used(t);
  const host = await f.start();
  const status = async () => (await host.classic('rooms')).find(room => room.id === f.near.id).projectStatus;
  renameSync(f.healthy, f.moved);
  assert.equal(await status(), undefined, 'nobody has looked yet');
  const refused = await host.classic('rooms/' + f.near.id + '/git-info', {status: 409});
  assert.equal(refused.code, 'PROJECT_FOLDER');
  assert.equal(await status(), 'missing');
});

test('a folder that moves away under a working agent is named, and its work can still be undone', async t => {
  const s = await studio(t);
  const id = await s.room('화면 정리');
  s.job('alpha',{'shared.txt':'agent\n'});
  s.hold('alpha');
  const asked = await s.ask(id,'alpha');
  await s.ready('alpha');
  const moved = join(dirname(s.root),'renamed while working');
  renameSync(s.root,moved);
  s.release('alpha');
  const {run, messages} = await s.settled(id,asked);
  assert.deepEqual([run.outcome.state,run.outcome.code],['unverified','PROJECT_FOLDER']);
  assert.match(messages.at(-1).text,/프로젝트 폴더를 찾을 수 없습니다/u);
  assert.ok(messages.every(message => !/CLI|저장소가 아닌/u.test(message.text)));
  assert.ok(!existsSync(s.root));
  assert.equal(readFileSync(join(moved,'shared.txt'),'utf8'),'agent\n');

  if (!mac) return;
  const {id:project} = (await s.api('projects/list')).projects.find(row => row.path === s.root);
  await s.api('projects/relocate',{body:{id:project,workspace:moved}});
  const {files} = await s.api('rooms/' + id + '/rollback?runId=' + run.id);
  assert.deepEqual(files.map(file => [file.path,file.touched]),[['shared.txt',true]]);
  await s.api('rooms/' + id + '/rollback',{body:{runId:run.id}});
  assert.equal(readFileSync(join(moved,'shared.txt'),'utf8'),'one\ntwo\nthree\nfour\nfive\n');
});

// Spotlight as the app asks for it: a program that answers with these folders
// and keeps what it was asked.
function spotlight(home, folders) {
  writeFileSync(join(home, 'found'), folders.map(folder => folder + '\0').join(''));
  writeFileSync(join(home, 'mdfind'), `#!/bin/sh\nprintf '%s\\n' "$@" >> '${home}/asked'\n/bin/cat '${home}/found'\n`, {mode: 0o700});
  return () => (existsSync(join(home, 'asked')) ? readFileSync(join(home, 'asked'), 'utf8').trim().split('\n') : []);
}
const gitIn = (home, cwd, ...args) => execFileSync('/usr/bin/git', [
  '-c', 'user.name=Fixture', '-c', 'user.email=local@example.invalid', ...args,
], {cwd, env: {HOME: home, PATH: '/usr/bin:/bin', GIT_CONFIG_NOSYSTEM: '1'}, encoding: 'utf8', timeout: 5000}).trim();
const repository = (home, path) => {
  mkdirSync(path, {recursive: true});
  gitIn(home, path, 'init', '-q', '--initial-branch=main');
  writeFileSync(join(path, 'about.txt'), path);
  gitIn(home, path, 'add', '.');
  gitIn(home, path, 'commit', '-qm', 'base');
  return path;
};
const offered = async (host, id) => (await host.classic('projects/offers', {body: {id}})).folders;

test('the project of a removed worktree is offered the folder of its repository', async t => {
  const f = fixture(t), root = f.projects[1].root;
  symlinkSync('/usr/bin/git', join(f.home, 'git'));
  const asked = spotlight(f.home, []);
  const main = repository(f.home, join(f.home, 'code', 'main folder'));
  rmSync(root, {recursive: true});
  gitIn(f.home, main, 'worktree', 'add', '-q', '-b', 'side', root);
  let host = await f.start();
  const {id: room} = await host.classic('rooms', {body: {name: 'far', workspace: root}, status: 201});
  assert.equal(json(store(f, root)).nativeRepository, undefined, 'nobody looked at the repository yet');
  assert.equal((await host.classic('rooms/' + room + '/git-info')).isGit, true);
  assert.deepEqual(json(store(f, root)).nativeRepository, {project: root, common: join(main, '.git')});
  const {id} = await listed(host, root);
  assert.deepEqual(await offered(host, id), [], 'the folder is in its place');
  await host.close();

  gitIn(f.home, main, 'worktree', 'remove', root);
  host = await f.start();
  const [mine] = await host.classic('rooms');
  assert.deepEqual([mine.projectStatus, mine.projectProblem.reason], ['missing', 'moved']);
  assert.match(mine.projectProblem.text, /^프로젝트 폴더를 찾을 수 없습니다/u);
  const row = await listed(host, root);
  assert.deepEqual([row.reason, row.movedTo], ['moved', undefined]);
  assert.deepEqual(asked(), [], 'only the request for offers searches');
  const [folder, ...more] = await offered(host, id);
  assert.deepEqual([folder.path, folder.shown, folder.same, folder.branch, more], [main, '~/code/main folder', true, 'main', []]);
  assert.ok(Math.abs(Date.now() - Date.parse(folder.at)) < 60000);
  assert.deepEqual(asked(), ['-0', 'kMDItemFSName == "workspace 1" && kMDItemContentTypeTree == "public.folder"']);
  // It is another folder than the one that was allowed.
  const refused = await host.classic('projects/relocate', {body: {id, workspace: folder.path}, status: 403});
  assert.equal(refused.code, 'PROJECT_CONSENT');
  assert.equal((await listed(host, root)).status, 'missing');

  // A search that never ends holds nothing up for good and does not stay.
  writeFileSync(join(f.home, 'mdfind'), `#!/bin/sh\necho $$ > '${f.home}/search'\nexec /bin/sleep 60\n`, {mode: 0o700});
  assert.deepEqual((await offered(host, id)).map(({path}) => path), [main]);
  assert.throws(() => process.kill(Number(readFileSync(join(f.home, 'search'), 'utf8')), 0), {code: 'ESRCH'});
  await host.close();

  // What is remembered of another folder says nothing about this one.
  spotlight(f.home, []);
  edit(store(f, root), data => { data.nativeRepository.project = f.projects[0].root; });
  host = await f.start();
  assert.deepEqual(await offered(host, id), []);
});

test('a folder is only called the same project if it knows a commit of the sessions', async t => {
  const s = await studio(t);
  const id = await s.room('화면 정리');
  s.job('alpha', {'shared.txt': 'agent\n'});
  await s.settled(id, await s.ask(id, 'alpha'));
  const place = name => join(s.home, name, 'workspace 0');
  const clone = place('elsewhere');
  mkdirSync(dirname(clone));
  gitIn(s.home, s.home, 'clone', '-q', s.root, clone);
  const other = repository(s.home, place('unrelated'));
  // None of these can become the folder of the project.
  const link = place('link');
  mkdirSync(dirname(link));
  symlinkSync(other, link);
  const passed = ['.Trash', 'app/node_modules', 'private host/projects'].map(name => repository(s.home, place(name)));
  const plain = place('plain');
  mkdirSync(plain, {recursive: true});
  spotlight(s.home, [
    link, ...passed, other, plain, s.projects[1].root, join(s.home, 'gone', 'workspace 0'), join(s.home, 'elsewhere'), clone, clone,
  ]);
  const {id: project} = (await s.api('projects/list')).projects.find(row => row.path === s.root);
  rmSync(s.root, {recursive: true});
  const view = async () => (await offered({classic: s.api}, project)).map(folder => [folder.path, folder.same, folder.branch]);
  assert.deepEqual(await view(), [[clone, true, 'main'], [other, false, 'main'], [plain, false, null]]);
  // A repository that does not answer has nothing but its name.
  s.before('log', 'exit 128');
  assert.deepEqual((await view()).map(([path, same]) => [path, same]).sort(), [[clone, false], [plain, false], [other, false]]);
});

test('a folder that the system found again needs no search', {skip: !mac && 'folders are followed on macOS only'}, async t => {
  const f = await used(t);
  const asked = spotlight(f.home, [f.healthy]);
  renameSync(f.other, f.moved);
  const host = await f.start();
  const row = await listed(host, f.other);
  assert.equal(row.movedTo, f.moved);
  assert.deepEqual(await offered(host, row.id), []);
  assert.deepEqual(asked(), []);
});

test('a renamed folder takes its conversations and permissions to the new place', async t => {
  const f = await used(t);
  const old = store(f, f.healthy);
  edit(old, data => {
    data.rooms[0].nativeClassicAccess = {workspace: f.healthy, roomId: f.near.id, note: f.healthy};
    data.rooms[0].savedTrees = [{path: join(dirname(old), 'worktrees/one'), base: 'a'}];
    data.rooms[0].messages.push({id: 'mentions', author: 'user', text: 'see ' + f.healthy});
  });
  renameSync(f.healthy, f.moved);
  const host = await f.start();
  const {id} = await listed(host, f.healthy);
  await host.classic('projects/relocate', {body: {id, workspace: join(f.home, 'nowhere')}, status: 409});
  // A copy is another folder, so its owner has to be asked on this computer.
  const copy = join(f.home, 'copy');
  cpSync(f.moved, copy, {recursive: true});
  const refused = await host.classic('projects/relocate', {body: {id, workspace: copy}, status: 403});
  assert.equal(refused.code, 'PROJECT_CONSENT');
  assert.equal(existsSync(old), true);

  const {projects} = await host.classic('projects/relocate', {body: {id, workspace: f.moved}});
  const row = projects.find(project => project.path === f.moved);
  assert.equal(row.status, 'ready');
  assert.equal(row.edits, true);
  assert.equal(projects.some(project => project.path === f.healthy), false);
  const check = running => {
    const data = json(store(f, f.moved));
    const room = data.rooms.find(room => room.id === f.near.id);
    assert.equal(data.nativeProject, f.moved);
    assert.equal(room.workspace, f.moved);
    assert.deepEqual(room.nativeClassicAccess, {workspace: f.moved, roomId: f.near.id, note: f.healthy});
    assert.equal(room.savedTrees[0].path, join(dirname(store(f, f.moved)), 'worktrees/one'));
    assert.equal(room.messages.at(-1).text, 'see ' + f.healthy);
    assert.equal(existsSync(old), false);
    assert.deepEqual(json(f.config).projects[0], {root: f.moved, edits: true});
    assert.deepEqual(combined(f), running);
  };
  check(['far', 'near']);
  await host.classic('rooms', {body: {name: 'new', workspace: f.moved}, status: 201});
  await host.close();
  const again = await f.start();
  assert.deepEqual(names(await again.classic('rooms')), ['far', 'near', 'new']);
  check(['far', 'near', 'new']);
});

test('choosing a renamed folder again brings its project back instead of a second one', {
  skip: !mac && 'folders are chosen on macOS only',
}, async t => {
  const f = await used(t);
  const copy = join(f.home, 'copy');
  cpSync(f.healthy, copy, {recursive: true});
  const host = await f.start();
  const choose = (workspace, status) => host.classic('projects/choose', {
    body: {action: 'register', workspace}, status,
  });
  renameSync(f.healthy, f.moved);
  // A copy is another folder and needs the consent of the owner.
  assert.equal((await choose(copy, 403)).code, 'PROJECT_CONSENT');
  // A second path to a folder that is still in its place moves nothing.
  const twin = '/System/Volumes/Data' + f.other;
  if (existsSync(twin)) assert.equal((await choose(twin, 403)).code, 'PROJECT_CONSENT');
  assert.equal((await choose(f.moved, 200)).workspace, f.moved);
  const {projects} = await host.classic('projects/list');
  assert.deepEqual(projects.map(project => [project.path, project.status, project.edits]).sort(), [
    [f.moved, 'ready', true], [f.other, 'ready', false],
  ].sort());
  const room = await host.classic('rooms/' + f.near.id);
  assert.deepEqual([room.name, room.workspace], ['near', f.moved]);
  assert.deepEqual(names(await host.classic('rooms')), ['far', 'near']);
  assert.deepEqual(json(f.config).projects[0], {root: f.moved, edits: true});
});

test('an interrupted relocation is finished at the next start', async t => {
  for (const carried of [false, true]) {
    const f = await used(t);
    renameSync(f.other, f.moved);
    const config = json(f.config);
    config.projects[1] = {root: f.moved, edits: false, from: f.other};
    writeFileSync(f.config, JSON.stringify(config), {mode: 0o600});
    if (carried) renameSync(dirname(store(f, f.other)), dirname(store(f, f.moved)));
    const host = await f.start();
    assert.deepEqual(names(await host.classic('rooms')), ['far', 'near']);
    assert.equal((await listed(host, f.moved)).status, 'ready');
    assert.equal(json(store(f, f.moved)).nativeProject, f.moved);
    assert.deepEqual(json(f.config).projects[1], {root: f.moved, edits: false});
  }
});

test('a removed project keeps its files and brings its conversations back', async t => {
  const f = await used(t);
  rmSync(f.other, {recursive: true});
  const host = await f.start();
  const {id} = await listed(host, f.other);
  const refused = await host.classic('projects/remove', {body: {id}, status: 409});
  assert.equal(refused.code, 'CONFIRM_REQUIRED');
  await host.classic('projects/remove', {body: {id, confirmed: true}});
  assert.deepEqual(names(await host.classic('rooms')), ['near']);
  assert.deepEqual(json(f.config).projects.map(project => project.root), [f.healthy]);
  assert.deepEqual(names(json(store(f, f.other)).rooms), ['far']);
  const last = await listed(host, f.healthy);
  assert.deepEqual(last.actions, []);
  const only = await host.classic('projects/remove', {body: {id: last.id, confirmed: true}, status: 409});
  assert.equal(only.code, 'PROJECT_LAST');
  await host.classic('rooms', {body: {name: 'later', workspace: f.healthy}, status: 201});
  await host.close();
  assert.deepEqual(combined(f), ['later', 'near']);

  mkdirSync(f.other);
  const config = json(f.config);
  config.projects.push({root: f.other, edits: false});
  writeFileSync(f.config, JSON.stringify(config), {mode: 0o600});
  assert.deepEqual(names(await (await f.start()).classic('rooms')), ['far', 'later', 'near']);
});

test('unreadable records stay untouched and can be opened again without a restart', async t => {
  const f = await used(t);
  const file = store(f, f.other);
  const original = readFileSync(file, 'utf8');
  const newer = seal({...JSON.parse(original), version: 9});
  writeFileSync(file, newer);
  const host = await f.start();
  assert.deepEqual(names(await host.classic('rooms')), ['near']);
  const row = await listed(host, f.other);
  assert.equal(row.reason, 'version');
  assert.equal(row.rooms, 1);
  assert.deepEqual(row.actions, ['reopen', 'remove']);
  await host.classic('rooms', {body: {name: 'later', workspace: f.healthy}, status: 201});
  assert.deepEqual(combined(f), ['far', 'later', 'near']);
  assert.equal(readFileSync(file, 'utf8'), newer);
  await host.classic('projects/reopen', {body: {id: row.id}});
  assert.equal((await listed(host, f.other)).status, 'missing');
  writeFileSync(file, original);
  await host.classic('projects/reopen', {body: {id: row.id}});
  assert.deepEqual(names(await host.classic('rooms')), ['far', 'later', 'near']);
  assert.equal((await listed(host, f.other)).status, 'ready');
});

test('the app starts even when none of its projects can be used', async t => {
  const f = await used(t);
  const config = json(f.config);
  for (const {root} of f.projects) rmSync(dirname(store(f, root)), {recursive: true});
  rmSync(join(f.dir, 'rooms.json'));
  for (const file of readdirSync(f.dir)) if (file.startsWith('quorum.sqlite')) rmSync(join(f.dir, file));
  const host = await f.start();
  assert.deepEqual(await host.classic('rooms'), []);
  const {projects} = await host.classic('projects/list');
  assert.deepEqual(projects.map(project => project.status).sort(), ['missing', 'missing', 'ready']);
  assert.deepEqual(projects.map(project => project.general === true).sort(), [false, false, true]);
  assert.deepEqual(json(f.config).projects.slice(0, 2), config.projects);
  for (const {root} of f.projects) assert.equal(existsSync(store(f, root)), false);
});

// Conversations without a project have their own records. Nobody registered
// another project here.
test('the app starts with its list even when only unreadable general records exist', async t => {
  const harm = {
    version: file => writeFileSync(file, seal({...json(file), version: 9})),
    store: file => rmSync(dirname(file), {recursive: true}),
  };
  for (const [reason, damage] of Object.entries(harm)) {
    const f = fixture(t);
    const general = join(f.home, 'general'), file = store(f, general);
    mkdirSync(general, {mode: 0o700});
    renameSync(dirname(store(f, f.projects[0].root)), dirname(file));
    edit(file, data => { data.nativeProject = general; });
    writeFileSync(f.config, JSON.stringify({port: 0, projects: [{root: general, edits: false}]}));
    const first = await f.start();
    await first.classic('rooms', {body: {name: 'talk', workspace: ''}, status: 201});
    await first.close();
    const original = readFileSync(file, 'utf8');
    damage(file);
    const left = existsSync(file) && readFileSync(file, 'utf8');

    const host = await f.start();
    assert.deepEqual(await host.classic('rooms'), []);
    const {projects: [row, ...others]} = await host.classic('projects/list');
    assert.deepEqual(others, []);
    assert.deepEqual([row.status, row.reason, row.rooms, row.actions], ['missing', reason, 1, ['reopen']]);
    // The folder is one that nobody chose, so the list does not go by its name.
    assert.deepEqual([row.name, row.general], ['일반 세션', true]);
    // A new conversation is refused with the reason, not with a lost one.
    const refused = await host.classic('rooms', {body: {name: 'new', workspace: ''}, status: 409});
    assert.equal(refused.code, 'PROJECT_CLOSED');
    assert.equal(refused.error, row.text);
    const kept = await host.classic('projects/remove', {body: {id: row.id, confirmed: true}, status: 409});
    assert.equal(kept.code, 'PROJECT_GENERAL');
    assert.equal(existsSync(file) && readFileSync(file, 'utf8'), left);
    assert.deepEqual(json(f.config).projects, [{root: general, edits: false}]);
    const beside = spawnSync(rustBinary('quorum-native'), ['projects', f.dir], {
      encoding: 'utf8', timeout: 5000, env: {HOME: f.home, PATH: f.home},
    });
    assert.match(beside.stderr, /앱이 실행 중입니다/u);

    if (left) writeFileSync(file, original);
    const {projects} = await host.classic('projects/reopen', {body: {id: row.id}});
    assert.deepEqual(projects.map(project => [project.status, project.name]), [['ready', '일반 세션']]);
    await host.classic('rooms', {body: {name: 'later', workspace: ''}, status: 201});
    assert.deepEqual(names(await host.classic('rooms')), ['later', 'talk']);
    assert.deepEqual(combined(f), ['later', 'talk']);
    await host.close();
  }
});

test('a folder without permission and a link in its place are told apart', async t => {
  if (process.getuid() === 0) return t.skip('root ignores permissions');
  const f = await used(t);
  chmodSync(f.other, 0);
  t.after(() => existsSync(f.other) && chmodSync(f.other, 0o700));
  const host = await f.start();
  assert.equal((await listed(host, f.other)).reason, 'permission');
  chmodSync(f.other, 0o700);
  assert.equal((await listed(host, f.other)).status, 'ready');
  renameSync(f.other, f.moved);
  symlinkSync(f.moved, f.other);
  assert.equal((await listed(host, f.other)).reason, 'changed');
});

test('the terminal shows and repairs the list while the app is closed', async t => {
  const f = await used(t);
  const run = (...words) => spawnSync(rustBinary('quorum-native'), ['projects', f.dir, ...words], {
    encoding: 'utf8', timeout: 5000, env: {HOME: f.home, PATH: f.home},
  });
  renameSync(f.other, f.moved);
  const shown = run();
  assert.equal(shown.status, 0, shown.stderr);
  assert.match(shown.stdout, /정상\tworkspace 0\t대화 1개/u);
  assert.match(shown.stdout, /확인 필요\tworkspace 1\t대화 1개/u);
  if (mac) assert.ok(shown.stdout.includes('이동한 위치: ' + f.moved));
  const repaired = run('relocate', f.other, f.moved);
  assert.equal(repaired.status, 0, repaired.stderr);
  assert.doesNotMatch(repaired.stdout, /확인 필요/u);
  mkdirSync(join(f.home, 'unrelated'));
  const unrelated = run('relocate', f.moved, join(f.home, 'unrelated'));
  assert.equal(unrelated.status, 1);
  assert.match(unrelated.stderr, /터미널에서 직접 실행하세요/u);
  assert.deepEqual(json(f.config).projects[1], {root: f.moved, edits: false});

  const host = await f.start();
  assert.deepEqual(names(await host.classic('rooms')), ['far', 'near']);
  const refused = run();
  assert.equal(refused.status, 1);
  assert.match(refused.stderr, /앱이 실행 중입니다/u);
  await host.close();
  assert.equal(run('remove', f.moved).status, 0);
  assert.deepEqual(json(f.config).projects.map(project => project.root), [f.healthy]);
  assert.deepEqual(names(json(store(f, f.moved)).rooms), ['far']);
});
