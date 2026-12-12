import { open, realpath, lstat } from 'node:fs/promises';
import { constants } from 'node:fs';
import { join } from 'node:path';
import { createHash } from 'node:crypto';

export function outputPaths(input) {
  const paths = typeof input === 'string' ? input.split(/\r?\n/u).map(p => p.trim()).filter(Boolean) : input ?? [];
  if (!Array.isArray(paths) || paths.length > 16 || paths.some(path => typeof path !== 'string' || path.length > 320 ||
    /[\x00-\x1f\\:]/u.test(path) || path.split('/').some(s => !s || s === '.' || s === '..' ||
    /^(?:\.git|\.quorum|\.env(?:\..*)?|\.ssh|\.aws)$/iu.test(s)))) {
    throw Object.assign(Error('결과물은 프로젝트 내부의 상대 파일 경로를 한 줄에 하나씩 최대 16개 입력하세요.'), {status:400});
  }
  return [...new Set(paths)];
}

async function inspect(root, path, signal) {
  const file = join(root, path);
  let handle;
  try {
    if (await realpath(file) !== file || !(await lstat(file)).isFile()) return {path, error:'일반 파일 필요'};
    handle = await open(file, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
    const before = await handle.stat();
    if (!before.isFile() || !before.size) return {path, error:'빈 파일 또는 일반 파일 아님'};
    const hash = createHash('sha256');
    const json = /\.json$/iu.test(path);
    if (json && before.size > 16 * 1024 * 1024) return {path,error:'JSON 검사 크기 초과 (16 MB)'};
    const chunks = [];
    for await (const chunk of handle.createReadStream({ autoClose: false, signal })) {
      hash.update(chunk);
      if (json) chunks.push(chunk);
    }
    const after = await handle.stat();
    if (before.size !== after.size || before.mtimeMs !== after.mtimeMs || (await lstat(file)).ino !== after.ino)
      return {path, error:'검사 중 파일 변경'};
    if (json) {
      try { JSON.parse(Buffer.concat(chunks).toString('utf8').replace(/^\uFEFF/u,'')); }
      catch { return {path,error:'JSON 문법 오류'}; }
    }
    return {path, bytes: before.size, sha256: hash.digest('hex')};
  } catch (error) {
    signal?.throwIfAborted();
    return {path, error:error.code === 'ENOENT' ? '파일 누락' : '읽기 실패'};
  } finally { await handle?.close(); }
}

export async function checkOutputs(workspace, paths, signal) {
  const root = await realpath(workspace);
  const files = [];
  for (const path of outputPaths(paths)) {
    signal?.throwIfAborted();
    files.push(await inspect(root, path, signal));
  }
  return { ok: files.length > 0 && files.every(f => !f.error), files, at: new Date().toISOString() };
}

export function describeOutputs(report) {
  return report.files.map(f => f.path + ' · ' + (f.error || f.bytes + ' bytes · SHA-256 ' + f.sha256)).join('\n');
}
