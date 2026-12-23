// 휴대폰 너비(620px 이하)의 화면 껍데기: 누르는 크기, 아래쪽 목록, 한 줄로 두는 머리 줄을 CSS와 화면 틀만 읽어 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const read = path => readFileSync(new URL('../public/' + path, import.meta.url), 'utf8');
const css = read('styles.css').replace(/\/\*[\s\S]*?\*\//g, '');
const html = read('index.html');

// 조건에 '(max-width: 620px)'이 있는 @media 묶음의 규칙만 순서대로 모은다.
function phoneRules() {
  const rules = [];
  for (const match of css.matchAll(/@media ([^{]*\(max-width: 620px\)[^{]*)\{/g)) {
    let depth = 1, end = match.index + match[0].length;
    const start = end;
    while (depth) { depth += { '{': 1, '}': -1 }[css[end]] || 0; end += 1; }
    rules.push(...[...css.slice(start, end - 1).matchAll(/([^{}]+)\{([^{}]*)\}/g)].map(rule => ({ selector: rule[1].trim().replace(/\s+/g, ' '), body: rule[2], at: start + rule.index })));
  }
  return rules;
}
const rules = phoneRules();
const bodyOf = part => rules.filter(rule => rule.selector.split(/,(?![^(]*\))/).some(item => item.trim() === part) || rule.selector === part).map(rule => rule.body).join(' ');

test('입력칸은 40px 이상이고 글자가 16px이라 초점이 가도 화면이 확대되지 않는다', () => {
  const field = rules.find(rule => rule.selector.startsWith('input:where(:not(') && rule.selector.endsWith('select, textarea'));
  assert.ok(field);
  assert.match(field.body, /min-height: var\(--touch-h-sub\)/);
  assert.match(field.body, /font-size: 16px/);
  assert.match(css, /--touch-h: 44px;[^}]*--touch-h-sub: 40px;/);
  const later = [...css.slice(field.at).matchAll(/([^{}]+)\{([^{}]*)\}/g)].filter(rule => /(^|[\s,(])(input|select|textarea)\b/.test(rule[1]) && /font-size: var\(--font-(xs|sm|md)\)/.test(rule[2]));
  assert.deepEqual(later.map(rule => rule[1].trim()), [], '뒤에서 다시 작게 정하지 않는다');
});

test('단추에서 여는 목록은 모두 화면 아래 같은 자리에 뜬다', () => {
  const sheet = /inset: auto 10px calc\(10px \+ env\(safe-area-inset-bottom, 0px\)\);/;
  assert.match(bodyOf('.anchored:popover-open'), sheet);
  assert.match(rules.find(rule => rule.selector === '.permission-menu:popover-open, .gh-account-menu:popover-open').body, sheet);
  for (const id of ['git-quickbar-popover', 'team-popover', 'agent-role-popover', 'header-more', 'project-access']) {
    assert.match(html, new RegExp('id="' + id + '"[^>]*class="[^"]*\\banchored\\b'), id);
  }
});

test('메시지 머리 줄은 도구 이름과 모델 때문에 두 줄이 되지 않는다', () => {
  assert.match(bodyOf('.message-head > :is(.message-product, .message-model)'), /position: absolute; width: 1px;/);
});

test('터미널은 제목·자주 쓰는 명령·닫기를 한 줄에 두고 명령 묶음만 옆으로 민다', () => {
  const all = [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)];
  const base = selector => all.filter(rule => rule[1].trim() === selector).map(rule => rule[2]).join(' ');
  assert.match(base('.terminal-header'), /display: flex/);
  assert.doesNotMatch(base('.terminal-header'), /flex-wrap: wrap/);
  assert.match(base('.terminal-presets'), /overflow-x: auto/);
  assert.match(base('.terminal-title'), /white-space: nowrap/);
  assert.match(bodyOf('.terminal-header'), /min-height: var\(--touch-h\)/);
});

test('자판이 없는 화면에는 단축키를 적지 않는다', () => {
  const touch = rules.filter(rule => /display: none/.test(rule.body)).map(rule => rule.selector).join(', ');
  for (const hint of ['.palette-keys', '.palette-footer', '.terminal-title kbd']) assert.ok(touch.includes(hint), hint);
});
