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
