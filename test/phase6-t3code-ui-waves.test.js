import test from 'node:test';
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, mkdtemp, readFile, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { formatOutgoingWithCitations, normalizeSelectionText } from '../public/citations-ui.js';
import { formatDiffReviewPrompt, isTestFilePath } from '../public/diff-review-ui.js';
import { collectDiffRailEntries } from '../public/diff-rail-ui.js';

test('citations-ui and diff-review-ui pure formatters format quotes, terminal output, and diff comments accurately', () => {
  assert.equal(normalizeSelectionText('hello\r\n\r\n\r\nworld', 50), 'hello\n\nworld');
  assert.equal(normalizeSelectionText('abcdef', 4), 'abc…');

  const out = formatOutgoingWithCitations([
    { kind: 'quote', source: '코덱', text: 'line 1\nline 2' },
    { kind: 'terminal', command: 'npm test', exitCode: 1, text: 'AssertionError: boom' },
  ], '확인해줘');
  assert.match(out, /\[인용 · 코덱\]\n> line 1\n> line 2/);
  assert.match(out, /\[터미널 출력: `npm test` \(exit 1\)\]\n```\nAssertionError: boom\n```/);
  assert.ok(out.endsWith('\n\n확인해줘'));

  assert.equal(isTestFilePath('test/http.test.js'), true);
  assert.equal(isTestFilePath('src/utils.spec.ts'), true);
  assert.equal(isTestFilePath('src/index.js'), false);

  const reviewPrompt = formatDiffReviewPrompt([
    { path: 'lib/app.js', lineNo: 42, code: '  const x = `y`;', note: 'null 가드 필요' }, { path: 'a.js', note: '지워 주세요' },
  ]);
  // 파일 이름과 코드는 인용이고 의견만 사용자의 말입니다.
  assert.equal(reviewPrompt, '변경 내용에 남긴 의견 2건을 반영해 고치고 확인해 주세요.\n\n> lib/app.js:42\n> const x = `y`;\n\nnull 가드 필요\n\n> a.js\n\n지워 주세요');
});

test('collectDiffRailEntries gathers chronological diff runs, deduplicates, and includes working tree', () => {
  assert.deepEqual(collectDiffRailEntries({ demo: true, history: [{ id: 'r1', changes: { kind: 'git', files: [{ path: 'a.js' }] } }] }), []);
  const room = {
    demo: false,
    history: [
      { id: 'r1', request: '첫 수정', status: 'done', changes: { kind: 'git', files: [{ path: 'a.js', after: ' M' }] } },
      { id: 'r2', request: '파일 변화 없음', status: 'done', changes: { kind: 'git', files: [] } },
    ],
    run: { id: 'r3', request: '진행 중 수정', status: 'done', changes: { kind: 'git', files: [{ path: 'b.js', after: '??' }] } },
  };
  const entries = collectDiffRailEntries(room, { isGit: true, branch: 'main', changedCount: 2, files: ['c.js', 'd.js'] });
  assert.equal(entries.length, 3);
  assert.deepEqual(entries.map(e => e.runId), ['r1', 'r3', '__working_tree__']);
  assert.equal(entries[2].files.length, 2);
});

test('Phase 6 UI modules comply with strict CSP and index.html contains all 6 UI anchors', async () => {
  const uiFiles = [
    'citations-ui.js',
    'diff-review-ui.js',
    'diff-rail-ui.js',
    'sound-ui.js',
    'git-quickbar-ui.js',
    'terminal-drawer-ui.js',
    'diff.js',
    'search-ui.js',
  ];
  for (const file of uiFiles) {
    const src = await readFile(new URL(`../public/${file}`, import.meta.url), 'utf8');
    assert.doesNotMatch(
      src,
      /innerHTML\s*=|\.style\.[a-zA-Z]+\s*=|setAttribute\(\s*['"]style['"]/u,
      `public/${file} violates strict CSP`,
    );
  }

  const html = await readFile(new URL('../public/index.html', import.meta.url), 'utf8');
  for (const id of [
    'git-branch-pill',
    'git-quickbar-popover',
    'chat-diff-rail',
    'toggle-terminal',
    'permission-menu-extras',
    'selection-quote-bar',
    'diff-review-bar',
    'composer-citations',
    'terminal-drawer',
    'terminal-form',
  ]) {
    assert.ok(html.includes(`id="${id}"`), `index.html missing #${id}`);
  }
  assert.equal(html.includes('id="composer-policy-bar"'), false, 'index.html should not contain cluttered #composer-policy-bar');
});

test('server serves all 6 Phase 6 UI modules and enforces terminal execution policy', async t => {
  const dir = await mkdtemp(join(tmpdir(), 'quorum-phase6-ui-'));
  const data = join(dir, 'data');
  const ws = join(dir, 'ws');
  await mkdir(data, { recursive: true });
  await mkdir(ws, { recursive: true });

  const child = spawn(process.execPath, ['server.js'], {
    env: { ...process.env, PORT: '0', HABLYU_DATA_DIR: data, QUORUM_NO_KEEP_AWAKE: '1' },
  });
  const exit = once(child, 'exit');
  t.after(async () => {
    child.kill('SIGTERM');
    await exit;
    await rm(dir, { recursive: true, force: true });
  });

  const [output] = await once(child.stdout, 'data');
  const base = output.toString().match(/http:\/\/127\.0\.0\.1:\d+/u)[0];

  for (const asset of [
    '/citations-ui.js',
    '/diff-review-ui.js',
    '/diff-rail-ui.js',
    '/sound-ui.js',
    '/git-quickbar-ui.js',
    '/terminal-drawer-ui.js',
  ]) {
    const res = await fetch(base + asset);
    assert.equal(res.status, 200, `${asset} should return 200`);
    assert.match(res.headers.get('content-type'), /text\/javascript/);
  }

  const missingPolicy = await fetch(base + '/policy-bar-ui.js');
  assert.equal(missingPolicy.status, 404);

  const room = await fetch(base + '/api/rooms', {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ name: '터미널 UI 테스트', workspace: ws }),
  }).then(r => r.json());

  const okTerm = await fetch(`${base}/api/rooms/${room.id}/terminal`, {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ command: 'echo hello-quorum' }),
  });
  assert.equal(okTerm.status, 200);
  const termBody = await okTerm.json();
  assert.equal(termBody.ok, true);
  assert.equal(termBody.exitCode, 0);
  assert.match(termBody.stdout, /hello-quorum/);

  const blockedTerm = await fetch(`${base}/api/rooms/${room.id}/terminal`, {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ command: 'rm -rf /' }),
  });
  assert.equal(blockedTerm.status, 403);
});
