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

test('D: 도구 줄에는 보낼 대상, +, 모드 4칸, 보내기(실행 중에는 중단)만 있고 멘션·이미지·컴퓨터 사용은 + 뒤 목록에 있다', () => {
  const outside = toolbar.replace(tools, '');
  const controls = [...outside.matchAll(/<(button|select)\b[^>]*\bid="([^"]+)"/g)].map(m => m[2]);
  // 자동 방식: 620px 이하 공용 대상에서 모드 칸을 접는 버튼(mode-menu-trigger)이 모드 칸 앞에 더해졌습니다. 시트 항목에는 id가 없습니다.
  assert.deepEqual(controls, ['target-task', 'open-target-task', 'clear-target-task', 'composer-tools-trigger', 'composer-full-access', 'composer-gh-account', 'mode-menu-trigger', 'mode', 'send', 'stop'],
    '스플릿 보기·공용으로는 작업을 골랐을 때만, mode 선택은 화면 읽기 프로그램용(sr-only), 중단은 실행 중에만 보인다');
  // 자동 방식(자동 · 논의 · 협업 · 계획 · 작업)이 생겨 4칸에서 5칸이 됐습니다.
  assert.equal([...outside.matchAll(/class="mode-seg-btn/g)].length, 5);
  for (const id of ['mentions', 'attach-image-btn', 'computer-use-label']) assert.match(tools, new RegExp('id="' + id + '"'), id + '는 + 뒤 목록 안');
  assert.match(tools, /^<div id="composer-tools" class="composer-tools" popover aria-label="[^"]+"/);
  assert.match(html, /<button type="button" id="composer-tools-trigger" class="icon-button composer-tools-trigger" popovertarget="composer-tools" aria-label="멘션 · 이미지 첨부 · 컴퓨터 사용 열기">/,
    '+ 버튼은 popovertarget으로 목록과 이어져 키보드·화면 읽기 프로그램에서 열린다');
  assert.match(rule(css, '.composer-toolbar .composer-tools-trigger'), /display: inline-grid;/, '넓은 화면에서도 + 버튼이 보인다');
  assert.match(css, /\.composer-tools:not\(:popover-open\) \{ display: none; \}/);
  assert.match(css, /\.composer:has\(#stop:not\(\[hidden\]\)\) #send \{ display: none; \}/, '실행 중에는 중단이 보내기 자리를 대신한다');
});

test('D: 컴퓨터 사용이 켜져 있거나 실행 중이면 목록을 닫아도 + 버튼이 강조색이다', () => {
  const on = rule(css, '.composer:has(#computer-use:checked, #computer-use-label.active) .composer-tools-trigger');
  assert.match(on, /border-color: var\(--accent-border\);/);
  assert.match(on, /background: var\(--accent-wash\);/);
  assert.match(on, /color: var\(--accent-ink\);/);
});

test('D: 컴퓨터 사용은 이름 왼쪽, 켜짐·꺼짐 스위치 오른쪽의 한 줄이고 의미는 체크박스(role=switch) 그대로다', () => {
  assert.match(tools, /<label class="computer-option" id="computer-use-label" hidden><span id="computer-use-text">컴퓨터 사용<\/span><input id="computer-use" type="checkbox" role="switch" aria-describedby="mode-hint"><\/label>/);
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

test('D: 이미지 첨부는 목록 안 글자 버튼이고 ⌘V 붙여넣기 첨부는 그대로다', () => {
  assert.match(tools, /<button type="button" id="attach-image-btn" class="mention-chip attach-btn" title="입력란에 ⌘V로 붙여넣어도 첨부됩니다.">이미지 첨부<\/button>/);
  assert.match(app, /statusText\(attachBtn, uploadingAttachment \? '업로드 중…' : '이미지 첨부'\);/);
  assert.match(app, /\$\('draft'\)\.addEventListener\('paste', event => \{/);
});

test('D: 보낼 대상 선택은 브라우저 기본 화살표 대신 12px 칸, 선 1.5px 꺾쇠(.select-chevron)다', () => {
  assert.match(toolbar, /<span class="select-chevron"><select id="target-task" title="보낼 대상" aria-describedby="mode-hint"><\/select><\/span>/);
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

test('D: 세 팝오버 목록(입력 도구·메시지 동작·상단 ⋯)의 항목은 테두리 없이 왼쪽 정렬, 높이 44px이다', () => {
  const head = ':is(.composer-tools, .message-actions, .header-more):popover-open :is(.mention-chip, .computer-option, .msg-action-btn):where(:not([hidden])),\n.header-more:popover-open > button:where(:not([hidden]))';
  const item = rule(css, head);
  assert.match(item, /justify-content: flex-start;/);
  assert.match(item, /text-align: left;/);
  assert.match(item, /height: 44px;/);
  assert.match(item, /border: 0;/);
  assert.match(item, /background: transparent;/);
  // hidden 속성과 메시지 구역의 task-pair 숨김 규칙을 이기지 않도록 :where()로 우선순위를 낮춘다.
  assert.doesNotMatch(head.replaceAll(':where(:not([hidden]))', ''), /:not\(\[hidden\]\)/);
  const list = rule(css, ':is(.composer-tools, .message-actions, .header-more):popover-open');
  assert.match(list, /display: grid;/);
  assert.match(list, /background: var\(--surface\);/);
  assert.doesNotMatch(narrowCss, /\.msg-action-btn, \.header-more:popover-open > button:not\(\[hidden\]\) \{[^}]*border: 1px solid/, '좁은 화면에서 항목마다 테두리를 두던 규칙이 없다');
  assert.match(narrowCss, /\.message-actions:popover-open, \.header-more:popover-open, \.composer-tools:popover-open \{ position: fixed;/, '좁은 화면에서는 세 목록 모두 아래쪽 목록');
  assert.match(css, /\.header-more:popover-open > button > svg \{ display: none; \}/, '상단 ⋯ 목록 글자는 모두 같은 자리에서 시작한다(통합 검색 돋보기 제외)');
});

test('D: 620px 이하에서 모드 안내 문구는 화면에서 빼고(설명은 유지) 상태 글이 있을 때만 아래 줄을 둔다. 폴더 없는 방 안내는 그대로 보인다', () => {
  assert.match(narrowCss, /\.composer-meta:not\(:has\(#set-folder:not\(\[hidden\]\)\)\) \.mode-hint-line \{ position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset\(50%\); white-space: nowrap; \}/);
  assert.match(narrowCss, /\.composer-meta:not\(:has\(#set-folder:not\(\[hidden\]\)\)\):has\(#compose-status:empty\) \{ min-height: 0; padding: 0; \}/);
  assert.match(html, /<select id="target-task"[^>]*aria-describedby="mode-hint"/, '화면 읽기 프로그램은 계속 모드 안내를 읽는다');
  assert.match(html, /<span id="mode-hint">/);
  assert.match(app, /\$\('set-folder'\)\.hidden = \$\('mode-hint'\)\.textContent !== folderHint;/);
});

test('D: 390px에서 모드 칸 하나는 44px 이상이다', () => {
  assert.match(narrowCss, /\.mode-seg-btn \{ min-height: var\(--touch-h-sub\); min-width: 44px;/);
  assert.match(narrowCss, /\.mode-segment \{ padding: 0; gap: 0; \}/);
});
