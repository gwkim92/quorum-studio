// 워크스페이스 파일 탐색·라인 기반 소스 읽기·심볼 검색·구문/타입 진단(Diagnostics) 유틸리티입니다.
import { execFile } from 'node:child_process';
import { constants } from 'node:fs';
import { access, lstat, open, readdir, realpath } from 'node:fs/promises';
import { extname, isAbsolute, join, relative, sep } from 'node:path';
import { promisify } from 'node:util';
import { listProjectFiles } from './project-changes.js';

const execute = promisify(execFile);
const codeError = (status, message) => Object.assign(Error(message), { status });

const ignoredDirs = new Set(['.git', 'node_modules', '.next', 'dist', 'build', '.cache', 'coverage', '.turbo']);
const searchableExts = new Set(['.js', '.mjs', '.cjs', '.ts', '.tsx', '.jsx', '.py', '.go', '.rs', '.swift', '.css', '.html', '.md', '.json']);
const maxFileBytes = 128 * 1024;

function inFolder(folder, target) {
  const rel = relative(folder, target);
  return rel !== '..' && !rel.startsWith('..' + sep) && !isAbsolute(rel);
}

function isSensitiveEnv(relPath) {
  const base = String(relPath || '').replace(/\\/gu, '/').split('/').at(-1) || '';
  return /^\.env(?:\.|$)/iu.test(base);
}

function cleanRelPath(raw) {
  if (typeof raw !== 'string') return '';
  const trimmed = raw.trim().replace(/\\/gu, '/').replace(/^\/+|\/+$/gu, '');
  if (!trimmed || trimmed === '.') return '';
  if (trimmed.length > 500 || trimmed.includes('\0') || isAbsolute(raw.trim())) {
    throw codeError(400, '경로 형식을 확인하세요.');
  }
  const parts = trimmed.split('/');
  if (parts.some(p => p === '..' || p === '.')) {
    throw codeError(400, '상위 폴더 이동(..)은 허용하지 않습니다.');
  }
  return parts.join('/');
}

async function resolveSafePath(workspace, relPath) {
  if (!workspace) throw codeError(400, '프로젝트 폴더가 지정되지 않았습니다.');
  const project = await realpath(workspace);
  const clean = cleanRelPath(relPath);
  if (isSensitiveEnv(clean)) throw codeError(403, '보안 정책상 .env 파일에는 접근할 수 없습니다.');
  const target = clean ? join(project, clean) : project;
  if (!inFolder(project, target)) throw codeError(403, '프로젝트 폴더 밖 경로는 접근할 수 없습니다.');
  const real = await realpath(target).catch(() => null);
  if (!real || !inFolder(project, real)) throw codeError(403, '프로젝트 폴더 밖 링크는 접근할 수 없습니다.');
  return { project, clean, target, real };
}

export async function getProjectTree(workspace, { dir = '', maxEntries = 200 } = {}) {
  const { project, clean, real } = await resolveSafePath(workspace, dir);
  const info = await lstat(real).catch(() => null);
  if (!info?.isDirectory()) throw codeError(404, '폴더를 찾을 수 없습니다.');

  const dirents = await readdir(real, { withFileTypes: true }).catch(() => []);
  const entries = [];
  for (const item of dirents) {
    if (entries.length >= maxEntries) break;
    if (ignoredDirs.has(item.name) || isSensitiveEnv(item.name)) continue;
    const itemRel = clean ? `${clean}/${item.name}` : item.name;
    const itemReal = await realpath(join(real, item.name)).catch(() => null);
    if (!itemReal || !inFolder(project, itemReal)) continue;
    const st = await lstat(itemReal).catch(() => null);
    if (!st) continue;
    if (st.isDirectory()) entries.push({ name: item.name, path: itemRel, kind: 'dir', size: 0 });
    else if (st.isFile()) entries.push({ name: item.name, path: itemRel, kind: 'file', size: st.size });
  }
  entries.sort((a, b) => (a.kind === b.kind ? a.name.localeCompare(b.name) : a.kind === 'dir' ? -1 : 1));
  return { dir: clean, entries };
}

async function readUtf8Bounded(fileReal, limit = maxFileBytes) {
  const st = await lstat(fileReal).catch(() => null);
  if (!st?.isFile()) throw codeError(404, '파일을 찾을 수 없습니다.');
  if (st.size > limit) throw codeError(413, '파일 크기가 128KB를 초과해 전체를 읽을 수 없습니다.');
  const fh = await open(fileReal, constants.O_RDONLY | constants.O_NOFOLLOW);
  try {
    const buf = Buffer.alloc(st.size);
    const { bytesRead } = await fh.read(buf, 0, st.size, 0);
    const slice = buf.subarray(0, bytesRead);
    if (slice.includes(0)) throw codeError(415, '바이너리 파일은 미리보기를 지원하지 않습니다.');
    return slice.toString('utf8');
  } finally {
    await fh.close();
  }
}

export async function readProjectFile(workspace, filePath, { startLine = 1, endLine = 200 } = {}) {
  if (typeof filePath !== 'string' || !filePath.trim()) throw codeError(400, '읽을 파일 경로를 지정하세요.');
  const { clean, real } = await resolveSafePath(workspace, filePath);
  const text = await readUtf8Bounded(real);
  const allLines = text.split(/\r?\n/u);
  if (allLines.length > 1 && allLines.at(-1) === '') allLines.pop();
  const totalLines = allLines.length;
  const start = Math.max(1, Math.min(Number(startLine) || 1, Math.max(1, totalLines)));
  const maxSpan = 250;
  const end = Math.max(start, Math.min(Number(endLine) || start + 199, start + maxSpan - 1, totalLines));
  const lines = [];
  for (let i = start; i <= end; i += 1) {
    lines.push({ num: i, text: allLines[i - 1] ?? '' });
  }
  return { path: clean, totalLines, startLine: start, endLine: end, lines, truncated: end < totalLines };
}

function matchSymbolName(lineText) {
  const trimmed = lineText.trim();
  const jsMatch = /^(?:export\s+(?:default\s+)?)?(?:async\s+)?function\s+([A-Za-z_$][\w$]*)/u.exec(trimmed)
    || /^(?:export\s+)?class\s+([A-Za-z_$][\w$]*)/u.exec(trimmed)
    || /^(?:export\s+)?(?:const|let|var)\s+([A-Za-z_$][\w$]*)\s*=\s*(?:async\s*)?(?:\([^)]*\)\s*=>|[A-Za-z_$][\w$]*\s*=>|function\b)/u.exec(trimmed)
    || /^(?:export\s+)?(?:interface|type|enum)\s+([A-Za-z_$][\w$]*)/u.exec(trimmed);
  if (jsMatch) return jsMatch[1];
  const pyMatch = /^(?:async\s+)?def\s+([A-Za-z_]\w*)|^class\s+([A-Za-z_]\w*)/u.exec(trimmed);
  if (pyMatch) return pyMatch[1] || pyMatch[2];
  const goMatch = /^func\s+(?:\([^)]*\)\s*)?([A-Za-z_]\w*)|^type\s+([A-Za-z_]\w*)\s+(?:struct|interface)/u.exec(trimmed);
  if (goMatch) return goMatch[1] || goMatch[2];
  const rsMatch = /^(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+([A-Za-z_]\w*)|^(?:pub\s+)?(?:struct|enum|trait)\s+([A-Za-z_]\w*)/u.exec(trimmed);
  if (rsMatch) return rsMatch[1] || rsMatch[2];
  const swMatch = /^(?:(?:public|private|internal|fileprivate|open)\s+)?(?:func|class|struct|enum|protocol)\s+([A-Za-z_]\w*)/u.exec(trimmed);
  if (swMatch) return swMatch[1];
  return '';
}

export async function searchProjectSymbols(workspace, query = '', { limit = 40 } = {}) {
  if (!workspace) throw codeError(400, '프로젝트 폴더가 지정되지 않았습니다.');
  const project = await realpath(workspace);
  const q = String(query || '').normalize('NFC').trim().toLowerCase();
  const maxMatches = Math.min(Math.max(1, Number(limit) || 40), 100);
  const files = (await listProjectFiles(project, '', { limit: 400 })).filter(f => {
    const parts = f.split('/');
    if (parts.some(p => ignoredDirs.has(p)) || isSensitiveEnv(f)) return false;
    return searchableExts.has(extname(f).toLowerCase());
  }).slice(0, 400);

  const symbolMatches = [];
  const textMatches = [];
  for (const relPath of files) {
    if (symbolMatches.length >= maxMatches && (!q || textMatches.length >= maxMatches)) break;
    const real = await realpath(join(project, relPath)).catch(() => null);
    if (!real || !inFolder(project, real)) continue;
    let text;
    try { text = await readUtf8Bounded(real); } catch { continue; }
    const lines = text.split(/\r?\n/u);
    for (let i = 0; i < lines.length; i += 1) {
      const lineText = lines[i];
      if (!lineText.trim()) continue;
      const sym = matchSymbolName(lineText);
      if (sym && (!q || sym.toLowerCase().includes(q))) {
        if (symbolMatches.length < maxMatches) {
          symbolMatches.push({ path: relPath, line: i + 1, kind: 'symbol', name: sym, preview: lineText.trim().slice(0, 140) });
        }
        continue;
      }
      if (q && textMatches.length < maxMatches && lineText.toLowerCase().includes(q)) {
        textMatches.push({ path: relPath, line: i + 1, kind: 'text', name: '', preview: lineText.trim().slice(0, 140) });
      }
    }
  }
  const matches = [...symbolMatches, ...textMatches].slice(0, maxMatches);
  return { query: String(query || '').trim(), matches };
}

async function runPool(items, worker, concurrency = 8) {
  let index = 0;
  await Promise.all(Array.from({ length: Math.min(concurrency, items.length) }, async () => {
    while (index < items.length) {
      const i = index++;
      await worker(items[i]);
    }
  }));
}

export async function runProjectDiagnostics(workspace, { signal } = {}) {
  if (!workspace) throw codeError(400, '프로젝트 폴더가 지정되지 않았습니다.');
  const project = await realpath(workspace);

  const tsconfigPath = join(project, 'tsconfig.json');
  const hasTsconfig = await access(tsconfigPath, constants.R_OK).then(() => true, () => false);
  if (hasTsconfig) {
    try {
      await execute('npx', ['--no-install', 'tsc', '--noEmit', '--pretty', 'false'], {
        cwd: project, timeout: 15000, maxBuffer: 512_000, signal,
      });
      return { tool: 'tsc', ok: true, count: 0, checkedFiles: 1, diagnostics: [] };
    } catch (error) {
      const output = `${error.stdout || ''}\n${error.stderr || ''}`;
      if (!error.killed && !/not found|ENOENT|could not determine executable/iu.test(output)) {
        const diagnostics = [];
        for (const line of output.split(/\r?\n/u)) {
          const m = /^(.+?)\((\d+),(\d+)\):\s*(error|warning)\s+(TS\d+:\s*.+)$/u.exec(line.trim());
          if (!m) continue;
          const rel = isAbsolute(m[1]) ? relative(project, m[1]).replace(/\\/gu, '/') : m[1].replace(/\\/gu, '/');
          diagnostics.push({ file: rel, line: Number(m[2]), column: Number(m[3]), severity: m[4], message: m[5].slice(0, 240) });
          if (diagnostics.length >= 60) break;
        }
        if (diagnostics.length) {
          return { tool: 'tsc', ok: false, count: diagnostics.length, checkedFiles: 1, diagnostics };
        }
      }
    }
  }

  const jsFiles = (await listProjectFiles(project, '', { limit: 400 })).filter(f => {
    const parts = f.split('/');
    if (parts.some(p => ignoredDirs.has(p)) || isSensitiveEnv(f)) return false;
    return ['.js', '.mjs'].includes(extname(f).toLowerCase());
  }).slice(0, 80);

  const diagnostics = [];
  await runPool(jsFiles, async relPath => {
    if (signal?.aborted || diagnostics.length >= 40) return;
    const full = join(project, relPath);
    try {
      await execute(process.execPath, ['--check', full], { cwd: project, timeout: 5000, maxBuffer: 64_000, signal });
    } catch (error) {
      const stderr = String(error.stderr || error.message || '');
      const lineMatch = /:(\d+)\r?\n/u.exec(stderr);
      const errLine = stderr.split(/\r?\n/u).find(l => /SyntaxError:|Error:/u.test(l)) || stderr.split(/\r?\n/u).find(l => l.trim()) || '구문 오류';
      diagnostics.push({
        file: relPath,
        line: lineMatch ? Number(lineMatch[1]) : 1,
        column: 1,
        severity: 'error',
        message: errLine.trim().slice(0, 240),
      });
    }
  }, 8);

  diagnostics.sort((a, b) => a.file.localeCompare(b.file) || a.line - b.line);
  return { tool: 'node --check', ok: diagnostics.length === 0, count: diagnostics.length, checkedFiles: jsFiles.length, diagnostics };
}
