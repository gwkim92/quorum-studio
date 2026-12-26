// 화면 마감 4차 D(입력 영역·팝오버 목록)의 배치 규칙: CSS·HTML·스크립트 구조를 DOM 없이 확인한다.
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
const narrowCss = block(css, '@media (max-width: 620px)');
const form = html.slice(html.indexOf('<form id="composer"'), html.indexOf('</form>'));
const toolbar = form.slice(form.indexOf('<div class="composer-toolbar">'));
const tools = html.slice(html.indexOf('<div id="composer-tools"'), html.indexOf('<button type="button" id="composer-full-access"'));
const permissions = html.slice(html.indexOf('<div id="permission-menu"'), html.indexOf('<button type="button" id="composer-gh-account"'));

test('D: 도구 줄에는 +, 권한, 계정, 받는 곳, 중단(실행 중), 보내기만 있고 멘션·이미지·컴퓨터 사용은 + 뒤 목록에 있다', () => {
  const outside = toolbar.replace(tools, '').replace(permissions, '');
  const controls = [...outside.matchAll(/<(button|select)\b[^>]*\bid="([^"]+)"/g)].map(m => m[2]);
  // 받는 곳은 작업이 생길 때 나타나므로, 늘 있는 단추들의 뒤로 옮겼습니다.
  assert.deepEqual(controls, ['composer-tools-trigger', 'composer-full-access', 'composer-gh-account', 'target-task', 'open-target-task', 'clear-target-task', 'stop', 'send']);
  assert.doesNotMatch(outside, /data-mode=|mode-menu|mode-segment/);
  for (const id of ['mentions', 'attach-image-btn', 'show-commands', 'computer-use-label']) assert.match(tools, new RegExp('id="' + id + '"'), id + '는 + 뒤 목록 안');
  assert.match(tools, /^<div id="composer-tools" class="composer-tools" popover aria-label="[^"]+"/);
  assert.match(html, /<button type="button" id="composer-tools-trigger" class="icon-button composer-tools-trigger" popovertarget="composer-tools" aria-label="에이전트 부르기, 첨부, 명령, 컴퓨터 사용 열기">/,
    '+ 버튼은 popovertarget으로 목록과 이어져 키보드·화면 읽기 프로그램에서 열린다');
  assert.match(rule(css, '.composer-toolbar .composer-tools-trigger'), /display: inline-grid;/, '넓은 화면에서도 + 버튼이 보인다');
  assert.match(css, /\.composer-tools:not\(:popover-open\) \{ display: none; \}/);
});

test('D: 컴퓨터 사용을 켜 두면 목록을 닫아도 + 버튼에 테두리가 남고, 실제로 쓰는 동안만 초록이다', () => {
  assert.match(rule(css, '.composer:has(#computer-use:checked) .composer-tools-trigger'), /border-color: var\(--ink\); color: var\(--ink\);/);
  assert.match(rule(css, '.composer:has(#computer-use-label.active) .composer-tools-trigger'), /border-color: var\(--accent-border\); background: var\(--accent-wash\); color: var\(--accent-ink\);/);
});

test('D: 컴퓨터 사용은 이름 왼쪽, 켜짐·꺼짐 스위치 오른쪽의 한 줄이고 의미는 체크박스(role=switch) 그대로다', () => {
  assert.match(tools, /<label class="computer-option" id="computer-use-label" hidden><span id="computer-use-text">컴퓨터 사용<\/span><input id="computer-use" type="checkbox" role="switch" aria-describedby="composer-hint"><\/label>/);
  const track = rule(css, '.composer-tools .computer-option input');
  assert.match(track, /width: 30px;/);
  assert.match(track, /height: 18px;/);
  assert.match(track, /border-radius: 999px;/);
  // 풀 리뉴얼: 모든 [role="switch"] 스위치가 공통 30×18 규칙을 쓰고, margin-left: auto는 입력 도구 목록 안 스위치에만 둔다.
  assert.match(css, /\.composer-tools \.computer-option input \{ margin-left: auto; \}/, '스위치는 줄 오른쪽 끝');
  assert.match(rule(css, '.composer-tools .computer-option input::before'), /clip-path: none;/, '체크 표시 대신 둥근 손잡이');
  assert.match(rule(css, '.composer-tools .computer-option input:checked::before'), /transform: translateX\(6px\);/);
  assert.match(app, /\$\('computer-use'\)\.onchange = event => toggleRoomComputerUse\(event\.currentTarget\.checked\);/, '방 설정에 즉시 반영');
});

test('D: 이미지·문서 첨부 버튼은 목록에 있고 입력란에서도 붙여넣을 수 있다', () => {
  assert.match(tools, /<button type="button" id="attach-image-btn" class="mention-chip attach-btn" title="[^"]*붙여넣[^"]*">이미지·문서 첨부<\/button>/);
  assert.match(app, /statusText\(attachBtn, uploadingAttachment \? '업로드 중…' : '이미지·문서 첨부'\);/);
  assert.match(app, /\$\('draft'\)\.addEventListener\('paste', event => \{/);
});

test('D: 받는 곳 선택은 브라우저 기본 화살표 대신 12px 칸, 선 1.5px 꺾쇠(.select-chevron)다', () => {
  assert.match(toolbar, /<span class="select-chevron"><select id="target-task" title="받는 곳" aria-describedby="composer-hint"><\/select><\/span>/);
  assert.match(rule(css, '.select-chevron > select'), /appearance: none;/);
  const icon = rule(css, '.select-chevron::after');
  assert.match(icon, /width: 12px;/);
  assert.match(icon, /height: 12px;/);
  assert.match(icon, /pointer-events: none;/, '꺾쇠를 눌러도 선택 상자가 열린다');
  const points = icon.match(/clip-path: polygon\(([^)]+)\);/)[1].split(',').map(p => p.trim().split(/\s+/).map(v => parseFloat(v) / 100 * 12));
  const stroke = Math.abs(points[4][1] - points[1][1]) / Math.SQRT2;
  assert.ok(Math.abs(stroke - 1.5) < 0.05, '선 굵기 1.5px(안쪽·바깥 꼭짓점 거리로 계산): ' + stroke);
  assert.match(rule(css, '\n.select-chevron'), /position: relative;/, '진행자 선택처럼 select를 마지막 자식으로 가진 요소에 붙이면 같은 모양이 된다');
});

// 변경 보기의 ⋯ 목록(.action-menu)도 같은 모양을 씁니다.
test('D: 팝오버 목록(입력 도구·메시지 동작·상단 ⋯·변경 보기 ⋯)의 항목은 테두리 없이 왼쪽 정렬이고, 높이는 목록 한 줄(32px)·좁은 화면 44px이다', () => {
  const head = ':is(.composer-tools, .message-actions, .header-more, .action-menu):popover-open :is(.mention-chip, .computer-option, .msg-action-btn):where(:not([hidden])),\n.header-more:popover-open > button:where(:not([hidden]))';
  const item = rule(css, head);
  assert.match(item, /justify-content: flex-start;/);
  assert.match(item, /text-align: left;/);
  assert.match(item, /min-height: var\(--row-h\);/);
  // 목록 한 줄의 높이(--row-h) 자체가 손가락과 좁은 창에서 44px이 되므로 목록에 따로 적지 않습니다.
  assert.match(css, /@media \(pointer: coarse\), \(max-width: 620px\) \{\n {2}:root \{[^}]*--row-h: var\(--touch-h\);/);
  assert.match(item, /border: 0;/);
  assert.match(item, /background: transparent;/);
  // hidden 속성과 진행 중인 답의 이어서 지시 숨김 규칙을 이기지 않도록 :where()로 우선순위를 낮춘다.
  assert.doesNotMatch(head.replaceAll(':where(:not([hidden]))', ''), /:not\(\[hidden\]\)/);
  const list = rule(css, ':is(.composer-tools, .message-actions, .header-more, .action-menu):popover-open');
  assert.match(list, /display: grid;/);
  assert.match(list, /background: var\(--surface\);/);
  assert.doesNotMatch(narrowCss, /\.msg-action-btn, \.header-more:popover-open > button:not\(\[hidden\]\) \{[^}]*border: 1px solid/, '좁은 화면에서 항목마다 테두리를 두던 규칙이 없다');
  assert.match(narrowCss, /\.message-actions:popover-open, \.anchored:popover-open, \.composer-tools:popover-open \{ position: fixed;/, '좁은 화면에서는 세 목록 모두 아래쪽 목록(상단 바의 창은 .anchored)');
  const more = html.slice(html.indexOf('<div id="header-more"'), html.indexOf('</div>', html.indexOf('<div id="header-more"')));
  assert.doesNotMatch(more, /<svg/, '상단 ⋯ 목록 글자는 모두 같은 자리에서 시작한다');
});

// 낮은 창도 입력창이 한 줄이라 같은 규칙을 씁니다.
const hintCss = css.slice(css.indexOf('@media (max-width: 620px), (max-height: 480px) {'));
test('D: 620px 이하에서 입력 안내 문구는 화면에서 빼고(설명은 유지) 상태 글이 있을 때만 그 줄을 둔다. 폴더 없는 방 안내는 그대로 보인다', () => {
  assert.match(hintCss, /^[^@]*@[^@]*\.composer-meta:not\(:has\(#set-folder:not\(\[hidden\]\), \.is-lost\)\) \.composer-hint-line \{ position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset\(50%\); white-space: nowrap; \}/);
  assert.match(hintCss, /^[^@]*@[^@]*\.composer-meta:not\(:has\(#set-folder:not\(\[hidden\]\), \.is-lost, #compose-status:not\(:empty\), #show-result:not\(\[hidden\]\)\)\) \{ padding: 0; \}/);
  assert.match(html, /<select id="target-task"[^>]*aria-describedby="composer-hint"/, '화면 읽기 프로그램은 계속 입력 안내를 읽는다');
  assert.match(html, /<span id="composer-hint">/);
  assert.match(app, /\$\('set-folder'\)\.hidden = lost \? studioPage : !needsWorkspace;/);
});

test('D: 390px에서 전송 버튼 너비와 높이는 44px을 유지한다', () => {
  assert.match(rule(css, ':root'), /--touch-h: 44px;/);
  // 높이와 너비를 따로 적지 않고 손가락과 좁은 창의 규칙이 정합니다.
  assert.match(css, /\.primary:is\(\.send, \.split-send\) \{ min-width: var\(--hit-h\); \}/);
});
