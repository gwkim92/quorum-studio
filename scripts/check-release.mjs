// Run from a checkout or an unpacked source candidate. Never address a running app.
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('../', import.meta.url));
// Ignore rules do not protect an already tracked file, or one added with -f.
// Use the repository's rules, never a user's global excludes. Source archives
// don't have an index and must remain testable without Git.
if (existsSync(join(root, '.git'))) {
  const ignored = execFileSync('git', ['ls-files', '-ci', '-z', '--exclude-from=.gitignore'], { cwd: root });
  assert.equal(ignored.length, 0,
    'Git tracks ignored files. Check git ls-files -ci --exclude-from=.gitignore before publishing.');
}
const manifest = JSON.parse(readFileSync(join(root, 'package.json'), 'utf8'));
const lock = JSON.parse(readFileSync(join(root, 'package-lock.json'), 'utf8'));
const entry = lock.packages[''];
assert.ok(Number(process.versions.node.split('.')[0]) >= 22, 'Quorum requires Node.js 22 or later');
for (const field of ['name', 'version']) assert.equal(lock[field], manifest[field], 'Lockfile ' + field);
for (const field of ['name', 'version', 'engines', 'dependencies']) {
  assert.deepEqual(entry[field], manifest[field], 'Root package ' + field);
}

const files = ['server.js'];
for (const dir of ['lib', 'public', 'scripts', 'test']) {
  for (const item of readdirSync(join(root, dir), { recursive: true, withFileTypes: true })) {
    if (item.isFile() && /\.[cm]?js$/u.test(item.name)) files.push(join(item.parentPath, item.name));
  }
}
// node --check accepts a single entry point. Additional arguments are ignored.
for (const file of files) execFileSync(process.execPath, ['--check', file], { cwd: root, stdio: 'inherit' });
console.log('Checked ' + files.length + ' modules and lockfile on Node ' + process.version);

if (process.argv.includes('--test')) {
  const env = { ...process.env };
  for (const key of ['QUORUM_DATA_DIR', 'HABLYU_DATA_DIR', 'QUORUM_AUTH_DIR', 'QUORUM_LOCAL_TOKEN']) delete env[key];
  execFileSync(process.execPath, ['--test', '--import', './scripts/local-auth-test-env.mjs', '--test-concurrency=3'],
    { cwd: root, env, stdio: 'inherit' });
}
