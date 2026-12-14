// Isolated installed-mode regression tests. Use a temporary HOME, fake browser
// credentials, blank stores, a private config directory and ephemeral ports.
import assert from 'node:assert/strict';
import {spawn, spawnSync} from 'node:child_process';
import {createHash, randomBytes, randomUUID} from 'node:crypto';
import {once} from 'node:events';
import {chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, unlinkSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createInterface} from 'node:readline';
import test from 'node:test';
import {binary} from './rust-native-fixture.mjs';

const hash=value=>createHash('sha256').update(value).digest('hex');
const save=(path,value)=>writeFileSync(path,JSON.stringify(value),{mode:0o600});

function fixture(t){
  const home=realpathSync(mkdtempSync(join(tmpdir(),'quorum-installed-')));
  const dir=join(home,'private host');
  const auth=join(dir,'local-auth.json');
  const config=join(dir,'host.json');
  const options={cwd:home,env:{HOME:home,PATH:home}};
  const shutdown=new Set();
  t.after(async()=>{
    await Promise.all([...shutdown].map(close=>close()));
    rmSync(home,{recursive:true,force:true});
  });
  mkdirSync(dir,{mode:0o700});
  const projects=[true,false].map((edits,i)=>{
    const root=join(home,'workspace '+i);
    mkdirSync(root,{mode:0o700});
    const store=join(dir,'projects',hash(root));
    mkdirSync(store,{recursive:true,mode:0o700});
    const data={version:1,rooms:[],nativeProject:root};
    save(join(store,'native-rooms.json'),{...data,checksum:hash(JSON.stringify(data))});
    return {root,edits};
  });
  save(config,{port:0,projects});
  const id=randomUUID(),secret=randomBytes(32).toString('base64url');
  const token='qa1.'+id+'.'+secret;
  const device={kind:'browser',id,tokenHash:hash(secret),ticketHash:hash(secret)};
  save(auth,{version:1,devices:[device]});

  async function start(){
    const child=spawn(binary,['host',dir],{...options,stdio:['ignore','pipe','pipe']});
    const exit=once(child,'close');
    const close=async()=>{
      if(child.exitCode===null&&!child.signalCode)child.kill();
      await exit;
      shutdown.delete(close);
    };
    shutdown.add(close);
    const lines=createInterface({input:child.stdout});
    const [address]=await Promise.race([
      once(lines,'line',{signal:AbortSignal.timeout(5000)}),
      exit.then(()=>{throw Error('Host exited before binding its ephemeral port');}),
    ]);
    // Installed mode must never write a secret fragment to a service log.
    assert.match(address,/^http:\/\/127\.0\.0\.1:[1-9][0-9]*\/?$/u);
    async function request(path,{key=token,scope,body,status=200}={}){
      const headers={'content-type':'application/json'};
      if(key)headers['x-quorum-auth']=key;
      if(scope)headers['x-quorum-project']=scope;
      const res=await fetch(new URL('/api/'+path,address),{
        method:body?'POST':'GET',headers,body:body?JSON.stringify(body):undefined,
        redirect:'error',credentials:'omit',signal:AbortSignal.timeout(3000),
      });
      assert.equal(res.status,status,path);
      if(status===200)return res.json();
    }
    return {request,close};
  }
  function expectRefusal(error){
    const result=spawnSync(binary,['host',dir],{...options,encoding:'utf8',timeout:3000});
    assert.ok(result.status>0);
    assert.equal(result.stdout,'');
    assert.equal(result.stderr.trim(),error);
  }
  return {dir,auth,config,projects,device,token,start,expectRefusal};
}

test('installed host exposes a count without credentials and honors only active browser grants',async t=>{
  const {auth,device,token,start}=fixture(t);
  const {request}=await start();
  const version=await request('version',{key:null});
  assert.equal(version.engine,'quorum-native');
  assert.equal(version.runningRooms,0);
  assert.equal(version.runningTerminals,0);
  assert.equal(version.projects,undefined);
  for(const key of [null,token.replace('qa1.','qt1.'),token.slice(0,-1),token.replace(device.id,randomUUID())]){
    await request('state',{key,status:403});
  }
  await request('rooms',{key:null,body:{name:'denied'},status:403});
  assert.deepEqual((await request('state')).rooms,[]);
  save(auth,{version:1,devices:[{...device,kind:'cli'}]});
  await request('state',{status:403});
  save(auth,{version:1,devices:[]});
  await request('projects',{status:403});
  save(auth,{version:1,devices:[device]});
  assert.deepEqual(await request('rooms'),[]);
  unlinkSync(auth);
  await request('state',{status:403});
});

test('installed host keeps project grants and sessions separate across restarts',async t=>{
  const {auth,projects,start}=fixture(t);
  const copy=readFileSync(auth);
  const first=await start();
  const list=(await first.request('projects')).projects;
  assert.deepEqual(list.map(p=>({root:p.project,edits:p.edits})),projects);
  const scope=list[1].id;
  await first.request('terminal',{scope,body:{action:'state'},status:403});
  await first.request('rooms',{scope,body:{name:'second only'}});
  assert.deepEqual(await first.request('rooms'),[]);
  await first.close();
  const again=await start();
  const next=(await again.request('projects')).projects;
  assert.deepEqual(next.map(p=>p.rooms.map(r=>r.name)),[[],['second only']]);
  assert.deepEqual(readFileSync(auth),copy);
});

test('installed mode refuses a missing migrated store without creating a blank replacement',t=>{
  const {dir,projects,expectRefusal}=fixture(t);
  const file=join(dir,'projects',hash(projects[1].root),'native-rooms.json');
  unlinkSync(file);
  expectRefusal('MISSING_STORE');
  assert.equal(existsSync(file),false);
});

test('installed mode refuses shared host directories, duplicate roots and CLI-only grants',t=>{
  const {dir,auth,config,projects,device,expectRefusal}=fixture(t);
  chmodSync(dir,0o755);
  expectRefusal('HOST_DIR');
  chmodSync(dir,0o700);
  save(config,{port:0,projects:[projects[0],projects[0]]});
  expectRefusal('PROJECT_OVERLAP');
  save(config,{port:0,projects});
  save(auth,{version:1,devices:[{...device,kind:'cli'}]});
  expectRefusal('HOST_AUTH');
});
