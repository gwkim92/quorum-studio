import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { setTimeout as sleep } from 'node:timers/promises';
import { readBackup } from '../lib/store.js';

async function waitFor(action) {
  for (let attempt = 0; attempt < 120; attempt++) {
    const result = await action();
    if (result) return result;
    await sleep(35);
  }
  assert.fail('저장 확인 또는 서버 응답을 기다리는 중 시간 초과');
}

test('live data export and crash recovery keep the last streamed response and work session', async t => {
  const root = await mkdtemp(join(tmpdir(), 'hablyu-storage-http-'));
  const data = join(root, 'data');
  const project = join(root, 'project');
  const fake = join(root, 'fixture-claude');
  await Promise.all([mkdir(data), mkdir(project)]);
  await writeFile(fake, `#!/usr/bin/env node
const parent = process.ppid;
function send(value) { process.stdout.write(JSON.stringify(value) + '\\n'); }
send({type:'system',subtype:'init',session_id:'fixture-recover-session'});
send({type:'stream_event',event:{type:'content_block_delta',delta:{type:'text_delta',text:'부분 응답 표식'}}});
setInterval(() => { if (process.ppid !== parent) process.exit(0); }, 50);
`, { mode: 0o700 });

  const servers = [];
  t.after(async () => {
    for (const { child, closed } of servers) {
      if (child.exitCode === null && child.signalCode === null) child.kill('SIGTERM');
      await closed;
    }
    await rm(root, { recursive: true, force: true });
  });

  async function start() {
    const child = spawn(process.execPath, ['server.js'], {
      env: { ...process.env, PORT: '0', HABLYU_DATA_DIR: data, CLAUDE_BIN: fake },
    });
    const closed = once(child, 'close');
    servers.push({ child, closed });
    let output = '';
    child.stdout.on('data', buffer => { output += buffer.toString(); });
    const origin = await waitFor(() => output.match(/http:\/\/127\.0\.0\.1:\d+/u)?.[0]);
    return { origin, child, closed };
  }

  const server = await start();
  const post = (origin, path, body) => fetch(origin + path, {
    method: 'POST', headers: { origin, 'content-type': 'application/json' }, body: JSON.stringify(body),
  });
  const room = await post(server.origin, '/api/rooms', { name: '복구 확인', workspace: project }).then(response => response.json());
  const path = '/api/rooms/' + room.id;
  const turn = await post(server.origin, path + '/message', { text: '@클로 시험 작업', mode: 'work' });
  assert.equal(turn.status, 202);
  await waitFor(async () => {
    const state = JSON.parse(await readFile(join(data, 'rooms.json'), 'utf8'));
    const task = state.rooms.find(item => item.id === room.id)?.tasks[0];
    return task?.messages[0]?.partialText?.includes('부분 응답 표식');
  });
  server.child.kill('SIGKILL');
  await server.closed;

  const restarted = await start();
  const recovered = await fetch(restarted.origin + path).then(response => response.json());
  assert.equal(recovered.run.status, 'stopped');
  assert.equal(recovered.tasks[0].session, 'fixture-recover-session');
  assert.match(recovered.tasks[0].messages[0].text, /부분 응답 표식/);
  const backupStatus = await post(restarted.origin, '/api/storage/backup', {}).then(response => response.json());
  assert.equal(backupStatus.health, 'ok');
  const exportPath = join(root, 'export.json');
  const exported = await fetch(restarted.origin + '/api/storage/export');
  assert.match(exported.headers.get('content-disposition'), /attachment/);
  await writeFile(exportPath, await exported.text());
  assert.equal(readBackup(exportPath).data.rooms.find(item => item.id === room.id).tasks[0].session, 'fixture-recover-session');
  const restored = join(root, 'restored');
  const command = spawnSync(process.execPath, ['scripts/data.js', 'restore', exportPath, restored]);
  assert.equal(command.status, 0, command.stderr.toString());
  const copy = JSON.parse(await readFile(join(restored, 'rooms.json'), 'utf8'));
  assert.deepEqual(copy.rooms.find(item => item.id === room.id), recovered);
});
