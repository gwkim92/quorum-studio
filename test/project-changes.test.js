import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { compareSnapshots, gitFileDiff, gitProjectInfo, gitRestoreFile, listProjectFiles, snapshotProject } from '../lib/project-changes.js';

test('Git evidence reports only new changes within the selected project folder', async t => {
  const repo = await mkdtemp(join(tmpdir(), 'hablyu-git-'));
  t.after(() => rm(repo, { recursive: true, force: true }));
  const git = (...args) => execFileSync('git', args, { cwd: repo, stdio: 'pipe' });
  const folder = join(repo, 'app');
  await mkdir(folder);
  git('init', '-q');
  const file = (name, content) => writeFile(join(folder, name), content);
  await Promise.all([
    file('old.txt', 'base'),
    file('existing.txt', 'base'),
    file('restored.txt', 'base'),
    writeFile(join(repo, 'outside.txt'), 'base'),
  ]);
  git('add', '.');
  git('-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid', 'commit', '--no-verify', '-qm', 'Local fixture');
  await Promise.all([file('old.txt', 'same old edit'), file('existing.txt', 'edit1'), file('restored.txt', 'dirty')]);
  git('add', 'app/existing.txt');
  const before = await snapshotProject(folder);
  const indexBefore = git('ls-files', '--stage').toString();
  await Promise.all([
    file('existing.txt', 'edit2'),
    file('새 파일.txt', 'new'),
    file('restored.txt', 'base'),
    writeFile(join(repo, 'outside.txt'), 'changed outside room'),
  ]);
  git('add', 'app/existing.txt');
  const indexAfter = git('ls-files', '--stage').toString();
  const after = await snapshotProject(folder);
  assert.notEqual(indexBefore, indexAfter);
  assert.equal(git('ls-files', '--stage').toString(), indexAfter);
  const difference = compareSnapshots(before, after);
  assert.equal(difference.kind, 'git');
  assert.equal(difference.preexisting, 3);
  assert.deepEqual(difference.files, [
    { path: 'existing.txt', before: 'M ', after: 'M ' },
    { path: 'restored.txt', before: ' M', after: '' },
    { path: '새 파일.txt', before: '', after: '??' },
  ]);

  const info = await gitProjectInfo(folder);
  assert.equal(info.isGit, true);
  assert.ok(info.branch.length > 0);
  assert.equal(info.worktrees.length, 1);

  const modifiedDiff = await gitFileDiff(folder, 'existing.txt');
  assert.equal(modifiedDiff.kind, 'diff');
  assert.match(modifiedDiff.content, /\+edit2/);

  const newDiff = await gitFileDiff(folder, '새 파일.txt');
  assert.equal(newDiff.kind, 'new');
  assert.match(newDiff.content, /\+new/);

  await writeFile(join(folder, '.env.local'), 'SECRET=123');
  assert.equal((await gitFileDiff(folder, '.env.local')).kind, 'denied');
  assert.equal((await gitFileDiff(folder, '../outside.txt')).kind, 'unavailable');

  const allFiles = await listProjectFiles(folder, '');
  assert(allFiles.includes('existing.txt'));
  assert(!allFiles.some(f => f.includes('.env')));
  const filteredFiles = await listProjectFiles(folder, 'exist');
  assert.deepEqual(filteredFiles, ['existing.txt']);

  assert.deepEqual(await gitRestoreFile(folder, 'existing.txt'), { restored: true, path: 'existing.txt' });
  const afterRestore = await gitFileDiff(folder, 'existing.txt');
  assert.equal(afterRestore.kind, 'empty');

  await assert.rejects(() => gitRestoreFile(folder, '.env.local'));
  await assert.rejects(() => gitRestoreFile(folder, '../outside.txt'));
  await assert.rejects(() => gitRestoreFile(folder, '새 파일.txt'));
});
