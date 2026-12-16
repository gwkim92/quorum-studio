import assert from 'node:assert/strict';
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, renameSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { once } from 'node:events';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { withStorage } from '../scripts/rust-artifacts.mjs';

function folder(t) {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), 'quorum storage-')));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

function fixture(t) {
  const cwd = folder(t);
  const env = { PATH: cwd, LOCAL: join(cwd, 'target') };
  mkdirSync(env.LOCAL);
  writeFileSync(join(env.LOCAL, 'review.log'), 'preserve');
  mkdirSync(join(cwd, '.git'));
  // Exercise the same metadata as a linked checkout without requiring Rust
  // or registering a real worktree in the developer's repository.
  writeFileSync(join(cwd, 'git'), '#!/bin/sh\necho /repo/.git/worktrees/example\necho /repo/.git\n', { mode: 0o700 });
  writeFileSync(join(cwd, 'cargo'), '#!/bin/sh\n[ "$1" = metadata ] || exit 2\nprintf \'{"target_directory":"%s"}\\n\' "${CUSTOM:-$LOCAL}"\n', { mode: 0o700 });
  return { cwd, env, available: () => 4 * 1024 ** 3 };
}

test('linked checks remove only their own temporary output on success and failure', async t => {
  const options = fixture(t);
  let target;
  function build(env) {
    target = env.CARGO_TARGET_DIR;
    assert.notEqual(target, options.env.LOCAL);
    writeFileSync(join(target, 'artifact'), 'generated');
  }
  await withStorage(options, build);
  assert.equal(existsSync(target), false);
  await assert.rejects(withStorage(options, env => {
    build(env);
    throw Error('compiler failed');
  }), /compiler failed/);
  assert.equal(existsSync(target), false);
  assert.equal(readFileSync(join(options.env.LOCAL, 'review.log'), 'utf8'), 'preserve');
  assert.equal(options.env.CARGO_TARGET_DIR, undefined);
});

test('a replaced target cannot redirect cleanup to a user directory', async t => {
  const options = fixture(t);
  await withStorage(options, ({ CARGO_TARGET_DIR: dir }) => {
    renameSync(dir, join(options.cwd, 'original'));
    symlinkSync(options.env.LOCAL, dir);
    t.after(() => rmSync(dir, { force: true }));
  });
  assert.equal(readFileSync(join(options.env.LOCAL, 'review.log'), 'utf8'), 'preserve');
});

test('release builds, explicit targets, nested suites and ordinary checkouts retain their output', async t => {
  const options = fixture(t);
  const { cwd, env } = options;
  const check = active => assert.equal(active, env);
  await withStorage({ ...options, release: true }, check);
  env.CUSTOM = join(cwd, 'shared');
  await withStorage(options, check);
  delete env.CUSTOM;
  env.CARGO_TARGET_DIR = env.LOCAL;
  await withStorage(options, check);
  delete env.CARGO_TARGET_DIR;
  writeFileSync(join(cwd, 'git'), '#!/bin/sh\necho /repo/.git\necho /repo/.git\n');
  await withStorage(options, check);
});

test('low space stops before compilation or allocating a temporary target', async t => {
  const options = fixture(t);
  await assert.rejects(withStorage({ ...options, available: () => 1024 }, () => {
    assert.fail('should not build');
  }), /2 GiB/);
});

test('Git ignores local stores and the release check catches even a forced add without printing data', t => {
  const cwd = folder(t);
  const env = { PATH: process.env.PATH, HOME: cwd, GIT_CONFIG_NOSYSTEM: '1' };
  const git = (...args) => execFileSync('git', args, { cwd, env, encoding: 'utf8' });
  git('init', '-q');
  mkdirSync(join(cwd, 'scripts'));
  for (const name of ['.gitignore', 'scripts/check-release.mjs', 'package.json', 'package-lock.json']) {
    copyFileSync(new URL('../' + name, import.meta.url), join(cwd, name));
  }
  const paths = ['.data/rooms.json', 'native-data/host.json', 'new-data/accounts.json', 'recovered/captures/photo.png',
    'backup.json', 'copy.json', 'restored-data/attachments/image.jpg', 'custom/backups/rooms-123-name.json',
    'custom/host.json', 'custom/host.pid', 'export/backup.json', 'target/debug/file', 'custom/native-media/upload.png', 'custom/local-auth.json',
    'custom/local-cli.json', 'custom/quorum.sqlite-wal', 'custom/rooms.json', 'custom/native-rooms.json', '.env.local'];
  assert.deepEqual(git('check-ignore', '--', ...paths, 'src/example.rs').trimEnd().split('\n'), paths);
  writeFileSync(join(cwd, 'local-auth.json'), 'private fixture');
  git('add', '-f', '--', 'local-auth.json');
  const result = spawnSync(process.execPath, ['scripts/check-release.mjs'], { cwd, env, encoding: 'utf8' });
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /Git tracks ignored files/);
  assert.doesNotMatch(result.stderr, /private fixture|local-auth\.json/);
});

test('cancelling the real wrapper waits for the compiler and removes its own target', { timeout: 15000 }, async t => {
  const { cwd, env } = fixture(t);
  mkdirSync(join(cwd, 'scripts'));
  copyFileSync(new URL('../scripts/rust-artifacts.mjs', import.meta.url), join(cwd, 'scripts/rust-artifacts.mjs'));
  const cargo = join(cwd, 'cargo');
  writeFileSync(cargo, readFileSync(cargo, 'utf8').replace('[ "$1" = metadata ] || exit 2',
    'if [ "$1" = test ]; then exec "$NODE" compiler.mjs; fi'));
  writeFileSync(join(cwd, 'compiler.mjs'), `
    import { writeFileSync } from 'node:fs';
    import { join } from 'node:path';
    const dir = process.env.CARGO_TARGET_DIR;
    process.on('SIGTERM', () => setTimeout(() => {
      writeFileSync(join(dir, 'completed'), 'ok');
      writeFileSync('stopped', dir);
      process.exit(0);
    }, 50));
    setTimeout(() => process.exit(1), 5000);
    console.log('ready');
  `);
  const worker = spawn(process.execPath, ['scripts/rust-artifacts.mjs', 'suite'], {
    cwd, env: { ...env, NODE: process.execPath, TMPDIR: cwd },
  });
  let log = '';
  worker.stderr.on('data', data => { log += data; });
  const closed = once(worker, 'close');
  const ready = once(worker.stdout, 'data').then(([data]) => data.toString().trim());
  assert.equal(await Promise.race([ready, closed]), 'ready', log);
  worker.kill('SIGTERM');
  assert.deepEqual(await closed, [143, null], log);
  assert.ok(existsSync(join(cwd, 'stopped')), log);
  const dir = readFileSync(join(cwd, 'stopped'), 'utf8');
  assert.ok(dir.startsWith(join(cwd, 'quorum-cargo-')));
  assert.equal(existsSync(dir), false);
});
