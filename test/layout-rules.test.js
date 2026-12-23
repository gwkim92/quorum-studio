// 화면 마감(Phase 5)의 배치 규칙: 순수 함수와 CSS·HTML 구조를 DOM 없이 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { composeStage, draftMaxRows, draftPlaceholder, draftRows } from '../public/layout-rules.js';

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

test('공용 값 토큰이 :root에 있다', () => {
  const root = css.slice(css.indexOf(':root {'), css.indexOf('}', css.indexOf(':root {')));
  for (const [name, value] of [['--text-min', '12px'], ['--control-h', '28px'], ['--touch-h', '44px'], ['--touch-h-sub', '40px']]) {
    assert.match(root, new RegExp(name + ': ' + value + ';'));
  }
});

test('전송과 중단은 한 묶음이고, 멘션·이미지·컴퓨터 사용은 모든 폭에서 + 버튼 뒤로 모은다(4차 D)', () => {
  const send = html.slice(html.indexOf('<div class="send-controls">'), html.indexOf('</form>', html.indexOf('<div class="send-controls">')));
  assert.match(send, /id="send"[\s\S]*id="stop"/);
  assert.match(rule(css, '.send-controls'), /flex-wrap: nowrap;/);
  const tools = html.slice(html.indexOf('<div id="composer-tools"'), html.indexOf('<div class="send-controls">'));
  assert.match(tools, /popover/);
  for (const id of ['mentions', 'attach-image-btn', 'computer-use-label']) assert.match(tools, new RegExp('id="' + id + '"'));
  assert.match(html, /<button type="button" id="composer-tools-trigger"[^>]*popovertarget="composer-tools"[^>]*aria-label="[^"]+"/);
  assert.match(rule(css, '.composer-toolbar .composer-tools-trigger'), /display: inline-grid;/, '넓은 화면에서도 + 버튼이 보인다');
  assert.match(css, /\.composer-tools:not\(:popover-open\) \{ display: none; \}/, '목록은 + 버튼으로 열 때만 보인다');
  assert.match(narrowCss, /\.composer-toolbar \.composer-tools-trigger \{ width: var\(--touch-h-sub\); height: var\(--touch-h-sub\);/);
  assert.match(narrowCss, /\.primary\.send \{ width: var\(--touch-h\); height: var\(--touch-h\); \}/);
});

test('화면 스크립트는 인라인 style을 쓰지 않는다(CSP style-src self)', () => {
  assert.doesNotMatch(app, /\.style\.[a-zA-Z]+\s*=|setAttribute\(\s*['"]style['"]|\.style\.cssText|style=/);
  assert.doesNotMatch(html, /\sstyle="/);
});

test('상태 보드는 대화 스크롤 밖에 있고, 펼친 내용은 대화 위에 불투명하게 겹쳐 열려 40% 안에서 스크롤한다', () => {
  const board = html.indexOf('<section id="room-brief"');
  assert.ok(board > 0 && board < html.indexOf('id="scroll"'), '보드는 대화 스크롤 영역 앞(밖)에 있다');
  assert.doesNotMatch(html.slice(html.indexOf('id="scroll"'), html.indexOf('class="composer-area"')), /room-brief/);
  const body = rule(css, '.room-brief-body');
  assert.match(body, /position: absolute;/);
  assert.match(body, /max-height: calc\(40dvh - 42px\);/);
  assert.match(body, /overflow: auto;/);
  assert.match(body, /background: var\(--surface\);/);
  assert.match(rule(css, '.room-brief-toggle'), /min-height: var\(--touch-h-sub\);/, '접힌 보드 높이는 40px + 선 1px');
  assert.match(rule(css, '.room-brief-action'), /border-right: 1.5px solid[\s\S]*rotate\(-45deg\)/, '펼침 표시는 의견 묶음과 같은 꺾쇠');
  assert.match(app, /\$\('room-brief'\)\.addEventListener\('keydown'[\s\S]{0,80}Escape/, 'Esc로 펼친 보드를 닫는다');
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
  assert.match(narrowCss, /\.message-actions:not\(:popover-open\) \{ display: none; \}/);
  assert.match(narrowCss, /\.message-menu-trigger \{ display: inline-grid;[^}]*width: var\(--touch-h\); height: var\(--touch-h\);/);
  assert.match(rule(css, '.message-actions-title, .message-menu-trigger'), /display: none;/, '넓은 화면에서는 ⋯ 버튼 없이 마우스를 올리면 버튼이 보인다');
  assert.match(narrowCss, /\.message-head:has\(> \.message-product:not\(\.sr-only\)\)::after \{ content: ""; order: 1; flex-basis: 100%;/, '도구 이름·모델 칩은 보일 때만 이름 다음 줄에 둔다(4차 A)');
});

test('좁은 화면의 상단 바는 사용량·알림·검색·설정을 더 보기 목록으로 모으고, 스튜디오 패널 버튼은 밖에 둔다', () => {
  const more = html.slice(html.indexOf('<div id="header-more"'), html.indexOf('</div>', html.indexOf('<div id="header-more"')));
  assert.match(more, /popover/);
  for (const id of ['open-usage', 'toggle-notify', 'open-run-search-mobile', 'open-settings']) assert.match(more, new RegExp('id="' + id + '"'));
  assert.doesNotMatch(more, /toggle-inspector/);
  assert.match(html, /id="header-more-trigger" popovertarget="header-more" aria-label="[^"]+"/);
  assert.match(narrowCss, /\.header-more:not\(:popover-open\) \{ display: none; \}/);
  assert.match(rule(css, '.header-more-trigger'), /display: none;/);
});

test('좁은 화면에서 누를 수 있는 것은 주 동작 44px, 나머지 40px 이상이다', () => {
  assert.match(narrowCss, /\.workspace :is\([^)]*\.quiet-button[^)]*\.secondary[^)]*\.question-option[^)]*\.code-copy[^)]*\), \.sidebar :is\([^)]*\.room-link[^)]*\.theme-opt\) \{ min-height: var\(--touch-h-sub\); \}/);
  assert.match(narrowCss, /\.workspace \.primary, \.new-room \{ min-height: var\(--touch-h\); \}/);
  assert.match(narrowCss, /\.workspace \.icon-button \{ width: var\(--touch-h-sub\); height: var\(--touch-h-sub\); \}/);
  assert.match(narrowCss, /\.primary\.send \{ width: var\(--touch-h\); height: var\(--touch-h\);/);
});

test('입력 도구는 화면 폭과 상관없이 + 버튼 뒤에 있고 도구 막대는 늘 한 줄이다(보완 → 4차 D)', () => {
  assert.match(rule(css, '.composer-toolbar'), /flex-wrap: nowrap;/);
  assert.doesNotMatch(css, /@container composer/, '입력 상자 폭에 따라 펼치고 접는 규칙이 없다');
  assert.doesNotMatch(app, /syncComposerCompact/, '+ 버튼이 늘 보이므로 폭 변화로 목록을 닫는 확인이 필요 없다');
  assert.match(css, /\.composer:has\(#stop:not\(\[hidden\]\)\) #send \{ display: none; \}/, '진행 중에는 중단 버튼이 보내기 자리를 대신해 줄이 넘치지 않는다');
});

test('대화 본문의 인라인 코드·파일 이름은 표·목록 안에서도 12px 밑으로 작아지지 않는다(보완)', () => {
  assert.match(rule(css, '.message-body :is(code, .markdown-file):not(pre code)'), /font-size: max\(var\(--text-min\), \.88em\);/);
});

test('입력 영역 아래 상태 줄은 대화에 이미 보이는 실패·중단을 다시 적지 않는다(G4)', () => {
  const failed = { id: 'r1', status: 'error', stage: '응답 실패' };
  const entries = [{ id: 'u', author: 'user', runId: 'r1' }, { id: 'a', author: 'codex', runId: 'r1', error: true, failure: { kind: 'timeout', retryable: true } }];
  assert.deepEqual(composeStage({ run: failed, entries }), { text: '', error: false });
  assert.deepEqual(composeStage({ run: { ...failed, status: 'partial', stage: '일부 응답 실패' }, entries }), { text: '', error: false });
  assert.deepEqual(composeStage({ run: { id: 'r1', status: 'stopped', stage: '중단됨' }, entries: [{ id: 'a', author: 'claude', runId: 'r1', interrupted: true, failure: { kind: 'stopped' } }] }), { text: '', error: false });
  assert.deepEqual(composeStage({ run: { id: 'r1', status: 'error', stage: '요청 처리 실패' }, entries: [{ id: 's', author: 'system', runId: 'r1', error: true }] }), { text: '', error: false });
  // 대화에서 그 실행의 실패를 찾지 못하면 지금처럼 단계를 보인다.
  assert.deepEqual(composeStage({ run: failed, entries: [{ id: 'old', author: 'codex', runId: 'r0', error: true, failure: {} }] }), { text: '응답 실패', error: true });
  assert.deepEqual(composeStage({ run: { id: 'r2', status: 'done', stage: '완료' }, entries }), { text: '완료', error: false });
  assert.deepEqual(composeStage({ run: failed, entries, busy: true }), { text: '', error: false }, '진행 중에는 비운다');
  assert.deepEqual(composeStage({}), { text: '', error: false });
});

test('보류된 작업은 실패 대신 보류 배지와 요약을 사용한다', async () => {
  const { resultBadge } = await import('../public/layout-rules.js');
  const badge = resultBadge({ entry: { error: true }, task: { status: 'blocked' }, order: 2, total: 3, duration: '12초' });
  assert.equal(badge.state, 'blocked');
  assert.equal(badge.badge, '보류 · 12초');
  assert.deepEqual(
    composeStage({ run: { id: 'r1', status: 'partial', stage: '완료 · 일부 확인 필요' }, tasks: [{ status: 'done' }, { status: 'blocked' }], entries: [] }),
    // Phase 6 다듬기 3차: 이 줄은 이번 실행만 세므로 범위·단위를 글자로 밝히고(held는 보류 아이콘용), 방 전체 수는 작업 패널이 셉니다.
    { text: '이번 실행: 작업 1개 완료 · 1개 보류', error: false, failed: false, held: true, parts: [{ text: '이번 실행: 작업 1개 완료' }, { text: '1개 보류' }] },
  );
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
  assert.match(app, /scrollIntoView\(\{ behavior: 'smooth', block: 'end' \}\)/, '상단 배너 버튼은 인라인 계획으로 이동한다');
});

test('사이드바 하단 도구 배지는 절대 위치로 아이콘을 덮지 않고 인라인 배지로 배치하며 CSP를 지킨다', () => {
  const dockBadgeRule = rule(css, '.sidebar-utility-dock .sidebar-badge');
  assert.doesNotMatch(dockBadgeRule, /position:\s*absolute;/);
  assert.match(css, /\.sidebar-utility-dock \.sidebar-settings:has\(\.sidebar-badge:not\(\[hidden\]\)\) \.settings-icon \{[\s\S]*display:\s*none;/);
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
  assert.match(rule(css, '.git-dirty-badge'), /flex: none;[\s\S]*font-size: var\(--text-min\);/);
  assert.match(css, /\.gh-account-toggle\s*\{[^}]*overflow:\s*hidden;/);
});

// 실패와 보류는 대화의 실행 카드가 한 번만 말합니다. 접힌 요약 줄은 시킨 일을 알리는 자리입니다.
test('접힌 세션 요약은 막힌 것을 되풀이하지 않고, 실행 중에는 자리를 비운다', async t => {
  const { runInNewContext } = await import('node:vm');
  const { installDom, node } = await import('./fixtures/mini-dom.js');
  const states = await import('../public/run-state.js');
  const document = installDom(t);
  const part = (from, to) => app.slice(app.indexOf(from), app.indexOf(to, app.indexOf(from)));
  for (const id of ['room-brief', 'room-brief-toggle', 'room-brief-goal', 'room-brief-status', 'room-brief-body']) {
    const item = node('div');
    item.id = id;
    document.body.append(item);
  }
  let live = false;
  let open = false;
  const context = {
    ...states, node, $: id => document.getElementById(id), running: () => live, briefOpen: () => open, syncBriefFade() {},
    statusText: (item, text) => { item.textContent = text; }, shortDate: { format: () => '' },
    room: { id: 'r', messages: [], run: { id: 'a', status: 'error' }, brief: { goal: '할인 고치기', next: ['문구 정리'], done: ['조사'], blocked: ['요청 실패 · 검토를 통과하지 못했습니다. (REVIEW_BLOCKED)'] } },
  };
  runInNewContext([part('const briefGroups =', 'const briefOpenKey ='), part('function briefOf(', 'function briefOpen('), part('function briefLead(', 'function setBriefOpen(')].join('\n'), context);
  context.renderBrief();
  const strip = document.getElementById('room-brief');
  assert.equal(strip.hidden, false);
  assert.equal(document.getElementById('room-brief-goal').textContent, '시킨 일할인 고치기');
  open = true;
  context.renderBrief();
  assert.match(document.getElementById('room-brief-body').textContent, /남은 문제/u, '볼 일이 있는 세션은 펼치면 남은 문제를 보인다');
  context.room.run.status = 'done';
  context.renderBrief();
  assert.doesNotMatch(document.getElementById('room-brief-body').textContent, /남은 문제/u, '잘 끝난 뒤에는 예전 문제를 남기지 않는다');
  live = true;
  context.renderBrief();
  assert.equal(strip.hidden, true);
  // 질문은 대화의 ‘확인할 내용’이 묻는다. 요약이 되풀이하거나 답한 뒤에도 할 일로 남기지 않는다.
  live = open = false;
  context.room = { id: 'r', run: { id: 'b', status: 'done' }, messages: [{ id: 'q', questions: ['부분 환불을 허용할까요?'] }, { id: 'u' }], brief: { next: ['부분 환불을 허용할까요?'], done: ['정책 조사'] } };
  context.renderBrief();
  assert.equal(document.getElementById('room-brief-goal').textContent, '끝난 것정책 조사');
  context.room.brief.done = [];
  context.renderBrief();
  assert.equal(strip.hidden, true, '남는 내용이 없으면 줄도 없다');
});
