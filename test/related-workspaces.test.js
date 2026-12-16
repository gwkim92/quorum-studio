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
  const wsGroup = join(home, 'example-team');
  const primary = join(wsGroup, 'primary-app');
  const siblingGit = join(wsGroup, 'sibling-infra');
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
  for (const bad of [primary, wsGroup, home, sshDir, '/etc', '../sibling-infra']) {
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

  assert.equal(await isAllowedAntiEditPath(primary, join(siblingGit, 'envs/main.tf'), { full: false, relatedWorkspaces: [siblingGit] }), true);
  assert.equal(await isAllowedAntiEditPath(primary, join(siblingGit, '.git/config'), { full: false, relatedWorkspaces: [siblingGit] }), false);

  // Discovery does not truncate at 12 when a group folder holds more sibling repos.
  for (let i = 0; i < 18; i += 1) {
    mkdirSync(join(wsGroup, `repo-${String(i).padStart(2, '0')}`, '.git'), { recursive: true });
  }
  const zTf = join(wsGroup, 'z-terraform');
  mkdirSync(join(zTf, '.git'), { recursive: true });
  const many = discoverSiblingRepos(primary, home);
  assert.ok(many.length >= 20, `expected >=20 siblings, got ${many.length}`);
  assert.ok(many.includes(siblingGit));
  assert.ok(many.includes(zTf));
});
