import assert from 'node:assert/strict';
import { mkdir, mkdtemp, rm, symlink, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { getProjectTree, readProjectFile, runProjectDiagnostics, searchProjectSymbols } from '../lib/code-intel.js';

test('getProjectTree and readProjectFile navigate cleanly and block .env and traversal', async t => {
  const work = await mkdtemp(join(tmpdir(), 'quorum-code-'));
  const outside = await mkdtemp(join(tmpdir(), 'quorum-code-ext-'));
  t.after(async () => {
    await rm(work, { recursive: true, force: true });
    await rm(outside, { recursive: true, force: true });
  });

  await mkdir(join(work, 'src'), { recursive: true });
  await mkdir(join(work, 'node_modules/pkg'), { recursive: true });
  await writeFile(join(work, 'node_modules/pkg/index.js'), 'ignored');
  await writeFile(join(work, '.env'), 'KEY=123\n');
  await writeFile(join(work, 'src/index.js'), 'export function greetUser(name) {\n  return "Hi " + name;\n}\n');
  await writeFile(join(outside, 'secret.txt'), 'secret');
  await symlink(join(outside, 'secret.txt'), join(work, 'leak.txt'));

  const rootTree = await getProjectTree(work);
  assert.deepEqual(rootTree.entries.map(e => e.path), ['src']);

  const srcTree = await getProjectTree(work, { dir: 'src' });
  assert.equal(srcTree.entries[0].path, 'src/index.js');

  const file = await readProjectFile(work, 'src/index.js');
  assert.equal(file.totalLines, 3);
  assert.match(file.lines[0].text, /greetUser/);

  await assert.rejects(() => readProjectFile(work, '.env'), { status: 403 });
  await assert.rejects(() => readProjectFile(work, '../secret.txt'), { status: 400 });
  await assert.rejects(() => readProjectFile(work, 'leak.txt'), { status: 403 });
});

test('searchProjectSymbols finds JS functions and runProjectDiagnostics catches syntax errors with line numbers', async t => {
  const work = await mkdtemp(join(tmpdir(), 'quorum-diag-'));
  t.after(() => rm(work, { recursive: true, force: true }));

  await writeFile(join(work, 'good.js'), 'export function calculateSum(a, b) {\n  return a + b;\n}\n');
  const syms = await searchProjectSymbols(work, 'calculateSum');
  assert.equal(syms.matches.length, 1);
  assert.equal(syms.matches[0].kind, 'symbol');
  assert.equal(syms.matches[0].line, 1);

  const okDiag = await runProjectDiagnostics(work);
  assert.equal(okDiag.ok, true);
  assert.equal(okDiag.count, 0);

  await writeFile(join(work, 'broken.js'), 'const a = 1;\nconst b = ;\n');
  const failDiag = await runProjectDiagnostics(work);
  assert.equal(failDiag.ok, false);
  assert.equal(failDiag.diagnostics[0].file, 'broken.js');
  assert.equal(failDiag.diagnostics[0].line, 2);
});

test('searchProjectSymbols and runProjectDiagnostics scan past 15 files (no truncation bug)', async t => {
  const work = await mkdtemp(join(tmpdir(), 'quorum-many-files-'));
  t.after(() => rm(work, { recursive: true, force: true }));

  for (let i = 1; i <= 24; i += 1) {
    const pad = String(i).padStart(2, '0');
    await writeFile(join(work, `a-file-${pad}.js`), `export const item${pad} = ${i};\n`);
  }
  await writeFile(join(work, 'z-target-25.mjs'), 'export function deepFileTwentyFiveFn() { return 25; }\nconst errLine = ;\n');

  const syms = await searchProjectSymbols(work, 'deepFileTwentyFiveFn');
  assert.equal(syms.matches.length, 1);
  assert.equal(syms.matches[0].path, 'z-target-25.mjs');

  const diag = await runProjectDiagnostics(work);
  assert.equal(diag.ok, false);
  assert.equal(diag.checkedFiles, 25);
  assert.ok(diag.diagnostics.some(d => d.file === 'z-target-25.mjs' && d.line === 2));
});
