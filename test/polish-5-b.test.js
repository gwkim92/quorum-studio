// 화면 마감 5차 B(상단 바 버튼, 연결 · 사용량 창, 사이드바 상태 칩): CSS·HTML·앱 구조를 DOM 없이 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
const rule = (source, selector) => {
  const at = source.indexOf('\n' + selector + ' {');
  assert.notEqual(at, -1, selector + ' 규칙이 있어야 한다');
  return source.slice(at, source.indexOf('}', at));
};
const block = (source, head) => {
  const at = source.indexOf(head);
  assert.notEqual(at, -1, head + ' 묶음이 있어야 한다');
  return source.slice(at, source.indexOf('\n}\n', at));
};
const buttonTag = id => {
  const at = html.indexOf('id="' + id + '"');
  assert.notEqual(at, -1, id + ' 버튼이 있어야 한다');
  const start = html.lastIndexOf('<button', at);
  return html.slice(start, html.indexOf('</button>', at) + 9);
};
const hex = value => [1, 3, 5].map(i => parseInt(value.slice(i, i + 2), 16));
const luminance = rgb => {
  const channel = v => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; };
  return 0.2126 * channel(rgb[0]) + 0.7152 * channel(rgb[1]) + 0.0722 * channel(rgb[2]);
};
const contrast = (a, b) => { const [x, y] = [luminance(a), luminance(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
const lightToken = name => {
  const root = css.slice(css.indexOf(':root {'), css.indexOf('\n}\n', css.indexOf(':root {')));
  const match = root.match(new RegExp('--' + name + ':\\s*([^;]+);'));
  assert.ok(match, name + ' 토큰이 있어야 한다');
  return match[1].trim();
};

test('5B: 사용량·알림·설정은 아이콘이 붙은 조용한 버튼이고 이름은 aria-label로 남는다', () => {
  for (const [id, label] of [['open-usage', '사용량'], ['toggle-notify', '알림'], ['open-settings', '설정']]) {
    const tag = buttonTag(id);
    assert.match(tag, /class="quiet-button has-icon[ "]/, id + ': .quiet-button.has-icon');
    assert.match(tag, new RegExp('aria-label="' + label + '"'), id + ': aria-label');
    const svg = tag.match(/<svg[^>]*>/)?.[0] || '';
    assert.ok(svg, id + ': 인라인 SVG 아이콘');
    for (const attr of ['width="16"', 'height="16"', 'aria-hidden="true"', 'stroke="currentColor"', 'stroke-width="1.5"']) assert.ok(svg.includes(attr), id + ': ' + attr);
    assert.match(tag, new RegExp('<span class="quiet-label">' + label + '</span>'), id + ': 글자는 따로 숨길 수 있는 칸');
    assert.doesNotMatch(tag, /style="/, id + ': 인라인 style 없음(CSP)');
  }
});

test('5B: 알림 버튼은 켜고 끌 때 아이콘을 지우지 않고 글자 칸과 aria-label만 바꾼다', () => {
  const at = app.indexOf('function renderNotifyButton()');
  const body = app.slice(at, app.indexOf('\n}\n', at));
  assert.doesNotMatch(body, /statusText\(buttonEl, /, '버튼 전체 글자를 덮어쓰면 아이콘이 사라진다');
  assert.match(body, /querySelector\('\.quiet-label'\)/);
  assert.match(body, /setAttribute\('aria-label', label\)/);
  assert.match(body, /setAttribute\('aria-pressed', String\(active\)\)/, '켜진 상태는 aria-pressed');
  assert.match(body, /classList\.toggle\('is-active', active\)/, '켜진 상태는 .is-active(강조색)');
  const active = css.match(/\n\.notify-button\.is-active, \.notify-button\.is-active:hover:not\(:disabled\) \{[^}]*\}/)?.[0] || '';
  assert.match(active, /color: var\(--accent-ink\)/, '켜진 상태는 마우스를 올려도 강조색');
});

test('5B: 상단 바 안에서만 아이콘·글자를 한 줄에 맞추고, 좁은 상단 바에서는 글자를 숨긴다', () => {
  assert.match(rule(css, '.quiet-button.has-icon'), /display: inline-flex;[^}]*align-items: center;[^}]*gap: 5px/, '아이콘·글자 정렬은 공통 규칙(D)');
  assert.match(rule(css, '.workspace-actions .quiet-button.has-icon[hidden]'), /display: none/, 'hidden 속성을 이긴다(⋯ 목록 안팎 모두)');
  assert.doesNotMatch(css, /\.header-more:not\(:popover-open\) > \.quiet-button\.has-icon \{/, '공통 규칙과 같은 값을 상단 바에서 되풀이하지 않는다');
  assert.match(rule(css, '.workspace-actions .quiet-button'), /min-height: var\(--control-h\)/, '28px');
  assert.match(rule(css, '.workspace-actions .inspector-toggle, .workspace-head > .sidebar-open-btn'), /height: var\(--control-h\)/, '같은 줄의 ▤·☰도 28px');
  // 좁은 상단 바(519px 이하)와, 오른쪽 패널이 붙어 첫 줄이 빠듯한 700~959px에서는 글자를 화면에서만 숨겨 경로·제목 자리를 지킨다.
  const tightHead = block(css, '@container workspace-head (max-width: 519px) or ((min-width: 700px) and (max-width: 959px))');
  assert.match(tightHead, /\.header-more:not\(:popover-open\) \.quiet-label \{[^}]*clip-path: inset\(50%\)/, '빠듯한 상단 바: 글자는 화면에서만 숨김');
  assert.match(css, /\.header-more:popover-open > button > svg \{ display: none; \}/, '⋯ 목록 안에서는 아이콘을 빼서 글자 시작을 맞춘다(4차)');
  // 조용한 버튼의 기본 규칙(D)은 한 번만 있다(B가 따로 만들지 않는다).
  assert.equal(css.match(/\n\.quiet-button\.has-icon \{/g)?.length, 1, '기본 has-icon 규칙은 한 곳');
});

test('5B: 폴더 경로가 넘치면 말줄임은 앞쪽 단계에 생기고 마지막 폴더 이름은 남는다', () => {
  assert.match(rule(css, '.workspace-detail.is-path'), /direction: rtl;[^}]*text-align: left/, '줄이는 방향만 바꾼다');
  assert.match(css, /\n\.workspace-detail\.is-path::before, \.workspace-detail\.is-path::after \{ content: "\\200E"; \}/, "'…/' 기호가 반대쪽으로 옮겨 가지 않게 LRM");
  assert.doesNotMatch(rule(css, '.workspace-detail'), /direction/, '체험 안내·오류 문장은 뒤쪽에서 줄인다');
  assert.match(app, /\$\('workspace-detail'\)\.classList\.toggle\('is-path', Boolean\(room\.workspace && !room\.demo\)\)/);
  assert.match(app, /새로고침하세요\.';\n  \$\('workspace-detail'\)\.classList\.remove\('is-path'\)/, '오류 문장으로 바꿀 때 폴더 표시를 끈다');
});

test('5B: 연결 · 사용량 창은 창 → 에이전트 묶음 두 겹만 테두리 상자다', () => {
  assert.match(rule(css, '.connection-row'), /border: 1px solid var\(--line\)/, '묶음은 테두리 상자');
  const fourSides = /(^|[;{\s])border: (?!0)[^;]*solid/;
  for (const selector of ['.account-box', '.quota', '.account-item', '.account-form', '.account-confirm']) {
    assert.doesNotMatch(rule(css, selector), fourSides, selector + ': 네 변 테두리 없음');
  }
  assert.match(rule(css, '.connection-row code'), /border: 0;/, '명령 칸은 배경만');
  assert.match(rule(css, '.account-box'), /border-top: 1px solid var\(--line\)/, '계정은 구분선으로 나눈다');
  assert.match(rule(css, '.account-item'), /border-top: 1px solid var\(--line\)/, '계정 항목은 구분선으로 나눈다');
  assert.match(rule(css, '.quota + .quota'), /border-left: 1px solid var\(--line\)/, '사용량 두 칸은 세로 구분선');
  assert.match(rule(css, '.quota-reset'), /font-size: var\(--text-min\)/, '갱신 시각도 12px 이상');
});

test('5B: 계정 관리 버튼은 조용한 버튼과 보조·기본 버튼 두 단계만 쓴다', () => {
  for (const text of ['이 계정 쓰기', '이름 바꾸기', '삭제', '명령 복사', '상태 다시 확인']) {
    assert.match(app, new RegExp("button\\('quiet-button', '" + text + "'"), text + ': 조용한 버튼');
  }
  assert.match(app, /button\('quiet-button account-add', '계정 추가'/);
  for (const text of ['취소', '그래도 바꾸기']) assert.match(app, new RegExp("button\\('secondary', '" + text + "'"), text + ': 보조 버튼');
  assert.match(app, /button\('secondary stop', '목록에서 빼기'/);
  assert.doesNotMatch(css, /\.account-actions \.secondary, \.account-form-actions button, \.account-add \{ min-height: 30px/, '공용 값에 없는 30px 덮어쓰기 없음');
  assert.match(rule(css, '.account-box .quiet-button'), /min-height: var\(--control-h\)/);
  assert.match(block(css, '@media (max-width: 620px) {\n  .account-box'), /\.account-box :is\(\.quiet-button, \.secondary, \.primary\) \{ min-height: var\(--touch-h-sub\)/);
  assert.match(css, /#connection-dialog \.dialog-header \.secondary \{ min-height: var\(--touch-h-sub\); \}/, '620px 이하 창 머리의 새로고침은 닫기와 같은 40px');
  assert.doesNotMatch(rule(css, '.account-confirm'), /line-height/, '확인 상자의 줄 간격이 버튼 높이를 바꾸지 않는다');
});

test('5B: 사이드바 상태 칩 글자는 라이트 테마에서도 대비 4.5:1 이상이다', () => {
  const sidebarBg = hex(lightToken('sidebar-bg'));
  for (const kind of ['approval', 'reply', 'failed']) {
    const body = rule(css, '.room-attention.is-' + kind);
    const color = body.match(/[^-]color: var\(--([a-z-]+)\)/)?.[1];
    assert.ok(color, kind + ': 글자 색');
    const wash = lightToken({ approval: 'amber-wash', reply: 'anti-wash', failed: 'red-wash' }[kind]).match(/rgba\((\d+), (\d+), (\d+), ([\d.]+)\)/).slice(1).map(Number);
    const bg = sidebarBg.map((v, i) => wash[i] * wash[3] + v * (1 - wash[3]));
    assert.ok(contrast(hex(lightToken(color)), bg) >= 4.5, kind + ': ' + contrast(hex(lightToken(color)), bg).toFixed(2));
  }
});
