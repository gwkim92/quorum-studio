// 턴별 Git 체크포인트 생성·롤백과 작업 사본(worktree) 충돌 검사·병합 유틸리티입니다.
import { executeTool as execute } from './tool-runtime.js';
import { randomBytes } from 'node:crypto';
import { access, realpath, rm, symlink, writeFile } from 'node:fs/promises';
import { constants } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, isAbsolute, join, relative, sep } from 'node:path';
import { isRegisteredWorktree } from './project-changes.js';
import { stageGitPaths } from './git-staging.js';

const gitEnvironment = Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith('GIT_')));
Object.assign(gitEnvironment, { GIT_OPTIONAL_LOCKS: '0', GIT_TERMINAL_PROMPT: '0', GIT_LITERAL_PATHSPECS: '1', LC_ALL: 'C' });

const checkpointError = (status, message) => Object.assign(Error(message), { status });

async function runGit(folder, args, { timeout = 8000, signal } = {}) {
  const { stdout } = await execute('git', [
    '--no-optional-locks', '-c', 'core.fsmonitor=false', '-c', 'core.untrackedCache=false', ...args,
  ], { cwd: folder, env: gitEnvironment, timeout, signal, maxBuffer: 1_000_000 });
  return stdout;
}

function git(folder, ...args) {
  return runGit(folder, args);
}

// Unity 프로젝트는 체크아웃 한 번에 수 GB를 쓸 수 있습니다. 단순 조회의 제한 시간은 유지합니다.
const checkoutTimeout = 180_000;
function checkoutFailure(error) {
  const detail = String(error.stderr || '');
  if (error.killed) return 'Git 작업 사본 생성이 제한 시간(180초)을 넘겼습니다.';
  if (/no space left on device|disk quota exceeded/iu.test(detail)) return 'Git 작업 사본을 만들 디스크 공간이 부족합니다.';
  if (/permission denied|operation not permitted/iu.test(detail)) return 'Git 작업 사본을 만들 폴더의 쓰기 권한을 확인하세요.';
  if (/git-lfs|smudge filter/iu.test(detail)) return 'Git LFS 파일을 내려받지 못했습니다. Git LFS 설치와 저장소 접근 권한을 확인하세요.';
  return 'Git 작업 사본을 만들지 못했습니다. 디스크 공간과 저장소 상태를 확인하세요.';
}

function inFolder(folder, file) {
  const path = relative(folder, file);
  return path !== '..' && !path.startsWith('..' + sep) && !isAbsolute(path);
}

function isSensitiveEnv(relPath) {
  const base = relPath.replace(/\\/gu, '/').split('/').at(-1) || '';
  return /^\.env(?:\.|$)/iu.test(base);
}

export async function pruneCheckpoints(top, keep = 20) {
  if (!top) return 0;
  const raw = await git(top, 'for-each-ref', '--sort=-committerdate', '--format=%(refname)', 'refs/quorum/checkpoints').catch(() => '');
  const refs = raw.split(/\r?\n/u).map(s => s.trim()).filter(Boolean);
  let removed = 0;
  for (const ref of refs.slice(Math.max(0, keep))) {
    await git(top, 'update-ref', '-d', ref).catch(() => {});
    removed += 1;
  }
  return removed;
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
    pruneCheckpoints(top, 20).catch(() => {});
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

  // 먼저 HEAD(하위 폴더 워크스페이스면 해당 범위)를 되돌려 신규 파일·커밋을 untracked로 풀고, 체크포인트 이후 생긴 파일만 제거합니다.
  const resetArgs = project === top ? ['reset', '--mixed', checkpoint.head] : ['reset', '--mixed', checkpoint.head, '--', '.'];
  await git(project, ...resetArgs);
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
    // 체크포인트 직전 이미 삭제 상태였던 추적 파일도 다시 지워 원래 작업 트리와 맞춥니다.
    const deletedRaw = await git(project, 'diff', '--name-only', '--diff-filter=D', '-z', checkpoint.head, checkpoint.tree, '--', '.').catch(() => '');
    for (const relPath of deletedRaw.split('\0').filter(Boolean)) {
      if (isSensitiveEnv(relPath)) continue;
      const target = join(project, relPath);
      if (!inFolder(project, target)) continue;
      const parentReal = await realpath(dirname(target)).catch(() => '');
      if (!parentReal || !inFolder(project, parentReal)) continue;
      await rm(target, { force: true }).catch(() => {});
    }
    await git(project, ...resetArgs);
  }
  return { rolledBack: true, checkpointId: checkpoint.id, removedUntracked };
}

export async function worktreeMergeStatus(workspace, worktree) {
  if (!workspace || !worktree) throw checkpointError(400, '작업 사본 경로를 확인하세요.');
  const project = await realpath(workspace);
  const wt = await realpath(worktree);
  const mainTop = await realpath((await git(project, 'rev-parse', '--show-toplevel')).trim());
  const wtTop = await realpath((await git(wt, 'rev-parse', '--show-toplevel')).trim());
  if (wtTop === mainTop) throw checkpointError(400, '메인 작업 폴더가 아닌 별도 작업 사본을 선택하세요.');
  if (!inFolder(wtTop, wt) || !await isRegisteredWorktree(mainTop, wtTop)) {
    throw checkpointError(400, '이 프로젝트에 등록된 Git 작업 사본이 아닙니다.');
  }

  const [mainBranchRaw, wtBranchRaw, mainStatus, wtStatus] = await Promise.all([
    git(mainTop, 'rev-parse', '--abbrev-ref', 'HEAD'),
    git(wtTop, 'rev-parse', '--abbrev-ref', 'HEAD'),
    git(mainTop, 'status', '--porcelain=v1', '--untracked-files=no'),
    git(wtTop, 'status', '--porcelain=v1'),
  ]);
  const mainBranch = mainBranchRaw.trim();
  const worktreeBranch = wtBranchRaw.trim();
  const dirtyMain = Boolean(mainStatus.trim());
  const dirtyWorktree = Boolean(wtStatus.trim());
  const validBranches = Boolean(mainBranch && mainBranch !== 'HEAD' && worktreeBranch && worktreeBranch !== 'HEAD');
  const aheadCount = validBranches
    ? Number((await git(mainTop, 'rev-list', '--count', `${mainBranch}..${worktreeBranch}`).catch(() => '0')).trim()) || 0
    : 0;

  let conflicts = [];
  if (validBranches && aheadCount > 0) {
    try {
      await git(mainTop, 'merge-tree', '--write-tree', mainBranch, worktreeBranch);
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

export async function worktreeHasChanges(workspace, worktree, baseCommit = '') {
  if (!workspace || !worktree) return false;
  try {
    const wt = await realpath(worktree).catch(() => worktree);
    const wtTop = await realpath((await git(wt, 'rev-parse', '--show-toplevel')).trim());
    const dirty = (await git(wtTop, 'status', '--porcelain=v1')).trim();
    if (dirty) return true;
    const cleanBase = typeof baseCommit === 'string' ? baseCommit.trim() : '';
    if (cleanBase) {
      const changed = await git(wtTop, 'diff', '--name-only', '-z', cleanBase, 'HEAD').catch(() => '');
      return Boolean(changed.split('\0').filter(Boolean).length);
    }
    const status = await worktreeMergeStatus(workspace, wtTop).catch(() => null);
    return Boolean(status && (status.aheadCount > 0 || status.dirtyWorktree));
  } catch {
    return false;
  }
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
  const mainTop = await realpath((await git(project, 'rev-parse', '--show-toplevel')).trim());
  try {
    await git(mainTop, 'merge', '--no-edit', status.worktreeBranch);
    return { merged: true, branch: status.worktreeBranch, into: status.mainBranch, aheadCount: status.aheadCount };
  } catch (error) {
    await git(mainTop, 'merge', '--abort').catch(() => {});
    throw checkpointError(409, `병합 중 충돌 또는 오류가 발생했습니다: ${error.stderr || error.message}`);
  }
}

function isRuntimeDepDir(relPath) {
  const first = relPath.replace(/\\/gu, '/').split('/').find(Boolean) || '';
  return first === 'node_modules' || first === '.venv' || first === 'venv';
}

async function gitIdentityFlags(folder) {
  const [cfgName, cfgEmail] = await Promise.all([
    git(folder, 'config', '--get', 'user.name').then(v => v.trim(), () => ''),
    git(folder, 'config', '--get', 'user.email').then(v => v.trim(), () => ''),
  ]);
  const identityFlags = [];
  if (!cfgName) identityFlags.push('-c', 'user.name=Quorum');
  if (!cfgEmail) identityFlags.push('-c', 'user.email=quorum@local');
  return identityFlags;
}

export async function createDirtyBaseSnapshot(workspace, signal) {
  if (!workspace) return null;
  const project = await realpath(workspace);
  const top = await realpath((await git(project, 'rev-parse', '--show-toplevel')).trim());
  if (!inFolder(top, project)) return null;
  const branchHead = (await git(top, 'rev-parse', '--abbrev-ref', 'HEAD')).trim();
  if (!branchHead || branchHead === 'HEAD') return null;
  const status = (await git(top, 'status', '--porcelain=v1', '--untracked-files=no')).trim();
  if (!status) return null;
  const head = (await git(top, 'rev-parse', '--verify', 'HEAD')).trim();
  const stashHash = (await runGit(top, ['stash', 'create'], { timeout: 60_000, signal })).trim();
  if (!stashHash) return null;
  const identityFlags = await gitIdentityFlags(top);
  const baseCommit = (await git(top, ...identityFlags, 'commit-tree', `${stashHash}^{tree}`, '-p', head, '-m', 'Quorum: dirty base snapshot')).trim();
  return baseCommit ? { baseCommit, head, branch: branchHead, top } : null;
}

export async function createTaskWorktree(workspace, taskId = '', { index = 0, baseCommit = '', signal } = {}) {
  signal?.throwIfAborted();
  if (!workspace) throw checkpointError(400, '프로젝트 폴더가 지정되지 않았습니다.');
  const project = await realpath(workspace);
  const top = await realpath((await git(project, 'rev-parse', '--show-toplevel')).trim());
  if (!inFolder(top, project)) throw checkpointError(400, 'Git 저장소 안에서만 작업 사본을 만들 수 있습니다.');
  const cleanBase = typeof baseCommit === 'string' ? baseCommit.trim() : '';
  if (!cleanBase) {
    const status = (await git(top, 'status', '--porcelain=v1', '--untracked-files=no')).trim();
    if (status) throw checkpointError(409, '메인 저장소에 커밋되지 않은 변경이 있어 병렬 작업 사본을 생성할 수 없습니다.');
  } else {
    await git(top, 'rev-parse', '--verify', `${cleanBase}^{commit}`).catch(() => {
      throw checkpointError(409, '병렬 작업 사본 기준 스냅샷을 확인할 수 없습니다.');
    });
  }
  const branchHead = (await git(top, 'rev-parse', '--abbrev-ref', 'HEAD')).trim();
  if (!branchHead || branchHead === 'HEAD') throw checkpointError(409, 'detached HEAD 상태에서는 작업 사본을 생성할 수 없습니다.');

  const subRel = relative(top, project);
  const suffix = (String(taskId).replace(/[^a-z0-9]/giu, '').slice(0, 8) || randomBytes(4).toString('hex')) + '-' + randomBytes(2).toString('hex');
  const branch = `quorum/task-${suffix}`;
  const rawPath = join(tmpdir(), `quorum-wt-${suffix}`);
  try {
    await runGit(top, ['-c', 'checkout.workers=4', 'worktree', 'add', '--quiet', '-b', branch, rawPath, cleanBase || 'HEAD'],
      { timeout: checkoutTimeout, signal });
  } catch (error) {
    signal?.throwIfAborted();
    throw checkpointError(409, checkoutFailure(error));
  }
  const wtRoot = await realpath(rawPath);
  const wtPath = subRel ? join(wtRoot, subRel) : wtRoot;
  for (const dirName of ['node_modules', '.venv', 'venv']) {
    const src = join(project, dirName);
    const dst = join(wtPath, dirName);
    try {
      await access(src, constants.F_OK);
      const existsDst = await access(dst, constants.F_OK).then(() => true, () => false);
      if (!existsDst) await symlink(src, dst, 'dir');
    } catch {}
  }
  return {
    path: wtPath,
    root: wtRoot,
    branch,
    ...(cleanBase && { baseCommit: cleanBase }),
    portOffset: 4500 + (Number(index) || 0) * 10,
  };
}

export async function applyWorktreePatch(workspace, worktree, baseCommit) {
  if (!workspace || !worktree || !baseCommit) throw checkpointError(400, '작업 사본 패치 적용 인자가 올바르지 않습니다.');
  const project = await realpath(workspace);
  const wt = await realpath(worktree);
  const mainTop = await realpath((await git(project, 'rev-parse', '--show-toplevel')).trim());
  const wtTop = await realpath((await git(wt, 'rev-parse', '--show-toplevel')).trim());
  if (wtTop === mainTop) throw checkpointError(400, '메인 작업 폴더가 아닌 별도 작업 사본을 선택하세요.');
  if (!inFolder(wtTop, wt) || !await isRegisteredWorktree(mainTop, wtTop)) {
    throw checkpointError(400, '이 프로젝트에 등록된 Git 작업 사본이 아닙니다.');
  }

  const [mainBranchRaw, wtBranchRaw, changedRaw] = await Promise.all([
    git(mainTop, 'rev-parse', '--abbrev-ref', 'HEAD').catch(() => ''),
    git(wtTop, 'rev-parse', '--abbrev-ref', 'HEAD').catch(() => ''),
    git(wtTop, 'diff', '--name-only', '-z', baseCommit, 'HEAD'),
  ]);
  const mainBranch = mainBranchRaw.trim();
  const wtBranch = wtBranchRaw.trim();
  const files = changedRaw.split('\0').filter(Boolean);
  if (!files.length) return { applied: false, branch: wtBranch, into: mainBranch, files: [] };

  const { stdout: patch } = await execute('git', [
    '--no-optional-locks', '-c', 'core.fsmonitor=false', '-c', 'core.untrackedCache=false',
    'diff', '--binary', baseCommit, 'HEAD',
  ], { cwd: wtTop, env: gitEnvironment, timeout: 15000, maxBuffer: 20_000_000 });
  if (!patch) return { applied: false, branch: wtBranch, into: mainBranch, files: [] };

  const patchPath = join(tmpdir(), `quorum-patch-${randomBytes(6).toString('hex')}.diff`);
  try {
    await writeFile(patchPath, patch, 'utf8');
    try {
      await git(mainTop, 'apply', '--check', patchPath);
    } catch {
      throw checkpointError(409, `메인 작업 폴더의 기존 변경과 충돌해 자동 반영을 건너뛰었습니다: ${files.slice(0, 5).join(', ')}`);
    }
    await git(mainTop, 'apply', patchPath);
    return { applied: true, branch: wtBranch, into: mainBranch, files };
  } finally {
    await rm(patchPath, { force: true }).catch(() => {});
  }
}

export async function commitWorktreeChanges(worktree, message = 'Quorum task changes') {
  if (!worktree) return { committed: false };
  const wt = await realpath(worktree);
  const wtTop = await realpath((await git(wt, 'rev-parse', '--show-toplevel')).trim());
  const raw = await git(wt, 'status', '--porcelain=v1', '-z', '--untracked-files=all', '--no-renames', '--', '.');
  const safePaths = [];
  const additions = new Set();
  const deletedFromIndex = new Set();
  for (const entry of raw.split('\0')) {
    if (!entry || entry.length < 4) continue;
    const relPath = entry.slice(3);
    if (entry.startsWith('?? ')) additions.add(relPath);
    if (entry.startsWith('D  ')) deletedFromIndex.add(relPath);
    if (!isSensitiveEnv(relPath) && !isRuntimeDepDir(relPath)) safePaths.push(relPath);
  }
  if (!safePaths.length) return { committed: false };
  await stageGitPaths(safePaths, additions, (flag, paths) => git(wtTop, 'add', flag, '--', ...paths), deletedFromIndex);
  const staged = (await git(wtTop, 'diff', '--cached', '--name-only', '--', ...safePaths)).trim();
  if (!staged) return { committed: false };
  const cleanMsg = String(message || 'Quorum task changes').replace(/[\r\n]/gu, ' ').trim().slice(0, 120) || 'Quorum task changes';
  const identityFlags = await gitIdentityFlags(wtTop);
  await git(wtTop, ...identityFlags, 'commit', '-m', cleanMsg, '--only', '--', ...safePaths);
  return { committed: true };
}

export async function removeTaskWorktree(workspace, worktreePath, branch) {
  if (!workspace || !worktreePath) return;
  try {
    const project = await realpath(workspace);
    const top = await realpath((await git(project, 'rev-parse', '--show-toplevel')).trim());
    const wtReal = await realpath(worktreePath).catch(() => worktreePath);
    const wtTop = await git(wtReal, 'rev-parse', '--show-toplevel').then(out => realpath(out.trim()), () => wtReal);
    if (wtTop === top) return;
    await runGit(top, ['worktree', 'remove', '--force', wtTop], { timeout: checkoutTimeout }).catch(() => {});
    if (branch) await git(top, 'branch', '-D', branch).catch(() => {});
    await rm(wtTop, { recursive: true, force: true }).catch(() => {});
    await git(top, 'worktree', 'prune').catch(() => {});
  } catch {}
}

export async function cleanupCompletedWorktrees(workspace, { activeWorktrees = [] } = {}) {
  if (!workspace) return { removed: [], pruned: false };
  try {
    const project = await realpath(workspace);
    const top = await realpath((await git(project, 'rev-parse', '--show-toplevel')).trim());
    if (!inFolder(top, project)) return { removed: [], pruned: false };
    await git(top, 'worktree', 'prune').catch(() => {});
    const mainBranch = (await git(top, 'rev-parse', '--abbrev-ref', 'HEAD').catch(() => '')).trim();
    const rawList = await git(top, 'worktree', 'list', '--porcelain', '-z').catch(() => '');
    const stanzas = rawList ? rawList.split('\0\0').filter(Boolean) : [];
    const activeSet = new Set([top]);
    for (const dir of activeWorktrees) {
      if (!dir) continue;
      activeSet.add(await realpath(dir).catch(() => dir));
    }
    const removed = [];
    for (let index = 0; index < stanzas.length; index++) {
      if (index === 0) continue;
      const entry = { path: '', head: '', branch: '' };
      for (const line of stanzas[index].split('\0')) {
        if (line.startsWith('worktree ')) entry.path = line.slice(9);
        else if (line.startsWith('HEAD ')) entry.head = line.slice(5).trim();
        else if (line.startsWith('branch ')) entry.branch = line.slice(7).replace(/^refs\/heads\//u, '').trim();
        else if (line === 'detached') entry.branch = 'detached';
      }
      if (!entry.path || !entry.head) continue;
      const wtReal = await realpath(entry.path).catch(() => entry.path);
      if (activeSet.has(wtReal) || wtReal === top) continue;
      const isManaged = entry.branch.startsWith('quorum/task-') || /(?:^|\/|\\)\.worktrees(?:\/|\\)/u.test(entry.path);
      if (!isManaged) continue;
      const wtStatus = await git(wtReal, 'status', '--porcelain=v1').then(out => out.trim(), () => null);
      if (wtStatus === null || wtStatus !== '') continue;
      const mergedIntoHead = await git(top, 'merge-base', '--is-ancestor', entry.head, 'HEAD').then(() => true, () => false);
      if (!mergedIntoHead) continue;
      const branchToDelete = entry.branch
        && entry.branch !== 'detached'
        && entry.branch !== mainBranch
        && entry.branch !== 'main'
        && entry.branch !== 'master'
        ? entry.branch
        : '';
      await removeTaskWorktree(workspace, wtReal, branchToDelete);
      removed.push({ path: entry.path, branch: branchToDelete });
    }
    if (removed.length) await git(top, 'worktree', 'prune').catch(() => {});
    return { removed, pruned: true };
  } catch {
    return { removed: [], pruned: false };
  }
}

// The temporary commit is never merged into the user's branch. Only the diff
// from this exact base is applied, so pre-existing tracked edits stay unstaged.
export async function workflowBase(workspace) {
  const top = (await git(workspace, 'rev-parse', '--show-toplevel')).trim();
  const unknown = (await git(top, 'ls-files', '--others', '--exclude-standard', '-z')).split('\0');
  if (unknown.some(path => path && path !== '.quorum/memory.md')) return null;
  const dirty = await createDirtyBaseSnapshot(workspace);
  return dirty?.baseCommit || (await git(top, 'rev-parse', '--verify', 'HEAD')).trim();
}

export async function hasWorkflowEdits(worktree, base) {
  const status = await git(worktree, 'status', '--porcelain=v1', '-z', '--untracked-files=all');
  if (status.split('\0').some(row => row && !isRuntimeDepDir(row.slice(3)))) return true;
  return Boolean((await git(worktree, 'diff', '--name-only', '-z', base, 'HEAD')).length);
}
