import { createHash } from 'node:crypto';
import { executeTool as execute } from './tool-runtime.js';
import { lstat, mkdtemp, realpath, rm, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { stageGitPaths } from './git-staging.js';

const safeEnv = Object.fromEntries(Object.entries(process.env).filter(([k]) => !k.startsWith('GIT_')));
const conflict = text => Object.assign(Error(text), {status:409});
const unsafe = path => /(?:^|\/)(?:\.env(?:\..*)?|\.ssh|\.aws|\.quorum|\.npmrc|\.netrc|credentials(?:\.json)?|id_rsa|[^/]+\.(?:pem|p12|key))(?:\/|$)/iu.test(path);
const hash = /^[0-9a-f]{40}(?:[0-9a-f]{24})?$/u;

async function git(dir, args, index) {
  const { stdout } = await execute('git', ['--no-optional-locks', '-c', 'core.fsmonitor=false', ...args], {
    cwd: dir, encoding: 'buffer', maxBuffer: 8 * 1024 * 1024, timeout: 12000,
    env: { ...safeEnv, GIT_TERMINAL_PROMPT:'0', GIT_OPTIONAL_LOCKS:'0', ...(index && { GIT_INDEX_FILE:index }) },
  });
  return stdout.toString('utf8');
}

// Build a disposable index from HEAD. Never stash, check out, reset
// the branch, or stage changes in the user's index. Keep only an object ID.
export async function stepTree(workspace) {
  const root = await realpath(workspace);
  if ((await git(root, ['rev-parse','--show-toplevel'])).trim() !== root) return null;
  const head = (await git(root, ['rev-parse','--verify','HEAD'])).trim();
  const unknown = (await git(root, ['ls-files','-o','--exclude-standard','-z'])).split('\0').filter(p => p && !unsafe(p));
  if (unknown.length > 300) return null;
  let total = 0;
  for (const path of unknown) {
    const info = await lstat(join(root,path));
    if (!info.isFile() || (total += info.size) > 32 * 1024 * 1024) return null;
  }
  const dir = await mkdtemp(join(tmpdir(),'quorum-index-'));
  try {
    const index = join(dir,'index');
    // Start from HEAD. Protect any existing staged changes by checking their
    // fingerprint again at restore time. The patch is worktree-only.
    const staged = await git(root, ['diff','--cached','--raw','--no-abbrev','-z','HEAD']);
    const diff = (await git(root,['diff','--no-renames','--name-status','-z','HEAD'])).split('\0');
    const changes = [];
    const additions = new Set(unknown);
    for (let i = 0; i + 1 < diff.length; i += 2) {
      const path = diff[i + 1];
      if (!path || unsafe(path)) continue;
      changes.push(path);
      // The disposable index starts at HEAD, so staged additions are new here.
      if (diff[i] === 'A') additions.add(path);
      else additions.delete(path);
    }
    const files = [...new Set([...unknown, ...changes])];
    if (files.length > 600 || files.some(p => p.includes('\uFFFD'))) return null;
    await git(root, ['read-tree',head], index);
    for (const file of changes) {
      const info = await lstat(join(root,file)).catch(e => { if (e.code !== 'ENOENT') throw e; });
      if (info && (!info.isFile() || (total += info.size) > 64 * 1024 * 1024)) return null;
    }
    await stageGitPaths(files, additions, async (flag, paths) => {
      await writeFile(join(dir,'paths'),paths.join('\0') + '\0');
      await git(root, ['--literal-pathspecs','add',flag,'--pathspec-from-file=' + join(dir,'paths'),'--pathspec-file-nul'], index);
    });
    const tree = (await git(root,['write-tree'],index)).trim();
    return { head, tree, index: createHash('sha256').update(staged).digest('hex') };
  } finally { await rm(dir,{recursive:true,force:true}); }
}

export function recoveryPoint(steps, task, tree) {
  return { taskId: task.id, title: task.title, at: new Date().toISOString(),
    completed: steps.filter(t => t.status === 'done').map(t => t.id), before: tree };
}

export async function sealRecovery(workspace, point, steps) {
  if (!point?.before || steps.some(t => t.pendingIntegration || t.worktree ||
      point.completed.includes(t.id) !== (t.status === 'done'))) return;
  const before = point.before;
  const after = await stepTree(workspace);
  if (!after || after.head !== before.head || after.index !== before.index || after.tree === before.tree) return;
  const files = (await git(workspace, ['diff','--no-renames','--name-only','-z', before.tree, after.tree])).split('\0').filter(Boolean);
  if (!files.length || files.length > 100 || files.some(unsafe)) return;
  Object.assign(point, {after, files});
}

export async function rollbackStep(workspace, point) {
  const {before,after} = point || {};
  if (!before || !after || ![before.tree,after.tree].every(v => hash.test(v)) || point.restoredAt)
    throw conflict('되돌릴 단계가 없습니다.');
  const current = await stepTree(workspace);
  if (!current || current.head !== after.head || current.tree !== after.tree || current.index !== after.index)
    throw conflict('중단 후 저장소가 변경되어 복구를 보류했습니다. 현재 변경을 먼저 확인하세요.');
  const args = ['diff','--no-renames','--no-ext-diff','--no-textconv','--binary','--full-index','--src-prefix=a/','--dst-prefix=b/',after.tree,before.tree];
  const diff = await git(workspace, args);
  if (!diff || diff.includes('\uFFFD')) throw conflict('복구할 변경을 읽을 수 없습니다.');
  const dir = await mkdtemp(join(tmpdir(),'quorum-revert-'));
  try {
    const patch = join(dir,'step.patch');
    await writeFile(patch,diff,{mode:0o600});
    await git(workspace,['apply','--check','--whitespace=nowarn',patch]);
    await git(workspace,['apply','--whitespace=nowarn',patch]);
    point.restoredAt = new Date().toISOString();
  } finally { await rm(dir,{recursive:true,force:true}); }
}
