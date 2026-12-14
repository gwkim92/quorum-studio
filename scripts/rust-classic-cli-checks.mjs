import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {randomUUID,randomBytes,createHash} from 'node:crypto';
import {writeFileSync,readFileSync,chmodSync} from 'node:fs';
import {join} from 'node:path';
import test from 'node:test';
import {binary} from './rust-native-fixture.mjs';
import {fixture} from './rust-classic-fixture.mjs';

test('terminal credentials use the shared API, expire and revoke independently of browsers',async t=>{
  const {dir,auth,start,projects,home}=fixture(t);
  const browser=readFileSync(auth);
  const {request,classic}=await start();
  const out=spawnSync(binary,['local-token',dir],{cwd:home,env:{HOME:home,PATH:home},encoding:'utf8',timeout:3000});
  assert.ok(out.status>0);
  assert.equal(out.stdout,'');
  assert.match(out.stderr,/TERMINAL_REQUIRED/u);
  const id=randomUUID(),secret=randomBytes(32).toString('base64url');
  const key='qc1.'+id+'.'+secret;
  const now=Math.floor(Date.now()/1000);
  const entry={id,issued:now,tokenHash:createHash('sha256').update(secret).digest('hex')};
  const file=join(dir,'local-cli.json');
  const save=tokens=>writeFileSync(file,JSON.stringify({version:1,tokens}),{mode:0o600});
  const {id:room}=await classic('rooms',{body:{workspace:projects[0].root,name:'테스트'},status:201});
  save([entry]);
  assert.equal((await request('rooms/'+room,{key})).id,room);
  const {ticket}=await request('local-auth/status',{key});
  assert.ok(ticket.startsWith('qr1.'));
  await classic('rooms',{key:key.replace('qc1.','qa1.'),status:401});
  chmodSync(file,0o644);
  await request('rooms',{key,status:401});
  chmodSync(file,0o600);
  for(const tokens of [[{...entry,issued:now-86400}],[{...entry,issued:now+3600}],[entry,entry],[]]){
    save(tokens);
    await request('rooms',{key,status:401});
  }
  await classic('rooms');
  assert.deepEqual(readFileSync(auth),browser);
});
