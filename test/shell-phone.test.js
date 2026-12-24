// 휴대폰 너비(620px 이하)의 화면 껍데기: 누르는 크기, 아래쪽 목록, 한 줄로 두는 머리 줄을 CSS와 화면 틀만 읽어 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { createRemoteController } from '../public/remote-ui.js';
import { fakeDocument, runPart } from './fixtures/dom.js';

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

// 선택자 하나의 우선순위 [아이디, 클래스, 요소]입니다. 이 파일이 쓰는 :where, :is, :not만 다룹니다.
function weight(selector) {
  const own = selector.replace(/:where\([^()]*(?:\([^()]*\))?[^()]*\)/g, '').replace(/:(?:is|not)\(([^(),]*)[^()]*\)/g, ' $1');
  const count = pattern => (own.match(pattern) || []).length;
  return [count(/#[\w-]+/g), count(/\.[\w-]+|\[[^\]]+\]|:root|:(?!:)[a-z-]+/g) - count(/:root:root/g), count(/(?:^|[\s>+~])[a-z][\w-]*/g)];
}
const beats = (a, b) => { const at = a.findIndex((value, index) => value !== b[index]); return at < 0 || a[at] > b[at]; };

test('입력칸은 40px 이상이고 글자가 16px이라 초점이 가도 화면이 확대되지 않는다', () => {
  assert.match(css, /--touch-h: 44px;[^}]*--touch-h-sub: 40px;/);
  assert.match(rules.find(rule => rule.selector.startsWith('input:where(:not(') && rule.selector.endsWith('select, textarea')).body, /min-height: var\(--touch-h-sub\)/);
  const large = ':root :is(input, select, textarea)';
  assert.match(bodyOf(large), /font-size: 16px/);
  // 클래스나 아이디로 글자를 더 작게 정한 입력칸도 이 규칙이 이겨야 합니다. 파일을 고르는 단추에는 글자를 치지 않습니다.
  const fields = [...html.matchAll(/<(?:input|select|textarea)\b[^>]*>/g)].filter(match => !/type="(?:checkbox|radio|file|range|hidden)"/.test(match[0]))
    .flatMap(([tag]) => [/\sid="([^"]+)"/.exec(tag)?.[1], ...(/\sclass="([^"]+)"/.exec(tag)?.[1] || '').split(' ')].filter(Boolean));
  const names = new RegExp('(?:^|[\\s>(])(?:input|select|textarea)\\b[^\\s]*$|[#.](?:' + [...fields, 'member-model-select', 'member-effort-select', 'member-model-input'].join('|') + ')$');
  const small = [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].filter(rule => /font(?:-size)?: (?:[^;]*\s)?(?:var\(--(?:font-(?:xs|sm|md)|text-min)\)|1[0-5](?:\.\d+)?px)/.test(rule[2]))
    .flatMap(rule => rule[1].split(/,(?![^(]*\))/).map(item => item.trim())).filter(item => names.test(item) && !/^(?:input:where|select$|textarea$)|::file-selector-button$/.test(item));
  assert.ok(small.length > 3, '작게 정한 칸을 찾아야 확인이 됩니다');
  assert.deepEqual(small.filter(item => !beats(weight(large), weight(item)) && !bodyOf(item).includes('font-size: 16px')), []);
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

test('원격 기기에서 볼 때 기기 이름이 세션 이름의 자리를 빼앗지 않는다', async () => {
  const doc = fakeDocument();
  const $ = id => {
    if (!doc.getElementById(id)) doc.body.append(doc.element('section', { id }));
    return doc.getElementById(id);
  };
  const remote = createRemoteController({
    studioPage: true, $, node: doc.node, button: doc.button, openModal() {}, togglePanel() {}, statusText: (item, text) => { if (item) item.textContent = text; },
    api: async () => ({ isRemoteClient: true, enabled: true, device: { name: '거실에 있는 iPhone 15 Pro Max' } }),
  });
  await remote.refreshRemote();
  const pill = $('remote-client-pill');
  assert.equal(pill.hidden, false);
  assert.equal(pill.title, '원격 · 거실에 있는 iPhone 15 Pro Max');
  assert.equal(pill.querySelector('.remote-client-name').textContent, ' · 거실에 있는 iPhone 15 Pro Max');
  assert.match(bodyOf('.remote-client-name'), /display: none/, '휴대폰에서는 원격만 적는다');
  assert.match(css, /\.workspace-title \.remote-client-pill \{ flex: 0 100 auto;[^}]*text-overflow: ellipsis/, '넓은 화면에서도 기기 이름이 먼저 줄어든다');
});

test('좁은 창에서도 입력란과 보내기 단추가 창 밖으로 나가지 않는다', () => {
  // 크기를 정하지 않은 격자 칸은 안에 든 입력란의 기본 너비보다 좁아지지 않습니다. 0까지 줄 수 있어야 창 너비를 따릅니다.
  const columns = selector => [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].filter(rule => rule[1].trim() === selector)
    .map(rule => /grid-template-columns: ([^;]+);/.exec(rule[2])?.[1]).find(Boolean);
  assert.equal(columns('#mail-compose'), 'minmax(0, 1fr)');
  assert.equal(columns('.create-participant-row'), 'minmax(112px, auto) minmax(0, 1fr)');
});

// 세션을 공유받은 기기의 화면(remote.js)은 앱의 Markdown 모듈을 받지 않으므로 자주 나오는 모양만 직접 그린다.
const shared = name => readFileSync(new URL('../crates/quorum-native/src/' + name, import.meta.url), 'utf8');

test('공유받은 기기에서도 답변의 제목, 목록, 표, 코드는 기호가 아니라 그 뜻의 요소다', t => {
  const doc = fakeDocument(), source = shared('remote.js');
  globalThis.document = doc;
  t.after(() => { delete globalThis.document; });
  const cut = (from, to) => source.slice(source.indexOf(from), source.indexOf(to, source.indexOf(from)) + to.length);
  const prose = runPart('(() => {' + cut('const create=', '\n};') + cut('function inline(', '\n}') + cut('function prose(', '\n}\n') + 'return prose; })()', { document: doc });
  const shape = item => (typeof item === 'string' ? item : [item.tagName.toLowerCase(), ...item.childNodes.map(shape)]);
  const drawn = text => { const box = doc.createElement('article'); prose(box, text); return box.childNodes.map(shape); };
  assert.deepEqual(drawn('## 바꾼 것 ##\n첫 줄\n둘째 줄 `a**b**`\n\n마지막'), [['h2', '바꾼 것'], ['p', '첫 줄', '\n둘째 줄 ', ['code', 'a**b**']], ['p', '마지막']]);
  assert.deepEqual(drawn('- **할인 `x`** 적용\n- 배송비\n  이어진 줄\n3. 셋째'), [['ul', ['li', ['b', '할인 ', ['code', 'x']], ' 적용'], ['li', '배송비', '\n이어진 줄']], ['ol', ['li', '셋째']]]);
  const list = doc.createElement('article');
  prose(list, '3. 셋째');
  assert.equal(list.children[0].start, '3', '번호는 답변에 적힌 대로 시작한다');
  assert.deepEqual(drawn('````js\nif (a < b) **x**\n```\n- 목록 아님\n````\n끝'), [['pre', 'if (a < b) **x**\n', '```\n', '- 목록 아님\n'], ['p', '끝']]);
  assert.deepEqual(drawn('| 항목 | 값 |\r\n|:--|--:|\r\n| 합계 | `3` |'), [['table', ['tr', ['th', '항목'], ['th', '값']], ['tr', ['td', '합계'], ['td', ['code', '3']]]]]);
  for (const text of ['<img src=x onerror=alert(1)>', '[열기](javascript:alert(1))', '![](https://a.example/x.png)', '**', '``', '#제목 아님', '-- 아님', '2026. ', '** 별 **', '`닫지 않은 코드', '**닫지 않은 글자']) {
    assert.deepEqual(drawn(text), [['p', text]], '모르는 모양은 적힌 글자 그대로 둔다');
  }
});

test('공유받은 기기에서도 에이전트를 앱과 같은 이름으로 부르고, 낱말 가운데에서 줄을 바꾸지 않는다', () => {
  assert.match(shared('remote.js'), /const names=\{codex:'코덱',anti:'안티',claude:'클로',/);
  for (const [id, name] of [['codex', '코덱'], ['claude', '클로'], ['anti', '안티']]) assert.ok(shared('remote.html').includes(`<option value="${id}">${name}</option>`), name);
  assert.match(shared('remote.css'), /\nbody \{[^}]*word-break:keep-all;[^}]*overflow-wrap:anywhere/);
});
