// 화면 마감 3차(H1·C1·B1·T1·D1·S1)의 배치 규칙: 순수 함수와 CSS·HTML 구조를 DOM 없이 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { shortPath } from '../public/layout-rules.js';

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

test('H1: 상단 바 폴더는 마지막 두 단계만 보이고, 줄였으면 앞에 …/를 붙인다', () => {
  assert.equal(shortPath('/Users/me/projects/checkout/web'), '…/checkout/web');
  assert.equal(shortPath('/tmp/work-a'), '/tmp/work-a', '두 단계 이하면 그대로');
  assert.equal(shortPath('work-a'), 'work-a');
  assert.equal(shortPath('/a/b/c/'), '…/b/c', '끝의 / 는 단계로 세지 않는다');
  assert.equal(shortPath(''), '');
  assert.equal(shortPath(undefined), '');
  assert.match(app, /\$\('workspace-detail'\)\.textContent = room\.workspace && !room\.demo \? shortPath\(room\.workspace\) : detail;/);
  assert.match(app, /\$\('workspace-detail'\)\.title = room\.workspace \|\| '';/, '전체 경로는 title로 본다');
});

test('H1: 모델 정보가 없으면 모델 기록 없음 같은 자리 표시 문구를 화면·화면 읽기 설명 어디에도 두지 않는다', () => {
  assert.doesNotMatch(app, /['"`]모델 기록 없음['"`]/);
  assert.doesNotMatch(html, /모델 기록 없음/);
  assert.match(app, /if \(!model\?\.id\) return room\?\.demo \? '모델 호출 없음' : '';/);
  assert.match(app, /model\.hidden = !item\.model\?\.id;/, '메시지 머리줄의 모델 칸은 모델이 있을 때만 보인다');
  assert.match(app, /\$\('split-task-model'\)\.hidden = !modelText\(task\.model\);/);
  assert.match(app, /\$\('task-dialog-model'\)\.hidden = !modelText\(task\.model\);/);
});

test('H1: 퍼센트 칩은 컨텍스트 사용률임을 화면 읽기 프로그램과 title로 알린다', () => {
  assert.match(app, /badge\.append\(node\('span', 'sr-only', '컨텍스트 사용 '\)/);
  assert.match(app, /badge\.title = '컨텍스트 사용률 · ' \+ ctx\.title;/);
});

test('H1: 에이전트 줄과 진행자 선택은 상단 바 안에 있고, 좁은 상단 바에서는 한 줄로 내려간다', () => {
  const header = html.slice(html.indexOf('<header class="workspace-header">'), html.indexOf('</header>'));
  for (const id of ['room-title', 'workspace-detail', 'telemetry-bar', 'room-models', 'room-coordinator-select']) assert.match(header, new RegExp('id="' + id + '"'));
  const title = header.slice(header.indexOf('<div class="title-line">'), header.indexOf('</div>', header.indexOf('<div class="title-line">')));
  assert.match(title, /id="workspace-detail"/, '넓은 상단 바에서는 폴더가 제목 줄에 붙는다');
  assert.match(rule(css, '.workspace-header'), /container: workspace-head \/ inline-size;/);
  assert.match(rule(css, '.workspace-head'), /grid-template-areas: "menu title coord actions" "team team team team";/);
  assert.match(css, /\.telemetry-bar \{ display: contents; \}/);
  const narrowHead = block(css, '@container workspace-head (max-width: 699px)');
  assert.match(narrowHead, /\.workspace-detail \{ flex-basis: 100%; \}/);
  assert.match(narrowHead, /\.telemetry-bar \{ grid-area: team; display: flex;/);
  assert.match(rule(css, '.room-models'), /flex-wrap: nowrap;/, '에이전트 줄은 줄바꿈하지 않는다');
  const tiny = block(css, '@container workspace-head (max-width: 519px)');
  assert.match(tiny, /\.room-model-id \{ position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset\(50%\); \}/, '아주 좁으면 모델 이름은 화면 읽기 프로그램에만 남긴다');
});

test('C1: 보낼 대상은 도구 줄 맨 앞의 작은 선택이고, 입력 상자는 입력란과 도구 줄 2단이다', () => {
  const form = html.slice(html.indexOf('<form id="composer"'), html.indexOf('</form>'));
  const toolbar = form.slice(form.indexOf('<div class="composer-toolbar">'));
  assert.ok(form.indexOf('id="draft"') < form.indexOf('<div class="composer-toolbar">'), '입력란 다음에 도구 줄이 온다');
  assert.ok(toolbar.indexOf('id="composer-target"') < toolbar.indexOf('class="composer-left-tools"'), '대상 선택이 도구 줄 맨 앞에 있다');
  for (const id of ['target-task', 'open-target-task', 'clear-target-task']) assert.match(toolbar, new RegExp('id="' + id + '"'), id + '는 도구 줄 안에서 그대로 쓴다');
  assert.match(toolbar, /<label for="target-task" class="sr-only">보낼 대상<\/label>/, '이름표는 화면 읽기 프로그램에 남긴다');
  assert.match(toolbar, /<select id="target-task" title="보낼 대상"/);
  const select = rule(css, '.composer-target select');
  assert.match(select, /field-sizing: content;/);
  assert.match(select, /height: var\(--control-h\);/, '넓은 화면에서 28px(32px 이하)');
  assert.match(narrowCss(), /\.composer-target select \{ height: var\(--touch-h-sub\);/, '620px 이하에서 40px');
});

test('C1: 대상 선택이 있으면 더 넓은 폭부터 + 버튼 뒤로 모으고, 작업을 고르면 좁은 화면에서만 대상이 한 줄을 차지한다', () => {
  const wide = block(css, '@container composer (max-width: 640px)');
  assert.match(wide, /\.composer:has\(#composer-target:not\(\[hidden\]\)\) \.composer-tools-trigger \{ display: inline-grid; \}/);
  assert.match(wide, /\.composer:has\(#composer-target:not\(\[hidden\]\)\) \.composer-toolbar \{ flex-wrap: nowrap; \}/);
  assert.match(css, /\.composer-left-tools:not\(:has\(#mentions:not\(\[hidden\]\), #attach-image-btn:not\(\[hidden\]\), #computer-use-label:not\(\[hidden\]\)\)\) \{ display: none; \}/, '+ 묶음이 비면 + 버튼째 숨긴다');
  assert.match(narrowCss(), /\.composer \.composer-toolbar:has\(#clear-target-task:not\(\[hidden\]\)\) \{ flex-wrap: wrap; \}/);
  assert.match(app, /\$\('open-target-task'\)\.hidden = !task;/);
  assert.match(app, /\$\('clear-target-task'\)\.hidden = !task;/);
});

test('B1: 펼친 보드는 큰 그림자로 떠 있고, 좁은 화면에서는 화면 높이의 32% 안에 든다', () => {
  assert.match(rule(css, '.room-brief-body'), /box-shadow: var\(--shadow-lg\);/);
  assert.match(narrowCss(), /\.room-brief-body \{ left: 6px; right: 6px; max-height: calc\(32dvh - 44px\); \}/);
});

test('B1: 입력 영역 바로 위 24px 띠에서 대화가 배경색으로 흐려지고, 띠는 클릭을 막지 않는다', () => {
  assert.match(rule(css, '.composer-area'), /position: relative;/);
  const fade = rule(css, '.composer-area::before');
  assert.match(fade, /bottom: 100%; height: 24px;/);
  assert.match(fade, /background: linear-gradient\(to bottom, transparent, var\(--paper\)\);/, '대화 배경(--paper)과 같은 색으로 흐린다');
  assert.match(fade, /pointer-events: none;/);
});

test('T1: 작업 카드는 제목·메타 한 줄·마지막 메시지 한 줄이고, 상태 아이콘은 제목 첫 줄 높이에 맞춘다', () => {
  const render = app.slice(app.indexOf('function renderTasks()'), app.indexOf('function renderMcpPermissions'));
  assert.doesNotMatch(render, /task-arrow|task-preview-meta|'마지막 · '/, '화살표와 따로 된 마지막 줄을 없앤다');
  assert.match(render, /node\('span', 'task-time', when\)/, '시각은 메타 줄 안의 보조 글자다');
  assert.match(render, /\[people\[task\.agent\]\.name, taskStates\[task\.status\], modelText\(task\.model\)\]\.filter\(Boolean\)\.join\(' · '\)/);
  assert.match(rule(css, '.task-card'), /grid-template-columns: 18px minmax\(0, 1fr\);[^}]*align-items: start;/);
  assert.match(rule(css, '.task-mark'), /height: 18px;/);
  assert.match(rule(css, '.task-title'), /line-height: 18px;/, '아이콘 높이와 제목 첫 줄 높이가 같다');
  assert.match(rule(css, '.task-meta'), /color: var\(--muted\);[^}]*font-weight: 400;/);
  assert.match(rule(css, '.task-preview'), /text-overflow: ellipsis; white-space: nowrap;/, '마지막 메시지는 한 줄');
  assert.match(rule(css, '.task-item'), /grid-template-columns: minmax\(0, 1fr\) auto;/, '이어서 지시는 카드 오른쪽 위');
});
