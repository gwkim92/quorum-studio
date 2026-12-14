import assert from 'node:assert/strict';
import {createHash,randomUUID} from 'node:crypto';
import {readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import test from 'node:test';
import {setTimeout as wait} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';

const digest = s => createHash('sha256').update(s).digest('hex');

async function finish(classic,path,runId) {
  for (let i=0;i<200;i++) {
    const room=await classic(path);
    if (room.run?.id===runId && room.run.status!=='running') {
      assert.equal(room.run.status,'done',room.run.error);
      assert.equal(room.run.write,false);
      return room;
    }
    await wait(35);
  }
  assert.fail('summary timed out');
}

test('only the pending synthesis can reuse complete read-only audit findings', async t=>{
  const {dir,projects,home,start}=fixture(t);
  const workspace=projects[0].root;
  const agents=['claude','codex','anti','claude'];
  const names=['runtime','integrations','recovery','summary'];
  function seed(kind) {
    const id=randomUUID(),runId=randomUUID(),batch=randomUUID();
    const steps=names.map((stepId,i)=>({stepId,agent:agents[i],taskId:randomUUID(),title:stepId,
      instruction:'inspect '+stepId,role:'review',approvalStep:true,write:false,
      status:i===3?'waiting':'failed',dependsOn:i===3?names.slice(0,3):[]}));
    const messages=steps.slice(0,3).map((s,i)=>({id:randomUUID(),author:s.agent,runId,nativeBatch:batch,
      nativeStep:s.stepId,taskId:s.taskId,stepId:s.stepId,text:'evidence-'+i,nativeReview:false}));
    if(kind==='missing')messages.pop();
    if(kind==='stale')messages[0].runId='stale';
    if(kind==='partial')messages[1].interrupted=true;
    if(kind==='transport')messages[2].text='⚠ NOT_FOUND (code 404): Requested entity was not found.';
    if(kind==='mixed')steps[1].error='QUOTA_LIMIT';
    if(kind==='complete')steps[0].error='REVIEW_BLOCKED';
    if(kind==='editing')Object.assign(steps[0],{write:true,role:'work'});
    const tasks=steps.map((s,i)=>({id:s.taskId,stepId:s.stepId,agent:s.agent,workflowId:batch,
      dependsOn:s.dependsOn,phase:'verify',title:s.title,instruction:s.instruction,attempts:i===3?0:1,
      status:i===3?'blocked':'error',blockedReason:i===3?'dependency':null,messages:messages.filter(m=>m.taskId===s.taskId)}));
    const nativeRun={id:runId,classic:true,batch,workflowId:batch,automatic:true,mode:'work',action:'work',
      requestedMode:'auto',text:'inspect',hasWorkspace:true,discover:false,write:true,requiresEdit:true,
      pool:['claude','codex','anti'],coordinator:'claude',profiles:{},attachments:[],status:'failed',error:'REVIEW_BLOCKED',steps};
    return {id,name:kind,workspace,history:[],sessions:{},messages,tasks,nativeRun};
  }
  const rooms=['complete','missing','stale','partial','editing','transport','mixed'].map(seed);
  const data={version:1,rooms,nativeProject:workspace};
  const file=join(dir,'projects',digest(workspace),'native-rooms.json');
  writeFileSync(file,JSON.stringify({...data,checksum:digest(JSON.stringify(data))}));
  writeFileSync(join(home,'claude'),`#!/bin/sh
/bin/cat > "$HOME/prompt"
echo summary >> "$HOME/calls"
echo '{"type":"result","result":"검토 완료. 개선 필요 사항이 있습니다."}'
`,{mode:0o700});
  const {classic}=await start();
  for(const room of rooms.slice(1)){
    const body={taskId:room.tasks[3].id,reportsOnly:true};
    await classic('rooms/'+room.id+'/retry-task',{body,status:409});
  }
  const path='rooms/'+rooms[0].id;
  const {runId}=await classic(path+'/retry-task',{body:{taskId:rooms[0].tasks[3].id,reportsOnly:true},status:202});
  const done=await finish(classic,path,runId);
  assert.deepEqual(done.tasks.map(t=>t.status),['done','done','done','done']);
  assert.deepEqual(done.tasks.map(t=>t.attempts),[1,1,1,1]);
  assert.equal(readFileSync(join(home,'calls'),'utf8').trim(),'summary');
  const prompt=readFileSync(join(home,'prompt'),'utf8');
  for(const i of [0,1,2])assert.ok(prompt.includes('evidence-'+i));
  assert.doesNotMatch(prompt,/VERIFY_VERDICT PASS/);
  const stored=JSON.parse(readFileSync(file,'utf8')).rooms.find(r=>r.id===rooms[0].id);
  assert.equal(stored.messages.filter(m=>m.nativeReview===false).length,3);
  assert.ok(stored.nativeRun.steps.every(s=>!s.error));
});

test('automatic inspection accepts a defect report without requiring edit approval', async t=>{
  const {home,projects,start}=fixture(t);
  const workspace=projects[0].root;
  const tasks=['inspect','summary'].map((stepId,i)=>({
    agent:'claude',title:stepId,stepId,instruction:'확인한 문제를 정리하세요.',
    phase:'verify',dependsOn:i?['inspect']:[],computerUse:false,
  }));
  const decision={type:'result',structured_output:{action:'work',message:'점검합니다.',tasks}};
  writeFileSync(join(home,'decision'),JSON.stringify(decision)+'\n');
  writeFileSync(join(home,'claude'),`#!/bin/sh
case "$*" in
  "auth status --json") echo '{"loggedIn":true}';;
  *--json-schema*) /bin/cat >/dev/null; /bin/cat "$HOME/decision";;
  *Edit*|*Write*|*Bash*) exit 2;;
  *) /bin/cat >> "$HOME/reviews"; echo '{"type":"result","result":"실제 결함을 확인했습니다. 수정이 필요합니다."}';;
esac
`,{mode:0o700});
  const {classic}=await start();
  const name='검토 전용';
  const room=await classic('rooms',{body:{name,workspace},status:201});
  const path='rooms/'+room.id;
  await classic(path+'/settings',{body:{name,workspace,enabledAgents:['claude']}});
  const {runId}=await classic(path+'/message',{body:{text:'그래 진행해',mode:'auto',write:true},status:202});
  const done=await finish(classic,path,runId);
  assert.deepEqual(done.tasks.map(t=>t.status),['done','done']);
  const prompts=readFileSync(join(home,'reviews'),'utf8');
  assert.match(prompts,/실제 결함을 확인했습니다/u);
  assert.doesNotMatch(prompts,/VERIFY_VERDICT PASS/);
});

test('stopping a parallel discussion preserves a peer failure and retry clears both notices', async t => {
  const {dir, home, projects, start} = fixture(t);
  const workspace = projects[1].root;
  const scenario = join(workspace, '.fixture');
  writeFileSync(scenario, 'hang');
  const fake = readFileSync(new URL('./fixtures/provider-cli.mjs', import.meta.url), 'utf8')
    .replace('#!/usr/bin/env node', '#!' + process.execPath);
  writeFileSync(join(home, 'codex'), fake, {mode:0o700});
  writeFileSync(join(home, 'claude'), `#!/bin/sh
/bin/cat >/dev/null
if [ "$(/bin/cat .fixture)" = hang ]; then
  echo '{"type":"result","is_error":true,"error":{"type":"usage_limit_reached"}}'
  exit 1
fi
echo '{"type":"result","result":"restored peer"}'
`, {mode:0o700});
  const {classic} = await start();
  const room = await classic('rooms', {body:{name:'병렬 검토',workspace},status:201});
  const path = 'rooms/' + room.id;
  const {runId} = await classic(path+'/message', {body:{mode:'discuss',text:'@코덱 @클로 확인해줘'},status:202});
  const file = join(dir,'projects',digest(workspace),'native-rooms.json');
  const readRun = () => JSON.parse(readFileSync(file,'utf8')).rooms.find(r => r.id === room.id).nativeRun;
  for (let i=0; i<125 && !readRun().steps.some(s=>s.error==='QUOTA_LIMIT'); i++) await wait(40);
  const wave = readRun();
  assert.equal(wave.steps.find(s=>s.agent==='claude')?.error,'QUOTA_LIMIT');
  assert.equal(wave.steps[0].status,'running');
  await classic(path+'/stop',{body:{runId}});
  let stopped;
  for (let i=0;i<125;i++) {
    stopped = await classic(path);
    if (stopped.run.status==='stopped') break;
    await wait(40);
  }
  assert.equal(stopped.run.status,'stopped');
  const failures = stopped.messages.filter(m=>m.runId===runId && m.failure);
  assert.deepEqual(failures.map(m=>[m.author,m.failure.kind]),[['codex','stopped'],['claude','quota']]);
  writeFileSync(scenario, 'normal');
  const retry = await classic(path+'/retry-message',{body:{messageId:failures[0].id},status:202});
  const done = await finish(classic,path,retry.runId);
  assert.deepEqual(done.messages.filter(m=>m.runId===runId && m.failure).map(m=>m.failure.retryable),[false,false]);
  assert.ok(readRun().steps.every(s=>s.status==='done' && !s.error));
});
