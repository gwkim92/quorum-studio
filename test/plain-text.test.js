// npm 없이 빌드한 앱은 markdown.js 대신 plain-text.js를 보냅니다. 이름이 하나라도 빠지면 화면이 아예 열리지 않습니다.
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import test from 'node:test';

const folders = ['../public/', '../crates/quorum-native/src/'].map(path => new URL(path, import.meta.url));
const exportsOf = source => [...source.matchAll(/^export (?:async )?(?:function|const) (\w+)/gmu)].map(([, name]) => name);

test('마크다운 없이 빌드한 앱에도 화면이 가져오는 것이 모두 있다', () => {
  const wanted = new Set();
  for (const folder of folders) for (const file of readdirSync(folder).filter(name => name.endsWith('.js'))) {
    for (const [, names] of readFileSync(new URL(file, folder), 'utf8').matchAll(/^import \{([^}]*)\} from '\.\/markdown\.js'/gmu)) {
      for (const name of names.split(',')) wanted.add(name.trim().split(' ')[0]);
    }
  }
  assert.ok(wanted.size > 3, [...wanted].join(', '));
  const [plain, full] = [new URL('plain-text.js', folders[1]), new URL('markdown.js', folders[0])].map(file => exportsOf(readFileSync(file, 'utf8')));
  assert.deepEqual([...wanted].filter(name => !plain.includes(name)), []);
  assert.deepEqual([...wanted].filter(name => !full.includes(name)), []);
});
