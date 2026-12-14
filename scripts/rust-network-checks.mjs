// No installed tunnel, login, internet access or user workspace is used.
// The CLI stubs only record arguments and emit readiness to the isolated host.
import assert from 'node:assert/strict';
import {once} from 'node:events';
import {existsSync, mkdirSync, readFileSync, writeFileSync} from 'node:fs';
import {createServer, request} from 'node:http';
import {join} from 'node:path';
import {test} from 'node:test';
import {nativeServer, workspace} from './rust-native-fixture.mjs';

async function loopback(t, handler) {
  const server=createServer(handler);
  server.listen(0,'127.0.0.1');
  await once(server,'listening');
  t.after(()=>{server.closeAllConnections();server.close();});
  return 'http://127.0.0.1:'+server.address().port;
}

test('Streamable HTTP requires confirmation, supports JSON, persistent SSE and pagination, never calls tools',async t=>{
  const dir=workspace(t);
  const calls=[];
  const origin=await loopback(t,async(req,res)=>{
    let bytes='';
    for await(const chunk of req)bytes+=chunk;
    const message=bytes?JSON.parse(bytes):{};
    const {id,method,params}=message;
    calls.push({method:method || req.method,params,headers:req.headers});
    if(req.method==='DELETE'||!id){res.writeHead(202).end();return;}
    if(method==='initialize'){
      res.writeHead(200,{'Content-Type':'application/json','Mcp-Session-Id':'sensitive-probe-id'});
      res.end(JSON.stringify({jsonrpc:'2.0',id,result:{serverInfo:{name:'private-name'},protocolVersion:'2025-11-25'}}));
      return;
    }
    if(!params.cursor){
      res.writeHead(200,{'Content-Type':'text/event-stream; charset=utf-8'});
      res.write(': heartbeat\r\n\r\ndata: {"jsonrpc":"2.0","id":99}\r\n\r\n');
      res.write('event: message\r\ndata: '+JSON.stringify({jsonrpc:'2.0',id,result:{
        tools:[{name:'get_addon_status'},{name:'get_scene_info'}],nextCursor:'private-cursor'
      }})+'\r\n\r\n');
      // Keep open. The probe must stop reading as soon as the correct ID arrives.
      return;
    }
    res.writeHead(200,{'Content-Type':'application/json'});
    res.end(JSON.stringify({jsonrpc:'2.0',id,result:{tools:[{name:'get_scene_info'},{name:'one-more'}]}}));
  });
  const {api,until}=await nativeServer(t,dir,['--allow-edits']);
  const spec={action:'save',name:'web_test',transport:'http',url:origin+'/mcp',enabled:true,confirmed:true};
  for(const invalid of [{confirmed:false},{url:origin+'?token=value'},{url:'http://example.org/mcp'},
    {url:'https://user@example.org'},{transport:'stdio'},{program:join(dir,'codex')},{headers:{Authorization:'no'}}]){
    await api('custom',{...spec,...invalid},400);
  }
  const {key}=await api('custom',spec);
  const [view]=(await api('custom',{action:'list'})).servers;
  assert.equal(view.url,spec.url);
  assert.equal(view.transport,'http');
  await api('custom',{action:'diagnose',key,confirmed:false},400);
  assert.deepEqual(calls,[]);
  const probe=await api('custom',{action:'diagnose',key,confirmed:true});
  assert.deepEqual(probe,{stage:'ready',toolCount:3});
  assert.deepEqual(calls.map(c=>c.method),['initialize','notifications/initialized','tools/list','tools/list','DELETE']);
  assert.equal(calls[3].params.cursor,'private-cursor');
  for(const {headers} of calls.slice(1)){
    assert.equal(headers['mcp-session-id'],'sensitive-probe-id');
    assert.equal(headers['mcp-protocol-version'],'2025-11-25');
  }
  const {id}=await api('rooms',{name:'진단'});
  const turn={agents:['claude'],text:'편집',mcp:key};
  await api('rooms/'+id+'/message',turn,403);
  await api('rooms/'+id+'/message',{...turn,write:true});
  const room=await until(r=>['failed','done'].includes(r.run?.status));
  const cli=readFileSync(join(dir,'project','calls.jsonl'),'utf8').trim().split('\n').map(row=>JSON.parse(row)).filter(c=>c.provider);
  const grant=cli.filter(c=>c.args.some(a=>a.includes(spec.url)));
  assert.equal(grant.length,1);
  const args=grant[0].args;
  assert.deepEqual(JSON.parse(args[args.indexOf('--mcp-config')+1]).mcpServers.web_test,{type:'http',url:spec.url});
  assert.ok(!JSON.stringify(room).includes(spec.url));
  assert.doesNotMatch(JSON.stringify([room,cli]),/private-cursor|private-name|sensitive-probe-id/);
  const updated=await api('custom',{...spec,key,url:origin+'/another'});
  assert.notEqual(updated.key,key);
  assert.equal((await api('custom',{action:'diagnose',key,confirmed:true},400)).error,'CUSTOM_CHANGED');
  const disabled=await api('custom',{...spec,key:updated.key,enabled:false});
  assert.equal((await api('custom',{action:'diagnose',key:disabled.key,confirmed:true},400)).error,'CUSTOM_DISABLED');
  assert.equal(calls.length,5);
});

test('HTTP MCP rejects redirects, credentials, oversized replies and invalid RPC IDs without echoing errors',async t=>{
  const dir=workspace(t);
  const {api}=await nativeServer(t,dir);
  const paths=[];
  const origin=await loopback(t,(req,res)=>{
    paths.push(req.url);
    req.resume();
    if(req.url==='/redirect')res.writeHead(307,{Location:origin+'/forbidden'}).end();
    else if(req.url==='/denied')res.writeHead(401).end('secret');
    else if(req.url==='/huge')res.end(' '.repeat(2100000));
    else res.end(JSON.stringify({jsonrpc:'2.0',id:500,result:{secret:'secret'}}));
  });
  for(const [name,error] of [['redirect','CUSTOM_HTTP'],['denied','CUSTOM_HTTP_AUTH'],['huge','protocol'],['mismatch','protocol']]){
    const {key}=await api('custom',{action:'save',transport:'http',url:origin+'/'+name,name,enabled:true,confirmed:true});
    assert.deepEqual(await api('custom',{action:'diagnose',key,confirmed:true},400),{error});
  }
  assert.deepEqual(paths,['/redirect','/denied','/huge','/mismatch']);
});

function device(target,host,path,token='',body,extra={}) {
  return new Promise((resolve,reject)=>{
    const req=request(target+path,{method:body?'POST':'GET',agent:false,headers:{host,'x-forwarded-proto':'https',
      origin:'https://'+host,'content-type':'application/json','x-quorum-auth':token,...extra}},res=>{
      const chunks=[];
      res.on('data',chunk=>chunks.push(chunk));
      res.on('end',()=>resolve({status:res.statusCode,body:JSON.parse(Buffer.concat(chunks).toString())}));
    });
    req.on('error',reject);
    req.end(body?JSON.stringify(body):undefined);
  });
}

for(const [provider,host] of [['ngrok','unit.ngrok-free.app'],['cloudflared','unit.trycloudflare.com']]){
  test(provider+' uses only its own foreground tunnel and enforces independent single-room grants', {timeout:15000}, async t=>{
    const dir=workspace(t);
    const marker=join(dir,'launch.json');
    writeFileSync(join(dir,provider),'#!'+process.execPath+'\n'+`
      const args=process.argv.slice(2);
      const addr=args.find(s=>s.startsWith('http://127.0.0.1:'));
      if(!addr)process.exit(4);
      const host=${JSON.stringify(host)};
      require('node:fs').writeFileSync(${JSON.stringify(marker)},JSON.stringify({args,addr}));
      if(args[0]==='http')console.log(JSON.stringify({msg:'started tunnel',addr,url:'https://'+host}));
      else {
        console.error('| https://'+host+' |');
        console.error('INF Registered tunnel connection connIndex=0');
      }
      setInterval(()=>{},10000);
    `,{mode:0o700});
    const other=join(dir,'other');
    mkdirSync(other);
    const {api,headers,origin}=await nativeServer(t,dir,['--allow-edits','--project',other]);
    const secondID=(await api('projects')).projects.find(p=>!p.active).id;
    const second=async action=>{
      const res=await fetch(origin+'/api/remote',{method:'POST',
        headers:{...headers,'x-quorum-project':secondID,'content-type':'application/json'},
        body:JSON.stringify({action,...spec})});
      return res.json();
    };
    const remote=(action,data={},expected=200)=>api('remote',{action,...data},expected);
    const spec={provider,confirmed:true,publicConfirmed:true};
    assert.equal((await remote('status')).providers[provider],true);
    await remote('start',{...spec,provider:'unknown'},400);
    await remote('start',{...spec,confirmed:false},400);
    await remote('start',{...spec,target:'http://localhost:4040'},400);
    assert.equal((await remote('start',{provider,confirmed:true},400)).error,'REMOTE_PUBLIC_CONFIRM');
    assert.equal(existsSync(marker),false);
    const {id:roomId}=await api('rooms',{name:'공유'});
    const started=await remote('start',spec);
    assert.equal(started.url,'https://'+host);
    assert.equal(started.provider,provider);
    assert.equal((await second('status')).otherActive,true);
    assert.equal((await second('start')).error,'REMOTE_BUSY');
    assert.equal((await second('stop')).active,false);
    assert.equal((await remote('status')).active,true);
    const {args,addr}=JSON.parse(readFileSync(marker));
    assert.match(addr,/^http:\/\/127\.0\.0\.1:\d+$/u);
    assert.deepEqual(args,provider==='ngrok'?['http',addr,'--inspect=false','--log=stdout','--log-format=json']:
      ['tunnel','--no-autoupdate','--url',addr]);
    const state=(token,extra)=>device(addr,host,'/api/state',token,undefined,extra);
    assert.equal((await state(headers['x-quorum-auth'])).status,403);
    const shared=async()=> (await api('state')).rooms.find(r=>r.id===roomId).automationRemote;
    assert.equal(await shared(),false);
    await remote('pair',{roomId});
    assert.equal(await shared(),true);
    await remote('unpair');
    assert.equal(await shared(),false);
    const invite=await remote('pair',{roomId});
    const {token,ask}= (await device(addr,host,'/api/pair','',{code:invite.code,name:'test'})).body;
    assert.equal(ask,false);
    assert.equal(await shared(),true);
    assert.equal((await state(token)).status,200);
    assert.equal((await state(token,{'x-forwarded-proto':'http'})).status,403);
    assert.equal((await state(token,{host:'spoof.invalid'})).status,403);
    assert.equal((await device(addr,host,'/api/custom',token,{action:'list'})).status,404);
    assert.equal((await device(addr,host,'/api/message',token,{roomId,text:'edit',agent:'codex',write:true})).status,403);
    const [deviceInfo]=(await remote('status')).devices;
    await remote('revoke',{id:deviceInfo.id});
    assert.equal((await state(token)).status,403);
    assert.equal(await shared(),false);
    await remote('pair',{roomId});
    assert.equal((await remote('stop')).active,false);
    assert.equal(await shared(),false);
    await assert.rejects(state(token),{code:'ECONNREFUSED'});
    assert.equal((await second('status')).otherActive,false);
    assert.equal((await second('start')).active,true);
    assert.equal((await second('stop')).active,false);
  });
}
