// 실행 이야기의 모양 가운데 숫자로 정한 것: 글자 대비, 줄바꿈, 휴대폰에서 대화에 남기는 자리, 누르는 자리.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8').replace(/\/\*[\s\S]*?\*\//gu, '');
const story = css.slice(css.indexOf('\n.state-mark {'));
// 고른 이름의 규칙을 모두 모읍니다. 뒤에 온 값이 앞의 값을 덮습니다.
function style(source, selector) {
  const found = {};
  for (const [, names, body] of source.matchAll(/([^{}]+)\{([^{}]*)\}/gu)) {
    if (!names.split(/,(?![^(]*\))/u).some(name => name.trim() === selector)) continue;
    for (const line of body.split(';')) { const at = line.indexOf(':'); if (at > 0) found[line.slice(0, at).trim()] = line.slice(at + 1).trim(); }
  }
  return found;
}

test('결과 카드의 파일 줄에서 바뀐 줄 수는 긴 경로 옆에서도 꺾이지 않는다', () => {
  const { flex, 'white-space': wrap } = style(story, '.run-card .diff-stat');
  assert.deepEqual([flex, wrap], ['none', 'nowrap']);
});
