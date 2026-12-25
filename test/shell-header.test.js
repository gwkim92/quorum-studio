// 상단 바: 한 줄에 여섯 개 이하의 단추, 단추에 붙는 창, Git 메뉴의 문장과 다시 읽기를 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { fakeDocument, runPart } from './fixtures/dom.js';
import { countChanges } from './fixtures/page-parts.js';
import { createGitQuickbarController, pushBlocker, readGitInfo } from '../public/git-quickbar-ui.js';

const read = name => readFileSync(new URL('../public/' + name, import.meta.url), 'utf8');
const html = read('index.html');
const app = read('app.js');
const css = read('styles.css').replace(/\/\*[\s\S]*?\*\//g, '');
const header = html.slice(html.indexOf('<header class="workspace-header">'), html.indexOf('</header>', html.indexOf('<header class="workspace-header">')));
const element = (source, id) => {
  const at = source.indexOf(`id="${id}"`);
  assert.notEqual(at, -1, '#' + id + '가 있어야 한다');
  const start = source.lastIndexOf('<', at);
  const tag = /^<([a-z0-9]+)/u.exec(source.slice(start))[1];
  let depth = 0;
  for (const match of source.slice(start).matchAll(new RegExp(`<(/?)${tag}\\b`, 'gu'))) {
    depth += match[1] ? -1 : 1;
    if (!depth) return source.slice(start, start + match.index);
  }
  return source.slice(start);
};
const popovers = ['team-popover', 'git-quickbar-popover', 'agent-role-popover', 'header-more'];

test('상단 바에 늘 보이는 단추는 여섯 개를 넘지 않고, 나머지는 단추로 여는 창 안에 있다', () => {
  let bar = header;
  for (const id of popovers) bar = bar.replace(element(header, id), '');
  const shown = [...bar.matchAll(/<(?:button|select|a)\b[^>]*\bid="([^"]+)"/gu)].map(match => match[1]);
  // mail-direction은 다른 세션을 부르는 동안에만 보인다.
  assert.deepEqual(shown.filter(id => id !== 'mail-direction'), ['toggle-rooms', 'room-title', 'git-branch-pill', 'open-team-panel', 'toggle-inspector', 'header-more-trigger']);
});

test('팀 단추는 에이전트의 역할과 모델, 진행자를 모은 창을 연다', () => {
  assert.match(header, /<button[^>]*id="open-team-panel" popovertarget="team-popover"/u);
  const team = element(header, 'team-popover');
  for (const id of ['room-models', 'room-coordinator-select', 'open-team-tab']) assert.match(team, new RegExp(`id="${id}"`, 'u'));
  assert.doesNotMatch(app, /placeTelemetry/u, '폭에 따라 요소를 옮기지 않는다');
});

test('더 보기 목록은 모든 폭에서 이름이 보이는 항목만 담는다', () => {
  assert.match(element(header, 'header-more-trigger'), /popovertarget="header-more" aria-label="더 보기" title="더 보기"/u);
  assert.doesNotMatch(css, /header-more-trigger[^{}]*\{[^}]*display: none/u, '넓은 화면에서도 보인다');
  const menu = element(header, 'header-more');
  for (const [id, label] of [['workspace-detail', ''], ['open-settings', '세션 설정'], ['toggle-terminal', '터미널'], ['open-usage', '에이전트와 사용량'], ['open-decisions', '결정 기록'], ['open-reputation', '모델별 결과']]) {
    const item = element(menu, id);
    assert.match(item, new RegExp(label, 'u'));
    assert.doesNotMatch(item, /<svg/u);
  }
  assert.doesNotMatch(css, /\.quiet-label[^{}]*\{[^}]*clip-path/u, '이름을 화면에서 숨기지 않는다');
  assert.match(app, /\$\('open-decisions'\)\.hidden = !room\.messages\.some\(entry => entry\.quorum\);/u, '기록이 없으면 두지 않는다');
  assert.match(app, /\$\('open-reputation'\)\.hidden = !modelReputation\.length;/u);
});

test('단추로 여는 창은 연 단추에 붙고, 위치 기능이 없는 브라우저에서도 상단 바 아래에 열린다', () => {
  for (const id of popovers) assert.match(header, new RegExp(`id="${id}" class="[^"]*anchored[^"]*"[^>]* popover`, 'u'));
  const anchored = /\n\.anchored \{([^}]*)\}/u.exec(css)?.[1] || '';
  for (const rule of ['inset: auto;', 'position-area: bottom span-left;', 'position-try-fallbacks: flip-inline;']) assert.ok(anchored.includes(rule), rule);
  assert.match(css, /@supports not \(position-area: bottom\) \{\s*\.anchored \{ inset: calc\(var\(--head-h\)[^}]*\}/u);
});

test('자리가 모자라면 세션 이름보다 브랜치 이름이 먼저 줄어든다', () => {
  const shrink = selector => Number(new RegExp(`\\n${selector.replace(/[.\s]/gu, x => (x === '.' ? '\\.' : '\\s'))} \\{[^}]*?flex: 0 (\\d+) auto;`, 'u').exec(css)?.[1]);
  assert.ok(shrink('.workspace-title h1') >= 1);
  assert.ok(shrink('button.git-branch-pill') >= 100 * shrink('.workspace-title h1'));
  // 브랜치 단추 안에서는 이름 칸만 0까지 줄고, 아이콘과 바뀐 파일 수는 제 폭을 지킨다.
  const pill = /\nbutton\.git-branch-pill \{([^}]*)\}/u.exec(css)[1];
  assert.match(pill, /display: inline-grid;/u);
  assert.match(pill, /grid-auto-flow: column;/u);
  assert.match(pill, /grid-template-columns: auto minmax\(0, auto\);/u);
  assert.match(pill, /min-width: min-content;/u);
});

test('푸시할 수 없으면 까닭과 할 일을 말하고, 할 수 있으면 아무 말도 하지 않는다', () => {
  const ready = { branch: 'feature/cart', hasRemote: true, ghAvailable: true };
  assert.equal(pushBlocker(ready), '');
  assert.match(pushBlocker({ ...ready, branch: 'main' }), /^main에는 바로 푸시하지 않습니다\. 새 브랜치에서/u);
  assert.match(pushBlocker({ ...ready, branch: 'trunk', defaultBranch: 'trunk' }), /^trunk에는 바로 푸시하지 않습니다\./u, '기본 브랜치의 이름이 무엇이든 같다');
  assert.match(pushBlocker({ ...ready, branch: 'HEAD' }), /브랜치/u);
  assert.match(pushBlocker({ ...ready, hasRemote: false }), /원격 저장소/u);
  assert.match(pushBlocker({ ...ready, ghAvailable: false }), /GitHub CLI/u);
});

function gitMenu({ workflow, info, api = async () => workflow } = {}) {
  const doc = globalThis.document = fakeDocument();
  const pill = doc.element('button', { id: 'git-branch-pill' }), pop = doc.element('div', { id: 'git-quickbar-popover' });
  const matches = pop.matches.bind(pop);
  pop.matches = selector => selector !== ':popover-open' && matches(selector);
  doc.body.append(pill, pop);
  const calls = [], state = { info };
  const git = createGitQuickbarController({
    $: doc.getElementById, node: doc.node, button: doc.button, svgIcon: () => doc.node('svg'), api, route: id => '/api/rooms/' + id,
    getRoom: () => ({ id: 'r', workspace: '/w' }), getGitInfo: () => state.info,
    onCommit: () => calls.push('commit'), countChanges, onOpenChanges: () => calls.push('changes'), onPullRequest: () => calls.push('pr'),
    onStartReview: () => calls.push('review'), onRefresh: () => calls.push('refresh'),
  });
  return { pill, pop, git, calls, press: text => pop.querySelectorAll('button').find(item => item.textContent.includes(text)).click() };
}
const dirty = { isGit: true, branch: 'main', files: [{ path: 'a.js', after: ' M' }, { path: 'b.js', after: '??' }], changedCount: 2, staged: [], unstaged: ['a.js'], untracked: ['b.js'], hasChanges: true, hasRemote: true, ghAvailable: true, aheadCount: 0 };

test('Git 메뉴는 변경 보기와 같은 규칙으로 변경 수를 말하고, 커밋을 앞세우고, 푸시할 수 없는 까닭을 적는다', async () => {
  const menu = gitMenu({ workflow: dirty, info: { isGit: true, branch: 'main', dirtyCount: 2 } });
  await menu.git.refreshWorkflow();
  const text = menu.pop.textContent;
  assert.match(text, /^main바뀐 파일 2개커밋/u);
  assert.doesNotMatch(text, /Staged|Modified|Untracked|3-AI|Worktree/u);
  assert.match(text, /main에는 바로 푸시하지 않습니다/u);
  const primary = menu.pop.querySelectorAll('button').filter(item => item.classList.contains('primary'));
  assert.deepEqual(primary.map(item => item.textContent), ['커밋할 파일 고르기']);
  menu.press('커밋할 파일 고르기');
  assert.deepEqual(menu.calls, ['commit']);
  // 브랜치 표시는 15개, 변경 보기는 14개라고 했습니다. 이름을 바꾼 파일은 어디서나 하나입니다.
  const renamed = { ...dirty, changedCount: 3, files: [dirty.files[0], { path: 'new.js', after: '??', renamedFrom: 'old.js' }, { path: 'old.js', after: ' D', renamedTo: 'new.js' }], leftOut: [{ path: '.env', after: ' M', hidden: true, reason: 'secret' }], skippedSensitive: 1 };
  const other = gitMenu({ workflow: renamed, info: renamed });
  other.git.sync();
  await other.git.refreshWorkflow();
  assert.match(other.pill.textContent, /±3$/u);
  // 기호만으로는 무엇을 세는지 알 수 없어, 도움말과 읽는 이름이 말합니다.
  assert.deepEqual([other.pill.title, other.pill.getAttribute('aria-label')], ['main · 커밋 전 파일 3개', 'Git 메뉴: main · 커밋 전 파일 3개']);
  assert.match(other.pop.textContent, /3개 중 2개 커밋 가능 · 1개 비밀 파일/u);
});

test('토픽 브랜치에서는 푸시와 PR 단추가 있고, 바뀐 파일이 없으면 커밋 단추를 두지 않는다', async () => {
  const clean = { ...dirty, branch: 'feature/cart', files: [], changedCount: 0, unstaged: [], untracked: [], hasChanges: false, aheadCount: 2 };
  const menu = gitMenu({ workflow: clean, info: { isGit: true, branch: 'feature/cart', dirtyCount: 0 } });
  await menu.git.refreshWorkflow();
  assert.match(menu.pop.textContent, /바뀐 파일 없음 · 푸시하지 않은 커밋 2개/u);
  assert.doesNotMatch(menu.pop.textContent, /변경 보기/u);
  menu.press('푸시하고 PR 만들기');
  assert.deepEqual(menu.calls, ['pr']);
});

test('Git 상태를 한 번 못 읽어도 마지막 상태를 지키고, 끝내 못 읽으면 다시 읽을 수 있게 말한다', async () => {
  const last = { isGit: true, branch: 'main', dirtyCount: 2 };
  let tries = 0;
  assert.deepEqual(await readGitInfo(async () => { tries += 1; if (tries === 1) throw Error('busy'); return { isGit: true, branch: 'main', dirtyCount: 0 }; }, last, { pause: 1 }), { isGit: true, branch: 'main', dirtyCount: 0 });
  const failed = await readGitInfo(async () => { throw Error('gone'); }, last, { pause: 1 });
  assert.deepEqual(failed, { ...last, unread: true });
  const menu = gitMenu({ info: failed, api: async () => { throw Error('gone'); } });
  menu.git.sync();
  assert.equal(menu.pill.hidden, false);
  assert.match(menu.pill.title, /읽지 못했습니다/u);
  await menu.git.refreshWorkflow();
  assert.match(menu.pop.textContent, /Git 상태를 읽지 못했습니다/u);
  menu.press('다시 읽기');
  assert.deepEqual(menu.calls, ['refresh']);
});

test('실행이 끝나면 실행 객체가 남아 있어도 변경 수를 다시 읽는다', () => {
  const from = "connection.addEventListener('room', ";
  const handler = app.slice(app.indexOf(from) + from.length, app.indexOf(");\n  connection.addEventListener('room-delta'"));
  const connection = {}, reads = [];
  const scope = {
    connection, stream: connection, room: { id: 'r', run: { id: 'a', status: 'running' } },
    running: () => ['running', 'stopping'].includes(scope.room.run.status), fetchGitInfo: id => reads.push(id),
  };
  const receive = runPart(handler, scope);
  const arrive = status => { receive({ data: JSON.stringify({ id: 'r', workspace: '/tmp/shop', run: { id: 'a', status } }) }); return reads.length; };
  assert.equal(arrive('running'), 0);
  assert.equal(arrive('stopping'), 0);
  assert.equal(arrive('stopped'), 1);
  assert.equal(arrive('stopped'), 1, '끝난 실행의 새 소식에는 다시 읽지 않는다');
  arrive('running');
  assert.equal(arrive('done'), 2);
});
