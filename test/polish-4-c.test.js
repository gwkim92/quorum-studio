// 화면 마감 4차 C(오른쪽 패널·Diff): 순수 함수와 CSS·앱 코드 구조를 DOM 없이 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { runTasksSummaryText } from '../public/diff.js';

const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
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
  assert.match(rule(css, '.run-tasks-summary-text'), /overflow: hidden; text-overflow: ellipsis; white-space: nowrap;/, '요약은 한 줄이다');
});

test('C: 실행 요청문은 접힌 상태에서 한 줄이고 더 보기는 같은 줄에 있다', () => {
  assert.match(css, /\.request-text \.is-clamped\.studio-run-request \{ -webkit-line-clamp: 1; \}/);
  assert.match(css, /\.request-text:has\(> \.is-clamped\.studio-run-request\) \{ grid-template-columns: minmax\(0, 1fr\) auto;/);
  assert.match(app, /textEl\.scrollHeight <= textEl\.clientHeight \+ 1 && textEl\.scrollWidth <= textEl\.clientWidth \+ 1;/, '한 줄 말줄임도 넘치면 더 보기를 보인다');
});

test('C: 실행 기록 목록은 아래로 더 있으면 24px 흐림 띠로 끝나고, 변경 보기에는 두지 않는다', () => {
  // 변경 보기는 파일을 모두 이어 보이므로 코드 위에 띠를 덮지 않습니다. 줄이 잘린 것만으로 더 있음을 압니다.
  assert.match(css, /#studio-pane-history\.has-more-below:not\(:has\(> \.changes-view:not\(\[hidden\]\)\)\)::after \{[^}]*position: sticky; bottom: 0; flex: none; height: 24px; margin-top: -24px;[^}]*pointer-events: none; \}/);
  assert.match(app, /watchScrollFade\(\$\('studio-pane-history'\)\);/);
});

test('C: 경로 말줄임은 폴더 쪽 한 곳뿐이고, 이름과 확장자는 한 글자 흐름으로 붙어 두 줄까지 줄바꿈한다', () => {
  assert.match(rule(css, '.path-dir'), /flex: 0 1000 auto; min-width: 2ch; overflow: hidden; text-overflow: ellipsis; direction: rtl;/, '폴더가 먼저 줄고 …/ 두 글자는 남는다');
  const name = rule(css, '.path-name');
  assert.match(name, /display: block; flex: 0 0 auto; min-width: 0; max-width: calc\(100% - 2ch\); white-space: normal; overflow-wrap: anywhere;/);
  assert.doesNotMatch(css, /\.path-(stem|ext|name)[^{]*\{[^}]*text-overflow/, '이름·확장자에는 말줄임이 없다');
  assert.doesNotMatch(rule(css, '.path-name'), /display: flex/, '이름과 확장자 사이에 상자 경계(빈칸)가 생기지 않는다');
});

test('C: 패널 묶음은 테두리 상자 대신 여백과 구분선으로 나눈다', () => {
  assert.match(rule(css, '.member-card'), /border-radius: 0; background: transparent;/);
  assert.doesNotMatch(rule(css, '.member-card'), /border: 1px/);
  assert.match(css, /\.member-card \+ \.member-card \{ border-top: 1px solid var\(--line\); \}/);
  assert.match(css, /\.task-item \+ \.task-item \{ border-top: 1px solid var\(--line\); border-radius: 0; \}/);
  assert.doesNotMatch(rule(css, '.task-item'), /border: 1px/);
  assert.match(css, /\.history-list > li \+ li \{ border-top: 1px solid var\(--line\); \}/);
  for (const selector of ['history-card', 'run-task-link', 'changes-file']) assert.match(css, new RegExp('\\n\\.' + selector + ' \\{[^}]*border: 0;'), selector + '는 테두리가 없다');
  assert.match(rule(css, '.filter-pill'), /border: 1px solid transparent;/, '선택 안 된 필터는 테두리가 없다');
  assert.match(rule(css, '.studio-tab.is-active'), /border-color: transparent;/);
});

test('C: 라이트 테마 회색·강조 바탕 위 보조 글자는 대비가 충분한 색을 쓴다', () => {
  assert.match(rule(css, '.history-status'), /color: var\(--muted\);/, '선택된 실행(강조 바탕) 위에서도 4.5:1 이상');
  assert.match(rule(css, '.file-label'), /color: var\(--muted\);/);
  assert.match(rule(css, '\n.changes-file'), /background: transparent;/, '변경 표시 뒤에 회색 카드가 없다');
});
