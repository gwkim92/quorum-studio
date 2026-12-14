import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdirSync,readFileSync,realpathSync,symlinkSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import test from 'node:test';
import {binary,nativeServer,workspace} from './rust-native-fixture.mjs';

function two(t) {
  const dir=workspace(t),second=join(dir,'second');
  mkdirSync(second);
  writeFileSync(join(second,'.fixture'),'normal');
  return {dir,second,flags:['--project',second,'--allow-edits']};
}
function inProject(server,id){
  return async(path,data,status=200)=>{
    const res=await fetch(server.origin+'/api/'+path,{
      method:data?'POST':'GET',
      headers:{...server.headers,'x-quorum-project':id,'content-type':'application/json'},
      body:data?JSON.stringify(data):undefined
    });
    const result=await res.json();
    assert.equal(res.status,status,result.error);
    return result;
  };
}

test('projects require local access and an exact scope before reading, writing or adding folders',async t=>{
  const {dir,second,flags}=two(t);
  const first=await nativeServer(t,dir,flags);
  assert.equal((await fetch(first.origin+'/api/projects')).status,403);
  const {projects,canAdd}=await first.api('projects');
  assert.equal(canAdd,false);
  assert.deepEqual(projects.map(p=>[p.name,p.active,p.edits]),[['project',true,true],['second',false,true]]);
  assert.equal(projects[1].project,realpathSync(second));
  await first.api('projects',{action:'choose',root:dir},process.platform==='darwin'?400:404);
  await first.api('projects',{action:'choose'},process.platform==='darwin'?400:404);
  for(const id of ['',second,'missing',projects[0].id+','+projects[1].id]){
    assert.equal((await inProject(first,id)('rooms',{name:'wrong'},404)).error,'PROJECT_MISSING');
  }
  assert.deepEqual(await first.api('rooms'),[]);
  assert.deepEqual(await inProject(first,projects[1].id)('rooms'),[]);
});

test('parallel sessions and their media remain bound to their project across switches and restart',async t=>{
  const {dir,flags}=two(t);
  const host=await nativeServer(t,dir,flags);
  const {projects}=await host.api('projects');
  const other=inProject(host,projects[1].id);
  const [a,b]=await Promise.all([host.api('rooms',{name:'원본'}),other('rooms',{name:'또 하나'})]);
  await other('rooms/'+a.id+'/message',{text:'other',agents:['codex']},404);
  const bytes=readFileSync(new URL('../public/icons/icon-192.png',import.meta.url));
  const headers={...host.headers,'x-quorum-project':projects[1].id};
  const media=await (await fetch(host.origin+'/api/uploads',{method:'POST',headers,body:bytes})).json();
  const url=host.origin+'/api/media/'+media.id;
  assert.equal((await fetch(url,{headers:host.headers})).status,404);
  assert.deepEqual(Buffer.from(await (await fetch(url,{headers})).arrayBuffer()),bytes);
  writeFileSync(join(dir,'project','.fixture'),'hang');
  await host.api('rooms/'+a.id+'/message',{text:'private first',agents:['claude']});
  const run=await host.until(r=>r.run?.status==='running');
  await other('rooms/'+b.id+'/message',{text:'private second',agents:['codex']});
  const status=await other('projects');
  assert.deepEqual(status.projects.map(p=>p.active),[false,true]);
  assert.equal(status.projects[0].running,1);
  assert.deepEqual(status.projects[0].rooms,[{name:'원본',id:a.id,status:'running'}]);
  assert.doesNotMatch(JSON.stringify(status),/private first|private second/);
  const local=await other('state');
  assert.deepEqual(local.rooms.map(r=>r.id),[b.id]);
  assert.doesNotMatch(JSON.stringify(local),/private first/);
  await host.api('rooms/'+a.id+'/stop',{runId:run.run.id});
  await host.until(r=>r.run?.status!=='running');
  await host.close();
  const again=await nativeServer(t,dir,flags);
  const saved=(await again.api('projects')).projects;
  assert.notEqual(saved[1].id,projects[1].id);
  await inProject(again,projects[1].id)('state',null,404);
  assert.deepEqual(saved.map(p=>p.rooms.map(r=>r.id)),[[a.id],[b.id]]);
  assert.equal((await fetch(again.origin+'/api/media/'+media.id,{headers:{...again.headers,'x-quorum-project':saved[1].id}})).status,200);
});

test('project roots must be disjoint from each other and the store, including symlink aliases',t=>{
  const {dir,second}=two(t);
  const root=join(dir,'project'),inside=join(root,'child'),link=join(dir,'alias');
  mkdirSync(inside);
  symlinkSync(root,link);
  for(const [store,extra] of [[join(dir,'data'),root],[join(dir,'data'),link],[join(dir,'data'),inside],
    [join(second,'private'),second],[join(link,'store'),second]]){
    const res=spawnSync(binary,['run',store,root,'--project',extra],{env:{HOME:dir,PATH:dir},timeout:3000,encoding:'utf8'});
    assert.ok(res.status>0,res.stderr);
    assert.match(res.stderr,/PROJECT_OVERLAP|SEPARATE_DIRECTORIES/);
  }
});
