import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import MarkdownIt from 'markdown-it/browser';
import { configureMarkdown, fileReference, highlightParts, isCjkCode, plainText, snippetAround } from '../public/markdown-text.js';

const md = configureMarkdown(new MarkdownIt({ html: false, breaks: true }));
const render = text => md.render(text).trim();

test('file:// 링크는 이동할 수 없는 파일 참조 span으로 그리고 줄 번호를 title에 남긴다', () => {
  const html = render('[dashboard/page.tsx](file:///Users/example/portal/apps/admin/src/app/(admin)/dashboard/page.tsx#L443-L505)에 카드가 있습니다.');
  assert.equal(html, '<p><span class="markdown-file" title="/Users/example/portal/apps/admin/src/app/(admin)/dashboard/page.tsx:443-505">dashboard/page.tsx</span>에 카드가 있습니다.</p>');
  assert.doesNotMatch(html, /<a |href=/u);
});

test('꺾쇠 경로·공백·한글·줄 번호가 든 경로도 같은 span이 된다', () => {
  assert.equal(
    render('[로그인 링크](</Users/example/My Folder/(auth)/login-form.tsx:110>)'),
    '<p><span class="markdown-file" title="/Users/example/My Folder/(auth)/login-form.tsx:110">로그인 링크</span></p>',
  );
  assert.equal(
    render('[파일](file:///Users/example/%EC%B1%84%ED%8C%85%20%EB%B0%A9/app.js#L7)'),
    '<p><span class="markdown-file" title="/Users/example/채팅 방/app.js:7">파일</span></p>',
  );
  assert.equal(
    render('[서버](</Users/example/채팅방/server.js>)'),
    '<p><span class="markdown-file" title="/Users/example/채팅방/server.js">서버</span></p>',
  );
  assert.equal(
    render('[app](/Users/example/합류-협업/public/app.js:357)'),
    '<p><span class="markdown-file" title="/Users/example/합류-협업/public/app.js:357">app</span></p>',
  );
  assert.equal(render('<file:///Users/a/x.ts>'), '<p><span class="markdown-file" title="/Users/a/x.ts">file:///Users/a/x.ts</span></p>');
});

// 휴대폰에서 `npm test`가 'npm'과 'test'로 갈라져 두 줄에 놓였습니다.
test('짧은 코드는 띄어 쓴 곳에서 갈라지지 않게 표시하고, 긴 코드는 줄이 바뀌게 둔다', () => {
  assert.equal(render('`npm test`와 `a < b`'), '<p><code class="is-short">npm test</code>와 <code class="is-short">a &lt; b</code></p>');
  assert.equal(render('`' + 'npm run '.repeat(4) + 'x`'), '<p><code>npm run npm run npm run npm run x</code></p>');
  assert.equal(render('`한글은 두 칸이라 열세 글자`'), '<p><code>한글은 두 칸이라 열세 글자</code></p>');
  assert.equal(render('`바뀐 파일 보기`'), '<p><code class="is-short">바뀐 파일 보기</code></p>');
  assert.match(readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8'), /\.message-body code\.is-short:not\(\.markdown-table code\) \{ white-space: nowrap; \}\n\.message-body code\.is-short:not\(\.markdown-table code\) > wbr \{ display: none; \}/u);
});

test('javascript·vbscript·data 링크와 file: 뒤에 숨긴 스킴은 계속 막는다', () => {
  for (const source of [
    '[j](javascript:alert(1))', '[J](JAVASCRIPT:alert(1))', '[v](vbscript:msgbox(1))',
    '[d](data:text/html,<b>x</b>)', '[f](file:javascript:alert(1))', '<javascript:alert(1)>',
  ]) {
    const html = render(source);
    assert.doesNotMatch(html, /<a |<span class="markdown-file"/u, source);
  }
  assert.equal(render('[웹](https://example.com)'), '<p><a href="https://example.com">웹</a></p>');
  assert.equal(render('[상대](docs/a.md)'), '<p><a href="docs/a.md">상대</a></p>');
});

test('fileReference는 파일 주소만 해석한다', () => {
  assert.deepEqual(fileReference('file:///a/b.ts#L3'), { path: '/a/b.ts', line: '3', title: '/a/b.ts:3' });
  assert.deepEqual(fileReference('file://localhost/a/b.ts#L3C2-L9C1'), { path: '/a/b.ts', line: '3-9', title: '/a/b.ts:3-9' });
  assert.deepEqual(fileReference('/a/b%20c.ts'), { path: '/a/b c.ts', line: '', title: '/a/b c.ts' });
  assert.deepEqual(fileReference('/a/%E0%A4%A.ts'), { path: '/a/%E0%A4%A.ts', line: '', title: '/a/%E0%A4%A.ts' });
  for (const href of ['https://x.dev/a', '//cdn.example/a.js', 'docs/a.md', 'javascript:alert(1)', '', null]) {
    assert.equal(fileReference(href), null, String(href));
  }
});

test('닫는 ** 앞이 문장부호이고 뒤가 한글이어도 굵게 처리한다', () => {
  assert.equal(
    render('**"AI slop 티 · 가시성 저하"**가 구조적으로'),
    '<p><strong>&quot;AI slop 티 · 가시성 저하&quot;</strong>가 구조적으로</p>',
  );
  assert.equal(
    render('**`merchant` 핵심 화면(대시보드·주문 조회)**도'),
    '<p><strong><code class="is-short">merchant</code> 핵심 화면(대시보드·주문 조회)</strong>도</p>',
  );
  assert.equal(render('한글**(괄호)**는'), '<p>한글<strong>(괄호)</strong>는</p>');
  assert.equal(render('**「設定」**を開く'), '<p><strong>「設定」</strong>を開く</p>');
  assert.equal(render('**“引用”**的'), '<p><strong>“引用”</strong>的</p>');
});

test('코드 안의 **, 2 ** 3, 영문 단어 사이 규칙은 바뀌지 않는다', () => {
  assert.equal(render('`**"a"**가`'), '<p><code class="is-short">**&quot;a&quot;**가</code></p>');
  assert.equal(render('```\n**"a"**가\n```'), '<pre><code>**&quot;a&quot;**가\n</code></pre>');
  assert.equal(render('2 ** 3 ** 4'), '<p>2 ** 3 ** 4</p>');
  assert.equal(render('a**"b"**c'), '<p>a**&quot;b&quot;**c</p>');
  assert.equal(render('**foo**bar'), '<p><strong>foo</strong>bar</p>');
  assert.equal(render('_"인용"_가'), '<p>_&quot;인용&quot;_가</p>');
  assert.equal(render('한글 ** 띄움 **도'), '<p>한글 ** 띄움 **도</p>');
});

test('isCjkCode는 한글 음절·NFD 자모·한자·가나를 인식한다', () => {
  for (const char of ['가', 'ᄀ', 'ᅡ', 'ㄱ', '漢', 'あ', 'カ', 'ｶ']) assert.ok(isCjkCode(char.charCodeAt(0)), char);
  for (const char of ['a', '1', '"', ')', ' ', '·']) assert.ok(!isCjkCode(char.charCodeAt(0)), char);
});

test('plainText는 검색 조각에서 마크다운 기호를 걷어낸다', () => {
  const source = [
    '## 결론',
    '- **굵게** 와 `코드`, [대시보드](file:///a/(admin)/page.tsx#L1)와 *기울임*',
    '> 인용문 ~~취소~~',
    '```js',
    'const n = 2 ** 3;',
    '```',
    '| 항목 | 값 |',
    '| --- | --- |',
    '| 웹훅 | 통과 |',
  ].join('\n');
  assert.equal(plainText(source), '결론 굵게 와 코드, 대시보드와 기울임 인용문 취소 const n = 2 ** 3; 항목 · 값 웹훅 · 통과');
  // 화면에서도 __init__은 굵은 init으로 보이므로 조각도 같게 둔다. 단어 안의 밑줄과 곱셈 기호는 남긴다.
  assert.equal(plainText('snake_case_name과 __init__ 그리고 2 * 3 * 4'), 'snake_case_name과 init 그리고 2 * 3 * 4');
  assert.equal(render('__init__'), '<p><strong>init</strong></p>');
});

test('highlightParts는 NFC·대소문자 기준으로 일치 부분만 표시한다', () => {
  const nfd = '웹훅'.normalize('NFD');
  assert.deepEqual(highlightParts('결제 웹훅 검증, 웹훅 재시도', nfd), [
    { text: '결제 ', hit: false }, { text: '웹훅', hit: true }, { text: ' 검증, ', hit: false },
    { text: '웹훅', hit: true }, { text: ' 재시도', hit: false },
  ]);
  assert.deepEqual(highlightParts('결제 웹훅'.normalize('NFD'), '웹훅'), [{ text: '결제 ', hit: false }, { text: '웹훅', hit: true }]);
  assert.deepEqual(highlightParts('Diff Viewer', 'diff   v'), [{ text: 'Diff V', hit: true }, { text: 'iewer', hit: false }]);
  assert.deepEqual(highlightParts('없음', '검색'), [{ text: '없음', hit: false }]);
  assert.deepEqual(highlightParts('', '검색'), []);
});

test('snippetAround는 일치한 위치가 보이게 자른다', () => {
  const text = '가'.repeat(400) + '웹훅' + '나'.repeat(400);
  const snippet = snippetAround(text, '웹훅', 40);
  assert.equal(Array.from(snippet).length, 40);
  assert.ok(snippet.startsWith('…') && snippet.endsWith('…'));
  assert.ok(snippet.includes('웹훅'));
  assert.equal(snippetAround('짧은 글', '글', 40), '짧은 글');
  const head = snippetAround('웹훅' + '나'.repeat(100), '없음', 20);
  assert.equal(Array.from(head).length, 20);
  assert.ok(head.startsWith('웹훅') && head.endsWith('…'));
});
