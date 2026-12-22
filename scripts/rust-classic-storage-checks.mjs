// All paths, project grants, tokens and failures in this suite are temporary.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {chmodSync, existsSync, mkdirSync, readFileSync, readdirSync, renameSync, rmdirSync, writeFileSync} from 'node:fs';
import {dirname, join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import test from 'node:test';
import {fixture} from './rust-classic-fixture.mjs';

const hash = text => createHash('sha256').update(text).digest('hex');
const storePath = (f,i) => join(f.dir,'projects',hash(f.projects[i].root),'native-rooms.json');
const parseStore = path => {
  const {checksum,...value}=JSON.parse(readFileSync(path,'utf8'));
  assert.equal(checksum,hash(JSON.stringify(value)));
  return value;
};

test('parallel edits in two projects survive a restart in both stores and the shared mirror', async t => {
  const f=fixture(t);
  const {classic,close}=await f.start();
  const rooms=await Promise.all(Array.from({length:12},(_,index)=>classic('rooms',{
    body:{workspace:f.projects[index%2].root,name:'room-'+index},status:201,
  })));
  assert.equal(new Set(rooms.map(r=>r.id)).size,rooms.length);
  await Promise.all(rooms.map((r,i)=>classic('rooms/'+r.id+'/rename',{body:{name:'saved-'+i}})));
  const names=rows=>Object.fromEntries(rows.map(r=>[r.id,r.name]));
  const expected=Object.fromEntries(rooms.map((r,i)=>[r.id,'saved-'+i]));
  assert.deepEqual(names(f.projects.flatMap((_,i)=>parseStore(storePath(f,i)).rooms)),expected);
  assert.deepEqual(names(parseStore(join(f.dir,'rooms.json')).rooms),expected);
  const db=new DatabaseSync(join(f.dir,'quorum.sqlite'),{readOnly:true});
  try {
    assert.deepEqual(db.prepare('select id from rooms order by id').all().map(r=>r.id),Object.keys(expected).sort());
  } finally {db.close();}
  await close();
  const restarted=await f.start();
  assert.deepEqual(names(await restarted.classic('rooms')),expected);
  assert.equal((await restarted.classic('storage')).health,'ok');
});

test('installed storage mirrors the approved projects and retries a failed save without a restart', async t => {
  const f=fixture(t);
  const {address,classic,close}=await f.start();
  const first=await classic('rooms',{body:{workspace:f.projects[0].root,name:'first'},status:201});
  const second=await classic('rooms',{body:{workspace:f.projects[1].root,name:'second'},status:201});
  const combined=parseStore(join(f.dir,'rooms.json'));
  assert.deepEqual(combined.rooms.map(r=>r.id),[first.id,second.id]);
  const db=new DatabaseSync(join(f.dir,'quorum.sqlite'),{readOnly:true});
  try {
    assert.equal(db.prepare('pragma journal_mode').get().journal_mode,'wal');
    assert.deepEqual(db.prepare('select id from rooms order by rowid').all().map(r=>r.id),[first.id,second.id]);
  } finally {db.close();}
  const file=storePath(f,0);
  renameSync(file,file+'.held');
  mkdirSync(file);
  const endpoint='rooms/'+first.id+'/rename';
  try {
    const response=await fetch(new URL('/api/'+endpoint,address),{method:'POST',
      headers:{'x-quorum-auth':f.token,'x-quorum-classic':'1','content-type':'application/json'},
      body:JSON.stringify({name:'failed'})});
    assert.equal(response.ok,false);
    assert.equal((await classic('storage')).health,'error');
    assert.equal(parseStore(file+'.held').rooms[0].name,'first');
  } finally {
    rmdirSync(file);
    renameSync(file+'.held',file);
  }
  await classic(endpoint,{body:{name:'retry'}});
  const saved=await classic('storage');
  assert.equal(saved.health,'ok');
  assert.equal(saved.saveError,'');
  assert.equal(saved.engine,'sqlite-wal');
  assert.equal(saved.cloudBackup,'disabled');
  assert.equal(parseStore(file).rooms[0].name,'retry');
  await close();
  const restarted=await f.start();
  const state=await restarted.classic('storage');
  assert.equal(state.health,'ok');
  assert.equal(state.engine,'sqlite-wal');
  assert.deepEqual(parseStore(join(f.dir,'rooms.json')).rooms.map(r=>r.name),['retry','second']);
  assert.equal((await restarted.classic('rooms/'+first.id)).name,'retry');
});

test('a verified journal entry can recover one project without conflating other rooms', async t=>{
  const f=fixture(t);
  const server=await f.start();
  assert.deepEqual((await server.classic('storage')).backups,[]);
  for (const [i,p] of f.projects.entries()) {
    await server.classic('rooms',{body:{workspace:p.root,name:'project-'+i},status:201});
  }
  for(let i=0;i<2;i++){
    const saved=await server.classic('storage/backup',{body:{}});
    assert.equal(saved.backups.length,1);
  }
  await server.close();
  assert.equal(existsSync(join(f.dir,'backups')),false);
  const file=storePath(f,1);
  writeFileSync(file,'invalid json');
  writeFileSync(join(f.dir,'rooms.json'),'broken aggregate');
  const reopened=await f.start();
  const state=await reopened.classic('storage');
  assert.equal(state.health,'recovered');
  assert.ok(state.recoveredAt && state.recoveredBackupAt);
  assert.deepEqual(parseStore(file).rooms.map(r=>r.name),['project-1']);
  assert.deepEqual(parseStore(storePath(f,0)).rooms.map(r=>r.name),['project-0']);
  const dir=join(f.dir,'projects',hash(f.projects[1].root));
  const evidence=readdirSync(dir).find(name=>name.startsWith('native-rooms.corrupt-'));
  assert.equal(readFileSync(join(dir,evidence),'utf8'),'invalid json');
  const aggregateEvidence=readdirSync(f.dir).find(name=>name.startsWith('rooms.corrupt-'));
  assert.equal(readFileSync(join(f.dir,aggregateEvidence),'utf8'),'broken aggregate');
  assert.deepEqual(parseStore(join(f.dir,'rooms.json')).rooms.map(r=>r.name),['project-0','project-1']);
});

test('a run that ended while nothing could be saved settles by itself', async t => {
  if(process.getuid()===0)return t.skip('root ignores permissions');
  const f=fixture(t);
  // The agent program does not answer until the test lets it fail.
  writeFileSync(join(f.home,'codex'),'#!/bin/sh\n: > "$HOME/asked"\nwhile [ ! -e "$HOME/go" ]; do /bin/sleep 0.05; done\nexit 1\n',{mode:0o700});
  const {classic}=await f.start();
  const {id}=await classic('rooms',{body:{workspace:f.projects[0].root,name:'cut off'},status:201});
  await classic('rooms/'+id+'/message',{body:{text:'안녕',agent:'codex'},status:202});
  const until=async (label,probe)=>{
    for(let i=0;i<200;i++){if(await probe())return;await new Promise(done=>setTimeout(done,50));}
    assert.fail('no result: '+label);
  };
  await until('agent start',()=>existsSync(join(f.home,'asked')));
  const folder=dirname(storePath(f,0));
  t.after(()=>existsSync(folder)&&chmodSync(folder,0o700));
  chmodSync(folder,0o500);
  writeFileSync(join(f.home,'go'),'');
  await until('save error',async()=>(await classic('storage')).health==='error');
  chmodSync(folder,0o700);
  await until('settled run',async()=>!['running','queued','stopping'].includes((await classic('rooms/'+id)).run?.status));
  assert.equal((await classic('storage')).health,'ok');
  assert.notEqual(parseStore(storePath(f,0)).rooms[0].nativeRun.status,'running');
  await classic('rooms/'+id+'/message',{body:{text:'다시',agent:'codex'},status:202});
});
