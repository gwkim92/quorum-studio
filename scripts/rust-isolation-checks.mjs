import test from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync, realpathSync, writeFileSync, symlinkSync, unlinkSync } from 'node:fs';
import { join } from 'node:path';
import { setTimeout as wait } from 'node:timers/promises';
import { nativeServer, workspace } from './rust-native-fixture.mjs';

const grant={write:true,isolate:true};
const name=id=>'rooms/'+id+'/';
const ask=(api,id,job)=>api(name(id)+'message',{...grant,auto:true,text:'job-'+job,agents:['claude']});
async function poll(check){
  for(let i=0;i<350;i++){
    const result=await check();
    if(result)return result;
    await wait(50);
  }
  assert.fail('Timed out waiting for isolated run');
}
const final=(api,id)=>poll(async()=>{
  const room=(await api('state')).rooms.find(r=>r.id===id);
  if(room.run?.status && room.run.status!=='running')return room;
});
async function fixture(t){
  const dir=workspace(t);
  const project=join(dir,'project');
  const git=execFileSync('/bin/sh',['-c','command -v git'],{encoding:'utf8'}).trim();
  symlinkSync(git,join(dir,'git'));
  function run(...args){
    return execFileSync(git,args,{cwd:project,env:{HOME:dir,PATH:process.env.PATH,GIT_CONFIG_NOSYSTEM:'1'},encoding:'utf8'}).trim();
  }
  const put=(file,content='mark')=>writeFileSync(join(dir,file),content);
  const clear=file=>unlinkSync(join(dir,file));
  const text=file=>readFileSync(join(project,file),'utf8');
  const calls=job=>readFileSync(join(dir,job+'.log'),'utf8').trim().split('\n').map(line=>JSON.parse(line));
  put('fake-home');
  put('claude',readFileSync(new URL('./fixtures/native-edit.mjs',import.meta.url),'utf8').replace('#!/usr/bin/env node','#!'+process.execPath));
  put('project/shared.txt','initial\n');
  run('init','-q','-b','main');
  run('add','.');
  run('-c','user.name=Fixture','-c','user.email=test@example.invalid','commit','-qm','base');
  const base=run('rev-parse','HEAD');
  const app=await nativeServer(t,dir,['--allow-edits']);
  const ids=[];
  for(const title of ['첫째','둘째','셋째'])ids.push((await app.api('rooms',{name:title})).id);
  return {dir,project,run,put,clear,calls,text,app,base,ids,api:app.api};
}

test('parallel isolated edits use independent checkouts and publish nonconflicting verified changes',async t=>{
  const {dir,project,run,put,clear,text,base,api,ids:[a,b,c],calls}=await fixture(t);
  put('hold-alpha');put('hold-beta');
  await Promise.all([ask(api,a,'alpha'),ask(api,b,'beta')]);
  await poll(()=>['alpha','beta'].every(job=>existsSync(join(dir,job+'.ready'))));
  assert.equal(run('rev-parse','HEAD'),base);
  // A third session edits the project itself in the meantime.
  await api(name(c)+'message',{text:'job-edit',write:true,agents:['claude']});
  assert.equal((await final(api,c)).run.status,'done');
  assert.ok(calls('edit').every(call=>call.dir===realpathSync(project)));
  clear('hold-alpha');clear('hold-beta');
  const [first,second]=await Promise.all([final(api,a),final(api,b)]);
  assert.notEqual(first.run.worktree.path,second.run.worktree.path);
  for(const [room,job] of [[first,'alpha'],[second,'beta']]){
    assert.equal(room.run.status,'done',room.run.error);
    assert.ok(room.run.merge.changed);
    assert.equal(room.run.merge.retained,false);
    assert.equal(existsSync(room.run.worktree.path),false);
    assert.deepEqual(room.checkpoints.map(c=>c.changes.map(file=>file.path)),[[job+'.txt']]);
    assert.deepEqual(calls(job).map(c=>c.role),['plan','inspect','write','review']);
    assert.ok(calls(job).every(c=>c.dir===room.run.worktree.path));
    assert.equal(text(job+'.txt'),job+' edited\n');
  }
  assert.equal(run('status','--porcelain'),'?? edit.txt');
  assert.equal(run('rev-list','--count','HEAD'),'4');
});

test('same-file conflict is retained across restart, and a new message sets it aside',async t=>{
  const {dir,put,clear,text,app,api,ids:[a,b],calls}=await fixture(t);
  put('conflicting');put('hold-alpha');put('hold-beta');
  await ask(api,a,'alpha');await ask(api,b,'beta');
  await poll(()=>['alpha','beta'].every(job=>existsSync(join(dir,job+'.ready'))));
  clear('hold-alpha');
  assert.equal((await final(api,a)).run.status,'done');
  clear('hold-beta');
  const {run}=await final(api,b);
  assert.equal(run.error,'WORKTREE_CONFLICT');
  assert.equal(text('shared.txt'),'alpha edited\n');
  assert.equal(readFileSync(join(run.worktree.path,'shared.txt'),'utf8'),'beta edited\n');
  await app.close();
  const resumed=await nativeServer(t,dir,['--allow-edits']);
  const send=resumed.api;
  await send(name(b)+'retry',{runId:run.id,write:true},400);
  await send(name(b)+'retry',{runId:run.id,...grant});
  const blocked=await final(send,b);
  assert.equal(blocked.run.error,'WORKTREE_CONFLICT');
  assert.equal(calls('beta').length,4);
  // The same request again starts from the project as it is now.
  await ask(send,b,'beta');
  const {run:next,savedTrees:[row]}=await final(send,b);
  assert.equal(next.status,'done',next.error);
  assert.equal(text('shared.txt'),'beta edited\n');
  assert.equal(row.path,run.worktree.path);
  assert.ok(existsSync(run.worktree.path));
});

test('an unsaved edit in another file neither stops a result nor gets lost',async t=>{
  const {dir,put,clear,text,api,ids:[id],calls,run}=await fixture(t);
  put('hold-dirty');
  await ask(api,id,'dirty');
  await poll(()=>existsSync(join(dir,'dirty.ready')));
  put('project/shared.txt','user edits');
  clear('hold-dirty');
  const done=await final(api,id);
  assert.equal(done.run.status,'done',done.run.error);
  assert.equal(text('shared.txt'),'user edits');
  assert.equal(text('dirty.txt'),'dirty edited\n');
  assert.equal(run('status','--porcelain'),'M shared.txt');
  assert.equal(calls('dirty').length,4);
});

test('review drift requires another independent review, and an unsafe checkout never falls back to direct edits',async t=>{
  const {dir,put,clear,api,text,run,base,ids:[id],calls}=await fixture(t);
  const record=()=>JSON.parse(readFileSync(join(dir,'data','native-rooms.json'),'utf8'));
  const proof=()=>record().rooms.find(r=>r.id===id).nativeRun.proof;
  run('config','filter.example.clean','cat');
  await ask(api,id,'verify');
  const refused=(await final(api,id)).run;
  assert.equal(refused.error,'WORKTREE_UNSAFE');
  assert.equal(refused.refused.setting,'filter.example.clean');
  assert.equal(run('status','--porcelain'),'');
  run('config','--unset','filter.example.clean');
  put('project/local-file');
  put('change-review','shared.txt');
  const {runId}=await ask(api,id,'verify');
  const {run:blocked}=await final(api,id);
  assert.equal(blocked.error,'REVIEW_BLOCKED');
  assert.equal(proof().cause,'source_changed');
  assert.match(proof().detail,/shared\.txt/u);
  assert.equal(run('rev-parse','HEAD'),base);
  assert.equal(calls('verify').length,4);
  // A test may leave a new file behind. That only costs a second review.
  put('change-review','extra.txt');
  await api(name(id)+'retry',{runId,...grant});
  const {run:done}=await final(api,id);
  assert.equal(done.status,'done',done.error);
  assert.ok(proof().notes.some(note=>note.includes('extra.txt')));
  for(const file of ['shared.txt','extra.txt'])assert.equal(text(file),'// changed during review\n');
  assert.deepEqual(calls('verify').map(c=>c.role),['plan','inspect','write','review','review','review']);
});

test('stopped isolated edit survives restart and resumes the same checkout without replaying completed steps',async t=>{
  const {dir,project,put,clear,calls,text,app,api,base,run,ids:[id]}=await fixture(t);
  put('hold-pause');
  const {runId}=await ask(api,id,'pause');
  await poll(()=>existsSync(join(dir,'pause.ready')));
  await api(name(id)+'stop',{runId});
  const stopped=(await final(api,id)).run;
  assert.equal(stopped.status,'stopped');
  assert.equal(stopped.error,'STOPPED');
  assert.deepEqual(stopped.steps.map(s=>s.status),['done','done','stopped','waiting']);
  const copy=stopped.worktree.path;
  assert.equal(readFileSync(join(copy,'pause.txt'),'utf8'),'pause edited\n');
  assert.equal(existsSync(join(project,'pause.txt')),false);
  assert.equal(run('rev-parse','HEAD'),base);
  await app.close();

  const {api:send}=await nativeServer(t,dir,['--allow-edits']);
  const restored=(await send('state')).rooms.find(r=>r.id===id).run;
  assert.deepEqual(restored,stopped);
  assert.deepEqual(calls('pause').map(c=>c.role),['plan','inspect','write']);
  clear('hold-pause');
  await send(name(id)+'retry',{runId,...grant});
  const done=(await final(send,id)).run;
  assert.equal(done.status,'done',done.error);
  assert.equal(done.worktree.path,copy);
  assert.ok(calls('pause').every(c=>c.dir===copy));
  assert.deepEqual(calls('pause').map(c=>c.role),['plan','inspect','write','write','review']);
  assert.equal(text('pause.txt'),'pause edited\n');
  assert.equal(run('rev-list','--count','HEAD'),'2');
  assert.equal(run('status','--porcelain'),'');
  await poll(()=>!existsSync(copy));
});
