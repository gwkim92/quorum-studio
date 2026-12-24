import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const read = name => readFileSync(new URL('../public/' + name, import.meta.url), 'utf8');

// app.js는 불러오는 동안 $('…')에 바로 손을 댑니다. 하나라도 index.html에 없으면 화면 전체가 멈춥니다.
test('app.js가 이름으로 찾는 요소는 모두 index.html에 있다', () => {
  const ids = new Set([...read('index.html').matchAll(/\bid="([^"]+)"/gu)].map(match => match[1]));
  const wanted = [...read('app.js').matchAll(/\$\('([\w-]+)'\)(?!\?\.)/gu)].map(match => match[1]);
  assert.ok(wanted.length > 100);
  assert.deepEqual([...new Set(wanted.filter(id => !ids.has(id)))], []);
});
