import { isAbsolute, relative, sep } from 'node:path';

export function withinPath(parent, child) {
  const rel = relative(parent, child);
  return rel === '' || (!rel.startsWith('..' + sep) && rel !== '..' && !isAbsolute(rel));
}

export function replyJson(res, status, value) {
  res.writeHead(status, { 'content-type': 'application/json; charset=utf-8', 'cache-control': 'no-store' });
  res.end(JSON.stringify(value));
}

export async function readJsonBody(req, maxBytes, makeError) {
  if (!/^application\/json(?:;|$)/iu.test(req.headers['content-type'] || '')) {
    throw makeError(415, 'JSON 요청이 필요합니다.');
  }
  let size = 0;
  const chunks = [];
  for await (const chunk of req) {
    size += chunk.length;
    if (size > maxBytes) throw makeError(413, '요청이 너무 큽니다.');
    chunks.push(chunk);
  }
  try { return JSON.parse(Buffer.concat(chunks).toString('utf8')); }
  catch { throw makeError(400, '요청 형식을 확인하세요.'); }
}
