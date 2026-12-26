import test from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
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

// 불러오지 않은 이름은 그 줄을 지날 때에야 오류가 나고, 세션을 여는 곳처럼 오류를 삼키는 자리에서는 조용히 멈춥니다.
test('화면 모듈은 다른 모듈의 이름을 불러오지 않고 부르지 않는다', () => {
  const files = readdirSync(new URL('../public/', import.meta.url)).filter(name => name.endsWith('.js') && !name.startsWith('markdown'));
  const exported = new Set(files.flatMap(name => [...read('public/' + name).matchAll(/^export (?:async )?(?:function\*?|const|let|class) ([\w$]+)/gmu)].map(match => match[1])));
  assert.ok(exported.has('isUnread') && exported.size > 200);
  const lost = files.flatMap(name => {
    const code = read('public/' + name).replace(/\/\*[\s\S]*?\*\/|(?<=^|\s)\/\/.*$/gmu, '').replace(/'(?:[^'\\\n]|\\.)*'/gu, "''");
    const called = new Set([...code.matchAll(/(?<![.\w$])([\w$]+)\(/gu)].map(match => match[1]).filter(word => exported.has(word)));
    // 부르는 것 말고 이름이 한 번이라도 더 나오면(불러오기, 선언, 인수) 이 파일이 아는 이름입니다.
    return [...called].filter(word => !new RegExp(`(?:function\\*? |class )${word}\\b|(?<![.\\w$])${word}(?![\\w$(])`, 'u').test(code)).map(word => `${name} → ${word}`);
  });
  assert.deepEqual(lost, []);
});

test('Rust 호스트가 따로 내보내는 화면 모듈도 불러오는 모듈을 모두 내보낸다', () => {
  const served = new Set([...web.matchAll(/"\/([\w.-]+\.js)"/gu)].map(match => match[1]));
  const files = [...web.matchAll(/"\/([\w.-]+\.js)"\s*=>\s*include_str!\(\s*"([^"]+)"/gu)].map(match => [match[1], read(new URL(match[2], 'file:///' + source).pathname.slice(1))]);
  assert.ok(files.length > 10);
  assert.deepEqual(missing(files, served), []);
});
