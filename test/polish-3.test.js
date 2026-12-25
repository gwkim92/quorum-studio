// 화면 마감 3차(H1·C1·B1·T1·D1·S1)의 배치 규칙: 순수 함수와 CSS·HTML 구조를 DOM 없이 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { shortPath, splitPath } from '../public/layout-rules.js';
import { diffDisplayLines } from '../public/diff.js';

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

test('H1: 상단 바는 한 줄이고 폴더, 에이전트, 진행자는 단추로 여는 창 안에 있다', () => {
  const header = html.slice(html.indexOf('<header class="workspace-header">'), html.indexOf('</header>'));
  const row = header.slice(0, header.search(/ popover(=|\s|>)/));
  assert.match(row, /id="room-title"/);
  for (const id of ['workspace-detail', 'telemetry-bar', 'room-models', 'room-coordinator-select']) {
    assert.match(header, new RegExp('id="' + id + '"'));
    assert.doesNotMatch(row, new RegExp('id="' + id + '"'), id + ': 제목이 줄어들지 않도록 상단 바 줄에는 두지 않는다');
  }
  assert.match(rule(css, '.workspace-header'), /container: workspace-head \/ inline-size;/);
  assert.match(rule(css, '.workspace-head'), /display: flex;[^}]*height: calc\(var\(--head-h\) - 1px\);/, '줄바꿈 없는 한 줄');
});

test('C1: 받는 곳은 권한과 계정 뒤의 작은 선택이고, 입력 상자는 입력란과 도구 줄 2단이다', () => {
  const form = html.slice(html.indexOf('<form id="composer"'), html.indexOf('</form>'));
  const toolbar = form.slice(form.indexOf('<div class="composer-toolbar">'));
  assert.ok(form.indexOf('id="draft"') < form.indexOf('<div class="composer-toolbar">'), '입력란 다음에 도구 줄이 온다');
  // 맨 앞에 있으면 첫 작업이 생길 때 +와 권한이 86px 밀려, 누르려던 단추가 달아났습니다.
  for (const id of ['composer-tools-trigger', 'composer-full-access', 'composer-gh-account']) assert.ok(toolbar.indexOf('id="' + id + '"') < toolbar.indexOf('id="composer-target"'), id);
  for (const id of ['target-task', 'open-target-task', 'clear-target-task']) assert.match(toolbar, new RegExp('id="' + id + '"'), id + '는 도구 줄 안에서 그대로 쓴다');
  assert.match(toolbar, /<label for="target-task" class="sr-only">받는 곳<\/label>/, '이름표는 화면 읽기 프로그램에 남긴다');
  assert.match(toolbar, /<select id="target-task" title="받는 곳"/);
  const select = rule(css, '.composer-target select');
  assert.match(select, /field-sizing: content;/);
  assert.match(select, /height: 32px;/, '넓은 화면에서 32px(5차 D: 같은 줄의 +·모드 묶음·보내기와 같은 높이)');
});

test('C1: 받는 곳이 있어도 도구 줄은 어느 폭에서나 한 줄이고, 좁은 창에서는 + 목록과 입력란 위의 줄이 대신한다', () => {
  assert.match(rule(css, '.composer-toolbar'), /flex-wrap: nowrap;/);
  assert.match(html, /id="composer-tools"[\s\S]*id="show-commands"/, '작업 대상을 고른 뒤에도 명령 목록은 + 뒤에 남는다');
  assert.doesNotMatch(css, /\.composer-left-tools:not\(:has\([^}]*display: none;/);
  // 줄을 나누면 중단이 나타날 때 입력창의 높이가 바뀌므로, 좁은 창에서도 나누지 않습니다.
  assert.doesNotMatch(css, /\.composer-toolbar[^{}]*\{[^}]*flex-wrap: wrap;/);
  // 낮은 창의 입력창은 한 줄이라 받는 곳도 + 목록으로 갑니다.
  assert.match(css, /@media \(max-width: 820px\), \(max-height: 480px\) \{\n {2}body:not\(\.native-ready\) \.composer-target \{ display: none; \}/);
  assert.match(html, /<label class="computer-option target-option" id="target-task-row" hidden><span>받는 곳<\/span><span class="select-chevron"><select id="target-task-menu"><\/select><\/span><\/label>/);
  assert.match(app, /\$\('open-target-task'\)\.hidden = !task;/);
  assert.match(app, /\$\('clear-target-task'\)\.hidden = !task;/);
  assert.match(app, /\$\('composer-target-line'\)\.hidden = !task;/);
});

// 4차 B가 390px 상한을 32%에서 45% 이하로 바꿨고(넓은 화면과 같은 40%), 라이트 테마용 가까운 그림자를 겹쳤다(test/polish-4-b.test.js).
test('B1: 펼친 보드는 큰 그림자로 떠 있고, 좁은 화면에서는 넓은 화면과 같은 높이 상한을 쓴다', () => {
  assert.match(rule(css, '.room-brief-body'), /box-shadow: var\(--shadow-md\), var\(--shadow-lg\);/);
  assert.match(narrowCss(), /\.room-brief-body \{ left: 6px; right: 6px; \}/);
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
  assert.match(app, /function assignedName\(task\) \{\s*return people\[task\.agent\]\?\.name \|\| '에이전트 미정';/);
  assert.match(render, /\[assignedName\(task\), taskStates\[task\.status\], modelText\(task\.model\)\]\.filter\(Boolean\)\.join\(' · '\)/);
  assert.match(rule(css, '.task-card'), /grid-template-columns: 18px minmax\(0, 1fr\);[^}]*align-items: start;/);
  assert.match(rule(css, '.task-mark'), /height: 18px;/);
  assert.match(rule(css, '.task-title'), /line-height: 18px;/, '아이콘 높이와 제목 첫 줄 높이가 같다');
  assert.match(rule(css, '.task-meta'), /color: var\(--muted\);[^}]*font-weight: 400;/);
  assert.match(rule(css, '.task-preview'), /text-overflow: ellipsis; white-space: nowrap;/, '마지막 메시지는 한 줄');
  // Phase 6 다듬기: 이어서 지시는 모든 작업에서 본문 아래 버튼 줄에 둡니다(제목을 두 줄로 밀지 않게).
  assert.match(rule(css, '.task-item'), /grid-template-columns: minmax\(0, 1fr\);/, '본문은 전체 폭이고 버튼 줄은 아래');
});

test('D1: Diff 화면은 파일 머리 줄(diff --git, index, ---, +++)을 빼고, 더한·뺀 줄 수도 그 밖에서만 센다', () => {
  const raw = [
    'diff --git a/src/app.js b/src/app.js',
    'index 1111111..2222222 100644',
    '--- a/src/app.js',
    '+++ b/src/app.js',
    '@@ -1,3 +1,3 @@',
    ' keep',
    '-old',
    '+new',
    '--- 본문에서 지운 줄',
    'diff --git a/b.txt b/b.txt',
    'new file mode 100644',
    '--- /dev/null',
    '+++ b/b.txt',
    '@@ -0,0 +1 @@',
    '+hello',
    '\\ No newline at end of file',
    '',
  ].join('\n');
  const { lines, added, removed } = diffDisplayLines(raw);
  assert.deepEqual(lines.map(line => line.text), ['@@ -1,3 +1,3 @@', ' keep', '-old', '+new', '--- 본문에서 지운 줄', '@@ -0,0 +1 @@', '+hello', '\\ No newline at end of file']);
  assert.deepEqual(lines.map(line => line.kind), ['is-hunk', 'is-ctx', 'is-del', 'is-add', 'is-del', 'is-hunk', 'is-add', 'is-meta']);
  assert.equal(added, 2);
  assert.equal(removed, 2, '@@ 뒤의 --- 로 시작하는 줄은 지운 줄로 센다');
  assert.deepEqual(diffDisplayLines('--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b').lines.map(line => line.text), ['@@ -1 +1 @@', '-a', '+b'], 'diff --git 없는 형식도 머리를 뺀다');
  assert.deepEqual(diffDisplayLines('old mode 100644\nnew mode 100755\n--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b'), { lines: [{ kind: 'is-hunk', text: '@@ -1 +1 @@' }, { kind: 'is-del', text: '-a' }, { kind: 'is-add', text: '+b' }], added: 1, removed: 1 }, '실행 권한도 바뀐 파일의 머리도 뺀다');
  assert.deepEqual(diffDisplayLines('').lines, []);
});

test('D1: Diff 복사는 화면 줄이 아니라 원문을 그대로 쓴다', () => {
  const diff = readFileSync(new URL('../public/diff.js', import.meta.url), 'utf8');
  assert.match(diff, /navigator\.clipboard\.writeText\(result\.content \|\| ''\)/);
});

test('D1: 가로로 넘치는 Diff는 오른쪽 끝을 흐리고, 끝까지 밀면 흐림을 없앤다', () => {
  const diff = readFileSync(new URL('../public/diff.js', import.meta.url), 'utf8');
  assert.match(diff, /frame\.classList\.toggle\('has-more-right', scroller\.scrollLeft \+ scroller\.clientWidth < scroller\.scrollWidth - 1\)/);
  const fade = rule(css, '.diff-scroll::after');
  assert.match(fade, /width: 24px; background: linear-gradient\(to right, transparent, var\(--surface\)\); pointer-events: none; opacity: 0;/, '코드는 패널과 같은 바탕에 놓인다');
  assert.match(css, /\.diff-scroll\.has-more-right::after \{ opacity: 1; \}/);
  // 되돌리기는 파일 머리에서 빠져 메뉴로 갔습니다. 머리 줄에서는 커밋과 16px(간격 8px + 8px) 떨어집니다.
  assert.match(rule(css, '.changes-actions'), /gap: var\(--space-2\);/);
  assert.match(rule(css, '.changes-actions > * + :is(.primary, [data-action="commit"], [data-action="all"])'), /margin-inline-start: 8px;/);
});

test('D1: 파일 경로는 폴더·이름·확장자로 나눠 이름과 확장자는 늘 보이고 두 줄 이내다', () => {
  assert.deepEqual(splitPath('src/features/a/expiry-normalizer.test.js'), { dir: 'src/features/a/', stem: 'expiry-normalizer.test', ext: '.js' });
  assert.deepEqual(splitPath('README'), { dir: '', stem: 'README', ext: '' });
  assert.deepEqual(splitPath('config/.env'), { dir: 'config/', stem: '.env', ext: '' }, '점으로 시작하는 이름은 확장자가 없다');
  assert.deepEqual(splitPath('a/b.'), { dir: 'a/', stem: 'b.', ext: '' });
  assert.match(rule(css, '.path-code'), /display: flex; flex-wrap: nowrap;/);
  assert.match(rule(css, '.path-dir'), /text-overflow: ellipsis; direction: rtl;/, '폴더는 앞쪽을 말줄임한다');
  assert.doesNotMatch(css, /\.path-(stem|ext|name) \{[^}]*text-overflow/, '이름과 확장자는 줄이지 않는다(4차 C)');
});

test('S1: 좁은 사이드바에서는 로고 부제와 배지를 숨기고, 규칙 4줄 자르기에 말줄임표를 쓰지 않는다', () => {
  assert.match(css, /\n\.sidebar \{ container: sidebar \/ inline-size; \}/);
  assert.match(block(css, '@container sidebar (max-width: 214px)'), /\.brand-subtitle, \.brand-badge \{ display: none; \}/);
  const clamp = rule(css, '.request-text .studio-notes-preview.is-clamped');
  assert.match(clamp, /-webkit-line-clamp: none; max-height: 4lh; overflow: hidden;/);
});

test('S1: 한 줄 에이전트 메시지에는 세로선 토막을 두지 않고, 메시지 동작은 다 보이거나 다 숨는다', () => {
  // 5차 A: 메시지마다 긋던 세로선을 없앴으므로 한 줄 메시지의 토막도 생기지 않는다.
  assert.doesNotMatch(css, /\n *\.message:not\(\.user\)::after \{/);
  assert.doesNotMatch(rule(css, '.message-actions'), /transition/, '서서히 나타나는 중간 상태가 없다');
});

test('S1: 폴더 없는 방은 작업 폴더 안내와 폴더 지정 버튼(설정 열기)을 보인다', () => {
  assert.match(html, /<span id="composer-hint">[^<]*<\/span><button type="button" id="set-folder" class="text-toggle set-folder" hidden>폴더 지정<\/button>/);
  assert.match(app, /const folderHint = '파일을 수정하거나 테스트하려면 프로젝트 폴더를 지정하세요\.';/);
  assert.match(app, /const hint = needsWorkspace \? folderHint/);
  assert.match(app, /\$\('set-folder'\)\.hidden = !needsWorkspace;/);
  const open = app.slice(app.indexOf("$('set-folder').onclick"), app.indexOf('};', app.indexOf("$('set-folder').onclick")));
  assert.match(open, /openSettingsModal\(\);/);
  assert.match(open, /field\.focus\(\)/, '설정을 열면 폴더 칸으로 바로 간다');
});

test('S1: 펼친 이전 시도 묶음에서 같은 시스템 안내는 한 번만 보인다', () => {
  assert.match(app, /items\[index\]\.classList\.toggle\('is-repeat', seenNotes\.has\(entries\[index\]\.text\)\);/);
  assert.match(css, /\.message-retries-list > \.system-message\.is-repeat \{ display: none; \}/);
});
