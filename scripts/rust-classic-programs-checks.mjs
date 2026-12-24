// Programs that an agent starts and that outlive its command. The fake CLI
// starts two: one in a session of its own, one whose shell has already ended.
import assert from 'node:assert/strict';
import {existsSync, readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';

const program = 'setTimeout(() => {}, 20000)';
const cli = `#!${process.execPath}
import {spawn, spawnSync} from 'node:child_process';
import {readFileSync, writeFileSync} from 'node:fs';
if (process.argv.includes('--print')) {
  readFileSync(0);
  const plan = readFileSync('plan', 'utf8');
  const pids = [];
  if (plan === 'system') {
    const command = '/bin/sleep 20 >/dev/null 2>&1 & echo $!';
    const lost = spawnSync('/bin/bash', ['-c', command], {detached: true});
    pids.push(Number(lost.stdout));
  } else {
    const own = spawn(process.execPath, ['-e', ${JSON.stringify(program)}, 'dev-server'], {detached: true, stdio: 'ignore'});
    own.unref();
    pids.push(own.pid);
  }
  if (plan === 'hang') {
    const command = 'set -m; "$0" -e "$1" watcher >/dev/null 2>&1 & echo $!';
    const lost = spawnSync('/bin/bash', ['-c', command, process.execPath, ${JSON.stringify(program)}]);
    pids.push(Number(lost.stdout));
  }
  writeFileSync('programs', JSON.stringify(pids));
  if (plan !== 'answer') setInterval(() => {}, 1000);
  // A real turn goes on for a moment after its last command.
  else setTimeout(() => console.log(JSON.stringify({type: 'result', result: '서버를 켰습니다.'})), 300);
}`;

const alive = pid => {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
};

async function until(check, message) {
  for (let i = 0; i < 150; i++) {
    const value = await check();
    if (value) return value;
    await delay(40);
  }
  assert.fail(message);
}

async function setup(t, plan) {
  const {home, projects, start} = fixture(t);
  const root = projects[0].root;
  writeFileSync(join(home, 'claude'), cli, {mode: 0o700});
  writeFileSync(join(root, 'plan'), plan);
  const programs = join(root, 'programs');
  const pids = () => existsSync(programs) ? JSON.parse(readFileSync(programs, 'utf8')) : null;
  t.after(() => pids()?.filter(alive).forEach(pid => process.kill(pid, 'SIGKILL')));
  const {classic} = await start();
  const room = async name => 'rooms/' + (await classic('rooms', {body: {name, workspace: root}, status: 201})).id;
  const path = await room('개발 서버');
  const {runId} = await classic(path + '/message', {body: {text: '@클로 서버를 켜줘', mode: 'discuss'}, status: 202});
  const settled = status => until(async () => {
    const view = await classic(path);
    return view.run?.id === runId && view.run.status === status && view;
  }, 'the run did not end as ' + status);
  return {classic, path, room, pids, settled};
}

test('Stop also ends programs that an agent moved out of its process group', async t => {
  const {classic, path, pids, settled} = await setup(t, 'hang');
  const started = await until(pids, 'the agent did not start its programs');
  assert.deepEqual(started.map(alive), [true, true]);
  await classic(path + '/stop', {body: {}});
  await settled('stopped');
  await until(() => !started.some(alive), 'a program of the stopped turn is still running');
  assert.deepEqual(await classic(path + '/daemons'), {daemons: []});
});

const hidden = process.platform !== 'darwin' && 'Only macOS hides where its own programs come from.';
test('a program that might be somebody else\'s is not ended with the turn but listed', {skip: hidden}, async t => {
  const {classic, path, pids, settled} = await setup(t, 'system');
  const [pid] = await until(pids, 'the agent did not start its program');
  await classic(path + '/stop', {body: {}});
  await settled('stopped');
  assert.equal(alive(pid), true);
  const {daemons} = await classic(path + '/daemons');
  assert.deepEqual(daemons.map(row => [row.pid, row.command, row.status]), [[pid, '/bin/sleep 20', 'running']]);
  await classic(path + '/daemons/stop', {body: {id: daemons[0].id}});
  await until(() => !alive(pid), 'the listed program is still running');
});

test('a program of a finished turn goes on, is listed in its room and can be ended there', async t => {
  const {classic, path, room, pids, settled} = await setup(t, 'answer');
  const view = await settled('done');
  const [pid] = pids();
  assert.equal(alive(pid), true);
  const {daemons} = await classic(path + '/daemons');
  assert.deepEqual(daemons.map(row => [row.pid, row.name, row.status, row.agent]), [[pid, 'node', 'running', 'claude']]);
  assert.match(daemons[0].command, /dev-server$/u);
  const note = view.messages.at(-1).trace.find(row => row.kind === 'daemon');
  assert.equal(note.label, '프로그램이 계속 실행 중');
  assert.match(note.detail, /^node\. /u);

  const other = await room('다른 방');
  assert.deepEqual(await classic(other + '/daemons'), {daemons: []});
  await classic(other + '/daemons/stop', {body: {id: daemons[0].id}, status: 409});
  assert.equal(alive(pid), true);
  await classic(path + '/daemons/stop', {body: {id: daemons[0].id}});
  await until(() => !alive(pid), 'the listed program is still running');
  await until(async () => !(await classic(path + '/daemons')).daemons.length, 'the ended program is still listed');
});
