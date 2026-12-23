// 화면 껍데기(사이드바·상단 바·입력창·대화상자)의 공용 모양 규칙을 CSS만 읽어 확인한다.
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import test from 'node:test';

const styles = url => readFileSync(url, 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');
const rulesOf = text => [...text.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map(match => ({ selector: match[1].trim(), body: match[2] }));
const css = styles(new URL('../public/styles.css', import.meta.url));
const rules = rulesOf(css);
// 호스트의 다른 화면들이 쓰는 모양 파일. 두 파일은 혼자 쓰이고, 나머지는 styles.css 뒤에 이어 붙는다.
const standalone = ['reader.css', 'remote.css'];
const hostFolder = new URL('../crates/quorum-native/src/', import.meta.url);
const hostStyles = readdirSync(hostFolder).filter(name => name.endsWith('.css')).map(name => ({ name, text: styles(new URL(name, hostFolder)) }));
const bodyOf = selector => rules.filter(rule => rule.selector === selector).map(rule => rule.body).join('');

const definedIn = text => [...text.matchAll(/(--[\w-]+)\s*:/g)].map(match => match[1]);

test('정의하지 않은 CSS 변수를 쓰지 않는다', () => {
  const missing = [{ name: 'styles.css', text: css }, ...hostStyles].flatMap(({ name, text }) => {
    const defined = new Set([...definedIn(text), ...(standalone.includes(name) ? [] : definedIn(css))]);
    return [...text.matchAll(/var\(\s*(--[\w-]+)/g)].map(match => match[1]).filter(used => !defined.has(used)).map(used => name + ' ' + used);
  });
  assert.deepEqual([...new Set(missing)], []);
});

test('화면에 보이는 글자는 12px보다 작지 않다', () => {
  const small = [css, ...hostStyles.map(style => style.text)].flatMap(rulesOf).flatMap(({ selector, body }) => [...body.matchAll(/font(?:-size)?:[^;]*?(\d*\.?\d+)px/g)]
    .filter(match => Number(match[1]) < 12).map(match => selector + ' ' + match[1] + 'px'));
  assert.deepEqual(small, []);
});

test('버튼과 입력란은 브라우저 기본 테두리와 회색 바탕을 쓰지 않는다', () => {
  assert.match(bodyOf('button, input, textarea, select'), /border: 0 solid transparent;/);
  assert.match(bodyOf('button'), /background-color: transparent;/);
  // 파일 입력란의 단추는 문서에 없는 요소라 위 규칙이 닿지 않는다. 보조 단추와 같은 모양으로 따로 정한다.
  const secondary = bodyOf('.secondary'), file = bodyOf('input[type="file"]::file-selector-button');
  for (const name of ['color', 'background', 'border', 'border-radius', 'padding', 'font-size', 'font-weight', 'min-height']) {
    const same = new RegExp('(?:^|[;\\s])' + name + ': ([^;]+);');
    assert.equal(same.exec(file)?.[1], same.exec(secondary)[1], name);
  }
});

test('입력란과 선택 상자는 한 모양을 나눠 쓰고, 클래스로 정한 모양이 그보다 우선한다', () => {
  const field = rules.find(rule => rule.selector.startsWith('input:where(:not(') && rule.selector.endsWith('select, textarea'));
  assert.ok(field, '공용 입력란 규칙이 있어야 한다');
  for (const declaration of [/min-height: var\(--field-h\)/, /border: 1px solid var\(--line-strong\)/, /border-radius: var\(--radius-sm\)/, /background-color: var\(--surface-2\)/, /font-size: var\(--font-sm\)/]) {
    assert.match(field.body, declaration);
  }
});

test('글자를 흐리게 할 때 투명도 대신 보조 글자 색을 쓴다', () => {
  // 투명도는 글자 대비를 배경에 따라 바꿉니다. 꾸밈 모양(점·막대·아이콘)과 나타남·사라짐에만 씁니다.
  const allowed = /::before|::after|@|pulse|shimmer|checkbox|input:disabled|chevron|spinner|gh-account-icon|diff-rail|chat-diff|us-|run-metrics-empty-day|^(0%|50%|100%|0%, 100%|from|to)/;
  const faded = rules.filter(({ body }) => /(^|[;\s])opacity: *0?\.\d+/.test(body)).map(rule => rule.selector).filter(selector => !allowed.test(selector));
  assert.deepEqual(faded, []);
});

test('한국어는 낱말 가운데에서 줄을 바꾸지 않고, 긴 경로는 상자 밖으로 나가지 않는다', () => {
  assert.match(bodyOf('body'), /word-break: keep-all;\s*overflow-wrap: break-word;/);
  assert.match(bodyOf('.studio-tabs'), /grid-auto-columns: max-content;/, '탭 이름은 줄이지 않고 줄 전체를 옆으로 민다');
});

test('점과 번호를 지운 목록은 브라우저가 주는 왼쪽 여백도 지운다', () => {
  const lists = rules.filter(({ body }) => /list-style: none/.test(body) && /margin: 0/.test(body));
  assert.ok(lists.some(rule => rule.selector === '.diff-rail-list'));
  assert.deepEqual(lists.filter(({ body }) => !/padding/.test(body)).map(rule => rule.selector), []);
});

test('접었다 펴는 줄은 모두 같은 꺾쇠를 쓰고, 브라우저 기본 삼각형을 쓰지 않는다', () => {
  assert.match(bodyOf('.disclosure, summary:not([class])'), /list-style: none;/);
  assert.match(css, /\.disclosure::before, summary:not\(\[class\]\)::before,/);
  const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
  assert.deepEqual([...html.matchAll(/<summary[^>]*class="([^"]*)"/g)].map(match => match[1]).filter(name => !/\bdisclosure\b/.test(name)), []);
});

test('펼치는 줄, 체크 상자의 이름, 줄 끝의 링크는 글자가 작아도 24px 높이로 누른다', () => {
  for (const selector of [':where(.disclosure, summary:not([class]))', '.create-participant-toggle', '.remote-sleep-toggle', '.connection-link, .storage-backup-item a']) {
    assert.match(bodyOf(selector), /min-height: 24px;/, selector);
    assert.match(bodyOf(selector), /align-items: center;/, selector + ': 글자는 가운데에 둔다');
  }
  assert.match(css, /dialog :is\(summary, [^)]*\.create-participant-toggle\) \{ min-height: var\(--touch-h-sub\); \}/, '휴대폰에서는 40px');
});

test('알림과 경고는 왼쪽 색 막대로 꾸미지 않는다', () => {
  const striped = rules.filter(({ body }) => /border-(?:left|inline-start)(?:-width)?: [23]px/.test(body)).map(rule => rule.selector)
    .filter(selector => /account|local-auth|project-mcp|quorum|record|remote|mail|settings|storage|terminal|palette|room-row|session/.test(selector));
  assert.deepEqual(striped, []);
});

test('초록은 실행 중과 끝남에만 쓴다: 가리킴·고름·켜짐·링크는 무채색이다', () => {
  const chosen = /:hover|:checked|\.is-selected|\[aria-(?:pressed|selected|checked)="true"\]|\ba\b(?=[ ,:]|$)|link\b/;
  // 실행 이야기(run story) 쪽 규칙과 '복사함' 표시(끝남)는 이 화면 껍데기의 규칙이 아닙니다.
  const elsewhere = /run-metrics|workflow|question-option|\.copied/;
  const green = rules.filter(({ selector, body }) => chosen.test(selector) && !elsewhere.test(selector) && /var\(--accent/.test(body)).map(rule => rule.selector);
  assert.deepEqual(green, []);
});
