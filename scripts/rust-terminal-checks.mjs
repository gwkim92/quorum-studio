import test from 'node:test';
import assert from 'node:assert/strict';
import {existsSync,mkdirSync,realpathSync} from 'node:fs';
import {join} from 'node:path';
import {setTimeout as wait} from 'node:timers/promises';
import {nativeServer,workspace} from './rust-native-fixture.mjs';
import {previewAddress} from '../crates/quorum-native/src/terminal.js';

const start=command=>({action:'start',confirmed:true,command});
const status={action:'state'};
async function until(api,predicate){
  for(let i=0;i<160;i++){
    const state=await api('terminal',status);
    if(predicate(state))return state;
    await wait(35);
  }
  assert.fail('terminal did not reach the requested state');
}

test('개발 서버는 지정한 숫자 루프백 주소만 열고 앱 포트와 인증 정보는 거부한다',()=>{
  const parse=text=>previewAddress(text,['49003',50001]);
  assert.equal(parse('3000'),'http://127.0.0.1:3000/');
  assert.equal(parse('localhost:5173/index.html'),'http://127.0.0.1:5173/index.html');
  assert.equal(parse('http://127.0.0.1:65535/docs/demo'),'http://127.0.0.1:65535/docs/demo');
  for(const bad of ['49003','localhost:50001','4387','8444','0','1023','65536',':3000',
    'http://localhost:3000#secret','http://127.0.0.1:3000/?token=token','http://user@localhost:3000',
    'http://127.0.0.1:3000//host','//127.0.0.1:3000','localhost:3000/../test','localhost:3000\\foo',
    'https://localhost:3000','http://127.0.0.2:3000','http://2130706433:3000','http://127.0.0.1.invalid:3000',
    'http://example.com','data:text/html,abc','javascript:void(0)']){
    assert.equal(parse(bad),null,bad);
  }
});

test('인증과 편집 권한, 명시적 실행 요청 없는 명령을 차단한다',async t=>{
  const read=await nativeServer(t,workspace(t));
  for(const body of [status,start('echo test'),{action:'clear'}]){
    assert.equal((await read.api('terminal',body,403)).error,'EDIT_DISABLED');
  }
  const {api,origin}=await nativeServer(t,workspace(t),['--allow-edits']);
  const res=await fetch(origin+'/api/terminal',{method:'POST',headers:{'content-type':'application/json'},body:JSON.stringify(start('echo test'))});
  assert.equal(res.status,403);
  assert.equal((await api('terminal',{action:'start',command:'echo test'},400)).error,'CONFIRM_REQUIRED');
  assert.equal((await api('terminal',start('sudo echo test'),403)).error,'TERMINAL_BLOCKED');
  for(const bad of [start(''),start(' \n'),start('x'.repeat(1001)),{...start('pwd'),cwd:'/'}]){
    assert.equal((await api('terminal',bad,400)).error,'INVALID_INPUT');
  }
  assert.deepEqual((await api('terminal',status)).entries,[]);
  const csp=(await fetch(origin)).headers.get('content-security-policy');
  assert.match(csp,/frame-src http:\/\/127\.0\.0\.1:\*(?:;|$)/u);
  assert.match(csp,/frame-ancestors 'none'/u);
});

test('터미널 작업 디렉터리, 종료 코드, 출력 상한 및 세션 기록 분리를 확인한다',async t=>{
  const dir=workspace(t), project=realpathSync(join(dir,'project'));
  const {api}=await nativeServer(t,dir,['--allow-edits']);
  await api('terminal',start('pwd; printf "stderr-marker" >&2; exit 7'));
  const state=await until(api,s=>!s.running);
  const job=state.entries[0];
  assert.equal(job.status,'failed');
  assert.equal(job.exitCode,7);
  assert.ok(job.output.includes(project));
  assert.ok(job.output.includes('stderr-marker'));
  assert.deepEqual(await api('terminal',{...status,after:state.revision}),{revision:state.revision,running:false});
  assert.ok(!JSON.stringify(await api('state')).includes('stderr-marker'));
  await api('terminal',start("printf '%70000s' tail"));
  const large=(await until(api,s=>!s.running)).entries.at(-1);
  assert.equal(large.status,'done');
  assert.equal(large.truncated,true);
  assert.equal(large.output.length,64*1024);
  assert.ok(large.output.endsWith('tail'));
  assert.deepEqual((await api('terminal',{action:'clear'})).entries,[]);
});

test('실행 중인 로그를 다시 읽고 프로젝트 전환과 오래된 중지 요청을 분리한다',async t=>{
  const dir=workspace(t), other=join(dir,'other');
  mkdirSync(other);
  const {api,origin,headers}=await nativeServer(t,dir,['--allow-edits','--project',other]);
  const initial=await api('terminal',start('printf ready; /bin/sleep 30'));
  const id=initial.entries[0].id;
  const running=await until(api,s=>s.running&&s.entries.at(-1)?.output==='ready');
  assert.equal(running.entries[0].id,id);
  const change=await api('terminal',{...status,after:initial.revision,latest:id});
  assert.equal(change.entries,undefined);
  assert.equal(change.latest.output,'ready');
  assert.equal((await api('terminal',{...status,latest:'stale'})).entries[0].id,id);
  const {projects}=await api('projects');
  assert.equal(projects[0].terminalRunning,true);
  assert.equal(projects[1].terminalRunning,false);
  const second=await fetch(origin+'/api/terminal',{method:'POST',headers:{...headers,'x-quorum-project':projects[1].id,'content-type':'application/json'},body:JSON.stringify(status)});
  assert.equal(second.status,200);
  assert.deepEqual((await second.json()).entries,[]);
  assert.equal((await api('terminal',start('echo again'),409)).error,'BUSY');
  assert.equal((await api('terminal',{action:'clear'},409)).error,'BUSY');
  assert.equal((await api('terminal',{action:'stop',id:'old'},409)).error,'STALE_RUN');
  assert.equal((await api('terminal',{action:'stop',id})).entries[0].status,'stopping');
  const done=await until(api,s=>!s.running);
  assert.equal(done.entries[0].status,'stopped');
  assert.equal(done.entries[0].output,'ready');
});

test('호스트를 종료하면 활성 셸도 중지하고 새 실행에는 기록을 남기지 않는다',async t=>{
  const dir=workspace(t);
  const {api,close}=await nativeServer(t,dir,['--allow-edits']);
  await api('terminal',start('trap "echo stopped > shell-stopped; exit 0" TERM; echo ready; /bin/sleep 30; echo unexpected'));
  await until(api,s=>s.running&&s.entries[0].output.includes('ready'));
  await close();
  assert.ok(existsSync(join(dir,'project','shell-stopped')));
  const next=await nativeServer(t,dir,['--allow-edits']);
  assert.deepEqual((await next.api('terminal',status)).entries,[]);
});

test('호스트가 SIGKILL로 비정상 종료돼도 실행 중이던 터미널 자식 프로세스를 정리한다',async t=>{
  const dir=workspace(t);
  const {api,child,close}=await nativeServer(t,dir,['--allow-edits']);
  await api('terminal',start('trap "" TERM; echo "pid=$$"; /bin/sleep 30'));
  const running=await until(api,s=>s.running&&/pid=\d+/u.test(s.entries[0]?.output||''));
  const pid=Number(running.entries[0].output.match(/pid=(\d+)/u)[1]);
  assert.ok(pid>1);
  const gone=target=>{
    try{
      process.kill(target,0);
      return false;
    }catch(err){
      return err?.code==='ESRCH';
    }
  };
  let reaped=false;
  t.after(()=>{
    if(reaped)return;
    if(!gone(-pid)){try{process.kill(-pid,'SIGKILL');}catch{}}
    if(!gone(pid)){try{process.kill(pid,'SIGKILL');}catch{}}
  });
  assert.equal(gone(-pid),false);
  assert.equal(gone(pid),false);
  child.kill('SIGKILL');
  await close();
  for(let i=0;i<200;i++){
    if(gone(-pid)&&gone(pid)){reaped=true;break;}
    await wait(25);
  }
  assert.equal(reaped,true,'orphan child process group was not reaped after host SIGKILL');
});
