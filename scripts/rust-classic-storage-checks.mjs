// All paths, project grants, tokens and failures in this suite are temporary.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {chmodSync, existsSync, mkdirSync, readFileSync, readdirSync, renameSync, rmdirSync, writeFileSync} from 'node:fs';
import {dirname, join} from 'node:path';
import {DatabaseSync} from 'node:sqlite';
import test from 'node:test';
import {fixture} from './rust-classic-fixture.mjs';
import {studio} from './rust-classic-sessions-fixture.mjs';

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

test('backups go on after another program had the database open', async t => {
  const f=fixture(t);
  const {classic,close}=await f.start();
  await classic('rooms',{body:{workspace:f.projects[0].root,name:'first'},status:201});
  await classic('storage/backup',{body:{}});
  const made=(await classic('storage')).backups;
  assert.equal(made.length,1);
  await close();
  const file=join(f.dir,'quorum.sqlite');
  const db=new DatabaseSync(file);
  assert.equal(db.prepare('select count(*) as n from rooms').get().n,1);
  db.close();
  assert.ok(!existsSync(file+'-wal'));

  const again=await f.start();
  await again.classic('rooms',{body:{workspace:f.projects[0].root,name:'second'},status:201});
  const now=await again.classic('storage');
  assert.deepEqual([now.engine,now.backupError??''],['sqlite-wal','']);
  assert.deepEqual(now.backups,made);
  await again.classic('storage/backup',{body:{}});
  assert.equal((await again.classic('storage')).backups.length,2);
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

const latest = async (s, kind) =>
  (await s.api('storage')).backups.find(backup => backup.kind === kind);
const sessions = async (s, backup) =>
  (await s.api('storage/sessions?backup=' + encodeURIComponent(backup.name))).sessions;
const bringBack = (s, backup, id, status = 200) =>
  s.api('storage/sessions/restore',{body:{backup:backup.name,id,confirmed:true},status});

test('a session that was deleted by mistake comes back with its conversation and no permission', async t => {
  const s = await studio(t);
  const [id, other, empty] = [await s.room('문서 정리'), await s.room('다른 작업'), await s.room('빈 세션')];
  s.job('alpha',{'alpha.txt':'alpha\n'});
  s.job('beta',{'beta.txt':'beta\n'});
  const run = (await s.settled(id,await s.ask(id,'alpha'))).run;
  await s.settled(other,await s.ask(other,'beta'));
  await s.api('rooms/' + id + '/settings',{
    body:{name:'문서 정리',workspace:s.root,allowTestShell:true,nativeConfirmAccess:id},
  });
  assert.equal((await s.api('rooms/' + id)).allowTestShell,true);
  const before = (await s.api('storage')).backups.length;
  for (const gone of [empty, id, other]) await s.api('rooms/' + gone + '/delete',{body:{}});
  // One backup has all of them. An empty session needs none.
  assert.equal((await s.api('storage')).backups.length,before + 1);

  const backup = await latest(s,'automatic');
  const rows = await sessions(s,backup);
  const row = rows.find(row => row.id === id);
  assert.deepEqual([row.name,row.state,row.actions,row.project],['문서 정리','deleted',['restore'],s.root]);
  assert.ok(row.messages > 1 && row.at && row.text);
  const unsure = await s.api('storage/sessions/restore',{body:{backup:backup.name,id},status:409});
  assert.equal(unsure.code,'CONFIRM_REQUIRED');

  const {room} = await bringBack(s,backup,id);
  assert.deepEqual([room.id,room.name,room.run,room.allowTestShell],[id,'문서 정리',null,false]);
  assert.ok(room.messages.some(message => message.text.includes('job-alpha')));
  assert.match(room.messages.at(-1).text,/백업에서 복원한 세션/u);
  assert.equal(room.history.at(-1).id,run.id);
  assert.equal((await sessions(s,backup)).find(row => row.id === id).state,'changed');
  await s.restart();
  s.job('gamma',{'gamma.txt':'gamma\n'});
  assert.equal((await s.settled(id,await s.ask(id,'gamma'))).run.status,'done');
});

test('a session of today stays when an older state of it is restored', async t => {
  const s = await studio(t);
  const [id, idle] = [await s.room('문서 정리'), await s.room('다른 작업')];
  s.hold('alpha');
  s.job('alpha',{'alpha.txt':'alpha\n'});
  const run = await s.ask(id,'alpha');
  await s.ready('alpha');
  await s.api('storage/backup',{body:{}});
  const backup = await latest(s,'manual');
  assert.equal((await sessions(s,backup)).find(row => row.id === idle).state,'same');
  s.release('alpha');
  const today = await s.settled(id,run);

  // The backup caught the run in the middle. It must not go on or hang.
  const {room} = await bringBack(s,backup,id);
  assert.notEqual(room.id,id);
  assert.match(room.name,/^문서 정리 \(\d+월 \d+일 백업\)$/u);
  assert.equal(room.messages.some(message => message.pending),false);
  assert.equal(room.tasks.some(task => task.status === 'running'),false);
  assert.equal(room.history.at(-1).status,'stopped');
  const kept = await s.api('rooms/' + id);
  assert.deepEqual([kept.name,kept.run.id,kept.messages.length],[today.name,today.run.id,today.messages.length]);
  assert.equal(s.text('alpha.txt'),'alpha\n');
  assert.equal((await bringBack(s,backup,'unknown',404)).code,'ROOM_NOT_FOUND');
  const missing = {name:backup.name.replace(/.{8}\.json$/u,'00000000.json')};
  assert.equal((await bringBack(s,missing,id,409)).code,'INVALID_BACKUP');
});

test('a second click opens the restored session again, and its schedules wait for a new approval', async t => {
  const s = await studio(t);
  const id = await s.room('문서 정리');
  await s.api('rooms/' + id + '/automations',{
    body:{name:'상태 확인',mode:'discuss',prompt:'확인',schedule:'interval:15m'},status:201,
  });
  await s.api('storage/backup',{body:{}});
  const backup = await latest(s,'manual');
  const twice = async () => {
    const [one, two] = await Promise.all([bringBack(s,backup,id),bringBack(s,backup,id)]);
    assert.equal(one.room.id,two.room.id);
    assert.equal((await bringBack(s,backup,id)).room.id,one.room.id);
    return one.room;
  };
  const beside = await twice();
  assert.notEqual(beside.id,id);
  assert.match(beside.messages.at(-1).text,/예약 1개도 꺼져 있습니다\. [^\n]+ 다시 등록하세요/u);
  assert.equal(JSON.stringify(beside).includes('nativeRestored'),false);
  const {automations:[schedule]} = await s.api('rooms/' + beside.id + '/automations');
  assert.deepEqual([schedule.enabled,schedule.requiresApproval],[false,true]);

  // Something happened in it. The state of the backup comes once more.
  s.job('alpha',{'alpha.txt':'alpha\n'});
  await s.settled(beside.id,await s.ask(beside.id,'alpha'));
  const next = await twice();
  assert.equal(new Set([id,beside.id,next.id]).size,3);
  for (const gone of [id,beside.id,next.id]) await s.api('rooms/' + gone + '/delete',{body:{}});
  assert.equal((await twice()).id,id);
  assert.equal((await s.api('rooms')).length,1);
});

test('a backup from before a project folder moved still restores into that project', async t => {
  const f = fixture(t);
  const {classic} = await f.start();
  const [project] = f.projects;
  const {id} = await classic('rooms',{body:{workspace:project.root,name:'이전 세션'},status:201});
  const {backups:[backup]} = await classic('storage/backup',{body:{}});
  const list = async () => (await classic('storage/sessions?backup=' + backup.name)).sessions;
  const moved = project.root + ' neu';
  renameSync(project.root,moved);
  await classic('projects/relocate',{body:{id:hash(project.root),workspace:moved}});
  await classic('rooms/' + id + '/delete',{body:{}});
  const [row] = await list();
  assert.deepEqual([row.id,row.state,row.actions],[id,'deleted',['restore']]);
  const {room} = await classic('storage/sessions/restore',{body:{backup:backup.name,id,confirmed:true}});
  assert.deepEqual([room.id,room.workspace],[id,moved]);
});

