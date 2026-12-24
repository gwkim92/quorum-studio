// The only provider in these checks is an isolated recorder under the fixture HOME.
import assert from 'node:assert/strict';
import {mkdirSync, writeFileSync, existsSync, readFileSync} from 'node:fs';
import {join} from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';

async function waitRoom(api, path, done, tries=500) {
  for(let n=0;n<tries;n++){
    const room=await api(path);
    if(done(room)) return room;
    await delay(60);
  }
  assert.fail('The isolated job did not reach the expected state');
}

test('preflight: host grants require the current room and project and survive only in that room',async t=>{
  const {projects,start}=fixture(t);
  let {classic,close}=await start();
  const workspace=projects[0].root;
  const create=async (root,name)=>(await classic('rooms',{body:{name,workspace:root,enabledAgents:['codex','anti']},status:201})).id;
  const id=await create(workspace,'Check');
  const peer=await create(workspace,'Peer');
  const readOnly=await create(projects[1].root,'Read');
  const path='rooms/'+id+'/preflight';
  const confirm={confirmRoom:id,workspace,alwaysHost:true};
  assert.equal((await classic(path)).alwaysHost,false);
  await classic(path,{body:{alwaysHost:true},status:403});
  await classic(path,{body:{...confirm,workspace:projects[1].root},status:403});
  await classic(path,{body:{...confirm,confirmRoom:peer},status:403});
  await classic('rooms/'+readOnly+'/preflight',{body:{...confirm,workspace:projects[1].root,confirmRoom:readOnly},status:403});
  await classic(path,{body:confirm});
  assert.equal((await classic('rooms/'+peer+'/preflight')).alwaysHost,false);
  assert.equal((await classic(path)).agents.length,2);
  await close();
  ({classic}=await start());
  assert.equal((await classic(path)).alwaysHost,true);
  await classic(path,{body:{...confirm,alwaysHost:false}});
  assert.equal((await classic(path)).alwaysHost,false);
});

test('preflight: check the declared inputs before dispatch, then resume once when ready',async t=>{
  const {home,projects,start}=fixture(t);
  const workspace=projects[0].root;
  mkdirSync(join(workspace,'.quorum'));
  writeFileSync(join(workspace,'.quorum','preflight.json'),JSON.stringify({requiredFiles:['ready.txt']}));
  const record=join(home,'writer-called');
  writeFileSync(join(home,'claude'),'#!'+process.execPath+'\n'+
    'const fs=require("node:fs"); if(process.argv.includes("auth")) console.log(JSON.stringify({loggedIn:true}));'+
    'else {fs.readFileSync(0); fs.appendFileSync(__dirname+"/writer-called","x"); console.log(JSON.stringify({type:"result",structured_output:{message:"실행 확인",status:"blocked",reason:"external",need:"userAction"}}))}',{mode:0o700});
  const {classic}=await start();
  const {id}=await classic('rooms',{body:{workspace,name:'Resume',enabledAgents:['claude']},status:201});
  const path='rooms/'+id;
  const {runId}=await classic(path+'/message',{body:{mode:'work',text:'@클로 check file'},status:202});
  const blocked=await waitRoom(classic,path,r=>r.run?.id===runId && r.run.status!=='running');
  assert.equal(blocked.run.error,'PROJECT_PREREQUISITES');
  assert.equal(blocked.run.status,'blocked');
  assert.equal(existsSync(record),false);
  const endpoint=path+'/preflight';
  const first=await classic(endpoint);
  assert.equal(first.canWatch,true,JSON.stringify(first));
  assert.ok(first.checks.some(c=>c.label==='ready.txt' && c.required && c.status==='missing'));
  await classic(endpoint,{body:{watch:true,runId:'stale'},status:409});
  await classic(endpoint,{body:{watch:true,runId}});
  await classic(endpoint,{body:{watch:false,runId}});
  assert.equal((await classic(endpoint)).watching,false);
  await classic(endpoint,{body:{watch:true,runId}});
  assert.equal((await classic(endpoint)).watching,true);
  writeFileSync(join(workspace,'ready.txt'),'ready');
  // The host looks every 15 seconds, and later on a busy machine.
  const resumed=await waitRoom(classic,path,r=>r.run?.id!==runId && r.run?.status!=='running',2000);
  assert.ok(resumed.messages.some(m=>m.retryOf===runId));
  assert.equal((await classic(endpoint)).watching,false);
  assert.equal(readFileSync(record,'utf8'),'x');
});

test('preflight: foreground retry applies the current host choice even to an older blocked task',async t=>{
  const {home,projects,start}=fixture(t);
  const workspace=projects[0].root;
  const record=join(home,'attempts');
  writeFileSync(join(home,'claude'),'#!'+process.execPath+'\n'+
    'const fs=require("node:fs"); if(process.argv.includes("auth")) console.log(JSON.stringify({loggedIn:true}));'+
    'else {fs.readFileSync(0); fs.appendFileSync(__dirname+"/attempts",process.argv.includes("bypassPermissions")?"H":"W"); console.log(JSON.stringify({type:"result",structured_output:{message:"기기 확인 대기",status:"blocked",reason:"external",need:"userAction"}}))}',{mode:0o700});
  const {classic}=await start();
  const {id}=await classic('rooms',{body:{workspace,name:'Retry',enabledAgents:['claude']},status:201});
  const path='rooms/'+id;
  const run=async (endpoint,body)=>{
    const {runId}=await classic(path+'/'+endpoint,{body,status:202});
    const room=await waitRoom(classic,path,r=>r.run?.id===runId && r.run.status!=='running');
    assert.equal(room.run.status,'blocked');
    return room.tasks.find(t=>t.runId===runId && t.status==='blocked');
  };
  const task=await run('message',{mode:'work',text:'@클로 verify on device'});
  assert.equal(task.canRetryHost,true);
  await classic(path+'/preflight',{body:{confirmRoom:id,workspace,alwaysHost:true}});
  const retry=await run('retry-task',{taskId:task.id});
  assert.equal(readFileSync(record,'utf8'),'WH');
  await classic(path+'/preflight',{body:{confirmRoom:id,workspace,alwaysHost:false}});
  await run('retry-task',{taskId:retry.id});
  assert.equal(readFileSync(record,'utf8'),'WHW');
});
