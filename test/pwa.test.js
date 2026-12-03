// 설치형 앱(Chrome "앱으로 설치", Safari "Dock에 추가"): 웹 매니페스트, 아이콘, 서버 응답, index.html 링크.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { readFileSync } from 'node:fs';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { inflateSync } from 'node:zlib';

const publicFile = path => new URL('../public/' + path, import.meta.url);
const manifest = JSON.parse(readFileSync(publicFile('manifest.webmanifest'), 'utf8'));
const pngs = {
  'icons/icon-192.png': 192,
  'icons/icon-512.png': 512,
  'icons/icon-maskable-512.png': 512,
  'icons/apple-touch-icon.png': 180,
};
const PNG_SIGNATURE = Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

test('매니페스트는 JSON이고 공용 값과 같다', () => {
  assert.equal(manifest.id, '/');
  assert.equal(manifest.name, 'Quorum');
  assert.equal(manifest.short_name, 'Quorum');
  assert.equal(manifest.lang, 'ko');
  assert.equal(manifest.start_url, '/');
  assert.equal(manifest.scope, '/');
  assert.equal(manifest.display, 'standalone');
  assert.equal(typeof manifest.description, 'string');
  assert.ok(manifest.description.length > 0);
  const html = readFileSync(publicFile('index.html'), 'utf8');
  const themeMeta = html.match(/<meta name="theme-color" content="(#[0-9a-f]{6})">/u)[1];
  assert.equal(manifest.theme_color, themeMeta);
  assert.equal(manifest.background_color, themeMeta);
  assert.deepEqual(manifest.icons, [
    { src: '/icons/icon-192.png', sizes: '192x192', type: 'image/png', purpose: 'any' },
    { src: '/icons/icon-512.png', sizes: '512x512', type: 'image/png', purpose: 'any' },
    { src: '/icons/icon-maskable-512.png', sizes: '512x512', type: 'image/png', purpose: 'maskable' },
  ]);
});

test('아이콘 PNG는 서명과 IHDR 크기가 선언과 같고, 투명 채널이 없다', () => {
  for (const [path, size] of Object.entries(pngs)) {
    const bytes = readFileSync(publicFile(path));
    assert.deepEqual(bytes.subarray(0, 8), PNG_SIGNATURE, path + ' PNG 서명');
    assert.equal(bytes.toString('ascii', 12, 16), 'IHDR', path + ' 첫 청크는 IHDR');
    assert.equal(bytes.readUInt32BE(16), size, path + ' 가로');
    assert.equal(bytes.readUInt32BE(20), size, path + ' 세로');
    assert.equal(bytes[25], 2, path + ' 색 유형은 투명 없는 RGB');
  }
  for (const icon of manifest.icons) {
    const [w] = icon.sizes.split('x').map(Number);
    assert.equal(pngs[icon.src.slice(1)], w, icon.src + ' 크기 선언');
  }
  const svg = readFileSync(publicFile('icons/icon.svg'), 'utf8');
  assert.match(svg, /^<svg xmlns="http:\/\/www\.w3\.org\/2000\/svg" viewBox="0 0 512 512">/u);
  for (const color of ['#0d1117', '#5b9bff', '#f2935c', '#a48bfa', '#2dd4a0']) assert.ok(svg.includes(color), 'icon.svg에 ' + color);
});

test('maskable 아이콘은 배경이 꽉 차고 그림이 가운데 80% 안전 영역(반지름 40% 원) 안에 있다', () => {
  const bytes = readFileSync(publicFile('icons/icon-maskable-512.png'));
  const size = bytes.readUInt32BE(16);
  const idat = [];
  for (let at = 8; at < bytes.length;) {
    const length = bytes.readUInt32BE(at);
    if (bytes.toString('ascii', at + 4, at + 8) === 'IDAT') idat.push(bytes.subarray(at + 8, at + 8 + length));
    at += 12 + length;
  }
  const rows = inflateSync(Buffer.concat(idat));
  const stride = size * 3 + 1;
  let farthest = 0;
  for (let y = 0; y < size; y++) {
    assert.equal(rows[y * stride], 0, '생성 스크립트는 필터 없는 줄만 쓴다');
    for (let x = 0; x < size; x++) {
      const i = y * stride + 1 + x * 3;
      const background = rows[i] === 0x0d && rows[i + 1] === 0x11 && rows[i + 2] === 0x17;
      if ((x === 0 || x === size - 1) && (y === 0 || y === size - 1)) assert.ok(background, '모서리까지 배경색');
      if (!background) farthest = Math.max(farthest, Math.hypot(x + 0.5 - size / 2, y + 0.5 - size / 2));
    }
  }
  assert.ok(farthest > size * 0.25, '그림이 너무 작지 않다');
  assert.ok(farthest <= size * 0.4, `가장 먼 그림 픽셀 ${farthest.toFixed(1)}px ≤ ${size * 0.4}px`);
});

test('index.html 머리에 매니페스트, 애플 터치 아이콘, 앱 제목 링크가 있다', () => {
  const head = readFileSync(publicFile('index.html'), 'utf8').split('</head>')[0];
  assert.match(head, /<link rel="manifest" href="\/manifest\.webmanifest">/u);
  assert.match(head, /<link rel="apple-touch-icon" href="\/icons\/apple-touch-icon\.png">/u);
  assert.match(head, /<meta name="apple-mobile-web-app-title" content="Quorum">/u);
  assert.doesNotMatch(head, /serviceWorker|sw\.js/u, '서비스 워커는 두지 않는다');
});

test('서버는 매니페스트와 아이콘을 200, 맞는 content-type, 파일과 같은 바이트, 보안 헤더로 보낸다', async t => {
  const data = await mkdtemp(join(tmpdir(), 'quorum-pwa-'));
  const env = { ...process.env, PORT: '0', HABLYU_DATA_DIR: data };
  const child = spawn(process.execPath, ['server.js'], { env });
  const exit = once(child, 'exit');
  t.after(async () => {
    child.kill('SIGTERM');
    await exit;
    await rm(data, { recursive: true, force: true });
  });
  const [output] = await once(child.stdout, 'data');
  const base = output.toString().match(/http:\/\/127\.0\.0\.1:\d+/u)[0];
  const expected = {
    'manifest.webmanifest': 'application/manifest+json; charset=utf-8',
    'icons/icon.svg': 'image/svg+xml; charset=utf-8',
    ...Object.fromEntries(Object.keys(pngs).map(path => [path, 'image/png'])),
  };
  for (const [path, type] of Object.entries(expected)) {
    const res = await fetch(base + '/' + path);
    assert.equal(res.status, 200, path);
    assert.equal(res.headers.get('content-type'), type, path);
    assert.equal(res.headers.get('x-content-type-options'), 'nosniff', path);
    assert.equal(res.headers.get('cache-control'), 'no-store', path);
    assert.match(res.headers.get('content-security-policy'), /^default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self';/u, path);
    const body = Buffer.from(await res.arrayBuffer());
    assert.ok(body.equals(readFileSync(publicFile(path))), path + ' 바이트가 파일과 같다');
  }
  const parsed = await (await fetch(base + '/manifest.webmanifest')).json();
  assert.deepEqual(parsed, manifest);
});
