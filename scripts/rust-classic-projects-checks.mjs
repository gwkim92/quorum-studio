// Tests talk only to the temporary, authenticated host from this fixture.
// Seed completed work in its private store so no provider or login is needed.
import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';
import { fixture } from './rust-classic-fixture.mjs';

const hash = input => createHash('sha256').update(input).digest('hex');
function seed(f, rooms, metadata = {}) {
  const { root } = f.projects[0];
  const data = { version: 1, rooms: rooms.map(r => ({
    messages: [], tasks: [], history: [], workspace: root, ...r,
  })), nativeProject: root, ...metadata };
  writeFileSync(join(f.dir, 'projects', hash(root), 'native-rooms.json'),
    JSON.stringify({ ...data, checksum: hash(JSON.stringify(data)) }), { mode: 0o600 });
}
const post = (api, path, body, status = 200) => api(path, { body, status });
const board = (api, id) => api('projects/board?roomId=' + encodeURIComponent(id));

test('project board keeps brief revisions and dependencies within one workspace and disarms on restart', async t => {
  const f = fixture(t);
  const workspace = f.projects[0].root;
  const { classic: api, close } = await f.start();
  const a = await post(api, 'rooms', { name: 'Research', workspace }, 201);
  const b = await post(api, 'rooms', { name: 'Writing', workspace }, 201);
  const other = await post(api, 'rooms', { name: 'Separate', workspace: f.projects[1].root }, 201);
  await api('projects/board?roomId=' + a.id, { key: null, status: 401 });
  const initial = await board(api, a.id);
  assert.deepEqual(initial.rooms.map(r => r.id).sort(), [a.id, b.id].sort());
  const input = { workspace, roomId: a.id, revision: 0, goal: '  Compare outputs  ', decisions: '', criteria: 'valid JSON' };
  const brief = await post(api, 'projects/brief', input);
  assert.equal(brief.goal, 'Compare outputs');
  assert.equal(brief.revision, 1);
  await post(api, 'projects/brief', input, 409);
  await post(api, 'projects/brief', { ...input, revision: 1, criteria: 'token = never-save' }, 400);
  await post(api, 'projects/rename', { workspace, name: 'Editorial' });
  const shared = await board(api, b.id);
  assert.equal(shared.name, 'Editorial');
  assert.deepEqual(shared.brief, brief);
  assert.equal((await board(api, other.id)).brief.revision, 0);
  const link = { workspace, roomId: b.id, prerequisites: [a.id], protectOutputs: true, version: shared.coordination.version };
  await post(api, 'projects/coordination', { ...link, prerequisites: [other.id] }, 404);
  const linked = await post(api, 'projects/coordination', link);
  const state = linked.coordination.states.find(s => s.id === b.id);
  assert.equal(state.required[0].id, a.id);
  assert.ok(state.blocked);
  await post(api, 'projects/coordination', link, 409);
  await post(api, 'projects/coordination', {
    ...link, roomId: a.id, prerequisites: [b.id], version: linked.coordination.version,
  }, 400);
  await post(api, 'projects/readiness', { roomId: b.id, workspace }, 409);
  const preview = await post(api, 'projects/followup-preview', { roomId: b.id });
  const queued = await post(api, 'projects/followup-schedule', {
    roomId: b.id, key: preview.key, trigger: 'next', text: 'Draft after approval',
  }, 201);
  assert.equal(queued.status, 'waiting');
  assert.equal(queued.text, undefined);
  await close();
  const { classic: reopened } = await f.start();
  const restored = await board(reopened, b.id);
  assert.deepEqual(restored.brief, brief);
  assert.equal(restored.rooms.find(r => r.id === b.id).followup.status, 'held');
  const cancelled = await post(reopened, 'projects/followup-cancel', { roomId: b.id, id: queued.id });
  assert.equal(cancelled.status, 'cancelled');
});

test('on-disk delivery hashes are checked on readiness, inspection and handoff approval', async t => {
  const f = fixture(t);
  const workspace = f.projects[0].root;
  const file = join(workspace, 'report.json');
  const output = { path: 'report.json', bytes: 2, sha256: hash('{}') };
  writeFileSync(file, '{}');
  seed(f, [
    { id: 'source', name: 'Source', outputFiles: ['report.json'], verifyCommand: 'npm test',
      run: { id: 'run-a', status: 'done', mode: 'work', quality: { ok: true, files: [output] } } },
    { id: 'target', name: 'Target', prerequisites: ['source'], verifyCommand: 'npm test', fullAccess: true, computerUse: true, allowTestShell: true },
  ]);
  const { classic: api } = await f.start();
  const params = { workspace, roomId: 'target' };
  const view = await board(api, 'target');
  assert.equal((await post(api, 'projects/readiness', params)).count, 1);
  const followup = await post(api, 'projects/followup-preview', params);
  assert.equal(followup.fullAccess, false);
  assert.equal(followup.computerUse, false);
  assert.equal(followup.testShell, false);
  assert.equal(followup.verifyCommand, '');
  const reference = { ...params, comparisonKey: view.comparisonKey };
  const initial = await post(api, 'projects/inspect', reference);
  assert.equal(initial.outputs[0].status, 'same');
  const doc = {
    schemaVersion: 1, name: 'External', brief: { revision: 4, goal: 'Inspect results', decisions: '', criteria: '' },
    rooms: [{ name: 'Incoming', outputs: [output], steps: [{ title: 'Finish', status: 'blocked', agent: 'codex' }],
      fullAccess: true, verifyCommand: 'untrusted-command', sessions: { codex: 'not-a-local-grant' } }],
  };
  const upload = { ...params, sourceIndex: 0, document: doc };
  const proposal = await post(api, 'projects/transfer-preview', upload);
  assert.equal(proposal.comparison[0].status, 'same');
  assert.deepEqual(proposal.localOptions, []);
  assert.ok(!JSON.stringify(proposal).includes('untrusted-command'));
  const save = { ...upload, key: proposal.key, fields: ['goal'], assignments: proposal.tasks.map(() => 'codex') };
  writeFileSync(file, '[]');
  await post(api, 'projects/readiness', params, 409);
  assert.equal((await post(api, 'projects/inspect', reference)).outputs[0].status, 'changed');
  await post(api, 'projects/transfer-plan', save, 409);
  writeFileSync(file, '{}');
  const plan = await post(api, 'projects/transfer-plan', save, 201);
  assert.equal(plan.revision, 1);
  const room = await api('rooms/target');
  assert.equal(room.plan.id, plan.planId);
  assert.equal(room.plan.status, 'pending');
  assert.ok(!JSON.stringify(room.plan).includes('not-a-local-grant'));
  writeFileSync(file, '[2]');
  await post(api, 'rooms/target/approve-plan', { planId: plan.planId, tasks: room.plan.tasks }, 409);
  assert.equal((await api('rooms/target')).plan.status, 'pending');
});

test('search, metrics, reputation and read-only automations use durable native records', async t => {
  const f = fixture(t);
  const at = new Date().toISOString();
  seed(f, [{ id: 'a', name: 'Queries',
    history: [{ id: 'done', request: 'Gather facts', mode: 'discuss', status: 'done', agents: ['claude'], startedAt: at, endedAt: at,
      changes: { files: [{ path: 'result.md' }] } }],
    messages: [{ id: 'visible', text: 'Gather facts', author: 'user', at },
      { id: 'private', text: 'Gather private', author: 'codex', at, internal: true }],
    decisionChain: [{ type: 'verdict', status: 'reached', fastPath: true }, { type: 'human-decision' }],
  }], { reputation: { 'fixture-model': { score: 3, updatedAt: at, events: { verifyPass: 1 } } } });
  const { classic: api, close } = await f.start();
  const search = await api('search?q=GATHER');
  assert.deepEqual(search.messages.map(m => m.messageId), ['visible']);
  assert.deepEqual(search.runs.map(r => r.runId), ['done']);
  assert.deepEqual((await api('runs/search?q=result')).results[0].matchedPaths, ['result.md']);
  const metrics = await api('metrics?days=3');
  assert.equal(metrics.byDay.length, 3);
  assert.equal(metrics.totals.completionRate, 1);
  assert.equal(metrics.byAgent[0].agent, 'claude');
  assert.ok(!JSON.stringify(metrics).includes('Gather'));
  const { models, telemetry } = await api('reputation');
  assert.equal(models[0].events.verifyPass, 1);
  assert.equal(telemetry.fastPathRate, 100);
  assert.equal(telemetry.humanOverrides, 1);
  await post(api, 'reputation/reset', { modelId: 'FIXTURE-MODEL' });
  const path = 'rooms/a/automations';
  const fields = { name: 'Check status', mode: 'discuss', prompt: 'Observe', schedule: 'interval:15m' };
  await post(api, path, { ...fields, mode: 'work' }, 403);
  await post(api, path, { ...fields, schedule: 'interval:4m' }, 400);
  const { automation } = await post(api, path, { ...fields, schedule: 'Interval:015m' }, 201);
  assert.equal(automation.schedule, fields.schedule);
  assert.equal(automation.profiles, undefined);
  assert.equal(automation.runCount, 0);
  const item = { id: automation.id };
  await post(api, path + '/toggle', { ...item, enabled: false });
  await close();
  const { classic: reopened } = await f.start();
  assert.deepEqual((await reopened('reputation')).models, []);
  assert.equal((await reopened(path)).automations[0].enabled, false);
  assert.equal((await post(reopened, path + '/delete', item)).deletedId, item.id);
  assert.deepEqual((await reopened(path)).automations, []);
  await post(reopened, path + '/toggle', item, 404);
  await post(reopened, path + '/delete', item, 404);
  await post(reopened, path + '/' + item.id + '/trigger', {}, 404);
});

async function until(read, matches) {
  const end = Date.now() + 8000;
  while (Date.now() < end) {
    const result = await read();
    if (matches(result)) return result;
    await new Promise(resolve => setTimeout(resolve, 40));
  }
  assert.fail('Timed out waiting for a transition in the isolated host');
}

test('search finds the files and commits of every ended run, and names commits only when asked', async t => {
  const f = fixture(t);
  const [first, last] = ['2026-01-01T00:00:00Z', '2026-01-02T00:00:00Z'];
  const change = (path, more) => ({ path, kind: 'modify', before: 1, after: 2, ...more });
  seed(f, [{ id: 'a', name: 'Prices',
    history: [{ id: 'old', request: 'Start', status: 'done', startedAt: first, endedAt: first,
      outcome: { state: 'done', commits: [{ sha: 'abc1234', subject: 'Round every price' }] } }],
    nativeRun: { id: 'new', batch: 'new', classic: true, status: 'done', mode: 'work', text: 'Go on', steps: [], startedAt: last, endedAt: last,
      facts: { files: [], commits: [{ sha: '58eb14a', subject: '쿠폰 할인을 상품 금액에만 적용' }, { sha: 'abc1234', subject: 'Round every price' }] } },
    nativeCheckpoints: [{ id: 'c', batch: 'new', index: 0, changes: [change('src/total.js'), change('src/back.js', { undone: true })] }],
    messages: [{ id: 'secret', text: 'Round every price in private', author: 'codex', at: last, internal: true }],
  }]);
  const { classic: api } = await f.start();
  const commits = async q => (await api('search?commits=1&' + new URLSearchParams({ q }))).commits;
  // The last run waits in the record until the next one begins. Its files count as well.
  assert.deepEqual((await api('search?q=total.js')).runs.map(r => [r.runId, r.matchedPaths]), [['new', ['src/total.js']]]);
  assert.deepEqual((await api('search?q=back.js')).runs, [], 'a file that was taken back');
  assert.deepEqual(await commits('58eb'), [{ roomId: 'a', runId: 'new', sha: '58eb14a', subject: '쿠폰 할인을 상품 금액에만 적용', at: last }]);
  assert.deepEqual((await commits('58EB14A9C0FFEE')).map(c => c.sha), ['58eb14a'], 'a full hash');
  for (const q of ['58e', '8eb1', 'price coupon', 'private']) assert.deepEqual(await commits(q), [], q);
  assert.deepEqual((await commits('상품 쿠폰')).map(c => c.runId), ['new'], 'words in any order');
  assert.deepEqual((await commits('round PRICE')).map(c => c.runId), ['new'], 'once, at the run that is newest');
  assert.deepEqual(await commits(''), []);
  assert.deepEqual(Object.keys(await api('search?q=58eb')), ['rooms', 'runs', 'messages'], 'a paired device cannot ask for more');
  assert.deepEqual(Object.keys(await api('runs/search?q=58eb&commits=1')), ['results']);
});

test('one-shot followup runs once, retains its completed step across recovery, then allows a read-only job', async t => {
  const f = fixture(t);
  const root = f.projects[0].root;
  const scenario = join(root, '.fixture');
  writeFileSync(scenario, 'normal');
  const fake = readFileSync(new URL('./fixtures/provider-cli.mjs', import.meta.url), 'utf8')
    .replace('#!/usr/bin/env node', '#!' + process.execPath)
    .replace('const [file, ...args]', "if (process.argv[2] === 'login') { console.log('Logged in using ChatGPT'); process.exit(0); }\nconst [file, ...args]")
    .replace("if (dirname(file) !== process.env.HOME || !existsSync('.fixture')) process.exit(2);",
      "if (!existsSync('.fixture')) { for await (const line of createInterface({ input: process.stdin })) { const { id } = JSON.parse(line); if (id) console.log(JSON.stringify({ id, result: {} })); } process.exit(0); }")
    .replace("const chunks = ['안녕 ', '🧭'];",
      "const chunks = ['No review yet'];")
    .replace('log({ prompt });', `
      log({ prompt });
      if (params.outputSchema?.properties?.status) {
        complete(id,session,['{"message":"저장 완료","status":"done","reason":"none","need":""}']);
        continue;
      }
      if (scenario === 'checked' && params.outputSchema?.properties?.checks) {
        const checks = params.outputSchema.properties.checks.items.properties.id.enum.map(id => ({id,status:'passed',evidence:'local'}));
        complete(id,session,[JSON.stringify({message:'Local evidence checked',verdict:'PASS',checks})]);
        continue;
      }`);
  writeFileSync(join(f.home, 'codex'), fake, { mode: 0o700 });
  seed(f, [
    { id: 'source', name: 'Producer', run: { id: 'initial', mode: 'work', status: 'done' } },
    { id: 'target', name: 'Consumer', prerequisites: ['source'], enabledAgents: ['codex'] },
  ]);
  const { classic: api } = await f.start();
  const roomId = 'target';
  const preview = await post(api, 'projects/followup-preview', { roomId });
  const input = { roomId, key: preview.key, trigger: 'ready', text: '@코덱 Check a fixture' };
  await post(api, 'projects/followup-schedule', { ...input, key: 'expired' }, 409);
  await post(api, 'projects/followup-schedule', input, 201);
  const target = async () => (await board(api, roomId)).rooms.find(r => r.id === roomId);
  // The fake review omits its verdict, also when asked about it, and the run stops.
  const failed = await until(target, r => r.followup?.status === 'error');
  assert.equal(failed.done, 1);
  assert.equal(failed.unfinished.length, 1);
  const workflowId = failed.unfinished[0].id;
  const recovery = await post(api, 'projects/recovery', { roomId, workflowId });
  assert.equal(recovery.steps[0].fixed, true);
  assert.equal(recovery.team.find(p => p.id === 'codex').connected, true);
  const assignments = recovery.steps.filter(s => !s.fixed).map(s => ({ id: s.id, agent: 'codex', fresh: true }));
  const resume = { roomId, workflowId, assignments, key: recovery.key };
  await post(api, 'projects/resume', { ...resume, key: 'expired' }, 409);
  writeFileSync(scenario, 'checked');
  const run = await post(api, 'projects/resume', resume, 202);
  const succeeded = await until(target, r => r.runId === run.runId && r.status === 'done');
  assert.equal(succeeded.done, 2);
  assert.equal(succeeded.followup.status, 'done');
  assert.equal(succeeded.unfinished.length, 0);
  const calls = readFileSync(join(root, 'calls.log'), 'utf8').trim().split('\n').map(line => JSON.parse(line));
  assert.equal(calls.filter(row => row.method === 'turn/start').length, 4);
  const path = 'rooms/target/automations';
  const job = await post(api, path, { name: 'Manual', mode: 'discuss', prompt: 'Observe', schedule: 'manual', enabled: false }, 201);
  await post(api, path + '/' + job.automation.id + '/trigger', {});
  const jobs = await until(() => api(path), x => x.automations[0].lastStatus === 'done');
  assert.equal(jobs.automations[0].runCount, 1);
  assert.ok(jobs.automations[0].lastRunAt);
  assert.equal(jobs.automations[0].lastRunSlot, '');
  assert.equal(jobs.automations[0].enabled, false);
  const room = await api('rooms/target');
  assert.equal(room.run.mode, 'discuss');
  assert.equal(room.run.write, false);
});

test('disabling automatic runs blocks followups but permits isolated manual read-only consensus', async t => {
  const f = fixture(t, { env: { QUORUM_NO_AUTOMATIONS: '1' } });
  const root = f.projects[0].root;
  writeFileSync(join(root, '.fixture'), 'normal');
  const vote = { vote: 'approve', summary: 'Checked', confidence: 'high', conditions: [], critiques: [] };
  const fake = readFileSync(new URL('./fixtures/provider-cli.mjs', import.meta.url), 'utf8')
    .replace('#!/usr/bin/env node', '#!' + process.execPath)
    .replace("const chunks = ['안녕 ', '🧭'];", 'const chunks = [' + JSON.stringify(JSON.stringify(vote)) + '];');
  for (const name of ['codex', 'claude']) writeFileSync(join(f.home, name), fake, { mode: 0o700 });
  seed(f, [
    { id: 'source', name: 'Source', enabledAgents: ['codex', 'claude'],
      messages: [{ id: 'earlier', author: 'user', text: 'private-room-prompt' }], notes: 'private-room-notes' },
    { id: 'target', name: 'Target', prerequisites: ['source'], enabledAgents: ['codex'] },
  ]);
  const { classic: api } = await f.start();
  for (const action of ['preview', 'schedule']) {
    const blocked = await post(api, 'projects/followup-' + action, { roomId: 'target' }, 409);
    assert.equal(blocked.code, 'AUTOMATIONS_DISABLED');
  }
  const path = 'rooms/source/automations';
  const fields = { name: 'Review', mode: 'consensus', prompt: 'Check results', schedule: 'hourly', enabled: false };
  await post(api, path, { ...fields, mode: 'team' }, 403);
  await post(api, 'rooms/target/automations', fields, 400);
  const configured = await post(api, path, fields, 201);
  assert.equal(configured.automation.mode, 'consensus');
  await post(api, path + '/delete', { id: configured.automation.id });
  const { automation } = await post(api, path, { ...fields, mode: 'auto', prompt: '/review Check results' }, 201);
  await post(api, path + '/' + automation.id + '/trigger', {});
  const jobs = await until(() => api(path), x => ['done', 'failed'].includes(x.automations[0].lastStatus));
  const room = await api('rooms/source');
  assert.equal(jobs.automations[0].lastStatus, 'done', room.run.error);
  assert.equal(jobs.automations[0].enabled, false);
  assert.equal(jobs.automations[0].runCount, 1);
  assert.equal(room.run.mode, 'consensus');
  assert.equal(room.run.write, false);
  const card = room.messages.find(m => m.quorum);
  assert.equal(card.quorum.counts.total, 2);
  const calls = readFileSync(join(root, 'calls.log'), 'utf8').trim().split('\n').map(line => JSON.parse(line));
  const prompts = calls.filter(row => row.prompt).map(row => row.prompt);
  assert.equal(prompts.length, 5);
  assert.match(prompts[0], /Check results/);
  assert.doesNotMatch(prompts.join('\n'), /private-room-(?:notes|prompt)/);
  assert.ok(!calls.some(row => row.method === 'thread/resume' || row.args?.includes('--resume')));
  const { args } = calls.find(row => row.provider === 'claude');
  assert.equal(args[args.indexOf('--tools') + 1], 'Read,Glob,Grep');
});

test('Node schedules remain inert across restart until explicitly replaced by a reviewed read-only job', async t => {
  const f = fixture(t);
  const at = new Date().toISOString();
  const imported = {
    id: 'old', name: 'Previous job', prompt: 'Original request', mode: 'work', schedule: 'interval:17m',
    createdAt: at, lastRunAt: at, lastRunSlot: 'int-1', lastStatus: 'triggered', runCount: 7, enabled: true,
    provider: 'anti', profiles: { codex: 'previous-account' }, write: true, mcp: 'previous-connection',
    nextAt: 1, confirmed: true, fullAccess: true, allowTestShell: true,
  };
  seed(f, [{ id: 'import', name: 'Import', enabledAgents: ['codex'], automations: [
    imported, { ...imported, id: 'duplicate / #', prompt: 'Second request', mode: 'discuss' },
  ] }]);
  const path = 'rooms/import/automations';
  const { classic: api, close } = await f.start();
  const result = await api(path);
  assert.equal(result.readOnly, false);
  assert.equal(result.canReactivate, true);
  const [first, second] = result.automations;
  assert.equal(first.enabled, false);
  assert.equal(first.imported, true);
  assert.equal(second.requiresApproval, true);
  assert.notEqual(first.id, second.id);
  assert.equal(first.name, imported.name);
  assert.equal(first.runCount, 7);
  assert.equal(first.lastRunAt, at);
  assert.deepEqual((await api('rooms/import')).automations, result.automations);
  assert.doesNotMatch(JSON.stringify(result), /previous-account|previous-connection|nextAt|fullAccess/);
  const attempt = async (client, job) => {
    const payload = { id: job.id, enabled: true, confirmed: true };
    for (const suffix of ['/toggle', '/' + job.id + '/trigger']) {
      const blocked = await post(client, path + suffix, payload, 409);
      assert.equal(blocked.code, 'AUTOMATION_APPROVAL_REQUIRED');
    }
  };
  await attempt(api, first);
  await attempt(api, second);
  await close();
  const { classic: again, close: stop } = await f.start();
  assert.deepEqual((await again(path)).automations, result.automations);
  const fresh = { replaceImportedId: first.id, mode: 'discuss', name: 'Reviewed', prompt: 'New request', schedule: 'interval:17m' };
  await post(again, path, fresh, 409);
  await post(again, path, { ...fresh, confirmed: true, mode: 'team' }, 403);
  assert.deepEqual((await again(path)).automations, result.automations);
  const reviewed = await post(again, path, { ...fresh, confirmed: true }, 201);
  assert.equal(reviewed.automation.enabled, true);
  assert.equal(reviewed.automation.runCount, 0);
  assert.notEqual(reviewed.automation.id, first.id);
  assert.equal(reviewed.automations.length, 2);
  assert.equal(reviewed.automations[1].prompt, second.prompt);
  await post(again, path, { ...fresh, confirmed: true }, 404);
  await post(again, path + '/delete', { id: reviewed.automations[1].id });
  await stop();
  const stored = JSON.parse(readFileSync(join(f.dir, 'projects', hash(f.projects[0].root), 'native-rooms.json'), 'utf8'));
  const room = stored.rooms[0];
  assert.deepEqual(room.automations, []);
  assert.equal(room.nativeAutomations.length, 1);
  const [job] = room.nativeAutomations;
  assert.equal(job.nextAt % (17 * 60000), 0);
  assert.equal(job.provider, 'codex');
  assert.equal(job.prompt, 'New request');
  assert.doesNotMatch(JSON.stringify(job), /previous-account|previous-connection|Original request|fullAccess|allowTestShell/);
  assert.equal(room.nativeRun, undefined);
});

test('restoring reviewed schedules keeps their modes and history, but never replays a missed slot', async t => {
  const f = fixture(t);
  const at = '2026-01-01T05:00:00.000Z';
  const previous = { name: '검토', mode: 'discuss', prompt: '값 확인', schedule: 'hourly', enabled: true,
    createdAt: at, lastRunAt: at, runCount: 6, lastStatus: 'triggered', lastRunSlot: '2026-01-01T05',
    profiles: { claude: 'private-profile' }, mcp: 'old-capability', nextAt: 1 };
  seed(f, [{ id: 'restore', name: '공개 예약', enabledAgents: ['claude'], automations: [
    previous, { ...previous, name: '팀', mode: 'team', schedule: 'interval:17m' },
    { ...previous, name: '보류', enabled: false },
  ] }]);
  const path = 'rooms/restore/automations';
  const { classic: api, close } = await f.start();
  const before = (await api(path)).automations;
  assert.deepEqual(before.map(j => j.wasEnabled), [true, true, false]);
  const [read, team, paused] = before.map(j => j.id);
  const approve = { confirmed: true, ids: [read, team], writeConfirmed: true };
  const url = path + '/reactivate';
  await post(api, url, { ...approve, confirmed: false }, 409);
  await post(api, url, { ...approve, writeConfirmed: false }, 403);
  await post(api, url, { ...approve, ids: [read, paused] }, 409);
  await post(api, url, { ...approve, ids: [read, read] }, 409);
  await post(api, url, { ...approve, ids: [read, 'old-identifier'] }, 404);
  assert.deepEqual((await api(path)).automations, before);
  const restored = await post(api, url, approve);
  assert.equal(restored.activated.length, 2);
  assert.deepEqual(restored.automations.map(j => j.enabled), [true, true, false]);
  assert.deepEqual(restored.automations.map(j => j.mode), ['discuss', 'team', 'discuss']);
  assert.deepEqual(restored.automations.slice(0, 2).map(j => j.runCount), [6, 6]);
  assert.equal(restored.automations[0].lastRunSlot, previous.lastRunSlot);
  assert.equal(restored.automations[1].lastRunAt, at);
  await post(api, url, approve, 404);
  await close();
  const store = join(f.dir, 'projects', hash(f.projects[0].root), 'native-rooms.json');
  const [room] = JSON.parse(readFileSync(store, 'utf8')).rooms;
  assert.equal(room.nativeRun, undefined);
  assert.ok(room.nativeAutomations.every(j => j.nextAt > 1));
  assert.doesNotMatch(JSON.stringify(room.nativeAutomations), /private-profile|old-capability/);
  const { classic: reopened } = await f.start();
  assert.deepEqual((await reopened(path)).automations, restored.automations);
});

test('work and team schedules require an editable project and use only the approved editing tools', async t => {
  const f = fixture(t);
  const step = { stepId: 'first', title: '파일 변경', scope:'workspace', instruction: '문서 수정', agent: 'claude', dependsOn: [], write: true };
  const plan = JSON.stringify({ type: 'result', result: JSON.stringify({ summary: '갱신', tasks: [step], reviewer: 'claude' }) });
  writeFileSync(join(f.home, 'claude'), `#!/bin/sh
prompt=$(/bin/cat)
printf '%s\\n' "$*" >> "$HOME/flags"
case "$prompt" in
  *prior-secret*) exit 10;;
  *"작업 계획만 작성"*) printf '%s\\n' '${plan}';;
  *"requiredCheckIds"*) printf '%s\\n' '{"type":"result","structured_output":{"message":"검사 결과 확인","verdict":"PASS","checks":[{"id":"first","status":"passed","evidence":"result.txt:1"}]}}';;
  *) printf '%s\\n' '{"type":"result","result":"문서 수정 완료\\nHABLYU_RESULT done"}';;
esac
`, { mode: 0o700 });
  seed(f, [{ id: 'edit', name: '예약', enabledAgents: ['claude'], fullAccess: true, allowTestShell: true,
    messages: [{ author: 'user', id: 'before', text: 'prior-secret' }] }]);
  const { classic: api } = await f.start();
  const readonly = await post(api, 'rooms', { name: '읽기', workspace: f.projects[1].root }, 201);
  const readPath = 'rooms/' + readonly.id + '/automations';
  assert.equal((await api(readPath)).readOnly, true);
  for (const mode of ['work', 'team']) {
    const input = { name: '갱신', mode, prompt: '문서 수정', schedule: 'manual', writeConfirmed: true };
    await post(api, readPath, input, 403);
    const path = 'rooms/edit/automations';
    await post(api, path, { ...input, writeConfirmed: false }, 403);
    const { automation } = await post(api, path, input, 201);
    await post(api, path + '/' + automation.id + '/trigger', {});
    const room = await until(() => api('rooms/edit'), r => ['done', 'error'].includes(r.run?.status));
    assert.equal(room.run.status, 'done', room.run.error);
    assert.equal(room.run.mode, mode);
    assert.equal(room.run.write, true);
    assert.equal(room.messages.find(m => m.automationId === automation.id)?.text, '[자동화: 갱신] 문서 수정');
  }
  const flags = readFileSync(join(f.home, 'flags'), 'utf8').trim().split('\n');
  assert.equal(flags.filter(v => v.includes('Edit,Write')).length, 2);
  assert.equal(flags.length, 6);
  assert.doesNotMatch(flags.join(' '), /Bash|bypassPermissions|--resume/);
});


test('automatic schedules require explicit edit approval and a validated work decision regardless of phrasing', async t => {
  const f = fixture(t);
  const task = { stepId: 'edit', title: '설명 수정', instruction: '설명 수정', agent: 'claude', dependsOn: [], phase: 'implement', scope: 'workspace', computerUse: false };
  const answer = { action: 'answer', message: '검토 완료', tasks: [], write: false };
  const work = { action: 'work', message: '문서 수정', tasks: [task], write: true };
  writeFileSync(join(f.home, 'claude'), `#!/bin/sh
prompt=$(/bin/cat)
printf '%s\\n' "$*" >> "$HOME/flags"
case "$prompt" in
  *'"mayEdit":'*) printf '%s\\n' "$prompt" > "$HOME/prompt"; /bin/cat "$HOME/decision";;
  *"requiredCheckIds"*) printf '%s\\n' '{"type":"result","structured_output":{"message":"검사 결과 확인","verdict":"PASS","checks":[{"id":"edit","status":"passed","evidence":"result.txt:1"}]}}';;
  *) printf '%s\\n' '{"type":"result","result":"결과 확인\\nHABLYU_RESULT done"}';;
esac
`, { mode: 0o700 });
  seed(f, [{ id: 'auto', name: '판단', enabledAgents: ['claude'], fullAccess: true, allowTestShell: true }]);
  const { classic: api } = await f.start();
  const path = 'rooms/auto/automations';
  const body = { name: '문서', mode: 'auto', prompt: '문서를 수정해 줘', schedule: 'manual' };
  assert.equal((await api(path)).canAutoEdit, true);
  await post(api, path, { ...body, autoEdit: true }, 403);
  await post(api, path, { ...body, mode: 'discuss', autoEdit: true, writeConfirmed: true }, 403);
  const approved = { autoEdit: true, writeConfirmed: true };
  for (const [opts, mayEdit, decision] of [
    [{}, false, answer],
    [{ writeConfirmed: true }, false, answer],
    [{ ...approved, prompt: '수정하지 말고 검토만 해 줘' }, true, answer],
    [approved, true, answer],
    [approved, true, work],
    [{ ...approved, prompt: '안내서 맨 끝에 이번 주 날짜를 한 줄로 남겨 줘' }, true, work],
  ]) {
    const { automation } = await post(api, path, { ...body, ...opts }, 201);
    assert.equal(Boolean(automation.autoEdit), mayEdit);
    writeFileSync(join(f.home, 'decision'), JSON.stringify({ type: 'result', result: JSON.stringify(decision) }) + '\n');
    writeFileSync(join(f.home, 'flags'), '');
    await post(api, path + '/' + automation.id + '/trigger', {});
    const room = await until(() => api('rooms/auto'), r => ['done', 'error'].includes(r.run?.status));
    assert.equal(room.run.status, 'done', room.run.error);
    assert.equal(room.run.action, decision.action);
    assert.equal(room.run.write, decision.write);
    assert.equal(room.run.mode, decision.write ? 'work' : 'discuss');
    const prompt = readFileSync(join(f.home, 'prompt'), 'utf8');
    assert.ok(prompt.includes('"mayEdit":' + mayEdit));
    assert.ok(prompt.includes(opts.prompt ?? body.prompt));
    const flags = readFileSync(join(f.home, 'flags'), 'utf8').trim().split('\n');
    assert.deepEqual(flags.map(v => v.includes('Edit,Write')), decision.write ? [false, true, false] : [false]);
    assert.doesNotMatch(flags.join(' '), /Bash|bypassPermissions|--resume/);
  }
});

test('auto reads an unfinished project but admission rejects a write without publishing tasks', async t => {
  const f = fixture(t);
  seed(f, [
    {id:'source', name:'Source'},
    {id:'target', name:'Target', enabledAgents:['claude'], prerequisites:['source']},
  ]);
  writeFileSync(join(f.home, 'claude'), `#!/bin/sh
case "$*" in
  "auth status --json") echo '{"loggedIn":true}';;
  *--json-schema*) /bin/cat >/dev/null; /bin/cat "$HOME/choice";;
  *) exit 4;;
esac
`, {mode:0o700});
  const {classic:api} = await f.start();
  async function decide(d) {
    writeFileSync(join(f.home, 'choice'), JSON.stringify({type:'result', structured_output:d})+'\n');
    const {runId} = await post(api, 'rooms/target/message', {mode:'auto',text:'그것도 부탁해'}, 202);
    return until(() => api('rooms/target'), r => r.run?.id === runId && ['done','error'].includes(r.run.status));
  }
  const answer = await decide({action:'answer',message:'확인했습니다.',write:false});
  assert.equal(answer.run.status, 'done');
  assert.equal(answer.run.write, false);
  const rejected = await decide({action:'work',message:'아직 시작하지 않은 작업',write:true,tasks:[
    {stepId:'edit',agent:'claude',phase:'implement',scope:'workspace',title:'문서',instruction:'수정',dependsOn:[],computerUse:false}
  ]});
  assert.equal(rejected.run.error,'PREREQUISITES_BLOCKED');
  assert.equal(rejected.run.write,false);
  assert.equal(rejected.tasks.length,0);
  assert.ok(!rejected.messages.some(m => m.text === '아직 시작하지 않은 작업'));
});
