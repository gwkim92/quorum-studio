// 손가락으로 누르는 크기, 낮은 창, 화면 키보드, 넓은 표와 긴 코드의 규칙입니다. 크기와 자리는 CSS로, 판단은 스크립트로 확인합니다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { runInNewContext } from 'node:vm';
import MarkdownIt from 'markdown-it';
import { lowHeight } from '../public/layout-rules.js';
import { keyboardCovers, roomsDrawer, watchKeyboard } from '../public/sidebar-ui.js';
import { installDom, MiniElement, node } from './fixtures/mini-dom.js';

const read = file => readFileSync(new URL('../public/' + file, import.meta.url), 'utf8');
const css = read('styles.css').replace('@layer ui-sdk;', '').replace(/\/\*[\s\S]*?\*\//g, '');
const app = read('app.js'), html = read('index.html'), markdown = read('markdown.js');
// 조건이 똑같은 @media 묶음의 규칙을 순서대로 모읍니다. 조건이 없으면 묶음 밖의 규칙입니다.
const media = new Map([['', '']]);
let at = 0;
for (const match of css.matchAll(/@media ([^{]+)\{/g)) {
  let depth = 1, end = match.index + match[0].length;
  const start = end;
  while (depth) { depth += { '{': 1, '}': -1 }[css[end]] || 0; end += 1; }
  media.set('', media.get('') + css.slice(at, match.index));
  media.set(match[1].trim(), (media.get(match[1].trim()) || '') + css.slice(start, end - 1));
  at = end;
}
media.set('', media.get('') + css.slice(at));
const rulesOf = when => [...(media.get(when) || '').matchAll(/([^{}]+)\{([^{}]*)\}/g)].map(([, selector, body]) => [selector.trim().replace(/\s+/g, ' '), body.trim()]);
const style = (when, selector) => rulesOf(when).filter(([name]) => name === selector).map(([, body]) => body).join(' ');
const part = (source, from, to) => {
  const start = source.indexOf(from), end = source.indexOf(to, start);
  assert.ok(start >= 0 && end > start, from);
  return source.slice(start, end);
};
const touch = '(pointer: coarse), (max-width: 620px)', low = `(max-height: ${lowHeight}px)`, keyboard = `(min-height: ${lowHeight + 1}px)`;

test('누르는 것의 크기는 창의 폭이 아니라 누르는 도구를 따르고, 쓰는 크기 이름은 모두 정해져 있다', () => {
  const root = style('', ':root');
  for (const [name, value] of [['--hit-h', '28px'], ['--hit-gap', '4px'], ['--field-h', '32px'], ['--row-h', '32px'], ['--brief-h', '40px']]) assert.ok(root.includes(`${name}: ${value};`), '마우스로는 그대로: ' + name);
  const large = style(touch, ':root');
  for (const name of ['--hit-h', '--field-h', '--row-h', '--brief-h']) assert.ok(large.includes(`${name}: var(--touch-h);`), name);
  assert.match(large, /--hit-gap: 8px;/);
  const known = new Set([...css.matchAll(/(--[\w-]+)\s*:/g)].map(match => match[1]));
  assert.deepEqual([...new Set([...css.matchAll(/var\((--(?:hit|touch|field|row|brief|control|head)-[\w-]+)\)/g)].map(match => match[1]))].filter(name => !known.has(name)), []);
  assert.match(app, /const largeTargets = matchMedia\('\(pointer: coarse\), \(max-width: 620px\)'\);/, '스크립트도 같은 조건을 쓴다');
});

test('손가락과 좁은 창에서는 규칙 하나가 모든 버튼·칸·펼치는 줄을 44px로 올리고, 부품마다 따로 적지 않는다', () => {
  const [[selector, body], ...rest] = rulesOf(touch).filter(([name]) => name.startsWith(':root :is(button,'));
  assert.deepEqual([body, rest.length], ['min-height: var(--hit-h);', 0]);
  for (const name of ['button', 'select', 'summary', 'input:not(', '.checkbox-field', '.computer-option', '.palette-row', '.pick-row', '.connection-link', 'dialog li a']) assert.ok(selector.includes(name), name);
  // 빠진 것은 줄을 키우지 않고 누르는 자리만 넓힙니다. 계획 단추는 24px 줄의 위로 14px, 아래로 8px입니다.
  assert.equal(selector.split(':not(').at(-1), '.diff-comment-trigger, .workflow-rail, .status-line, .filter-chip, .opening *)');
  assert.match(style(touch, '.workflow-rail::after'), /inset: -14px calc\(-1 \* var\(--space-2\)\) -8px;/);
  assert.ok(24 + 14 + 8 >= 44);
  assert.match(style(touch, '.filter-chip'), /position: relative; min-height: 28px;/);
  assert.match(style(touch, '.filter-chip::after'), /content: ""; position: absolute; inset: -8px 0;/);
  assert.equal(28 + 8 + 8, 44);
  const wide = rulesOf(touch).find(([, value]) => value === 'min-width: var(--hit-h);')[0];
  for (const name of ['.icon-button', '.project-action-btn', '.studio-tab', '.settings-nav-item', '.question-edit', '.code-crumb', '.member-more-summary']) assert.ok(wide.includes(name), name);
  // 옛 규칙이 남아 있으면 부품마다 다시 갈라집니다.
  assert.doesNotMatch(css, /height: var\(--touch-h-sub\)|--control-h/);
});

test('메시지의 ⋯는 마우스를 올릴 수 없는 화면에서 늘 보이고, 태블릿에서 연 목록은 그 버튼에 붙는다', () => {
  const when = '(max-width: 620px), (hover: none)';
  assert.match(style(when, '.message-menu-trigger'), /display: inline-grid;/);
  assert.doesNotMatch(media.get(when), /opacity: 0/);
  // 머리 줄이 두 줄이 되면 ⋯만 혼자 다음 줄로 내려가 빈 줄이 생겼습니다.
  assert.match(style('(min-width: 621px) and (hover: none)', '.message:not(.user) .message-menu-trigger'), /position: absolute; top: -11px; right: 0;/);
  assert.equal(style('(max-width: 620px) and (hover: hover)', '.message.user:not(:hover, :focus-within) .message-menu-trigger'), 'opacity: 0;');
  assert.match(style('', '.message-actions:popover-open'), /position-area: bottom span-left; position-try-fallbacks: flip-block;/);
  assert.match(css.slice(0, css.indexOf('.message-actions:popover-open {')), /\.message-actions-title, \.message-menu-trigger \{ display: none; \}/);
});

test('낮은 창과 휴대폰에서 세션 목록은 서랍이고, 스크립트와 화면 규칙이 같은 조건을 쓴다', () => {
  assert.equal(lowHeight, 480);
  assert.equal(roomsDrawer, '(max-width: 999px) and (max-height: 480px), (max-width: 620px)');
  assert.match(style(roomsDrawer, '.sidebar'), /display: none;/);
  assert.match(style(roomsDrawer, '.layout'), /--sidebar-column: 0px;/);
  assert.match(style(roomsDrawer, '.show-rooms .sidebar'), /display: flex;/);
  assert.match(style(roomsDrawer, '.icon-button.sidebar-open-btn'), /display: inline-flex;/);
  for (const when of media.keys()) assert.ok(!/max-height: (?:4[4-9]\d|50\d)px/.test(when) || when.includes(`max-height: ${lowHeight}px`), when);
  assert.match(app, /const listDrawer = matchMedia\(roomsDrawer\);\n\$\('toggle-rooms'\)\.onclick = \(\) => \(listDrawer\.matches \? togglePanel\('rooms'\) : setSidebarOpen\(true\)\);/);
});

test('낮은 창은 머리 줄 44px, 한 줄 표시줄, 한 줄 입력창만 남기고 요청 띠를 접는다', () => {
  assert.match(style(low, ':root'), /--head-h: 44px;/);
  assert.equal(style(low, '.room-brief'), 'display: none;');
  assert.match(style(low, '.run-strip'), /min-height: 28px;/);
  assert.equal(style(low, '.run-strip-line + .run-strip-line'), 'display: none;');
  const composer = style(low, '.composer');
  assert.match(composer, /grid-template-columns: auto minmax\(0, 1fr\) auto;/, '+ · 입력란 · 중단과 보내기가 한 줄');
  assert.equal(style(low, '.composer-toolbar'), 'display: contents;');
  for (const [selector, column] of [['.composer-toolbar > .composer-left-tools', 1], ['.composer > textarea', 2], ['.composer-toolbar > .send-controls', 3]]) assert.ok(style(low, selector).includes(`grid-column: ${column};`), selector);
  assert.match(style(low, '.composer > textarea'), /min-height: var\(--touch-h\);/);
  // 눕힌 휴대폰에 키보드까지 올라온 창입니다. 마우스로 줄인 창에서는 요청을 가리지 않습니다.
  assert.equal(style('(max-height: 240px) and (pointer: coarse)', '.room-mcp-permissions'), 'display: none;');
});

// 같은 선택자가 여러 번 나오면 마지막 것이 이깁니다.
const last = selector => css.slice(css.lastIndexOf('\n  ' + selector + ' {')).match(/\{([^}]*)\}/)[1];

test('키보드가 올라온 휴대폰에서는 모든 창의 제목과 버튼이 내용과 함께 굴러 쓰는 칸이 보인다', () => {
  const when = '(max-height: 240px), (max-width: 620px) and (max-height: 480px)', box = 'dialog[open]:has(> .dialog-header)', foot = '.dialog-content > .dialog-actions:last-child';
  assert.match(style(when, box), /display: block; overflow-y: auto;/);
  assert.equal(style(when, foot), 'position: static;');
  assert.deepEqual([last(box).trim(), last(foot).trim()], [style(when, box), style(when, foot)], '앞의 규칙이 이기지 않는다');
  // 창이 130px이면 dialog 안쪽은 92px입니다. 위아래로 비운 자리 사이에 16px 글자의 한 줄과 칸의 위 여백(34px)이 들어갑니다.
  const [above, share, below] = style(when, box).match(/scroll-padding-block: (\d+)px min\((\d+)%, (\d+)px\);/).slice(1).map(Number);
  assert.ok(92 - above - Math.min(92 * share / 100, below) >= 34);
  assert.ok(below >= 84 - 10 - 24, '첫 줄을 쓸 때 84px인 요청 칸이 다 보인다');
  // 검색과 변경 보기에는 제목 줄이 없습니다. 검색은 쓰는 칸이 맨 위에 있습니다.
  assert.deepEqual([...html.matchAll(/<dialog id="([\w-]+)"[^>]*>\s*(?=<)(?!<(?:div|header) class="dialog-header")/g)].map(([, id]) => id), ['run-dialog', 'run-search-dialog']);
});

test('키보드가 올라온 휴대폰에서는 내용 위에서 민 손가락과 휠도 창을 굴려 버튼까지 닿는다', () => {
  const when = '(max-height: 240px), (max-width: 620px) and (max-height: 480px)', inner = 'dialog[open]:has(> .dialog-header) :is(.dialog-content, .settings-pane)';
  assert.equal(style(when, inner), 'overscroll-behavior: auto;');
  assert.equal(last(inner).trim(), 'overscroll-behavior: auto;', '뒤의 규칙이 되돌리지 않는다');
  // 창 안에서 굴리는 곳이 새로 contain을 쓰면 위 규칙에도 넣어야 합니다. 나머지 셋은 창(dialog) 밖에 있거나 제목 줄이 없는 창에 있습니다.
  const kept = rulesOf('').filter(([, body]) => /overscroll-behavior: contain/.test(body)).map(([selector]) => selector);
  assert.deepEqual(kept.sort(), ['.changes-body', '.dialog-content', '.pick-form > .dialog-content', '.project-mcp-scroll', '.room-brief-body', '.settings-pane']);
});

test('창이 줄어 굴린 자리가 맨 위로 돌아가도 쓰던 칸은 보이는 곳에 있고, 마우스로 줄인 창은 옮기지 않는다', () => {
  const calls = [], watched = [];
  let resize;
  const field = { matches: selector => selector === 'dialog :is(input, textarea)', scrollIntoView: options => calls.push(options.block) };
  const context = { touchScreen: { matches: true }, document: { activeElement: field }, ResizeObserver: class { constructor(callback) { resize = callback; } observe(target) { watched.push(target); } } };
  runInNewContext(part(app, 'const keepField =', '\n// 창을 닫으면'), context);
  const dialog = { open: false, getAttribute: () => null, showModal() {}, querySelector: () => true, addEventListener() {} };
  context.openModal(dialog);
  assert.deepEqual(watched, [dialog]);
  resize();
  assert.deepEqual(calls, ['nearest']);
  context.touchScreen.matches = false;
  resize();
  context.touchScreen.matches = true;
  context.document.activeElement = { matches: () => false, scrollIntoView: () => calls.push('다른 곳') };
  resize();
  context.document.activeElement = null;
  resize();
  assert.deepEqual(calls, ['nearest']);
});

test('낮은 창의 @와 / 목록은 창의 위 끝과 입력창 사이에 들어가고, 넘치는 줄은 안에서 굴린다', () => {
  const list = style(low, '.mention-popover');
  assert.match(list, /position: fixed; position-anchor: --composer; position-area: top center;/);
  assert.match(list, /max-height: min\(220px, 100% - 9px\);/, '위로 4px, 입력창과 5px을 남긴다');
  assert.match(list, /inset: auto 11px 5px;/);
  assert.match(media.get(low), /@supports \(position-area: top\) \{\s*\.mention-popover/, '자리를 잴 수 없는 브라우저에서는 그대로 둔다');
  assert.match(style('', '.mention-popover'), /max-height: 220px;\s+overflow: auto;/);
  assert.match(style('', '.composer'), /anchor-name: --composer;/);
});

test('400%로 확대한 창에서는 승인 요청의 버튼이 명령 뒤에서 함께 구르고, 거절은 한 줄이다', () => {
  const actions = '.mcp-permission > .mcp-permission-actions';
  assert.equal(style('(max-width: 620px) and (max-height: 300px)', actions), 'position: static; display: grid;');
  assert.equal(last(actions).trim(), 'position: static; display: grid;', '앞의 규칙이 이기지 않는다');
  assert.match(style('', actions), /position: sticky; bottom: 0;/, '다른 창에서는 버튼이 늘 보인다');
  assert.match(style('(max-width: 620px)', '.mcp-permission-actions'), /grid-template-columns: repeat\(2, minmax\(0, 1fr\)\);/);
  assert.match(app, /card\.append\(info, actions\);/);
});

test('키보드가 가린 휴대폰의 입력창은 낮은 창의 입력창과 같은 규칙이다', () => {
  const row = (when, lead) => rulesOf(when).filter(([name]) => name.startsWith(lead + '.composer') && !name.endsWith('.composer-area') && !name.includes('.composer-tools, .permission-menu')).map(([name, body]) => [name.slice(lead.length), body]);
  const one = row(low, '').filter(([name]) => !name.startsWith('.composer-area'));
  assert.ok(one.length >= 12);
  assert.deepEqual(row(keyboard, '.keyboard-open '), one);
});

test('키보드는 보이는 높이가 120px 넘게 줄었을 때이고, 화면을 확대한 것과 구분한다', t => {
  assert.equal(keyboardCovers(844, { height: 508, scale: 1 }), true);
  assert.equal(keyboardCovers(844, { height: 760, scale: 1 }), false, '주소 표시줄이 나온 것이다');
  assert.equal(keyboardCovers(844, { height: 422, scale: 2 }), false, '두 배로 확대한 것이다');
  const doc = installDom(t);
  doc.documentElement = { clientHeight: 844 };
  let look;
  const view = { height: 844, scale: 1, addEventListener: (type, listener) => { assert.equal(type, 'resize'); look = listener; } };
  watchKeyboard(view);
  assert.equal(doc.body.classList.contains('keyboard-open'), false);
  view.height = 508;
  look();
  assert.equal(doc.body.classList.contains('keyboard-open'), true);
  view.height = 844;
  look();
  assert.equal(doc.body.classList.contains('keyboard-open'), false);
  watchKeyboard(null);
  assert.match(html, /<meta name="viewport" content="width=device-width, initial-scale=1, interactive-widget=resizes-content">/);
  assert.match(app, /\nwatchKeyboard\(\);\n/);
});

test('키보드로 대화가 짧아져도 끝을 보고 있었으면 마지막 줄이 남고, 마우스로 창을 줄이면 그 자리에 둔다', () => {
  let resize;
  const scroll = { scrollHeight: 2000, clientHeight: 600, scrollTop: 1400 };
  const context = { touchScreen: { matches: true }, $: () => scroll, ResizeObserver: class { constructor(callback) { resize = height => { scroll.clientHeight = height; callback([{ target: scroll }]); }; } observe() {} } };
  runInNewContext(part(app, 'let chatHeight = 0;', 'function updateJumpLatest()'), context);
  resize(600);
  assert.equal(scroll.scrollTop, 1400);
  resize(300);
  assert.equal(scroll.scrollTop, 2000, '브라우저가 끝에서 멈춘다');
  scroll.scrollTop = 900;
  resize(200);
  assert.equal(scroll.scrollTop, 900, '위를 읽는 중이면 옮기지 않는다');
  resize(600);
  scroll.scrollTop = 1400;
  context.touchScreen.matches = false;
  resize(300);
  assert.equal(scroll.scrollTop, 1400);
});

test('권한 단추가 없는 한 줄 입력창에서는 + 단추가 지금 권한을 알리고, 그 목록의 줄이 권한 목록을 연다', async t => {
  const doc = installDom(t);
  const make = (id, tag = 'button') => { const item = node(tag); item.id = id; doc.body.append(item); return item; };
  const [from, label, plus, row, state, menu] = ['composer-full-access', 'composer-full-access-label', 'composer-tools-trigger', 'permission-row', 'permission-row-state', 'permission-menu'].map(id => make(id));
  const calls = [];
  menu.showPopover = options => calls.push(['open', options.source.id, doc.activeElement.id]);
  const $ = id => doc.getElementById(id);
  const context = { $, permissionMenu: { sync() {} }, closeComposerTools: () => calls.push(['close']) };
  runInNewContext(part(app, 'function renderFullAccessToggle()', 'function syncTerminalToggle()'), context);
  label.textContent = '전체 권한';
  from.className = 'full-access-toggle is-on';
  from.setAttribute('aria-label', '에이전트 권한: 전체 권한');
  context.renderFullAccessToggle();
  assert.deepEqual([row.hidden, state.textContent, plus.classList.contains('is-on'), plus.classList.contains('needs-check'), plus.getAttribute('aria-description')], [false, '전체 권한', true, false, '에이전트 권한: 전체 권한']);
  from.hidden = true;
  context.renderFullAccessToggle();
  assert.deepEqual([row.hidden, plus.classList.contains('is-on'), plus.getAttribute('aria-description')], [true, false, ''], '권한을 고를 수 없는 세션에서는 알리지 않는다');
  row.onclick();
  assert.deepEqual(calls, [['close'], ['open', 'composer-tools-trigger', 'composer-tools-trigger']], '닫으면 초점이 + 단추로 돌아온다');
  assert.match(html, /<div id="composer-tools"[\s\S]*<button type="button" id="permission-row"[^>]*aria-controls="permission-menu" hidden>에이전트 권한 <span id="permission-row-state"/);
  assert.match(style('', '.composer-target-line, .composer-tools:popover-open :is(.computer-option.target-option, .mention-chip.permission-row)'), /display: none;/, '권한 단추가 보이는 창에서는 두 번 두지 않는다');
  assert.equal(style(low, '.composer-tools:popover-open .mention-chip.permission-row:not([hidden])'), 'display: flex;');
  assert.match(style(low, '.composer-tools-trigger:is(.is-on, .needs-check)::after'), /background: var\(--amber\);/, '색만이 아니라 점으로도 알린다');
});

test('브라우저의 위쪽 띠는 기기의 테마를 따르고, 테마를 고르면 그 테마의 바탕색을 쓴다', () => {
  const tags = [...html.matchAll(/<meta name="theme-color" media="\(prefers-color-scheme: (light|dark)\)" content="(#[0-9a-f]{6})">/g)].map(([, media, content]) => ({ media, content }));
  assert.deepEqual(tags.map(tag => [tag.media, tag.content]), [['light', '#ffffff'], ['dark', '#111113']]);
  assert.equal(html.match(/name="theme-color"/g).length, 2);
  const context = { document: { documentElement: { dataset: {} }, querySelectorAll: selector => (selector.startsWith('meta') ? tags : []) } };
  runInNewContext(part(app, 'function applyTheme(', '\napplyTheme();'), context);
  const shown = mode => { context.applyTheme(mode); return tags.map(tag => tag.content); };
  assert.deepEqual(shown('dark'), ['#111113', '#111113']);
  assert.deepEqual(shown('light'), ['#ffffff', '#ffffff']);
  assert.deepEqual(shown('system'), ['#ffffff', '#111113']);
});

test('끌어다 놓기는 손가락으로 쓰는 화면에서 안내하지 않는다', () => {
  assert.match(html, /<span class="field-hint"><span class="pointer-only">붙여넣기 또는 드래그 · <\/span>이미지당 6MB<\/span>/);
  assert.equal(style('(pointer: coarse)', '.pointer-only'), 'display: none;');
});

// markdown.js는 브라우저의 것을 써서 필요한 부분만 가짜 화면에서 돌립니다.
function wideParts(t, saved = {}) {
  const doc = installDom(t), looks = [];
  const context = {
    document: doc, WeakMap, parseFloat, String, Event,
    ResizeObserver: class { constructor(callback) { this.callback = callback; } observe(target) { looks.push(() => this.callback([{ target }])); } },
    localStorage: { getItem: key => saved[key] ?? null, setItem: (key, value) => { saved[key] = value; } },
    getComputedStyle: () => ({ lineHeight: '20px', paddingTop: '10px', paddingBottom: '10px' }),
  };
  runInNewContext(part(markdown, 'const wideAreas =', 'export function renderMarkdown(').replace('export function', 'function') + '\nObject.assign(globalThis, { watchWide, wrapToggle, showWrap, wrapsCode });', context);
  return { doc, context, saved, look: () => looks.forEach(run => run()) };
}

test('넘치는 표만 초점과 이름을 받고, 오른쪽에 더 있는 동안 끝을 흐린다', async t => {
  const { context, look } = wideParts(t);
  const told = [];
  const frame = Object.assign(new MiniElement('div'), { scrollWidth: 834, clientWidth: 360, scrollLeft: 0, dispatchEvent: event => told.push([event.type, event.bubbles, frame.hasAttribute('tabindex')]) });
  context.watchWide(frame, { name: '표, 옆으로 스크롤' });
  assert.equal(frame.hasAttribute('tabindex'), false, '크기가 정해지기 전에는 재지 않는다');
  look();
  assert.deepEqual([frame.getAttribute('role'), frame.getAttribute('tabindex'), frame.getAttribute('aria-label'), frame.classList.contains('has-more-right')], ['region', '0', '표, 옆으로 스크롤', true]);
  frame.scrollLeft = 474;
  await frame.dispatch('scroll');
  assert.equal(frame.classList.contains('has-more-right'), false, '끝까지 밀었다');
  Object.assign(frame, { clientWidth: 834, scrollLeft: 0 });
  look();
  assert.deepEqual([frame.getAttribute('role'), frame.getAttribute('tabindex'), frame.getAttribute('aria-label')], [null, null, null], '다 보이는 표에는 멈추지 않는다');
  assert.deepEqual(told, [['reachchange', true, true], ['reachchange', true, false]], '메시지 목록이 Tab 차례를 다시 맞춘다');
  assert.match(markdown, /watchWide\(wrapper, \{ name: '표, 옆으로 스크롤' \}\);/);
  assert.match(app, /watchWide\(document\.querySelector\('\.settings-nav'\)\);/, '설정 탭도 같은 표시를 쓴다');
  assert.match(style(touch, ':is(.markdown-table, .code-block pre, .settings-nav).has-more-right'), /mask-image: linear-gradient\(to right, #000 calc\(100% - 32px\), transparent\);/);
});

test('손가락과 좁은 창의 표는 열이 96px 이상이고 코드가 갈라지지 않으며, 머리 칸은 제 열의 이름이다', () => {
  assert.match(style(touch, '.markdown-table :is(th, td)'), /min-width: 96px;/);
  assert.match(style(touch, '.markdown-table code'), /white-space: nowrap;/);
  assert.equal(style(touch, '.markdown-table code > wbr'), 'display: none;');
  assert.doesNotMatch(media.get(''), /\.markdown-table[^{]*\{[^}]*min-width: 96px/, '마우스로 보는 표는 그대로다');
  const context = { markdown: new MarkdownIt() };
  runInNewContext(part(markdown, "for (const rule of ['th_open', 'td_open'])", '\n}\n') + '\n}', context);
  const table = context.markdown.render('| 이름 | 요금 |\n| --- | ---: |\n| 가 | 1 |');
  assert.equal(table.match(/<th[^>]* scope="col"/g).length, 2);
  assert.doesNotMatch(table, /<td[^>]*scope/);
});

test('긴 코드 줄의 줄바꿈은 변경 보기와 같은 설정을 쓰고, 짧은 코드에는 단추를 두지 않는다', async t => {
  const { doc, context, saved, look } = wideParts(t);
  const block = scrollWidth => {
    const box = node('div', 'code-block'), code = node('code', '', 'a\nb\n');
    const pre = Object.assign(new MiniElement('pre'), { scrollWidth, clientWidth: 360, clientHeight: 60, scrollLeft: 0 });
    pre.append(code);
    box.append(context.wrapToggle(box, pre, code), pre);
    doc.body.append(box);
    context.showWrap(box, context.wrapsCode());
    return { box, pre, toggle: box.querySelector('.code-wrap') };
  };
  const long = block(822), short = block(200);
  look();
  assert.deepEqual([long.toggle.hidden, short.toggle.hidden], [false, true]);
  assert.deepEqual([long.toggle.textContent, long.toggle.getAttribute('aria-pressed'), long.box.classList.contains('is-wrapped')], ['줄바꿈 끔', 'false', false]);
  await long.toggle.click();
  assert.deepEqual([long.toggle.textContent, long.toggle.getAttribute('aria-pressed'), long.box.classList.contains('is-wrapped')], ['줄바꿈 켬', 'true', true]);
  assert.equal(short.box.classList.contains('is-wrapped'), true, '설정은 모든 코드에 하나다');
  assert.deepEqual(saved, { 'quorum:diff-wrap': '1' });
  assert.match(read('changes-ui.js'), /quorum:diff-wrap/);
  // 줄을 바꾸면 넘치지 않지만, 바뀐 줄이 있는 코드에는 되돌릴 단추가 남아야 합니다.
  Object.assign(long.pre, { scrollWidth: 360, clientHeight: 100 });
  look();
  assert.deepEqual([long.toggle.hidden, short.toggle.hidden], [false, true]);
  assert.equal(style('', '.code-wrap'), 'display: none;', '마우스로 보는 코드 블록은 그대로다');
  assert.match(style(touch, '.code-block.is-wrapped pre'), /white-space: pre-wrap;/);
});
