// 턴별 Git 체크포인트 생성·롤백과 작업 사본(worktree) 충돌 검사·병합 유틸리티입니다.
import { execFile } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { realpath, rm } from 'node:fs/promises';
import { dirname, isAbsolute, join, relative, sep } from 'node:path';
import { promisify } from 'node:util';
import { isRegisteredWorktree } from './project-changes.js';

const execute = promisify(execFile);
const gitEnvironment = Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith('GIT_')));
Object.assign(gitEnvironment, { GIT_OPTIONAL_LOCKS: '0', GIT_TERMINAL_PROMPT: '0', GIT_LITERAL_PATHSPECS: '1', LC_ALL: 'C' });

const checkpointError = (status, message) => Object.assign(Error(message), { status });

async function git(folder, ...args) {
  const { stdout } = await execute('git', [
    '--no-optional-locks', '-c', 'core.fsmonitor=false', '-c', 'core.untrackedCache=false', ...args,
  ], { cwd: folder, env: gitEnvironment, timeout: 8000, maxBuffer: 1_000_000 });
  return stdout;
}

function inFolder(folder, file) {
  const path = relative(folder, file);
  return path !== '..' && !path.startsWith('..' + sep) && !isAbsolute(path);
}

function isSensitiveEnv(relPath) {
  const base = relPath.replace(/\\/gu, '/').split('/').at(-1) || '';
  return /^\.env(?:\.|$)/iu.test(base);
}

export async function createCheckpoint(workspace, label = '') {
  if (!workspace) return null;
  const project = await realpath(workspace);
  const top = await realpath((await git(project, 'rev-parse', '--show-toplevel')).trim());
  if (!inFolder(top, project)) return null;
  const head = (await git(project, 'rev-parse', '--verify', 'HEAD')).trim();
  const rawUntracked = await git(project, 'ls-files', '--others', '--exclude-standard', '-z', '--', '.');
  const preexistingUntracked = rawUntracked.split('\0').filter(Boolean).slice(0, 500);
  const stashHash = (await git(project, 'stash', 'create')).trim();
  const id = randomBytes(6).toString('hex');
  let ref = null;
  let tree = head;
  let hadDirty = false;
  if (stashHash) {
    ref = `refs/quorum/checkpoints/${id}`;
    await git(top, 'update-ref', ref, stashHash);
    tree = stashHash;
    hadDirty = true;
  }
  return {
    id,
    head,
    tree,
    ...(ref && { ref }),
    hadDirty,
    preexistingUntracked,
    createdAt: new Date().toISOString(),
    label: String(label || '').slice(0, 80),
  };
}

export async function rollbackCheckpoint(workspace, checkpoint) {
  if (!workspace || !checkpoint?.head || !checkpoint?.tree) {
    throw checkpointError(400, '되돌릴 체크포인트 정보가 없습니다.');
  }
  const project = await realpath(workspace);
  const top = await realpath((await git(project, 'rev-parse', '--show-toplevel')).trim());
  if (!inFolder(top, project)) throw checkpointError(400, 'Git 저장소 안에서만 체크포인트를 복구할 수 있습니다.');

  try {
    await git(top, 'rev-parse', '--verify', `${checkpoint.tree}^{tree}`);
    await git(top, 'rev-parse', '--verify', `${checkpoint.head}^{commit}`);
  } catch {
    throw checkpointError(409, '체크포인트 스냅샷을 찾을 수 없습니다.');
  }

  // 먼저 HEAD를 체크포인트 시점으로 되돌려 인덱스·신규 커밋 파일을 untracked로 풀고, 체크포인트 이후 생긴 파일만 제거합니다.
  await git(project, 'reset', '--mixed', checkpoint.head);
  const keepSet = new Set(Array.isArray(checkpoint.preexistingUntracked) ? checkpoint.preexistingUntracked : []);
  const rawNow = await git(project, 'ls-files', '--others', '--exclude-standard', '-z', '--', '.');
  let removedUntracked = 0;
  for (const relPath of rawNow.split('\0').filter(Boolean)) {
    if (keepSet.has(relPath) || isSensitiveEnv(relPath)) continue;
    const target = join(project, relPath);
    if (!inFolder(project, target)) continue;
    const parentReal = await realpath(dirname(target)).catch(() => '');
    if (!parentReal || !inFolder(project, parentReal)) continue;
    await rm(target, { force: true });
    removedUntracked += 1;
  }

  await git(project, 'checkout', checkpoint.tree, '--', '.');
  if (checkpoint.hadDirty) {
    await git(project, 'reset', '--mixed', checkpoint.head);
  }
  return { rolledBack: true, checkpointId: checkpoint.id, removedUntracked };
}

export async function worktreeMergeStatus(workspace, worktree) {
  if (!workspace || !worktree) throw checkpointError(400, '작업 사본 경로를 확인하세요.');
  const project = await realpath(workspace);
  const wt = await realpath(worktree);
  if (project === wt) throw checkpointError(400, '메인 작업 폴더가 아닌 별도 작업 사본을 선택하세요.');
  if (!await isRegisteredWorktree(project, wt)) {
    throw checkpointError(400, '이 프로젝트에 등록된 Git 작업 사본이 아닙니다.');
  }

  const [mainBranchRaw, wtBranchRaw, mainStatus, wtStatus] = await Promise.all([
    git(project, 'rev-parse', '--abbrev-ref', 'HEAD'),
    git(wt, 'rev-parse', '--abbrev-ref', 'HEAD'),
    git(project, 'status', '--porcelain=v1'),
    git(wt, 'status', '--porcelain=v1'),
  ]);
  const mainBranch = mainBranchRaw.trim();
  const worktreeBranch = wtBranchRaw.trim();
  const dirtyMain = Boolean(mainStatus.trim());
  const dirtyWorktree = Boolean(wtStatus.trim());
  const validBranches = Boolean(mainBranch && mainBranch !== 'HEAD' && worktreeBranch && worktreeBranch !== 'HEAD');
  const aheadCount = validBranches
    ? Number((await git(project, 'rev-list', '--count', `${mainBranch}..${worktreeBranch}`).catch(() => '0')).trim()) || 0
    : 0;

  let conflicts = [];
  if (validBranches && aheadCount > 0) {
    try {
      await git(project, 'merge-tree', '--write-tree', mainBranch, worktreeBranch);
    } catch (err) {
      const output = `${err.stdout || ''}\n${err.stderr || ''}`;
      const matched = [...output.matchAll(/^CONFLICT \([^)]+\): [^\n]*?\bin (.+)$/gmu)].map(m => m[1].trim());
      conflicts = [...new Set(matched)];
      if (!conflicts.length) conflicts = ['(충돌 파일 확인 필요)'];
    }
  }

  const canMerge = validBranches && !dirtyMain && !dirtyWorktree && aheadCount > 0 && conflicts.length === 0;
  return { mainBranch, worktreeBranch, aheadCount, dirtyMain, dirtyWorktree, conflicts, canMerge };
}

export async function mergeWorktree(workspace, worktree) {
  const status = await worktreeMergeStatus(workspace, worktree);
  if (!status.worktreeBranch || status.worktreeBranch === 'HEAD' || status.mainBranch === 'HEAD') {
    throw checkpointError(409, 'detached HEAD 상태에서는 브랜치를 병합할 수 없습니다.');
  }
  if (status.dirtyMain) throw checkpointError(409, '메인 작업 폴더에 커밋되지 않은 변경이 있어 먼저 정리해야 병합할 수 있습니다.');
  if (status.dirtyWorktree) throw checkpointError(409, '작업 사본에 커밋되지 않은 변경이 있어 먼저 커밋해야 병합할 수 있습니다.');
  if (status.aheadCount === 0) throw checkpointError(409, '작업 사본에 새로 커밋된 변경이 없습니다.');
  if (status.conflicts.length > 0) {
    throw checkpointError(409, `충돌 파일이 있어 자동 병합할 수 없습니다: ${status.conflicts.join(', ')}`);
  }

  const project = await realpath(workspace);
  try {
    await git(project, 'merge', '--no-edit', status.worktreeBranch);
    return { merged: true, branch: status.worktreeBranch, into: status.mainBranch, aheadCount: status.aheadCount };
  } catch (error) {
    await git(project, 'merge', '--abort').catch(() => {});
    throw checkpointError(409, `병합 중 충돌 또는 오류가 발생했습니다: ${error.stderr || error.message}`);
  }
}
