// 화면 마감 4차 B(상단 바·상태 보드·사이드바): 순수 함수와 CSS·HTML·앱 구조를 DOM 없이 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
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
const narrowCss = () => block(css, '@media (max-width: 620px)');

test('B: 620px 이하에서 팀 창은 아래쪽 목록으로 열리고 팀 단추가 없는 폭에서는 ⋯ 목록에서 연다', () => {
  const narrow = narrowCss();
  // 에이전트 줄과 진행자 선택의 44px은 손가락과 좁은 창의 규칙 하나가 정합니다(test/touch-sizes.test.js).
  assert.match(narrow, /\.anchored:popover-open[^{]*\{ position: fixed; inset: auto 10px/);
  assert.match(html, /class="mobile-only"[^>]*popovertarget="team-popover"|popovertarget="team-popover"[^>]*class="mobile-only"/, '팀 단추가 없는 폭에서는 ⋯ 목록에서 연다');
});

test('B: 진행자 선택은 공통 꺾쇠 클래스(.select-chevron)를 select를 마지막 자식으로 둔 감싸는 요소에 붙인다', () => {
  const chip = html.slice(html.indexOf('<label class="coordinator-chip'), html.indexOf('</label>', html.indexOf('<label class="coordinator-chip')));
  assert.match(chip, /^<label class="coordinator-chip" id="room-coordinator-wrap" hidden>\s*<span[^>]*>진행자<\/span>/, '보이는 글자가 곧 이름이다');
  assert.match(chip, /<span class="select-chevron"><select id="room-coordinator-select">[\s\S]*<\/select><\/span>\s*$/, 'select가 마지막 자식');
  assert.doesNotMatch(rule(css, '.coordinator-chip select'), /background:|padding:/, '공통 꺾쇠의 오른쪽 여백·배경을 덮어쓰지 않는다');
});

test('B: 요청 막대 아래 16px 흐림 띠는 대화 배경색에서 투명으로 흐리고 누르는 동작을 막지 않는다', () => {
  const fade = rule(css, '.request-bar::before');
  assert.match(fade, /top: calc\(100% \+ 1px\);/, '막대 아래 선 바로 밑에서 시작한다');
  assert.match(fade, /height: 16px;/);
  assert.match(fade, /background: linear-gradient\(to bottom, var\(--paper\) 3px, transparent\);/, '선 바로 밑 3px은 배경색 그대로');
  assert.match(fade, /pointer-events: none;/);
});

test('B: 사이드바에서 선택된 방 제목은 굵기를 바꾸지 않아 선택 안 된 때보다 짧게 잘리지 않는다', () => {
  assert.doesNotMatch(rule(css, '.room-link[aria-current="page"]'), /font-weight/);
});
