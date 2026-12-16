// Manage Cargo output only for the duration of an npm build or test command.
// A developer's existing target, host data and worktree always belong to them.
import { execFileSync, spawn } from 'node:child_process';
import { once } from 'node:events';
import { existsSync, lstatSync, mkdtempSync, rmSync, statfsSync } from 'node:fs';
import { constants, tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../', import.meta.url));
const GiB = 1024 ** 3;

function existingParent(path) {
  while (!existsSync(path) && dirname(path) !== path) path = dirname(path);
  return path;
}

function freeSpace(path) {
  const { bavail, bsize } = statfsSync(existingParent(path));
  return bavail * bsize;
}

function linkedWorktree(cwd, env) {
  if (!existsSync(join(cwd, '.git'))) return false;
  const paths = execFileSync('git', ['rev-parse', '--path-format=absolute', '--git-dir', '--git-common-dir'],
    { cwd, env, encoding: 'utf8' }).trimEnd().split('\n');
  return paths.length === 2 && paths[0] !== paths[1];
}

function testTarget(cwd, env) {
  const stdout = execFileSync('cargo', ['metadata', '--format-version=1', '--no-deps', '--locked', '--offline'],
    { cwd, env, encoding: 'utf8' });
  return JSON.parse(stdout).target_directory;
}

export async function withStorage({ cwd, env, release, available = freeSpace }, build) {
  const local = join(cwd, 'target');
  const target = release ? local : testTarget(cwd, env);
  const temporary = !release && target === local && !env.CARGO_TARGET_DIR &&
    !env.CARGO_BUILD_TARGET_DIR && linkedWorktree(cwd, env);
  const parent = temporary ? tmpdir() : target;
  const before = available(parent);
  if (before < 2 * GiB) throw Error('Less than 2 GiB free for this build. Check npm run rust:space.');
  const dir = temporary ? mkdtempSync(join(parent, 'quorum-cargo-')) : target;
  const owner = temporary && lstatSync(dir);
  try {
    return await build(temporary ? { ...env, CARGO_TARGET_DIR: dir } : env);
  } finally {
    if (owner) {
      const current = lstatSync(dir, { throwIfNoEntry: false });
      if (current && current.isDirectory() && current.dev === owner.dev && current.ino === owner.ino) {
        rmSync(dir, { recursive: true });
      } else if (current) {
        console.warn('Temporary Cargo directory replaced. Left untouched:', dir);
      }
    }
    const remaining = available(parent);
    console.error('Cargo disk free (GiB) before %s, after %s',
      (before / GiB).toFixed(2), (remaining / GiB).toFixed(2));
    if (remaining < 2 * GiB) console.warn('Low disk space. Check npm run rust:space before the next build.');
  }
}

function report() {
  const list = execFileSync('git', ['worktree', 'list', '--porcelain', '-z'], { cwd: root, encoding: 'utf8' });
  for (const line of list.split('\0')) {
    if (!line.startsWith('worktree ')) continue;
    const cwd = line.slice('worktree '.length);
    for (const profile of ['debug', 'release']) {
      const path = join(cwd, 'target', profile);
      if (!existsSync(path)) continue;
      const size = execFileSync('du', ['-sk', path], { encoding: 'utf8' }).split(/\s/u)[0];
      console.log((Number(size) / 1024 ** 2).toFixed(2), 'GiB', path);
    }
  }
  console.log('Free space on this checkout (GiB)', (freeSpace(root) / GiB).toFixed(2));
}

// Keep a cancellation in this invocation's process group and wait for the
// command to exit before releasing its target. Never signal the caller's group.
async function runStep([command, ...args], env) {
  const group = process.platform !== 'win32';
  const child = spawn(command, args, { cwd: root, env, stdio: 'inherit', detached: group });
  let cancelled;
  function forward(signal) {
    cancelled = signal;
    if (!child.pid || child.exitCode !== null || child.signalCode) return;
    try {
      if (group) process.kill(-child.pid, signal);
      else child.kill(signal);
    } catch (error) {
      if (error.code !== 'ESRCH') console.error(error.message);
    }
  }
  process.on('SIGINT', forward);
  process.on('SIGTERM', forward);
  try {
    const [code, signal] = await once(child, 'close');
    const stopped = cancelled || signal;
    return stopped ? 128 + constants.signals[stopped] : code;
  } finally {
    process.off('SIGINT', forward);
    process.off('SIGTERM', forward);
  }
}

async function run(mode, args) {
  if (mode === 'space') return report();
  const release = mode === 'release';
  if (!release && mode !== 'suite' && mode !== 'test') throw Error('Unknown Rust build mode');
  const steps = release ? [['cargo', 'build', '--release', '--locked', '--target-dir', 'target', ...args]]
    : [[process.execPath, '--test', '--test-concurrency=1', ...args]];
  if (mode === 'suite') {
    steps.unshift(['cargo', 'test', '--workspace', '--locked']);
    steps.push(['npm', 'run', 'test:rust:sessions'], ['npm', 'run', 'test:rust:tools']);
  }
  await withStorage({ cwd: resolve(root), env: process.env, release }, async env => {
    for (const step of steps) {
      const code = await runStep(step, env);
      if (code !== 0) {
        process.exitCode = code;
        break;
      }
    }
  });
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  await run(process.argv[2], process.argv.slice(3));
}
