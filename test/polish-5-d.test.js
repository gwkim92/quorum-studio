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

test('5D2: 조용한 버튼은 테두리가 투명하고 쉬는 상태 배경이 --quiet-fill이며, 28px·좌우 9px·모서리 6px·12.5px·640 글자다', () => {
  const base = rule(css, '.quiet-button');
  assert.match(base, /min-height: var\(--control-h\);/);
  assert.match(base, /padding: 0 9px;/);
  assert.match(base, /border: 1px solid transparent;/, '테두리 두께는 남겨 높이를 지키고 색만 투명');
  assert.match(base, /background: var\(--quiet-fill\);/, '쉬는 상태 배경으로 라벨과 구분');
  assert.match(base, /border-radius: 6px;/);
  assert.match(base, /font-size: 12\.5px;/);
  // 풀 리뉴얼: 12.5px 한글 뭉침을 없애기 위해 font-weight를 580으로 다듬었다.
  assert.match(base, /font-weight: 580;/);
  const hover = rule(css, '.quiet-button:hover:not(:disabled)');
  assert.match(hover, /background: var\(--surface-hover\);/);
  assert.match(hover, /color: var\(--ink\);/);
  assert.doesNotMatch(hover, /border/, '올려도 테두리는 투명 그대로');
  assert.doesNotMatch(css, /\.quiet-button \{[^}]*min-height: 30px/, '옛 30px 높이는 남지 않는다');
  assert.match(narrowCss, /\.workspace :is\(\.quiet-button,[^)]*\)[^{]*\{ min-height: var\(--touch-h-sub\); \}/, '620px 이하에서는 지금처럼 40px');
  assert.match(css, /--quiet-fill: rgba\(15, 15, 20, 0\.05\);/, '토큰은 :root에 있는 값을 쓴다');
});

test('5D2: 아이콘이 붙은 조용한 버튼은 쉬는 상태 배경도 투명하고 16px 아이콘과 글자를 5px 간격으로 가운데에 놓는다', () => {
  const icon = rule(css, '.quiet-button.has-icon');
  assert.match(icon, /display: inline-flex;/);
  assert.match(icon, /align-items: center;/);
  assert.match(icon, /gap: 5px;/);
  assert.match(icon, /background: transparent;/);
  assert.doesNotMatch(icon, /border/, '테두리는 기본 규칙대로 투명');
  const svg = rule(css, '.quiet-button.has-icon svg');
  assert.match(svg, /width: 16px; height: 16px;/);
  assert.match(svg, /stroke: currentColor;/);
  assert.ok(css.indexOf('.quiet-button.has-icon {') > css.indexOf('.quiet-button {'), '아이콘 규칙이 기본 규칙 뒤에 와서 배경을 덮는다');
});

test('5D2: 켜진 상태(알림 켜짐, 복사됨)만 강조 테두리를 보이고 기본 규칙보다 뒤에 있다', () => {
  const notify = css.match(/\n\.notify-button\.is-active, \.notify-button\.is-active:hover:not\(:disabled\) \{[^}]*\}/)?.[0] || '';
  assert.match(notify, /border-color: var\(--accent-border\);/);
  assert.ok(css.indexOf(notify) > css.indexOf('.quiet-button.has-icon {'), '알림 켜짐이 아이콘 규칙 뒤');
  assert.match(rule(css, '.diff-header-actions .quiet-button.copied'), /border-color: var\(--accent-border\);/);
});

const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
const targeted = '.composer-toolbar:has(#clear-target-task:not([hidden]))';

test('5D: 작업을 대상으로 고르면 좁은 화면에서 고를 수 없는 모드 칸은 자리를 비우되 화면 읽기 프로그램에는 이유와 함께 남는다', () => {
  const gone = rule(narrowCss, targeted + ' .mode-seg-btn:disabled');
  assert.match(gone, /position: absolute; width: 1px; height: 1px;/);
  assert.match(gone, /clip-path: inset\(50%\);/, 'display: none이 아니라 화면에서만 뺀다');
  assert.doesNotMatch(gone, /display: none|visibility: hidden/);
  assert.match(rule(narrowCss, targeted + ' .mode-seg-btn'), /min-width: 56px; padding-inline: 10px;/);
  assert.doesNotMatch(css.slice(0, css.indexOf('@media (max-width: 620px)')), /mode-seg-btn:disabled \{ position: absolute/, '넓은 화면의 모드 칸 배치는 그대로다');
  assert.match(app, /const taskModeHint = '[^']+';/);
  assert.match(app, /btn\.title = !btn\.disabled \? '' : needsWorkspace \? folderHint : task \? taskModeHint : '';/, '꺼진 칸의 title이 이유를 전한다');
  assert.match(app, /btn\.disabled = Boolean\(opt\?\.disabled\);/, '꺼짐은 계속 disabled로 전한다');
});

test('5D: 작업을 대상으로 고른 입력 영역은 음수 여백 없이 구분선과 여백으로 두 줄을 나눈다', () => {
  // 풀 리뉴얼: 음수 여백(-2px/-1px)으로 두 줄이 몰리던 문제를 없애고 대상 줄 아래 구분선으로 분리했다.
  assert.match(narrowCss, /\.composer:has\(#clear-target-task:not\(\[hidden\]\)\) \{ padding-block: 6px; \}/);
  assert.match(narrowCss, /\.composer \.composer-toolbar:has\(#clear-target-task:not\(\[hidden\]\)\) \{ flex-wrap: wrap; gap: 6px 4px; padding-top: 4px; \}/);
  assert.match(narrowCss, /\.composer-toolbar:has\(#clear-target-task:not\(\[hidden\]\)\) \.composer-target \{ flex: 1 1 100%; padding-bottom: 6px; border-bottom: 1px solid var\(--line\); \}/);
  assert.match(narrowCss, /\.composer-target button \{ min-height: var\(--touch-h-sub\); \}/, '스플릿 보기·공용으로는 40px 조용한 버튼');
});

test('5D: 좁은 화면 세 목록의 가림막은 다크 테마에서 창 가림막과 같은 값이고 라이트는 그대로다', () => {
  assert.match(narrowCss, /\.message-actions::backdrop, \.header-more::backdrop, \.composer-tools::backdrop \{ background: rgba\(7, 10, 15, 0\.42\); \}/);
  assert.match(narrowCss, /:root\[data-theme="dark"\] :is\(\.message-actions, \.header-more, \.composer-tools\)::backdrop \{ background: rgba\(7, 10, 15, 0\.56\); \}/);
  assert.match(narrowCss, /@media \(prefers-color-scheme: dark\) \{\n\s+:root:is\(\[data-theme="system"\], :not\(\[data-theme\]\)\) :is\(\.message-actions, \.header-more, \.composer-tools\)::backdrop \{ background: rgba\(7, 10, 15, 0\.56\); \}/);
  assert.match(css, /dialog::backdrop \{ background: rgba\(7, 10, 15, 0\.56\);/, '창 가림막과 같은 값');
});

test('5D: 입력 아래 안내 줄 글자는 입력란 글자와 같은 세로줄 안에 있다', () => {
  assert.match(rule(css, '.composer-meta'), /padding: 6px 16px 0;/, '넓은 화면: 테두리 1 + 여백 10 + 입력란 5');
  assert.match(narrowCss, /\n  \.composer-meta \{ padding-inline: 12px; \}/, '620px 이하: 테두리 1 + 여백 6 + 입력란 5');
  assert.match(rule(css, '.composer-meta'), /color: var\(--muted\);/);
});

test('5D: + 목록의 에이전트 아이콘은 흐리게 하지 않고 에이전트 색 그대로다', () => {
  for (const id of ['anti', 'claude', 'codex']) assert.match(css, new RegExp('\\.tiny-mark\\.' + id + ' \\{ color: var\\(--' + id + '\\); \\}'));
  assert.doesNotMatch(css, /\.tiny-mark[^{]*\{[^}]*opacity/, '아이콘에 불투명도를 낮추는 규칙이 없다');
});

test('5D: 넓은 화면 도구 줄의 대상 선택·스플릿 보기·공용으로·+·모드 묶음은 보내기와 같은 32px 바깥 높이다', () => {
  assert.match(rule(css, '.composer-target select'), /height: 32px;/);
  assert.match(rule(css, '.composer-target button'), /min-height: 32px;/);
  assert.match(rule(css, '.composer-toolbar .composer-tools-trigger'), /width: 32px; height: 32px;/);
  const seg = rule(css, '.mode-segment');
  assert.match(seg, /padding: 1px;/, '모드 칸 28px + 여백 1px×2 + 테두리 1px×2 = 32px');
  assert.match(seg, /border: 1px solid var\(--line\);/);
  assert.match(rule(css, '.mode-seg-btn'), /min-height: var\(--control-h\);/, '모드 칸 자체는 28px 그대로');
  assert.match(rule(css, '.primary.send'), /width: 32px; height: 32px;/);
});

test('5D2: + 버튼은 테두리 없이 --quiet-fill 배경이고, 컴퓨터 사용이 켜졌을 때만 강조 테두리다', () => {
  const plus = rule(css, '.composer-toolbar .composer-tools-trigger');
  assert.match(plus, /border-color: transparent;/);
  assert.match(plus, /background: var\(--quiet-fill\);/);
  assert.match(rule(css, '.composer-toolbar .composer-tools-trigger:hover'), /background: var\(--surface-hover\);/);
  assert.match(css, /\.composer:has\(#computer-use:checked, #computer-use-label\.active\) \.composer-tools-trigger \{ border-color: var\(--accent-border\);/);
});

test('5D2: 620px 이하 작업 대상 입력 영역의 둘째 줄은 모드 묶음을 왼쪽에, 보내기를 오른쪽 끝에 둔다', () => {
  const row = rule(narrowCss, targeted + ' .send-controls');
  assert.match(row, /flex: 1 1 auto;/);
  assert.match(row, /justify-content: space-between;/);
  assert.match(row, /margin-left: 0;/);
  assert.doesNotMatch(css.slice(0, css.indexOf('@media (max-width: 620px)')), /:has\(#clear-target-task:not\(\[hidden\]\)\) \.send-controls/, '넓은 화면 도구 줄은 그대로');
});

test('5D2: 입력 아래 상태 글은 본문 색이고 앞에 6px 강조색 점이 붙으며, 오류는 글자와 점 모두 빨강이다', () => {
  assert.match(rule(css, '.status-line'), /color: var\(--body\);/);
  const dot = rule(css, '.status-line:not(:empty)::before');
  assert.match(dot, /width: 6px; height: 6px;/);
  assert.match(dot, /border-radius: 50%;/);
  assert.match(dot, /background: var\(--accent\);/);
  assert.match(rule(css, '.status-line.error'), /color: var\(--red\);/);
  assert.match(rule(css, '.status-line.error::before'), /background: currentColor;/);
});
