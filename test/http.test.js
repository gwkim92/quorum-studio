import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { execFileSync } from 'node:child_process';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';

test('server binds local and rejects foreign writes before creating rooms', async t => {
  const data = await mkdtemp(join(tmpdir(), 'hablyu-http-'));
  const child = spawn(process.execPath, ['server.js'], {
    env: { ...process.env, PORT: '0', HABLYU_DATA_DIR: data },
  });
  const exit = once(child, 'exit');
  t.after(async () => {
    child.kill('SIGTERM');
    await exit;
    await rm(data, { recursive: true, force: true });
  });
  const [output] = await once(child.stdout, 'data');
  const base = output.toString().match(/http:\/\/127\.0\.0\.1:\d+/u)[0];
  const create = (origin, body) => fetch(base + '/api/rooms', {
    method: 'POST', headers: { origin, 'content-type': 'application/json' }, body: JSON.stringify(body),
  });
  assert.equal((await create('https://outside.example', { name: '거부' })).status, 403);
  assert.equal((await create(base, { name: '경로 없음', workspace: 'relative' })).status, 400);
  const accepted = await create(base, { name: '로컬 채팅' });
  assert.equal(accepted.status, 201);
  const room = await accepted.json();
  const post = await fetch(base + '/api/rooms/' + room.id + '/message', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ text: '파일 수정', mode: 'work' }),
  });
  assert.equal(post.status, 400);
  for (const body of [{ text: '메시지', computerUse: 'yes' }, { text: '@클로 앱 사용', computerUse: true }]) {
    const invalidComputer = await fetch(base + '/api/rooms/' + room.id + '/message', {
      method: 'POST', headers: { origin: base, 'content-type': 'application/json' }, body: JSON.stringify({ ...body, mode: 'discuss' }),
    });
    assert.equal(invalidComputer.status, 400);
  }
  const page = await fetch(base + '/');
  assert.equal(page.status, 200);
  assert.match(page.headers.get('content-security-policy'), /frame-ancestors 'none'/);
  assert.match(await page.text(), /새 채팅방/);
  for (const path of ['/markdown.js', '/markdown-it.js', '/diff.js', '/favicon.svg']) {
    const script = await fetch(base + path);
    assert.equal(script.status, 200);
    assert.ok((await script.text()).length > 0);
  }
  const badReset = await fetch(base + '/api/rooms/' + room.id + '/reset-session', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ agent: 'unknown' }),
  });
  assert.equal(badReset.status, 400);
  const okReset = await fetch(base + '/api/rooms/' + room.id + '/reset-session', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ agent: 'codex' }),
  });
  assert.equal(okReset.status, 200);
  const resetRoom = await okReset.json();
  assert.equal(resetRoom.messages.at(-1).author, 'system');
  assert.match(resetRoom.messages.at(-1).text, /코덱/);

  const repoDir = await mkdtemp(join(tmpdir(), 'hablyu-http-git-'));
  t.after(() => rm(repoDir, { recursive: true, force: true }));
  execFileSync('git', ['init', '-q'], { cwd: repoDir });
  await writeFile(join(repoDir, 'app.txt'), 'line1\n');
  execFileSync('git', ['add', '.'], { cwd: repoDir });
  execFileSync('git', ['-c', 'user.name=T', '-c', 'user.email=t@e.invalid', 'commit', '--no-verify', '-qm', 'init'], { cwd: repoDir });
  await writeFile(join(repoDir, 'app.txt'), 'line1\nline2\n');
  const gitRoom = await create(base, { name: '깃 방', workspace: repoDir, coordinator: 'claude' }).then(r => r.json());
  assert.equal(gitRoom.coordinator, 'claude');

  const info = await fetch(base + '/api/rooms/' + gitRoom.id + '/git-info').then(r => r.json());
  assert.equal(info.isGit, true);
  assert.ok(info.branch.length > 0);

  const diffRes = await fetch(base + '/api/rooms/' + gitRoom.id + '/diff?path=app.txt').then(r => r.json());
  assert.equal(diffRes.kind, 'diff');
  assert.match(diffRes.content, /\+line2/);

  const searchRes = await fetch(base + '/api/search?q=' + encodeURIComponent('깃 방')).then(r => r.json());
  assert.equal(searchRes.rooms[0]?.id, gitRoom.id);

  // Phase 3: file search excludes .env
  await writeFile(join(repoDir, '.env'), 'API_KEY=secret\n');
  const filesRes = await fetch(base + '/api/rooms/' + gitRoom.id + '/files?q=app').then(r => r.json());
  assert(filesRes.files.includes('app.txt'));
  const allFilesRes = await fetch(base + '/api/rooms/' + gitRoom.id + '/files').then(r => r.json());
  assert(!allFilesRes.files.some(f => f.includes('.env')));

  // Phase 3: image attachment upload, GET, and validation
  const png1x1Base64 = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=';
  const uploadRes = await fetch(base + '/api/rooms/' + gitRoom.id + '/attachments', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ name: 'capture.png', mimeType: 'image/png', dataBase64: png1x1Base64 }),
  });
  assert.equal(uploadRes.status, 201);
  const uploaded = await uploadRes.json();
  assert.match(uploaded.url, /^\/api\/rooms\/.+\/attachments\/[a-f0-9-]+\.png$/);
  const imgFetch = await fetch(base + uploaded.url);
  assert.equal(imgFetch.status, 200);
  assert.equal(imgFetch.headers.get('content-type'), 'image/png');

  const badUpload = await fetch(base + '/api/rooms/' + gitRoom.id + '/attachments', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ name: 'fake.png', mimeType: 'image/png', dataBase64: Buffer.from('not-a-png').toString('base64') }),
  });
  assert.equal(badUpload.status, 400);

  // Phase 3: settings enabledAgents, preferredModels, allowTestShell
  const badSettings = await fetch(base + '/api/rooms/' + gitRoom.id + '/settings', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ name: '깃 방', notes: '', enabledAgents: [] }),
  });
  assert.equal(badSettings.status, 400);

  const okSettings = await fetch(base + '/api/rooms/' + gitRoom.id + '/settings', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({
      name: '깃 방',
      notes: 'test rule',
      coordinator: 'claude',
      enabledAgents: ['codex', 'claude'],
      preferredModels: { codex: 'gpt-5.4', claude: 'claude-sonnet-4-6' },
      allowTestShell: true,
    }),
  });
  assert.equal(okSettings.status, 200);
  const updatedGitRoom = await okSettings.json();
  assert.deepEqual(updatedGitRoom.enabledAgents, ['claude', 'codex']);
  assert.deepEqual(updatedGitRoom.preferredModels, { codex: 'gpt-5.4', claude: 'claude-sonnet-4-6' });
  assert.equal(updatedGitRoom.allowTestShell, true);

  // Phase 3: restore modified tracked file
  const restoreRes = await fetch(base + '/api/rooms/' + gitRoom.id + '/restore-file', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ path: 'app.txt' }),
  });
  assert.equal(restoreRes.status, 200);
  assert.deepEqual(await restoreRes.json(), { restored: true, path: 'app.txt' });
  const restoredDiff = await fetch(base + '/api/rooms/' + gitRoom.id + '/diff?path=app.txt').then(r => r.json());
  assert.equal(restoredDiff.kind, 'empty');

  const delRes = await fetch(base + '/api/rooms/' + gitRoom.id + '/delete', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' }, body: '{}',
  });
  assert.equal(delRes.status, 200);
  assert.equal((await fetch(base + '/api/rooms/' + gitRoom.id)).status, 404);
});
