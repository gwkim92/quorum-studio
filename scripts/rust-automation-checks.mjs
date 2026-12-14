// Isolated native host and simulated CLIs only. No real accounts, devices,
// project, background service or user schedules participate in these checks.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {existsSync, mkdirSync, readFileSync, renameSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import test from 'node:test';
import {nativeServer, workspace} from './rust-native-fixture.mjs';

const path = id => 'rooms/'+encodeURIComponent(id)+'/';
const make = (props={}) => ({action:'create',name:'검토',prompt:'변경 확인',schedule:'manual',
  provider:'claude',offsetMinutes:540,confirmed:true,...props});
const commands = dir => readFileSync(join(dir,'project','calls.jsonl'),'utf8').trim().split('\n').map(line=>JSON.parse(line));
function online(dir){
  for(const [name,probe,output] of [
    ['codex','login status','Logged in using fixture'],
    ['claude','auth status --json','{"loggedIn":true}'],
    ['agy','models','test-v1\tTest Model'],
  ]){
    const file=join(dir,name);
    const source=readFileSync(file,'utf8');
    const marker="if (dirname(file) !== process.env.HOME || !existsSync('.fixture'))";
    assert.ok(source.includes(marker));
    writeFileSync(file,source.replace(marker,[
      'if (dirname(file) !== process.env.HOME) process.exit(2);',
      'if (args.join(" ")==='+JSON.stringify(probe)+') {console.log('+JSON.stringify(output)+');process.exit(0);}',
      marker,
    ].join('\n')));
  }
}

test('native scheduling requires local confirmation, enforces read-only execution and excludes old prompts',async t=>{
  const dir=workspace(t);
  const {api,until,origin}=await nativeServer(t,dir,['--allow-edits']);
  const {id}=await api('rooms',{name:'예약'});
  const route=path(id)+'automation';
  const unauth=await fetch(origin+'/api/'+route,{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify(make())});
  assert.equal(unauth.status,403);
  for(const payload of [{confirmed:false},{write:true},{mcp:'blender'},{agents:['codex']},{provider:'anti'},
    {schedule:'every-second'},{schedule:'once',atMs:Date.now()-10},{schedule:'daily:25:99'},
    {offsetMinutes:900},{prompt:'  '},{project:'/tmp'}]){
    assert.equal((await api(route,make(payload),400)).error,'INVALID_INPUT');
  }
  await api(path(id)+'message',{text:'previous private prompt',agents:['codex']});
  await until(r=>r.run?.status==='done');
  const {id:job}=await api(route,make());
  const run={action:'run',id:job,confirmed:true};
  await api(route,{...run,confirmed:false},400);
  await api(route,{...run,write:true},400);
  await api(route,{action:'enable',id:job,enabled:false});
  await api(route,run,400);
  await api(route,{action:'enable',id:job,enabled:true});
  const {runId}=await api(route,run);
  const room=await until(r=>r.run?.id===runId&&r.run.status==='done');
  assert.equal(room.automations[0].lastStatus,'done');
  assert.equal(room.automations[0].nextAt,null);
  assert.equal(room.run.automationId,job);
  assert.equal(room.run.write,false);
  assert.equal(room.run.mcp,null);
  assert.deepEqual(room.run.pool,['claude']);
  const calls=commands(dir);
  const args=calls.find(v=>v.provider==='claude').args;
  assert.equal(args[args.indexOf('--tools')+1],'Read,Glob,Grep');
  const prompt=calls.filter(v=>v.prompt).at(-1).prompt;
  assert.match(prompt,/변경 확인/);
  assert.doesNotMatch(prompt,/previous private prompt/);
  await api(route,{action:'delete',id:job},400);
  await api(route,{action:'delete',id:job,confirmed:true});
  assert.deepEqual((await api('rooms'))[0].automations,[]);
});

test('native deadline claims once, skips expired work after downtime and never imports authority',async t=>{
  const dir=workspace(t);
  online(dir);
  const app=await nativeServer(t,dir);
  const {id}=await app.api('rooms',{name:'기록',coordinator:'anti'});
  const route=path(id)+'automation';
  const {id:job}=await app.api(route,make({schedule:'once',provider:'auto',atMs:Date.now()+1000}));
  const record=await app.until(r=>r.run?.status==='done');
  assert.equal(record.run.automationId,job);
  assert.deepEqual(record.run.pool,['codex','claude']);
  assert.equal(record.automations[0].enabled,false);
  assert.equal(record.automations[0].nextAt,null);
  const recurring=await app.api(route,make({schedule:'interval:30m'}));
  await app.close();
  const store=join(dir,'data','native-rooms.json');
  const saved=JSON.parse(readFileSync(store,'utf8'));
  const missed=Date.now()-6*86400000;
  saved.rooms[0].nativeAutomations[1].nextAt=missed;
  delete saved.checksum;
  saved.checksum=createHash('sha256').update(JSON.stringify(saved)).digest('hex');
  writeFileSync(store,JSON.stringify(saved));
  const restart=await nativeServer(t,dir);
  const recovered=await restart.until(r=>r.automations[1]?.skipReason==='missed');
  assert.equal(recovered.automations[1].skippedAt,missed);
  assert.ok(recovered.automations[1].nextAt>Date.now());
  assert.equal(recovered.run.id,record.run.id);
  assert.equal(commands(dir).filter(v=>v.prompt).length,1);
  await restart.api(route,{action:'enable',id:recurring.id,enabled:false});
  await restart.close();
  const backup=join(dir,'previous');
  renameSync(join(dir,'data'),backup);
  const imported=await nativeServer(t,dir,['--import',join(backup,'native-rooms.json')]);
  const [copy]=await imported.api('rooms');
  assert.equal(copy.automations?.length||0,0);
  assert.deepEqual(copy.routing.rows,[]);
  assert.equal(copy.run,null);
  await imported.api(route,{action:'run',id:job,confirmed:true},400);
});

test('native automatic assignment uses observed history and respects explicit lead, agent and opt-out',async t=>{
  const dir=workspace(t);
  online(dir);
  const {api,until}=await nativeServer(t,dir);
  const {id}=await api('rooms',{name:'배정'});
  const route=path(id);
  const ask=async opts=>{
    const {runId}=await api(route+'message',{text:'안녕',auto:true,...opts});
    return until(r=>r.run?.id===runId&&r.run.status==='done');
  };
  const manual={agents:['claude']};
  await ask(manual);
  await ask(manual);
  const recorded=await ask(manual);
  const [sample]=recorded.routing.rows;
  assert.equal(sample.model,'fixture-v1');
  assert.equal(sample.count,3);
  assert.equal(sample.successes,3);
  assert.equal(sample.tokens,null);
  assert.ok(sample.ms>0);
  const ranked=await ask({});
  assert.equal(ranked.run.steps[0].agent,'claude');
  assert.equal(ranked.run.routing[0].from.agent,'codex');
  assert.equal(ranked.run.routing[0].to.agent,'claude');
  assert.equal((await ask({agents:['codex']})).run.steps[0].agent,'codex');
  await api(route+'settings',{coordinator:'anti'});
  assert.equal((await ask({})).run.steps[0].agent,'anti');
  await api(route+'settings',{coordinator:'auto'});
  await api(route+'routing',{enabled:'true'},400);
  await api(route+'routing',{enabled:true,rows:[]},400);
  const before=(await api('rooms'))[0].routing.rows;
  await api(route+'routing',{enabled:false});
  const off=await ask({});
  assert.equal(off.run.steps[0].agent,'codex');
  assert.equal(off.routing.enabled,false);
  assert.deepEqual(off.routing.rows,before);
});

test('busy, unfinished and replaced workspaces never receive a scheduled prompt',async t=>{
  const dir=workspace(t);
  const project=join(dir,'project');
  writeFileSync(join(project,'.fixture'),'hang');
  const app=await nativeServer(t,dir);
  const {id}=await app.api('rooms',{name:'작업 유지'});
  const route=path(id)+'automation';
  const {runId}=await app.api(path(id)+'message',{agents:['claude'],text:'사람이 요청한 작업'});
  const manual=await app.api(route,make());
  const now={action:'run',confirmed:true,id:manual.id};
  await app.api(route,now,409);
  await app.api(route,make({schedule:'once',atMs:Date.now()+1000}));
  const room=await app.until(r=>r.automations?.[1]?.skipReason==='busy');
  assert.equal(room.run.id,runId);
  assert.equal(room.run.status,'running');
  assert.equal(room.automations[1].enabled,false);
  await app.api(path(id)+'stop',{runId});
  await app.until(r=>r.run.status==='stopped');
  await app.api(route,now,409);
  const original=join(dir,'previous-project');
  renameSync(project,original);
  mkdirSync(project);
  writeFileSync(join(project,'.fixture'),'normal');
  assert.equal((await app.api(route,now,400)).error,'WRONG_PROJECT');
  assert.equal(existsSync(join(project,'calls.jsonl')),false);
  await app.close();
  const reopened=await nativeServer(t,dir);
  assert.deepEqual((await reopened.api('rooms'))[0].automations,[]);
});
