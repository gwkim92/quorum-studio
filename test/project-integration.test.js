// Exercise the shipped HTTP routes, real store, scheduler and CLI adapter.
// The provider is a local fixture. No login, existing port or user store.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { mkdir, mkdtemp, realpath, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { setTimeout as wait } from 'node:timers/promises';
import { projectMediaFile } from '../public/markdown-text.js';
import { portableProject } from '../public/project-board.js';
import { passedVerification } from './fixtures/verification.js';

async function fixture(t, messages = []) {
  const root = await realpath(await mkdtemp(join(tmpdir(), 'quorum-project-integration-')));
  const workspace = join(root, 'source'), other = join(root, 'copy'), data = join(root, 'store');
  const cli = join(root, 'mock-claude');
  let server, exit, base;
  async function stop() {
    if (server?.exitCode === null && !server.signalCode) server.kill('SIGTERM');
    await exit;
  }
  t.after(async () => {
    await stop();
    await rm(root, { recursive: true, force: true });
  });
  for (const dir of [workspace, other, data]) await mkdir(dir);
  await writeFile(cli, `#!/usr/bin/env node
if (process.argv.includes('--version')) { console.log('2.1.327'); process.exit(0); }
if (process.argv.includes('auth')) { console.log('{"loggedIn":true}'); process.exit(0); }
if (process.argv.includes('obsolete-session')) process.exit(1);
console.log(JSON.stringify({type:'system',subtype:'init',session_id:'fresh-session',model:'fixture-v2'}));
console.log(JSON.stringify({type:'result',session_id:'fresh-session',result:${JSON.stringify(passedVerification('proof', 'proof.txt 내용과 수치 검토 완료'))}}));
`, { mode: 0o700 });
  const room = id => ({ id, name: id, workspace, sessions: {}, enabledAgents: ['claude'], coordinator: 'claude',
    messages: [], tasks: [], run: null, autoReview: false, autoSessionMemory: true });
  const step = (id, status, dependsOn) => ({ id, stepId: id, title: id, workflowId: 'prior', status, dependsOn,
    agent: 'codex', request: '보고서 정리', instruction: '원본 검토', attempts: 1, messages: [], projectRevision: 1 });
  const source = { ...room('source'), messages, outputFiles: ['proof.txt'],
    run: { id: 'old', workflowId: 'prior', status: 'stopped', mode: 'work', projectRevision: 1 },
    tasks: [step('prepare', 'done', []), { ...step('write', 'blocked', ['prepare']), blockedReason: 'external', session: 'obsolete-session' }] };
  const analysis = { ...room('analysis'), plan: { id: 'analysis-plan', status: 'pending', workspace,
    request: '분석 결과 작성', tasks: [{ id: 'step', agent: 'claude', title: '분석', instruction: '원본 수치 분석' }] } };
  const rooms = [source, analysis, room('report'), { ...room('copy'), workspace: other }];
  // Pre-upgrade rooms.json, with no project graph, follow-ups or brief.
  await writeFile(join(data, 'rooms.json'), JSON.stringify({ rooms, nextId: 5 }));
  for (const dir of [workspace, other]) await writeFile(join(dir, 'proof.txt'), 'verified');
  async function start() {
    server = spawn(process.execPath, ['server.js'], {
      env: { ...process.env, HOME: root, PORT: '0', QUORUM_DATA_DIR: data, HABLYU_DATA_DIR: data,
        QUORUM_AUTH_DIR: join(root, 'auth'), QUORUM_LOCAL_AUTH_DIALOG: '0', QUORUM_NO_AUTOMATIONS: '0',
        CLAUDE_BIN: cli, CODEX_BIN: join(root, 'no-codex'), AGY_BIN: join(root, 'no-agy') },
      stdio: ['ignore', 'pipe', 'inherit'],
    });
    exit = once(server, 'exit');
    const [out] = await Promise.race([once(server.stdout, 'data', { signal: AbortSignal.timeout(15000) }), exit]);
    base = String(out).match(/http:\/\/127\.0\.0\.1:\d+/u)?.[0];
    assert.ok(base, 'isolated server did not start');
  }
  async function api(path, body, status = 200) {
    const response = await fetch(base + '/api/' + path, body === undefined ? {} : {
      method: 'POST', headers: { origin: base, 'content-type': 'application/json' }, body: JSON.stringify(body),
    });
    const value = await response.json();
    assert.equal(response.status, status, path + ' ' + JSON.stringify(value.error));
    return value;
  }
  const board = (id = 'source') => api('projects/board?roomId=' + id);
  const post = (roomId, action, input = {}, status) => api('projects/' + action, { roomId, ...input }, status);
  async function connect(id, parent) {
    const { coordination } = await board(id);
    await post(id, 'coordination', { version: coordination.version, protectOutputs: true, prerequisites: [parent] });
  }
  async function book(id, trigger = 'ready') {
    const view = await post(id, 'followup-preview');
    return post(id, 'followup-schedule', { trigger, key: view.key,
      ...(view.plan ? { approvePlan: true } : { text: '@클로 보고서를 작성해 줘' }) }, 201);
  }
  await start();
  return { workspace, other, api, post, board, connect, book, get:(path,opts) => fetch(base + '/api/' + path,opts), restart: async () => { await stop(); await start(); } };
}

async function untilDone(api, id) {
  const deadline = Date.now() + 30000;
  let result;
  do {
    result = await api('rooms/' + id);
    if (result.run && !['running','stopping'].includes(result.run.status)) break;
    await wait(150);
  } while (Date.now() < deadline);
  assert.equal(result.run?.status, 'done', id + ' ' + result.run?.stage);
  return result;
}

test('기존 세션에서 담당자 교체 → 결과물 검증 → 두 후속 세션 → 인수인계 → 재시작', { timeout: 90000 }, async t => {
  const { workspace, other, api, post, board, connect, book, restart } = await fixture(t);
  await post('source', 'brief', { workspace, revision: 0, goal: '보고서', decisions: '', criteria: '수치 확인' });
  await connect('analysis', 'source');
  const oldVersion = (await board()).coordination.version;
  await connect('report', 'analysis');
  const a = await book('analysis');
  const b = await book('report');
  const original = await board();
  const document = portableProject(original);
  assert.doesNotMatch(JSON.stringify(document), /obsolete-session|followup|prerequisites|보고서를 작성해 줘/);
  assert.equal(original.rooms.find(r => r.id === 'source').unfinished.length, 1);
  const preview = await post('source', 'recovery', { workflowId: 'prior' });
  await post('source', 'resume', { workflowId: 'prior', key: preview.key,
    assignments: [{ id: 'write', agent: 'claude', fresh: true }] }, 202);
  const first = await untilDone(api, 'source');
  assert.equal(first.tasks[0].attempts, 1);
  assert.equal(first.tasks[1].transfers[0].from, 'codex');
  assert.equal(first.tasks[1].agent, 'claude');
  assert.ok(first.run.quality.files[0].sha256);
  const second = await untilDone(api, 'analysis');
  const last = await untilDone(api, 'report');
  assert.equal(second.plan.executionId, second.run.id);
  for (const [current, previous, job] of [[second, first, a], [last, second, b]]) {
    assert.equal(current.run.followupId, job.id);
    assert.equal(current.run.projectRevision, 1);
    assert.deepEqual(current.run.inputRuns, [{ id: previous.id, runId: previous.run.id }]);
    assert.equal(current.history.filter(r => r.followupId === job.id).length, 1);
  }
  const version = (await board()).coordination.version;
  await post('report', 'readiness', { workspace, version: oldVersion }, 409);
  assert.equal((await post('report', 'readiness', { workspace, version })).count, 1);
  const transfer = { workspace: other, document, sourceIndex: document.rooms.findIndex(r => r.name === 'source') };
  const imported = await post('copy', 'transfer-preview', transfer);
  await post('copy', 'transfer-plan', { ...transfer, fields: ['criteria'], key: imported.key,
    assignments: imported.tasks.map(s => s.agent) }, 201);
  const copy = await api('rooms/copy');
  assert.equal(copy.run, null);
  assert.equal(copy.plan.status, 'pending');
  assert.equal((await board('copy')).brief.criteria, '수치 확인');
  const waiting = await book('report', 'next');
  await restart();
  const restored = await board();
  const held = restored.rooms.find(r => r.id === 'report').followup;
  assert.equal(held.id, waiting.id);
  assert.equal(held.status, 'held');
  assert.equal(restored.brief.revision, 1);
  assert.equal((await api('rooms/report')).run.id, last.run.id);
  assert.equal((await api('rooms/copy')).plan.id, copy.plan.id);
  const recheck = await post('report', 'followup-preview');
  assert.equal(recheck.trigger, 'next');
  assert.match(recheck.draft, /보고서를 작성/);
  await post('report', 'followup-cancel', { id: held.id });
  await writeFile(join(workspace, 'proof.txt'), 'changed');
  await post('report', 'readiness', { workspace }, 409);
});

test('세션 메시지 전달, 수락, 자동 회신 및 재시작 후 협의 이력', {timeout:60000}, async t => {
  const { api, get, restart, workspace } = await fixture(t);
  const png = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/w8AAwMCAO+jRZkAAAAASUVORK5CYII=', 'base64');
  await writeFile(join(workspace,'preview.png'),png);
  const preview = await get('rooms/source/mail?preview=preview.png');
  assert.equal(preview.headers.get('content-type'),'image/png');
  assert.deepEqual(Buffer.from(await preview.arrayBuffer()),png);
  const uploaded = await api('rooms/source/attachments',{name:'썸네일.png',mimeType:'image/png',dataBase64:png.toString('base64')},201);
  const box = id => api('rooms/' + id + '/mail');
  const post = (id, body, status) => api('rooms/' + id + '/mail', body, status);
  const q = { action:'send', to:'report', kind:'question', text:'수치를 검토해 주세요.', paths:['proof.txt'] };
  await post('source', {...q,to:'copy'},400);
  await post('source', {...q,to:'source'},400);
  await post('source', {...q,paths:['../proof.txt']},400);
  const sent = await post('source', {...q,uploads:[uploaded]});
  assert.equal(sent.state,'waiting');
  const thread = (await box('report')).threads[0];
  assert.equal(thread.unread,'report');
  assert.equal(thread.posts[0].files[0].bytes,8);
  const image = thread.posts[0].files[1];
  assert.equal(image.mime,'image/png');
  const inline = await get('rooms/report/mail/'+image.id+'?inline=1');
  assert.equal(inline.headers.get('content-type'),'image/png');
  assert.deepEqual(Buffer.from(await inline.arrayBuffer()),png);
  assert.equal((await get('rooms/copy/mail/'+image.id+'?inline=1')).status,404);
  await writeFile(join(workspace,'proof.txt'),'changed');
  assert.equal((await box('copy')).threads.length,0);
  await post('copy',{action:'run',...sent,mode:'discuss'},404);
  await post('report',{action:'run',...sent,mode:'work'},409);
  await post('report',{action:'run',...sent,mode:'discuss'});
  await post('report',{action:'run',...sent,mode:'discuss'},409);
  const r = await untilDone(api,'report');
  assert.equal(r.run.mailId,sent.id);
  assert.equal(r.run.mode,'discuss');
  const answered = (await box('source')).threads[0];
  assert.equal(answered.state,'replied');
  assert.equal(answered.posts.length,2);
  assert.equal(answered.posts[1].auto,true);
  assert.match(answered.posts[1].text,/검토 완료/u);
  assert.equal((await api('rooms/source')).mailVersion,answered.rev);
  const receipts = await api('rooms/source/mail?feed=1');
  assert.equal(receipts.at(-1).text,answered.posts[1].text);
  assert.equal(receipts.at(-1).status,'회신 도착');
  assert.equal((await api('rooms/source')).run.id,'old');
  await post('source',{action:'read',id:sent.id,postId:answered.posts[1].id});
  const task = await post('source',{action:'send',id:sent.id,rev:answered.rev,kind:'task',text:'검토 결과를 정리해 주세요.'});
  await post('report',{action:'run',...task,mode:'work'});
  await untilDone(api,'report');
  await restart();
  const done = (await box('source')).threads[0];
  assert.equal(done.posts.length,4);
  assert.deepEqual(done.calls.map(c=>[c.fromName,c.toName,c.mode,c.outcome]),
    [['source','report','discuss','done'],['source','report','work','done']]);
  assert.equal(done.state,'replied');
  assert.equal(done.unread,'source');
  await post('source',{action:'close',id:done.id,rev:done.rev});
  assert.equal((await box('report')).threads[0].state,'closed');
});

test('기존 답변 영상 재생·탐색·다운로드 및 세션 전달에 같은 영상 사본을 사용한다', async t => {
  const {get,api,workspace,restart} = await fixture(t,[{id:'reply',runId:'old',author:'codex',text:'[전투 영상](raid.mp4)'}]);
  const data = Buffer.from('000000206674797069736f6d0000020069736f6d69736f32617663316d703431','hex');
  await writeFile(join(workspace,'raid.mp4'),data);
  const file = await projectMediaFile('source','old','raid.mp4');
  const path = 'rooms/source/attachments/'+file+'?runId=old';
  const partial = async (url,range) => get(url,{headers:{Range:'bytes='+range}});
  assert.equal((await get(path.replace('=old','=other'))).status,404);
  const head = await partial(path,'0-1');
  assert.equal(head.status,206);
  assert.equal(head.headers.get('content-type'),'video/mp4');
  assert.equal(head.headers.get('accept-ranges'),'bytes');
  assert.equal(head.headers.get('content-range'),'bytes 0-1/32');
  assert.equal(head.headers.get('content-length'),'2');
  assert.deepEqual(Buffer.from(await head.arrayBuffer()),data.subarray(0,2));
  const bad = await partial(path,'33-');
  assert.equal(bad.status,416);
  assert.equal(bad.headers.get('content-range'),'bytes */32');
  assert.equal((await get(path.replace('source','report'))).status,404);
  await api('rooms/source/mail',{action:'send',to:'report',kind:'result',text:'영상',paths:['raid.mp4']});
  const attachment = (await api('rooms/report/mail')).threads[0].posts[0].files[0];
  assert.equal(attachment.mime,'video/mp4');
  const mail = await partial('rooms/report/mail/'+attachment.id+'?inline=1','4-7');
  assert.equal(mail.status,206);
  assert.equal(await mail.text(),'ftyp');
  await rm(join(workspace,'raid.mp4'));
  await restart();
  for (const range of ['-4','28-','28-400']) {
    const part = await partial(path,range);
    assert.equal(part.status,206);
    assert.deepEqual(Buffer.from(await part.arrayBuffer()),data.subarray(-4));
  }
  const all = await get(path);
  assert.equal(all.status,200);
  assert.deepEqual(Buffer.from(await all.arrayBuffer()),data);
});
