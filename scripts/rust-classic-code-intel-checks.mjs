// Optional Node diagnostics use the native executable already running this test.
// The host gets no access to a real project or CLI account.
import assert from 'node:assert/strict';
import { existsSync, mkdirSync, symlinkSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';
import { fixture } from './rust-classic-fixture.mjs';

test('Node syntax checks honor module boundaries without executing source or inherited hooks', async t => {
  const env = {NODE_OPTIONS:"--require=./preload.cjs"};
  const f = fixture(t, {env});
  const root = f.projects[0].root;
  const marker = join(f.home, 'must-not-exist');
  const hook = join(f.home, 'preload.cjs');
  const trap = `require('node:fs').writeFileSync(${JSON.stringify(marker)}, 'ran');`;
  symlinkSync(process.execPath, join(f.home, 'node'));
  writeFileSync(hook, trap);
  writeFileSync(join(root, 'a.cjs'), trap);
  writeFileSync(join(root, 'package.json'), '{"type":"module"}');
  writeFileSync(join(root, 'valid.js'), 'export const ok = 42;');
  writeFileSync(join(root, 'broken.mjs'), 'const duplicate = 1;\nconst duplicate = "hidden-source-row";');
  mkdirSync(join(root, 'nested'));
  writeFileSync(join(root, 'nested/package.json'), '{"type":"commonjs"}');
  writeFileSync(join(root, 'nested/broken.js'), 'export const broken = true;');
  writeFileSync(join(root, 'nested/valid.mjs'), 'export const valid = true;');
  symlinkSync(hook, join(root, 'outside.js'));
  const {classic} = await f.start();
  const room = await classic('rooms',{body:{name:'Syntax',workspace:root},status:201});
  const result = await classic('rooms/'+room.id+'/diagnostics',{body:{}});
  assert.equal(existsSync(marker), false);
  assert.match(result.tool,/node --check/);
  assert.equal(result.projectTypeChecked,false);
  assert.deepEqual(result.diagnostics.map(d => [d.file,d.line]),[['broken.mjs',2],['nested/broken.js',1]]);
  assert.ok(result.diagnostics.every(d => d.message.startsWith('SyntaxError: ')));
  assert.doesNotMatch(JSON.stringify(result), /hidden-source-row|node:internal|outside\.js/);
});

test('code results prioritize declarations over nested arrows and compose Hangul for matching', async t => {
  const f = fixture(t);
  const root = f.projects[0].root;
  writeFileSync(join(root,'검색.js'), 'const calculateRows = values.map(v => v);\nexport const calculate = async n => n;\n// 검색');
  const {classic} = await f.start();
  const room = await classic('rooms',{body:{name:'Symbols',workspace:root},status:201});
  const prefix='rooms/'+room.id+'/';
  const found = await classic(prefix+'symbols?q=CALCULATE');
  assert.deepEqual(found.matches.map(m=>[m.kind,m.line]), [['symbol',2],['text',1]]);
  const q = encodeURIComponent('검색'.normalize('NFD'));
  assert.equal((await classic(prefix+'files?q='+q)).files.length,1);
  assert.equal((await classic(prefix+'symbols?q='+q)).matches[0].line,3);
});
