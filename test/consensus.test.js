import assert from 'node:assert/strict';
import { execFile, spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { promisify } from 'node:util';
import {
  computeQuorumVerdict, formatConsensusMarkdown, matchConsensusSlash,
  parseConsensusDraft, parseConsensusSynthesis, parseConsensusVote,
} from '../lib/consensus.js';
import { createCollaboration } from '../lib/collaboration.js';
import { snapshotProject } from '../lib/project-changes.js';
import { openStore } from '../lib/store.js';

const execFileAsync = promisify(execFile);

async function git(cwd, ...args) {
  const { stdout } = await execFileAsync('git', args, { cwd });
  return stdout;
}

async function initRepo(dir) {
  await git(dir, 'init', '-b', 'main');
  await git(dir, 'config', 'user.name', 'Repo Owner');
  await git(dir, 'config', 'user.email', 'owner@example.com');
  await writeFile(join(dir, 'app.js'), 'export const price = 100;\n');
  await git(dir, 'add', '.');
  await git(dir, 'commit', '-m', 'init');
}

async function waitUntil(pred, timeoutMs = 12000) {
  const deadline = Date.now() + timeoutMs;
  while (!(await pred())) {
    if (Date.now() > deadline) throw new Error('Timed out waiting for condition');
    await new Promise(r => setTimeout(r, 20));
  }
}

test('computeQuorumVerdict enforces unanimous, quorum, conditional, and deadlock rules deterministically', () => {
  const unanimous = computeQuorumVerdict([
    { agent: 'anti', vote: 'approve', confidence: 'high', summary: 'ok', critiques: [], conditions: [] },
    { agent: 'claude', vote: 'approve', confidence: 'high', summary: 'ok', critiques: [], conditions: [] },
    { agent: 'codex', vote: 'approve', confidence: 'medium', summary: 'ok', critiques: [], conditions: [] },
  ], { preset: 'review' });
  assert.equal(unanimous.status, 'reached');
  assert.equal(unanimous.statusLabel, '만장일치 합의');
  assert.equal(unanimous.threshold, 2);
  assert.equal(unanimous.counts.approve, 3);

  const quorum2of3 = computeQuorumVerdict([
    { agent: 'anti', vote: 'concern', confidence: 'medium', summary: 'UI 점검 필요', critiques: [], conditions: ['모바일 확인'] },
    { agent: 'claude', vote: 'approve', confidence: 'high', summary: '안전함', critiques: [], conditions: [] },
    { agent: 'codex', vote: 'approve', confidence: 'high', summary: '테스트 통과', critiques: [], conditions: [] },
  ]);
  assert.equal(quorum2of3.status, 'reached');
  assert.equal(quorum2of3.statusLabel, '정족수 합의');
  assert.deepEqual(quorum2of3.conditions, ['모바일 확인']);
  assert.equal(quorum2of3.dissenters.length, 1);

  const condWithBlock = computeQuorumVerdict([
    { agent: 'anti', vote: 'block', confidence: 'high', summary: '레이아웃 깨짐', critiques: ['overflow'], conditions: [] },
    { agent: 'claude', vote: 'approve', confidence: 'high', summary: '로직 정상', critiques: [], conditions: [] },
    { agent: 'codex', vote: 'approve', confidence: 'high', summary: '테스트 정상', critiques: [], conditions: [] },
  ]);
  assert.equal(condWithBlock.status, 'conditional');
  assert.equal(condWithBlock.statusLabel, '조건부 합의 · 반대 의견 존재');

  const deadlock = computeQuorumVerdict([
    { agent: 'anti', vote: 'block', confidence: 'high', summary: 'XSS', critiques: ['XSS'], conditions: [] },
    { agent: 'claude', vote: 'concern', confidence: 'high', summary: '입력 검증 보완', critiques: [], conditions: ['sanitize'] },
    { agent: 'codex', vote: 'approve', confidence: 'medium', summary: '나머지 양호', critiques: [], conditions: [] },
  ]);
  assert.equal(deadlock.status, 'deadlock');
  assert.equal(deadlock.statusLabel, '합의 불성립 · 차단');

  const empty = computeQuorumVerdict([]);
  assert.equal(empty.status, 'deadlock');
  assert.equal(empty.statusLabel, '판정 불가');
});

test('consensus parsers handle strict JSON, fenced JSON, free-form text, and slash commands', () => {
  const fencedDraft = parseConsensusDraft('```json\n{"stance":"concern","summary":"주의 필요","risks":["레이스"],"recommendation":"락 추가"}\n```');
  assert.equal(fencedDraft.stance, 'concern');
  assert.deepEqual(fencedDraft.risks, ['레이스']);
  assert.equal(fencedDraft.structured, true);

  const freeVote = parseConsensusVote('보안상 치명적 결함이 발견되어 반대(block)합니다.');
  assert.equal(freeVote.vote, 'block');
  assert.equal(freeVote.structured, false);

  const synth = parseConsensusSynthesis(JSON.stringify({
    conclusion: '보안 수정 후 머지',
    actionItems: ['입력 검증 추가'],
    openConflicts: ['안티: 반대'],
  }));
  assert.equal(synth.conclusion, '보안 수정 후 머지');
  assert.deepEqual(synth.actionItems, ['입력 검증 추가']);

  const revEmpty = matchConsensusSlash('/review');
  assert.equal(revEmpty.preset, 'review');
  assert.match(revEmpty.bodyText, /Git Diff/);

  const red = matchConsensusSlash('/redteam 무료 플랜 남용 방어');
  assert.equal(red.preset, 'redteam');
  assert.equal(red.bodyText, '무료 플랜 남용 방어');
  assert.equal(matchConsensusSlash('/unknown foo'), null);
});

test('collaboration mode=consensus executes blind draft, adversarial critique with Git diff, deterministic verdict card, and artifact', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-cons-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-cons-repo-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });

  await initRepo(repoDir);
  await writeFile(join(repoDir, 'app.js'), 'export const price = -5;\n');

  const store = openStore(dataDir);
  const calls = [];

  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    async provider(id, opts) {
      calls.push({ id, stage: opts.stage, prompt: opts.prompt });
      if (opts.stage === 'consensus-draft') {
        assert.match(opts.prompt, /-5/, 'review preset injects dirty Git diff');
        assert.doesNotMatch(opts.prompt, /참여자 1단계 초안/, 'Round 1 stays blind');
        return JSON.stringify({
          stance: id === 'claude' ? 'block' : 'concern',
          summary: `${id} 1차 진단: 음수 가격 허용 위험`,
          risks: ['음수 가격 입력 가능'],
          recommendation: 'price > 0 검증 추가',
        });
      }
      if (opts.stage === 'consensus-critique') {
        assert.match(opts.prompt, /좋은 의견입니다.*금지/);
        assert.match(opts.prompt, /음수 가격 허용 위험/);
        return JSON.stringify({
          vote: id === 'anti' ? 'approve' : id === 'claude' ? 'block' : 'approve',
          confidence: 'high',
          summary: id === 'claude' ? '가드 없이 머지 불가' : '조건 반영하면 머지 가능',
          critiques: ['양수 경계 체크 누락'],
          conditions: ['price <= 0 예외 처리'],
        });
      }
      if (opts.stage === 'consensus-synthesize') {
        assert.match(opts.prompt, /조건부 합의 · 반대 의견 존재/);
        return JSON.stringify({
          conclusion: '조건부 합의: claude가 제기한 음수 가격 가드를 추가한 뒤 머지하세요.',
          actionItems: ['app.js에 price > 0 검증 추가', '단위 테스트 추가'],
          openConflicts: ['클로: 가드 추가 전까지 차단'],
        });
      }
      return 'ok';
    },
  });

  const room = {
    id: 'r-cons', name: 'cons', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'],
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  collab.start(room, { text: 'app.js 변경 리뷰', mode: 'consensus', preset: 'review' });
  await waitUntil(() => !collab.isActive(room.id));

  assert.equal(calls.filter(c => c.stage === 'consensus-draft').length, 3);
  assert.equal(calls.filter(c => c.stage === 'consensus-critique').length, 3);
  assert.equal(calls.filter(c => c.stage === 'consensus-synthesize').length, 1);

  const verdictMsg = room.messages.findLast(m => m.author === 'codex' && !m.opinion);
  assert.ok(verdictMsg?.quorum);
  assert.equal(verdictMsg.coordinator, true);
  assert.equal(verdictMsg.quorum.status, 'conditional');
  assert.equal(verdictMsg.quorum.counts.approve, 2);
  assert.equal(verdictMsg.quorum.counts.block, 1);
  assert.equal(verdictMsg.quorum.votes.length, 3);
  assert.deepEqual(verdictMsg.quorum.actionItems, ['app.js에 price > 0 검증 추가', '단위 테스트 추가']);

  // Round 1 + Round 2 raw outputs collapsed as opinion messages
  const opinionMsgs = room.messages.filter(m => m.opinion && m.relayed);
  assert.equal(opinionMsgs.length, 6);

  // Artifact saved cleanly
  const artifact = room.artifacts.find(a => a.kind === 'consensus');
  assert.ok(artifact);
  assert.match(artifact.content, /조건부 합의/);
  assert.match(formatConsensusMarkdown(verdictMsg.quorum), /권장 실행 항목/);
});

test('HTTP server exposes consensus commands in /memory and executes /redteam & demo consensus runs', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-cons-http-'));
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

  const mem = await fetch(`${base}/api/rooms/demo/memory`).then(r => r.json());
  const cmdNames = mem.commands.map(c => c.name);
  assert.ok(cmdNames.includes('review'));
  assert.ok(cmdNames.includes('arch'));
  assert.ok(cmdNames.includes('redteam'));
  assert.ok(cmdNames.includes('consensus'));

  // Demo room executes /redteam slash command through full 3-stage consensus pipeline
  const postRes = await fetch(`${base}/api/rooms/demo/message`, {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ text: '/redteam 신규 결제 오픈 플로우', mode: 'auto' }),
  });
  assert.equal(postRes.status, 202);
  const accepted = await postRes.json();
  assert.equal(accepted.mode, 'consensus');
  assert.equal(accepted.preset, 'redteam');

  let roomData;
  await waitUntil(async () => {
    roomData = await fetch(`${base}/api/rooms/demo`).then(r => r.json());
    return roomData.run && !['running', 'stopping'].includes(roomData.run.status);
  });
  // Refresh latest room state once finished
  roomData = await fetch(`${base}/api/rooms/demo`).then(r => r.json());
  const cardMsg = roomData.messages.findLast(m => m.quorum);
  assert.ok(cardMsg?.quorum);
  assert.equal(cardMsg.quorum.preset, 'redteam');
  assert.equal(cardMsg.quorum.status, 'reached');
  assert.equal(cardMsg.quorum.counts.approve, 2);
  assert.equal(cardMsg.quorum.counts.concern, 1);
});
