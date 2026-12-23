// 화면 마감 4차 C(오른쪽 패널·Diff): 순수 함수와 CSS·앱 코드 구조를 DOM 없이 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { runTasksSummaryText } from '../public/diff.js';

const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
const diff = readFileSync(new URL('../public/diff.js', import.meta.url), 'utf8');
const rule = (source, selector) => {
  const at = source.indexOf(selector + ' {');
  assert.notEqual(at, -1, selector + ' 규칙이 있어야 한다');
  return source.slice(at, source.indexOf('}', at));
};

test('C: 하위 작업 한 줄 요약은 개수와 상태별 수를 처음 나온 순서로 센다', () => {
  assert.equal(runTasksSummaryText(['완료', '완료', '확인 필요', '완료']), '작업 4개 · 완료 3 · 확인 필요 1');
  assert.equal(runTasksSummaryText(['실패']), '작업 1개 · 실패 1');
  assert.equal(runTasksSummaryText([]), '작업 0개');
});

test('C: 실행 상세의 하위 작업은 details 한 줄로 접고, 다시 그려도 펼친 상태를 기억한다', () => {
  assert.match(app, /const more = node\('details', 'run-tasks-more'\);/);
  assert.match(app, /more\.open = runTasksOpen\.has\(key\);/);
  assert.match(app, /const summary = node\('summary', 'run-tasks-summary disclosure'\);/, '펼침 표시는 공용 꺾쇠(disclosure)를 쓴다');
  assert.match(app, /for \(const row of \$\('run-tasks'\)\.querySelectorAll\('\.run-task-link'\)\)/, '실행 기록 창의 상태 갱신은 접힌 목록 안의 줄을 찾는다');
  assert.match(rule(css, '.run-tasks-summary-text'), /overflow: hidden; text-overflow: ellipsis; white-space: nowrap;/, '요약은 한 줄이다');
});

test('C: 실행 요청문은 접힌 상태에서 한 줄이고 더 보기는 같은 줄에 있다', () => {
  assert.match(css, /\.request-text \.is-clamped:is\(\.studio-run-request, \.run-request\) \{ -webkit-line-clamp: 1; \}/);
  assert.match(css, /\.request-text:has\(> \.is-clamped:is\(\.studio-run-request, \.run-request\)\) \{ grid-template-columns: minmax\(0, 1fr\) auto;/);
  assert.match(app, /textEl\.scrollHeight <= textEl\.clientHeight \+ 1 && textEl\.scrollWidth <= textEl\.clientWidth \+ 1;/, '한 줄 말줄임도 넘치면 더 보기를 보인다');
});

test('C: Diff 머리는 파일 이름이 첫 줄 전체 폭이고 버튼은 다음 줄, 되돌리기는 줄 끝이다', () => {
  assert.match(rule(css, '.diff-header'), /display: grid; grid-template-columns: minmax\(0, 1fr\);/);
  assert.match(rule(css, '.diff-restore-btn'), /margin-left: auto;/);
  // 5차 C: Diff 복사·크게 보기는 테두리 없는 코드 복사 버튼에서 조용한 버튼으로 바뀌었다(test/polish-5-c.test.js).
  assert.match(rule(css, '.diff-restore-btn'), /min-height: var\(--control-h\);/);
  assert.match(diff, /head\.append\(titleWrap, right\);/);
});

test('C: 파일을 고르면 Diff가 보이게 스크롤하고, 패널의 Diff 본문은 창 높이를 따라 커진다', () => {
  assert.match(app, /renderDiff\(targetViewer, \{ path: filePath, kind: 'unavailable', content: '', truncated: false \}\);\n  \}\n  revealDiff\(targetViewer, listEl\);/);
  assert.match(app, /const scroller = viewer\.closest\('\.studio-pane, \.run-content'\);/);
  // 얼마나 내리는지는 run-story-app.test.js가 숫자로 확인합니다.
  assert.match(app, /const section = listEl\.closest\('\.changes-section'\);\n[^\n]*\n  const stops = \[\[section, 1 \/ 2, 8\], \[section\?\.querySelector\('\.changes-switch'\), 1 \/ 3, 4\], \[listEl\.querySelector\('\.change-file-btn\.is-active'\), 0, 8\]\]/, '달라진 파일 제목, 어느 변경인지 알리는 버튼, 안 되면 고른 파일 줄을 위쪽에 남긴다');
  // 풀 리뉴얼: 기록 · Diff 탭이 드릴다운으로 전환되어 Diff 뷰어 최대 높이를 더 넉넉히 확보한다.
  assert.match(css, /#studio-diff-viewer \.diff-lines \{ max-height: max\(280px, calc\(100dvh - 240px\)\); \}/);
});

test('C: 아래 끝에 걸린 Diff는 24px 흐림 띠로 끝난다(Diff 안, 패널 탭 칸, 실행 기록 창)', () => {
  assert.match(diff, /frame\.classList\.toggle\('has-more-below', scroller\.scrollTop \+ scroller\.clientHeight < scroller\.scrollHeight - 1\);/);
  assert.match(rule(css, '.diff-scroll::before'), /bottom: 0; height: 24px; background: linear-gradient\(to bottom, transparent, var\(--surface-code\)\); pointer-events: none; opacity: 0;/);
  assert.match(css, /\.diff-scroll\.has-more-below::before \{ opacity: 1; \}/);
  assert.match(rule(css, '#studio-pane-history.has-more-below::after'), /position: sticky; bottom: 0; flex: none; height: 24px; margin-top: -24px;.*pointer-events: none;/);
  assert.match(rule(css, '#run-dialog.has-more-below::after'), /position: absolute;.*bottom: 0; height: 24px;.*pointer-events: none;/);
  assert.match(app, /watchScrollFade\(\$\('studio-pane-history'\)\);\nwatchScrollFade\(document\.querySelector\('#run-dialog \.run-content'\)\);/);
  assert.match(app, /const fadeHost = scroller\.closest\('dialog'\) \|\| scroller;/);
});

test('C: 경로 말줄임은 폴더 쪽 한 곳뿐이고, 이름과 확장자는 한 글자 흐름으로 붙어 두 줄까지 줄바꿈한다', () => {
  assert.match(rule(css, '.path-dir'), /flex: 0 1000 auto; min-width: 2ch; overflow: hidden; text-overflow: ellipsis; direction: rtl;/, '폴더가 먼저 줄고 …/ 두 글자는 남는다');
  const name = rule(css, '.path-name');
  assert.match(name, /display: block; flex: 0 0 auto; min-width: 0; max-width: calc\(100% - 2ch\); white-space: normal; overflow-wrap: anywhere;/);
  assert.doesNotMatch(css, /\.path-(stem|ext|name)[^{]*\{[^}]*text-overflow/, '이름·확장자에는 말줄임이 없다');
  assert.doesNotMatch(rule(css, '.path-name'), /display: flex/, '이름과 확장자 사이에 상자 경계(빈칸)가 생기지 않는다');
  assert.match(css, /\.changes-list :is\(li, \.change-file-btn\) \.path-name::before \{ content: ""; float: right;/, '목록 표시(변경·새 파일)는 경로 첫 줄만 비운다');
  assert.match(app, /li\.className = 'is-label-' \+ label\.length;/);
});

test('C: 패널 묶음은 테두리 상자 대신 여백과 구분선으로 나눈다', () => {
  assert.match(rule(css, '.member-card'), /border-radius: 0; background: transparent;/);
  assert.doesNotMatch(rule(css, '.member-card'), /border: 1px/);
  assert.match(css, /\.member-card \+ \.member-card \{ border-top: 1px solid var\(--line\); \}/);
  assert.match(css, /\.task-item \+ \.task-item \{ border-top: 1px solid var\(--line\); border-radius: 0; \}/);
  assert.doesNotMatch(rule(css, '.task-item'), /border: 1px/);
  assert.match(css, /\.history-list > li \+ li \{ border-top: 1px solid var\(--line\); \}/);
  for (const selector of ['history-card', 'run-task-link', 'change-file-btn']) assert.match(css, new RegExp('\\n\\.' + selector + ' \\{[^}]*border: 0;'), selector + '는 테두리가 없다');
  assert.match(rule(css, '.filter-pill'), /border: 1px solid transparent;/, '선택 안 된 필터는 테두리가 없다');
  assert.match(rule(css, '.studio-tab.is-active'), /border-color: transparent;/);
});

test('C: 라이트 테마 회색·강조 바탕 위 보조 글자는 대비가 충분한 색을 쓴다', () => {
  assert.match(rule(css, '.history-status'), /color: var\(--muted\);/, '선택된 실행(강조 바탕) 위에서도 4.5:1 이상');
  assert.match(rule(css, '.diff-badge.is-new'), /color: var\(--diff-add-ink\);/);
  assert.match(rule(css, '.changes-list li'), /background: transparent;/, '변경 표시 뒤에 회색 카드가 없다');
});
