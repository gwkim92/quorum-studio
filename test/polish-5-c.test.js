// 화면 마감 5차 C(오른쪽 패널·Diff·실행 상세 창): 순수 함수와 CSS·앱 코드 구조를 DOM 없이 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { changeLabel, diffDisplayLines, hunkLabel, numberDiffLines, parseHunkHeader } from '../public/diff.js';

const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
const diff = readFileSync(new URL('../public/diff.js', import.meta.url), 'utf8');
const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
const rule = (source, selector) => {
  const at = source.indexOf(selector + ' {');
  assert.notEqual(at, -1, selector + ' 규칙이 있어야 한다');
  return source.slice(at, source.indexOf('}', at));
};
// 화면 줄마다 [옛 번호, 새 번호, 종류]만 뽑습니다.
const numbers = raw => numberDiffLines(diffDisplayLines(raw).lines).map(line => [line.oldNo, line.newNo, line.kind]);

test('5C: 구간 머리를 읽는다(,개수 생략은 1줄, 뒤 문맥 글자 포함)', () => {
  assert.deepEqual(parseHunkHeader('@@ -1,48 +1,49 @@'), { oldStart: 1, oldCount: 48, newStart: 1, newCount: 49, context: '' });
  assert.deepEqual(parseHunkHeader('@@ -3 +3 @@'), { oldStart: 3, oldCount: 1, newStart: 3, newCount: 1, context: '' });
  assert.deepEqual(parseHunkHeader('@@ -52,9 +52,10 @@ export const limit51 = 51000;'), { oldStart: 52, oldCount: 9, newStart: 52, newCount: 10, context: 'export const limit51 = 51000;' });
  assert.equal(parseHunkHeader(' keep'), null);
  assert.equal(parseHunkHeader('@@ 망가진 머리 @@'), null);
});

test('5C: 구간 머리는 읽을 수 있는 말로 바꾼다(추가·삭제·한 줄·문맥)', () => {
  assert.equal(hunkLabel('@@ -1,48 +1,49 @@'), '1–48행 → 1–49행');
  assert.equal(hunkLabel('@@ -3 +3 @@'), '3행 → 3행');
  assert.equal(hunkLabel('@@ -0,0 +1,3 @@'), '1–3행 추가', '새 파일');
  assert.equal(hunkLabel('@@ -0,0 +1 @@'), '1행 추가');
  assert.equal(hunkLabel('@@ -1,4 +0,0 @@'), '1–4행 삭제', '지운 파일');
  assert.equal(hunkLabel('@@ -52,9 +52,10 @@ export const limit51 = 51000;'), '52–60행 → 52–61행 · export const limit51 = 51000;');
  assert.equal(hunkLabel('@@ 망가진 머리 @@'), '@@ 망가진 머리 @@', '읽지 못하면 원문 그대로');
});

test('5C: 줄 번호는 구간마다 다시 매기고, 추가 줄은 옛 번호가, 삭제 줄은 새 번호가 빈다', () => {
  const raw = [
    'diff --git a/x.js b/x.js',
    'index 1..2 100644',
    '--- a/x.js',
    '+++ b/x.js',
    '@@ -1,4 +1,4 @@',
    ' a',
    '-b',
    '+B',
    ' c',
    ' d',
    '@@ -52,3 +52,4 @@ function tail() {',
    ' x',
    '-y',
    '+Y',
    '+Y2',
    ' z',
    '-last',
    '\\ No newline at end of file',
    '+LAST',
    '\\ No newline at end of file',
  ].join('\n');
  assert.deepEqual(numbers(raw), [
    [null, null, 'is-hunk'],
    [1, 1, 'is-ctx'], [2, null, 'is-del'], [null, 2, 'is-add'], [3, 3, 'is-ctx'], [4, 4, 'is-ctx'],
    [null, null, 'is-hunk'],
    [52, 52, 'is-ctx'], [53, null, 'is-del'], [null, 53, 'is-add'], [null, 54, 'is-add'], [54, 55, 'is-ctx'],
    [55, null, 'is-del'], [null, null, 'is-meta'], [null, 56, 'is-add'], [null, null, 'is-meta'],
  ]);
  const lines = numberDiffLines(diffDisplayLines(raw).lines);
  assert.equal(lines[0].label, '1–4행 → 1–4행');
  assert.equal(lines[6].label, '52–54행 → 52–55행 · function tail() {');
  assert.equal(lines[0].text, '@@ -1,4 +1,4 @@', '원문 글자는 그대로 둔다');
});

test('5C: 새 파일·지운 파일·여러 파일 Diff에서도 번호가 맞는다', () => {
  assert.deepEqual(numbers('--- /dev/null\n+++ b/n.txt\n@@ -0,0 +1,2 @@\n+one\n+two'), [[null, null, 'is-hunk'], [null, 1, 'is-add'], [null, 2, 'is-add']]);
  assert.deepEqual(numbers('diff --git a/g.js b/g.js\ndeleted file mode 100644\n--- a/g.js\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-one\n-two\n'),
    [[null, null, 'is-hunk'], [1, null, 'is-del'], [2, null, 'is-del']]);
  const two = 'diff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -10 +10 @@\n-p\n+q\ndiff --git a/b b/b\n--- a/b\n+++ b/b\n@@ -1,2 +1,2 @@\n x\n-y\n+z';
  assert.deepEqual(numbers(two), [[null, null, 'is-hunk'], [10, null, 'is-del'], [null, 10, 'is-add'], [null, null, 'is-hunk'], [1, 1, 'is-ctx'], [2, null, 'is-del'], [null, 2, 'is-add']]);
  assert.deepEqual(numbers('+loose'), [[null, null, 'is-add']], '구간 머리 앞 줄은 번호를 매기지 않는다');
  assert.deepEqual(numberDiffLines([]), []);
});

test('5C: Diff 줄은 옛 번호·새 번호·기호·내용 칸이고, 번호와 기호 칸은 선택·복사되지 않는다', () => {
  assert.match(diff, /const oldCell = el\('span', 'diff-no is-old', /);
  assert.match(diff, /const newCell = el\('span', 'diff-no is-new', /);
  assert.match(diff, /row\.append\(oldCell, newCell, el\('span', 'diff-sign', sign\), el\('span', 'diff-text', /);
  assert.match(rule(css, '.diff-line'), /display: grid; grid-template-columns: var\(--diff-no-w\) var\(--diff-no-w\) 2ch auto;/);
  assert.match(rule(css, '.diff-no, .diff-sign'), /user-select: none;/);
  assert.match(rule(css, '.diff-no'), /color: var\(--muted\);[^}]*text-align: right;/);
  // 1ch는 12px 고정폭 글자에서 7.2px 안팎이므로 네 자리여도 (4ch + 6px) × 2 = 70px 안팎입니다.
  assert.match(css, /\.diff-lines\.digits-4 \{ --diff-no-w: calc\(4ch \+ 6px\); \}/);
  assert.match(diff, /navigator\.clipboard\.writeText\(result\.content \|\| ''\)/, '복사는 원문 그대로');
  assert.match(diff, /row\.title = text;/, '바꾼 구간 머리의 원문은 title에 둔다');
});

test('5C: Diff 도구 줄 버튼은 모두 조용한 버튼이고 되돌리기와 높이가 같다', () => {
  assert.match(diff, /el\('button', 'quiet-button diff-copy', '복사'\)/);
  // 풀 리뉴얼: 크게 보기 버튼도 ⤢ 기호 대신 .quiet-button.has-icon + 인라인 SVG 아이콘을 쓴다.
  assert.match(diff, /el\('button', 'quiet-button has-icon diff-expand'\)/);
  assert.match(diff, /popoutIcon\(\)/);
  assert.doesNotMatch(diff, /code-copy/, 'Diff 머리에는 코드 블록 복사 버튼 모양을 쓰지 않는다');
  assert.match(rule(css, '.quiet-button'), /min-height: var\(--control-h\);/, '조용한 버튼 기본 높이(D)');
  assert.match(rule(css, '.diff-restore-btn'), /min-height: var\(--control-h\);/, '되돌리기도 같은 28px');
  assert.doesNotMatch(css, /\n\.quiet-button \{[^}]*\}\n[\s\S]*\n\.quiet-button \{/, '조용한 버튼 기본 규칙은 하나뿐이고 C는 고치지 않는다');
});

test('5C: 패널·스플릿 보기의 글자 버튼은 조용한 버튼이고 ← 목록은 아이콘 버튼이다', () => {
  // 풀 리뉴얼: 목록 글자를 <span>목록</span>으로 감싸 아이콘 간격을 맞춘다.
  assert.match(html, /<button type="button" class="quiet-button has-icon" id="split-task-back"><svg [^>]*aria-hidden="true"[^>]*>[\s\S]*?<\/svg><span>목록<\/span><\/button>/);
  assert.doesNotMatch(html, /style="/, '인라인 style을 쓰지 않는다(CSP)');
  assert.match(app, /button\('quiet-button task-followup', '이어서 지시'/);
  assert.doesNotMatch(rule(css, '.task-followup'), /border|background|color/, '이어서 지시는 조용한 버튼 모양을 덮어쓰지 않는다');
});

test('5C: 실행 상세 창에서는 달라진 파일 묶음 위 구분선을 두지 않아 머리 아래 선이 한 줄이다', () => {
  assert.match(rule(css, '#run-dialog .changes-section'), /border-top: 0;/);
});

// Phase 6 다듬기: 좁은 작업대에서 메타 가운데('claude-fake …')가 말줄임으로 잘리던 것을 고쳐, 시각을 다음 줄로 내리고 앞 줄은 낱말 단위로 줄을 바꿉니다.
test('작업 카드 메타는 [담당 · 상태 · 모델] 줄과 시각 줄로 나뉘고 말줄임으로 자르지 않는다', () => {
  const render = app.slice(app.indexOf('function renderTasks()'), app.indexOf('function renderMcpPermissions'));
  assert.match(render, /node\('span', 'task-meta-text', metaText\)/);
  assert.match(render, /if \(when\) meta\.append\(node\('span', 'task-time', when\)\);/);
  assert.match(render, /meta\.title = \[metaText, when\]\.filter\(Boolean\)\.join\(' · '\);/);
  assert.doesNotMatch(render, /task-meta-sep/);
  assert.doesNotMatch(css, /\.task-meta-items?\b|\.task-meta-sep\b/);
  const meta = rule(css, '.task-meta');
  assert.match(meta, /display: grid;/);
  assert.doesNotMatch(meta, /nowrap|overflow: hidden/);
  assert.doesNotMatch(rule(css, '.task-meta-text'), /text-overflow: ellipsis/);
  assert.match(rule(css, '.task-meta-text'), /word-break: keep-all;/);
});

test('5C2: 이어서 지시는 621px 이상에서 올린 줄·초점 줄·확인 필요 줄에만 보이고(opacity), 620px 이하는 늘 보인다', () => {
  const render = app.slice(app.indexOf('function renderTasks()'), app.indexOf('function renderMcpPermissions'));
  assert.match(render, /const needsReview = step \? step\.attention : retryable\.has\(task\.status\);/);
  assert.match(render, /node\('li', 'task-item' \+ \(needsReview \? ' needs-review' : ''\)/);
  const wide = css.slice(css.indexOf('@media (min-width: 621px) and (hover: hover)'));
  assert.notEqual(css.indexOf('@media (min-width: 621px) and (hover: hover)'), -1);
  assert.match(wide, /\.task-followup \{ opacity: 0;/);
  assert.match(wide, /\.task-item:is\(:hover, :focus-within, \.needs-review\) \.task-followup \{ opacity: 1; \}/);
  assert.doesNotMatch(wide.slice(0, wide.indexOf('\n}')), /task-followup[^}]*(display: none|visibility: hidden)/, '숨겨도 탭 순서에는 남는다');
});

test('5C2: 패널 탭 줄은 넓은 화면 상단 바와 같은 높이(--head-h)이다', () => {
  assert.match(rule(css, '.studio-tabs'), /min-height: var\(--head-h\);/);
  assert.match(rule(css, '.studio-tabs'), /align-content: center;/);
});

test('5C2: Diff 추가·삭제 줄 글자는 본문 색이고, 색은 줄 배경과 기호 칸에만 쓴다', () => {
  assert.match(rule(css, '.diff-line.is-add'), /background: var\(--diff-add-bg\); color: var\(--body\);/);
  assert.match(rule(css, '.diff-line.is-del'), /background: var\(--diff-del-bg\); color: var\(--body\);/);
  assert.match(rule(css, '.diff-line.is-add .diff-sign'), /color: var\(--diff-add-ink\);/);
  assert.match(rule(css, '.diff-line.is-del .diff-sign'), /color: var\(--diff-del-ink\);/);
  assert.match(rule(css, '.diff-scroll::after'), /width: 24px;/, '오른쪽 흐림 띠는 24px');
});

test('5C2: 달라진 파일 목록은 [폴더 한 줄(앞쪽 말줄임)][파일 이름] 한 가지 방식이고 글자 시작이 같다', () => {
  assert.match(rule(css, '.changes-list :is(li, .change-file-btn) > .path-code'), /display: block;/);
  const dir = rule(css, '.changes-list .path-dir');
  assert.match(dir, /display: block;/);
  assert.match(dir, /width: calc\(100% - var\(--label-w\)\);/, 'round()를 모르는 브라우저용');
  assert.match(dir, /width: calc\(round\(down, 100% - var\(--label-w\), 1ch\) \+ 0\.5px\);/, '폭을 글자 폭의 배수로 맞춰 말줄임표 앞 빈틈을 없앤다');
  assert.match(rule(css, '.changes-list .path-name'), /max-width: none;/);
  assert.match(css, /\.changes-list \.path-name:not\(:first-child\)::before \{ content: none; \}/);
  assert.doesNotMatch(rule(css, '.changes-list .path-name'), /text-overflow/, '파일 이름은 말줄임하지 않는다');
});

test('5C2: 스플릿 보기 다시 실행 안내 상자는 입력칸과 좌우 끝이 같다(12px)', () => {
  assert.match(css, /\.task-recovery\.split-task-recovery \{ margin: 8px 12px 0; \}/);
  assert.match(rule(css, '.split-task-form'), /padding: 10px 12px;/);
});

test('5C2: 눌러지지 않는 강조색 글자는 --muted이고, C 선택자로 조용한 버튼에 테두리를 주지 않는다', () => {
  assert.match(rule(css, '.message-latest'), /color: var\(--muted\);/);
  assert.match(rule(css, '.member-state'), /color: var\(--muted\);/);
  assert.match(rule(css, '.execution-progress div'), /color: var\(--muted\);/);
  const zone = css.slice(css.indexOf('/* Right Context Studio Panel'), css.indexOf('/* Dialogs */'));
  for (const [, selector, body] of zone.matchAll(/([^{}\n]*quiet-button[^{}\n]*)\{([^}]*)\}/g)) {
    if (/\.copied|\.is-active/.test(selector)) continue;
    assert.doesNotMatch(body, /border/, selector.trim() + '는 테두리를 바꾸지 않는다');
  }
});

test('5C: 스플릿 보기 입력칸은 손잡이 없이 1줄에서 6줄까지 늘어난다(본문 입력 상자와 같은 방식)', () => {
  const box = rule(css, '.split-task-form textarea');
  assert.match(box, /resize: none;/);
  assert.match(box, /field-sizing: content;/);
  assert.match(box, /min-height: calc\(1lh \+ 16px\);/);
  assert.match(box, /max-height: calc\(6lh \+ 16px\);/);
  assert.match(html, /<textarea id="split-task-draft" rows="1"/);
  assert.match(app, /fitDraft\(\$\('split-task-draft'\)\);/, 'field-sizing을 모르는 브라우저는 본문과 같은 fitDraft로 맞춘다');
});

test('5C 통합: 달라진 파일 표시 이름은 실행 뒤 Git 상태 코드로 정한다(지운 파일은 삭제)', () => {
  assert.equal(changeLabel({ before: '', after: ' D' }), '삭제');
  assert.equal(changeLabel({ before: '', after: 'D ' }), '삭제');
  assert.equal(changeLabel({ before: ' M', after: 'AD' }), '삭제');
  assert.equal(changeLabel({ before: '', after: 'UD' }), '변경', '충돌 표시는 삭제로 보지 않는다');
  assert.equal(changeLabel({ before: '', after: '??' }), '새 파일');
  for (const after of ['A ', 'AM', ' A']) assert.equal(changeLabel({ before: '', after }), '새 파일', '스테이징한 새 파일: ' + after);
  for (const after of ['AA', 'AU', 'UA']) assert.equal(changeLabel({ before: '', after }), '변경', '충돌 표시는 새 파일로 보지 않는다: ' + after);
  assert.equal(changeLabel({ before: '??', after: 'A ' }), '변경', '있던 파일을 스테이징만 했다');
  assert.equal(changeLabel({ before: '??', after: '??' }), '변경');
  assert.equal(changeLabel({ before: '', after: ' M' }), '변경');
  assert.equal(changeLabel({ before: ' M', after: '' }), '변경 해소');
  assert.match(app, /const label = changeLabel\(file\);/);
});

test('5C 통합: 기본 규칙과 같은 중복·그리지 않는 규칙을 지우고, 작업 세션 창 버튼은 좁은 화면에서 40px이다', () => {
  assert.doesNotMatch(css, /\.split-task-head \.quiet-button\.has-icon/, '아이콘 버튼 배치는 기본 규칙(.quiet-button.has-icon)을 쓴다');
  assert.doesNotMatch(css, /\.split-task-messages \.message:not\(\.user\)::after/);
  const narrow = css.slice(css.indexOf('@media (max-width: 620px)'));
  assert.match(narrow, /#task-dialog :is\(\.quiet-button, \.secondary\) \{ min-height: var\(--touch-h-sub\); \}/);
});

test('5C2: 팀 탭 경고 상태 글자는 연결 창과 같은 섞은 주황이고, 점은 --amber 그대로다', () => {
  assert.match(css, /\.member-state\.inactive \{ color: color-mix\(in srgb, var\(--amber\) 78%, var\(--ink\)\); \}/);
  assert.match(css, /\.member-state\.inactive \.state-dot \{ background: var\(--amber\); \}/);
});
