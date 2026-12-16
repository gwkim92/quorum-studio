// 안전한 Git 커밋·브랜치 상태 조회·GitHub PR 생성(gh CLI) 유틸리티입니다.
import { executeTool as execute } from './tool-runtime.js';
import { realpath } from 'node:fs/promises';
import { isAbsolute, join, relative, sep } from 'node:path';
import { maskSecret } from './gh-accounts.js';
import { stageGitPaths } from './git-staging.js';

const gitEnv = Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith('GIT_')));
Object.assign(gitEnv, { GIT_OPTIONAL_LOCKS: '0', GIT_TERMINAL_PROMPT: '0', GIT_LITERAL_PATHSPECS: '1', LC_ALL: 'C' });

const wfError = (status, message) => Object.assign(Error(message), { status });

async function git(folder, ...args) {
  const { stdout } = await execute('git', [
    '--no-optional-locks', '-c', 'core.fsmonitor=false', '-c', 'core.untrackedCache=false', ...args,
  ], { cwd: folder, env: gitEnv, timeout: 12000, maxBuffer: 1_000_000 });
  return stdout;
}

function inFolder(folder, file) {
  const rel = relative(folder, file);
  return rel !== '..' && !rel.startsWith('..' + sep) && !isAbsolute(rel);
}

export function isSensitiveEnvPath(relPath) {
  const base = String(relPath || '').replace(/\\/gu, '/').split('/').at(-1) || '';
  if (base === '.env.example' || base === '.env.sample') return false;
  return /^\.env(?:\.|$)/iu.test(base);
}

let ghCache = { checkedAt: 0, available: false };
async function checkGhAvailable() {
  if (Date.now() - ghCache.checkedAt < 60_000) return ghCache.available;
  try {
    await execute('gh', ['--version'], { timeout: 2500 });
    ghCache = { checkedAt: Date.now(), available: true };
  } catch {
    ghCache = { checkedAt: Date.now(), available: false };
  }
  return ghCache.available;
}

async function resolveGitContext(workspace) {
  if (!workspace) return null;
  const project = await realpath(workspace).catch(() => null);
  if (!project) return null;
  const topRaw = await git(project, 'rev-parse', '--show-toplevel').catch(() => '');
  if (!topRaw.trim()) return null;
  const top = await realpath(topRaw.trim()).catch(() => null);
  if (!top || !inFolder(top, project)) return null;
  return { project, top };
}

export async function getGitWorkflowStatus(workspace) {
  const ctx = await resolveGitContext(workspace);
  if (!ctx) {
    return {
      isGit: false, branch: '', defaultBranch: '', hasChanges: false, files: [],
      skippedSensitive: 0, hasRemote: false, aheadCount: 0, ghAvailable: false,
    };
  }
  const { project, top } = ctx;
  const [branchRaw, rawStatus, remotesRaw, remoteHeadRaw, ghAvailable] = await Promise.all([
    git(top, 'rev-parse', '--abbrev-ref', 'HEAD').catch(() => ''),
    git(project, 'status', '--porcelain=v1', '-z', '--untracked-files=all', '--no-renames', '--', '.').catch(() => ''),
    git(top, 'remote').catch(() => ''),
    git(top, 'symbolic-ref', 'refs/remotes/origin/HEAD').catch(() => ''),
    checkGhAvailable(),
  ]);
  const branch = branchRaw.trim();
  const defaultBranch = remoteHeadRaw.trim().replace(/^refs\/remotes\/origin\//u, '') || 'main';
  const hasRemote = Boolean(remotesRaw.trim());
  const files = [];
  const staged = [];
  const unstaged = [];
  const untracked = [];
  let skippedSensitive = 0;
  for (const item of rawStatus.split('\0').filter(Boolean)) {
    if (item.length < 4) continue;
    const xy = item.slice(0, 2);
    const status = xy.trim() || 'M';
    const topRel = item.slice(3);
    if (!inFolder(project, join(top, topRel))) continue;
    if (isSensitiveEnvPath(topRel)) {
      skippedSensitive += 1;
      continue;
    }
    const path = relative(project, join(top, topRel)).replace(/\\/gu, '/');
    files.push({ status, path });
    if (xy === '??') {
      untracked.push(path);
    } else {
      if (xy[0] !== ' ' && xy[0] !== '?') staged.push(path);
      if (xy[1] !== ' ' && xy[1] !== '?') unstaged.push(path);
    }
  }
  let aheadCount = 0;
  if (branch && branch !== 'HEAD') {
    const upstream = await git(top, 'rev-parse', '--abbrev-ref', '@{u}').then(s => s.trim(), () => '');
    const compareRef = upstream || (defaultBranch && branch !== defaultBranch ? defaultBranch : '');
    if (compareRef) {
      aheadCount = Number((await git(top, 'rev-list', '--count', `${compareRef}..HEAD`).catch(() => '0')).trim()) || 0;
    }
  }
  return {
    isGit: true,
    branch,
    defaultBranch,
    hasChanges: files.length > 0,
    files,
    staged,
    unstaged,
    untracked,
    stagedCount: staged.length,
    unstagedCount: unstaged.length,
    untrackedCount: untracked.length,
    skippedSensitive,
    hasRemote,
    aheadCount,
    ghAvailable,
  };
}

export async function generateCommitDraft(workspace) {
  const status = await getGitWorkflowStatus(workspace);
  if (!status.isGit) return { message: '', title: '', body: '' };
  const fileNames = status.files.map(f => f.path);
  const baseNames = fileNames.slice(0, 3).map(p => p.split('/').at(-1));
  let message = '';
  if (fileNames.length === 1) {
    message = `Update ${fileNames[0]}`;
  } else if (fileNames.length > 1) {
    const extra = fileNames.length > 3 ? ` (+${fileNames.length - 3} more)` : '';
    message = `Update ${baseNames.join(', ')}${extra}`;
  } else if (status.branch && status.branch !== 'HEAD') {
    message = `Changes on ${status.branch}`;
  }
  let body = '';
  if (fileNames.length) {
    body = 'Changed files:\n' + fileNames.slice(0, 15).map(p => `- ${p}`).join('\n');
  } else {
    const ctx = await resolveGitContext(workspace);
    if (ctx && status.branch && status.defaultBranch && status.branch !== status.defaultBranch) {
      const log = await git(ctx.top, 'log', '--oneline', '-n', '10', `${status.defaultBranch}..HEAD`).catch(() => '');
      if (log.trim()) body = 'Commits:\n' + log.trim().split(/\r?\n/u).map(l => `- ${l}`).join('\n');
    }
  }
  return { message, title: message, body };
}

export async function createSafeCommit(workspace, { message, files } = {}) {
  const ctx = await resolveGitContext(workspace);
  if (!ctx) throw wfError(400, 'Git 저장소 안에서만 커밋할 수 있습니다.');
  const { project, top } = ctx;
  const cleanMsg = typeof message === 'string' ? message.replace(/\0/gu, '').replace(/\r\n/gu, '\n').trim() : '';
  if (!cleanMsg || cleanMsg.length > 500) {
    throw wfError(400, '커밋 메시지를 1자 이상, 500자 이하로 입력하세요.');
  }

  const rawStatus = await git(project, 'status', '--porcelain=v1', '-z', '--untracked-files=all', '--no-renames', '--', '.');
  const dirtyByProjRel = new Map();
  const dirtyByTopRel = new Map();
  const additions = new Set();
  const deletedFromIndex = new Set();
  for (const item of rawStatus.split('\0').filter(Boolean)) {
    if (item.length < 4) continue;
    const topRel = item.slice(3);
    if (!inFolder(project, join(top, topRel)) || isSensitiveEnvPath(topRel)) continue;
    if (item.startsWith('?? ')) additions.add(topRel);
    if (item.startsWith('D  ')) deletedFromIndex.add(topRel);
    const projRel = relative(project, join(top, topRel)).replace(/\\/gu, '/');
    dirtyByProjRel.set(projRel, topRel);
    dirtyByTopRel.set(topRel.replace(/\\/gu, '/'), topRel);
  }

  let toStage = [...dirtyByTopRel.values()];
  if (Array.isArray(files)) {
    const selected = [];
    for (const raw of files) {
      if (typeof raw !== 'string' || !raw.trim() || raw.includes('\0') || isAbsolute(raw)) {
        throw wfError(400, '커밋할 파일 경로를 확인하세요.');
      }
      const norm = raw.trim().replace(/\\/gu, '/');
      if (norm === '..' || norm.startsWith('../') || norm.includes('/../') || isSensitiveEnvPath(norm)) {
        throw wfError(403, `보안 정책상 선택할 수 없는 파일입니다: ${norm}`);
      }
      const match = dirtyByProjRel.get(norm) || dirtyByTopRel.get(norm);
      if (match) selected.push(match);
    }
    toStage = [...new Set(selected)];
  }

  if (!toStage.length) {
    throw wfError(400, '커밋할 변경 파일이 없습니다(.env 비밀 파일은 자동 제외됩니다).');
  }

  await stageGitPaths(toStage, additions, (flag, paths) => git(top, 'add', flag, '--', ...paths), deletedFromIndex);
  const staged = (await git(top, 'diff', '--cached', '--name-only', '--', ...toStage)).trim();
  if (!staged) throw wfError(400, '스테이징된 변경이 없습니다.');

  try {
    await git(top, 'commit', '-m', cleanMsg, '--only', '--', ...toStage);
  } catch (error) {
    const errText = `${error.stderr || ''}\n${error.message || ''}`;
    if (/Author identity unknown|Please tell me who you are|user\.name|user\.email/iu.test(errText)) {
      throw wfError(400, 'Git 사용자 정보(user.name, user.email)를 먼저 설정하세요.');
    }
    throw wfError(500, `Git 커밋에 실패했습니다: ${(error.stderr || error.message || '').trim().slice(0, 200)}`);
  }

  const [shaRaw, branchRaw] = await Promise.all([
    git(top, 'rev-parse', '--short', 'HEAD'),
    git(top, 'rev-parse', '--abbrev-ref', 'HEAD'),
  ]);
  return {
    committed: true,
    sha: shaRaw.trim(),
    branch: branchRaw.trim(),
    message: cleanMsg,
    filesCommitted: toStage,
  };
}

export async function createGitHubPr(workspace, { title, body = '', base, draft = false, push = true, ghToken = '' } = {}) {
  const ctx = await resolveGitContext(workspace);
  if (!ctx) throw wfError(400, 'Git 저장소 안에서만 PR을 생성할 수 있습니다.');
  const { top } = ctx;
  const cleanTitle = typeof title === 'string' ? title.replace(/[\r\n\0]+/gu, ' ').trim() : '';
  if (!cleanTitle || cleanTitle.length > 160) throw wfError(400, 'PR 제목을 1자 이상, 160자 이하로 입력하세요.');
  const cleanBody = typeof body === 'string' ? body.replace(/\0/gu, '').trim().slice(0, 8000) : '';
  if (base !== undefined && base !== '') {
    if (typeof base !== 'string' || base.startsWith('-') || !/^[a-zA-Z0-9._/-]{1,120}$/u.test(base)) {
      throw wfError(400, '대상(base) 브랜치 이름을 확인하세요.');
    }
  }

  const branch = (await git(top, 'rev-parse', '--abbrev-ref', 'HEAD').catch(() => '')).trim();
  if (!branch || branch === 'HEAD') throw wfError(409, 'detached HEAD 상태에서는 PR을 생성할 수 없습니다.');
  if (branch === 'main' || branch === 'master') {
    throw wfError(409, `${branch} 브랜치에서는 직접 PR을 생성할 수 없습니다. 작업 브랜치를 만든 뒤 시도하세요.`);
  }

  const cleanToken = typeof ghToken === 'string' && !/[\r\n\0]/u.test(ghToken) ? ghToken.trim() : '';
  const ghExecEnv = cleanToken ? { ...process.env, GH_TOKEN: cleanToken } : process.env;
  const ghOk = await execute('gh', ['--version'], { env: ghExecEnv, timeout: 2500 }).then(() => true, () => false);
  if (!ghOk) throw wfError(503, 'GitHub CLI(gh)가 설치되지 않았거나 사용할 수 없습니다.');

  const remotes = (await git(top, 'remote').catch(() => '')).trim();
  if (!remotes) throw wfError(400, '원격 저장소(remote)가 설정되지 않았습니다.');

  if (push) {
    try {
      await execute('git', ['push', '-u', 'origin', branch], { cwd: top, env: gitEnv, timeout: 25000, maxBuffer: 1_000_000 });
    } catch (error) {
      throw wfError(502, maskSecret(`브랜치 푸시에 실패했습니다: ${(error.stderr || error.message || '').trim().slice(0, 200)}`, [cleanToken]));
    }
  }

  const ghArgs = ['pr', 'create', '--title', cleanTitle, '--body', cleanBody || ' '];
  if (base) ghArgs.push('--base', base);
  if (draft) ghArgs.push('--draft');

  try {
    const { stdout } = await execute('gh', ghArgs, { cwd: top, env: ghExecEnv, timeout: 25000, maxBuffer: 500_000 });
    const url = stdout.trim().split(/\r?\n/u).findLast(l => /^https?:\/\//u.test(l.trim()))?.trim() || stdout.trim();
    return { url, branch, title: cleanTitle, draft: Boolean(draft) };
  } catch (error) {
    throw wfError(502, maskSecret(`GitHub PR 생성에 실패했습니다: ${(error.stderr || error.message || '').trim().slice(0, 240)}`, [cleanToken]));
  }
}
