import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { commitWorktreeChanges } from '../lib/git-checkpoints.js';
import { createSafeCommit } from '../lib/git-workflow.js';
import { stepTree } from '../lib/step-recovery.js';

for (const mode of ['stepTree', 'createSafeCommit', 'commitWorktreeChanges']) {
  test(`${mode} captures tracked edits under an ignored parent and excludes ignored siblings`, async t => {
    const repo = await mkdtemp(join(tmpdir(), 'quorum-ignored-'));
    t.after(() => rm(repo, { recursive: true, force: true }));
    const git = (...args) => execFileSync('git', args, { cwd: repo, encoding: 'utf8' });
    const write = (name, data) => writeFile(join(repo, name), data);
    git('init', '-q');
    git('config', 'user.name', 'Test');
    git('config', 'user.email', 'test@example.invalid');
    git('config', 'core.excludesFile', join(repo, '.git', 'info', 'exclude'));
    git('config', 'commit.gpgSign', 'false');
    await mkdir(join(repo, 'generated'));
    const tracked = 'generated/[a].txt';
    await write(tracked, 'before');
    await write('generated/old.txt', 'old');
    await write('generated/removed.txt', 'staged deletion');
    git('add', 'generated');
    await write('.gitignore', 'generated/\n');
    git('add', '.gitignore');
    git('commit', '-qm', 'base');

    git('rm', '-q', '--', 'generated/removed.txt');
    await write(tracked, 'after');
    await rm(join(repo, 'generated/old.txt'));
    await write('generated/a.txt', 'ignored');
    await write('new file.txt', 'new');
    await write('staged.txt', 'staged');
    await write('.env', 'excluded');
    git('add', '.env', 'staged.txt');
    const index = git('write-tree');
    let tree = 'HEAD';
    if (mode === 'stepTree') {
      ({ tree } = await stepTree(repo));
      assert.equal(git('write-tree'), index);
    } else if (mode === 'createSafeCommit') {
      await write('unselected.txt', 'skip');
      await createSafeCommit(repo, { message: 'selected', files: [tracked, 'generated/old.txt', 'generated/removed.txt', 'new file.txt', 'staged.txt'] });
    } else {
      await commitWorktreeChanges(repo);
    }
    assert.equal(git('show', `${tree}:${tracked}`), 'after');
    assert.deepEqual(git('ls-tree', '-r', '--name-only', tree).trim().split('\n'),
      ['.gitignore', tracked, 'new file.txt', 'staged.txt']);
    assert.equal(git('diff', '--cached', '--name-only').trim(), mode === 'stepTree' ? '.env\ngenerated/removed.txt\nstaged.txt' : '.env');
  });
}
