import { createHash } from 'node:crypto';
import { readdirSync, readFileSync } from 'node:fs';
import { join, relative } from 'node:path';
import { fileURLToPath } from 'node:url';

export const errorWith = (status, message) => Object.assign(Error(message), { status });

export const imageTypes = { 'image/png': 'png', 'image/jpeg': 'jpg', 'image/webp': 'webp', 'image/gif': 'gif' };
export const imageMimeFromExt = { png: 'image/png', jpg: 'image/jpeg', jpeg: 'image/jpeg', webp: 'image/webp', gif: 'image/gif' };
export const attachmentFilePattern = /^[a-f0-9-]{36}\.(?:png|jpg|jpeg|webp|gif)$/iu;

export function videoMime(path, buf) {
  if (buf.length < 16) return;
  if (/\.webm$/iu.test(path)) {
    if (buf.readUInt32BE(0) === 0x1a45dfa3 && buf.includes('webm')) return 'video/webm';
    return;
  }
  if (buf.toString('latin1',4,8) !== 'ftyp' || buf.readUInt32BE(0) < 16 ||
      !/^(?:isom|iso[2-9]|mp4[12]|avc1|M4V |qt  |dash|MSNV)$/u.test(buf.toString('latin1',8,12))) return;
  if (/\.mov$/iu.test(path)) return 'video/quicktime';
  if (/\.(?:mp4|m4v)$/iu.test(path)) return 'video/mp4';
}

export function validImageBuffer(buf, mimeType) {
  if (buf.length < 12 || buf.length > 6 * 1024 * 1024) return false;
  if (mimeType === 'image/png') return buf[0] === 0x89 && buf[1] === 0x50 && buf[2] === 0x4e && buf[3] === 0x47;
  if (mimeType === 'image/jpeg') return buf[0] === 0xff && buf[1] === 0xd8 && buf[2] === 0xff;
  if (mimeType === 'image/gif') return buf.subarray(0, 4).toString('ascii') === 'GIF8';
  if (mimeType === 'image/webp') return buf.subarray(0, 4).toString('ascii') === 'RIFF' && buf.subarray(8, 12).toString('ascii') === 'WEBP';
  return false;
}

export function security(res) {
  res.setHeader('X-Content-Type-Options', 'nosniff');
  res.setHeader('X-Frame-Options', 'DENY');
  res.setHeader('Referrer-Policy', 'no-referrer');
  res.setHeader('Cache-Control', 'no-store');
  res.setHeader('Content-Security-Policy', "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; frame-src http://127.0.0.1:* http://localhost:*; form-action 'self'; frame-ancestors 'none'; object-src 'none'; base-uri 'none'");
}

export function json(res, status, value) {
  res.writeHead(status, { 'content-type': 'application/json; charset=utf-8' });
  res.end(JSON.stringify(value));
}

export function backupDownload(res, name, snapshot) {
  res.writeHead(200, {
    'content-type': 'application/json; charset=utf-8',
    'content-disposition': 'attachment; filename="' + name + '"',
  });
  res.end(snapshot);
}

// Native players use single byte ranges for metadata, playback and seeking.
export function streamVideo(file, req, res, mime, size) {
  const range = req.headers.range;
  const match = /^bytes=(\d*)-(\d*)$/iu.exec(range || '');
  const start = !match ? 0 : match[1] ? Number(match[1]) : Math.max(0,size - Number(match[2]));
  const end = match?.[1] && match[2] ? Math.min(size-1,Number(match[2])) : size-1;
  res.setHeader('Accept-Ranges','bytes');
  if ((range && (!match || (!match[1] && !match[2]))) || start > end || start >= size) {
    file.close().catch(() => {});
    res.writeHead(416,{'Content-Range':'bytes */' + size});
    res.end();
    return;
  }
  if (match) res.setHeader('Content-Range','bytes ' + start + '-' + end + '/' + size);
  res.setHeader('Content-Length',end-start+1);
  streamFileHandle(file,res,mime,{start,end},match ? 206 : 200);
}

export function streamFileHandle(file, res, contentType, slice = {}, status = 200) {
  let closed = false;
  const closeHandle = () => {
    if (closed) return;
    closed = true;
    file.close().catch(() => {});
  };
  res.writeHead(status, { 'content-type': contentType });
  const fileStream = file.createReadStream({ autoClose: true, ...slice });
  fileStream.on('error', () => {
    closeHandle();
    res.destroy();
  });
  fileStream.on('close', closeHandle);
  res.on('close', () => {
    fileStream.destroy();
    closeHandle();
  });
  fileStream.pipe(res);
}

export async function body(req, maxBytes = 48000) {
  if (!/^application\/json(?:;|$)/i.test(req.headers['content-type'] || '')) throw errorWith(415, 'JSON 요청이 필요합니다.');
  let size = 0;
  const chunks = [];
  for await (const chunk of req) {
    size += chunk.length;
    if (size > maxBytes) throw errorWith(413, '요청이 너무 큽니다.');
    chunks.push(chunk);
  }
  let parsed;
  try { parsed = JSON.parse(Buffer.concat(chunks).toString('utf8')); }
  catch { throw errorWith(400, '요청 형식을 확인하세요.'); }
  if (!parsed || Array.isArray(parsed) || typeof parsed !== 'object') throw errorWith(400, '요청 형식을 확인하세요.');
  return parsed;
}

export function createAssetRegistry({ root, publicDir }) {
  function computeAppVersion() {
    const hash = createHash('sha256');
    const walk = dir => {
      const entries = readdirSync(dir, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name));
      for (const entry of entries) {
        const full = join(dir, entry.name);
        if (entry.isDirectory()) walk(full);
        else if (entry.isFile()) {
          hash.update(relative(root, full) + '\n');
          hash.update(readFileSync(full));
        }
      }
    };
    try { hash.update(readFileSync(join(root, 'package.json'))); } catch {}
    try { walk(publicDir); } catch {}
    return hash.digest('hex').slice(0, 12);
  }

  const appVersion = computeAppVersion();
  const versionedIndexHtml = (() => {
    try {
      return readFileSync(join(publicDir, 'index.html'), 'utf8')
        .replace('href="/styles.css"', `href="/styles.css?v=${appVersion}"`)
        .replace('src="/app.js"', `src="/app.js?v=${appVersion}"`);
    } catch {
      return '';
    }
  })();

  const pairingPublicAssets = new Set([
    '/styles.css', '/manifest.webmanifest', '/favicon.ico', '/favicon-16x16.png',
    '/favicon-32x32.png', '/favicon.svg', '/og-image.png',
    '/icons/icon.svg', '/icons/icon-192.png', '/icons/icon-512.png',
    '/icons/icon-maskable-512.png', '/icons/apple-touch-icon.png',
  ]);

  function pairingHtml({ invalid = false } = {}) {
    const errorLine = invalid
      ? '<p class="form-error" role="alert">연결 코드가 만료되었거나 이미 사용되었습니다. 맥에서 새 QR 코드를 생성하세요.</p>'
      : '';
    return `<!doctype html>
<html lang="ko">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="theme-color" content="#0d1117">
  <title>Quorum · 리모트 기기 연결</title>
  <link rel="icon" href="/favicon.ico" sizes="any">
  <link rel="manifest" href="/manifest.webmanifest">
  <link rel="apple-touch-icon" href="/icons/apple-touch-icon.png">
  <link rel="stylesheet" href="/styles.css?v=${appVersion}">
</head>
<body class="pair-body">
  <main class="pair-shell">
    <section class="pair-card" aria-labelledby="pair-title">
      <div class="pair-brand">
        <img src="/icons/icon-192.png" alt="" width="40" height="40">
        <div>
          <h1 id="pair-title">Quorum 리모트 연결</h1>
          <p class="field-hint">한 번 연결하면 앱을 껐다 켜도 재승인 없이 바로 열립니다.</p>
        </div>
      </div>
      ${errorLine}
      <form method="GET" action="/pair" class="pair-form">
        <label for="pair-code">1회용 페어링 코드</label>
        <input id="pair-code" name="code" type="text" required autocomplete="one-time-code" placeholder="맥 화면의 페어링 코드를 입력하세요">
        <button type="submit" class="primary">이 기기 연결하기</button>
      </form>
      <p class="field-hint pair-tip">가장 쉬운 방법: 맥의 Quorum 앱 사이드바 하단 <strong>리모트 접속</strong>에서 QR 코드를 생성해 카메라로 스캔하세요.</p>
    </section>
  </main>
</body>
</html>`;
  }

  return {
    appVersion,
    versionedIndexHtml,
    pairingPublicAssets,
    pairingHtml,
  };
}
