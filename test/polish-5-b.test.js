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
    assert.match(tag, new RegExp('aria-label="' + label + '" title="' + label + '"'), id + ': aria-label과 title(5차 보정: 621px 이상은 아이콘만)');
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
  assert.match(body, /buttonEl\.title = label;/, '마우스를 올리면 보이는 이름도 같은 글자');
  assert.match(body, /setAttribute\('aria-pressed', String\(active\)\)/, '켜진 상태는 aria-pressed');
  assert.match(body, /classList\.toggle\('is-active', active\)/, '켜진 상태는 .is-active(강조색)');
  const active = css.match(/\n\.notify-button\.is-active, \.notify-button\.is-active:hover:not\(:disabled\) \{[^}]*\}/)?.[0] || '';
  assert.match(active, /color: var\(--accent-ink\)/, '켜진 상태는 마우스를 올려도 강조색');
});

test('5B: 상단 바 안에서만 아이콘·글자를 한 줄에 맞추고, 621px 이상에서는 아이콘만 보인다', () => {
  assert.match(rule(css, '.quiet-button.has-icon'), /display: inline-flex;[^}]*align-items: center;[^}]*gap: 5px/, '아이콘·글자 정렬은 공통 규칙(D)');
  assert.match(rule(css, '.workspace-actions .quiet-button.has-icon[hidden]'), /display: none/, 'hidden 속성을 이긴다(⋯ 목록 안팎 모두)');
  // 5차 보정 B: 닫힌 ⋯ 묶음(621px 이상 상단 바)의 세 버튼은 28px 정사각, 글자는 화면에서만 숨김. 폭 구간별 컨테이너 쿼리는 없앴다.
  assert.match(rule(css, '.header-more:not(:popover-open) > .quiet-button.has-icon'), /width: var\(--control-h\); padding: 0; justify-content: center;/, '28px 정사각');
  assert.doesNotMatch(rule(css, '.header-more:not(:popover-open) > .quiet-button.has-icon'), /display|gap|align-items/, '정렬은 공통 규칙(D)을 되풀이하지 않는다');
  assert.match(rule(css, '.header-more:not(:popover-open) .quiet-label'), /clip-path: inset\(50%\)/, '폭과 상관없이 글자는 화면에서만 숨김');
  assert.doesNotMatch(css, /\(min-width: 700px\) and \(max-width: 959px\)/, '700~959px 구간 규칙은 정리됨');
  assert.match(rule(css, '.workspace-actions .quiet-button'), /min-height: var\(--control-h\)/, '28px');
  assert.match(rule(css, '.workspace-actions .inspector-toggle, .workspace-head > .sidebar-open-btn'), /height: var\(--control-h\)/, '같은 줄의 ▤·☰도 28px');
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

  assert.match(rule(css, '.quota + .quota'), /border-left: 1px solid var\(--line\)/, '사용량 두 칸은 세로 구분선');
  assert.match(rule(css, '.quota-reset'), /font-size: var\(--text-min\)/, '갱신 시각도 12px 이상');
});

test('5B: 계정 관리 버튼은 조용한 버튼과 보조·기본 버튼 두 단계만 쓴다', () => {
  assert.match(app, /button\('quiet-button account-delete', '삭제'/, '삭제: 조용한 버튼(글자 빨강)');
  for (const text of ['이 계정 쓰기', '이름 바꾸기', '명령 복사', '상태 다시 확인']) {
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
  // 상태 말은 공용 부품 하나(.state-pill)로 그립니다. 글자 색은 바탕과 상관없이 같습니다.
  const color = rule(css, '.state-pill').match(/[^-]color: var\(--([a-z-]+)\)/)?.[1];
  assert.ok(color, '글자 색');
  for (const kind of ['attention', 'danger']) {
    const token = rule(css, '.state-pill[data-tone="' + kind + '"]').match(/background: var\(--([a-z-]+)\)/)?.[1];
    const wash = lightToken(token).match(/rgba\((\d+), (\d+), (\d+), ([\d.]+)\)/).slice(1).map(Number);
    const bg = sidebarBg.map((v, i) => wash[i] * wash[3] + v * (1 - wash[3]));
    assert.ok(contrast(hex(lightToken(color)), bg) >= 4.5, kind + ': ' + contrast(hex(lightToken(color)), bg).toFixed(2));
  }
});

// ---------- 5차 보정 B ----------
test('5B2: 넓은 화면의 상단 바 높이는 공용 값 --head-h(56px)이고 글자 크기는 그대로다', () => {
  assert.match(css, /--head-h: 56px;/);
  const head = rule(css, '.workspace-header');
  assert.match(head, /padding: 4px 22px 4px;/, '위 4 + 28 + 1 + 18 + 아래 4 + 변 1 = 56');
  assert.match(css, /@media \(min-width: 881px\) \{ \.workspace-header \{ min-height: var\(--head-h\); \} \}/);
  assert.match(rule(css, '.workspace-head'), /row-gap: 1px;/);
  assert.match(rule(css, '.title-line h1'), /font-size: 16\.5px;/, '제목 글자 크기 그대로');
});

test('5B2: 연결 상태는 팀 탭과 같은 표기(.member-state + 6px 점)이고 주황 글자는 대비 4.5:1 이상이다', () => {
  assert.match(app, /node\('span', 'member-state connection-state' \+ \(\/실패\|필요\/\.test\(stateText\) \? ' inactive' : ''\)\)/);
  assert.match(app, /state\.append\(node\('span', 'state-dot'\), document\.createTextNode\(stateText\)\)/);
  assert.doesNotMatch(app, /node\('span', 'field-hint', connectionLabel\(id\)\)/, '보조 글자(field-hint)로 쓰지 않는다');
  assert.match(rule(css, '.state-dot'), /width: 6px; height: 6px;/, '팀 탭 점(C 규칙, 읽기만)');
  assert.match(rule(css, '.connection-state.inactive'), /color: color-mix\(in srgb, var\(--amber\) 78%, var\(--ink\)\)/);
  // 라이트 테마: 회색 묶음(--surface-2) 위 대비
  const mix = (a, b, t) => a.map((v, i) => v * t + b[i] * (1 - t));
  const amber = mix(hex(lightToken('amber')), hex(lightToken('ink')), 0.78);
  assert.ok(contrast(amber, hex(lightToken('surface-2'))) >= 4.5, contrast(amber, hex(lightToken('surface-2'))).toFixed(2));
});

test('5B2: 사용량 막대는 기본 모양을 지우고 6px 바탕 위에 채움을 그린다(채움:바탕 대비 3:1 이상)', () => {
  const meter = rule(css, '.quota-meter');
  assert.match(meter, /appearance: none;/);
  assert.match(meter, /height: 6px;/);
  assert.match(rule(css, '.quota-meter::-webkit-meter-bar'), /height: 6px;[^}]*background: var\(--line-strong\)/);
  assert.match(css, /\.quota-meter::-webkit-meter-even-less-good-value \{ height: 100%; border-radius: 999px; background: var\(--accent-ink\); \}/);
  const bg = hex(lightToken('surface-2'));
  const line = lightToken('line-strong').match(/rgba\((\d+), (\d+), (\d+), ([\d.]+)\)/).slice(1).map(Number);
  const track = bg.map((v, i) => line[i] * line[3] + v * (1 - line[3]));
  assert.ok(contrast(hex(lightToken('accent-ink')), track) >= 3, contrast(hex(lightToken('accent-ink')), track).toFixed(2));
});

test('5B2: 에이전트 묶음 안 가로 구분선은 계정과 사용량 사이 한 줄뿐이다', () => {
  const lines = ['.account-box', '.account-item', '.account-manage > .account-form', '.account-form'].filter(sel => /border-(top|bottom): 1px solid/.test(rule(css, sel)));
  assert.deepEqual(lines, [], '계정·계정 목록·추가 양식은 여백으로 나눈다');
  assert.match(rule(css, '.quota-panels'), /margin-top: 16px; padding-top: 14px; border-top: 1px solid var\(--line\)/, '남는 한 줄');
  assert.match(rule(css, '.account-box'), /margin-top: 16px;/);
});

test('5B2: 창 링크는 한 가지 모양이고, 계정 안내 문장은 상자가 아니며 마우스 초점 테두리가 남지 않는다', () => {
  assert.match(app, /node\('a', 'connection-link', person\.product \+ ' 설치 안내'\)/);
  assert.match(rule(css, '.connection-link'), /color: var\(--accent-ink\);[^}]*text-decoration: underline/);
  const message = rule(css, '.account-message');
  assert.match(message, /border-left: 2px solid var\(--accent\)/, '왼쪽 2px 강조 막대');
  assert.doesNotMatch(message, /(^|[;{\s])border: /, '네 변 테두리 없음');
  assert.match(css, /\.account-message:focus, \.account-box \.form-error:focus \{ outline: none; \}/);
  assert.match(css, /\.account-message:focus-visible, \.account-box \.form-error:focus-visible \{ outline: 2px solid var\(--focus\)/, '키보드로 왔을 때만 초점 테두리');
  assert.match(app, /message\.tabIndex = -1;/, '화면 읽기 프로그램용 초점 이동은 유지');
  assert.match(css, /\.account-box \.account-delete, \.account-box \.account-delete:hover:not\(:disabled\) \{ color: var\(--red\); \}/);
});

test('5B2: 창 본문만 내려가고 머리(제목·닫기)는 남으며, 안내 문장은 단어 가운데서 끊기지 않는다', () => {
  assert.match(css, /#connection-dialog\[open\] \{ display: flex; flex-direction: column; \}/);
  assert.match(css, /#connection-dialog \.dialog-header \{ flex: none; \}/);
  assert.match(rule(css, '#connection-dialog .dialog-content'), /min-height: 0; overflow: auto;[^}]*word-break: keep-all/);
});

test('5B2: 사이드바 아래 창을 여는 줄 끝은 바깥 링크 표시(↗)가 아니다', () => {
  const footer = html.slice(html.indexOf('id="sidebar-engines"'), html.indexOf('id="theme-switcher"'));
  assert.doesNotMatch(footer, /↗/);
  // #sidebar-engines만 꺾쇠(<svg class="sidebar-arrow">)를 두고, 공용 도구(MCP·리모트·백업)는 3열 도크(.sidebar-utility-dock)로 줄였다.
  assert.equal(footer.match(/<svg class="sidebar-arrow"[^>]*>/g)?.length, 1);
  assert.match(footer, /class="sidebar-utility-dock"/);
  assert.match(css, /body\.inspector-collapsed \.layout \{[^}]*0;\s*\}/);
  assert.doesNotMatch(rule(css, '.mobile-only, .scrim'), /inspector-toggle/);
});

test('5B2: B 구역 선택자는 조용한 버튼에 쉬는 상태 테두리를 주지 않는다(기본 규칙은 D)', () => {
  const bRules = css.match(/\n[^\n{}]*(\.workspace-actions|\.header-more|\.account-box|\.connection-)[^\n{}]*quiet-button[^\n{}]*\{[^}]*\}/g) || [];
  for (const r of bRules) assert.doesNotMatch(r, /border(-color)?: (?!0)/, r.trim().slice(0, 80));
});

test('실행 중 표시줄의 경고 문장은 라이트 테마의 회색 바탕에서도 대비 4.5:1 이상이다', () => {
  assert.match(rule(css, '.run-strip'), /background: var\(--surface-2\)/);
  assert.match(rule(css, '.run-doing[data-tone] > .run-doing-age'), /color: var\(--amber\)/);
  const share = Number(css.match(/\n\.run-doing\[data-tone="danger"\] > \.run-doing-age[^{}]*\{ color: color-mix\(in srgb, var\(--red\) (\d+)%, var\(--ink\)\); \}/)?.[1]) / 100;
  const [amber, ink, red, strip] = ['amber', 'ink', 'red', 'surface-2'].map(name => hex(lightToken(name)));
  const danger = red.map((value, i) => value * share + ink[i] * (1 - share));
  for (const [name, color] of Object.entries({ amber, danger })) assert.ok(contrast(color, strip) >= 4.5, name + ': ' + contrast(color, strip).toFixed(2));
});
