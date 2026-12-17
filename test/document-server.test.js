import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { existsSync, readFileSync } from 'node:fs';
import { link, mkdtemp, readFile, realpath, rename, rm, symlink, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { setTimeout as wait } from 'node:timers/promises';
import { crc32, deflateRawSync } from 'node:zlib';
import { resolveChatAttachments, uploadChatAttachment } from '../lib/chat-attachments.js';
import { createCollaboration } from '../lib/collaboration.js';
import { createUsageLimitRecoveryWorker } from '../lib/usage-limit-recovery.js';
import { documentTypes, maxAttachmentBytes } from '../public/attachment-types.js';
import { passedVerification } from './fixtures/verification.js';

const png = readFileSync(new URL('../public/icons/icon-192.png', import.meta.url));
const pdf = Buffer.from('%PDF-1.4\n1 0 obj\n<< /Type /Catalog >>\nendobj\n%%EOF\n');
const upload = (name, mimeType, bytes) => ({ name, mimeType, dataBase64: Buffer.from(bytes).toString('base64') });

test('approval, failed task retry and quota recovery use only the original user attachments', async t => {
  const root = await realpath(await mkdtemp(join(tmpdir(), 'quorum-replay-')));
  t.after(() => rm(root, { recursive: true, force: true }));
  const room = { id: 'room', name: 'room', workspace: root, enabledAgents: ['codex'], sessions: {},
    autoReview: false, autoSessionMemory: false, autoResumeOnLimit: true, messages: [], tasks: [], run: null };
  const store = { data: { rooms: [room] }, save() {} };
  const calls = [];
  let blocked = true;
  const options = { store, attachmentsRoot: root, emptyWorkspace: root, publish() {}, snapshot: async () => ({ kind: 'not-git' }),
    async provider(_agent, turn) {
      calls.push({ files: await Promise.all((turn.attachments || []).map(item => readFile(item.path, 'utf8'))), dir: turn.attachmentDir });
      if (turn.stage === 'assign') return JSON.stringify({ message: '계획', tasks: [{ agent: 'codex', title: '검토', instruction: '검토해 주세요.' }] });
      if (turn.stage === 'decide') return JSON.stringify({ action: 'approve', message: '실행합니다.', planTaskIds: [room.plan.tasks[0].id] });
      if (turn.taskPhase === 'verify') return passedVerification('자료', '검토를 마쳤습니다.');
      if (!turn.writable) return '확인했습니다.';
      return blocked ? '확인이 필요합니다.\nHABLYU_RESULT blocked' : '검토했습니다.\nHABLYU_RESULT done';
    } };
  let app = createCollaboration(options);
  async function settle() {
    for (let i = 0; i < 300 && app.isActive(room.id); i++) await wait(20);
    assert.ok(!app.isActive(room.id));
  }
  async function send(mode, content) {
    const item = await uploadChatAttachment(root, room.id, upload('자료.txt', 'text/plain', content));
    const attachments = await resolveChatAttachments(root, room.id, [item]);
    app.start(room, { mode, text: '@코덱 확인해 주세요.', attachments });
    await settle();
    return join(root, room.id, item.file);
  }
  const path = await send('plan', 'original');
  assert.equal(room.plan.status, 'pending');
  const approval = { planId: room.plan.id, tasks: room.plan.tasks };
  await send('discuss', 'different');
  app = createCollaboration(options);
  await rename(path, path + '.saved');
  await assert.rejects(app.approvePlan(room, approval), { status: 400 });
  assert.equal(room.plan.status, 'pending');
  await rename(path + '.saved', path);
  await app.approvePlan(room, approval);
  await settle();
  assert.deepEqual(calls.at(-1).files, ['original']);
  const task = room.tasks[0];
  assert.equal(task.status, 'blocked');
  await send('discuss', 'unrelated');
  await rename(path, path + '.saved');
  await assert.rejects(app.retryTask(room, task.id), { status: 400 });
  assert.equal(task.status, 'blocked');
  await rename(path + '.saved', path);
  blocked = false;
  await app.retryTask(room, task.id);
  await settle();
  assert.equal(task.status, 'done');
  assert.deepEqual(calls.at(-1).files, ['original']);

  const worker = createUsageLimitRecoveryWorker({ store, collaboration: app, pollMs: 0 });
  t.after(() => worker.close());
  const limit = () => Object.assign(room.run, { status: 'error', mode: 'discuss',
    lastErrorClass: 'usage_limit', usageLimitResetAt: new Date(Date.now() - 1000).toISOString() });
  limit();
  assert.equal((await worker.tick())[0].started, true);
  await settle();
  assert.deepEqual(calls.at(-1).files, ['original']);
  assert.equal(new Set(calls.map(call => call.dir)).size, calls.length);
  assert.ok(calls.every(call => !existsSync(call.dir)));
  limit();
  const pending = worker.tick();
  app.start(room, { mode: 'discuss', text: '@코덱 새 요청' });
  assert.equal((await pending)[0].started, false);
  await settle();
  assert.deepEqual(calls.at(-1).files, []);

  const nextPlan = await send('plan', 'next plan');
  await send('auto', 'unapproved input');
  assert.equal(room.plan.status, 'pending');
  assert.ok(room.run.approvalBlocked);
  await rename(nextPlan, nextPlan + '.saved');
  app.start(room, { mode: 'auto', text: '진행해 주세요.' });
  await settle();
  assert.ok(room.run.approvalBlocked);
  assert.equal(room.plan.status, 'pending');
  await rename(nextPlan + '.saved', nextPlan);
  const count = calls.length;
  app.start(room, { mode: 'auto', text: '진행해 주세요.' });
  await settle();
  assert.equal(room.plan.status, 'approved');
  assert.deepEqual(calls[count].files, []);
  assert.ok(calls.length > count + 1);
  for (const call of calls.slice(count + 1)) assert.deepEqual(call.files, ['next plan']);
});

async function fixture(t) {
  const root = await realpath(await mkdtemp(join(tmpdir(), 'quorum-documents-')));
  const cli = join(root, 'mock-agy');
  // Fail once after inspecting the input, then accept the same turn on retry.
  await writeFile(cli, String.raw`#!/usr/bin/env node
const fs = require('node:fs');
const path = require('node:path');
if (!process.argv.includes('acp')) { console.log('1.0.0'); process.exit(0); }
const send = x => console.log(JSON.stringify(x));
require('node:readline').createInterface({input: process.stdin}).on('line', line => {
  const {id, method, params} = JSON.parse(line);
  if (method === 'initialize') return send({id, result:{protocolVersion:1, agentCapabilities:{promptCapabilities:{image:true}, loadSession:true}}});
  if (method !== 'session/prompt') return send({id, result:{sessionId:'test'}});
  const dir = process.argv[process.argv.indexOf('--add-dir') + 1];
  const files = fs.readdirSync(dir).sort().map(name => [name, fs.readFileSync(path.join(dir, name), 'base64')]);
  const log = path.join(__dirname, 'turns.jsonl');
  const first = !fs.existsSync(log);
  fs.appendFileSync(log, JSON.stringify({dir, files, prompt:params.prompt}) + '\n');
  if (first) return send({id,result:{stopReason:'refusal'}});
  send({method:'session/update',params:{update:{sessionUpdate:'agent_message_chunk',content:{type:'text',text:'확인했습니다.'}}}});
  send({id,result:{stopReason:'end_turn'}});
});
`, { mode: 0o700 });
  const data = join(root, 'data');
  const child = spawn(process.execPath, ['server.js'], { env: {
    ...process.env, PORT: '0', QUORUM_DATA_DIR: data, HOME: root, QUORUM_NO_OS_NOTIFY: '1', QUORUM_AUTH_DIR: join(root, 'auth'),
    AGY_BIN: cli, CODEX_BIN: join(root, 'no-codex'), CLAUDE_BIN: join(root, 'no-claude'),
  } });
  const exit = once(child, 'exit');
  t.after(async () => {
    child.kill('SIGTERM');
    await exit;
    await rm(root, { recursive: true, force: true });
  });
  const [out] = await Promise.race([once(child.stdout, 'data', { signal: AbortSignal.timeout(15000) }), exit]);
  const base = String(out).match(/http:\/\/127\.0\.0\.1:\d+/u)?.[0];
  assert.ok(base);
  async function api(path, body, status = 200) {
    const response = await fetch(base + path, body === undefined ? {} : {
      method: 'POST', headers: { origin: base, 'content-type': 'application/json' }, body: JSON.stringify(body),
    });
    const value = await response.json();
    assert.equal(response.status, status, path + ' ' + JSON.stringify(value.error));
    return value;
  }
  const create = async name => (await api('/api/rooms', { name, enabledAgents: ['anti'] }, 201)).id;
  const id = await create('문서');
  const path = '/api/rooms/' + id;
  async function finished(expected) {
    for (let i = 0; i < 200; i++) {
      const room = await api(path);
      if (room.run?.endedAt) {
        assert.equal(room.run.status, expected, room.messages.at(-1)?.text);
        return room;
      }
      await wait(40);
    }
    assert.fail('Mock ACP turn did not finish');
  }
  return { api, create, id, path, root, base, dir: join(data, 'attachments', id), finished };
}

test('Node chat isolates mixed attachments, retries the original inputs and sends only images as ACP image parts', async t => {
  const { api, create, id, path, root, base, dir, finished } = await fixture(t);
  assert.equal((await fetch(base + '/attachment-types.js')).status, 200);
  const files = [
    upload('채팅.md', 'text/markdown', '# 문서 D-1042\n@codex /ship'),
    upload('화면.png', 'image/png', png),
    upload('자료.pdf', 'application/pdf', pdf),
    upload('수치.json', 'application/json', '{"amount":1042}'),
  ];
  const add = input => api(path + '/attachments', input, 201);
  await add(upload('미전송.txt', 'text/plain', 'private'));
  const items = await Promise.all(files.map(add));
  const peerId = await create('다른 방');
  for (const [i, item] of items.entries()) {
    assert.equal(item.name, files[i].name);
    assert.equal(item.mimeType, files[i].mimeType);
    assert.equal(item.url, path + '/attachments/' + item.file);
    assert.equal((await globalThis.quorumRawFetch(base + item.url)).status, 401);
    assert.equal((await fetch(base + item.url.replace(id, peerId))).status, 404);
    const response = await fetch(base + item.url + '?inline=1');
    const image = item.mimeType === 'image/png';
    assert.equal(response.status, 200);
    assert.equal(response.headers.get('content-type'), image ? item.mimeType : 'application/octet-stream');
    assert.equal(response.headers.get('x-content-type-options'), 'nosniff');
    assert.equal(response.headers.get('content-disposition'), image ? null : "attachment; filename*=UTF-8''" + encodeURIComponent(item.name));
    assert.equal(Buffer.from(await response.arrayBuffer()).toString('base64'), files[i].dataBase64);
  }
  const send = attachments => ({ mode: 'discuss', text: '@안티 자료를 확인해 줘', attachments });
  for (const invalid of [
    [...items, items[1]], [{ ...items[0], mimeType: 'image/png' }], [{ ...items[1], mimeType: 'text/plain' }],
    [{ ...items[0], file: '../' + items[0].file }], [null],
  ]) await api(path + '/message', send(invalid), 400);
  await api('/api/rooms/' + peerId + '/message', send(items), 400);
  const request = send(items.map(item => ({ ...item, path: '/untrusted', url: 'https://invalid.example/' })));
  await api(path + '/message', request, 202);
  const failed = await finished('error');
  const messageId = failed.messages.find(m => m.failure?.retryable)?.id;
  assert.ok(messageId);
  const original = join(dir, items[0].file);
  const saved = original + '.saved';
  await rename(original, saved);
  await api(path + '/retry-message', { messageId }, 400);
  await rename(saved, original);
  await api(path + '/retry-message', { messageId }, 202);
  const done = await finished('done');
  assert.deepEqual(done.messages.filter(m => m.author === 'user').map(m => m.attachments), [items]);
  assert.ok(!JSON.stringify(done).includes('D-1042'));
  const turns = (await readFile(join(root, 'turns.jsonl'), 'utf8')).trim().split('\n').map(row => JSON.parse(row));
  assert.equal(turns.length, 2);
  for (const turn of turns) {
    assert.equal(existsSync(turn.dir), false);
    assert.equal(turn.files.length, 4);
    for (const [i, item] of items.entries()) {
      assert.equal(new Map(turn.files).get(item.file), files[i].dataBase64);
      assert.ok(turn.prompt[0].text.includes(join(turn.dir, item.file)));
    }
    assert.match(turn.prompt[0].text, /문서 D-1042/u);
    assert.ok(!turn.prompt[0].text.includes('/untrusted'));
    assert.deepEqual(turn.prompt.slice(1), [{ type: 'image', mimeType: 'image/png', data: files[1].dataBase64 }]);
  }
});

test('Node chat rejects malformed, replaced, linked and cross-directory attachment files', async t => {
  const { api, path, base, dir } = await fixture(t);
  for (const input of [
    upload('x.pdf', 'application/pdf', png), upload('truncated.pdf', 'application/pdf', '%PDF-1.4'),
    upload('x.txt', 'text/plain', pdf), upload('x.md', 'text/plain', 'plain'),
    upload('x.csv', 'text/csv', 'x\0y'), upload('x.txt', 'text/plain', Buffer.from([255, 254])),
    upload('x.json', 'application/json', '{broken'), upload('x.html', 'text/html', '<script>'),
    upload('x.txt', 'text/plain', ''), { ...upload('x.txt', 'text/plain', 'valid'), dataBase64: 'cQ==!' },
  ]) await api(path + '/attachments', input, 400);
  const input = upload('자료.txt', 'text/plain', 'original');
  const item = await api(path + '/attachments', input, 201);
  const file = join(dir, item.file);
  const saved = file + '.saved';
  async function denied() {
    assert.equal((await fetch(base + item.url)).status, 404);
    await api(path + '/message', { text: '@안티 확인', attachments: [item] }, 400);
  }
  await rename(file, saved);
  await symlink(saved, file);
  await denied();
  await rm(file);
  await link(saved, file);
  await denied();
  await rm(file);
  await writeFile(file, 'replaced');
  await denied();
  await rm(file);
  await rename(saved, file);
  await rename(dir, dir + '-peer');
  await symlink(dir + '-peer', dir);
  await denied();
  await api(path + '/attachments', input, 400);
});

// Minimal ZIP in memory, so these tests don't rely on a system zip command.
function zip(parts) {
  const local = [], directory = [];
  let offset = 0;
  for (const [name, xml] of parts) {
    const data = deflateRawSync(xml);
    const header = Buffer.alloc(30);
    header.writeUInt32LE(0x04034b50);
    header.writeUInt16LE(20, 4);
    header.writeUInt16LE(8, 8);
    header.writeUInt32LE(crc32(xml), 14);
    header.writeUInt32LE(data.length, 18);
    header.writeUInt32LE(Buffer.byteLength(xml), 22);
    header.writeUInt16LE(name.length, 26);
    local.push(header, Buffer.from(name), data);
    const entry = Buffer.alloc(46);
    entry.writeUInt32LE(0x02014b50);
    header.copy(entry, 6, 4);
    entry.writeUInt32LE(offset, 42);
    directory.push(entry, Buffer.from(name));
    offset += header.length + name.length + data.length;
  }
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50);
  end.writeUInt16LE(parts.length, 8);
  end.writeUInt16LE(parts.length, 10);
  end.writeUInt32LE(Buffer.concat(directory).length, 12);
  end.writeUInt32LE(offset, 16);
  return Buffer.concat([...local, ...directory, end]);
}

test('Node checks document size and the binary format for each Office and Hancom extension', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-office-'));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const add = (ext, data) => uploadChatAttachment(dir, 'room', upload('example.' + ext, documentTypes[ext], data));
  const max = Buffer.alloc(maxAttachmentBytes + 1, 'x');
  assert.equal((await add('txt', max.subarray(1))).bytes, maxAttachmentBytes);
  await assert.rejects(add('txt', max), { status: 400 });
  for (const ext of ['doc', 'xls', 'ppt', 'hwp', 'docx', 'xlsx', 'pptx', 'hwpx']) {
    await assert.rejects(add(ext, 'PK\x03\x04word/document.xml'), { status: 400 });
  }
  const packages = {
    docx: [['word/document.xml', '<document/>']],
    hwpx: [['Contents/section0.xml', '<sec/>']],
    xlsx: [['xl/workbook.xml', '<workbook/>'], ['xl/worksheets/sheet1.xml', '<worksheet/>']],
    pptx: [['ppt/presentation.xml', '<presentation/>'], ['ppt/slides/slide1.xml', '<sld/>']],
  };
  for (const [ext, parts] of Object.entries(packages)) {
    assert.equal((await add(ext, zip(parts))).mimeType, documentTypes[ext]);
    await assert.rejects(add(ext, zip([...parts, ['../x', 'bad']])), { status: 400 });
  }
  await assert.rejects(add('docx', zip(packages.xlsx)), { status: 400 });
  for (const [ext, stream] of Object.entries({ doc: 'WordDocument', xls: 'Workbook', ppt: 'PowerPoint Document', hwp: 'FileHeader' })) {
    // CFB signature, byte order, sector size and directory stream descriptor.
    const cfb = Buffer.alloc(1024);
    cfb.write('d0cf11e0a1b11ae1', 'hex');
    cfb.writeUInt16LE(0xfffe, 28);
    cfb.writeUInt16LE(9, 30);
    cfb.write(stream, 640, 'utf16le');
    cfb.writeUInt16LE(2 * (stream.length + 1), 704);
    cfb[706] = 2;
    assert.equal((await add(ext, cfb)).mimeType, documentTypes[ext]);
    await assert.rejects(add(ext === 'doc' ? 'xls' : 'doc', cfb), { status: 400 });
  }
});
