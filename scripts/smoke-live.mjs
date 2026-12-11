// 라이브 Quorum 서버(기본 http://127.0.0.1:4387)에 임시 Git 저장소와 임시 방을 만들어
// 실제 Codex·Claude 턴의 출력 포맷(JSON/태그 누수 없음)과 세션 재사용·아카이브 위생을 검증합니다.
import assert from 'node:assert/strict';
import { execFile, spawn } from 'node:child_process';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { mkdtemp, realpath, rm, writeFile } from 'node:fs/promises';
import { homedir, tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { setTimeout as wait } from 'node:timers/promises';
import { promisify } from 'node:util';
import { stripInternalTags, unwrapProtocolJson } from '../lib/collab-protocol.js';
import { mintCliToken, startedByQuorum } from '../lib/local-auth.js';

const execFileAsync = promisify(execFile);
const origin = (process.env.QUORUM_URL || 'http://127.0.0.1:4387').replace(/\/$/u, '');
// 로컬 /api/*는 화면 인증이 필요합니다. `quorum local-token`과 같은 방법으로 터미널 토큰을 새로 만들어 씁니다.
const repoRoot = fileURLToPath(new URL('..', import.meta.url));
function terminalToken() {
  if (startedByQuorum().refused) throw new Error('smoke-live: run this in your own terminal, not from inside Quorum.');
  return mintCliToken({ dataDir: resolve(process.env.QUORUM_DATA_DIR || process.env.HABLYU_DATA_DIR || join(repoRoot, '.data')) });
}
const localToken = process.env.QUORUM_LOCAL_TOKEN || terminalToken();

async function api(path, body) {
  const auth = localToken ? { 'x-quorum-auth': localToken } : {};
  const res = await fetch(origin + path, body === undefined ? { headers: auth } : {
    method: 'POST',
    headers: { Origin: origin, 'content-type': 'application/json', ...auth },
    body: JSON.stringify(body),
  });
  const data = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(`${path} -> HTTP ${res.status}: ${JSON.stringify(data)}`);
  return data;
}

async function sendAndSettle(roomId, mode, text, timeoutSec = 180) {
  const accepted = await api(`/api/rooms/${roomId}/message`, { mode, text });
  for (let i = 0; i < timeoutSec; i++) {
    await wait(1000);
    const current = await api(`/api/rooms/${roomId}`);
    if (!current.run || !['running', 'stopping'].includes(current.run.status)) {
      return current;
    }
  }
  throw new Error(`Timed out waiting for run ${accepted.runId}`);
}

async function queryCodexThreads() {
  const child = spawn('codex', ['app-server', '--listen', 'stdio://'], { stdio: ['pipe', 'pipe', 'pipe'] });
  let buf = '';
  let nextId = 1;
  const req = (method, params) => new Promise((resolve, reject) => {
    const id = nextId++;
    const onData = chunk => {
      buf += chunk.toString();
      for (let nl = buf.indexOf('\n'); nl >= 0; nl = buf.indexOf('\n')) {
        const line = buf.slice(0, nl).trim();
        buf = buf.slice(nl + 1);
        if (!line) continue;
        try {
          const msg = JSON.parse(line);
          if (msg.id === id) {
            child.stdout.off('data', onData);
            if (msg.error) reject(new Error(JSON.stringify(msg.error)));
            else resolve(msg.result);
          }
        } catch {}
      }
    };
    child.stdout.on('data', onData);
    child.stdin.write(JSON.stringify({ jsonrpc: '2.0', id, method, params }) + '\n');
  });

  try {
    await req('initialize', { clientInfo: { name: 'quorum-smoke', title: 'Quorum Smoke', version: '1.0' }, capabilities: { experimentalApi: true } });
    child.stdin.write(JSON.stringify({ jsonrpc: '2.0', method: 'initialized' }) + '\n');
    const active = await req('thread/list', { archived: false, limit: 100 });
    const archived = await req('thread/list', { archived: true, limit: 40 });
    return { active: active.data || [], archived: archived.data || [] };
  } finally {
    try { child.kill('SIGTERM'); } catch {}
  }
}

function assertCleanMessages(room, label) {
  const all = [
    ...(room.messages || []).filter(m => m.author !== 'user' && m.author !== 'system'),
    ...(room.tasks || []).flatMap(t => (t.messages || []).filter(m => m.author !== 'user' && m.author !== 'system')),
  ];
  for (const m of all) {
    const text = String(m.text || '');
    assert.equal(unwrapProtocolJson(text), text, `[${label}] raw protocol JSON leaked: ${text.slice(0, 120)}`);
    assert.equal(stripInternalTags(text), text, `[${label}] internal HABLYU_* tag leaked: ${text.slice(0, 120)}`);
    assert.doesNotMatch(text, /^\s*\{[\s\S]*"message"\s*:/u, `[${label}] JSON-like message leaked: ${text.slice(0, 120)}`);
  }
}

async function main() {
  const diag = await api('/api/diagnostics');
  assert.equal(diag.ok, true, 'diagnostics must be ok');
  const rooms = await api('/api/rooms');
  const busy = rooms.find(r => r.run?.status === 'running' || r.run?.status === 'stopping');
  if (busy) {
    throw new Error(`활성 실행 중인 방("${busy.name}")이 있어 스모크 검증을 중단합니다.`);
  }

  const beforeCodex = await queryCodexThreads();
  const baseActiveIds = new Set(beforeCodex.active.map(t => t.id));
  console.log(`[1/5] Baseline: active Codex threads=${beforeCodex.active.length}, server version=${diag.version}`);

  const rawDir = await mkdtemp(join(tmpdir(), 'quorum-smoke-'));
  const workDir = await realpath(rawDir);
  let roomId = '';

  try {
    await execFileAsync('git', ['init', '-q'], { cwd: workDir });
    await execFileAsync('git', ['config', 'user.name', 'Smoke'], { cwd: workDir });
    await execFileAsync('git', ['config', 'user.email', 'smoke@example.com'], { cwd: workDir });
    await writeFile(join(workDir, 'README.md'), '# Quorum Live Smoke\n', 'utf8');
    await execFileAsync('git', ['add', 'README.md'], { cwd: workDir });
    await execFileAsync('git', ['commit', '-q', '-m', 'init'], { cwd: workDir });

    const created = await api('/api/rooms', { name: '[Smoke] 실전 검증', workspace: workDir, coordinator: 'codex' });
    roomId = created.id;
    await api(`/api/rooms/${roomId}/settings`, {
      name: '[Smoke] 실전 검증',
      notes: '',
      coordinator: 'codex',
      enabledAgents: ['codex', 'claude'],
    });
    console.log(`[2/5] Created isolated smoke room=${roomId} workspace=${workDir}`);

    // 1. Codex auto -> work 1차
    let r = await sendAndSettle(roomId, 'auto', 'README.md 마지막 줄에 "verified: 1" 한 줄을 추가하는 작업을 진행해 줘.');
    assertCleanMessages(r, 'step1-codex-auto-work');
    let codexTasks = (r.tasks || []).filter(t => t.agent === 'codex');
    if (!codexTasks.length) {
      // 모델이 answer/plan 등을 선택했으면 명시 work 1차로 task 생성 보장
      r = await sendAndSettle(roomId, 'work', '@코덱 README.md 첫 줄을 그대로 읽어서 보고해. 파일 수정은 하지 마.');
      assertCleanMessages(r, 'step1b-codex-work');
      codexTasks = (r.tasks || []).filter(t => t.agent === 'codex');
    }
    assert.ok(codexTasks.length >= 1, 'Codex task 1 must exist');
    assert.ok(codexTasks[0].session, 'Codex task 1 must have a session id');
    console.log(`[3/5] Codex 1st task done: session=${codexTasks[0].session}`);

    // 2. Codex work 2차 (세션 재사용 확인)
    r = await sendAndSettle(roomId, 'work', '@코덱 이 폴더의 파일 개수만 읽어서 한국어로 답해. 파일 수정은 하지 마.');
    assertCleanMessages(r, 'step2-codex-work-2');
    codexTasks = (r.tasks || []).filter(t => t.agent === 'codex');
    assert.ok(codexTasks.length >= 2, 'Codex task 2 must exist');
    assert.equal(codexTasks[1].session, codexTasks[0].session, 'Codex 2nd task must reuse 1st task session');
    console.log(`      Codex 2nd task reused session=${codexTasks[1].session}`);

    // 3. Claude work 1차 + 2차
    r = await sendAndSettle(roomId, 'work', '@클로 README.md 첫 줄을 그대로 읽어서 답해. 파일 수정은 하지 마.');
    assertCleanMessages(r, 'step3-claude-work-1');
    r = await sendAndSettle(roomId, 'work', '@클로 이 폴더 파일 목록만 간단히 답해. 파일 수정은 하지 마.');
    assertCleanMessages(r, 'step3-claude-work-2');
    const claudeTasks = (r.tasks || []).filter(t => t.agent === 'claude');
    assert.equal(claudeTasks.length, 2, 'Two Claude tasks must exist');
    assert.ok(claudeTasks[0].session, 'Claude task 1 must have a session id');
    assert.equal(claudeTasks[1].session, claudeTasks[0].session, 'Claude 2nd task must reuse 1st task session');

    const encodedDir = workDir.replace(/[^a-zA-Z0-9]/gu, '-');
    const claudeProjDir = join(homedir(), '.claude', 'projects', encodedDir);
    assert.ok(existsSync(claudeProjDir), `Claude project dir must exist: ${claudeProjDir}`);
    const jsonlFiles = readdirSync(claudeProjDir).filter(f => f.endsWith('.jsonl'));
    assert.equal(jsonlFiles.length, 1, `Expected 1 Claude JSONL file, got ${jsonlFiles.length}`);
    const firstUserLine = readFileSync(join(claudeProjDir, jsonlFiles[0]), 'utf8')
      .split('\n')
      .filter(Boolean)
      .map(l => { try { return JSON.parse(l); } catch { return null; } })
      .find(j => j?.type === 'user');
    const userPreview = typeof firstUserLine?.message?.content === 'string'
      ? firstUserLine.message.content
      : JSON.stringify(firstUserLine?.message?.content || '');
    assert.equal(userPreview.includes('당신은 개인용 합류 채팅의 참여자'), false, 'Claude JSONL must not have role boilerplate in user prompt');
    console.log(`[4/5] Claude reused session=${claudeTasks[0].session}, JSONL files=1, clean user prompt`);

    // 4. Codex 사이드바 위생 검증
    const afterCodex = await queryCodexThreads();
    const newActive = afterCodex.active.filter(t => !baseActiveIds.has(t.id) || (t.cwd || '').includes(workDir));
    assert.equal(newActive.length, 0, `Codex active sidebar gained threads: ${JSON.stringify(newActive.map(t => t.id))}`);
    const testThreadIds = new Set([r.sessions?.codex, codexTasks[0].session].filter(Boolean));
    const archivedTestThreads = afterCodex.archived.filter(t => testThreadIds.has(t.id) || (t.cwd || '').includes(workDir));
    assert.ok(archivedTestThreads.length >= 1, 'Archived test threads must appear in archived list');
    for (const t of archivedTestThreads) {
      assert.match(String(t.name || ''), /^\[Quorum\]/u, `Expected [Quorum] thread name, got ${t.name}`);
      assert.equal(String(t.preview || '').includes('당신은 개인용 합류 채팅의 참여자'), false, 'Codex preview must not contain role boilerplate');
    }
    console.log(`[5/5] Codex sidebar clean: active delta=0 (${afterCodex.active.length}), archived=${archivedTestThreads.length} named "[Quorum]..."`);
  } finally {
    if (roomId) {
      await api(`/api/rooms/${roomId}/delete`, {}).catch(err => console.error('cleanup delete room:', err.message));
    }
    await rm(workDir, { recursive: true, force: true }).catch(() => {});
    const encodedDir = workDir.replace(/[^a-zA-Z0-9]/gu, '-');
    await rm(join(homedir(), '.claude', 'projects', encodedDir), { recursive: true, force: true }).catch(() => {});
  }
}

main().then(() => {
  console.log('LIVE SMOKE PASS');
}).catch(err => {
  console.error('LIVE SMOKE FAIL:', err);
  process.exitCode = 1;
});
