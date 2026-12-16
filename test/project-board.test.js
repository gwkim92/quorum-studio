import assert from 'node:assert/strict';
import test from 'node:test';
import { execFileSync } from 'node:child_process';
import { mkdtemp, realpath, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { projectBoard, projectBrief, projectPrompt, saveProjectBrief, inspectProject } from '../lib/project-board.js';
import { portableProject, projectCheckLabel } from '../public/project-board.js';
import { recordWorkflowHandoff } from '../lib/project-memory.js';
import { openStore } from '../lib/store.js';
import { checkOutputs } from '../lib/output-checks.js';
import { rankAgents, recordAttempt, routeSteps } from '../lib/workflow-routing.js';

const make = (id, workspace = '/work') => ({ id, name: id, workspace, tasks: [], sessions: {}, messages: [] });
const input = { workspace: '/work', goal: '목표 A', decisions: '원본 보존', criteria: '검수', revision: 0 };
async function temp(t) {
  const dir = await realpath(await mkdtemp(join(tmpdir(), 'quorum-board-')));
  t.after(() => rm(dir, { recursive: true, force: true }));
  return dir;
}

test('보드와 인수인계는 검증 미완료를 실패와 구분한다', () => {
  for (const [status, label] of [['passed', '통과'], ['failed', '실패'], ['not_run', '미완료']]) {
    const room = make('a');
    const verification = {status, ok:status === 'passed', exitCode:status === 'failed' ? 1 : 0};
    room.run = {id:'r', workflowId:'w', status:verification.ok ? 'done' : 'error', verification};
    room.tasks.push({workflowId:'w', title:'검증', phase:'verify', status:'done', requiresCommand:true});
    recordWorkflowHandoff(room, room.run, new Date().toISOString());
    const board = projectBoard({rooms:[room]}, room);
    assert.equal(projectCheckLabel(board.rooms[0].check), label);
    assert.equal(portableProject(board).rooms[0].verification, status);
    assert.equal(room.handoffs[0].check, status);
    assert.deepEqual(room.handoffs[0].verified, verification.ok ? ['검증'] : []);
  }
});

test('프로젝트 기준은 버전별로 저장하고 동시 수정, 인증 정보, 저장 실패를 처리한다', async t => {
  const path = await temp(t);
  const store = openStore(path);
  const room = make('session');
  store.data.rooms.push(room);
  const pinned = saveProjectBrief(store, room, input);
  assert.equal(pinned.revision, 1);
  assert.throws(() => saveProjectBrief(store, room, input), { status: 409 });
  for (const goal of ['token=abc', 'github_pat_1234', 'a'.repeat(1201)]) {
    assert.throws(() => saveProjectBrief(store, room, { ...input, revision: 1, goal }), { status: 400 });
  }
  const update = { ...input, revision: 1, goal: '목표 B' };
  assert.throws(() => saveProjectBrief({ data: store.data, save() { throw Error('disk'); } }, room, update), /disk/);
  assert.equal(projectBrief(store.data, room), pinned);
  saveProjectBrief(store, room, update);
  if (store.sqlite) assert.equal(store.sqlite.readRooms().projects['/work'].brief.revision, 2);
  store.close();
  const reopened = openStore(path);
  try {
    assert.equal(projectBrief(reopened.data, make('other')).goal, '목표 B');
    assert.match(projectPrompt(reopened.data, room, pinned), /목표 A/);
    assert.equal(projectBrief(reopened.data, make('other', '/work2')).revision, 0);
  } finally { reopened.close(); }
});

test('진행 공유와 내보내기는 동일 폴더, 자동 기억 설정, 비밀 값, 실행 버전을 지킨다', () => {
  const a = make('a');
  const b = make('b');
  b.run = { id: 'run-id', status: 'running', workflowId: 'w', projectRevision: 1, worktree: '/private/wt' };
  b.tasks = ['검토', 'token=abc'].map(title => ({ title, agent: 'claude', workflowId: 'w', status: 'running' }));
  b.tasks.push({ title: '이전 완료', status: 'done', workflowId: 'w' });
  b.messages.push({ text: 'transcript' });
  const hidden = { ...b, id: 'private', name: 'private', autoSessionMemory: false, tasks: [{ ...b.tasks[0], title: '제외' }] };
  const data = { rooms: [a, b, hidden, make('c', '/work/sub'), { ...make('demo'), demo: true }] };
  const brief = saveProjectBrief({ data, save() {} }, a, input);
  const prompt = projectPrompt(data, a, brief);
  assert.match(prompt, /검토/);
  assert.doesNotMatch(prompt, /token|제외|transcript/);
  const board = projectBoard(data, a);
  assert.equal(board.rooms.length, 3);
  assert.equal(board.rooms[1].stale, true);
  assert.equal(board.rooms[1].isolated, true);
  const portable = portableProject(board);
  assert.equal(portable.rooms.length, 2);
  assert.doesNotMatch(JSON.stringify(portable), /token|private|run-id|transcript|\/work/);
  a.autoSessionMemory = false;
  assert.doesNotMatch(projectPrompt(data, a, brief), /검토/);
  const chat = make('d', '');
  data.rooms.push(chat, make('e', ''));
  saveProjectBrief({ data, save() {} }, chat, { ...input, workspace: '' });
  assert.equal(projectBoard(data, chat).rooms.length, 1);
  assert.equal(projectBrief(data, data.rooms.at(-1)).revision, 0);
});

test('배정 점수는 실제 모델과 단계별로 분리하며 독립 검증자와 단독 실행을 모두 지원한다', () => {
  const room = make('a');
  const pool = ['codex', 'claude'];
  const task = { agent: 'codex', status: 'done' };
  const sample = id => recordAttempt(room, task, { model: { id } }, 200, 300);
  sample('gen1');
  sample('gen2');
  const rank = now => rankAgents(room, ['codex'], [], 'implement', now)[0];
  assert.equal(rank(400).count, 0);
  room.lastObservedModels = { codex: 'gen1' };
  const links = [{ id: 'codex', defaultModel: { id: 'gen3' } }];
  assert.equal(rankAgents(room, ['codex'], links, 'implement', 400)[0].count, 0);
  room.preferredModels = { codex: 'gen2' };
  assert.equal(rank(400).count, 1);
  assert.equal(rank(400 + 31 * 86400000).count, 0);
  room.preferredModels.codex = 'gen3';
  assert.equal(rank(400).count, 0);
  const plan = [{ stepId: 'create', agent: 'codex', computerUse: true },
    { stepId: 'check', agent: 'codex', phase: 'verify', dependsOn: ['create'] }];
  assert.equal(routeSteps(plan, room, pool).steps[1].agent, 'claude');
  assert.equal(routeSteps(plan, room, pool, [{id:'claude', loggedIn:false}]).steps[1].agent, 'codex');
  assert.equal(routeSteps(plan, room, ['codex']).steps[1].agent, 'codex');
});

test('원본과 등록된 Git 사본의 중복 변경, 결과물 변조와 누락을 명령 실행 없이 구분한다', async t => {
  const root = await temp(t);
  const copy = join(await temp(t), 'copy');
  const git = (...args) => execFileSync('git', args, { cwd: root });
  git('init', '-q');
  const path = join(root, 'chart.txt');
  await writeFile(path, 'one');
  git('add', '.');
  git('-c', 'user.name=T', '-c', 'user.email=t@e.invalid', 'commit', '--no-verify', '-qm', 'init');
  git('worktree', 'add', '-q', '--detach', copy);
  await writeFile(path, 'two');
  await writeFile(join(copy, 'chart.txt'), 'three');
  const room = make('session', root);
  room.run = { id: 'r', status: 'running', worktree: copy, quality: await checkOutputs(root, ['chart.txt']) };
  const data = { rooms: [room] };
  const { comparisonKey } = projectBoard(data, room);
  room.run.stage = 'step';
  const report = await inspectProject(data, room, undefined, comparisonKey);
  assert.deepEqual(report.overlaps, ['chart.txt']);
  assert.equal(report.outputs[0].status, 'same');
  await writeFile(path, 'changed');
  assert.equal((await inspectProject(data, room)).outputs[0].status, 'changed');
  await rm(path);
  assert.equal((await inspectProject(data, room)).outputs[0].status, 'unavailable');
  room.run.id = 'next';
  await assert.rejects(inspectProject(data, room, undefined, comparisonKey), { status: 409 });
});

test('작업 뒤 일반 대화를 해도 이전 결과물과 완료 기준은 출처를 유지한다', async t => {
  const root = await temp(t);
  await writeFile(join(root, 'report.txt'), '보고서');
  const room = make('session', root);
  const data = { rooms: [room] };
  room.tasks.push({ title: '검토 완료', workflowId: 'w', status: 'done', projectRevision: 1 });
  const quality = await checkOutputs(root, ['report.txt']);
  recordWorkflowHandoff(room, { workflowId: 'w', projectRevision: 1, status: 'done', quality }, new Date().toISOString());
  room.run = { id: 'next', status: 'done', projectRevision: 2 };
  const state = portableProject(projectBoard(data, room)).rooms[0];
  assert.deepEqual(state.history[0].completed, ['검토 완료']);
  assert.equal(state.revision, 2);
  assert.equal(state.historicalOutput.revision, 1);
  assert.equal((await inspectProject(data, room)).outputs[0].status, 'same');
  room.autoSessionMemory = false;
  assert.equal(projectBoard(data, room).rooms[0].outputs.length, 0);
});
