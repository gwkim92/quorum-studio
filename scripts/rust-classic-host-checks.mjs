// Original application on the installed standalone host. Verify both header
// authorization and the narrower, process-bound EventSource / media passes.
import test from 'node:test';
import assert from 'node:assert/strict';
import {mkdirSync,readFileSync,writeFileSync} from 'node:fs';
import {createHash,randomUUID} from 'node:crypto';
import {join} from 'node:path';
import {projectMediaFile} from '../public/markdown-text.js';
import {fixture} from './rust-classic-fixture.mjs';

async function moduleGraph(address,entry) {
  const seen=new Set([entry]);
  for(const path of seen){
    const response=await fetch(new URL(path,address));
    assert.equal(response.status,200,path);
    assert.match(response.headers.get('content-type'),/javascript/u,path);
    const src=await response.text();
    for(const [,file] of src.matchAll(/(?:from\s*|import\s*(?:\(\s*)?)['"](\.\/[^'"]+\.js)['"]/gu)){
      seen.add(new URL(file,new URL(path,address)).pathname);
    }
  }
  return seen;
}

test('standalone local client serves every transitive dependency from its own asset list',async t=>{
  const {nativeServer,workspace}=await import('./rust-native-fixture.mjs');
  const {origin}=await nativeServer(t,workspace(t));
  const seen=await moduleGraph(origin,'/app.js');
  assert.ok(seen.has('/layout-rules.js'));
  assert.equal((await fetch(new URL('/server.js',origin))).status,403);
});

test('installed client serves the original layout and the complete local module graph',async t=>{
  const {address}=await fixture(t).start();
  const read=async path=>{
    const res=await fetch(new URL(path,address));
    assert.equal(res.status,200,path);
    return res.text();
  };
  const {createAssetRegistry}=await import('../lib/http-assets.js');
  const {fileURLToPath}=await import('node:url');
  const root=fileURLToPath(new URL('../',import.meta.url));
  const registry=createAssetRegistry({root,publicDir:join(root,'public')});
  assert.equal(await read('/'),registry.versionedIndexHtml);
  assert.equal(JSON.parse(await read('/api/version')).version,registry.appVersion);
  for(const [path,file] of [['/styles.css','styles.css'],['/classic/app.js','app.js']]){
    assert.equal(await read(path),readFileSync(new URL('../public/'+file,import.meta.url),'utf8'));
  }
  assert.match(await read('/app.js'),/startNativeSession/u);
  const seen=await moduleGraph(address,'/classic/app.js');
  assert.ok(seen.size>=36);
  assert.equal((await fetch(new URL('/classic/server.js',address))).status,403);
});

test('live room and image tickets support ranges, exclude other sessions and expire on restart or revocation',async t=>{
  const {auth,token,projects,start}=fixture(t);
  const {address,classic,close}=await start();
  const {ticket}=await classic('local-auth/status');
  assert.ok(ticket.startsWith('qr1.')&&!ticket.includes(token));
  const create=workspace=>classic('rooms',{body:{name:'미디어 확인',workspace,coordinator:'codex'},status:201});
  const first=await create(projects[0].root);
  const second=await create(projects[1].root);
  const path='rooms/'+first.id;
  const url=(suffix,pass=ticket,base=address)=>new URL('/api/'+suffix+'?qa='+encodeURIComponent(pass),base);
  const events=await fetch(url(path+'/events'),{signal:AbortSignal.timeout(5000)});
  assert.equal(events.status,200);
  const reader=events.body.pipeThrough(new TextDecoderStream()).getReader();
  let stream='';
  while(!stream.includes('event: storage'))stream+=(await reader.read()).value;
  assert.match(stream,/event: server-info/u);
  assert.ok(stream.includes(first.id)&&!stream.includes(ticket)&&!stream.includes(token));
  await classic(path+'/rename',{body:{name:'변경 확인'}});
  assert.match((await reader.read()).value,/변경 확인/u);
  await reader.cancel();
  const png=readFileSync(new URL('../public/icons/icon-192.png',import.meta.url));
  const file=await classic(path+'/attachments',{status:201,body:{name:'파일.png',mimeType:'image/png',dataBase64:png.toString('base64')}});
  const item=path+'/attachments/'+file.file;
  assert.equal(file.url,'/api/'+item);
  const get=async target=>fetch(target,{headers:{range:'bytes=1-8'}});
  const bytes=await get(url(item));
  assert.equal(bytes.status,206);
  assert.deepEqual(Buffer.from(await bytes.arrayBuffer()),png.subarray(1,9));
  assert.equal((await get(url(item.replace(first.id,second.id)))).status,404);
  assert.equal((await get(url(item,token))).status,401);
  assert.equal((await get(url(path))).status,403);
  await classic('rooms',{key:ticket,status:401});
  await close();
  const again=await start();
  assert.equal((await get(url(item,ticket,again.address))).status,401);
  const renewed=await again.classic('local-auth/status');
  const next=url(item,renewed.ticket,again.address);
  assert.equal((await get(next)).status,206);
  writeFileSync(auth,JSON.stringify({version:1,devices:[]}));
  assert.equal((await get(next)).status,401);
});

test('combined export, preferences, storage and diagnostics share no browser credentials',async t=>{
  const {projects,start,token,device}=fixture(t);
  const {classic,address}=await start();
  const {ticket}=await classic('local-auth/status');
  for(const {root} of projects)await classic('rooms',{body:{workspace:root,name:'기록'},status:201});
  assert.equal((await classic('storage')).health,'ok');
  assert.equal((await classic('diagnostics')).ok,true);
  await classic('preferences/locale',{body:{locale:'en'}});
  await classic('preferences/notify',{body:{osNotify:true}});
  assert.equal((await classic('preferences/locale')).locale,'en');
  assert.equal((await classic('preferences/notify')).osNotify,true);
  const saved=await classic('storage/backup',{body:{}});
  assert.equal(saved.backups.length,1);
  for(const path of ['export','backups/'+saved.backups[0].name]){
    const res=await fetch(new URL('/api/storage/'+path+'?qa='+encodeURIComponent(ticket),address));
    assert.equal(res.status,200);
    const text=await res.text();
    assert.equal(JSON.parse(text).data.rooms.length,2);
    assert.ok(![token,ticket,device.tokenHash].some(v=>text.includes(v)));
  }
});

test('already migrated videos seek by the original run digest and session files stay private',async t=>{
  const {dir,projects,start}=fixture(t);
  const root=projects[0].root;
  const hash=text=>createHash('sha256').update(text).digest('hex');
  const store=join(dir,'projects',hash(root));
  const name='결과 영상.mp4';
  const file=await projectMediaFile('source','run',name);
  const clip=Buffer.from('000000206674797069736f6d0000020069736f6d69736f32617663316d703431','hex');
  const id=randomUUID();
  mkdirSync(join(store,'native-media'),{mode:0o700});
  writeFileSync(join(store,'native-media',id),clip,{mode:0o600});
  const msg={id:'reply',runId:'run',author:'codex',text:'[결과](<'+name+'>)',
    attachments:[{file,name}],nativeMedia:[{id,mime:'video/mp4',bytes:clip.length,name}]};
  const rooms=['source','peer','third'].map(key=>({id:key,name:key,workspace:root,
    fullAccess:true,messages:key==='source'?[msg]:[],tasks:[]}));
  const data={version:1,rooms,nativeProject:root};
  writeFileSync(join(store,'native-rooms.json'),JSON.stringify({...data,checksum:hash(JSON.stringify(data))}));
  const {address,classic}=await start();
  const {ticket}=await classic('local-auth/status');
  const get=(route,range)=>{
    const url=new URL('/api/rooms/'+route,address);
    url.searchParams.set('qa',ticket);
    return fetch(url,{headers:range?{range:'bytes='+range}:{}});
  };
  const video='source/attachments/'+file+'?runId=run';
  for(const [range,first,last] of [['0-1',0,1],['-4',28,31],['4-7',4,7],['28-',28,31]]){
    const res=await get(video,range);
    assert.equal(res.status,206);
    assert.equal(res.headers.get('content-length'),String(last-first+1));
    assert.equal(res.headers.get('content-range'),'bytes '+first+'-'+last+'/32');
    assert.deepEqual(Buffer.from(await res.arrayBuffer()),clip.subarray(first,last+1));
  }
  assert.equal((await get(video,'32-')).status,416);
  assert.equal((await get(video.replace('=run','=other'))).status,404);
  assert.equal((await get(video.replace('source','peer'))).status,404);
  writeFileSync(join(root,name),clip);
  await classic('rooms/source/mail',{body:{action:'send',to:'peer',kind:'result',text:'영상',paths:[name]}});
  const box=await classic('rooms/peer/mail');
  assert.ok(box.sessions.every(s=>s.fullAccess===false));
  const shared=box.threads[0].posts[0].files[0];
  assert.equal(shared.sha256,hash(clip));
  const route='peer/mail/'+shared.id+'?inline=1';
  assert.equal(await (await get(route,'4-7')).text(),'ftyp');
  assert.equal((await get(route.replace('peer','third'))).status,404);
  writeFileSync(join(store,'native-session-files',shared.id),Buffer.alloc(clip.length));
  assert.equal((await get(route,'4-7')).status,404);
});

test('a refused request answers with a sentence and keeps its code in a field of its own',async t=>{
  const {token,projects,start}=fixture(t);
  const {address,classic}=await start();
  const workspace=projects[0].root;
  const room=await classic('rooms',{body:{name:'Only Codex',workspace,enabledAgents:['codex']},status:201});
  const say=(text,status)=>classic('rooms/'+room.id+'/messages',{body:{text,mode:'discuss'},status});
  const server={name:'local',transport:'stdio',command:process.execPath,args:[],enabled:true,confirmed:true};
  const register=change=>classic('mcp/servers',{body:{...server,...change},status:400});
  const plain=async()=>{
    const res=await fetch(new URL('/api/rooms',address),{method:'POST',body:'{}',
      headers:{'x-quorum-classic':'1','x-quorum-auth':token,'content-type':'text/plain'}});
    assert.equal(res.status,415);
    return res.json();
  };
  const refused=[
    ['SIZE',await say('가'.repeat(20_000),413)],
    ['INVALID_AGENTS',await say('@안티 안녕',400)],
    ['CUSTOM_NAME',await register({name:'내 서버'})],
    ['CUSTOM_PROGRAM',await register({command:'my-mcp'})],
    ['CUSTOM_ARGUMENTS',await register({args:['--token','value']})],
    ['TERMINAL_BLOCKED',await classic('rooms/'+room.id+'/terminal',{body:{action:'run',command:'cat .env',confirmed:true},status:403})],
    ['UNKNOWN_ROUTE',await classic('no-such-feature',{status:404})],
    ['AUTH',await classic('rooms',{key:null,status:401})],
    ['CONTENT_TYPE',await plain()],
  ];
  for(const [code,answer] of refused){
    assert.equal(answer.code,code);
    assert.match(answer.error,/[가-힣].*(?:니다|세요)\.$/u,code);
    assert.doesNotMatch(answer.error,/[A-Z]{2,}_[A-Z]/u);
  }
  assert.equal(new Set(refused.map(([,answer])=>answer.error)).size,refused.length);
});
