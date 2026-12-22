// 프런트엔드 풀 리뉴얼 규칙 검증: 토큰 정리, SVG 통일, 컨트롤 단일화, 드릴다운·커맨드 팔레트, CSP.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
const diff = readFileSync(new URL('../public/diff.js', import.meta.url), 'utf8');

const rule = (source, selector) => {
  const at = source.indexOf(selector + ' {');
  assert.notEqual(at, -1, selector + ' 규칙이 있어야 한다');
  return source.slice(at, source.indexOf('}', at));
};

test('리뉴얼: 미사용 토큰(--anti-line, --claude-line, --codex-line)을 제거한다', () => {
  assert.doesNotMatch(css, /--(anti|claude|codex)-line\b/);
});

test('리뉴얼: 원시 유니코드 UI 기호 대신 인라인 SVG 아이콘을 쓴다', () => {
  const htmlWithoutKbdHint = html.replace(/↑↓ 이동/, '');
  for (const symbol of ['«', '☰', '⋯', '▤', '⚙', '⤢', '×', '↑', '◈', '≡', '›', '⎇']) {
    assert.ok(!htmlWithoutKbdHint.includes(symbol), 'index.html에 원시 기호 ' + symbol + '가 남지 않는다');
  }
  assert.match(app, /function svgIcon\(kind\)/);
  assert.match(app, /const ns = 'http:\/\/www\.w3\.org\/2000\/svg';/);
  assert.match(app, /createElementNS\(ns, 'svg'\)/);
  assert.doesNotMatch(app, /innerHTML\s*=\s*['"]<svg/i);
  assert.doesNotMatch(diff, /innerHTML\s*=\s*['"]<svg/i);
});

test('리뉴얼: 사이드바 하단의 중복 연결 버튼과 장식 줄을 제거한다', () => {
  assert.doesNotMatch(html, /id="open-connections"/);
  assert.doesNotMatch(html, /class="local-note"/);
  assert.match(html, /id="sidebar-engines"/);
  assert.match(html, /id="open-storage"/);
  assert.match(html, /id="theme-switcher"/);
});

test('리뉴얼: 모든 컴퓨터 사용 토글은 role="switch" 단일 규격 스위치를 쓴다', () => {
  for (const id of ['computer-use', 'split-task-computer-use', 'task-computer-use']) {
    assert.match(html, new RegExp('id="' + id + '"[^>]*role="switch"'), id + '에 role="switch"가 있다');
  }
  assert.match(css, /input\[type="checkbox"\]\[role="switch"\],\n\.composer-tools \.computer-option input \{/);
});

test('리뉴얼: 팀 탭에 워크스페이스 요약 섹션이 있고 로스터 버튼·컨텍스트 막대가 통일돼 있다', () => {
  assert.match(html, /id="studio-workspace-summary"/);
  assert.match(html, /id="studio-workspace-fields"/);
  assert.match(app, /button\('quiet-button member-reset', '세션 초기화'/);
  assert.match(rule(css, '.context-meter'), /appearance: none;[^}]*height: 6px;/);
});

test('리뉴얼: 스플릿 보기 전송 버튼은 콤팩트 원형 아이콘 버튼이다', () => {
  assert.match(html, /id="split-task-send" class="primary send split-send"/);
  assert.match(css, /\.split-task-actions \.split-send \{ margin-left: auto; width: 30px; height: 30px;/);
});

test('리뉴얼: 기록 · Diff 탭은 목록-상세 드릴다운과 의미별 변경 상태 배지를 쓴다', () => {
  assert.match(html, /id="studio-run-back"/);
  assert.match(app, /\$\('studio-run-back'\)\.onclick =/);
  assert.match(app, /\$\('history-section'\)\.hidden = !detail\.hidden;/, '실행 하나든 커밋하지 않은 변경이든 상세를 열면 목록 자리에 보인다');
  for (const cls of ['is-add', 'is-del', 'is-mod', 'is-cleared']) {
    assert.match(app, new RegExp("change-badge " + cls));
    assert.match(css, new RegExp('\\.changes-list \\.change-badge\\.' + cls));
  }
});

test('리뉴얼: 커맨드 팔레트(#run-search-dialog)는 인풋 일체형 상단 바와 하단 힌트 바 구조다', () => {
  const palette = html.slice(html.indexOf('<dialog id="run-search-dialog"'), html.indexOf('</dialog>', html.indexOf('<dialog id="run-search-dialog"')));
  assert.doesNotMatch(palette, /class="dialog-header"/);
  assert.match(palette, /class="palette-input-row"/);
  assert.match(palette, /class="palette-footer"/);
  assert.match(css, /\.palette-input-row input\[type="search"\]/);
});

test('리뉴얼: 작업 세션 창 입력칸은 손잡이 없이 자동 확장되고, 모달 초점 고리가 마우스 열기에 뜨지 않는다', () => {
  assert.match(html, /<textarea id="task-draft" rows="1"/);
  assert.match(rule(css, '.task-form textarea'), /resize: none;\s*field-sizing: content;/);
  assert.match(app, /fitDraft\(\$\('task-draft'\)\);/);
  assert.match(app, /function openModal\(dialog\)/);
  assert.match(css, /dialog:focus \{ outline: none; \}/);
});

test('리뉴얼: 이전 시도 접힘 알약은 점선 대신 실선 알약이고, CSP 위반이 없다', () => {
  const retrySummary = rule(css, '.message-retries-summary');
  assert.match(retrySummary, /border: 1px solid var\(--line\);/);
  assert.doesNotMatch(retrySummary, /dashed/);
  assert.doesNotMatch(html, /\sstyle="/);
  assert.doesNotMatch(app, /\.style\.[a-zA-Z]+\s*=|setAttribute\(\s*['"]style['"]|\.style\.cssText/);
  assert.doesNotMatch(diff, /\.style\.[a-zA-Z]+\s*=|setAttribute\(\s*['"]style['"]|\.style\.cssText/);
});

test('리뉴얼 회귀: 넓은 화면의 상단 바 더 보기(⋯) 버튼은 .icon-button 규칙에 밀리지 않고 숨는다', () => {
  // .icon-button { display: inline-grid } 가 같은 우선순위의 .header-more-trigger { display: none } 뒤에 있으면 넓은 화면에서도 버튼이 보인다.
  const narrowStart = css.indexOf('@media (max-width: 620px)');
  const narrowCss = css.slice(narrowStart, css.indexOf('\n}\n', narrowStart));
  const iconAt = css.indexOf('\n.icon-button {');
  assert.notEqual(iconAt, -1, '.icon-button 기본 규칙이 있어야 한다');
  assert.match(rule(css, '\n.icon-button'), /display: inline-grid;/);
  const hide = /\n([^\s{}][^{}]*header-more-trigger[^{}]*) \{ display: none; \}/u.exec(css);
  assert.ok(hide, '미디어 쿼리 밖에 더 보기 버튼을 숨기는 규칙이 있어야 한다');
  const classes = selector => (selector.match(/\.[\w-]+/gu) || []).length;
  assert.ok(classes(hide[1]) > 1 || hide.index > iconAt, `숨김 규칙(${hide[1]})이 .icon-button보다 우선해야 한다`);
  const show = /\n {2}([^{}]*header-more-trigger[^{}]*) \{ display: inline-grid;/u.exec(narrowCss);
  assert.ok(show, '좁은 화면에서는 더 보기 버튼을 다시 보인다');
  assert.ok(classes(show[1]) >= classes(hide[1]), '좁은 화면 규칙이 넓은 화면 숨김 규칙보다 약하지 않다');
});
