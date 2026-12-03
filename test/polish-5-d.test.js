// 화면 마감 5차 D(버튼 공용 규칙, 입력 영역·목록)의 규칙: CSS·HTML·스크립트 구조를 DOM 없이 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
const rule = (source, selector) => {
  const at = source.indexOf(selector + ' {');
  assert.notEqual(at, -1, selector + ' 규칙이 있어야 한다');
  return source.slice(at, source.indexOf('}', at));
};
const block = (source, head) => {
  const at = source.indexOf(head);
  assert.notEqual(at, -1, head + ' 묶음이 있어야 한다');
  return source.slice(at, source.indexOf('\n}\n', at));
};
const narrowCss = block(css, '@media (max-width: 620px)');

test('5D: 조용한 버튼은 투명 배경에 쉬는 상태 테두리, 28px, 좌우 9px, 모서리 6px, 12.5px·640 글자다', () => {
  const base = rule(css, '.quiet-button');
  assert.match(base, /min-height: var\(--control-h\);/);
  assert.match(base, /padding: 0 9px;/);
  assert.match(base, /border: 1px solid var\(--line\);/, '쉬는 상태에도 테두리가 보여 라벨과 구분된다');
  assert.match(base, /border-radius: 6px;/);
  assert.match(base, /background: transparent;/);
  assert.match(base, /font-size: 12\.5px;/);
  assert.match(base, /font-weight: 640;/);
  assert.match(rule(css, '.quiet-button:hover:not(:disabled)'), /background: var\(--surface-hover\); border-color: var\(--line-strong\);/);
  assert.doesNotMatch(css, /\.quiet-button \{[^}]*min-height: 30px/, '옛 30px 높이는 남지 않는다');
  assert.match(narrowCss, /\.workspace :is\(\.quiet-button,[^)]*\)[^{]*\{ min-height: var\(--touch-h-sub\); \}/, '620px 이하에서는 지금처럼 40px');
});

test('5D: 아이콘이 붙은 조용한 버튼은 테두리가 투명하고 16px 아이콘과 글자를 5px 간격으로 가운데에 놓는다', () => {
  const icon = rule(css, '.quiet-button.has-icon');
  assert.match(icon, /display: inline-flex;/);
  assert.match(icon, /align-items: center;/);
  assert.match(icon, /gap: 5px;/);
  assert.match(icon, /border-color: transparent;/);
  const svg = rule(css, '.quiet-button.has-icon svg');
  assert.match(svg, /width: 16px; height: 16px;/);
  assert.match(svg, /stroke: currentColor;/);
  assert.ok(css.indexOf('.quiet-button.has-icon {') > css.indexOf('.quiet-button {'), '아이콘 규칙이 기본 규칙 뒤에 와서 테두리를 덮는다');
});
