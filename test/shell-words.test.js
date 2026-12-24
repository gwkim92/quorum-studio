// 한 가지는 어디에서나 한 이름으로 부릅니다. 화면 틀(index.html)과 설정·기록·예약·원격 화면의 문구를 확인합니다.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';

const read = name => readFileSync(new URL('../public/' + name, import.meta.url), 'utf8');
const korean = /[가-힣]/u;

// 앞은 화면에 쓰는 이름, 뒤는 같은 것을 가리키던 옛 이름입니다.
const retired = {
  세션: /채팅방|워크스페이스|공용 (?:채팅|대화|CLI)|(?:^|[\s‘(·])방(?:에서|에|의|을|은|이|으로)?(?=[\s.,’)·]|$)/u,
  프로젝트: /작업 폴더/u,
  에이전트: /참여자|담당자|3사|3-AI/u,
  진행자: /코디네이터/u,
  '작업, 작업 대화': /과제|하위 작업|작업 세션/u,
  '검토, 테스트': /리뷰|정족수|검증/u,
  '변경 내용': /(?<![A-Za-z.])Diff(?![A-Za-z])/u,
  '이어서 지시': /후속 지시/u,
  '답장, 대화': /회신|협의/u,
  '원격 접속': /리모트|페어링|원격 (?:세션|연결)/u,
  미리보기: /프리뷰/u,
  '사용 한도': /쿼터/u,
  '결정 기록': /원장|해시 체인|\bADR\b|의결/u,
  '모델별 결과': /평판|텔레메트리|model\.id/u,
  '연결 점검': /(?:환경|런타임) 진단|Doctor/u,
  예약: /스케줄|자동화/u,
  '작업 사본': /Worktree|워크트리/iu,
  Mac: /맥(?=[이은을의에 ])|호스트/u,
  '등록한 MCP': /공용 (?:MCP|서버)/u,
  셸: /쉘/u,
};
const assertWords = (where, texts) => {
  const found = texts.flatMap(text => Object.entries(retired).filter(([, old]) => old.test(text)).map(([name]) => `${text.trim()} → ${name}`));
  assert.deepEqual(found, [], where);
};

function visibleTexts(html) {
  const plain = html.replace(/<!--[\s\S]*?-->/gu, '').replace(/<(script|svg)\b[\s\S]*?<\/\1>/gu, '');
  const labels = [...plain.matchAll(/\s(?:aria-label|title|placeholder|alt|value|content)="([^"]+)"/gu)].map(match => match[1]);
  return [...plain.replace(/<[^>]+>/gu, '\n').split('\n'), ...labels].filter(text => korean.test(text));
}
// 검색어(keywords)는 옛 이름으로도 찾을 수 있게 남기며 화면에 보이지 않습니다.
const spokenTexts = source => (source.replace(/^\s*(?:\/\/|\*|\/\*).*$/gmu, '').replace(/\s\/\/ .*$/gmu, '').replace(/keywords: '[^']*'/gu, '')
  .match(/'(?:[^'\\\n]|\\.)*'|`[^`]*`/gu) || []).filter(text => korean.test(text));

test('화면 틀은 한 가지를 한 이름으로 부른다', () => {
  assertWords('index.html', visibleTexts(read('index.html')));
  const { name, description } = JSON.parse(read('manifest.webmanifest'));
  assertWords('앱을 설치할 때 보이는 이름과 설명', [name, description]);
});

test('설정·원격·MCP·기록·예약·세션 메시지 화면도 같은 이름을 쓴다', () => {
  for (const name of ['account-ui', 'api-client', 'billing-ui', 'code-ui', 'composer-extras', 'gh-account-ui', 'git-quickbar-ui', 'i18n', 'mcp-ui',
    'needs-you-ui', 'orca-tools-ui', 'preview-ui', 'project-mcp-ui', 'quorum-ui', 'remote-ui', 'search-ui', 'session-mail', 'sidebar-ui', 'storage-ui', 'terminal-drawer-ui']) {
    assertWords(name + '.js', spokenTexts(read(name + '.js')));
  }
});

test('호스트가 직접 내보내는 화면도 같은 이름을 쓴다', () => {
  const folder = new URL('../crates/quorum-native/src/', import.meta.url);
  for (const name of readdirSync(folder).filter(file => /\.(?:js|html)$/.test(file))) {
    // composer.js의 prompts는 에이전트에게 보내는 지시이고 화면에 보이지 않습니다.
    const source = readFileSync(new URL(name, folder), 'utf8').replace(/\nconst prompts = \{[\s\S]*?\n\};/u, '');
    assertWords(name, name.endsWith('.html') ? visibleTexts(source) : spokenTexts(source));
  }
});

test('세션 정보는 지침 파일과 앞 대화 요약을 저마다 다른 줄에 쉬운 말로 보인다', () => {
  const app = read('app.js'), start = app.indexOf('function contextRows(');
  assert.ok(start > 0);
  const contextRows = new Function('keptMessages', app.slice(start, app.indexOf('\n}\n', start) + 2) + '\nreturn contextRows;')(12);
  const loaded = { files: [{ path: 'AGENTS.md' }], skills: [{}, {}], commands: [] };
  assert.deepEqual(contextRows(loaded, { messages: [] }), [['지침 · 스킬', 'AGENTS.md · 스킬 2개']]);
  assert.deepEqual(contextRows({}, { messages: Array(12).fill({}) }), [], '요약할 앞 대화가 없으면 줄도 없다');
  assert.deepEqual(contextRows({}, { messages: Array(13).fill({}) }), [['앞 대화 요약', '아직 없음']]);
  assert.deepEqual(contextRows({}, { messages: [], compactedMemory: { coveredCount: 24, mode: 'llm' } }), [['앞 대화 요약', '24건 요약함']]);
  const panel = app.slice(app.indexOf("$('studio-workspace-fields')"), app.indexOf('fieldsEl.replaceChildren'));
  assert.doesNotMatch(panel + app.slice(app.indexOf('fieldsEl.replaceChildren'), app.indexOf("node('dt', '', term)")), /메모리|압축/u);
});

test('낱말 사전은 두 언어에 같은 항목이 있고, 화면에서 쓰는 항목만 남긴다', () => {
  const words = read('i18n.js'), english = words.indexOf('\n  en: {');
  const keysOf = part => [...part.matchAll(/^    '([\w.]+)':/gmu)].map(match => match[1]);
  const korean = keysOf(words.slice(0, english)), page = readdirSync(new URL('../public/', import.meta.url))
    .filter(name => /\.(?:js|html)$/u.test(name) && name !== 'i18n.js').map(read).join('\n');
  assert.ok(korean.length > 100);
  assert.deepEqual(korean, keysOf(words.slice(english)));
  assert.deepEqual(korean.filter(key => !new RegExp(`['"]${key.replace('.', '\\.')}['"]`, 'u').test(page)), []);
});
