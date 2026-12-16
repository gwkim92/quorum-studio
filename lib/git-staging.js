// An explicit add can reject even tracked files beneath an ignored folder.
// Update those via the index and let Git check ignores for new paths only.
export async function stageGitPaths(paths, additions, stage, deletedFromIndex) {
  // An already staged deletion belongs in the commit path list but is
  // absent from the index, so Git cannot update it a second time.
  const tracked = paths.filter(path => !additions.has(path) && !deletedFromIndex?.has(path));
  const fresh = paths.filter(path => additions.has(path));
  if (tracked.length) await stage('-u', tracked);
  if (fresh.length) await stage('-A', fresh);
}
