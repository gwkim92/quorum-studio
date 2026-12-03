// 화면 마감 4차 A(메시지): 머리 줄의 도구 이름·모델 칩 숨김 판단(순수 함수)과 메시지 배치 규칙을 DOM 없이 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { headMeta } from '../public/feed-groups.js';

const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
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
const model = id => ({ id, basis: 'reported' });

test('A: 도구 이름·모델 칩은 그 에이전트가 처음 나올 때와 모델이 바뀔 때만 보인다', () => {
  const entries = [
    { author: 'user', text: '비교해 줘' },
    { author: 'codex', model: model('gpt-5.4') },
    { author: 'codex', model: model('gpt-5.4') },
    { author: 'claude', model: model('claude-opus-4-6') },
    { author: 'user', text: '나눠서 고쳐 줘' },
    { author: 'codex', model: model('gpt-5.5') },
    { author: 'claude', model: model('claude-opus-4-6') },
    { author: 'codex', model: model('gpt-5.5') },
    { author: 'anti' },
    { author: 'system', text: '알림' },
  ];
  assert.deepEqual(headMeta(entries), [false, true, false, true, false, true, false, false, true, false]);
});

test('A: 모델을 모르는 메시지는 비교에 쓰지 않고, 처음 알게 된 모델은 보인다', () => {
  const entries = [
    { author: 'codex' },
    { author: 'codex', error: true },
    { author: 'codex', model: model('gpt-5.4') },
    { author: 'codex' },
    { author: 'codex', model: model('gpt-5.4') },
  ];
  // 처음(모델 없음) → 보임, 모델 없는 실패 → 숨김, 처음 알게 된 gpt-5.4 → 보임, 모델 없음 → 숨김, 같은 gpt-5.4 → 숨김
  assert.deepEqual(headMeta(entries), [true, false, true, false, false]);
});

test('A: 모델 이름이 같으면 출처(응답 기록·선택 모델)가 달라도 바뀐 것으로 보지 않는다', () => {
  const entries = [
    { author: 'claude', model: { id: 'claude-opus-4-6', basis: 'selected' } },
    { author: 'claude', model: { id: 'claude-opus-4-6', basis: 'reported' } },
  ];
  assert.deepEqual(headMeta(entries), [true, false]);
});

test('A: 접힌 묶음에 든 메시지는 묶음 밖 메시지의 바로 앞으로 세지 않는다', () => {
  const entries = [
    { author: 'user' },
    { author: 'codex', model: model('gpt-5.4'), error: true },
    { author: 'system' },
    { author: 'codex', model: model('gpt-5.4') },
    { author: 'claude', model: model('claude-opus-4-6') },
    { author: 'claude', model: model('claude-opus-4-6') },
    { author: 'codex', model: model('gpt-5.4') },
  ];
  // 1·2(이전 시도)와 4(참여자 의견)가 묶음 안입니다.
  const grouped = new Map([[1, 'retry:a'], [2, 'retry:a'], [4, 'run-o']]);
  // 묶음 밖 코덱(3)은 묶음 안 코덱(1)을 앞 메시지로 세지 않아 보이고, 묶음 안 1도 처음이라 보인다.
  // 묶음 안 클로(4)는 처음이라 보이고, 묶음 밖 클로(5)도 묶음 밖에서는 처음이라 보인다.
  assert.deepEqual(headMeta(entries, { grouped }), [false, true, false, true, true, true, false]);
  // 묶음 안 메시지는 앞의 모든 메시지와 견준다: 묶음 밖에서 이미 본 같은 모델이면 숨긴다.
  const later = [
    { author: 'codex', model: model('gpt-5.4') },
    { author: 'codex', model: model('gpt-5.4'), opinion: true },
    { author: 'codex', model: model('gpt-5.5'), opinion: true },
  ];
  assert.deepEqual(headMeta(later, { grouped: new Set([1, 2]) }), [true, false, true]);
  assert.deepEqual(headMeta(later, { grouped: { 1: true, 2: true } }), [true, false, true]);
});

test('A: 잘못된 입력에도 멈추지 않는다', () => {
  assert.deepEqual(headMeta(undefined), []);
  assert.deepEqual(headMeta([null, { author: 'codex' }]), [false, true]);
});

test('A: 머리 줄은 이름·진행자 표시·시각만 늘 보이고, 숨긴 도구 이름·모델은 이름의 title과 읽기 글로 닿는다', () => {
  const node = app.slice(app.indexOf('function messageNode('), app.indexOf('function dayKey('));
  assert.match(node, /node\('span', 'message-role', '진행자'\)/, '진행자 표시는 이름 옆 짧은 표시');
  assert.match(node, /node\('span', 'message-product', person\.product\)/, '도구 이름 칸에 진행자를 붙이지 않는다');
  assert.ok(node.indexOf('head.append(time);') < node.indexOf("node('span', 'message-product'"), '시각은 이름·진행자 바로 뒤, 칩보다 앞이다');
  const feed = app.slice(app.indexOf('function renderFeed('), app.indexOf('function connectionLabel('));
  assert.match(feed, /const metaShown = headMeta\(entries, \{ grouped \}\);/);
  assert.match(feed, /product\.classList\.toggle\('sr-only', !showMeta\);/, '숨길 때도 화면 읽기 프로그램은 읽는다');
  assert.match(feed, /model\.classList\.toggle\('sr-only', !showMeta\);/);
  assert.match(feed, /author\.title = \[people\[entry\.author\]\?\.product, entry\.model\?\.id \? modelText\(entry\.model\) : ''\]\.filter\(Boolean\)\.join\(' · '\);/);
  assert.match(narrowCss(), /\.message-head:has\(> \.message-product:not\(\.sr-only\)\)::after \{ content: ""; order: 1; flex-basis: 100%;/, '좁은 화면에서 칩이 보일 때만 둘째 줄로 내린다');
});

test('A: 작업 라벨은 모든 폭에서 머리 줄 아래 왼쪽 한 자리다', () => {
  const node = app.slice(app.indexOf('function messageNode('), app.indexOf('function dayKey('));
  assert.match(node, /const label = node\('p', 'message-task-label', task\.title\);/);
  assert.match(node, /head\.after\(label\);/);
  assert.doesNotMatch(node, /node\('span', 'message-route', task\.title\)/, '머리 줄 안에 두지 않는다');
  assert.match(rule(css, '.message-task-label'), /white-space: nowrap;/);
  assert.doesNotMatch(narrowCss(), /\.message-task-label \{[^}]*order/, '좁은 화면에서도 자리를 옮기지 않는다');
});

test('A: 상태 한 줄(중단됨·도구 실행 타임라인)은 테두리 없이 배경만 두고 폭을 내용에 맞춘다', () => {
  const failure = rule(css, '.message-failure');
  assert.match(failure, /width: fit-content;/);
  assert.match(failure, /border: 0;/);
  const trace = rule(css, '.message-trace');
  assert.match(trace, /width: fit-content;/);
  assert.match(trace, /border: 0;/);
  assert.match(rule(css, '.message-trace[open]'), /width: auto;/, '펼친 타임라인은 예외');
  assert.doesNotMatch(css, /\.message-retries-list \.message-failure \{[^}]*border-color/, '이전 시도 안의 상자도 테두리를 다시 두지 않는다');
});

test('A: 사용자 말풍선은 본문만 감싸고 시각은 말풍선 밖에 둔다', () => {
  assert.doesNotMatch(rule(css, '.message.user .message-content'), /background/, '머리 줄(시각)을 품은 칸은 말풍선이 아니다');
  const bubble = rule(css, '.message.user .message-body');
  assert.match(bubble, /background: var\(--user-bg\);/);
  assert.match(bubble, /border-radius: 18px 18px 4px 18px;/);
  assert.match(rule(css, '.message.user .message-head'), /grid-column: 1;/, '시각은 말풍선 왼쪽 칸');
});

test('A: 620px 이하에서 아바타는 이름 줄 안 20px이고 본문은 들여쓰지 않는다', () => {
  const narrow = narrowCss();
  assert.match(narrow, /\.message:not\(\.user\) \{ display: block;/);
  assert.match(narrow, /\.message:not\(\.user\) > \.avatar \{ position: absolute;[^}]*width: 20px; height: 20px;/);
  assert.match(narrow, /\.message:not\(\.user\) \.message-author \{ margin-inline-start: 28px; \}/, '아바타 자리는 이름 앞에만 두고, 둘째 줄(도구 이름·모델)은 본문 왼쪽 끝에서 시작한다');
  assert.doesNotMatch(css, /\n *\.message:not\(\.user\)::after \{/, '세로선은 메시지마다 긋지 않는다(5차 A)');
  assert.match(narrow, /\.message-opinions-summary \{ margin-inline-start: 0;/);
  assert.match(narrow, /\.message-retries-summary \{ margin-inline-start: 0;/);
});
