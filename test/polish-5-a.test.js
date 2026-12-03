// 화면 마감 5차 A(메시지): 코드 칩 줄바꿈 자리(순수 함수)와 메시지 배치 규칙을 DOM 없이 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { pathBreakParts } from '../public/markdown-text.js';

const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
const markdown = readFileSync(new URL('../public/markdown.js', import.meta.url), 'utf8');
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

test('5A: 파일 경로는 /·-·.·_ 바로 뒤에서만 나뉘고, 조각을 이으면 원문과 같다', () => {
  const path = 'src/features/checkout/payment-form/expiry_and_card.test.js';
  const parts = pathBreakParts(path);
  assert.deepEqual(parts, ['src/', 'features/', 'checkout/', 'payment-', 'form/', 'expiry_', 'and_', 'card.', 'test.', 'js']);
  assert.equal(parts.join(''), path);
  for (const part of parts.slice(0, -1)) assert.match(part, /[/._-]$/u, '조각은 구분자로 끝난다');
});

test('5A: 구분자가 이어지거나 끝에 있으면 그 사이를 나누지 않고, 빈 조각을 만들지 않는다', () => {
  assert.deepEqual(pathBreakParts('./x'), ['./', 'x']);
  assert.deepEqual(pathBreakParts('a//b'), ['a//', 'b']);
  assert.deepEqual(pathBreakParts('dir/'), ['dir/']);
  assert.deepEqual(pathBreakParts('calcTotal()'), ['calcTotal()']);
  assert.deepEqual(pathBreakParts(''), ['']);
  assert.deepEqual(pathBreakParts(undefined), ['']);
  for (const text of ['__init__.py', 'a-b-c', '한글/경로.md']) assert.equal(pathBreakParts(text).join(''), text);
});

test('5A: 코드 칩·파일 참조에 <wbr>을 넣고, 표 칸은 글자 중간 끊기를 최소 폭에 넣지 않는다', () => {
  assert.match(markdown, /import \{ configureMarkdown, pathBreakParts \} from '\.\/markdown-text\.js';/);
  assert.match(markdown, /querySelectorAll\(':is\(code, \.markdown-file\):not\(pre code\)'\)/, '코드 블록(pre) 안은 건드리지 않는다');
  assert.match(markdown, /document\.createElement\('wbr'\)/);
  assert.match(css, /\n\.markdown-table :is\(th, td\) \{ overflow-wrap: break-word; \}/);
  assert.match(rule(css, '.markdown-table :is(code, .markdown-file)'), /overflow-wrap: normal; word-break: normal;/);
  assert.match(rule(css, '.markdown-table'), /overflow: auto;/, '열이 모자라면 표가 자기 안에서 가로로 스크롤한다');
});

test('5A: 620px 이하 사용자 말풍선은 대화 폭 92%까지 넓고, 시각은 말풍선 아래 오른쪽이다', () => {
  const narrow = narrowCss();
  assert.match(narrow, /\.message\.user \{ display: flex; justify-content: flex-end; max-width: 92%; \}/);
  assert.match(narrow, /\.message\.user \.message-content \{ display: flex; flex-direction: column; align-items: flex-end;/);
  assert.match(narrow, /\.message\.user \.message-head \{ order: 1;/, '머리 줄(시각·⋯)은 말풍선 뒤(아래)로 간다');
  assert.match(css, /\n\.message-body \{[^}]*text-wrap: pretty; \}/, '마지막 줄에 글자 하나만 남는 줄바꿈을 피한다');
});

test('5A: 620px 이하 사용자 ⋯는 쉬는 상태에서 숨고, 누름·초점 때 보이며 탭 순서에는 남는다', () => {
  const narrow = narrowCss();
  const idle = narrow.match(/\.message\.user \.message-menu-trigger \{([^}]*)\}/)?.[1] || '';
  assert.match(idle, /opacity: 0;/);
  assert.doesNotMatch(idle, /display: none|visibility: hidden/, 'display·visibility로 숨기지 않아 키보드·화면 읽기 프로그램이 닿는다');
  assert.match(narrow, /\.message\.user:is\(\.is-revealed, :focus-within\) \.message-menu-trigger \{ opacity: 1; pointer-events: auto; \}/);
  assert.match(narrow, /\.message-menu-trigger \{ display: inline-grid;[^}]*width: var\(--touch-h\); height: var\(--touch-h\);/, '누르는 영역 44px은 그대로');
  assert.match(app, /if \(enableActions && item\.author === 'user'\) body\.addEventListener\('click', \(\) => \{ if \(!String\(getSelection\?\.\(\) \|\| ''\)\) revealUserActions\(article\); \}\);/);
  assert.match(app, /if \(!article\.contains\(event\.target\)\) article\.classList\.remove\('is-revealed'\);/, '메시지 밖을 누르면 다시 숨는다');
});

test('5A: 에이전트 ⋯는 쉬는 상태에서 --muted 색, 테두리·배경이 없다', () => {
  const trigger = narrowCss().match(/\n  \.message-menu-trigger \{([^}]*)\}/)?.[1] || '';
  assert.match(trigger, /border: 0;/);
  assert.match(trigger, /background: transparent;/);
  assert.match(trigger, /color: var\(--muted\);/);
});

test('5A: 아바타 아래 세로선은 메시지마다 긋지 않고, 펼친 묶음의 왼쪽 선 하나만 남는다', () => {
  assert.doesNotMatch(css, /\n *\.message:not\(\.user\)::after \{/);
  assert.doesNotMatch(css, /\.message\.is-short/);
  assert.doesNotMatch(app, /shortMessages|is-short/, '한 줄 메시지 판단(ResizeObserver)도 필요 없다');
  assert.match(rule(css, '.message-opinions-list'), /border-inline-start: 2px solid var\(--line\);/);
  assert.match(rule(css, '.message-retries-list'), /border-inline-start: 2px solid var\(--line\);/);
});

test('5A: 메시지 안 글자 버튼(작업 카드 동작, 코드 복사)은 공용 조용한 버튼 클래스를 쓴다', () => {
  assert.match(app, /button\('message-task task-pair quiet-button', '스플릿 보기'/);
  assert.match(app, /button\('message-task task-pair quiet-button', '이어서 지시'/);
  assert.match(markdown, /copyButton\.className = 'code-copy quiet-button';/);
  const task = rule(css, '.message-task');
  assert.doesNotMatch(task, /background|padding|font-size|border-radius/, '모양은 .quiet-button이 정한다');
});

test('5A: 작업 라벨·시스템 한 줄 알림은 12px 이상, 보조 색(--muted)이다', () => {
  assert.match(rule(css, '.message-task-label'), /color: var\(--muted\); font-size: var\(--text-min\);/);
  const system = rule(css, '.system-message');
  assert.match(system, /color: var\(--muted\);/);
  assert.match(system, /font-size: 12px;/);
});

test('5A 통합: 실패 종류 글자는 --ink이고, 빨간색은 꾸밈 아이콘이 맡으며 화면 읽기 프로그램은 "실패:"를 읽는다', () => {
  assert.match(rule(css, '.message-failure-kind'), /color: var\(--ink\);/, '라이트 테마 붉은 바탕에서도 4.5:1 이상');
  assert.match(rule(css, '.message-failure-icon'), /width: 14px; height: 14px;[^}]*color: var\(--red\);/);
  assert.match(css, /\.message-failure\.is-stopped :is\(\.message-failure-icon, \.message-failure-sr\) \{ display: none; \}/, '멈춘 응답은 실패 표시가 없다');
  assert.match(app, /line\.append\(failureIcon\(\), node\('span', 'sr-only message-failure-sr', '실패: '\), node\('span', 'message-failure-kind'\)/);
  assert.match(app, /'aria-hidden': 'true', focusable: 'false'/, '아이콘은 화면 읽기 프로그램이 건너뛴다');
  assert.doesNotMatch(app, /innerHTML = '<svg/, '아이콘은 DOM으로 만든다(CSP)');
});

test('5A 통합: 코드 블록 머리는 복사 버튼(조용한 버튼 28px)이 들어가도 위아래 여백 3px로 높이를 지킨다', () => {
  assert.match(rule(css, '.code-block-header'), /padding: 3px 8px 3px 11px;/);
});

// 5차 보정 A: 조용한 버튼은 쉬는 상태 테두리를 기본 규칙(D)이 정한다. A 선택자는 테두리·배경을 다시 주지 않는다.
const rulesFor = (source, pattern) => [...source.matchAll(/(^|\n)([^{}\n@][^{}]*?) \{([^{}]*)\}/g)]
  .filter(([, , selector]) => pattern.test(selector))
  .map(([, , selector, body]) => ({ selector: selector.trim(), body }));

test('5A2: 스플릿 보기·이어서 지시·코드 복사에 구역 선택자로 테두리·배경을 주지 않는다(켜진 상태 .copied는 예외)', () => {
  const zone = rulesFor(css, /\.message-task(?!-)|\.code-copy/);
  assert.ok(zone.length >= 2, '자리·켜진 상태 규칙은 남는다');
  for (const { selector, body } of zone) {
    if (/\.copied/.test(selector)) continue;
    assert.doesNotMatch(body, /(^|;|\s)(border(-color|-width|-style)?|background(-color)?|box-shadow|outline):/, selector + '는 모양을 덮지 않는다');
  }
  assert.match(css, /\.code-copy\.copied, \.code-copy\.copied:hover:not\(:disabled\) \{ background: var\(--accent-wash\); border-color: var\(--accent-border\);/);
  assert.match(rule(css, '.code-block-header'), /padding: 3px 8px 3px 11px;/, '머리 높이는 35px 안팎 그대로');
});

test('5A2: 확인할 내용 카드는 제목만 강조색이고 질문 문장은 본문 색(--body)이다', () => {
  assert.match(rule(css, '.message-questions'), /color: var\(--body\);/);
  assert.doesNotMatch(rule(css, '.message-questions'), /color: var\(--accent-ink\);/);
  assert.match(css, /\n\.message-questions > strong \{ color: var\(--accent-ink\); \}/);
  assert.match(app, /questions\.replaceChildren\(node\('strong', '', '확인할 내용'\), options\);/, '제목은 카드 바로 아래 strong');
  const option = rule(css, '.question-option');
  assert.match(option, /border: 1px solid var\(--accent-border\);/, '선택지 버튼 모양은 그대로');
  assert.match(option, /color: var\(--accent-ink\);/);
});
