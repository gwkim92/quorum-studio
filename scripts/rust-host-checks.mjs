// Isolated installed-mode regression tests. Use a temporary HOME, fake browser
// credentials, blank stores, a private config directory and ephemeral ports.
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {createHash, randomBytes, randomUUID} from 'node:crypto';
import {fixture} from './rust-classic-fixture.mjs';
import {chmodSync, existsSync, readFileSync, unlinkSync, writeFileSync} from 'node:fs';
import {request as httpRequest} from 'node:http';
import {join} from 'node:path';
import test from 'node:test';
import {binary} from './rust-native-fixture.mjs';

const hash=value=>createHash('sha256').update(value).digest('hex');
const save=(path,value)=>writeFileSync(path,JSON.stringify(value),{mode:0o600});

test('Chrome can open the installed app from a link without granting cross-site API access',async t=>{
  const {start,token}=fixture(t);
  const {address,request}=await start();
  // Use HTTP directly because fetch supplies its own Sec-Fetch-Mode.
  const nav={'sec-fetch-site':'cross-site','sec-fetch-mode':'navigate','sec-fetch-dest':'document','sec-fetch-user':'?1'};
  const send=(method,path,headers)=>new Promise((resolve,reject)=>{
    const req=httpRequest(address,{path,method,headers,signal:AbortSignal.timeout(3000)},res=>{
      let text='';
      res.setEncoding('utf8');
      res.on('data',chunk=>{text+=chunk;});
      res.on('end',()=>resolve({status:res.statusCode,headers:res.headers,text}));
      res.on('error',reject);
    });
    req.on('error',reject);
    req.end();
  });
  const page=await send('GET','/',nav);
  assert.equal(page.status,200);
  assert.match(page.headers['content-type'],/^text\/html/u);
  assert.match(page.headers['content-security-policy'],/frame-ancestors 'none'/u);
  const {version,runtimeVersion}=await request('version',{key:null});
  assert.match(version,/^[0-9a-f]{12}$/);
  assert.match(runtimeVersion,/^quorum-native-.+\+[a-f0-9]{12}$/);
  assert.ok(page.text.includes('src="/app.js?v='+version+'"'));
  assert.equal((await send('GET','/pair',nav)).status,401);
  assert.equal((await send('GET','/pair?code=deadbeefdead',nav)).status,401);
  assert.equal((await send('GET','/pair',{...nav,'sec-fetch-dest':'iframe'})).status,403);
  assert.equal((await send('GET','/app.js?v='+version,{'sec-fetch-site':'same-origin'})).status,200);
  assert.ok(!page.text.includes(token));
  const linked='/?room='+randomUUID()+'&run='+randomUUID();
  assert.equal((await send('GET',linked,nav)).status,200);
  assert.equal((await send('GET',linked,{...nav,'sec-fetch-user':'?0'})).status,200);
  const inert=await send('GET',linked+'&qa=other',nav);
  assert.equal(inert.status,200);
  assert.equal(inert.text,page.text);
  assert.equal((await send('GET','/?room=test',nav)).text,page.text);
  for(const [method,path,extra] of [
    ['GET','/api/projects',{'x-quorum-auth':token}],
    ['GET','/api/version'],['GET','/api/local-auth/status'],['GET','/app.js'],
    ['POST','/pair'],['POST','/'],['GET','/',{host:'outside.invalid'}],
    ['GET','/',{origin:'https://outside.invalid'}],
    ['GET','/',{'sec-fetch-dest':'iframe'}],
    ['GET','/',{'sec-fetch-mode':'cors'}],
    ['GET','/',{'sec-fetch-site':'unknown'}],
  ]){
    const res=await send(method,path,{...nav,...extra});
    assert.equal(res.status,403,method+' '+path);
  }
  await request('state',{key:null,status:403});
  assert.deepEqual((await request('state')).rooms,[]);
});

test('new browser grants require an independent terminal and are read live',async t=>{
  const {dir,auth,device,start}=fixture(t);
  const {request}=await start();
  const id=randomUUID(),secret=randomBytes(32).toString('base64url');
  const verifier=hash(secret);
  const key='qa1.'+id+'.'+secret;
  const initial=readFileSync(auth);
  const result=spawnSync(binary,['trust-browser',dir],{encoding:'utf8',timeout:3000,input:'qb1.4387.1234.'+id+'.'+verifier+'\n'});
  assert.ok(result.status>0);
  assert.equal(result.stderr.trim(),'TERMINAL_REQUIRED');
  assert.deepEqual(await request('local-auth/status',{key}),{authenticated:false});
  await request('local-auth/redeem',{key,body:{id,verifier},status:403});
  assert.deepEqual(readFileSync(auth),initial);
  save(auth,{version:1,devices:[device,{kind:'browser',id,tokenHash:verifier}]});
  assert.deepEqual(await request('local-auth/status',{key}),{authenticated:true});
  assert.deepEqual(await request('rooms',{key}),[]);
  assert.deepEqual(await request('rooms'),[]);
  writeFileSync(auth,initial);
  assert.deepEqual(await request('local-auth/status',{key}),{authenticated:false});
  await request('rooms',{key,status:403});
});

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

test('installed mode starts beside a missing migrated store and never creates a blank replacement',async t=>{
  const {dir,projects,start}=fixture(t);
  const file=join(dir,'projects',hash(projects[1].root),'native-rooms.json');
  unlinkSync(file);
  const {request,classic}=await start();
  await request('rooms',{body:{name:'healthy'}});
  assert.deepEqual((await request('projects')).projects.map(p=>p.project),[projects[0].root]);
  const {projects:rows}=await classic('projects/list');
  assert.deepEqual(rows.map(p=>p.status),['ready','missing']);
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
