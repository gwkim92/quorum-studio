// Exercise the installed host and its private store. Only the provider CLIs are simulated.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {readFileSync, symlinkSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';

async function provider() {
  const fs = require('node:fs');
  const {randomUUID} = require('node:crypto');
  const {basename, join} = require('node:path');
  const {createInterface} = require('node:readline');
  const args = process.argv.slice(2);
  const bin = basename(__filename);
  const cwd = process.cwd();
  if (__dirname !== process.env.HOME) process.exit(2);
  const emit = row => console.log(JSON.stringify(bin === 'agy' ? {jsonrpc:'2.0', ...row} : row));
  if (args[0] === '--version') return console.log('fixture 1.2.3');
  if (args.join(' ') === 'auth status --json') return emit({loggedIn:true});
  if (args.join(' ') === 'login status') return console.log('Logged in using fixture');
  if (args.join(' ') === 'models') return console.log('test-model\tTest Model');
  const record = row => fs.appendFileSync(join(__dirname,'calls'), JSON.stringify(row) + '\n');
  const result = role => {
    if (role === 'plan') return {
      message:'파일 변경 계획', questions:[], questionOptions:[], tasks:[{
        agent:'claude', title:'결과 기록', instruction:'result.txt 변경', stepId:'edit',
        scope:'workspace', phase:'implement', dependsOn:[], computerUse:false,
      }],
    };
    if (role === 'review') return {message:'파일 확인 완료', verdict:'PASS', findings:[],
      checks:[{id:'execute',status:'passed',evidence:'result.txt:1',verificationId:'',recheckCommand:''}]};
    if (fs.statSync('.git',{throwIfNoEntry:false})?.isFile()) fs.appendFileSync('result.txt','isolated\n');
    return {message:'결과 기록 완료',status:'done',reason:'none',need:''};
  };
  if (bin === 'claude') {
    fs.readFileSync(0,'utf8');
    const flag = name => args.includes(name) ? args[args.indexOf(name) + 1] : undefined;
    const schema = JSON.parse(flag('--json-schema')).properties;
    const role = schema.tasks ? 'plan' : schema.verdict ? 'review' : 'work';
    const resume = flag('--resume');
    const session = resume || randomUUID();
    record({role, session, resume, cwd, profile:process.env.CLAUDE_CONFIG_DIR,
      ephemeral:args.includes('--no-session-persistence'), tools:flag('--tools')});
    return emit({type:'result',session_id:session,structured_output:result(role)});
  }

  // Keep archive state across app-server processes so that a bare resume
  // cannot silently pass without restoring the original thread.
  const marker = id => join(__dirname,'archived-' + id);
  let opened;
  for await (const line of createInterface({input:process.stdin})) {
    const {id,method,params} = JSON.parse(line);
    const reply = result => emit({id,result});
    if (method === 'initialize') {
      reply({agentCapabilities:{sessionCapabilities:{resume:{}}}});
    } else if (method === 'thread/archive' || method === 'thread/unarchive') {
      const session = params.threadId;
      record({method, session});
      if (method === 'thread/archive') fs.writeFileSync(marker(session),'');
      else fs.unlinkSync(marker(session));
      reply({});
    } else if (method === 'thread/start' || method === 'thread/resume') {
      const session = params.threadId || randomUUID();
      if (fs.existsSync(marker(session))) {
        emit({id,error:{code:-32001,message:'Thread archived'}});
        continue;
      }
      opened = {session, method, resume:params.threadId, ephemeral:params.ephemeral};
      const now = new Date();
      const date = now.toISOString().slice(0,10).replaceAll('-','/');
      const path = join(__dirname,'.codex','sessions',date,
        'rollout-' + now.toISOString().slice(0,19).replaceAll(':','-') + '-' + session + '.jsonl');
      reply({thread:{id:session, createdAt:Math.floor(now.getTime()/1000), path, ephemeral:params.ephemeral}});
    } else if (method === 'session/new' || method === 'session/resume') {
      const session = params.sessionId || randomUUID();
      opened = {session, method, resume:params.sessionId};
      reply({sessionId:session});
    } else if (method === 'turn/start' || method === 'session/prompt') {
      const {threadId,sessionId} = params;
      if ((threadId || sessionId) !== opened.session) process.exit(3);
      const review = threadId ? params.outputSchema?.properties.verdict
        : params.prompt[0].text.includes('requiredCheckIds');
      const role = review ? 'review' : 'work';
      record({...opened,role,cwd});
      const text = JSON.stringify(result(role));
      if (threadId) {
        reply({});
        emit({method:'item/agentMessage/delta',params:{threadId,delta:text}});
        emit({method:'turn/completed',params:{threadId,turn:{status:'completed'}}});
      } else {
        emit({method:'session/update',params:{sessionId,update:{
          sessionUpdate:'agent_message_chunk',content:{type:'text',text},
        }}});
        reply({stopReason:'end_turn'});
      }
    } else if (id != null) reply({});
  }
}

async function setup(t, agent, isolated = false) {
  const {home,projects,start} = fixture(t);
  const workspace = projects[0].root;
  writeFileSync(join(workspace,'result.txt'),'initial\n');
  if (isolated) {
    const git = execFileSync('which',['git'],{encoding:'utf8'}).trim();
    symlinkSync(git,join(home,'git'));
    const run = (...args) => execFileSync(git,['-c','core.hooksPath=/dev/null',...args],{
      cwd:workspace,env:{HOME:home,GIT_CONFIG_NOSYSTEM:'1',PATH:process.env.PATH},
    });
    run('init','-q');
    run('add','result.txt');
    run('-c','user.name=Test','-c','user.email=test@example.invalid','commit','-qm','fixture');
  }
  writeFileSync(join(home,agent === 'anti' ? 'agy' : agent),
    '#!' + process.execPath + '\n(' + provider.toString() + ')();\n',{mode:0o700});
  const log = join(home,'calls');
  writeFileSync(log,'');
  const calls = () => readFileSync(log,'utf8').split('\n').filter(Boolean).map(line => JSON.parse(line));
  const {classic} = await start();
  async function room(name) {
    const body = {name,workspace,coordinator:agent};
    const {id} = await classic('rooms',{body,status:201});
    const path = 'rooms/' + id;
    const settings = extra => classic(path + '/settings',{body:{...body,enabledAgents:[agent],...extra}});
    await settings();
    async function turn(note, extra = {}) {
      const offset = calls().length;
      const body = {mode:'work', text:'@' + agent + ' result.txt ' + note, ...extra};
      const {runId} = await classic(path + '/message',{body,status:202});
      for (let i=0; i<300; i++) {
        const view = await classic(path);
        if (view.run?.id === runId && !['running','stopping'].includes(view.run.status)) {
          assert.equal(view.run.status,'done',view.run.error || note);
          const events = calls().slice(offset);
          const turns = events.filter(c => c.role);
          assert.deepEqual(turns.map(c => c.role),body.mode === 'plan' ? ['plan'] : ['work','review']);
          const [writer,reviewer] = turns;
          if (reviewer) {
            assert.notEqual(reviewer.session,writer.session);
            assert.equal(reviewer.resume,undefined);
            if (agent !== 'anti') assert.equal(reviewer.ephemeral,true);
          }
          return {view,writer,reviewer,events};
        }
        await delay(40);
      }
      assert.fail('Timed out waiting for ' + note);
    }
    return {id,path,turn,settings};
  }
  return {room,classic,workspace};
}

for (const agent of ['claude','codex','anti']) {
  test('distinct work tasks keep their own history while sharing one room session · ' + agent,async t => {
    const {room} = await setup(t,agent);
    const {turn} = await room('일반 작업');
    const first = await turn('제목 변경');
    const second = await turn('설명 변경');
    const [original] = first.view.tasks;
    const [kept,added] = second.view.tasks;
    assert.equal(first.view.sessions[agent],true);
    assert.equal(second.view.sessions[agent],true);
    assert.equal(second.view.tasks.length,2);
    assert.notEqual(added.id,original.id);
    assert.deepEqual(kept,original);
    assert.deepEqual(second.view.history.map(r => r.taskIds),[[original.id],[added.id]]);
    assert.notEqual(added.instruction,original.instruction);
    for (const task of [kept,added]) {
      assert.equal(task.status,'done');
      assert.equal(task.agent,agent);
      assert.ok(task.messages.some(m => m.author === agent && m.taskId === task.id && m.runId === task.runId));
    }
    const session = first.writer.session;
    assert.ok(session);
    assert.equal(first.writer.resume,undefined);
    assert.equal(second.writer.resume,session);
    assert.equal(second.writer.session,session);
    assert.ok(!JSON.stringify(second.view).includes(session));
    if (agent === 'codex') {
      assert.equal(first.writer.ephemeral,false);
      assert.deepEqual(first.events.map(c => c.method),['thread/start','thread/archive','thread/start']);
      assert.deepEqual(second.events.map(c => c.method),
        ['thread/unarchive','thread/resume','thread/archive','thread/start']);
      for (const c of [...first.events,...second.events].filter(c => !c.role)) assert.equal(c.session,session);
    } else if (agent === 'claude') {
      assert.equal(first.writer.ephemeral,false);
      assert.equal(second.writer.ephemeral,false);
    } else {
      assert.equal(first.writer.method,'session/new');
      assert.equal(second.writer.method,'session/resume');
      assert.equal(second.reviewer.method,'session/new');
    }
  });
}

test('room, profile, access and explicit resets bound the shared work session',async t => {
  const {room,classic} = await setup(t,'claude');
  const {id,path,turn,settings} = await room('기본 방');
  const first = await turn('첫 변경');
  const other = await room('같은 프로젝트의 다른 방');
  const separate = await other.turn('별도 변경');
  assert.equal(separate.writer.resume,undefined);
  const {profile} = await classic('accounts/claude/profiles',{body:{name:'Team'},status:201});
  const activate = profileId => classic('accounts/claude/activate',{body:{profileId}});
  await activate(profile.id);
  const named = await turn('다른 계정으로 변경');
  assert.equal(named.writer.profile,profile.dir);
  assert.equal(named.writer.resume,undefined);
  await activate('default');
  assert.equal((await turn('기본 계정으로 변경')).writer.resume,first.writer.session);
  await settings({allowTestShell:true,nativeConfirmAccess:id});
  const granted = await turn('새 권한으로 변경');
  assert.match(granted.writer.tools,/Bash/u);
  assert.equal(granted.writer.resume,undefined);
  const [taskId] = granted.view.run.taskIds;
  await classic(path + '/reset-session',{body:{taskId}});
  const reset = await turn('개별 작업 초기화 후 변경',{taskId});
  assert.equal(reset.writer.resume,undefined);
  await classic(path + '/reset-session',{body:{agent:'claude'}});
  assert.equal((await classic(path)).sessions.claude,undefined);
  const fresh = await turn('공용 세션 초기화 후 변경');
  assert.equal(fresh.writer.resume,undefined);
  assert.equal((await turn('다음 변경')).writer.resume,fresh.writer.session);
});

test('Claude planning and isolated edits leave the ordinary writer session intact',async t => {
  const {room,classic,workspace} = await setup(t,'claude',true);
  const {path,turn} = await room('격리 작업');
  const first = await turn('제목 변경');
  const planning = await turn('변경 계획',{mode:'plan'});
  assert.equal(planning.view.plan.status,'pending');
  assert.equal(planning.writer.ephemeral,true);
  assert.equal(planning.writer.resume,undefined);
  await classic(path + '/dismiss-plan',{body:{planId:planning.view.plan.id}});
  const isolated = await turn('별도 사본에서 변경',{isolate:true});
  assert.notEqual(isolated.writer.cwd,workspace);
  assert.equal(isolated.writer.ephemeral,true);
  assert.equal(isolated.writer.resume,undefined);
  assert.equal(readFileSync(join(workspace,'result.txt'),'utf8'),'initial\nisolated\n');
  const next = await turn('원래 폴더에서 변경');
  assert.equal(next.writer.cwd,workspace);
  assert.equal(next.writer.resume,first.writer.session);
});
