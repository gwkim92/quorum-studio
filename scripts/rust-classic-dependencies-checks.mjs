// The host, git, npm and node are real. The provider and npm workspace are
// local fixtures. No registry or credentials are needed.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {existsSync,mkdirSync,readFileSync,symlinkSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';

test('an isolated retry prepares missing npm workspaces, retains finished steps and clears the stale notice',async t=>{
  const {home,projects,start}=fixture(t);
  const workspace=projects[0].root;
  const name='검증 재개';
  const binary=tool=>execFileSync('which',[tool],{encoding:'utf8'}).trim();
  symlinkSync(binary('git'),join(home,'git'));
  symlinkSync(process.execPath,join(home,'node'));
  const pkg={name:'fixture',version:'1.0.0',workspaces:['packages/*'],scripts:{postinstall:'exit 7'}};
  const core={name:'workspace-core',version:'1.0.0'};
  const lock={name:'fixture',version:'1.0.0',lockfileVersion:3,requires:true,packages:{
    '':pkg,'node_modules/workspace-core':{link:true,resolved:'packages/core'},'packages/core':core
  }};
  mkdirSync(join(workspace,'packages/core'),{recursive:true});
  for(const [path,value] of [['package.json',pkg],['package-lock.json',lock],['packages/core/package.json',core]]){
    writeFileSync(join(workspace,path),JSON.stringify(value));
  }
  writeFileSync(join(workspace,'.gitignore'),'node_modules/\n');
  const git=(...args)=>execFileSync(join(home,'git'),['-c','core.hooksPath=/dev/null','-c','user.name=Test','-c','user.email=test@example.invalid',...args],
    {cwd:workspace,env:{HOME:home,GIT_CONFIG_NOSYSTEM:'1',PATH:process.env.PATH}});
  git('init','-q');git('add','.');git('commit','-qm','npm workspace fixture');
  writeFileSync(join(home,'claude'),'#!'+process.execPath+'\n'+String.raw`
const fs=require('node:fs');
if(process.argv[2]==='auth') { console.log('{"loggedIn":true}');process.exit(0); }
const prompt=fs.readFileSync(0,'utf8');
const review=prompt.includes('requiredCheckIds');
const ready=fs.existsSync('node_modules/workspace-core/package.json');
const notice=prompt.includes('호스트가 잠금 파일에 따른 오프라인');
fs.appendFileSync(process.env.HOME+'/calls',JSON.stringify({review,ready,notice,cwd:process.cwd()})+'\n');
if(!review){
  fs.writeFileSync('result.txt','ok');
  console.log(JSON.stringify({type:'result',result:'변경 완료\nHABLYU_RESULT done'}));
} else {
  const evidence=ready?'result.txt:1 및 workspace-core 패키지 확인':'패키지 미설치';
  console.log(JSON.stringify({type:'result',structured_output:{message:evidence,verdict:ready?'PASS':'BLOCKED',
    checks:[{id:'execute',status:ready?'passed':'not_run',evidence}],findings:[]}}));
}
`,{mode:0o700});
  const {classic}=await start();
  const {id}=await classic('rooms',{body:{name,workspace},status:201});
  const path='rooms/'+id;
  await classic(path+'/settings',{body:{name,workspace,enabledAgents:['claude'],allowTestShell:true,nativeConfirmAccess:id}});
  const result=async ({runId})=>{
    for(let i=0;i<300;i++){
      const room=await classic(path);
      if(room.run?.id===runId && room.run.status!=='running') return room;
      await delay(50);
    }
    assert.fail('Timed out waiting for the mock review');
  };
  const first=await result(await classic(path+'/message',{body:{mode:'work',isolate:true,text:'@클로 결과를 작성해줘'},status:202}));
  assert.equal(first.run.outcome.code,'REVIEW_BLOCKED');
  assert.equal(first.run.outcome.state,'unverified');
  assert.equal(existsSync(join(workspace,'result.txt')),false);
  symlinkSync(binary('npm'),join(home,'npm'));
  const blocked=first.messages.findLast(m=>m.failure?.retryable);
  const retry=blocked?.taskId?['/retry-task',{taskId:blocked.taskId}]:['/retry-message',{messageId:blocked?.id}];
  const second=await result(await classic(path+retry[0],{body:retry[1],status:202}));
  assert.equal(second.run.status,'done',second.run.error);
  const calls=readFileSync(join(home,'calls'),'utf8').trim().split('\n').map(line=>JSON.parse(line));
  assert.deepEqual(calls.map(({review,ready,notice})=>[review,ready,notice]),[[false,false,true],[true,false,true],[true,true,false]]);
  assert.notEqual(calls[0].cwd,workspace);
  assert.equal(new Set(calls.map(c=>c.cwd)).size,1);
  assert.equal(existsSync(join(calls[0].cwd,'node_modules')),false);
  assert.equal(existsSync(join(workspace,'node_modules')),false);
  assert.equal(readFileSync(join(workspace,'result.txt'),'utf8'),'ok');
});
