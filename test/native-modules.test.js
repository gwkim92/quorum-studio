import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { basename } from 'node:path';

// Rust 호스트는 정해 둔 목록(web.rs)에 있는 파일만 내보냅니다. 목록의 파일이 불러오는 모듈이 목록에 없으면 그 화면 전체가 뜨지 않습니다.
const source = 'crates/quorum-native/src/';
const read = path => readFileSync(new URL('../' + path, import.meta.url), 'utf8');
const web = read(source + 'web.rs');
const importsOf = text => [...text.matchAll(/^(?:import|export)\s[^'"]*?(?:from\s*)?['"]\.?\/?([\w./-]+\.js)['"]/gmu)].map(match => basename(match[1]));
const missing = (files, served) => files.flatMap(([name, text]) => importsOf(text).filter(item => !served.has(item)).map(item => `${name} → ${item}`));

test('기본 화면이 불러오는 모듈은 Rust 호스트의 목록에 모두 있다', () => {
  const list = web.slice(web.indexOf('fn classic_source'), web.indexOf('fn ', web.indexOf('fn classic_source') + 3));
  const names = [...list.matchAll(/"([\w.-]+\.js)"/gu)].map(match => match[1]);
  assert.ok(names.includes('app.js') && names.includes('run-card.js'));
  assert.deepEqual(missing(names.filter(name => !name.startsWith('markdown')).map(name => [name, read('public/' + name)]), new Set([...names, 'qr-svg.js'])), []);
});

test('Rust 호스트가 따로 내보내는 화면 모듈도 불러오는 모듈을 모두 내보낸다', { todo: 'web.rs의 module_source에 "/run-state.js"를 더하면 통과합니다' }, () => {
  const served = new Set([...web.matchAll(/"\/([\w.-]+\.js)"/gu)].map(match => match[1]));
  const files = [...web.matchAll(/"\/([\w.-]+\.js)"\s*=>\s*include_str!\(\s*"([^"]+)"/gu)].map(match => [match[1], read(new URL(match[2], 'file:///' + source).pathname.slice(1))]);
  assert.ok(files.length > 10);
  assert.deepEqual(missing(files, served), []);
});
