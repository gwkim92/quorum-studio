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
  for (const body of [{ text: '메시지', mode: 'discuss', computerUse: 'yes' }, { text: '계획', mode: 'plan', computerUse: true }]) {
    const invalidComputer = await fetch(base + '/api/rooms/' + room.id + '/message', {
      method: 'POST', headers: { origin: base, 'content-type': 'application/json' }, body: JSON.stringify(body),
    });
    assert.equal(invalidComputer.status, 400);
  }
  const page = await fetch(base + '/');
  assert.equal(page.status, 200);
  assert.match(page.headers.get('content-security-policy'), /frame-ancestors 'none'/);
  assert.match(await page.text(), /새 세션/);
  for (const path of ['/project-followups.js', '/project-coordination.js', '/project-board.js', '/project-transfer.js', '/project-recovery.js', '/markdown.js', '/markdown-text.js', '/markdown-it.js', '/diff.js', '/page-title.js', '/favicon.svg']) {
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

  // Project rename + summary metadata
  const beforeSummary = (await fetch(base + '/api/rooms').then(r => r.json())).find(r => r.id === gitRoom.id);
  assert.equal(beforeSummary?.projectName, '');
  assert.equal(typeof beforeSummary?.updatedAt, 'string');
  const projectPost = (path, body) => fetch(base + '/api/projects/' + path, {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ roomId: gitRoom.id, workspace: gitRoom.workspace, ...body }),
  });
  const fields = { goal: '결제 검증', decisions: '', criteria: '회귀 테스트', revision: 0 };
  assert.equal((await projectPost('brief', fields)).status, 200);
  assert.equal((await projectPost('brief', fields)).status, 409);
  const renamed = await fetch(base + '/api/projects/rename', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ workspace: gitRoom.workspace, name: '결제 포털' }),
  });
  assert.equal(renamed.status, 200);
  const afterSummary = (await fetch(base + '/api/rooms').then(r => r.json())).find(r => r.id === gitRoom.id);
  assert.equal(afterSummary?.projectName, '결제 포털');
  const cleared = await fetch(base + '/api/projects/rename', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ workspace: gitRoom.workspace, name: '' }),
  });
  assert.equal(cleared.status, 200);
  const revertedSummary = (await fetch(base + '/api/rooms').then(r => r.json())).find(r => r.id === gitRoom.id);
  assert.equal(revertedSummary?.projectName, '');
  const board = await fetch(base + '/api/projects/board?roomId=' + gitRoom.id).then(r => r.json());
  assert.equal(board.brief.goal, fields.goal);
  assert.equal((await projectPost('inspect', { comparisonKey: board.comparisonKey })).status, 200);
  const transfer = { sourceIndex: 0, document: { schemaVersion: 1, name: '이전 프로젝트', brief: fields, rooms: [] } };
  const view = await projectPost('transfer-preview', transfer).then(r => r.json());
  assert.equal(view.digest, undefined);
  const saveTransfer = () => projectPost('transfer-plan', { ...transfer, fields: [], assignments: view.tasks.map(t => t.agent), key: view.key });
  const draft = await saveTransfer();
  assert.equal(draft.status, 201);
  assert.equal((await saveTransfer()).status, 409);
  const pending = await fetch(base + '/api/rooms/' + gitRoom.id).then(r => r.json());
  assert.equal(pending.plan.status, 'pending');
  assert.equal(pending.run, null);
  const dismissed = await fetch(base + '/api/rooms/' + gitRoom.id + '/dismiss-plan', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ planId: pending.plan.id }),
  });
  assert.equal(dismissed.status, 200);
  const missingProject = await fetch(base + '/api/projects/rename', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ workspace: '/nonexistent/project', name: '테스트' }),
  });
  assert.equal(missingProject.status, 404);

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

  // Clearing an agent's preferredModel with empty string resets it, and invalid model names are rejected with 400
  const clearedModelRes = await fetch(base + '/api/rooms/' + gitRoom.id + '/settings', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({
      name: '깃 방',
      notes: 'test rule',
      coordinator: 'claude',
      preferredModels: { codex: '', claude: 'claude-sonnet-4-6' },
    }),
  });
  assert.equal(clearedModelRes.status, 200);
  const clearedGitRoom = await clearedModelRes.json();
  assert.deepEqual(clearedGitRoom.preferredModels, { claude: 'claude-sonnet-4-6' });

  const invalidModelRes = await fetch(base + '/api/rooms/' + gitRoom.id + '/settings', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({
      name: '깃 방',
      notes: '',
      preferredModels: { codex: 'bad model name!' },
    }),
  });
  assert.equal(invalidModelRes.status, 400);

  // Per-provider preferredEfforts persistence, clearing with "", and invalid rejection
  const okEffortsRes = await fetch(base + '/api/rooms/' + gitRoom.id + '/settings', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({
      name: '깃 방',
      notes: '',
      preferredEfforts: { codex: 'ultra', claude: 'max', anti: 'xhigh' },
    }),
  });
  assert.equal(okEffortsRes.status, 200);
  const withEfforts = await okEffortsRes.json();
  assert.deepEqual(withEfforts.preferredEfforts, { codex: 'ultra', claude: 'max', anti: 'xhigh' });

  const clearedEffortsRes = await fetch(base + '/api/rooms/' + gitRoom.id + '/settings', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({
      name: '깃 방',
      notes: '',
      preferredEfforts: { codex: '', claude: 'max', anti: '' },
    }),
  });
  assert.equal(clearedEffortsRes.status, 200);
  assert.deepEqual((await clearedEffortsRes.json()).preferredEfforts, { claude: 'max' });

  const invalidEffortRes = await fetch(base + '/api/rooms/' + gitRoom.id + '/settings', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({
      name: '깃 방',
      notes: '',
      preferredEfforts: { anti: 'ultra' },
    }),
  });
  assert.equal(invalidEffortRes.status, 400);

  // Phase 3: restore modified tracked file
  const restoreRes = await fetch(base + '/api/rooms/' + gitRoom.id + '/restore-file', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ path: 'app.txt' }),
  });
  assert.equal(restoreRes.status, 200);
  assert.deepEqual(await restoreRes.json(), { restored: true, path: 'app.txt' });
  const restoredDiff = await fetch(base + '/api/rooms/' + gitRoom.id + '/diff?path=app.txt').then(r => r.json());
  assert.equal(restoredDiff.kind, 'empty');

  const predecessor = await create(base, { name: '선행 자료', workspace: repoDir }).then(r => r.json());
  const connections = await fetch(base + '/api/projects/board?roomId=' + gitRoom.id).then(r => r.json());
  const editLinks = { version: connections.coordination.version, prerequisites: [predecessor.id], protectOutputs: true };
  assert.equal((await projectPost('coordination', editLinks)).status, 200);
  assert.equal((await projectPost('coordination', editLinks)).status, 409);
  assert.equal((await projectPost('readiness', {})).status, 409);
  const preview = await projectPost('followup-preview', {}).then(r => r.json());
  assert.equal(preview.required[0].id, predecessor.id);
  const reserve = () => projectPost('followup-schedule', { key: preview.key, trigger: 'ready', text: '비공개 예약 지시' });
  const booked = await reserve();
  assert.equal(booked.status, 201);
  const receipt = await booked.json();
  assert.equal((await reserve()).status, 409);
  const queued = await fetch(base + '/api/projects/board?roomId=' + gitRoom.id).then(r => r.json());
  assert.equal(queued.rooms.find(r => r.id === gitRoom.id).followup.status, 'waiting');
  assert.ok(!JSON.stringify(queued).includes('비공개 예약 지시'));
  assert.equal((await fetch(base + '/api/rooms/' + gitRoom.id).then(r => r.json())).followup, undefined);
  assert.equal((await projectPost('followup-cancel', { id: 'stale' })).status, 409);
  assert.equal((await projectPost('followup-cancel', { id: receipt.id })).status, 200);
  const delRes = await fetch(base + '/api/rooms/' + gitRoom.id + '/delete', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' }, body: '{}',
  });
  assert.equal(delRes.status, 200);
  assert.equal((await fetch(base + '/api/rooms/' + gitRoom.id)).status, 404);
});

test('외부 링크의 최상위 문서 이동만 앱 화면을 열고 API·POST·iframe·Origin 검사는 그대로 막는다', async t => {
  const { request } = await import('node:http');
  const data = await mkdtemp(join(tmpdir(), 'hablyu-http-cross-'));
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
  const send = (method, path, headers, body) => new Promise((resolve, reject) => {
    const req = request(base + path, { method, headers }, res => {
      const chunks = [];
      res.on('data', chunk => chunks.push(chunk));
      res.on('end', () => resolve({ status: res.statusCode, headers: res.headers, text: Buffer.concat(chunks).toString('utf8') }));
    });
    req.on('error', reject);
    req.end(body);
  });
  const navigate = { 'sec-fetch-site': 'cross-site', 'sec-fetch-mode': 'navigate', 'sec-fetch-dest': 'document', 'sec-fetch-user': '?1' };

  const room = await fetch(base + '/api/rooms', {
    method: 'POST', headers: { origin: base, 'content-type': 'application/json' }, body: JSON.stringify({ name: '외부 진입 확인용' }),
  }).then(res => res.json());

  for (const path of ['/', '/?room=' + room.id]) {
    const page = await send('GET', path, navigate);
    assert.equal(page.status, 200, path);
    assert.match(page.headers['content-type'], /text\/html/u);
    assert.match(page.text, /새 세션/u);
    assert.doesNotMatch(page.text, /외부 진입 확인용/u, '앱 화면에 방 데이터가 들어가지 않는다');
    assert.equal(page.headers['x-frame-options'], 'DENY');
    assert.match(page.headers['content-security-policy'], /frame-ancestors 'none'/u);
  }

  const blocked = [
    ['GET', '/api/rooms', navigate],
    ['GET', '/api/rooms/' + room.id, navigate],
    ['GET', '/api/search?q=' + encodeURIComponent('외부'), navigate],
    ['GET', '/api/storage/export', navigate],
    ['GET', '/app.js', navigate],
    ['GET', '//', navigate],
    ['GET', '/', { ...navigate, 'sec-fetch-dest': 'iframe' }],
    ['GET', '/', { ...navigate, 'sec-fetch-mode': 'no-cors', 'sec-fetch-dest': 'script' }],
    ['GET', '/', { ...navigate, 'sec-fetch-mode': 'cors', 'sec-fetch-dest': 'empty' }],
    ['GET', '/', { ...navigate, origin: 'https://outside.example' }],
    ['GET', '/', { origin: 'https://outside.example' }],
  ];
  for (const [method, path, headers] of blocked) {
    const res = await send(method, path, headers);
    assert.equal(res.status, 403, method + ' ' + path + ' ' + JSON.stringify(headers));
    assert.doesNotMatch(res.text, /외부 진입 확인용/u);
  }

  const before = await fetch(base + '/api/rooms').then(res => res.json());
  const json = { 'content-type': 'application/json' };
  for (const [path, headers] of [
    ['/api/rooms', { ...navigate, ...json }],
    ['/api/rooms', { ...navigate, ...json, origin: 'https://outside.example' }],
    ['/api/rooms', { ...navigate, ...json, origin: 'null' }],
    ['/api/rooms/' + room.id + '/message', { ...navigate, ...json, origin: base }],
    ['/', { ...navigate, ...json, origin: base }],
  ]) {
    const res = await send('POST', path, headers, JSON.stringify({ name: '외부 생성', text: '외부 메시지', mode: 'discuss' }));
    assert.equal(res.status, 403, 'POST ' + path + ' ' + JSON.stringify(headers));
  }
  const after = await fetch(base + '/api/rooms').then(res => res.json());
  assert.deepEqual(after, before, 'cross-site POST는 방을 만들거나 바꾸지 않는다');

  const sameOrigin = await send('GET', '/', { 'sec-fetch-site': 'same-origin', 'sec-fetch-mode': 'navigate', 'sec-fetch-dest': 'document' });
  assert.equal(sameOrigin.status, 200);
});
