import assert from 'node:assert/strict';
import { readFileSync, renameSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';
import { nativeServer, workspace } from './rust-native-fixture.mjs';

const defaults = {
  projectName: '', theme: 'system', sidebarCollapsed: false,
  inspectorCollapsed: true, projectCollapsed: false,
};
const roomsPath = id => 'rooms/' + encodeURIComponent(id) + '/';

test('native studio serves the shared Quorum shell, sidebar and complete local module graph', async t => {
  const {origin, headers} = await nativeServer(t, workspace(t));
  const shared = file => readFileSync(new URL('../public/' + file, import.meta.url), 'utf8');
  const get = async (path, mime) => {
    const response = await fetch(origin + path);
    assert.equal(response.status, 200, path);
    assert.match(response.headers.get('content-type'), mime, path);
    assert.match(response.headers.get('content-security-policy'), /script-src 'self'/);
    const text = await response.text();
    assert.ok(!text.includes(headers['x-quorum-auth']), path);
    return text;
  };
  assert.equal(await get('/', /^text\/html/), shared('index.html'));
  const css = await get('/styles.css', /^text\/css/);
  assert.ok(css.startsWith(shared('styles.css')));
  const modules = new Map();
  const pending = new Set(['/app.js']);
  for (const path of pending) {
    const text = await get(path, /^text\/javascript/);
    modules.set(path, text);
    for (const [, specifier] of text.matchAll(/^import\s+[^;]+?\s+from\s+['"]([^'"]+)['"]/gm)) {
      assert.match(specifier, /^\.\/[\w-]+\.js$/, path);
      pending.add('/' + specifier.slice(2));
    }
  }
  for (const name of ['sidebar-ui.js', 'needs-you-ui.js', 'uistacks-ui.js', 'search-ui.js',
    'layout-rules.js', 'markdown-text.js']) {
    assert.equal(modules.get('/' + name), shared(name), name);
  }
  for (const name of ['app.js', 'navigation.js', 'composer.js', 'workspace.js', 'conversation.js', 'inspector.js']) {
    const source = modules.get('/' + name);
    assert.ok(source, name + ' must be reachable from the app entry point');
    assert.doesNotMatch(source, /\binnerHTML\b|\.style\./, name);
  }
  assert.equal((await fetch(origin + '/server.js')).status, 403);
  assert.equal((await fetch(origin + '/server.js', {headers})).status, 404);
});

test('native project display preferences merge independently and survive a new host and port', async t => {
  const dir = workspace(t);
  const app = await nativeServer(t, dir);
  const initial = await app.api('state');
  assert.deepEqual(initial.preferences, defaults);
  const patch = {theme:'dark', sidebarCollapsed:true, projectName:'프로젝트 🧭'};
  assert.deepEqual(await app.api('preferences', patch), {...defaults, ...patch});
  const extra = {inspectorCollapsed:false, projectCollapsed:true};
  const saved = {...patch, ...extra};
  assert.deepEqual(await app.api('preferences', extra), saved);
  await app.close();
  const reopened = await nativeServer(t, dir);
  const view = await reopened.api('state');
  assert.deepEqual(view.preferences, saved);
  assert.equal(view.project, initial.project);
  assert.equal(view.edits, false);
  assert.deepEqual(await reopened.api('preferences', defaults), defaults);
});

test('native preferences require authentication and reject invalid or capability-changing patches atomically', async t => {
  const {api, origin} = await nativeServer(t, workspace(t));
  await api('preferences', {theme:'light', projectName:'기존 표시 이름'});
  const before = await api('state');
  const result = await fetch(origin + '/api/preferences', {
    method:'POST', headers:{'content-type':'application/json'}, body:JSON.stringify({theme:'dark'}),
  });
  assert.equal(result.status, 403);
  for (const patch of [
    {}, [], {theme:'automatic'}, {sidebarCollapsed:1}, {inspectorCollapsed:'yes'},
    {projectCollapsed:null}, {projectName:'가'.repeat(49)}, {projectName:'두\n줄'},
    {theme:'dark', edits:true}, {theme:'dark', project:'/other'}, {projectName:'변경 시도', coordinator:'codex'},
  ]) {
    assert.equal((await api('preferences', patch, 400)).error, 'INVALID_INPUT');
  }
  assert.deepEqual(await api('state'), before);
});

test('room coordinator and title changes are per session, atomic and retained after restart', async t => {
  const dir = workspace(t);
  const app = await nativeServer(t, dir);
  const {api} = app;
  const one = await api('rooms', {name:'첫 세션', coordinator:'claude'});
  const two = await api('rooms', {name:'둘째 세션'});
  const settings = roomsPath(one.id) + 'settings';
  const initial = await api('rooms');
  assert.deepEqual(initial.map(r => r.coordinator), ['auto','claude']);
  assert.ok(initial.every(r => Number.isFinite(Date.parse(r.createdAt))));
  await api(settings, {coordinator:'anti'});
  assert.equal((await api('rooms'))[1].name, '첫 세션');
  await api(settings, {name:'첫 세션 변경'});
  const before = await api('state');
  assert.equal(before.rooms[1].coordinator, 'anti');
  await api('rooms', {name:'만들 수 없음', coordinator:'unknown'}, 400);
  await api(settings, {name:'반영 금지', coordinator:'unknown'}, 400);
  await api(settings, {name:'  ', coordinator:'codex'}, 400);
  await api(settings, {coordinator:null}, 400);
  await api(settings, {}, 400);
  await api(settings, {name:'반영 금지', write:true, workspace:'/different'}, 400);
  assert.deepEqual(await api('state'), before);
  await app.close();
  const reopened = await nativeServer(t, dir);
  assert.deepEqual((await reopened.api('rooms')).map(({id, name, coordinator}) => [id,name,coordinator]), [
    [two.id, '둘째 세션', 'auto'], [one.id, '첫 세션 변경', 'anti'],
  ]);
  await reopened.api(settings, {name:'초기화', coordinator:'auto'});
  assert.equal((await reopened.api('rooms'))[1].coordinator, 'auto');
});

// Only intercept the CLI login probe. Execution still goes through the
// regular temporary provider fixture, including its protocol and HOME guard.
function installProbes(dir) {
  for (const [command, args, response] of [
    ['codex','login status','Logged in using fixture'],
    ['claude','auth status --json','{"loggedIn":true}'],
    ['agy','models','test-v1\tTest Model'],
  ]) {
    const path = join(dir, command);
    renameSync(path, path + '.mjs');
    const script = [
      '#!' + process.execPath,
      "import {existsSync} from 'node:fs';",
      "import {dirname, join} from 'node:path';",
      'const [file, ...args] = process.argv.slice(1);',
      'if (dirname(file) !== process.env.HOME) process.exit(2);',
      'if (args.join(" ") === ' + JSON.stringify(args) + ') {',
      '  const offline = existsSync(join(process.env.HOME, "' + command + '.offline"));',
      '  console.log(offline ? ' + JSON.stringify(command === 'claude' ? '{"loggedIn":false}' : 'Not logged in') +
        ' : ' + JSON.stringify(response) + ');',
      '} else await import("./' + command + '.mjs");',
    ].join('\n');
    writeFileSync(path, script, {mode:0o700});
  }
}

test('automatic messages prefer the saved lead, honor an explicit target and skip a signed-out lead', async t => {
  const dir = workspace(t);
  installProbes(dir);
  const {api, until} = await nativeServer(t, dir);
  const {id} = await api('rooms', {name:'선택한 진행자', coordinator:'claude'});
  const path = roomsPath(id);
  async function ask(expected, agents) {
    const {runId} = await api(path + 'message', {text:'짧은 인사', auto:true, agents});
    const room = await until(r => r.run?.id === runId && r.run.status !== 'running');
    assert.equal(room.run.status, 'done', room.run.error);
    assert.deepEqual(room.run.steps.map(step => step.agent), [expected]);
    assert.equal(room.messages.at(-1).author, expected);
    assert.equal(room.messages.at(-1).text, '안녕 🧭');
    return room;
  }
  assert.deepEqual((await ask('claude')).run.pool, ['claude','codex','anti']);
  assert.deepEqual((await ask('codex', ['codex'])).run.pool, ['codex']);
  await api(path + 'settings', {coordinator:'anti'});
  assert.deepEqual((await ask('anti')).run.pool, ['anti','codex','claude']);
  writeFileSync(join(dir, 'agy.offline'), '');
  const fallback = await ask('codex');
  assert.equal(fallback.coordinator, 'anti');
  assert.deepEqual(fallback.run.pool, ['codex','claude']);
  const log = readFileSync(join(dir, 'project', 'calls.jsonl'), 'utf8').trim().split('\n').map(line => JSON.parse(line));
  assert.deepEqual(log.filter(entry => entry.provider).map(entry => entry.provider), ['claude','codex','anti','codex']);
});

test('code pane is limited to authenticated reads of tracked ordinary project text', async t => {
  const {execFileSync} = await import('node:child_process');
  const {linkSync, mkdirSync, symlinkSync, unlinkSync} = await import('node:fs');
  const dir=workspace(t), cwd=join(dir,'project');
  const git=execFileSync('/bin/sh',['-c','command -v git'],{encoding:'utf8'}).trim();
  symlinkSync(git,join(dir,'git'));
  const run=(...args)=>execFileSync(git,args,{cwd,env:{PATH:process.env.PATH,HOME:dir,GIT_CONFIG_NOSYSTEM:'1'}});
  run('init','-q','-b','main');
  const put=(file,contents='not for display')=>writeFileSync(join(cwd,file),contents);
  mkdirSync(join(cwd,'src'));
  put('src/main [1].rs','original');
  for(const file of ['.env','test.key','token.json','service-account.json','hard','swap'])put(file);
  put('large','a'.repeat(512*1024+1));
  put('binary',Buffer.from([65,0,66]));
  symlinkSync('../fake-home',join(cwd,'sym'));
  run('add','.');
  linkSync(join(cwd,'hard'),join(dir,'hard'));
  unlinkSync(join(cwd,'swap'));
  symlinkSync('../hard',join(cwd,'swap'));
  put('untracked');
  put('src/main [1].rs','현재 내용');
  const {api,origin}=await nativeServer(t,dir);
  assert.equal((await fetch(origin+'/api/git/files')).status,403);
  assert.equal((await fetch(origin+'/api/git/file',{method:'POST'})).status,403);
  assert.equal((await api('git/branch')).branch,'main');
  const {paths,truncated}=await api('git/files');
  assert.equal(truncated,false);
  assert.ok(paths.includes('src/main [1].rs'));
  for (const path of ['.env','test.key','service-account.json','token.json','sym'])assert.ok(!paths.includes(path));
  assert.equal((await api('git/file',{path:'src/main [1].rs'})).text,'현재 내용');
  for (const path of ['../hard','/etc/passwd','src/../hard','.git/config','.env','untracked',
    'token.json','service-account.json','test.key','sym','swap','hard','large','binary','src/*',':(glob)**','src','']){
    assert.equal((await api('git/file',{path},400)).error,'SOURCE_UNAVAILABLE',path);
  }
  renameSync(join(cwd,'src'),join(dir,'original'));
  symlinkSync(join(dir,'original'),join(cwd,'src'));
  assert.equal((await api('git/file',{path:'src/main [1].rs'},400)).error,'SOURCE_UNAVAILABLE');
});
