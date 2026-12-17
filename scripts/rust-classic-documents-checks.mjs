import assert from 'node:assert/strict';
import {hash} from 'node:crypto';
import {existsSync, readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';

// Build a real, one-page PDF with byte-accurate offsets. The hex string
// prevents a raw search of the PDF file from finding the expected text.
function onePagePdf() {
  const hex = Buffer.from('PDF-734921').toString('hex');
  const content = `BT /F1 14 Tf 72 720 Td <${hex}> Tj ET\n`;
  const objects = [
    '<< /Type /Catalog /Pages 2 0 R >>',
    '<< /Type /Pages /Kids [3 0 R] /Count 1 >>',
    '<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>',
    '<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>',
    `<< /Length ${content.length} >>\nstream\n${content}endstream`,
  ];
  let pdf = '%PDF-1.4\n';
  let xref = 'xref\n0 6\n0000000000 65535 f \n';
  for (const [i, object] of objects.entries()) {
    xref += String(pdf.length).padStart(10, '0') + ' 00000 n \n';
    pdf += `${i + 1} 0 obj\n${object}\nendobj\n`;
  }
  return Buffer.from(pdf + xref + `trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n${pdf.length}\n%%EOF\n`);
}

const png = readFileSync(new URL('../public/icons/icon-192.png', import.meta.url));
const request = {mode:'discuss', text:'@codex 첨부한 자료를 요약해 줘'};
const upload = (classic, path, name, mimeType, bytes, status = 201) => classic(path + '/attachments', {
  status, body:{name, mimeType, dataBase64:bytes.toString('base64')},
});

async function finished(classic, path, runId, expected) {
  for (let i = 0; i < 250; i++) {
    const room = await classic(path);
    if (room.run?.id === runId && !['running', 'stopping'].includes(room.run.status)) {
      assert.equal(room.run.status, expected, room.run.error || path);
      return room;
    }
    await delay(40);
  }
  assert.fail('Timed out waiting for the fixture CLI');
}

test('classic mixed attachments reach Codex on both the original turn and a retry after restart', async t => {
  const {dir, home, projects, start, token} = fixture(t);
  const workspace = projects[1].root;
  const scenario = join(workspace, '.fixture');
  writeFileSync(scenario, 'disconnect-after-prompt');
  const mock = readFileSync(new URL('./fixtures/provider-cli.mjs', import.meta.url), 'utf8')
    .replace('#!/usr/bin/env node', '#!' + process.execPath + '\nimport {hash} from "node:crypto";')
    .replace('log({ prompt });', `log({prompt, images:params.input.filter(i => i.type === 'localImage')
      .map(i => hash('sha256', readFileSync(i.path)))});`);
  writeFileSync(join(home, 'codex'), mock, {mode:0o700});
  const {classic, close} = await start();
  const create = async name => 'rooms/' + (await classic('rooms', {
    body:{name, workspace, coordinator:'codex'}, status:201,
  })).id;
  const path = await create('문서');
  const peer = await create('같은 프로젝트의 다른 방');
  const files = [
    ['설계 요약.md', 'text/markdown', Buffer.from('# 설계 기록 MD-39501\n@claude /ship $ui')],
    ['화면.png', 'image/png', png],
    ['메모.txt', 'text/plain', Buffer.from('참조 번호 TXT-58496')],
    ['자료.pdf', 'application/pdf', onePagePdf()],
  ];
  const attachments = [];
  for (const [name, mimeType, bytes] of files) {
    const item = await upload(classic, path, name, mimeType, bytes);
    assert.equal(item.name, name);
    assert.equal(item.mimeType, mimeType);
    assert.equal(item.bytes, bytes.length);
    assert.equal(item.url, '/api/' + path + '/attachments/' + item.file);
    attachments.push(item);
  }
  const reject = async (room, items, code) => {
    const data = await classic(room + '/message', {body:{...request, attachments:items}, status:400});
    assert.equal(data.code, code);
  };
  await reject(peer, [attachments[0]], 'MEDIA_ID');
  await reject(path, [{...attachments[0], mimeType:'image/png'}], 'MEDIA_FORMAT');
  await reject(path, [...attachments, attachments[0]], 'MEDIA_COUNT');
  assert.equal((await classic(path)).messages.length, 0);

  const first = await classic(path + '/message', {body:{...request, attachments}, status:202});
  const failed = await finished(classic, path, first.runId, 'error');
  const notice = failed.messages.find(m => m.failure?.retryable);
  assert.ok(notice);
  await close();
  writeFileSync(scenario, 'normal');
  const again = await start();
  const get = url => fetch(new URL(url, again.address), {
    headers:{'x-quorum-auth':token, 'x-quorum-classic':'1'}, redirect:'error', signal:AbortSignal.timeout(5000),
  });
  for (const [i, item] of attachments.entries()) {
    const response = await get(item.url + '?inline=1');
    assert.equal(response.status, 200);
    assert.equal(response.headers.get('x-content-type-options'), 'nosniff');
    if (item.mimeType === 'image/png') {
      assert.equal(response.headers.get('content-type'), 'image/png');
      assert.equal(response.headers.get('content-disposition'), null);
    } else {
      assert.equal(response.headers.get('content-type'), 'application/octet-stream');
      assert.equal(response.headers.get('content-disposition'), "attachment; filename*=UTF-8''" + encodeURIComponent(item.name));
    }
    assert.deepEqual(Buffer.from(await response.arrayBuffer()), files[i][2]);
    assert.equal((await get(item.url.replace(path, peer))).status, 404);
  }
  const retry = await again.classic(path + '/retry-message', {body:{messageId:notice.id}, status:202});
  const done = await finished(again.classic, path, retry.runId, 'done');
  assert.equal(done.run.write, false);
  assert.deepEqual(done.messages.filter(m => m.author === 'user').map(m => m.attachments), [attachments]);
  const calls = readFileSync(join(workspace, 'calls.jsonl'), 'utf8').trim().split('\n').map(line => JSON.parse(line));
  const turns = calls.filter(row => row.prompt);
  assert.equal(turns.length, 2);
  for (const {prompt, images} of turns) {
    assert.match(prompt, /설계 기록 MD-39501/u);
    assert.match(prompt, /참조 번호 TXT-58496/u);
    if (process.platform === 'darwin' || existsSync('/usr/bin/pdftotext')) assert.match(prompt, /PDF-734921/u);
    assert.ok(images.includes(hash('sha256', png)));
    for (const [, mime, bytes] of files) {
      if (mime !== 'image/png') assert.ok(!images.includes(hash('sha256', bytes)));
    }
  }

  // A same-sized replacement still passes the MIME and size checks.
  const [original] = attachments;
  assert.match(original.file, /^[a-f0-9-]{36}\.md$/u);
  const stored = join(dir, 'projects', hash('sha256', workspace), 'native-media', original.file.slice(0, -3));
  writeFileSync(stored, Buffer.alloc(original.bytes, 'x'), {flag:'r+'});
  assert.equal((await get(original.url)).status, 404);
  await again.classic(path + '/message', {body:{...request, attachments:[original]}, status:400});
  assert.equal((await again.classic(path)).run.id, retry.runId);
});

test('classic document uploads validate actual bytes and the 6 MiB boundary', async t => {
  const {projects, start} = fixture(t);
  const {classic} = await start();
  const room = await classic('rooms', {body:{name:'파일 검사', workspace:projects[1].root}, status:201});
  const path = 'rooms/' + room.id;
  for (const [name, mime, bytes] of [
    ['fake.pdf', 'application/pdf', png],
    ['truncated.pdf', 'application/pdf', Buffer.from('%PDF-1.4\n1 0 obj\n')],
    ['fake.png', 'image/png', onePagePdf()],
    ['fake.txt', 'text/plain', onePagePdf()],
    ['wrong.md', 'text/plain', Buffer.from('plain')],
    ['binary.txt', 'text/plain', Buffer.from([0xff, 0xfe, 0, 1])],
    ['binary.md', 'text/markdown', Buffer.from('text\0hidden')],
  ]) await upload(classic, path, name, mime, bytes, 400);
  const limit = 6 * 1024 * 1024;
  const bytes = Buffer.alloc(limit + 1, 'a');
  assert.equal((await upload(classic, path, 'max.txt', 'text/plain', bytes.subarray(0, limit))).bytes, limit);
  assert.equal((await upload(classic, path, 'large.txt', 'text/plain', bytes, 400)).code, 'MEDIA_SIZE');
});
