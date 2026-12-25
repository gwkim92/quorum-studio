// Node is the compatibility oracle. The installed child only sees its own binary.
import test from 'node:test';
import assert from 'node:assert/strict';
import { spawn, spawnSync } from 'node:child_process';
import { once } from 'node:events';
import { createInterface } from 'node:readline';
import { copyFileSync, mkdirSync, renameSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { binary, nativeServer, workspace } from './rust-native-fixture.mjs';
import { openStore, readBackup } from '../lib/store.js';

const reviewedClaude = source => source.replace("structured_output: { message: chunks.join('') }",
  `structured_output: args.includes('--json-schema') ? {"message":"검사 결과 확인","verdict":"PASS","checks":[{"id":"manual-1","status":"passed","evidence":"result.txt:1"}]} : {message:chunks.join('')}`);

test('standalone app reads Node sessions, serves protected history and restores into a fresh store', { timeout: 15000 }, async t => {
  const dir = mkdtempSync(join(tmpdir(), 'quorum-native-'));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const exe = join(dir, 'quorum-native');
  copyFileSync(binary, exe);
  const options = { cwd: dir, env: { PATH: dir, HOME: dir }, encoding: 'utf8', timeout: 5000 };
  const exec = (...args) => spawnSync(exe, args, options);
  const src = join(dir, 'source');
  const path = join(src, 'rooms.json');
  const backup = join(dir, 'backup.json');
  const dest = join(dir, 'restored');
  const store = openStore(src);
  try {
    store.data.rooms = [{ id: 'room', name: '세션 🧭', sessions: { codex: 'private-id' },
      messages: [{ author: 'user', text: '<script>test</script>' }],
      tasks: [{ id: 't', title: '작업', status: 'done', agent: 'claude', messages: [{ text: '결과' }] }],
      extra: { unknown: 1e-7 } }];
    store.save();
  } finally { store.close(); }
  const before = readFileSync(path, 'utf8');
  assert.equal(exec('check', path).status, 0);
  assert.equal(exec('backup', path, backup).status, 0);
  assert.equal(statSync(backup).mode & 0o777, 0o600);
  assert.deepEqual(readBackup(backup).data.rooms, JSON.parse(before).rooms);
  assert.equal(exec('restore', backup, dest).status, 0);
  assert.equal(exec('restore', backup, dest).status, 1);
  const restored = openStore(dest);
  try { assert.deepEqual(restored.data.rooms, JSON.parse(before).rooms); }
  finally { restored.close(); }
  const corrupt = join(dir, 'bad.json');
  writeFileSync(corrupt, before.replace('private-id', 'private-edited'));
  const bad = exec('check', corrupt);
  assert.equal(bad.status, 1);
  assert.doesNotMatch(bad.stderr + bad.stdout, /private/);
  const child = spawn(exe, ['serve', backup], { cwd: dir, env: options.env });
  try {
    const lines = createInterface({ input: child.stdout });
    const [url] = await once(lines, 'line', { signal: AbortSignal.timeout(5000) });
    const { origin, hash } = new URL(url);
    assert.match(origin, /^http:\/\/127\.0\.0\.1:\d+$/);
    const headers = { 'x-quorum-auth': hash.slice(1) };
    const page = await fetch(origin);
    assert.match(page.headers.get('content-security-policy'), /default-src 'none'/);
    assert.ok(!(await page.text()).includes(hash.slice(1)));
    for (const asset of ['/reader.js', '/reader.css']) assert.equal((await fetch(origin + asset)).status, 200);
    const endpoint = origin + '/api/rooms';
    assert.equal((await fetch(endpoint)).status, 403);
    const result = await fetch(endpoint, { headers });
    assert.equal(result.headers.get('cache-control'), 'no-store');
    const rooms = await result.json();
    assert.equal(rooms[0].tasks[0].messages[0].text, '결과');
    assert.equal(rooms[0].messages[0].text, '<script>test</script>');
    assert.doesNotMatch(JSON.stringify(rooms), /private-id/);
  } finally {
    if (child.exitCode === null && !child.signalCode) {
      const done = once(child, 'exit');
      child.kill();
      await done;
    }
  }
  assert.equal(readFileSync(path, 'utf8'), before);
});

test('native studio runs three CLI protocols, holds dependent work and retries only unfinished stages', async t => {
  const dir = workspace(t);
  const app = await nativeServer(t,dir);
  const {api,until} = app;
  const {id}=await api('rooms',{name:'작업'});
  const path='rooms/'+id+'/';
  await api(path+'rename',{name:'검증'});
  const body={agents:['codex','claude','anti'],text:'결과 확인'};
  await api(path+'message',{...body,write:true},403);
  await api(path+'message',{...body,agents:['sh']},400);
  renameSync(join(dir,'claude'),join(dir,'removed'));
  const {runId}=await api(path+'message',body);
  await api(path+'message',body,409);
  const failed=await until(r=>r.run?.status==='failed');
  assert.equal(failed.run.error,'CLI_MISSING');
  assert.deepEqual(failed.run.steps.map(s=>s.status),['done','failed','waiting']);
  renameSync(join(dir,'removed'),join(dir,'claude'));
  await api(path+'retry',{runId:'old'},409);
  await api(path+'retry',{runId});
  const done=await until(r=>r.run?.status==='done');
  assert.equal(done.name,'검증');
  assert.deepEqual(done.messages.map(m=>m.author),['user','codex','claude','anti']);
  assert.ok(done.messages.slice(1).every(m=>m.text==='안녕 🧭'));
  const calls=readFileSync(join(dir,'project','calls.log'),'utf8').trim().split('\n').map(line=>JSON.parse(line));
  assert.equal(calls.filter(c=>c.provider==='codex').length,1);
  assert.ok(calls.filter(c=>c.prompt).at(-1).prompt.includes('안녕 🧭'));
  await app.close();
  const reopened=await nativeServer(t,dir);
  assert.deepEqual((await reopened.api('state')).rooms[0],done);
});

test('native studio rejects a second writer, cancels a turn and marks an interrupted run without replay', async t => {
  const dir=workspace(t);
  writeFileSync(join(dir,'project','.fixture'),'hang');
  const {child,api,until}=await nativeServer(t,dir);
  const dup=spawnSync(binary,['run',join(dir,'data'),join(dir,'project')],{encoding:'utf8',timeout:2000});
  assert.match(dup.stderr,/IN_USE/);
  const {id}=await api('rooms',{name:'중단'});
  const path='rooms/'+id+'/';
  const {runId}=await api(path+'message',{agents:['claude'],text:'중단'});
  await until(r=>r.run?.steps[0].status==='running');
  await api(path+'stop',{runId});
  const stopped=await until(r=>r.run?.status==='stopped');
  assert.equal(stopped.run.error,'STOPPED');
  await api(path+'retry',{runId});
  await until(r=>r.run?.steps[0].status==='running');
  const exit=once(child,'exit');
  child.kill('SIGTERM');
  await exit;
  const next=await nativeServer(t,dir);
  const state=await next.api('state');
  assert.equal(state.rooms[0].run.error,'STOPPED');
  assert.equal(state.rooms[0].messages.length,1);
});

test('native edit grant covers only the work step and never bypasses review', async t => {
  const dir=workspace(t);
  const {api,until}=await nativeServer(t,dir,['--allow-edits']);
  const {id}=await api('rooms',{name:'권한'});
  const path='rooms/'+id+'/';
  const {runId}=await api(path+'message',{agents:['claude'],text:'작업',write:true});
  const review=await until(r=>r.run?.status==='failed');
  assert.equal(review.run.error,'REVIEW_BLOCKED');
  assert.deepEqual(review.run.steps.map(s=>s.status),['done','done','failed']);
  const calls=()=>readFileSync(join(dir,'project','calls.log'),'utf8').trim().split('\n')
    .map(line=>JSON.parse(line)).filter(row=>row.args);
  // The reviewer names no verdict, so it is asked once more.
  assert.deepEqual(calls().map(c=>c.args.includes('acceptEdits')),[false,true,false,false]);
  await api(path+'retry',{runId},400);
  const file=join(dir,'claude');
  writeFileSync(file,reviewedClaude(readFileSync(file,'utf8')));
  await api(path+'retry',{runId,write:true});
  await until(r=>r.run?.status==='done');
  assert.deepEqual(calls().map(c=>c.args.includes('acceptEdits')),[false,true,false,false,false]);
});

test('native CLI requests for extra privileges are denied and put later stages on hold', async t => {
  const dir=workspace(t);
  const file=join(dir,'codex');
  writeFileSync(file,readFileSync(file,'utf8').replace("prompt === 'permission'","true"));
  const {api,until}=await nativeServer(t,dir);
  const {id}=await api('rooms',{name:'승인'});
  await api('rooms/'+id+'/message',{agents:['codex','anti'],text:'검사'});
  const failed=await until(r=>r.run?.status==='failed');
  assert.equal(failed.run.error,'PERMISSION_REQUIRED');
  assert.equal(failed.run.steps[1].status,'waiting');
});

test('native startup recovers an interrupted plan from disk without calling an agent', async t => {
  const dir = workspace(t);
  const first = await nativeServer(t, dir);
  const { id } = await first.api('rooms', { name: '복구' });
  await first.close();
  const file = join(dir, 'data', 'native-rooms.json');
  const data = JSON.parse(readFileSync(file,'utf8'));
  delete data.checksum;
  data.rooms[0].nativeRun = {
    status: 'running', id: 'previous', text: '이어가기', requiresEdit: false,
    steps: [{agent:'codex',role:'work',status:'done'}, {agent:'claude',role:'review',status:'running'}],
  };
  const { createHash } = await import('node:crypto');
  data.checksum = createHash('sha256').update(JSON.stringify(data)).digest('hex');
  writeFileSync(file, JSON.stringify(data));
  const second = await nativeServer(t, dir);
  const room = (await second.api('state')).rooms[0];
  assert.equal(room.run.error, 'INTERRUPTED');
  assert.deepEqual(room.run.steps.map(s=>s.status), ['done','stopped']);
  assert.throws(()=>readFileSync(join(dir,'project','calls.log')), {code:'ENOENT'});
  await second.api('rooms/'+id+'/retry', { runId:'previous' });
  const done = await second.until(r=>r.run.status==='done');
  assert.deepEqual(done.messages.map(m=>m.author), ['claude']);
});

test('media upload, session mail, replies and explicit agent dispatch survive a restart', async t => {
  const dir = workspace(t);
  const app = await nativeServer(t,dir);
  const {origin, headers, api}=app;
  const pic = readFileSync(new URL('../public/icons/icon-192.png',import.meta.url));
  const upload = body => fetch(origin+'/api/uploads',{method:'POST',headers,body});
  assert.equal((await upload('not an image')).status,400);
  const media = await (await upload(pic)).json();
  assert.equal(media.mime,'image/png');
  const endpoint = origin+'/api/media/'+media.id;
  assert.equal((await fetch(endpoint)).status,403);
  assert.deepEqual(Buffer.from(await (await fetch(endpoint,{headers})).arrayBuffer()),pic);
  const from=(await api('rooms',{name:'디자인'})).id;
  const to=(await api('rooms',{name:'개발'})).id;
  const request={to,text:'이미지 확인',kind:'request',attachments:[media]};
  await api('rooms/'+from+'/mail',{...request,to:from},400);
  await api('rooms/'+from+'/mail',{...request,attachments:[{id:'../native-rooms.json'}]},400);
  const {id}=await api('rooms/'+from+'/mail',request);
  const [inbox,outbox]=(await api('state')).rooms;
  assert.equal(inbox.messages[0].mail.unread,true);
  assert.equal(outbox.messages[0].mail.unread,false);
  assert.equal(inbox.messages[0].attachments[0].id,media.id);
  assert.throws(()=>readFileSync(join(dir,'project','calls.log')),{code:'ENOENT'});
  await api('rooms/'+to+'/mail',{to:from,text:'답변',replyTo:id,kind:'result'});
  await api('rooms/'+to+'/message',{text:'별도 작업',agents:['codex']});
  const room=await app.until(r=>r.run?.status==='done');
  assert.equal(room.messages[0].mail.unread,false);
  assert.doesNotMatch(readFileSync(join(dir,'project','calls.log'),'utf8'),/이미지 확인/);
  await app.close();
  const next=await nativeServer(t,dir);
  const saved=await next.api('state');
  assert.equal(saved.rooms[1].messages[1].mail.replyTo,id);
  assert.equal((await fetch(next.origin+'/api/media/'+media.id,{headers:next.headers})).status,200);
});

test('native import resolves only adjacent attachments and indicates missing video',async t=>{
  const dir=workspace(t);
  const src=join(dir,'src');
  const store=openStore(src);
  try {
    store.data.rooms=[{id:'room',name:'원본',messages:[{author:'user',text:'자료',attachments:[
      {file:'asset.png',name:'사진.png'}, {file:'absent.mp4',name:'영상.mp4'}]}],tasks:[]}];
    store.save();
  } finally {store.close();}
  mkdirSync(join(src,'attachments','room'),{recursive:true});
  copyFileSync(new URL('../public/icons/icon-192.png',import.meta.url),join(src,'attachments','room','asset.png'));
  const app=await nativeServer(t,dir,['--import',join(src,'rooms.json')]);
  const [row]=(await app.api('state')).rooms[0].messages;
  assert.equal(row.attachments.length,1);
  assert.equal(row.attachments[0].name,'사진.png');
  assert.equal(row.missing,true);
  rmSync(src,{recursive:true});
  assert.equal((await fetch(app.origin+'/api/media/'+row.attachments[0].id,{headers:app.headers})).status,200);
});

test('tool checks use fixed presets, withhold raw output and refuse arbitrary commands',async t=>{
  const dir=workspace(t);
  writeFileSync(join(dir,'mcp-for-blender'), '#!'+process.execPath+'\n'+`
    const rl=require('node:readline').createInterface({input:process.stdin});
    rl.on('line',line=>{
      const {id,method,params}=JSON.parse(line);
      if(!id)return;
      const result=method==='initialize'?{serverInfo:{name:'private'},protocolVersion:'2025-11-25'}:
        method==='tools/list'?{tools:[{name:'get_addon_status'},{name:'get_scene_info'}]}:
        {content:[{type:'text',text:params.name==='get_addon_status'?'{"blender_version":"5.0.1"}':'Scene private | abc'}]};
      console.log(JSON.stringify({jsonrpc:'2.0',id,result}));
    });
  `,{mode:0o700});
  const {api}=await nativeServer(t,dir);
  assert.equal((await api('tools')).blender,true);
  const result=await api('tools/blender',{});
  assert.equal(result.blenderVersion,'5.0.1');
  assert.doesNotMatch(JSON.stringify(result),/private/);
  await api('tools/other',{command:'sh'},404);
  assert.equal((await api('tools/unity',{},400)).error,'CLI_MISSING');
  assert.equal((await api('git/status',undefined,400)).error,'CLI_MISSING');
});

test('native Git inspection shows a bounded diff and does not include .env contents',async t=>{
  const dir=workspace(t);
  const {symlinkSync}=await import('node:fs');
  const git=spawnSync('/bin/sh',['-c','command -v git'],{encoding:'utf8'}).stdout.trim();
  symlinkSync(git,join(dir,'git'));
  const cwd=join(dir,'project');
  const run=(...args)=>{
    const result=spawnSync(git,args,{cwd,env:{HOME:dir,PATH:process.env.PATH,GIT_CONFIG_NOSYSTEM:'1'}});
    assert.equal(result.status,0);
  };
  run('init','-q');
  writeFileSync(join(cwd,'sample.txt'),'first\n');
  writeFileSync(join(cwd,'.env'),'hidden\n');
  run('add','sample.txt','.env');
  run('-c','user.name=Fixture','-c','user.email=test@example.invalid','commit','-qm','sample');
  writeFileSync(join(cwd,'sample.txt'),'second\n');
  writeFileSync(join(cwd,'.env'),'sensitive-value\n');
  const {api}=await nativeServer(t,dir);
  assert.match((await api('git/status')).text,/sample.txt/);
  const diff=await api('git/diff');
  assert.match(diff.text,/\+second/);
  assert.doesNotMatch(diff.text,/sensitive-value/);
});

test('native attachment inputs reach the provider and output media is copied into the conversation',async t=>{
  const dir=workspace(t);
  const bin=join(dir,'codex');
  writeFileSync(bin,readFileSync(bin,'utf8')
    .replace("const chunks = ['안녕 ', '🧭'];","const chunks = ['결과\\n', 'QUORUM_MEDIA out.png'];")
    .replace('log({ prompt });', "writeFileSync('out.png',readFileSync(params.input[1].path));log({prompt});"));
  const {origin,headers,api,until}=await nativeServer(t,dir);
  const pic=readFileSync(new URL('../public/icons/icon-192.png',import.meta.url));
  const media=await (await fetch(origin+'/api/uploads',{method:'POST',headers,body:pic})).json();
  const {id}=await api('rooms',{name:'산출물'});
  await api('rooms/'+id+'/message',{agents:['codex'],text:'사진',attachments:[media]});
  const room=await until(r=>r.run?.status==='done');
  const result=room.messages.at(-1).attachments[0];
  assert.equal(result.name,'out.png');
  assert.notEqual(result.id,media.id);
  rmSync(join(dir,'project','out.png'));
  assert.deepEqual(Buffer.from(await (await fetch(origin+'/api/media/'+result.id,{headers})).arrayBuffer()),pic);
});

test('media bundle restores in a separate workspace and refuses existing targets and missing originals',async t=>{
  const dir=workspace(t);
  const app=await nativeServer(t,dir);
  const pic=readFileSync(new URL('../public/icons/icon-192.png',import.meta.url));
  const media=await (await fetch(app.origin+'/api/uploads',{method:'POST',headers:app.headers,body:pic})).json();
  const {id}=await app.api('rooms',{name:'백업'});
  await app.api('rooms/'+id+'/message',{agents:['claude'],text:'첨부',attachments:[media]});
  await app.until(r=>r.run?.status==='done');
  await app.close();
  const backup=join(dir,'export');
  const bundle=out=>spawnSync(binary,['bundle',join(dir,'data','native-rooms.json'),out],{cwd:dir,env:{PATH:dir,HOME:dir},encoding:'utf8'});
  assert.equal(bundle(backup).status,0);
  assert.equal(bundle(backup).status,1);
  rmSync(join(dir,'data','native-media',media.id));
  const incomplete=join(dir,'incomplete');
  assert.equal(bundle(incomplete).status,1);
  assert.throws(()=>readFileSync(join(incomplete,'backup.json')),{code:'ENOENT'});
  const fresh=workspace(t);
  const imported=await nativeServer(t,fresh,['--import',join(backup,'backup.json')]);
  const attachment=(await imported.api('state')).rooms[0].messages[0].attachments[0];
  assert.notEqual(attachment.id,media.id);
  const res=await fetch(imported.origin+'/api/media/'+attachment.id,{headers:imported.headers});
  assert.deepEqual(Buffer.from(await res.arrayBuffer()),pic);
});

async function checkpointFixture(t) {
  const dir=workspace(t);
  const cwd=join(dir,'project');
  const {symlinkSync}=await import('node:fs');
  const git=spawnSync('/bin/sh',['-c','command -v git'],{encoding:'utf8'}).stdout.trim();
  symlinkSync(git,join(dir,'git'));
  const run=(...args)=>{
    const result=spawnSync(git,args,{cwd,env:{HOME:dir,PATH:process.env.PATH,GIT_CONFIG_NOSYSTEM:'1'},encoding:'utf8'});
    assert.equal(result.status,0,result.stderr);
    return result.stdout;
  };
  run('init','-q');
  writeFileSync(join(cwd,'source.txt'),'base');
  writeFileSync(join(cwd,'delete-me'),'restore this');
  writeFileSync(join(cwd,'.gitignore'),'calls.log\nignored\n');
  run('add','source.txt','delete-me','.gitignore');
  run('-c','user.name=Fixture','-c','user.email=test@example.invalid','commit','-qm','initial');
  writeFileSync(join(cwd,'source.txt'),'staged');
  run('add','source.txt');
  writeFileSync(join(cwd,'source.txt'),'user edit');
  writeFileSync(join(cwd,'keep'),'untracked');
  writeFileSync(join(cwd,'ignored'),'private');
  const cli=join(dir,'claude');
  writeFileSync(cli,reviewedClaude(readFileSync(cli,'utf8')).replace(
    "const chunks = ['안녕 ', '🧭'];",`
    const chunks=['검증 기록'];
    if (args.includes('acceptEdits')) {
      writeFileSync('source.txt','agent edit');
      writeFileSync('새 파일',Buffer.from([0,1,2]));
      writeFileSync('ignored','excluded');
      writeFileSync('.env','not captured');
      if (existsSync('delete-me')) (await import('node:fs')).unlinkSync('delete-me');
    }`));
  const app=await nativeServer(t,dir,['--allow-edits']);
  const {id}=await app.api('rooms',{name:'변경 복구'});
  const path='rooms/'+id+'/';
  const {runId}=await app.api(path+'message',{text:'편집',agents:['claude'],write:true});
  const room=await app.until(r=>r.run?.status==='done');
  const cp=room.checkpoints?.[0];
  assert.ok(cp,JSON.stringify(room.run));
  assert.deepEqual(cp.changes.map(c=>c.path),['delete-me','source.txt','새 파일']);
  const request=async(api,name,redo=false)=>({room:id,checkpoint:cp.id,index:cp.changes.findIndex(c=>c.path===name),
    confirm:true,redo,revision:(await api('state')).revision});
  return {dir,cwd,app,path,request,run,runId};
}

test('native rollback and redo preserve the Git index, preexisting edits and files after restart',async t=>{
  const {dir,cwd,app,request,run}=await checkpointFixture(t);
  await app.close();
  const readOnly=await nativeServer(t,dir);
  await readOnly.api('git/restore',await request(readOnly.api,'source.txt'),403);
  await readOnly.close();
  const {api}=await nativeServer(t,dir,['--allow-edits']);
  const req=await request(api,'source.txt');
  const preview=await api('git/preview',{...req,confirm:false});
  assert.equal(preview.before.text,'user edit');
  assert.equal(preview.after.text,'agent edit');
  assert.equal(readFileSync(join(cwd,'source.txt'),'utf8'),'agent edit');
  await api('git/restore',{...req,confirm:false},400);
  await api('git/restore',req);
  await api('git/restore',req,409);
  assert.equal(readFileSync(join(cwd,'source.txt'),'utf8'),'user edit');
  assert.equal(run('show',':source.txt'),'staged');
  assert.equal((await api('state')).rooms[0].run.error,'RESTORED');
  await api('git/restore',await request(api,'delete-me'));
  assert.equal(readFileSync(join(cwd,'delete-me'),'utf8'),'restore this');
  await api('git/restore',await request(api,'새 파일'));
  assert.throws(()=>readFileSync(join(cwd,'새 파일')),{code:'ENOENT'});
  assert.equal(readFileSync(join(cwd,'keep'),'utf8'),'untracked');
  for(const name of ['source.txt','새 파일','delete-me']) await api('git/restore',await request(api,name,true));
  assert.deepEqual(readFileSync(join(cwd,'새 파일')),Buffer.from([0,1,2]));
  assert.equal(readFileSync(join(cwd,'source.txt'),'utf8'),'agent edit');
  assert.throws(()=>readFileSync(join(cwd,'delete-me')),{code:'ENOENT'});
  assert.equal((await api('state')).rooms[0].run.status,'done');
});

test('native rollback rejects later modifications and replaced links, whatever is staged',async t=>{
  const {cwd,app:{api},request,run}=await checkpointFixture(t);
  const path=join(cwd,'source.txt');
  const req=await request(api,'source.txt');
  writeFileSync(path,'later user change');
  assert.equal((await api('git/restore',req,409)).error,'UNDO_CONFLICT');
  assert.equal(readFileSync(path,'utf8'),'later user change');
  writeFileSync(path,'agent edit');
  // Staging another file changes nothing about the bytes of this one.
  run('add','keep');
  await api('git/restore',req);
  assert.equal(readFileSync(path,'utf8'),'user edit');
  await api('git/restore',await request(api,'source.txt',true));
  Object.assign(req,await request(api,'source.txt'));
  renameSync(path,join(cwd,'original'));
  const {symlinkSync}=await import('node:fs');
  symlinkSync('original',path);
  assert.equal((await api('git/restore',req,409)).error,'UNDO_CONFLICT');
  assert.equal(readFileSync(join(cwd,'original'),'utf8'),'agent edit');
});

test('retry after a rollback reopens only the affected work and review, keeping the completed plan',async t=>{
  const {cwd,app:{api,until},path,request,runId}=await checkpointFixture(t);
  await api('git/restore',await request(api,'source.txt'));
  const steps=(await api('state')).rooms[0].run.steps;
  assert.deepEqual(steps.map(s=>s.status),['done','waiting','waiting']);
  await api(path+'retry',{runId,write:true});
  await until(r=>r.run.status==='done');
  const starts=readFileSync(join(cwd,'calls.log'),'utf8').trim().split('\n').map(line=>JSON.parse(line)).filter(c=>c.args);
  assert.equal(starts.length,5);
  assert.equal(readFileSync(join(cwd,'source.txt'),'utf8'),'agent edit');
});

test('damaged checkpoint bytes are rejected before changing any project file',async t=>{
  const {dir,cwd,app:{api},request}=await checkpointFixture(t);
  const req=await request(api,'source.txt');
  const snapshot=join(dir,'data','undo-'+req.checkpoint+'.json');
  writeFileSync(snapshot,'{}');
  assert.equal((await api('git/restore',req,400)).error,'UNDO_IO');
  assert.equal(readFileSync(join(cwd,'source.txt'),'utf8'),'agent edit');
});

test('a failed CLI that changed a file leaves a usable recovery point', async t=>{
  const {dir,cwd,app:{api,until},path,request}=await checkpointFixture(t);
  const bin=join(dir,'claude');
  writeFileSync(bin,readFileSync(bin,'utf8').replace("writeFileSync('source.txt','agent edit');","writeFileSync('source.txt','partially written');process.exit(2);"));
  await api(path+'message',{text:'중간 실패',agents:['claude'],write:true});
  const failed=await until(r=>r.run.status==='failed');
  assert.equal(failed.checkpoints.length,2);
  const cp=failed.checkpoints[0];
  const params=await request(api,'source.txt');
  await api('git/restore',{...params,checkpoint:cp.id,index:0});
  assert.equal(readFileSync(join(cwd,'source.txt'),'utf8'),'agent edit');
});

test('native account checks distinguish missing, signed out, unknown and authenticated without disclosing CLI output',async t=>{
  const dir=workspace(t);
  const {api,origin}=await nativeServer(t,dir);
  const probe=provider=>api('accounts',{action:'check',provider});
  const mock=(name,text)=>writeFileSync(join(dir,name),'#!'+process.execPath+'\n'+text);
  assert.equal((await fetch(origin+'/api/accounts',{method:'POST'})).status,403);
  mock('claude','console.log(JSON.stringify({loggedIn:true,email:"private",token:"secret"}))');
  mock('codex','console.error("Not logged in");process.exitCode=1');
  mock('agy','console.log("model-1\\tFirst model")');
  assert.deepEqual(await Promise.all(['claude','codex','anti'].map(probe)),[{state:'connected'},{state:'signedOut'},{state:'models'}]);
  mock('codex','console.error("Logged in using ChatGPT secret")');
  assert.deepEqual(await probe('codex'),{state:'connected'});
  mock('claude','console.log("unreadable")');
  assert.deepEqual(await probe('claude'),{state:'unknown'});
  rmSync(join(dir,'agy'));
  assert.deepEqual(await probe('anti'),{state:'missing'});
  assert.equal((await api('accounts',{action:'start',provider:'sh'},400)).error,'UNKNOWN_AGENT');
});

async function waitAccount(api,job,condition){
  for(let i=0;i<150;i++){
    const state=await api('accounts',{...job,action:'status'});
    if(condition(state))return state;
    await new Promise(r=>setTimeout(r,30));
  }
  assert.fail('account state did not change');
}

test('native Google code flow filters links, isolates requests and consumes one code without storing it',async t=>{
  const dir=workspace(t);
  writeFileSync(join(dir,'agy'),'#!'+process.execPath+'\n'+`
    if(process.argv.slice(2).join(" ")!=="acp --login")process.exit(2);
    console.log("https://accounts.google.com.bad/o/oauth2/auth?secret=bad");
    console.log("https://accounts.google.com@bad/o/oauth2/auth?secret=bad");
    process.stderr.write("https://accounts.google.com/o/oauth2/");
    setTimeout(()=>console.error("v2/auth?state=demo"),60);
    let data="";
    process.stdin.on("data",c=>data+=c).on("end",()=>{console.log(data);process.exitCode=data==="4/test_code-123\\n"?0:1});
  `);
  const {api}=await nativeServer(t,dir);
  const job=await api('accounts',{action:'start',provider:'anti'});
  assert.equal((await api('accounts',{...job,action:'start'},400)).error,'LOGIN_BUSY');
  const ready=await waitAccount(api,job,s=>s.url);
  assert.equal(ready.url,'https://accounts.google.com/o/oauth2/v2/auth?state=demo');
  const submit={...job,action:'code',code:'4/test_code-123'};
  await api('accounts',{...submit,id:'expired'},400);
  await api('accounts',{...submit,provider:'claude'},400);
  await api('accounts',{...submit,code:'invalid\ncode'},400);
  const sent=await api('accounts',submit);
  assert.equal(sent.url,null);
  assert.equal(sent.state,'submitted');
  await api('accounts',submit,400);
  const done=await waitAccount(api,job,s=>s.state!=='submitted');
  assert.equal(done.state,'finished');
  assert.doesNotMatch(JSON.stringify([sent,done,await api('state')]),/test_code|state=demo/);
});

test('native browser login handles cancellation and rejects codes for Codex',async t=>{
  const dir=workspace(t);
  const {api}=await nativeServer(t,dir);
  for(const [provider,url,args] of [['codex','https://auth.openai.com/oauth/authorize?state=test','login'],['claude','https://claude.ai/oauth/authorize?state=test','auth login']]){
    writeFileSync(join(dir,provider),'#!'+process.execPath+'\n'+`
      if(process.argv.slice(2).join(" ")!==${JSON.stringify(args)})process.exit(2);
      console.log(${JSON.stringify(url)});
      setInterval(()=>{},1000);
    `);
    const job=await api('accounts',{provider,action:'start'});
    const ready=await waitAccount(api,job,s=>s.url);
    assert.equal(ready.url,url);
    if(provider==='codex')await api('accounts',{...job,action:'code',code:'bad-code'},400);
    else assert.equal((await api('accounts',{...job,action:'code',code:'auth#state'})).state,'submitted');
    await api('accounts',{...job,action:'cancel'});
    const end=await waitAccount(api,job,s=>s.state==='cancelled');
    assert.equal(end.url,null);
  }
});

test('installation requires explicit consent, rejects overrides and protects existing CLIs',async t=>{
  const dir=workspace(t);
  const {api}=await nativeServer(t,dir);
  const request={action:'install',provider:'claude',confirmed:true};
  const before=readFileSync(join(dir,'claude'));
  for(const data of [{confirmed:false},{confirmed:undefined},{url:'https://invalid.example'},{command:'sh'}]){
    assert.equal((await api('accounts',{...request,...data},400)).error,'INVALID_INPUT');
  }
  assert.equal((await api('accounts',{...request,provider:'bash'},400)).error,'UNKNOWN_AGENT');
  assert.equal((await api('accounts',request,400)).error,'INSTALL_EXISTS');
  assert.deepEqual(readFileSync(join(dir,'claude')),before);
});

test('new CLI is available for login and execution without a PATH change or restart',async t=>{
  const dir=workspace(t);
  rmSync(join(dir,'claude'));
  const {api}=await nativeServer(t,dir);
  const probe=()=>api('accounts',{action:'check',provider:'claude'});
  assert.equal((await probe()).state,'missing');
  mkdirSync(join(dir,'.local/bin'),{recursive:true});
  const path=join(dir,'.local/bin/claude');
  writeFileSync(path,'#!'+process.execPath+'\nconsole.log(JSON.stringify({loggedIn:false}))',{mode:0o600});
  assert.equal((await api('accounts',{action:'install',provider:'claude',confirmed:true},400)).error,'INSTALL_EXISTS');
  renameSync(path,path+'.bak');
  writeFileSync(path,'#!'+process.execPath+'\nconsole.log(JSON.stringify({loggedIn:false}))',{mode:0o700});
  assert.equal((await api('tools')).claude,true);
  assert.equal((await probe()).state,'signedOut');
  const job=await api('accounts',{action:'start',provider:'claude'});
  await waitAccount(api,job,s=>s.state==='finished');
});

test('native profiles survive restart, stay attached to retries and never silently fall back',async t=>{
  const dir=workspace(t);
  const app=await nativeServer(t,dir);
  const {api,until}=app;
  const accounts=data=>api('accounts',data);
  const work=await accounts({action:'create',provider:'codex',name:'회사'});
  const privateUser=await accounts({action:'create',provider:'claude',name:'연구'});
  const profiles={codex:work.id,claude:privateUser.id};
  const {id}=await api('rooms',{name:'프로필'});
  const path='rooms/'+id+'/';
  const body={agents:['codex','claude'],text:'확인',profiles};
  await api(path+'message',{...body,profiles:{anti:privateUser.id}},400);
  await api(path+'message',{...body,profiles:{codex:privateUser.id}},400);
  assert.equal((await api('state')).rooms[0].messages.length,0);
  const program=join(dir,'claude');
  const source=readFileSync(program,'utf8').replace('profile: process.env.CODEX_HOME','profile: process.env.CLAUDE_CONFIG_DIR');
  writeFileSync(program,source);
  renameSync(program,program+'.bak');
  const {runId}=await api(path+'message',body);
  const failed=await until(r=>r.run?.status==='failed');
  assert.equal(failed.run.error,'CLI_MISSING');
  assert.deepEqual(failed.run.profiles,profiles);
  await app.close();
  renameSync(program+'.bak',program);
  const resumed=await nativeServer(t,dir);
  await resumed.api('accounts',{action:'rename',provider:'claude',profile:privateUser.id,name:'새 이름'});
  await resumed.api(path+'retry',{runId,profiles:{}},400);
  await resumed.api(path+'retry',{runId});
  await resumed.until(r=>r.run?.status==='done');
  const calls=readFileSync(join(dir,'project','calls.log'),'utf8').trim().split('\n').map(line=>JSON.parse(line)).filter(c=>c.provider);
  assert.deepEqual(calls.map(c=>c.provider),['codex','claude']);
  for(const call of calls)assert.equal(call.profile,join(dir,'.quorum-native','profiles',profiles[call.provider]));
  writeFileSync(join(dir,'project','.fixture'),'hang');
  const run=await resumed.api(path+'message',{...body,agents:['claude']});
  const remove={action:'remove',provider:'claude',profile:privateUser.id};
  await resumed.api('accounts',remove,409);
  await resumed.api(path+'stop',run);
  await resumed.until(r=>r.run?.status==='stopped');
  await resumed.api('accounts',remove);
  assert.equal((await resumed.api(path+'retry',run,400)).error,'PROFILE_MISSING');
});

test('native account login and checks use the same isolated CLI directory as the selected profile',async t=>{
  const dir=workspace(t);
  writeFileSync(join(dir,'claude'),'#!'+process.execPath+'\n'+`
    const fs=require('node:fs');
    const file=(process.env.CLAUDE_CONFIG_DIR||process.env.HOME)+'/logged-in';
    if(process.argv[3]==='login')fs.writeFileSync(file,'yes');
    else console.log(JSON.stringify({loggedIn:fs.existsSync(file)}));
  `);
  const {api}=await nativeServer(t,dir);
  const {id:profile}=await api('accounts',{provider:'claude',action:'create',name:'두 번째'});
  const request={provider:'claude',profile};
  const job=await api('accounts',{...request,action:'start'});
  await waitAccount(api,{...job,profile},s=>s.state==='finished');
  assert.equal((await api('accounts',{...request,action:'check'})).state,'connected');
  assert.equal((await api('accounts',{action:'check',provider:'claude'})).state,'signedOut');
});

test('custom MCP diagnostics only list tools, work alone receives the grant and a changed command invalidates retry',async t=>{
  const dir=workspace(t);
  const program=join(dir,'custom-mcp');
  writeFileSync(program,'#!'+process.execPath+'\n'+`
    const log=process.env.HOME+'/diag';
    require('node:readline').createInterface({input:process.stdin}).on('line',line=>{
      const {id,method}=JSON.parse(line);
      require('node:fs').appendFileSync(log,method+'\\n');
      if(!id)return;
      const result=method==='initialize'?{serverInfo:{name:'sensitive'},protocolVersion:'2025-11-25'}:
        {tools:[{name:'get_addon_status'},{name:'get_scene_info'}]};
      console.log(JSON.stringify({jsonrpc:'2.0',id,result}));
    });
  `,{mode:0o700});
  const {api,until}=await nativeServer(t,dir,['--allow-edits']);
  const spec={action:'save',program,name:'local_test',args:['--stdio'],enabled:true,confirmed:true};
  await api('custom',{...spec,confirmed:false},400);
  const {key}=await api('custom',spec);
  assert.ok(key.startsWith('custom:'));
  assert.equal((await api('custom',{action:'list'})).servers[0].key,key);
  const result=await api('custom',{action:'diagnose',key,confirmed:true});
  assert.equal(result.toolCount,2);
  assert.doesNotMatch(JSON.stringify(result),/sensitive/);
  const calls=readFileSync(join(dir,'diag'),'utf8');
  assert.match(calls,/tools\/list/);
  assert.doesNotMatch(calls,/tools\/call/);
  const {id}=await api('rooms',{name:'확인'});
  const path='rooms/'+id+'/';
  const request={text:'수정',agents:['claude'],mcp:key};
  await api(path+'message',request,403);
  const {runId}=await api(path+'message',{...request,write:true});
  const room=await until(r=>r.run?.status==='failed');
  assert.equal(room.run.error,'REVIEW_BLOCKED');
  const turns=readFileSync(join(dir,'project','calls.log'),'utf8').trim().split('\n').map(row=>JSON.parse(row)).filter(c=>c.provider);
  assert.deepEqual(turns.map(c=>c.args.includes('mcp__local_test__*')),[false,true,false,false]);
  assert.equal(turns.filter(c=>c.args.some(arg=>arg.includes(program))).length,1);
  assert.doesNotMatch(JSON.stringify(room),/custom-mcp|--stdio/);
  const changed=await api('custom',{...spec,key,args:['--updated']});
  assert.notEqual(changed.key,key);
  assert.equal((await api(path+'retry',{runId,mcp:key,write:true},400)).error,'CUSTOM_CHANGED');
  assert.equal((await api(path+'retry',{runId,mcp:changed.key,write:true},400)).error,'RETRY_GRANT');
  await api('custom',{action:'remove',key:changed.key});
  assert.deepEqual((await api('custom',{action:'list'})).servers,[]);
});

test('private remote endpoint restricts pairing, rooms, media and message grants independently of local permissions', {timeout:25000}, async t=>{
  const dir=workspace(t);
  const {request}=await import('node:http');
  const source=readFileSync(new URL('./fixtures/native-tailscale.mjs',import.meta.url),'utf8')
    .replace('#!/usr/bin/env node','#!'+process.execPath);
  writeFileSync(join(dir,'tailscale'),source,{mode:0o700});
  const {api,origin,headers,until}=await nativeServer(t,dir,['--allow-edits']);
  const remote=(action,data={},expected=200)=>api('remote',{action,...data},expected);
  assert.equal((await remote('status')).active,false);
  await remote('start',{},400);
  writeFileSync(join(dir,'conflict'),'occupied');
  assert.equal((await remote('start',{confirmed:true},400)).error,'REMOTE_BUSY');
  rmSync(join(dir,'conflict'));
  const {id:other}=await api('rooms',{name:'private-room-marker'});
  const {id:roomId}=await api('rooms',{name:'공유'});
  const image=readFileSync(new URL('../public/icons/icon-192.png',import.meta.url));
  const attach=async id=>{
    const uploaded=await fetch(origin+'/api/uploads',{method:'POST',headers,body:image});
    const file=await uploaded.json();
    await api('rooms/'+id+'/message',{agents:['claude'],text:'이미지',attachments:[file]});
    return file.id;
  };
  const hidden=await attach(other);
  const visible=await attach(roomId);
  await until(r=>r.run?.status==='done');
  const result=await remote('start',{confirmed:true});
  const host='mac.mock.ts.net';
  assert.equal(result.url,'https://'+host);
  const target=readFileSync(join(dir,'fake-target'),'utf8');
  const device=(path,token='',body,extra={})=>new Promise((resolve,reject)=>{
    const req=request(target+path,{method:body?'POST':'GET',agent:false,headers:{host,'x-forwarded-proto':'https',
      origin:'https://'+host,'content-type':'application/json','x-quorum-auth':token,...extra}},res=>{
      const buf=[];
      res.on('data',chunk=>buf.push(chunk));
      res.on('end',()=>{const bytes=Buffer.concat(buf); resolve({status:res.statusCode,bytes,
        json:res.headers['content-type']==='application/json'?JSON.parse(bytes.toString()):null});});
    });
    req.on('error',reject);
    req.end(body?JSON.stringify(body):undefined);
  });
  for(const asset of ['/','/remote.css','/remote.js'])assert.equal((await device(asset)).status,200);
  assert.equal((await device('/api/state',headers['x-quorum-auth'])).status,403);
  await remote('pair',{roomId:'bad'},404);
  // A local edit can use both a named account and a custom server. Neither
  // capability is inherited by a subsequent remote question in the same room.
  const claude=join(dir,'claude');
  writeFileSync(claude,reviewedClaude(readFileSync(claude,'utf8'))
    .replace('profile: process.env.CODEX_HOME','profile: process.env.CLAUDE_CONFIG_DIR'));
  const profile=await api('accounts',{action:'create',provider:'claude',name:'local-account'});
  const preset=await api('custom',{action:'save',program:join(dir,'codex'),name:'local_tools',
    args:['--stdio'],enabled:true,confirmed:true});
  await api('rooms/'+roomId+'/message',{text:'local edit',agents:['claude'],write:true,
    profiles:{claude:profile.id},mcp:preset.key});
  await until(r=>r.run?.status==='done'&&r.run.text==='local edit');
  const localCalls=readFileSync(join(dir,'project','calls.log'),'utf8').trim().split('\n')
    .map(line=>JSON.parse(line)).filter(c=>c.provider).slice(-3);
  assert.ok(localCalls.every(call=>call.profile.endsWith(profile.id)));
  assert.deepEqual(localCalls.map(call=>call.args.includes('mcp__local_tools__*')),[false,true,false]);
  const config=JSON.parse(localCalls[1].args[localCalls[1].args.indexOf('--mcp-config')+1]);
  assert.deepEqual(Object.keys(config.mcpServers),['local_tools']);
  assert.equal(config.mcpServers.local_tools.command,join(dir,'codex'));
  const invite=await remote('pair',{roomId});
  assert.equal(invite.link,result.url+'/#'+invite.code);
  assert.ok(invite.pairExpiresIn>0);
  const pair={code:invite.code,name:'내 폰'};
  const view=await device('/api/pair','',pair);
  assert.equal(view.status,200);
  assert.equal(view.json.ask,false);
  const key=view.json.token;
  assert.equal((await device('/api/pair','',pair)).status,403);
  assert.equal((await device('/api/state',key,undefined,{'tailscale-funnel-request':'1'})).status,403);
  assert.equal((await device('/api/state',key,undefined,{origin:'https://other.example'})).status,403);
  const state=(await device('/api/state',key)).json;
  assert.equal(state.rooms.length,1);
  assert.deepEqual(state.providers,[]);
  assert.ok(!JSON.stringify(state).includes(profile.id)&&!JSON.stringify(state).includes(preset.key));
  assert.equal(state.rooms[0].id,roomId);
  assert.equal(state.rooms[0].messages[0].attachments[0].id,visible);
  assert.doesNotMatch(JSON.stringify(state),/private-room-marker|profiles|checkpoints|nativeProject|requiresEdit/);
  assert.deepEqual((await device('/api/state',key,undefined,{'x-quorum-revision':state.revision})).json,{revision:state.revision});
  assert.deepEqual((await device('/api/media/'+visible,key)).bytes,image);
  assert.equal((await device('/api/media/'+hidden,key)).status,404);
  const ask={roomId,agent:'claude',text:'원격 질문'};
  assert.equal((await device('/api/message',key,ask)).status,403);
  for(const route of ['accounts','custom','remote','git/restore','rooms/'+roomId+'/retry','tools/choose-blender']){
    assert.equal((await device('/api/'+route,key,{action:'list'})).status,404);
  }
  const info=await remote('status');
  assert.ok(!JSON.stringify(info).includes(key)&&!JSON.stringify(info).includes(invite.code));
  await remote('revoke',{id:info.devices[0].id});
  assert.equal((await device('/api/state',key)).status,403);
  const cancelled=await remote('pair',{roomId});
  await remote('unpair');
  assert.equal((await device('/api/pair','',{...pair,code:cancelled.code})).status,403);
  const question=await remote('pair',{roomId,ask:true});
  const writer=(await device('/api/pair','',{...pair,code:question.code})).json.token;
  assert.equal((await device('/api/message',writer,{...ask,roomId:other})).status,403);
  for(const extra of [{write:true},{mcp:'blender'},{profiles:{}},{agent:'shell'}]){
    assert.equal((await device('/api/message',writer,{...ask,...extra})).status,400);
  }
  assert.equal((await device('/api/message',writer,ask)).status,200);
  const done=await until(r=>r.run?.text===ask.text&&r.run.status==='done');
  assert.equal(done.run.write,false);
  assert.equal(done.run.mcp,null);
  assert.deepEqual(done.run.profiles,{});
  assert.equal(done.messages.at(-2).deviceName,'내 폰');
  const last=readFileSync(join(dir,'project','calls.log'),'utf8').trim().split('\n')
    .map(line=>JSON.parse(line)).filter(c=>c.provider).at(-1);
  assert.equal(last.profile,undefined);
  assert.ok(!last.args.includes('mcp__local_tools__*'));
  assert.ok(last.args.includes('dontAsk'));
  assert.equal((await device('/api/logout',writer,{})).status,200);
  assert.equal((await device('/api/state',writer)).status,403);
  assert.equal((await remote('stop')).active,false);
  await assert.rejects(device('/api/state',writer));
});
