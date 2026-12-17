// 화면 마감 4차 B(상단 바·상태 보드·사이드바): 순수 함수와 CSS·HTML·앱 구조를 DOM 없이 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { briefBlockedText } from '../public/layout-rules.js';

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

const notice = 'Codex 사용 한도에 도달했습니다. 잠시 뒤 다시 시도하세요.';

test('B: 접힌 보드의 막힌 것이 메시지 실패 안내와 같은 문장이면 짧은 요약만 남긴다', () => {
  const failures = [{ name: '코덱', notice }];
  assert.deepEqual(briefBlockedText('응답 실패 · 코덱: ' + notice, failures), { text: '코덱 응답 실패', short: true }, '서버가 남기는 형식');
  assert.deepEqual(briefBlockedText('코덱: ' + notice, failures), { text: '코덱 응답 실패', short: true }, '이름: 원인 형식');
  assert.deepEqual(briefBlockedText('요청 실패 · ' + notice, failures), { text: '코덱 응답 실패', short: true }, '참여자 없이 남긴 실패도 안내를 낸 참여자로 줄인다');
  assert.deepEqual(briefBlockedText(notice, failures), { text: '코덱 응답 실패', short: true }, '앞말 없이 같은 문장');
  assert.equal(briefBlockedText('응답 실패 · 코덱:   Codex 사용 한도에\n도달했습니다.  잠시 뒤 다시 시도하세요.', failures).short, true, '빈칸·줄바꿈 차이는 같은 문장으로 본다');
  assert.equal(briefBlockedText('응답 실패 · 코덱: 첫 줄입니다', [{ name: '코덱', notice: '첫 줄입니다\n둘째 줄은 보드에 없습니다' }]).short, true, '서버는 오류의 첫 줄만 보드에 남긴다');
  const long = '가'.repeat(260);
  assert.equal(briefBlockedText('응답 실패 · 코덱: ' + long.slice(0, 180) + '…', [{ name: '코덱', notice: long }]).short, true, '서버가 200자로 자른 문장도 같은 문장이다');
});

test('B: 다른 문장, 다른 참여자, 중단 안내는 그대로 둔다', () => {
  const failures = [{ name: '코덱', notice }];
  const same = line => ({ text: line, short: false });
  assert.deepEqual(briefBlockedText('응답 실패 · 클로: ' + notice, failures), same('응답 실패 · 클로: ' + notice), '참여자가 다르면 줄이지 않는다');
  assert.deepEqual(briefBlockedText('응답 실패 · 코덱: 로그인이 필요합니다.', failures), same('응답 실패 · 코덱: 로그인이 필요합니다.'));
  assert.deepEqual(briefBlockedText('중단됨 · 필요하면 같은 요청을 다시 보내세요.', failures), same('중단됨 · 필요하면 같은 요청을 다시 보내세요.'));
  assert.deepEqual(briefBlockedText('오류 문구 기준이 정해지지 않아 기다리는 중', failures), same('오류 문구 기준이 정해지지 않아 기다리는 중'));
  assert.deepEqual(briefBlockedText('응답 실패 · 코덱: ' + notice, []), same('응답 실패 · 코덱: ' + notice), '실패 안내가 없으면 그대로');
  assert.deepEqual(briefBlockedText('응답 실패 · 코덱: ' + notice, [{ name: '코덱', notice: '' }]), same('응답 실패 · 코덱: ' + notice));
  assert.deepEqual(briefBlockedText('', failures), same(''));
  assert.deepEqual(briefBlockedText(undefined, failures), same(''));
});

test('B: 접힌 줄만 요약하고 펼친 보드에는 원문을 둔다. 원문은 접힌 줄의 title로도 본다', () => {
  const render = app.slice(app.indexOf('function renderBrief()'), app.indexOf('function setBriefOpen('));
  assert.match(render, /briefBlockedText\(urgent\.text, briefFailures\(\)\)/);
  assert.match(render, /urgentNode\.title = blocked\?\.short \? urgent\.text : '';/);
  assert.match(render, /list\.append\(\.\.\.brief\[key\]\.map\(item => node\('li', '', item\)\)\);/, '펼친 보드는 원문 그대로');
  assert.match(app, /function briefFailures\(\)/);
});

test('B: 펼친 보드의 묶음 순서는 시킨 일 → 막힌 것 → 다음 할 일 → 끝난 것이다', () => {
  assert.match(app, /const briefGroups = \[\['blocked', '막힌 것'\], \['next', '다음 할 일'\], \['done', '끝난 것'\]\];/);
  const render = app.slice(app.indexOf('function renderBrief()'), app.indexOf('function setBriefOpen('));
  assert.ok(render.indexOf('goalGroup.concat(briefGroups') > 0, '시킨 일이 첫 묶음');
});

test('B: 620px 이하에서 에이전트 줄은 ⋯ 목록 맨 앞으로 옮기고, 넓은 화면에서는 상단 바로 되돌린다', () => {
  assert.match(app, /function placeTelemetry\(\) \{[\s\S]*?narrowScreen\.matches[\s\S]*?\$\('header-more'\)\.prepend\(bar\)[\s\S]*?document\.querySelector\('\.workspace-head'\)\.append\(bar\)/);
  assert.match(app, /narrowScreen\.addEventListener\('change', placeTelemetry\);/);
  const narrow = narrowCss();
  assert.match(narrow, /\.header-more \.telemetry-bar \{ display: grid;/, '목록 안에서는 세로로 둔다');
  assert.match(rule(narrow, '.header-more .telemetry-bar'), /padding: 0 12px 8px;/, '좌우 여백은 아래 항목(padding 0 12px)과 같아 글자 시작·오른쪽 끝이 한 세로줄');
  assert.match(narrow, /\.header-more \.room-models \{ display: grid;/);
  assert.match(narrow, /\.header-more \.room-model-id \{ position: static; width: auto; height: auto; clip-path: none; \}/, '목록 안에서는 모델 이름을 다시 보인다');
  assert.match(narrow, /\.header-more \.coordinator-chip select \{[^}]*min-height: var\(--touch-h-sub\);/, '진행자 선택은 40px 이상');
  assert.doesNotMatch(narrow, /margin-block: -8px/, '상단 바에서 쓰던 음수 여백은 없앤다');
  assert.match(narrow, /\.workspace-head \{ row-gap: 0; \}/, '빈 에이전트 줄이 높이를 차지하지 않는다');
  assert.match(html, /aria-label="더 보기: 에이전트 · 진행자 · 사용량 · 알림 · 통합 검색 · 설정"/);
});

test('B: 진행자 선택은 공통 꺾쇠 클래스(.select-chevron)를 select를 마지막 자식으로 둔 감싸는 요소에 붙인다', () => {
  const chip = html.slice(html.indexOf('<label class="coordinator-chip'), html.indexOf('</label>', html.indexOf('<label class="coordinator-chip')));
  assert.match(chip, /^<label class="coordinator-chip select-chevron" id="room-coordinator-wrap" hidden>/);
  assert.match(chip, /<select id="room-coordinator-select" aria-label="방 기본 진행자 선택">[\s\S]*<\/select>\s*$/, 'select가 마지막 자식');
  assert.doesNotMatch(rule(css, '.coordinator-chip select'), /background:|padding:/, '공통 꺾쇠의 오른쪽 여백·배경을 덮어쓰지 않는다');
});

test('B: 접힌 보드 아래 16px 흐림 띠는 대화 배경색에서 투명으로 흐리고 누르는 동작을 막지 않는다', () => {
  const fade = rule(css, '.room-brief::before');
  assert.match(fade, /top: calc\(100% \+ 1px\);/, '보드 아래 선 바로 밑에서 시작한다');
  assert.match(fade, /height: 16px;/);
  assert.match(fade, /background: linear-gradient\(to bottom, var\(--paper\) 3px, transparent\);/, '선 바로 밑 3px은 배경색 그대로');
  assert.match(fade, /pointer-events: none;/);
});

test('B: 펼친 보드는 넘칠 때만 아래 끝 24px 흐림 띠를 두고, 끝까지 내리면 띠를 지운다', () => {
  const body = rule(css, '.room-brief-body');
  assert.match(body, /display: block;/, '띠(::after)가 격자 칸 사이 간격을 받지 않는다');
  assert.match(body, /box-shadow: var\(--shadow-md\), var\(--shadow-lg\);/, '라이트 테마에서도 경계 바로 아래 그림자가 보인다');
  const fade = rule(css, '.room-brief-body::after');
  assert.match(fade, /position: sticky; bottom: -12px;/, '아래 안쪽 여백(12px)까지 내려 스크롤 영역 끝에 붙인다');
  assert.match(fade, /height: 24px;/);
  assert.match(fade, /background: linear-gradient\(to bottom, transparent, var\(--surface\)\);/, '보드 배경색으로 흐린다');
  assert.match(fade, /pointer-events: none;/);
  assert.match(fade, /opacity: 0;/);
  assert.match(css, /\.room-brief-body\.has-more::after \{ opacity: 1; \}/);
  assert.match(app, /body\.classList\.toggle\('has-more', body\.scrollHeight - body\.clientHeight - body\.scrollTop > 2\)/);
  assert.match(body, /max-height: calc\(40dvh - 42px\);/);
  assert.doesNotMatch(narrowCss(), /\.room-brief-body\s*\{[^}]*max-height\s*:/u,
    '좁은 화면의 보드도 넓은 화면과 같은 높이 상한을 사용한다');
});

test('B: 사이드바에서 선택된 방 제목은 굵기를 바꾸지 않아 선택 안 된 때보다 짧게 잘리지 않는다', () => {
  assert.doesNotMatch(rule(css, '.room-link[aria-current="page"]'), /font-weight/);
});
