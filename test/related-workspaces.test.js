import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync } from 'node:fs';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { discoverSiblingRepos, effectiveRelatedWorkspaces, validateRelatedWorkspace } from '../lib/collab-decision.js';
import { isAllowedAntiEditPath } from '../lib/providers.js';

test('discoverSiblingRepos, validateRelatedWorkspace, and effectiveRelatedWorkspaces enforce home and sibling boundaries', async t => {
  const raw = mkdtempSync(join(tmpdir(), 'quorum-related-'));
  t.after(() => rmSync(raw, { recursive: true, force: true }));
  const home = realpathSync(raw);
  const wsGroup = join(home, 'beatoz');
  const primary = join(wsGroup, 'beatoz-cpg');
  const siblingGit = join(wsGroup, 'blink-terraform');
  const siblingPlain = join(wsGroup, 'notes-only');
  const siblingHidden = join(wsGroup, '.hidden-repo');
  const sshDir = join(home, '.ssh');
  const docsProj = join(home, 'Documents', 'proj-a');
  const docsSib = join(home, 'Documents', 'proj-b');
  for (const dir of [primary, siblingGit, siblingPlain, siblingHidden, sshDir, docsProj, docsSib]) {
    mkdirSync(dir, { recursive: true });
  }
  mkdirSync(join(siblingGit, '.git'));
  mkdirSync(join(siblingHidden, '.git'));
  mkdirSync(join(docsSib, '.git'));
  symlinkSync(siblingGit, join(wsGroup, 'symlink-repo'));

  assert.deepEqual(discoverSiblingRepos(primary, home), [siblingGit]);
  assert.deepEqual(discoverSiblingRepos(docsProj, home), []);

  assert.equal(validateRelatedWorkspace(siblingGit, primary, home), siblingGit);
  for (const bad of [primary, wsGroup, home, sshDir, '/etc', '../blink-terraform']) {
    assert.equal(validateRelatedWorkspace(bad, primary, home), null, String(bad));
  }

  const room = {
    demo: false,
    workspace: primary,
    fullAccess: true,
    relatedWorkspaces: [siblingPlain],
  };
  assert.deepEqual(effectiveRelatedWorkspaces(room, home), [siblingPlain, siblingGit]);
  assert.deepEqual(effectiveRelatedWorkspaces({ ...room, allowSiblingRepos: false }, home), [siblingPlain]);

  assert.equal(await isAllowedAntiEditPath(primary, join(siblingGit, 'envs/ckyc.tf'), { full: false, relatedWorkspaces: [siblingGit] }), true);
  assert.equal(await isAllowedAntiEditPath(primary, join(siblingGit, '.git/config'), { full: false, relatedWorkspaces: [siblingGit] }), false);
});
