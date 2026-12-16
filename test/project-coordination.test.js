import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, rm, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { outputPolicy, projectCoordination, saveCoordination, verifyInputs, writeConditions } from '../lib/project-coordination.js';
import { checkOutputs } from '../lib/output-checks.js';
import { openStore } from '../lib/store.js';

function fixture(workspace = '/project') {
  const room = id => ({id, name:id, workspace, tasks:[], messages:[], run:null});
  const a=room('a'), b=room('b'), c=room('c');
  const store = {data:{rooms:[a,b,c,{...room('demo'),demo:true},{...room('d'),workspace:'/another'}]},save(){}};
  const state=target=>projectCoordination(store.data,target);
  const edit=(target,prerequisites,protectOutputs=false,version=state(target).version)=>
    saveCoordination(store,target,{prerequisites,protectOutputs,version});
  const check=target=>writeConditions(store.data,target);
  return {a,b,c,store,state,edit,check};
}
async function temp(t){
  const path=await mkdtemp(join(tmpdir(),'quorum-coordination-'));
  t.after(()=>rm(path,{recursive:true,force:true}));
  return path;
}
const run=(id,status='done')=>({id,mode:'work',status});

test('동일 폴더의 연결만 허용하고 순환, 중복, 동시 수정과 저장 실패를 방지한다',()=>{
  const {a,b,c,edit,state,store}=fixture();
  const first=state(b).version;
  edit(b,['a']);
  assert.throws(()=>edit(c,['b'],false,first),{status:409});
  edit(c,['b']);
  for (const ids of [['a'],['b'],['c'],['d'],['demo'],['unknown'],['c','c']]) assert.throws(()=>edit(a,ids),{status:400});
  store.save=()=>{throw Error('disk')};
  assert.throws(()=>edit(b,[],true),/disk/);
  assert.deepEqual(b.prerequisites,['a']);
  assert.equal(b.protectOutputs,false);
});

test('중간 세션이 사용한 입력이 바뀌면 전체 선행 관계에 재검토 상태가 전파된다',async()=>{
  const {a,b,c,edit,store,check}=fixture();
  edit(b,['a']); edit(c,['b']);
  assert.throws(()=>check(b),/완료된 작업 없음/);
  a.run=run('a1');
  const ready=check(b);
  b.run={...run('b1'),inputRuns:await verifyInputs(store.data,b,ready,b.workspace)};
  assert.equal(check(c).state.blocked,'');
  a.history=[a.run]; a.run={id:'chat',mode:'discuss',status:'done'};
  assert.equal(check(c).state.blocked,'');
  a.run=run('a2');
  assert.throws(()=>check(c),/갱신/);
  b.run.inputRuns[0].runId='a2';
  assert.equal(check(c).state.blocked,'');
  a.run.worktree='/different';
  assert.throws(()=>check(c),/사본/);
  delete a.run.worktree;
  store.data.projects={'/project':{brief:{revision:1}}};
  assert.throws(()=>check(c),/이전 프로젝트 기준/);
});

test('선행 파일을 원본과 실행할 사본 양쪽에서 검증하고 변경이나 누락을 거부한다',async t=>{
  const root=await temp(t);
  const copy=await temp(t);
  const {a,b,edit,check,store}=fixture(root);
  edit(b,['a']);
  a.outputFiles=['proof.txt'];
  a.run=run('a1');
  assert.throws(()=>check(b),/결과물 검사 필요/);
  const file=join(root,'proof.txt');
  await writeFile(file,'saved');
  a.run.quality=await checkOutputs(root,a.outputFiles);
  a.run.outputPolicy=outputPolicy(a);
  const expected=check(b);
  const verify=workspace=>verifyInputs(store.data,b,expected,workspace);
  assert.deepEqual(await verify(root),[{id:'a',runId:'a1'}]);
  await assert.rejects(verify(copy),/누락/);
  await writeFile(join(copy,'proof.txt'),'saved');
  await verify(copy);
  await writeFile(file,'modified');
  await assert.rejects(verify(root),/내용 변경/);
  await writeFile(file,'saved');
  a.run.id='a2';
  await assert.rejects(verify(root),/상태가 바뀌었습니다/);
  a.verifyCommand='npm test';
  assert.throws(()=>check(b),/검증 설정 변경/);
});

test('경로 정규화와 양쪽 보호 설정, 실행 중인 후속 세션 잠금과 삭제된 연결을 구분한다',()=>{
  const {a,b,c,store,check,edit,state}=fixture();
  a.outputFiles=['결과/Report.txt'];
  b.outputFiles=['결과/report.txt'.normalize('NFD')];
  a.run=run('a1','running');
  assert.equal(check(b),null);
  assert.equal(state(b).states[1].conflicts[0].busy,true);
  edit(b,[],true);
  assert.throws(()=>check(b),/같은 결과물/);
  a.run=null;
  b.run=run('b1','running');
  assert.throws(()=>check(a),/같은 결과물/);
  b.run=null;
  edit(c,['b']);
  c.run=run('c1','running');
  assert.throws(()=>check(b),/사용 중/);
  assert.throws(()=>edit(b,[]),/후속/);
  c.run=null;
  store.data.rooms.splice(store.data.rooms.indexOf(b),1);
  assert.throws(()=>check(c),/연결 해제/);
  edit(c,[]);
  assert.equal(check(c),null);
});

test('연결과 결과물 보호 설정은 앱을 다시 열어도 유지된다',async t=>{
  const path=await temp(t);
  const {a,b}=fixture();
  const store=openStore(path);
  try {
    store.data.rooms.push(a,b);
    saveCoordination(store,b,{version:projectCoordination(store.data,b).version,prerequisites:['a'],protectOutputs:true});
  } finally {store.close();}
  const reopened=openStore(path);
  try {
    const target=reopened.data.rooms.find(r=>r.id==='b');
    assert.equal(target.protectOutputs,true);
    assert.deepEqual(target.prerequisites,['a']);
    assert.throws(()=>writeConditions(reopened.data,target),/완료된 작업 없음/);
  } finally {reopened.close();}
});

test('중복 결과물을 참여자에게 알리되 자동 기억이 꺼진 선행 세션의 경로는 검사에만 쓴다',async()=>{
  const {projectPrompt}=await import('../lib/project-board.js');
  const {a,b,store,edit,check}=fixture();
  a.outputFiles=b.outputFiles=['shared.txt'];
  a.run=run('input','running');
  assert.match(projectPrompt(store.data,b),/중복결과물주의.*shared.txt/);
  a.autoSessionMemory=false;
  assert.doesNotMatch(projectPrompt(store.data,b),/shared.txt/);
  a.run.status='done';
  a.run.quality={ok:true,files:[{path:'shared.txt',sha256:'1'.repeat(64)}]};
  edit(b,['a']);
  assert.equal(check(b).inputs.size,1);
  assert.equal(check(b).shareable.size,0);
});

test('후속 작업과 프로젝트 기록은 명령의 실제 통과, 실패, 미완료를 동일하게 구분한다', async () => {
  const { projectBoard } = await import('../lib/project-board.js');
  const { recordWorkflowHandoff } = await import('../lib/project-memory.js');
  const { a, b, edit, check, store } = fixture();
  edit(b, ['a']);
  a.verifyCommand = 'npm test';
  a.run = { ...run('a1'), workflowId: 'w', taskIds: ['gate'] };
  assert.throws(() => check(b), /단계 기록 누락/);
  a.tasks = [{ id: 'gate', title: '확인', workflowId: 'w', commandGate: true, requiresCommand: true, phase: 'verify', status: 'done' }];
  for (const [verification, status] of [
    [undefined, 'not_run'],
    [{ ok: true }, 'not_run'],
    [{ ok: false, status: 'not_run', exitCode: 126 }, 'not_run'],
    [{ ok: true, status: 'not_run', exitCode: 0 }, 'not_run'],
    [{ ok: true, skipped: 1, exitCode: 0 }, 'not_run'],
    [{ ok: true, status: 'passed', exitCode: 1 }, 'failed'],
    [{ ok: false, status: 'failed', exitCode: 1 }, 'failed'],
    [{ ok: true, exitCode: 0 }, 'passed'],
    [{ ok: true, status: 'passed', exitCode: 0 }, 'passed'],
  ]) {
    a.run.verification = verification;
    recordWorkflowHandoff(a, a.run, '2026-12-16');
    assert.equal(a.handoffs.at(-1).check, status);
    assert.deepEqual(a.handoffs.at(-1).verified, status === 'passed' ? ['확인'] : []);
    assert.equal(projectBoard(store.data, a).rooms[0].check, status);
    if (status === 'passed') assert.equal(check(b).state.blocked, '');
    else assert.throws(() => check(b), /검증 명령 확인 필요/);
  }
});
