import assert from 'node:assert/strict';
import { execFile, spawn } from 'node:child_process';
import { once } from 'node:events';
import { lstat, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { promisify } from 'node:util';
import { createCollaboration } from '../lib/collaboration.js';
import {
  consensusCritiquePrompt, parseConsensusSynthesis,
} from '../lib/consensus.js';
import {
  commitWorktreeChanges, createTaskWorktree, removeTaskWorktree,
} from '../lib/git-checkpoints.js';
import { extractReviewTarget, gitReviewDiff, snapshotProject } from '../lib/project-changes.js';
import {
  getModelReputation, recordReputationEvent, resetReputation,
} from '../lib/reputation.js';
import { openStore } from '../lib/store.js';
import { runCli } from '../scripts/cli.js';

const execFileAsync = promisify(execFile);

async function git(cwd, ...args) {
  const { stdout } = await execFileAsync('git', args, { cwd });
  return stdout.trim();
}

async function waitUntil(pred, timeoutMs = 12000) {
  const deadline = Date.now() + timeoutMs;
  while (!(await pred())) {
    if (Date.now() > deadline) throw new Error('Timed out waiting for condition');
    await new Promise(r => setTimeout(r, 20));
  }
}

test('consensusCritiquePrompt anonymizes peer identities and rotates draft order deterministically', () => {
  const drafts = [
    { agent: 'anti', stance: 'approve', summary: 'Anti draft text', risks: ['r1'], recommendation: 'a' },
    { agent: 'claude', stance: 'concern', summary: 'Claude draft text', risks: ['r2'], recommendation: 'b' },
    { agent: 'codex', stance: 'block', summary: 'Codex draft text', risks: ['r3'], recommendation: 'c' },
  ];
  const promptForClaude = consensusCritiquePrompt({ preset: 'arch', peerDrafts: drafts, selfId: 'claude', isSkeptic: true });
  assert.doesNotMatch(promptForClaude, /안티|클로|코덱|\banti\b|\bclaude\b|\bcodex\b/u);
  assert.match(promptForClaude, /"participant": "본인 초안"/);
  assert.match(promptForClaude, /"participant": "참여자 A"/);
  assert.match(promptForClaude, /"participant": "참여자 B"/);
  assert.ok(promptForClaude.indexOf('Codex draft text') < promptForClaude.indexOf('Claude draft text'));

  const synth = parseConsensusSynthesis(JSON.stringify({
    conclusion: 'Adopted fix',
    actionItems: ['Patch race condition'],
    openConflicts: [],
    adoptedCritiqueAgents: ['claude', 'unknown-agent', 'claude'],
  }));
  assert.deepEqual(synth.adoptedCritiqueAgents, ['claude']);
});

test('critiqueAdopted anti-inflation ignores blind stance flips and rewards explicit adoptedCritiqueAgents', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-v3-inflate-'));
  t.after(() => rm(dataDir, { recursive: true, force: true }));
  const store = openStore(dataDir);
  let adoptList = [];

  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    async provider(id, opts) {
      if (opts.stage === 'consensus-draft') {
        return JSON.stringify({ stance: 'approve', summary: 'looks good', risks: ['edge'], recommendation: 'none' });
      }
      if (opts.stage === 'consensus-critique') {
        // anti flips stance blindly with generic filler tokens; claude raises specific token "csrf"
        return JSON.stringify({
          vote: id === 'codex' ? 'approve' : 'concern',
          confidence: 'medium',
          summary: id === 'anti' ? '확인 필요' : 'CSRF 검증 누락',
          critiques: id === 'anti' ? ['확인 추가 필요'] : ['CSRF 토큰 미검증'],
          conditions: [],
        });
      }
      if (opts.stage === 'consensus-synthesize') {
        return JSON.stringify({
          conclusion: 'CSRF 토큰 검증 추가 후 배포',
          actionItems: ['CSRF 미들웨어 추가'],
          openConflicts: [],
          adoptedCritiqueAgents: adoptList,
        });
      }
      return 'ok';
    },
  });

  const room = {
    id: 'r-inf', name: 'inf', workspace: dataDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'],
    models: { anti: { id: 'm-anti' }, claude: { id: 'm-claude' }, codex: { id: 'm-codex' } },
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  adoptList = ['claude'];
  collab.start(room, { text: '보안 검토', mode: 'consensus', preset: 'arch' });
  await waitUntil(() => !collab.isActive(room.id));

  assert.equal(getModelReputation(store.data, 'm-anti').events.critiqueAdopted, 0);
  assert.equal(getModelReputation(store.data, 'm-claude').events.critiqueAdopted, 1);
  assert.ok(room.messages.findLast(m => m.quorum)?.quorum?.decidedAt);
});

test('createTaskWorktree symlinks node_modules and commitWorktreeChanges preserves configured git author', async t => {
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-v3-wt-'));
  let wt = null;
  t.after(async () => {
    if (wt) await removeTaskWorktree(repoDir, wt.root, wt.branch).catch(() => {});
    await rm(repoDir, { recursive: true, force: true });
  });

  await git(repoDir, 'init', '-b', 'main');
  await git(repoDir, 'config', 'user.name', 'Repo Maintainer');
  await git(repoDir, 'config', 'user.email', 'maintainer@example.com');
  await writeFile(join(repoDir, '.gitignore'), 'node_modules/\n');
  await writeFile(join(repoDir, 'index.js'), 'export const a = 1;\n');
  await mkdir(join(repoDir, 'node_modules', 'pkg'), { recursive: true });
  await writeFile(join(repoDir, 'node_modules', 'pkg', 'index.js'), 'module.exports = 1;\n');
  await git(repoDir, 'add', '.');
  await git(repoDir, 'commit', '-m', 'init');

  wt = await createTaskWorktree(repoDir, 't1', { index: 2 });
  assert.equal(wt.portOffset, 4520);
  const linkStat = await lstat(join(wt.path, 'node_modules'));
  assert.equal(linkStat.isSymbolicLink(), true);

  await writeFile(join(wt.path, 'index.js'), 'export const a = 2;\n');
  const res = await commitWorktreeChanges(wt.path, 'feat: update index');
  assert.equal(res.committed, true);

  const author = await git(wt.root, 'log', '-1', '--format=%an <%ae>');
  assert.equal(author, 'Repo Maintainer <maintainer@example.com>');
});

test('reputation calibration, domain breakdown, decay, reset and HTTP telemetry endpoint work', async t => {
  const data = {};
  recordReputationEvent(data, 'm-high', 'humanRejected', { domain: 'arch', confidence: 'high' });
  recordReputationEvent(data, 'm-med', 'humanRejected', { domain: 'arch', confidence: 'medium' });
  const highRec = getModelReputation(data, 'm-high', { domain: 'arch' });
  const medRec = getModelReputation(data, 'm-med', { domain: 'arch' });
  assert.equal(highRec.score, -1.2);
  assert.equal(medRec.score, -0.8);
  assert.equal(highRec.domains.arch, -1.2);

  // Decay moves old weight closer to 1.0 than current timestamp
  const aged = getModelReputation(data, 'm-high', { now: Date.now() + 200 * 24 * 60 * 60 * 1000 });
  assert.ok(aged.weight > highRec.weight);

  resetReputation(data, 'm-high');
  assert.equal(getModelReputation(data, 'm-high').score, 0);
  assert.equal(getModelReputation(data, 'm-med').score, -0.8);

  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-v3-rep-http-'));
  const child = spawn(process.execPath, ['server.js'], {
    env: { ...process.env, PORT: '0', QUORUM_DATA_DIR: dataDir },
  });
  const exit = once(child, 'exit');
  t.after(async () => {
    child.kill('SIGTERM');
    await exit;
    await rm(dataDir, { recursive: true, force: true });
  });
  const [output] = await once(child.stdout, 'data');
  const base = output.toString().match(/http:\/\/127\.0\.0\.1:\d+/u)[0];

  const rep = await fetch(`${base}/api/reputation`).then(r => r.json());
  assert.equal(typeof rep.telemetry?.totalDecisions, 'number');
  assert.equal(typeof rep.telemetry?.fastPathRate, 'number');

  const quorumUiRes = await fetch(`${base}/quorum-ui.js`);
  assert.equal(quorumUiRes.status, 200);
  assert.match(quorumUiRes.headers.get('content-type') || '', /javascript/);

  const resetRes = await fetch(`${base}/api/reputation/reset`, {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ modelId: 'm-med' }),
  });
  assert.equal(resetRes.status, 200);
});

test('gitReviewDiff reads range/commit diffs while stripping .env hunks', async t => {
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-v3-diff-'));
  t.after(() => rm(repoDir, { recursive: true, force: true }));

  await git(repoDir, 'init', '-b', 'main');
  await git(repoDir, 'config', 'user.name', 'Owner');
  await git(repoDir, 'config', 'user.email', 'owner@example.com');
  await writeFile(join(repoDir, 'code.js'), 'export const v = 1;\n');
  await writeFile(join(repoDir, '.env'), 'KEY=old\n');
  await git(repoDir, 'add', '.');
  await git(repoDir, 'commit', '-m', 'c1');

  await writeFile(join(repoDir, 'code.js'), 'export const v = 2;\n');
  await writeFile(join(repoDir, '.env'), 'KEY=supersecret\n');
  await git(repoDir, 'add', '.');
  await git(repoDir, 'commit', '-m', 'c2');

  const rangeDiff = await gitReviewDiff(repoDir, 'HEAD~1..HEAD');
  assert.equal(rangeDiff.kind, 'range');
  assert.match(rangeDiff.content, /export const v = 2/);
  assert.doesNotMatch(rangeDiff.content, /supersecret/);
  assert.equal(await gitReviewDiff(repoDir, '--exec=evil'), null);
});

test('quorum CLI handles --help, doctor --json, and headless consensus exit codes', async t => {
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-v3-cli-'));
  t.after(() => rm(repoDir, { recursive: true, force: true }));

  const helpOut = [];
  const helpRes = await runCli(['--help'], { stdout: s => helpOut.push(s) });
  assert.equal(helpRes.code, 0);
  assert.match(helpOut.join('\n'), /Quorum Studio CLI/);

  const docRes = await runCli(['doctor', '--json'], {
    stdout: () => {},
    runDoctor: async () => ({ ok: true, summary: { installedProviders: 3, totalProviders: 3 } }),
  });
  assert.equal(docRes.code, 0);

  const okOut = [];
  const okCli = await runCli(['consensus', '--json', 'Should we ship?'], {
    workspace: repoDir,
    stdout: s => okOut.push(s),
    async provider(id, opts) {
      if (opts.stage === 'consensus-draft') return JSON.stringify({ stance: 'approve', summary: 'ok', risks: [], recommendation: 'ship' });
      if (opts.stage === 'consensus-synthesize') return JSON.stringify({ conclusion: 'Ship it', actionItems: ['Tag release'], openConflicts: [] });
      return 'ok';
    },
  });
  assert.equal(okCli.code, 0);
  assert.equal(JSON.parse(okOut.join('\n')).fastPath, true);

  const blockedCli = await runCli(['consensus', '--preset=redteam', 'Ship unsafe SQL?'], {
    workspace: repoDir,
    stdout: () => {},
    async provider(id, opts) {
      if (opts.stage === 'consensus-draft') return JSON.stringify({ stance: 'block', summary: 'SQLi', risks: ['SQLi'], recommendation: 'fix' });
      if (opts.stage === 'consensus-critique') return JSON.stringify({ vote: 'block', confidence: 'high', summary: 'SQLi block', critiques: ['SQLi'], conditions: [] });
      if (opts.stage === 'consensus-synthesize') return JSON.stringify({ conclusion: 'Blocked', actionItems: [], openConflicts: ['SQLi'] });
      return 'ok';
    },
  });
  assert.equal(blockedCli.code, 1);
  assert.equal(blockedCli.quorum.status, 'deadlock');
});

test('public/quorum-ui.js complies with strict CSP, server registers all ES modules, and renderComposer defines busy', async () => {
  const [quorumSrc, htmlSrc, appSrc, serverSrc] = await Promise.all([
    readFile(new URL('../public/quorum-ui.js', import.meta.url), 'utf8'),
    readFile(new URL('../public/index.html', import.meta.url), 'utf8'),
    readFile(new URL('../public/app.js', import.meta.url), 'utf8'),
    readFile(new URL('../server.js', import.meta.url), 'utf8'),
  ]);
  assert.doesNotMatch(quorumSrc, /\.style\.[a-zA-Z]+\s*=|setAttribute\(\s*['"]style['"]|\.style\.cssText|innerHTML\s*=/);
  assert.match(quorumSrc, /quorum-meter/);
  assert.match(quorumSrc, /ledger-details/);
  assert.match(quorumSrc, /window\.confirm/);
  assert.match(htmlSrc, /id="open-decisions"/);
  assert.match(htmlSrc, /id="open-reputation"/);
  assert.doesNotMatch(appSrc, /\$\('mode'\)\.value\s*=\s*['"]consensus['"]/);

  const importedModules = [...appSrc.matchAll(/from '\.\/([a-z0-9-]+\.js)'/giu)].map(m => m[1]);
  assert.ok(importedModules.includes('quorum-ui.js'));
  for (const mod of importedModules) {
    assert.ok(serverSrc.includes(`'/${mod}'`), `server.js must expose /${mod}`);
  }
  const rcStart = appSrc.indexOf('function renderComposer()');
  const rcBody = appSrc.slice(rcStart, appSrc.indexOf('\nfunction ', rcStart + 20));
  assert.match(rcBody, /const busy\s*=/, 'renderComposer must define busy before chip.disabled = busy');
});

test('extractReviewTarget parses PR numbers, git ranges, and commits from natural language safely', () => {
  assert.equal(extractReviewTarget('PR #42 보안 취약점 리뷰해 줘'), '#42');
  assert.equal(extractReviewTarget('이번에 main..HEAD 변경된 코드 리뷰해줘'), 'main..HEAD');
  assert.equal(extractReviewTarget('커밋 a1b2c3d 변경사항 검토'), 'a1b2c3d');
  assert.equal(extractReviewTarget('이슈 번호 1234567 확인해 줘'), '');
  assert.equal(extractReviewTarget('일반적인 구조 논의하자'), '');
  assert.equal(extractReviewTarget('확인 --exec=evil'), '');
});

test('ergonomics UI (jump-latest, verify presets, recent workspaces, drag-drop, quick actions) preserves strict CSP', async () => {
  const [htmlSrc, searchSrc, extrasSrc, appSrc] = await Promise.all([
    readFile(new URL('../public/index.html', import.meta.url), 'utf8'),
    readFile(new URL('../public/search-ui.js', import.meta.url), 'utf8'),
    readFile(new URL('../public/composer-extras.js', import.meta.url), 'utf8'),
    readFile(new URL('../public/app.js', import.meta.url), 'utf8'),
  ]);
  for (const src of [searchSrc, extrasSrc]) {
    assert.doesNotMatch(src, /\.style\.[a-zA-Z]+\s*=|setAttribute\(\s*['"]style['"]|\.style\.cssText|innerHTML\s*=/);
  }
  assert.match(htmlSrc, /id="chat-jump-latest"/);
  assert.match(htmlSrc, /data-verify-preset="npm test"/);
  assert.match(htmlSrc, /id="recent-workspaces"/);
  assert.match(extrasSrc, /is-drag-over/);
  assert.match(searchSrc, /getQuickActions/);
  assert.match(appSrc, /getQuickActions:/);
});

test('consensus parsers and verdict preserve 500-char actionItems, openConflicts, and vote summaries without ellipsis truncation', async () => {
  const { parseConsensusSynthesis, parseConsensusVote, computeQuorumVerdict } = await import('../lib/consensus.js');
  const longPath = '/Users/woody/beatoz/beatoz-cpg/apps/developer/src/lib/sandbox-doc-examples.ts#L120-L185';
  const longAction = ((`P0 · 결제 예제가 선택한 카탈로그 paymentMethodId를 POST 본문에 전달하도록 수정하고, 같은 네트워크·심볼의 후보가 둘 이상일 때와 단일 후보일 때의 동작 및 BPRN/dev 회귀 테스트를 모두 통과시킵니다. 참고 경로: ${longPath} — 끝까지 잘리지 않고 온전히 보존되어야 합니다.`).padEnd(520, ' 추가 검증.')).trim();
  const longConflict = ((`세 참여자 모두 머지에 반대했습니다. 미존재 결제 ID를 404로 바꿀지 현행 문서의 400 계약을 유지할지 기존 지갑·스토어 호출자 호환성을 확인한 뒤 최종 결정해야 하며, 참고 위치는 ${longPath} 입니다. 마지막 문장까지 보존됩니다.`).padEnd(520, ' 확인 필요.')).trim();
  const longSummary = ((`로컬 개발자 포털과 API 계약(${longPath})을 점검한 결과 결제수단 ID 누락과 UUID 형식 오류 500 응답을 우선 수정해야 합니다. 이 요약은 500자 안팎의 긴 설명에서도 말줄임표로 잘리지 않아야 합니다.`).padEnd(520, ' 계속 검증.')).trim();

  assert.ok(longAction.length >= 500 && longConflict.length >= 500 && longSummary.length >= 500);

  const voteParsed = parseConsensusVote(JSON.stringify({
    vote: 'block',
    confidence: 'high',
    summary: longSummary,
    critiques: [longConflict],
    conditions: [longAction],
  }));
  assert.equal(voteParsed.summary, longSummary);
  assert.equal(voteParsed.critiques[0], longConflict);
  assert.equal(voteParsed.conditions[0], longAction);

  const verdict = computeQuorumVerdict([{ agent: 'codex', modelId: 'gpt-5.4', weight: 1, ...voteParsed }]);
  assert.equal(verdict.votes[0].summary, longSummary);
  assert.equal(verdict.dissenters[0].reason, longSummary);
  assert.equal(verdict.critiques[0], longConflict);
  assert.equal(verdict.conditions[0], longAction);

  const synth = parseConsensusSynthesis(JSON.stringify({
    conclusion: longSummary,
    actionItems: [longAction],
    openConflicts: [longConflict],
    adoptedCritiqueAgents: ['codex'],
    brief: { goal: '', done: [], next: [], blocked: [] },
  }));
  assert.equal(synth.actionItems[0], longAction);
  assert.equal(synth.openConflicts[0], longConflict);
  assert.ok(!synth.actionItems[0].endsWith('…'));
  assert.ok(!verdict.votes[0].summary.endsWith('…'));
});
