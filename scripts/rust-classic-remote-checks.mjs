// The only executable is a fixture in a temporary HOME. All requests go to
// the listener that fixture reports, never through an actual tunnel.
import assert from 'node:assert/strict';
import { readFileSync, writeFileSync } from 'node:fs';
import { request } from 'node:http';
import { join } from 'node:path';
import test from 'node:test';
import { fixture } from './rust-classic-fixture.mjs';

const post = (api, path, body, status = 200) => api(path, { body, status });

test('persistent remote devices stay scoped and independently revocable across restarts', async t => {
  const f = fixture(t);
  const hostname = 'fixture.ngrok-free.app';
  const origin = 'https://' + hostname;
  const marker = join(f.home, 'target');
  writeFileSync(join(f.home, 'ngrok'), '#!' + process.execPath + '\n' + `
    const fs=require('node:fs'),args=process.argv.slice(2);
    const addr=args[1], host=${JSON.stringify(hostname)};
    if(!/^http:\\/\\/127\\.0\\.0\\.1:\\d+$/.test(addr)||!args.includes('--inspect=false')||!args.includes('--url='+host))process.exit(1);
    fs.writeFileSync(${JSON.stringify(marker)},addr);
    console.log(JSON.stringify({msg:'started tunnel',addr,url:'https://'+host}));
    setInterval(()=>{},60000);
  `, {mode:0o700});
  const first = await f.start();
  const api = first.classic;
  const room = await post(api, 'rooms', { name:'Remote', workspace:f.projects[1].root }, 201);
  const grant = { roomId:room.id, confirmed:true };
  const config = {...grant, provider:'ngrok', publicConfirmed:true, customUrl:origin};
  const call = (path, { token, cookie, body, headers } = {}) => new Promise((resolve,reject) => {
    const addr = readFileSync(marker, 'utf8');
    assert.match(addr, /^http:\/\/127\.0\.0\.1:\d+$/u);
    const req = request(addr + path, {
      method:body ? 'POST' : 'GET', agent:false,signal:AbortSignal.timeout(3000),
      headers:{host:hostname, 'x-forwarded-proto':'https', 'content-type':'application/json',
        ...(token ? {'x-quorum-auth':token} : {}), ...(cookie ? {cookie} : {}), ...headers},
    }, res => {
      const chunks=[];
      res.on('data', b => chunks.push(b));
      res.on('end', () => {
        const text=Buffer.concat(chunks).toString();
        resolve({status:res.statusCode, headers:res.headers, data:res.headers['content-type'].startsWith('application/json')?JSON.parse(text):text});
      });
    });
    req.on('error',reject);
    req.end(body ? JSON.stringify(body) : undefined);
  });
  await post(api,'remote/enable',{...config,provider:'custom',publicConfirmed:false},400);
  await post(api,'remote/enable',{...config,provider:'custom',customUrl:'https://evil.invalid/a'},400);
  await post(api,'remote/enable',{...config,provider:'cloudflared',tunnelToken:'bad'},400);
  assert.equal((await post(api,'remote/enable',config)).publicUrl,origin);
  const nav = {'sec-fetch-site':'cross-site','sec-fetch-mode':'navigate','sec-fetch-dest':'document'};
  assert.equal((await call('/pair',{headers:nav})).status,200);
  assert.equal((await call('/pair?unrelated=1',{headers:nav})).status,403);
  assert.equal((await call('/pair',{headers:{...nav,'sec-fetch-dest':'iframe'}})).status,403);
  const issue = body => post(api, 'remote/pair-code', {...grant,...body},201);
  const a = await issue({ask:true,label:'Phone'});
  const b = await issue({});
  assert.equal(b.pending.length,2);
  assert.ok(Date.parse(a.expiresAt) > Date.now() + 590000);
  const localPair = code => new Promise((resolve, reject) => {
    const req = request(new URL('/pair?code='+code, first.address), {
      headers:nav, agent:false, signal:AbortSignal.timeout(3000),
    }, res => {
      res.resume();
      res.on('end', () => resolve({status:res.statusCode,location:res.headers.location}));
    });
    req.on('error',reject);
    req.end();
  });
  const forwarded = await localPair(a.code);
  assert.equal(forwarded.status,302);
  assert.equal(forwarded.location, origin + '/pair#' + a.code);
  const redeem = code => call('/api/pair',{body:{code,browser:true}});
  const pair = await redeem(a.code);
  assert.equal(pair.status,200);
  assert.equal((await localPair(a.code)).status,401);
  assert.equal(pair.data.ask,true);
  assert.equal(pair.data.token,undefined);
  const raw = pair.headers['set-cookie'][0];
  assert.match(raw,/Secure; HttpOnly; SameSite=Strict; Max-Age=15552000/u);
  const cookie = raw.split(';')[0];
  const client={cookie,token:'device.'+pair.data.id};
  assert.equal((await call('/api/state',{cookie})).status,403);
  assert.equal((await call('/api/state',{...client,token:'device.wrong'})).status,403);
  assert.equal((await call('/api/state',{...client,headers:nav})).status,403);
  assert.equal((await call('/api/state',{...client,token:'device'})).data.ask,true);
  assert.equal((await call('/api/remote/status',client)).data.device.name,'Phone');
  assert.equal((await call('/api/rooms',client)).data[0].id,room.id);
  assert.equal((await call('/api/remote/enable',{...client,body:{}})).status,404);
  assert.equal((await call('/api/message',{...client,body:{roomId:'other'}})).status,403);
  assert.equal((await redeem(a.code)).status,403);
  assert.equal((await api('remote/status')).pending.length,1);
  await post(api,'remote/codes/revoke',{confirmed:true});
  assert.equal((await redeem(b.code)).status,403);
  // The same browser can present multiple independent, room-scoped cookies.
  // No grant is inferred from the device name, selected ID or project.
  const extra=await post(api,'rooms',{name:'Reference',workspace:f.projects[1].root},201);
  const other=await post(api,'rooms',{name:'Private',workspace:f.projects[1].root},201);
  const read=await redeem((await issue({roomId:extra.id,label:'Phone'})).code);
  const separate=await redeem((await issue({roomId:other.id,label:'Phone'})).code);
  const readCookie=read.headers['set-cookie'][0].split(';')[0];
  assert.notEqual(cookie.split('=')[0],readCookie.split('=')[0]);
  const both={cookie:cookie+'; '+readCookie,token:'device'};
  const firstRoom={...both,token:client.token};
  const readRoom={...both,token:'device.'+read.data.id};
  const list=async opts=>(await call('/api/sessions',opts)).data.sessions;
  const onlyFirst=[{id:pair.data.id,roomId:room.id,name:'Remote',ask:true}];
  assert.deepEqual(await list(both),[...onlyFirst,{id:read.data.id,roomId:extra.id,name:'Reference',ask:false}]);
  assert.deepEqual(await list({...both,cookie}),onlyFirst);
  // An ephemeral fixture must never open a system dialog or issue a studio
  // credential. Neither a paired cookie nor the public marker grants access.
  assert.equal((await call('/api/sessions',both)).data.studioAvailable,false);
  const attempt=await call('/api/studio/request',{...client,headers:{origin,'sec-fetch-site':'same-origin'},body:{confirmed:true}});
  assert.equal(attempt.status,403);
  assert.equal(attempt.headers['set-cookie'],undefined);
  for(const route of ['/studio','/studio?room='+room.id,'/studio-app.js','/classic/app.js','/styles.css']){
    assert.equal((await call(route,{cookie})).status,403);
  }
  const studioMarker='studio.'+pair.data.id;
  const studioGuess=cookie+'; __Host-quorum_studio='+pair.data.id+'.'+'a'.repeat(64);
  for(const route of ['/api/version','/api/rooms','/api/remote/status']){
    assert.equal((await call(route,{cookie:studioGuess,token:studioMarker})).status,403);
  }
  assert.equal((await call('/api/rooms/'+room.id+'/events?qa='+studioMarker,{cookie:studioGuess})).status,403);
  assert.equal((await call('/api/studio/close',{cookie:studioGuess,token:studioMarker,headers:{origin},body:{}})).status,403);
  const legacy='__Host-quorum_device='+cookie.split('=')[1];
  assert.deepEqual(await list({...both,cookie:legacy}),onlyFirst);
  assert.equal((await call('/api/state',{cookie:legacy+'; '+readCookie,token:client.token})).data.rooms[0].id,room.id);
  assert.equal((await call('/api/sessions',{...both,cookie:cookie+'; '+cookie})).status,403);
  assert.equal((await call('/api/sessions',{cookie})).status,403);
  assert.equal((await call('/api/state',both)).status,403);
  assert.equal((await call('/api/state',{...both,token:'device.'+separate.data.id})).status,403);
  assert.equal((await call('/api/state',firstRoom)).data.rooms[0].id,room.id);
  assert.equal((await call('/api/state',readRoom)).data.rooms[0].id,extra.id);
  assert.equal((await call('/api/rooms/'+extra.id,firstRoom)).status,404);
  assert.equal((await call('/api/rooms/'+other.id,readRoom)).status,404);
  assert.equal((await call('/api/message',{...readRoom,body:{roomId:extra.id}})).data.error,'READ_ONLY');
  assert.equal((await call('/api/message',{...firstRoom,body:{roomId:extra.id}})).data.error,'ROOM_SCOPE');
  assert.equal((await call('/api/rooms/'+room.id+'/terminal',{...firstRoom,body:{}})).status,404);
  const out=await call('/api/logout',{...readRoom,body:{}});
  assert.equal(out.status,200);
  assert.ok(out.headers['set-cookie'][0].startsWith(readCookie.split('=')[0]+'=;'));
  assert.equal((await call('/api/state',readRoom)).status,403);
  assert.deepEqual(await list(both),onlyFirst);
  await post(api,'remote/devices/revoke',{id:separate.data.id});
  assert.equal((await call('/api/sessions',{token:'device',cookie:separate.headers['set-cookie'][0].split(';')[0]})).status,403);
  const stopped=await post(api,'remote/disable',{});
  assert.equal(stopped.enabled,false);
  assert.equal(stopped.devices.length,1);
  await first.close();
  const second = await f.start();
  assert.equal((await second.classic('remote/status')).devices.length,1);
  await post(second.classic,'remote/enable',config);
  assert.equal((await call('/api/state',client)).data.rooms[0].id,room.id);
  await post(second.classic,'remote/disable',{});
  const revoked=await post(second.classic,'remote/devices/revoke',{id:pair.data.id});
  assert.deepEqual(revoked.devices,[]);
  await post(second.classic,'remote/enable',config);
  assert.equal((await call('/api/state',client)).status,403);
});

test('automatic restoration never installs Cloudflare and a mock 429 is reported without publishing a URL', async t => {
  const f = fixture(t);
  const {classic: api} = await f.start();
  const room = await post(api, 'rooms', {name:'Local only', workspace:f.projects[1].root}, 201);
  const spec = {provider:'cloudflared', roomId:room.id, confirmed:true, publicConfirmed:true};
  // The fixture has an isolated PATH and port zero. It cannot start Homebrew.
  assert.equal((await post(api,'remote/enable',spec,400)).code,'REMOTE_MISSING');
  assert.equal((await post(api,'remote/enable',{...spec,installCloudflared:true},400)).code,'REMOTE_INSTALL');
  writeFileSync(join(f.home,'cloudflared'), '#!'+process.execPath+'\n'+
    'process.stderr.write("ERR HTTP 429 Too Many Requests\\n"); process.exitCode=1;\n', {mode:0o700});
  const rejected = await post(api,'remote/enable',{...spec,autoRestore:true,restoreConfirmed:true},429);
  assert.equal(rejected.code,'REMOTE_RATE_LIMIT');
  const status=await api('remote/status');
  assert.equal(status.enabled,false);
  assert.equal(Boolean(status.autoRestore),false);
  assert.equal(status.publicUrl,null);
});
