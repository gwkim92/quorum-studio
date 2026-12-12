import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, realpath, rm, symlink, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { previewTransfer, saveTransfer, checkTransferApproval } from '../lib/project-transfer.js';
import { projectBoard, projectBrief, saveProjectBrief } from '../lib/project-board.js';
import { portableProject } from '../public/project-board.js';
import { autoOffer, checkDecision } from '../lib/collab-decision.js';
import { checkOutputs } from '../lib/output-checks.js';
import { orderPlanSteps } from '../lib/collab-protocol.js';

async function fixture(t) {
  const root = await realpath(await mkdtemp(join(tmpdir(), 'quorum-transfer-')));
  t.after(() => rm(root, {recursive:true,force:true}));
  const file = join(root,'proof.txt');
  await writeFile(file, 'checked');
  const room = {id:'destination', workspace:root, name:'대상', enabledAgents:['codex','claude'], coordinator:'codex',
    tasks:[], messages:[], sessions:{}, run:null};
  const store = {data:{rooms:[room]},save(){}};
  saveProjectBrief(store,room,{workspace:root,revision:0,goal:'기존 목표',decisions:'기존 결정',criteria:''});
  const quality = await checkOutputs(root, ['proof.txt']);
  const source = { ...room, id:'source', name:'이전 세션', workspace:'/elsewhere',
    run:{id:'prior',status:'partial',workflowId:'f',projectRevision:4,quality},
    tasks:['확인','작성','발표','최종 검사'].map((title,i)=>({title,id:'t'+i,workflowId:'f',stepId:'s'+i,
      dependsOn:i?['s'+(i-1)]:[],status:i===0?'done':'blocked', agent:'anti',projectRevision:4,
      commandGate:i===3,instruction:'DO NOT TRANSFER',session:'hidden-session'})) };
  const origin = {rooms:[source],projects:{'/elsewhere':{brief:{goal:'새 목표',decisions:'새 결정',criteria:'실행 확인',revision:4}}}};
  const document = JSON.parse(JSON.stringify(portableProject(projectBoard(origin,source))));
  const input = {document,sourceIndex:0};
  const preview = () => previewTransfer(store.data,room,input);
  const choices = v => ({ ...input,key:v.key,fields:['goal'],assignments:v.tasks.map(t=>t.agent) });
  return {root,room,file,store,input,preview,choices,source:document.rooms[0]};
}

test('v1 왕복에서 선택한 기준만 저장하고 미완료 작업을 로컬 의존 관계와 독립 검증자로 연결한다',async t=>{
  const {room,store,preview,choices,source} = await fixture(t);
  source.steps[1].instruction = 'DO NOT TRANSFER';
  source.verifyCommand = 'FORBIDDEN';
  source.fullAccess = true;
  source.sessions = {codex:'hidden-session'};
  const before = structuredClone(store.data);
  const view = await preview();
  assert.deepEqual(store.data,before);
  assert.equal(view.comparison[0].status,'same');
  assert.deepEqual(view.tasks.map(s=>s.title),['인수한 작업과 현재 파일 대조','작성','발표','현재 프로젝트 기준으로 최종 검증']);
  assert.deepEqual(view.tasks[2].dependsOn,[view.tasks[1].stepId]);
  assert.equal(view.tasks.at(-1).agent,'claude');
  const plan = saveTransfer(store,room,view,choices(view));
  assert.equal(plan.status,'pending');
  assert.ok(orderPlanSteps(plan.tasks));
  assert.equal(room.run,null);
  assert.equal(room.tasks.length,0);
  assert.equal(room.fullAccess,undefined);
  assert.equal(plan.transfer.project,'elsewhere');
  assert.doesNotMatch(JSON.stringify(plan),/DO NOT TRANSFER|FORBIDDEN|hidden-session|\/elsewhere/);
  const brief = projectBrief(store.data,room);
  assert.equal(brief.goal,'새 목표');
  assert.equal(brief.decisions,'기존 결정');
  assert.equal(brief.criteria,'');
  assert.equal(brief.revision,2);
  const ctx={ coordinator:'codex',enabled:room.enabledAgents,plan,hasWorkspace:true,workspace:room.workspace };
  assert.equal(autoOffer(ctx).available.includes('approve'),false);
  assert.equal(checkDecision({action:'approve',planTaskIds:[]},ctx).ok,false);
  await checkTransferApproval(store.data,room);
  await assert.rejects(preview(),{status:409});
});

test('작업 폴더 밖의 경로, 손상된 인수인계, 인증 정보, 중복 및 순환 의존 관계는 가져오지 않는다',async t=>{
  const {room,store,input} = await fixture(t);
  for (const mutate of [
    d=>d.schemaVersion=2,d=>d.brief.goal='token=private',d=>d.rooms[0].steps[1].dependsOn=['s2'],
    d=>d.rooms[0].steps[1].stepId='s0',d=>d.rooms[0].steps[0].dependsOn=['missing'],
    d=>d.rooms[0].outputs[0].sha256='invalid',d=>d.rooms[0].outputs[0].path='../escape',
    d=>d.rooms[0].outputs[0].path='.env',d=>d.rooms[0].outputs[0].path='/absolute',
  ]){
    const copy=structuredClone(input);
    mutate(copy.document);
    await assert.rejects(previewTransfer(store.data,room,copy),{status:400});
  }
  assert.equal(room.plan,undefined);
});

test('파일 내용 변경, 누락, 심볼릭 링크와 이전 해시 부재를 구분하며 저장 및 승인 시 다시 확인한다',async t=>{
  const {file,room,root,store,preview,choices,source} = await fixture(t);
  const before=await preview();
  await writeFile(file,'changed');
  const after=await preview();
  assert.equal(after.comparison[0].status,'changed');
  assert.throws(()=>saveTransfer(store,room,after,choices(before)),{status:409});
  await rm(file);
  assert.equal((await preview()).comparison[0].status,'unavailable');
  await writeFile(join(root,'other'),'elsewhere');
  await symlink(join(root,'other'),file);
  assert.equal((await preview()).comparison[0].status,'unavailable');
  await rm(file);
  await writeFile(file,'present');
  delete source.outputs[0].sha256;
  const view=await preview();
  assert.equal(view.comparison[0].status,'unchecked');
  saveTransfer(store,room,view,choices(view));
  await writeFile(file,'after approval screen');
  await assert.rejects(checkTransferApproval(store.data,room),{status:409});
});

test('동시 기준 변경, 실행 중 세션, 담당자 위조와 저장 실패가 기존 상태를 훼손하지 않는다',async t=>{
  const {room,store,preview,choices} = await fixture(t);
  const before=await preview();
  saveProjectBrief(store,room,{workspace:room.workspace,revision:1,goal:'다른 창',decisions:'',criteria:''});
  const next=await preview();
  assert.throws(()=>saveTransfer(store,room,next,choices(before)),{status:409});
  const wrong=choices(next);
  wrong.assignments[0]='anti';
  assert.throws(()=>saveTransfer(store,room,next,wrong),{status:400});
  const prior=structuredClone(store.data);
  store.save=()=>{throw Error('storage')};
  assert.throws(()=>saveTransfer(store,room,next,choices(next)),/storage/);
  assert.deepEqual(store.data,prior);
  room.run={status:'running'};
  await assert.rejects(preview(),{status:409});
});

test('후속 대화 뒤 과거 기록과 공유 세션이 없는 파일도 현재 프로젝트 기준으로 검토한다',async t=>{
  const {room,input,source,preview}=await fixture(t);
  source.steps=[];
  source.history=[{completed:['조사'],remaining:['작성'],revision:3}];
  room.enabledAgents=['claude'];
  const view=await preview();
  assert.ok(view.source.stale && view.source.historical);
  assert.equal(view.tasks[1].title,'작성');
  assert.ok(view.tasks.every(item=>item.agent==='claude'));
  input.document.rooms=[];
  assert.equal((await preview()).tasks[0].phase,'verify');
});

test('기존 마지막 검증을 중복하지 않고 대상 권한이 달라지면 승인 전에 차단한다',async t=>{
  const {room,source,store,preview,choices}=await fixture(t);
  source.steps[2].phase='verify';
  const view=await preview();
  assert.equal(view.tasks.filter(task=>task.phase==='verify').length,1);
  assert.equal(view.tasks.at(-1).title,'발표');
  saveTransfer(store,room,view,choices(view));
  room.fullAccess=true;
  await assert.rejects(checkTransferApproval(store.data,room),{status:409});
});

test('인수인계 계획의 로컬 검토 후 선행 관계 변경은 다시 승인을 요구한다', async t => {
  const { room, store, preview, choices } = await fixture(t);
  const first = await preview();
  store.data.rooms.push({ id: 'parent', workspace: room.workspace, tasks: [], messages: [] });
  assert.equal((await preview()).key, first.key);
  room.prerequisites = ['parent'];
  const connected = await preview();
  assert.throws(() => saveTransfer(store, room, connected, choices(first)), { status: 409 });
  saveTransfer(store, room, connected, choices(connected));
  await checkTransferApproval(store.data, room);
  room.prerequisites = [];
  await assert.rejects(checkTransferApproval(store.data, room), { status: 409 });
});
