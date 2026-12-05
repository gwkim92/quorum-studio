import assert from 'node:assert/strict';
import { execFile, spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { promisify } from 'node:util';
import {
  appendDecisionRecord, canFastPathConsensus, computeQuorumVerdict,
  consensusCritiquePrompt, pickSkepticAgent, verifyDecisionChain,
} from '../lib/consensus.js';
import { createCollaboration } from '../lib/collaboration.js';
import { snapshotProject, workspaceFingerprint } from '../lib/project-changes.js';
import {
  getModelReputation, listReputation, modelKeyOf,
  recordReputationEvent, weightFromScore,
} from '../lib/reputation.js';
import { openStore } from '../lib/store.js';

const execFileAsync = promisify(execFile);

async function git(cwd, ...args) {
  const { stdout } = await execFileAsync('git', args, { cwd });
  return stdout.trim();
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

test('dynamic model.id reputation tracks models independently of vendor and bounds weights to [0.50, 2.00]', () => {
  const data = {};
  assert.equal(modelKeyOf({ model: { id: 'Claude-Opus-4-6' }, agent: 'claude' }), 'claude-opus-4-6');
  const unknown = getModelReputation(data, 'gpt-5.4-mini');
  assert.equal(unknown.score, 0);
  assert.equal(unknown.weight, 1);

  recordReputationEvent(data, 'claude-opus-4-6', 'verifyPass');
  recordReputationEvent(data, 'claude-opus-4-6', 'escalationFix');
  recordReputationEvent(data, 'claude-haiku-3-5', 'verifyFail');
  recordReputationEvent(data, 'claude-haiku-3-5', 'rollback');

  const opus = getModelReputation(data, 'claude-opus-4-6');
  const haiku = getModelReputation(data, 'claude-haiku-3-5');
  assert.equal(opus.score, 2);
  assert.ok(opus.weight > 1 && opus.weight <= 2);
  assert.equal(haiku.score, -1.9);
  assert.ok(haiku.weight >= 0.5 && haiku.weight < 1);
  assert.notEqual(opus.weight, haiku.weight);

  for (let i = 0; i < 40; i += 1) {
    recordReputationEvent(data, 'claude-opus-4-6', 'humanAdopted');
    recordReputationEvent(data, 'claude-haiku-3-5', 'rollback');
  }
  assert.ok(getModelReputation(data, 'claude-opus-4-6').weight <= 2.0);
  assert.equal(getModelReputation(data, 'claude-haiku-3-5').weight, 0.5);
  assert.ok(weightFromScore(999) <= 2.0);
  assert.equal(weightFromScore(-999), 0.5);

  const ranked = listReputation(data);
  assert.equal(ranked[0].modelId, 'claude-opus-4-6');
  assert.equal(ranked.at(-1).modelId, 'claude-haiku-3-5');
});

test('canFastPathConsensus & pickSkepticAgent enforce Round 1 Fast-Path and Round 2 Designated Skeptic', () => {
  const cleanDrafts = [
    { agent: 'anti', stance: 'approve', summary: 'clean', risks: [] },
    { agent: 'claude', stance: 'approve', summary: 'clean', risks: [] },
    { agent: 'codex', stance: 'approve', summary: 'clean', risks: [] },
  ];
  assert.equal(canFastPathConsensus(cleanDrafts, { preset: 'general' }), true);
  assert.equal(canFastPathConsensus(cleanDrafts, { preset: 'review' }), true);
  assert.equal(canFastPathConsensus(cleanDrafts, { preset: 'redteam' }), false);

  const riskyDrafts = [
    { agent: 'anti', stance: 'approve', summary: 'ok', risks: ['race condition'] },
    { agent: 'claude', stance: 'approve', summary: 'ok', risks: [] },
  ];
  assert.equal(canFastPathConsensus(riskyDrafts, { preset: 'general' }), false);

  const skeptic = pickSkepticAgent(['anti', 'claude', 'codex'], cleanDrafts, { preset: 'arch', coordinator: 'codex' });
  assert.ok(['anti', 'claude', 'codex'].includes(skeptic));
  const prompt = consensusCritiquePrompt({
    preset: 'arch',
    peerDrafts: [{ agent: 'codex', name: '코덱', stance: 'approve', summary: 'ok', risks: [], recommendation: 'ship' }],
    selfId: skeptic,
    isSkeptic: true,
  });
  assert.match(prompt, /Skeptic/);
  assert.match(prompt, /반례|실패 시나리오/);
});

test('computeQuorumVerdict computes weighted 2/3 threshold accurately', () => {
  const highWeightPasses = computeQuorumVerdict([
    { agent: 'claude', modelId: 'claude-opus-4-6', weight: 1.8, vote: 'approve', confidence: 'high', summary: 'solid' },
    { agent: 'codex', modelId: 'gpt-5.4', weight: 1.5, vote: 'approve', confidence: 'high', summary: 'solid' },
    { agent: 'anti', modelId: 'gemini-2.5-flash', weight: 0.6, vote: 'concern', confidence: 'medium', summary: 'minor' },
  ], { preset: 'arch', skeptic: 'anti' });
  assert.equal(highWeightPasses.status, 'reached');
  assert.equal(highWeightPasses.statusLabel, '가중 정족수 합의');
  assert.equal(highWeightPasses.weights.totalWeight, 3.9);
  assert.equal(highWeightPasses.weights.approveWeight, 3.3);
  assert.equal(highWeightPasses.skeptic, 'anti');

  const lowWeightFailsThreshold = computeQuorumVerdict([
    { agent: 'claude', modelId: 'm1', weight: 0.5, vote: 'approve', confidence: 'high', summary: 'ok' },
    { agent: 'codex', modelId: 'm2', weight: 0.5, vote: 'approve', confidence: 'high', summary: 'ok' },
    { agent: 'anti', modelId: 'm3', weight: 2.0, vote: 'concern', confidence: 'high', summary: 'needs work' },
  ]);
  assert.equal(lowWeightFailsThreshold.status, 'conditional');
  assert.equal(lowWeightFailsThreshold.counts.approve, 2);
});

test('appendDecisionRecord builds SHA-256 chain and verifyDecisionChain detects tampering', () => {
  const room = { decisionChain: [] };
  const r1 = appendDecisionRecord(room, { preset: 'general', status: 'reached', conclusion: 'first' });
  const r2 = appendDecisionRecord(room, { preset: 'review', status: 'conditional', conclusion: 'second' });
  const r3 = appendDecisionRecord(room, { preset: 'arch', status: 'reached', conclusion: 'third' });

  assert.equal(r1.seq, 1);
  assert.equal(r1.prevHash, 'GENESIS');
  assert.equal(r2.seq, 2);
  assert.equal(r2.prevHash, r1.contentHash);
  assert.equal(r3.prevHash, r2.contentHash);
  assert.deepEqual(verifyDecisionChain(room.decisionChain), {
    valid: true,
    length: 3,
    brokenAt: null,
    latestHash: r3.contentHash,
  });

  room.decisionChain[1].conclusion = 'tampered';
  const tampered = verifyDecisionChain(room.decisionChain);
  assert.equal(tampered.valid, false);
  assert.equal(tampered.brokenAt, 1);
});

test('workspaceFingerprint tracks commits and dirty diffs while ignoring .env files', async t => {
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-fp-'));
  t.after(() => rm(repoDir, { recursive: true, force: true }));
  await initRepo(repoDir);

  const fp0 = await workspaceFingerprint(repoDir);
  assert.equal(fp0.isGit, true);
  assert.match(fp0.head, /^[0-9a-f]{40}$/u);
  assert.match(fp0.diffHash, /^[0-9a-f]{16}$/u);

  await writeFile(join(repoDir, '.env'), 'SECRET=1\n');
  const fpEnv = await workspaceFingerprint(repoDir);
  assert.equal(fpEnv.diffHash, fp0.diffHash);

  await writeFile(join(repoDir, 'app.js'), 'export const price = 200;\n');
  const fpDirty = await workspaceFingerprint(repoDir);
  assert.notEqual(fpDirty.diffHash, fp0.diffHash);

  await git(repoDir, 'add', 'app.js');
  await git(repoDir, 'commit', '-m', 'update price');
  const fp1 = await workspaceFingerprint(repoDir);
  assert.notEqual(fp1.head, fp0.head);
  assert.equal(fp1.diffHash, fp0.diffHash);
});

test('consensus v2 end-to-end runs Fast-Path, Skeptic Round 2, HITL override HTTP routes & rollback reputation', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-v2-data-'));
  const repoDir = await mkdtemp(join(tmpdir(), 'quorum-v2-repo-'));
  t.after(async () => {
    await rm(dataDir, { recursive: true, force: true });
    await rm(repoDir, { recursive: true, force: true });
  });

  await initRepo(repoDir);
  const store = openStore(dataDir);
  let draftMode = 'fast';
  const stageCalls = [];

  const collab = createCollaboration({
    store,
    emptyWorkspace: dataDir,
    publish: () => {},
    snapshot: snapshotProject,
    async provider(id, opts) {
      stageCalls.push({ id, stage: opts.stage, prompt: opts.prompt });
      if (opts.stage === 'consensus-draft') {
        if (draftMode === 'fast') {
          return JSON.stringify({ stance: 'approve', summary: `${id} ok`, risks: [], recommendation: 'ship' });
        }
        return JSON.stringify({
          stance: id === 'claude' ? 'concern' : 'approve',
          summary: `${id} found issue`,
          risks: ['edge case'],
          recommendation: 'add check',
        });
      }
      if (opts.stage === 'consensus-critique') {
        return JSON.stringify({
          vote: id === 'anti' ? 'concern' : 'approve',
          confidence: 'high',
          summary: `${id} vote`,
          critiques: ['missing guard'],
          conditions: ['add test'],
        });
      }
      if (opts.stage === 'consensus-synthesize') {
        return JSON.stringify({ conclusion: '합의 완료', actionItems: ['가드 추가'], openConflicts: [] });
      }
      return 'ok';
    },
  });

  const room = {
    id: 'r-v2', name: 'v2', workspace: repoDir, demo: false, coordinator: 'codex',
    enabledAgents: ['anti', 'claude', 'codex'],
    models: {
      anti: { id: 'gemini-2.5-pro' },
      claude: { id: 'claude-opus-4-6' },
      codex: { id: 'gpt-5.4' },
    },
    notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
  };
  store.data.rooms.push(room);

  // 1) Fast-Path 1-round consensus
  collab.start(room, { text: '단순 네이밍 확인', mode: 'consensus', preset: 'general' });
  await waitUntil(() => !collab.isActive(room.id));
  assert.equal(stageCalls.filter(c => c.stage === 'consensus-draft').length, 3);
  assert.equal(stageCalls.filter(c => c.stage === 'consensus-critique').length, 0);
  const fastVerdict = room.messages.findLast(m => m.quorum);
  assert.equal(fastVerdict.quorum.fastPath, true);
  assert.equal(fastVerdict.quorum.seq, 1);
  assert.ok(fastVerdict.quorum.contentHash);
  assert.ok(fastVerdict.quorum.gitHead);

  // 2) Round 2 Skeptic consensus
  draftMode = 'full';
  stageCalls.length = 0;
  collab.start(room, { text: '아키텍처 점검', mode: 'consensus', preset: 'arch' });
  await waitUntil(() => !collab.isActive(room.id));
  const critiques = stageCalls.filter(c => c.stage === 'consensus-critique');
  assert.equal(critiques.length, 3);
  assert.equal(critiques.filter(c => c.prompt.includes('Skeptic')).length, 1);

  const archVerdict = room.messages.findLast(m => m.quorum);
  assert.equal(archVerdict.quorum.fastPath, false);
  assert.equal(archVerdict.quorum.seq, 2);

  // 3) HITL decision + rollback reputation
  const out = collab.decideConsensus(room, {
    messageId: archVerdict.id,
    decision: 'adopt_with_work',
    note: '테스트 포함 반영',
  });
  assert.equal(out.quorum.humanDecision.decision, 'adopt_with_work');
  assert.equal(verifyDecisionChain(room.decisionChain).valid, true);
  assert.equal(room.decisionChain.length, 3);
  assert.throws(() => collab.decideConsensus(room, { messageId: archVerdict.id, decision: 'reject' }), /이미 사용자 최종 의결/);

  const beforeRollback = getModelReputation(store.data, 'gpt-5.4').score;
  room.tasks.push({ id: 't-rb', agent: 'codex', model: { id: 'gpt-5.4' } });
  collab.recordRollbackReputation(room, { taskIds: ['t-rb'] });
  assert.ok(getModelReputation(store.data, 'gpt-5.4').score < beforeRollback);
});

test('HTTP server exposes /api/reputation, /decisions, /consensus-decide and doctor --json reports environment', async t => {
  const dataDir = await mkdtemp(join(tmpdir(), 'quorum-v2-http-'));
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

  const repRes = await fetch(`${base}/api/reputation`);
  assert.equal(repRes.status, 200);
  const repJson = await repRes.json();
  assert.ok(Array.isArray(repJson.models));

  const consRes = await fetch(`${base}/api/rooms/demo/message`, {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ text: '/arch 마이크로서비스 분리 여부 검토', mode: 'auto' }),
  });
  assert.equal(consRes.status, 202);

  let roomData;
  await waitUntil(async () => {
    roomData = await fetch(`${base}/api/rooms/demo`).then(r => r.json());
    return roomData.run && !['running', 'stopping'].includes(roomData.run.status);
  });
  roomData = await fetch(`${base}/api/rooms/demo`).then(r => r.json());
  const verdict = roomData.messages.findLast(m => m.quorum);
  assert.ok(verdict?.quorum);

  const decRes = await fetch(`${base}/api/rooms/demo/decisions`);
  assert.equal(decRes.status, 200);
  const decJson = await decRes.json();
  assert.equal(decJson.verification.valid, true);
  assert.ok(decJson.records.length >= 1);

  const hitlRes = await fetch(`${base}/api/rooms/demo/consensus-decide`, {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ messageId: verdict.id, decision: 'adopt' }),
  });
  assert.equal(hitlRes.status, 200);
  const hitlJson = await hitlRes.json();
  assert.equal(hitlJson.quorum.humanDecision.decision, 'adopt');

  const dupRes = await fetch(`${base}/api/rooms/demo/consensus-decide`, {
    method: 'POST',
    headers: { origin: base, 'content-type': 'application/json' },
    body: JSON.stringify({ messageId: verdict.id, decision: 'reject' }),
  });
  assert.equal(dupRes.status, 409);

  const { stdout: doctorOut } = await execFileAsync(process.execPath, ['scripts/doctor.js', '--json']);
  const doc = JSON.parse(doctorOut);
  assert.equal(doc.checks.node.ok, true);
  assert.equal(doc.checks.git.ok, true);
  assert.ok(Array.isArray(doc.providers));
  assert.equal(doc.providers.length, 3);
});
