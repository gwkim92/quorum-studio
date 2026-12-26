// 화면 마감(Phase 5)의 배치 규칙: 순수 함수와 CSS·HTML 구조를 DOM 없이 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { draftMaxRows, draftPlaceholder, draftRows, panelWidths } from '../public/layout-rules.js';
import { panelRoom } from '../public/sidebar-ui.js';
import { snapInspectorWidth } from '../public/ui-format.js';

const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
const narrowCss = (() => {
  const start = css.indexOf('@media (max-width: 620px)');
  return css.slice(start, css.indexOf('\n}\n', start));
})();
const rule = (source, selector) => {
  const at = source.indexOf(selector + ' {');
  assert.notEqual(at, -1, selector + ' 규칙이 있어야 한다');
  return source.slice(at, source.indexOf('}', at));
};

test('입력란 줄 수는 1줄에서 8줄 사이로 내용에 맞춘다', () => {
  assert.equal(draftMaxRows, 8);
  assert.equal(draftRows({ scrollHeight: 27, lineHeight: 21, padding: 6 }), 1, '빈 입력은 1줄');
  assert.equal(draftRows({ scrollHeight: 69, lineHeight: 21, padding: 6 }), 3);
  assert.equal(draftRows({ scrollHeight: 21 * 20 + 6, lineHeight: 21, padding: 6 }), 8, '8줄을 넘으면 8줄에서 멈추고 안쪽에서 스크롤한다');
  assert.equal(draftRows({ scrollHeight: 0, lineHeight: 21, padding: 6 }), 1);
  assert.equal(draftRows({ scrollHeight: 100, lineHeight: 0 }), 1, '줄 높이를 모르면 1줄');
});

test('입력란 안내 문구는 좁은 화면에서 키 안내를 빼서 한 줄로 둔다', () => {
  assert.equal(draftPlaceholder({}), '메시지를 입력하거나 @이름으로 부르세요 · Shift+Enter 줄바꿈');
  assert.equal(draftPlaceholder({ narrow: true }), '메시지를 입력하거나 @이름으로 부르세요');
  assert.equal(draftPlaceholder({ agentName: '클로', narrow: true }), '클로에게 이어갈 내용을 입력하세요');
  assert.ok(draftPlaceholder({ narrow: true }).length <= 22, '390px 입력란(약 340px, 16px 글자)에 한 줄로 들어간다');
});

test('입력란은 손잡이 없이 내용만큼 늘어나고 8줄에서 멈춘다', () => {
  const textarea = rule(css, '.composer textarea');
  assert.match(textarea, /resize: none;/);
  assert.match(textarea, /field-sizing: content;/);
  assert.match(textarea, /min-height: calc\(1lh \+ 6px\);/);
  assert.match(textarea, /max-height: calc\(8lh \+ 6px\);/);
  assert.match(textarea, /overflow-y: auto;/);
  assert.match(html, /<textarea id="draft"[^>]* rows="1"/);
});

// 휴대폰의 보조 단추가 40px이고 태블릿은 28px이라 손가락으로 자주 빗나갔습니다. 높이 하나(--hit-h)가 누르는 도구를 따릅니다.
test('공용 값 토큰이 :root에 있다', () => {
  const root = css.slice(css.indexOf(':root {'), css.indexOf('}', css.indexOf(':root {')));
  for (const [name, value] of [['--text-min', '12px'], ['--hit-h', '28px'], ['--hit-gap', '4px'], ['--brief-h', '40px'], ['--touch-h', '44px'], ['--touch-h-sub', '44px']]) {
    assert.match(root, new RegExp(name + ': ' + value + ';'));
  }
});

test('중단과 보내기는 한 묶음이고 보내기가 늘 오른쪽 끝이며, 멘션·이미지·컴퓨터 사용은 모든 폭에서 + 버튼 뒤로 모은다(4차 D)', () => {
  const send = html.slice(html.indexOf('<div class="send-controls">'), html.indexOf('</form>', html.indexOf('<div class="send-controls">')));
  assert.match(send, /id="stop"[\s\S]*id="send"/);
  assert.match(rule(css, '.send-controls'), /flex-wrap: nowrap;/);
  const tools = html.slice(html.indexOf('<div id="composer-tools"'), html.indexOf('<div class="send-controls">'));
  assert.match(tools, /popover/);
  for (const id of ['mentions', 'attach-image-btn', 'computer-use-label']) assert.match(tools, new RegExp('id="' + id + '"'));
  assert.match(html, /<button type="button" id="composer-tools-trigger"[^>]*popovertarget="composer-tools"[^>]*aria-label="[^"]+"/);
  assert.match(rule(css, '.composer-toolbar .composer-tools-trigger'), /display: inline-grid;/, '넓은 화면에서도 + 버튼이 보인다');
  assert.match(css, /\.composer-tools:not\(:popover-open\) \{ display: none; \}/, '목록은 + 버튼으로 열 때만 보인다');
  // 같은 줄의 +·중단·보내기는 모두 44px입니다. 따로 적던 크기를 손가락과 좁은 창의 규칙 하나가 정합니다(test/touch-sizes.test.js).
  assert.doesNotMatch(narrowCss, /\.composer-tools-trigger \{[^}]*height|\.primary\.send \{/);
});

// 휴대폰에서 '맨 아래로'가 열린 세션 목록 위에 그려져, 줄을 누르려다 그 단추를 눌렀습니다.
test('대화와 입력창에 떠 있는 것은 열린 서랍과 가림막 위로 나오지 않는다', () => {
  for (const layer of ['.conversation-stage', '.composer-area']) assert.match(rule(css, layer), /isolation: isolate;/, layer);
  assert.match(css, /:is\(\.show-inspector, \.show-rooms\) \.scrim \{[^}]*z-index: 1;/);
});

test('화면 스크립트는 인라인 style을 쓰지 않는다(CSP style-src self)', () => {
  assert.doesNotMatch(app, /\.style\.[a-zA-Z]+\s*=|setAttribute\(\s*['"]style['"]|\.style\.cssText|style=/);
  assert.doesNotMatch(html, /\sstyle="/);
});

// 대화의 끝 가까이에서 찾은 메시지를 열면, 이어서 온 화면 갱신이 맨 아래로 굴려 그 메시지를 띠 밑에 넣던 문제입니다.
test('검색에서 연 메시지는 끝이 가까워도 그 자리에 남고, 굴리거나 다른 곳을 고르면 다시 새 글을 따라간다', async () => {
  const { runInNewContext } = await import('node:vm');
  const item = {}, scroll = { scrollHeight: 1000, clientHeight: 400, scrollTop: 560 };
  const context = { document: { activeElement: item }, scroll, item };
  const start = app.indexOf('let foundMessage;');
  runInNewContext(app.slice(start, app.indexOf('function patchLiveFeed(', start)) + '\nconst open = unread => { foundMessage = { item, unread, top: scroll.scrollTop }; };\nglobalThis.open = open;', context);
  assert.equal(context.followsEnd(scroll), true, '연 메시지가 없으면 끝에서 80px 안은 따라간다');
  context.open();
  assert.equal(context.followsEnd(scroll), false);
  scroll.scrollTop = 580;
  assert.equal(context.followsEnd(scroll), true, '굴렸다');
  context.open();
  context.document.activeElement = {};
  assert.equal(context.followsEnd(scroll), true, '입력창으로 옮겼다');
  scroll.scrollTop = 100;
  assert.equal(context.followsEnd(scroll), false, '끝에서 멀면 따라가지 않는다');
  // 읽지 않은 결과를 연 자리입니다. 초점은 입력창에 있으므로 굴릴 때까지 지킵니다.
  scroll.scrollTop = 560;
  context.open(true);
  assert.equal(context.followsEnd(scroll), false, '초점이 없어도 지킨다');
  scroll.scrollTop = 580;
  assert.equal(context.followsEnd(scroll), true, '굴리면 다시 따라간다');
  assert.match(app, /if \(message\) holdMessage\(message\);/);
  assert.equal(app.match(/followsEnd\(scroll\)/g).length, 4, '새 글을 따라갈지는 한 곳에서 정한다');
});

test('채팅 열·상단 바·사이드바의 글자는 12px 이상이고, 보조 글자 색은 대비 4.5:1 이상인 값이다', () => {
  const main = css.slice(0, css.indexOf('/* Right Context Studio Panel'));
  const small = [...main.matchAll(/([^{}\n]+)\{[^}]*font-size: (\d+(?:\.\d+)?)px/g)].filter(match => Number(match[2]) < 12).map(match => match[1].trim());
  assert.deepEqual(small, [], '12px 미만 글자 크기가 없다');
  assert.match(css.slice(0, css.indexOf(':root[data-theme="dark"]')), /--muted: #65656e;/);
  assert.equal(css.match(/--muted: #9a9aa6;/g)?.length, 2, '다크(직접 선택·시스템) 두 곳 모두 바꾼다');
  assert.equal(css.match(/--sidebar-muted: #9a9aa6;/g)?.length, 2);
  assert.match(css, /textarea::placeholder, input::placeholder \{ color: var\(--muted\); opacity: 1; \}/);
});

test('좁은 화면에서 메시지 동작은 메시지당 버튼 하나(44px) 뒤의 목록으로 모으고 키보드로도 연다', () => {
  assert.match(app, /actions\.popover = 'auto';/);
  assert.match(app, /menu\.setAttribute\('popovertarget', actions\.id\);/, '버튼과 목록을 popovertarget으로 잇는다(키보드·화면 읽기 프로그램에서 펼침 상태가 전달된다)');
  assert.match(app, /menu\.setAttribute\('aria-label', sheetName \+ ' 동작 열기'\);/);
  // 마우스를 올릴 수 없는 태블릿도 같은 버튼을 씁니다. 전에는 동작이 보이지 않아 누를 수 없었습니다.
  const menuCss = css.slice(css.indexOf('@media (max-width: 620px), (hover: none) {'));
  assert.match(menuCss, /^[^@]*@[^@]*\.message-actions:not\(:popover-open\) \{ display: none; \}/);
  assert.match(menuCss, /^[^@]*@[^@]*\.message-menu-trigger \{ [^}]*display: inline-grid;[^}]*width: var\(--touch-h\); height: var\(--touch-h\);/);
  assert.match(rule(css, '.message-actions-title, .message-menu-trigger'), /display: none;/, '넓은 화면에서는 ⋯ 버튼 없이 마우스를 올리면 버튼이 보인다');
  assert.match(narrowCss, /\.message-head > :is\(\.message-product, \.message-model\) \{ position: absolute; width: 1px;/, '도구 이름과 모델이 머리 줄을 두 줄로 만들지 않는다');
});

test('더 보기 목록은 사용량·검색·세션 설정을 모으고, 패널 여닫는 단추는 상단 바에 둔다', () => {
  const more = html.slice(html.indexOf('<div id="header-more"'), html.indexOf('</div>', html.indexOf('<div id="header-more"')));
  assert.match(more, /popover/);
  for (const id of ['open-usage', 'open-run-search-mobile', 'open-settings']) assert.match(more, new RegExp('id="' + id + '"'));
  assert.doesNotMatch(more, /toggle-inspector/);
  assert.match(html, /id="header-more-trigger" popovertarget="header-more" aria-label="[^"]+"/);
});

test('입력 도구는 화면 폭과 상관없이 + 버튼 뒤에 있고 도구 막대는 늘 한 줄이다(보완 → 4차 D)', () => {
  assert.match(rule(css, '.composer-toolbar'), /flex-wrap: nowrap;/);
  assert.doesNotMatch(css, /@container composer/, '입력 상자 폭에 따라 펼치고 접는 규칙이 없다');
  assert.doesNotMatch(app, /syncComposerCompact/, '+ 버튼이 늘 보이므로 폭 변화로 목록을 닫는 확인이 필요 없다');
});

test('대화 본문의 인라인 코드·파일 이름은 표·목록 안에서도 12px 밑으로 작아지지 않는다(보완)', () => {
  assert.match(rule(css, '.message-body :is(code, .markdown-file):not(pre code)'), /font-size: max\(var\(--text-min\), \.88em\);/);
});

test('보류된 작업은 실패 대신 보류 배지를 사용한다', async () => {
  const { resultBadge } = await import('../public/layout-rules.js');
  const badge = resultBadge({ entry: { error: true }, task: { status: 'blocked' }, order: 2, total: 3, duration: '12초' });
  assert.equal(badge.state, 'blocked');
  assert.equal(badge.badge, '보류 · 12초');
});

test('작업 계획은 대화 흐름 안(#inline-plan)에 바로 펼치고, 화면에 보일 때 상단 #plan-banner를 숨긴다', () => {
  const scrollHtml = html.slice(html.indexOf('id="scroll"'), html.indexOf('class="composer-area"'));
  const feedPos = scrollHtml.indexOf('id="messages"');
  const inlinePos = scrollHtml.indexOf('id="inline-plan"');
  assert.ok(feedPos > 0 && inlinePos > feedPos, '#inline-plan은 #scroll 안 대화 바로 뒤에 있다');
  for (const id of ['inline-plan-tasks', 'inline-edit-plan', 'inline-dismiss-plan', 'inline-approve-plan']) {
    assert.match(scrollHtml, new RegExp(`id="${id}"`), `#inline-plan 안에 ${id}가 있다`);
  }
  assert.match(app, /function syncPlanBanner\(\)/);
  assert.match(app, /banner\.hidden = inlineVisible;/);
  assert.match(app, /\$\('scroll'\)\?\.addEventListener\('scroll',[\s\S]*syncPlanBanner\(\)/);
  assert.match(app, /inline\.scrollIntoView\(\{ behavior: glide\(\), block: 'end' \}\)/, '상단 배너 버튼은 인라인 계획으로 이동한다');
});

test('설정 목록의 상태 글(켜짐, n개, 확인 필요)은 항목 이름을 덮지 않고 오른쪽 끝에 놓이며 CSP를 지킨다', () => {
  assert.match(rule(css, '.settings-nav-item'), /display: flex;[^}]*justify-content: space-between;/);
  assert.doesNotMatch(rule(css, '.settings-nav-note'), /position:\s*absolute;/);
  for (const file of ['../public/mcp-ui.js', '../public/remote-ui.js', '../public/storage-ui.js', '../public/app.js']) {
    const src = readFileSync(new URL(file, import.meta.url), 'utf8');
    assert.doesNotMatch(src, /innerHTML|\.style\./, `${file} must satisfy strict CSP (no innerHTML or .style.)`);
  }
});

test('인라인 계획 카드는 독립 병렬/후속 순차 배지(.inline-plan-exec.is-parallel)를 계산·표시한다', () => {
  assert.match(app, /function inlinePlanExecutionMeta\(plan\)/);
  assert.match(app, /function refreshInlinePlanExecBadges\(/);
  assert.match(css, /\.inline-plan-exec\.is-parallel/);
});

test('계획 카드는 실행 결과·승인 카드와 같은 테두리 하나이고, 안에서는 가는 선과 글자로만 나눈다', () => {
  const frame = selector => rule(css, selector).match(/border: [^;]+;|border-radius: [^;]+;|background: [^;]+;/gu).sort();
  assert.deepEqual(frame('\n.inline-plan'), frame('\n.run-card.is-boxed'));
  assert.deepEqual(frame('\n.inline-plan'), frame('\n.mcp-permission'));
  for (const selector of ['.inline-plan-item', '.inline-plan-count', '.inline-plan-num', '.inline-plan-agent', '.inline-plan-tag', '.inline-plan-exec']) {
    assert.doesNotMatch(rule(css, '\n' + selector), /border: |border-radius:|background:/u, selector);
  }
  assert.doesNotMatch(html.match(/<section id="inline-plan"[\s\S]*?<\/section>/u)[0], /plan-symbol/u, '장식 그림을 두지 않는다');
  assert.match(css, /\n\.inline-plan-item\.is-unchecked :is\(strong, p, span\) \{ color: var\(--muted\); \}/u, '뺀 작업도 읽을 수 있게 흐리지 않는다');
});

test('계획의 작업을 고르는 줄은 글자 줄보다 넓게 눌린다: 넓은 화면 28px, 휴대폰 40px', () => {
  const [wide, phone] = [...css.matchAll(/\.inline-plan-pick \{[^}]*padding-block: (\d+)px; margin-block: -(\d+)px;[^}]*\}/gu)].map(([, room, back]) => [20 + 2 * room, Number(room) - back]);
  assert.deepEqual([wide, phone], [[28, 0], [40, 0]], '넓힌 만큼 되돌려 배치는 그대로 둔다');
});

test('선행 작업 여러 개가 있어도 채팅 폭 안에서 제목과 실행 버튼을 유지한다', () => {
  for (const selector of ['.inline-plan', '.inline-plan-list', '.inline-plan-item', '.plan-list']) {
    assert.match(rule(css, selector), /grid-template-columns:\s*minmax\(0, 1fr\)/);
  }
  assert.match(rule(css, '.inline-plan-heading > div'), /min-width:\s*0/);
  assert.match(rule(css, '.inline-plan-task-title'), /min-width:\s*0/);
  assert.match(rule(css, '.inline-plan-row'), /flex-wrap:\s*wrap/);
  assert.match(rule(css, '.inline-plan-meta'), /max-width:\s*100%/);
  assert.match(rule(css, '.inline-plan-exec'), /overflow-wrap:\s*anywhere/);
  assert.doesNotMatch(rule(css, '.inline-plan-exec'), /white-space:\s*nowrap/);
  assert.match(rule(css, '.plan-pick'), /flex-wrap:\s*wrap/);
  assert.match(rule(css, '.plan-task-title'), /min-width:\s*0/);
  assert.match(app, /if \(hasDependencies\) item\.append\(execBadge\)/);
});

test('상단 헤더·브랜치 배지·진행자 선택·사이드바 열기 버튼 레이아웃 회귀 방지', () => {
  assert.match(css, /\.icon-button\.sidebar-open-btn \{ display: none; \}/);
  assert.match(css, /body\.sidebar-collapsed \.icon-button\.sidebar-open-btn \{/);
  assert.match(css, /\.select-chevron > select::picker-icon \{ display: none; \}/);
  assert.match(rule(css, '.git-branch-name'), /text-overflow: ellipsis;/);
  assert.match(rule(css, '.git-dirty-badge'), /font-size: var\(--text-min\);/);
  assert.match(css, /\.gh-account-toggle\s*\{[^}]*overflow:\s*hidden;/);
});

test('작업 패널의 폭은 스크립트와 styles.css가 같은 값을 쓴다', () => {
  const { chatMin, panelMax } = panelWidths;
  assert.match(css, new RegExp(`--panel-column: clamp\\(360px, 100vw - var\\(--sidebar-column\\) - ${chatMin}px, var\\(--inspector-width\\)\\);`));
  assert.equal(panelRoom(1440, true), 1440 - 248 - chatMin);
  assert.equal(snapInspectorWidth(Infinity), panelMax);
  assert.ok(css.includes(`body[data-inspector-w="${panelMax}"] .layout { --inspector-width: ${panelMax}px; }`));
  assert.match(css, /--files-w: 220px;/);
});
