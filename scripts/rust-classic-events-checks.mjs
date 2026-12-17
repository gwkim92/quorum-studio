// Use a live subscriber and a reconnecting subscriber in an isolated host.
import test from 'node:test';
import assert from 'node:assert/strict';
import {fixture} from './rust-classic-fixture.mjs';

test('installed host keeps serving after 64 simultaneous room subscriptions',async t=>{
  const {projects,token,start}=fixture(t);
  const {address,classic}=await start();
  const room=await classic('rooms',{body:{name:'Many viewers',workspace:projects[0].root},status:201});
  const controller=new AbortController();
  const signal=AbortSignal.any([controller.signal,AbortSignal.timeout(15000)]);
  try {
    const headers={'x-quorum-classic':'1','x-quorum-auth':token};
    await Promise.all(Array.from({length:68},async()=>{
      const response=await fetch(new URL('/api/rooms/'+room.id+'/events',address),{headers,signal});
      assert.equal(response.status,200);
      assert.equal((await response.body.getReader().read()).done,false);
    }));
    assert.equal((await fetch(new URL('/api/version',address),{signal})).status,200);
  } finally {
    controller.abort();
  }
});

test('reconnect replays an authenticated room in order, rejects cross-room history and handles unknown cursors',async t=>{
  const {projects,token,start}=fixture(t);
  const {address,classic}=await start();
  const room=async name=>(await classic('rooms',{body:{name,workspace:projects[0].root},status:201})).id;
  const id=await room('one');
  const other=await room('private');
  async function open(id,last,query=''){
    const headers={'x-quorum-classic':'1','x-quorum-auth':token};
    if(last)headers['last-event-id']=last;
    const res=await fetch(new URL('/api/rooms/'+id+'/events'+query,address),{headers,signal:AbortSignal.timeout(8500)});
    assert.equal(res.status,200);
    const reader=res.body.pipeThrough(new TextDecoderStream()).getReader();
    return {cancel:()=>reader.cancel(),async read(){
      let result='';
      while(!result.includes('event: storage')){
        const {value,done}=await reader.read();
        assert.equal(done,false);
        result+=value;
      }
      return [...result.matchAll(/id: (\d+)\nevent: room\ndata: (.+)\n/gu)].map(([,seq,row])=>[seq,JSON.parse(row).name]);
    }};
  }
  const a=await open(id);
  const [[first]]=await a.read();
  for(const name of ['two','three']){
    await classic('rooms/'+id+'/rename',{body:{name}});
    assert.equal((await a.read())[0][1],name);
  }
  await a.cancel();
  for(const [key,cursor,query,names] of [[id,first,'',['two','three']],[id,null,'?lastEventId='+first,['two','three']],[other,first,'',['private']],[id,'42','',['three']]]){
    const conn=await open(key,cursor,query);
    assert.deepEqual((await conn.read()).map(row=>row[1]),names);
    await conn.cancel();
  }
});

test('subscriptions keep sidebar changes separate and follow a room into a read-only project', async t => {
  const {projects, token, start} = fixture(t);
  const {address, classic} = await start();
  const make = (name, project) => classic('rooms', {
    body: {name, workspace: projects[project].root}, status: 201,
  });
  const current = await make('Active', 0);
  const other = await make('Other', 1);
  const path = 'rooms/' + current.id;
  const response = await fetch(new URL('/api/' + path + '/events', address), {
    headers: {'x-quorum-classic':'1', 'x-quorum-auth':token},
    signal: AbortSignal.timeout(10000),
  });
  assert.equal(response.status, 200);
  const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
  t.after(() => reader.cancel());
  let buffer = '';
  async function next(kind) {
    while (true) {
      const end = buffer.indexOf('\n\n');
      if (end < 0) {
        const {value, done} = await reader.read();
        assert.equal(done, false, 'closed before receiving ' + kind);
        buffer += value;
        continue;
      }
      const chunk = buffer.slice(0, end);
      buffer = buffer.slice(end + 2);
      const event = chunk.match(/^event: (.+)$/mu)?.[1];
      if (event !== kind && event !== 'room' && event !== 'room-deleted') continue;
      const data = JSON.parse(chunk.match(/^data: (.+)$/mu)[1]);
      if (event === 'room' || event === 'room-deleted') assert.equal(data.id, current.id);
      if (event === kind) return data;
      assert.notEqual(event, 'room-deleted', 'room transfer interrupted the subscription');
    }
  }
  assert.equal((await next('room')).nativeEditable, true);
  await classic('rooms/' + other.id + '/rename', {body:{name:'Renamed'}});
  const summary = await next('room-summary');
  assert.equal(summary.id, other.id);
  assert.equal(summary.name, 'Renamed');
  assert.equal('messages' in summary, false);
  await classic(path + '/settings', {body:{name:'Moved', workspace:projects[1].root}});
  const moved = await next('room');
  assert.equal(moved.workspace, projects[1].root);
  assert.equal(moved.nativeEditable, false);
  await classic(path + '/rename', {body:{name:'Still connected'}});
  assert.equal((await next('room')).name, 'Still connected');
  await classic(path + '/delete', {body:{}});
  assert.equal((await next('room-deleted')).id, current.id);
});

test('a slow long-room reader catches up without blocking writers or losing its subscription', async t => {
  const {seed, subscribe} = await import('./bench-room-fixture.mjs');
  const {dir, projects, token, start} = fixture(t);
  seed(dir, projects[0].root);
  const {address, classic} = await start();
  const cleanup = [];
  t.after(() => { for (const close of cleanup) close(); });
  const {nextRoom} = await subscribe(address, token, 'room-0', cleanup);
  // Deliberately leave the stream unread while several megabytes of updates
  // would be waiting. Each save must finish independently of the reader.
  for (let i = 0; i < 14; i++) {
    await classic('rooms/room-0/rename', {body: {name: 'edit-' + i}});
  }
  let latest;
  do {
    latest = await nextRoom();
  } while (latest.name !== 'edit-13');
  assert.equal(latest.messages.length, 1440);
  assert.equal((await classic('diagnostics')).sse.backpressureDrops, 0);
  await classic('rooms/room-0/rename', {body: {name: 'after'}});
  do {
    latest = await nextRoom();
  } while (latest.name !== 'after');
  assert.equal(latest.id, 'room-0');
});
