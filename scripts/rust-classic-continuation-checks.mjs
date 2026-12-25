// What a user can add, continue or repair around a run, against the installed
// host in a private HOME. Only the CLI is scripted.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {existsSync, mkdirSync, readFileSync, rmSync, symlinkSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';

// Answers one turn. A file named hold-<kind> keeps the turn open, and
// replies.json holds what to say for each kind of turn, in order.
async function provider() {
  const fs = require('node:fs');
  const args = process.argv.slice(2);
  const emit = obj => console.log(JSON.stringify(obj));
  if (args.join(' ') === 'auth status --json') return emit({loggedIn:true});
  const flag = key => args[args.indexOf(key) + 1];
  const schema = args.includes('--json-schema') ? JSON.parse(flag('--json-schema')).properties : {};
  const prompt = fs.readFileSync(0,'utf8');
  const done = structured_output => emit({type:'result',structured_output});
  if (schema.action?.enum.includes('decline')) return done({action:'decline',github:'none'});
  const kind = schema.action ? 'decide' : schema.verdict ? 'review' : schema.write ? 'steer' :
    !schema.status ? 'answer' : flag('--tools') ? 'write' : 'result';
  const file = name => __dirname+'/'+name;
  fs.appendFileSync(file('calls'),JSON.stringify({kind,prompt})+'\n');
  const nth = fs.readFileSync(file('calls'),'utf8').trim().split('\n')
    .filter(line => JSON.parse(line).kind === kind).length;
  // What the local tools of the host answer, in the order of the calls.
  async function use(calls) {
    const {command,args} = JSON.parse(flag('--mcp-config')).mcpServers.quorum_local;
    const relay = require('node:child_process').spawn(command,args,{stdio:['pipe','pipe','ignore']});
    const lines = require('node:readline').createInterface({input:relay.stdout})[Symbol.asyncIterator]();
    let id = 0;
    const ask = async (method,params = {}) => {
      relay.stdin.write(JSON.stringify({jsonrpc:'2.0',id:++id,method,params})+'\n');
      return JSON.parse((await lines.next()).value).result;
    };
    await ask('initialize',{protocolVersion:'2025-06-18'});
    const {tools} = await ask('tools/list');
    const answers = [];
    for (const [name,input] of calls) {
      const offered = tools.find(tool => tool.name === name)?.inputSchema.properties.command?.enum;
      const {isError,content:[{text}]} = await ask('tools/call',{name,arguments:input});
      answers.push({name,command:input.command,offered,...isError ? {refused:text} : {answer:JSON.parse(text)}});
      fs.appendFileSync(file('used'),JSON.stringify(answers.at(-1))+'\n');
    }
    relay.stdin.end();
    return answers;
  }
  while (fs.existsSync(file('hold-'+kind))) await new Promise(next => setTimeout(next,20));
  const replies = JSON.parse(fs.readFileSync(file('replies.json'),'utf8'))[kind] ?? [];
  const {edit,prose,permission,run = [],...reply} = replies[Math.min(nth,replies.length)-1] ?? {};
  if (edit) fs.appendFileSync(edit,'edited\n');
  // An approved request goes on in a new turn of the same step.
  if (permission) await use([['quorum_request_permission',permission]]);
  if (kind === 'decide') {
    const decision = {action:'work',write:true,computerUse:false,message:'고치겠습니다.',questions:[],
      questionOptions:[],consultations:[],planTaskIds:[],taskId:'',preset:'',participants:[],temporaryRoles:[],
      tasks:[{agent:'claude',stepId:'edit',title:'수정',instruction:'요청한 부분을 수정하세요.',phase:'implement',
        scope:'workspace',dependsOn:[],computerUse:false}],
      requirements:[{id:'R1',source:'S1',criterion:'요청한 부분이 수정되었다.',stepIds:['edit'],browser:false}],...reply};
    return prose ? emit({type:'result',result:prose.replace('@',JSON.stringify(decision))}) : done(decision);
  }
  if (kind === 'write' || kind === 'result')
    return done({message:'수정했습니다.',status:'done',reason:'none',need:'',...reply});
  if (kind === 'steer') return done({write:true,message:'추가로 반영하겠습니다.',...reply});
  if (kind === 'answer') return emit({type:'result',result:'답변입니다.',structured_output:{message:'답변입니다.'}});
  const {requiredCheckIds} = JSON.parse(prompt.split('\n').find(line => line.includes('"requiredCheckIds"')));
  const basis = reply.command ? {basis:'command',recheckCommand:reply.command,recheckCwd:reply.folder ?? '.'} :
    {basis:'inspection',recheckCommand:'',recheckCwd:''};
  const check = id => ({id,status:reply.status ?? 'passed',evidence:'cart.js:1을 확인했습니다.',
    verificationId:'',...basis});
  if (!run.length) return done({message:'검토했습니다.',verdict:reply.verdict ?? 'PASS',
    findings:reply.findings ?? [],checks:requiredCheckIds.map(check)});
  // A review with commands passes with the result that the host has recorded
  // for the first of them.
  const answers = await use(requiredCheckIds.flatMap(checkId =>
    run.map(command => ['quorum_run_command',{command,checkId}])));
  const checks = requiredCheckIds.map((id,i) => {
    const {verification} = answers[i*run.length].answer ?? {};
    return verification?.complete
      ? {...check(id),basis:'command',recheckCommand:'',recheckCwd:'',verificationId:verification.id}
      : {...check(id),basis:'command',status:'not_run',recheckCommand:run[0],recheckCwd:'.'};
  });
  done({message:'검토했습니다.',verdict:checks.some(row => row.status !== 'passed') ? 'BLOCKED' : 'PASS',
    findings:[],checks});
}

// The private HOME is the whole PATH of the host.
function repository(home,root) {
  const binary = execFileSync('/bin/sh',['-c','command -v git'],{encoding:'utf8'}).trim();
  symlinkSync(binary,join(home,'git'));
  const env = {HOME:home,PATH:home,GIT_CONFIG_NOSYSTEM:'1'};
  const git = (...args) => execFileSync(binary,args,{cwd:root,env,stdio:'ignore'});
  git('init','-q');
  git('config','user.name','Fixture');
  git('config','user.email','fixture@example.invalid');
  git('add','.');
  git('commit','-qm','first');
}

async function studio(t,replies = {},{git = false,npm} = {}) {
  const {home,dir,projects,start} = fixture(t);
  const workspace = projects[0].root;
  const store = join(dir,'projects',createHash('sha256').update(workspace).digest('hex'),'native-rooms.json');
  const file = name => join(home,name);
  writeFileSync(file('claude'),'#!'+process.execPath+'\n('+provider.toString()+')();\n',{mode:0o700});
  writeFileSync(file('replies.json'),JSON.stringify({write:[{edit:'cart.js'}],...replies}));
  writeFileSync(join(workspace,'cart.js'),'export const total = 0;\n');
  if (git) repository(home,workspace);
  if (npm) writeFileSync(file('npm'),'#!/bin/sh\n'+npm+'\n',{mode:0o700});
  const {classic,request} = await start();
  const {id} = await classic('rooms',{body:{name:'장바구니',workspace,enabledAgents:['claude']},status:201});
  const path = 'rooms/'+id;
  // The CLI may still be writing the last line.
  const calls = () => existsSync(file('calls'))
    ? readFileSync(file('calls'),'utf8').split('\n').slice(0,-1).map(line => JSON.parse(line)) : [];
  const until = async (what,check) => {
    for (let i=0; i<400; i++) {
      const found = await check();
      if (found) return found;
      await delay(30);
    }
    assert.fail('Timed out waiting for '+what+' '+JSON.stringify(calls().map(call => call.kind)));
  };
  return {
    classic, path, workspace, calls, until,
    // The routes of the host's own page, and what the host has saved.
    native: request,
    saved: () => readFileSync(store,'utf8'),
    // The calls of the local tools and what came back.
    used: () => existsSync(file('used'))
      ? readFileSync(file('used'),'utf8').trim().split('\n').map(line => JSON.parse(line)) : [],
    // The card on which an agent asks for a permission.
    card: () => until('a permission card',async () => (await classic(path)).run.mcpPermissions?.[0]),
    // The replies from now on, for turns of this kind that did not start yet.
    reply: (kind,...next) => {
      const all = JSON.parse(readFileSync(file('replies.json'),'utf8'));
      const past = calls().filter(call => call.kind === kind).length;
      all[kind] = [...Array.from({length:past},() => ({})),...next];
      writeFileSync(file('replies.json'),JSON.stringify(all));
    },
    attach: (name,text) => classic(path+'/attachments',{status:201,
      body:{name,mimeType:'text/markdown',dataBase64:Buffer.from(text).toString('base64')}}),
    kinds: () => calls().map(call => call.kind),
    prompts: kind => calls().filter(call => call.kind === kind).map(call => call.prompt),
    post: (action,body,status = 202) => classic(path+'/'+action,{body,status}),
    hold: kind => writeFileSync(file('hold-'+kind),''),
    release: kind => rmSync(file('hold-'+kind)),
    started: (kind,count = 1) => until(kind,() => calls().filter(call => call.kind === kind).length >= count),
    // The host releases a run right after it has stored the result.
    ended: async runId => {
      await until('the end of the run',async () => {
        const {run} = await classic(path);
        return run?.id === runId && !['running','stopping'].includes(run.status);
      });
      await delay(50);
      return classic(path);
    },
  };
}

const note = (room,text) => room.messages.find(m => m.steering && m.text === text);
// With this file the project has a test, and a check without its script has not
// failed. Nobody has allowed the test yet.
const TESTED = JSON.stringify({scripts:{test:'node --test'}});

test('a note sent during the last edit is carried out and checked before the one review',async t => {
  const s = await studio(t);
  s.hold('write');
  const {runId} = await s.post('message',{mode:'auto',text:'합계를 고쳐줘'});
  await s.started('write');
  await s.post('steer',{text:'환불 사유 칸도 넣어줘'});
  assert.equal(note(await s.classic(s.path),'환불 사유 칸도 넣어줘').steeringState,'queued');
  s.release('write');
  const room = await s.ended(runId);
  assert.deepEqual(s.kinds(),['decide','write','steer','write','review']);
  assert.ok(s.prompts('write')[1].includes('환불 사유 칸도 넣어줘'));
  assert.match(s.prompts('review')[0],/"requiredCheckIds":\[[^\]]*"added-1"/u);
  assert.equal(room.run.outcome.state,'done');
  const {steeringState,steeredTo} = note(room,'환불 사유 칸도 넣어줘');
  assert.deepEqual([steeringState,steeredTo],['delivered',['claude']]);
});

test('a note sent during a review survives a review that cannot pass',async t => {
  const s = await studio(t,{review:[{verdict:'BLOCKED',status:'not_run',command:'npm test'}]});
  writeFileSync(join(s.workspace,'package.json'),TESTED);
  s.hold('review');
  const {runId} = await s.post('message',{mode:'auto',text:'합계를 고쳐줘'});
  await s.started('review');
  await s.post('steer',{text:'환불 사유 칸도 넣어줘'});
  s.release('review');
  const room = await s.ended(runId);
  assert.deepEqual(s.kinds(),['decide','write','review','steer','write','review']);
  assert.equal(room.run.outcome.state,'unverified');
  assert.equal(note(room,'환불 사유 칸도 넣어줘').steeringState,'delivered');
});

test('a second look answers a note and edits nothing until the user wants it fixed',async t => {
  const finding = {verdict:'FIX',status:'failed',findings:[{id:'R1',evidence:'할인이 두 번 적용됩니다.'}]};
  const s = await studio(t,{review:[{verdict:'BLOCKED',status:'not_run'},finding,{}],
    write:[{edit:'cart.js'},{edit:'cart.js'}],steer:[{message:'버튼 색을 바꿔야 합니다.'}]});
  const edits = () => readFileSync(join(s.workspace,'cart.js'),'utf8').split('edited').length - 1;
  const first = await s.ended((await s.post('message',{mode:'auto',text:'합계를 고쳐줘'})).runId);
  assert.equal(actions(first.run)[0],'retry_review');
  const looks = s.kinds().length;

  s.hold('review');
  const again = await s.post('run-action',{runId:first.run.id,action:'retry_review'});
  await s.started('review',s.kinds().filter(kind => kind === 'review').length + 1);
  await s.post('steer',{text:'버튼 색도 바꿔줘'});
  s.release('review');
  const looked = await s.ended(again.runId);
  assert.deepEqual(s.kinds().slice(looks),['review','steer']);
  assert.match(s.prompts('steer')[0],/확인만/u);
  assert.equal(edits(),1);
  assert.deepEqual([looked.run.outcome.state,actions(looked.run)[0]],['needs_fix','fix_findings']);
  assert.equal(looked.run.outcome.notes[0],'반영하지 않은 추가 지시 1건');
  assert.equal(note(looked,'버튼 색도 바꿔줘').steeringState,'missed');
  assert.ok(looked.messages.some(m => m.author === 'claude' && m.text === '버튼 색을 바꿔야 합니다.'));

  const fixed = await s.ended((await s.post('run-action',{runId:looked.run.id,action:'fix_findings'})).runId);
  assert.ok(s.prompts('write').at(-1).includes('버튼 색도 바꿔줘'));
  assert.equal(edits(),2);
  assert.equal(fixed.run.outcome.state,'done');
  assert.equal(note(fixed,'버튼 색도 바꿔줘').steeringState,'delivered');
});

test('a note is refused instead of being dropped when nobody could carry it out',async t => {
  const s = await studio(t);
  s.hold('review');
  const {runId} = await s.post('message',{mode:'auto',text:'합계를 고쳐줘'});
  for (const [round,text] of ['첫째','둘째'].entries()) {
    await s.started('review',round + 1);
    await s.post('steer',{text});
    s.release('review');
    await s.started('steer',round + 1);
    s.hold('review');
  }
  await s.started('review',3);
  const refused = await s.post('steer',{text:'셋째'},409);
  assert.equal(refused.code,'STEER_LIMIT');
  s.release('review');
  const room = await s.ended(runId);
  assert.deepEqual(room.messages.filter(m => m.steering).map(m => [m.text,m.steeringState]),
    [['첫째','delivered'],['둘째','delivered']]);
});

const actions = run => run.outcome.actions.map(action => action.id);
const step = (stepId,rest = {}) => ({agent:'claude',stepId,title:stepId,instruction:stepId+' 부분을 수정하세요.',
  phase:'implement',scope:'workspace',dependsOn:[],computerUse:false,...rest});

test('an edit that could not be tested is reviewed and offers the missing permission',async t => {
  const s = await studio(t,{
    write:[{edit:'cart.js',status:'blocked',reason:'permission',need:'testShell'}],
    review:[{verdict:'BLOCKED',status:'not_run',command:'npm test'}],
  });
  // A project that has no tests waits for none, and no permission helps it.
  const none = await s.ended((await s.post('message',{mode:'auto',text:'합계를 고쳐줘'})).runId);
  assert.deepEqual(s.kinds(),['decide','write','review']);
  assert.deepEqual([none.run.outcome.state,none.run.outcome.cause],['done',null]);
  assert.ok(!actions(none.run).includes('allow_tests_retry'));

  writeFileSync(join(s.workspace,'package.json'),TESTED);
  const {run,tasks} = await s.ended((await s.post('message',{mode:'auto',text:'할인도 고쳐줘'})).runId);
  assert.deepEqual([run.outcome.state,run.outcome.cause],['unverified','permission_tests']);
  assert.equal(actions(run)[0],'allow_tests_retry');
  assert.equal(tasks.at(-1).status,'done');
});

test('a step that waits for the user does not hold up independent work',async t => {
  const s = await studio(t,{
    decide:[{tasks:[step('key'),step('sum')],
      requirements:[{id:'R1',source:'S1',criterion:'둘 다 반영되었다.',stepIds:['key','sum'],browser:false}]}],
    write:[{message:'API 키가 필요합니다.',status:'blocked',reason:'external',need:'userAction'},
      {edit:'cart.js'}],
  });
  const {runId} = await s.post('message',{mode:'auto',text:'결제 키와 합계를 고쳐줘'});
  const held = await s.ended(runId);
  assert.deepEqual(s.kinds(),['decide','write','write']);
  assert.deepEqual(held.tasks.map(task => task.status),['blocked','done']);
  assert.deepEqual([held.run.outcome.state,held.run.outcome.cause],['blocked','user_action']);
  // Going on repeats only the step that waited, and then reviews both.
  const next = await s.post('run-action',{runId,action:'resume'});
  const {run} = await s.ended(next.runId);
  assert.deepEqual(s.kinds().slice(3),['write','review']);
  assert.match(s.prompts('write')[2],/key 부분을 수정하세요/u);
  assert.equal(run.outcome.state,'done');
});

test('half done work in shared files holds up the other steps',async t => {
  const s = await studio(t,{
    decide:[{tasks:[step('key'),step('sum')],
      requirements:[{id:'R1',source:'S1',criterion:'둘 다 반영되었다.',stepIds:['key','sum'],browser:false}]}],
    write:[{edit:'cart.js',message:'API 키가 필요합니다.',status:'blocked',reason:'external',need:'userAction'}],
  });
  const {runId} = await s.post('message',{mode:'auto',text:'결제 키와 합계를 고쳐줘'});
  await s.ended(runId);
  assert.deepEqual(s.kinds(),['decide','write']);
});

test('an answer without a result is asked once and then decided by the files',async t => {
  const silent = {status:null};
  const s = await studio(t,{write:[{edit:'cart.js',...silent},{edit:'cart.js',...silent},silent],
    result:[{},silent]});
  const first = await s.post('message',{mode:'auto',text:'합계를 고쳐줘'});
  const asked = await s.ended(first.runId);
  assert.deepEqual(s.kinds(),['decide','write','result','review']);
  assert.equal(asked.run.outcome.state,'done');
  // The question sees the answer and nothing of the project or the request.
  assert.match(s.prompts('result')[0],/"answer":"[^\n]*수정했습니다\./u);
  assert.doesNotMatch(s.prompts('result')[0],/합계를 고쳐줘|cart/u);
  const second = await s.post('message',{mode:'auto',text:'한 번 더 고쳐줘'});
  const decided = await s.ended(second.runId);
  assert.deepEqual(s.kinds().slice(4),['decide','write','result','review']);
  assert.equal(decided.run.outcome.state,'done');
  const third = await s.post('message',{mode:'auto',text:'또 고쳐줘'});
  const nothing = await s.ended(third.runId);
  assert.deepEqual(s.kinds().slice(8),['decide','write','result']);
  assert.deepEqual([nothing.run.outcome.state,nothing.run.outcome.code],['failed','TASK_UNVERIFIED']);
});

test('looking at a result takes it out of the count and decides nothing',async t => {
  const s = await studio(t,{review:[{verdict:'BLOCKED',status:'not_run',command:'npm test'}]});
  writeFileSync(join(s.workspace,'package.json'),TESTED);
  const row = async () => (await s.classic('rooms'))[0];
  s.hold('review');
  const {runId} = await s.post('message',{mode:'auto',text:'합계를 고쳐줘'});
  await s.started('review');
  await s.post('seen',{runId},409);
  s.release('review');
  const room = await s.ended(runId);
  const before = await row();
  assert.deepEqual([before.state,before.seen,Boolean(before.attention)],['unverified',false,true]);
  assert.equal((await s.post('seen',{runId:'other'},409)).code,'STALE_RUN');
  assert.equal((await s.post('seen',{},400)).code,'INVALID_INPUT');
  assert.deepEqual(await row(),before);
  await s.post('seen',{runId},200);
  assert.deepEqual(await row(),{...before,seen:true});
  assert.deepEqual(await s.classic(s.path),room);
  assert.equal(room.acknowledgedFailureRunId ?? null,null);
});

const answer = (message,rest = {}) => ({action:'answer',message,write:false,tasks:[],requirements:[],...rest});
const files = message => (message.attachments ?? []).map(({name,carried}) => [name,carried === true]);
const said = (room,text) => room.messages.find(m => m.author === 'user' && m.text === text);

test('a file stays with the request that was discussed and is offered to every other one',async t => {
  const s = await studio(t,{decide:[answer('고칠 수 있습니다.'),{}]});
  const rules = await s.attach('할인규칙.md','# 규칙 RULE-7\n할인은 세금보다 먼저 적용한다.');
  const send = async (text,rest = {}) => s.ended((await s.post('message',{mode:'auto',text,...rest})).runId);
  const last = kind => s.prompts(kind).at(-1);
  await send('이 규칙대로 할인을 고칠 수 있어?',{attachments:[rules]});
  assert.match(last('decide'),/RULE-7/u);

  // Going on with that request takes the file along to everybody.
  const done = await send('그래 진행해');
  for (const kind of ['decide','write','review']) assert.match(last(kind),/RULE-7/u,kind);
  assert.equal(done.run.outcome.state,'done');
  assert.deepEqual(files(said(done,'이 규칙대로 할인을 고칠 수 있어?')),[['할인규칙.md',false]]);
  assert.deepEqual(files(said(done,'그래 진행해')),[['할인규칙.md',true]]);

  // Something else only learns that the file exists.
  await send('버튼 색을 바꿔줘');
  assert.doesNotMatch(last('write'),/RULE-7/u);
  assert.match(last('decide'),/"earlierFiles":\[\{"id":"[a-f0-9-]{36}","name":"할인규칙.md"\}\]/u);
  assert.doesNotMatch(last('decide'),/RULE-7/u);

  // An answer waits for the content it asked for.
  const id = last('decide').match(/"earlierFiles":\[\{"id":"([^"]+)"/u)[1];
  s.reply('decide',answer('문서를 확인하겠습니다.',{files:[id]}),answer('할인을 먼저 적용합니다.'),{files:[id]});
  const before = s.calls().length;
  const asked = await send('규칙 문서에 순서가 뭐라고 되어 있어?');
  assert.deepEqual(s.kinds().slice(before),['decide','decide']);
  assert.match(last('decide'),/RULE-7/u);
  assert.deepEqual(asked.messages.filter(m => m.runId === asked.run.id).map(m => m.text),
    ['규칙 문서에 순서가 뭐라고 되어 있어?','할인을 먼저 적용합니다.']);
  await send('환불도 그 규칙에 맞춰줘');
  for (const kind of ['write','review']) assert.match(last(kind),/RULE-7/u,kind);

  // The name of the file is enough without a coordinator.
  await send('할인규칙.md대로 반올림도 고쳐줘',{mode:'work'});
  for (const kind of ['write','review']) assert.match(last(kind),/RULE-7/u,kind);
});

test('a click on an answer sends the question as data and never as a command',async t => {
  const s = await studio(t,{decide:[
    answer('정할 것이 있습니다.',{action:'ask',questions:['/deploy --push 를 @claude 에게 맡길까요?'],
      questionOptions:[['/ship 하세요','아니요']]}),
    answer('배포는 직접 요청해 주세요.'),answer('네.')]});
  mkdirSync(join(s.workspace,'.quorum/commands'),{recursive:true});
  writeFileSync(join(s.workspace,'.quorum/commands/deploy.md'),'TEMPLATE-9 배포하세요');
  const {runId} = await s.post('message',{mode:'auto',text:'합계를 고쳐줘'});
  const asked = await s.ended(runId);
  const {id,questions,questionOptions} = asked.messages.at(-1);
  assert.deepEqual([questions,questionOptions],
    [['deploy --push 를 @claude 에게 맡길까요?'],[['ship 하세요','아니요']]]);
  const pick = (option,messageId = id) => ({answer:{messageId,choices:[{question:0,option}]}});
  for (const wrong of [{...pick(0),text:'/ship'},{answer:{messageId:id}},{...pick(0),mode:'work'}])
    assert.equal((await s.post('message',wrong,400)).code,'INVALID_INPUT');
  for (const stale of [pick(2),pick(0,asked.messages[0].id)])
    assert.equal((await s.post('message',stale,409)).code,'STALE_MESSAGE');

  const next = await s.post('message',pick(0));
  const {run,messages} = await s.ended(next.runId);
  const text = '> deploy --push 를 @claude 에게 맡길까요?\n\nship 하세요';
  assert.equal(messages.find(m => m.runId === next.runId && m.author === 'user').text,text);
  assert.deepEqual([run.write,run.preset ?? null,run.outcome.state],[false,null,'answered']);
  assert.deepEqual(s.kinds(),['decide','decide']);
  assert.match(s.prompts('decide')[1],/화면에서 고른 답입니다/u);
  assert.doesNotMatch(s.prompts('decide')[1],/TEMPLATE-9/u);
  assert.equal((await s.post('message',pick(1),409)).code,'STALE_MESSAGE');

  // A later turn still knows who worded it.
  await s.ended((await s.post('message',{mode:'auto',text:'알겠어'})).runId);
  assert.match(s.prompts('decide')[2],/ship 하세요\n\(화면에서 고른 답입니다/u);
});

test('the answer to a question keeps the file of the request',async t => {
  const covers = (id,source) => ({id,source,criterion:'요청한 부분이 수정되었다.',stepIds:['edit'],browser:false});
  const s = await studio(t,{decide:[
    answer('어느 화면인가요?',{action:'ask',questions:['어느 화면을 고칠까요?'],questionOptions:[[]]}),
    {requirements:[covers('R1','S1'),covers('R2','S2')]}]});
  const rules = await s.attach('할인규칙.md','# 규칙 RULE-7');
  const first = await s.post('message',{mode:'auto',text:'이 문서대로 고쳐줘',attachments:[rules]});
  assert.equal((await s.ended(first.runId)).run.awaitingReply,true);
  const second = await s.post('message',{mode:'auto',text:'장바구니 화면'});
  await s.ended(second.runId);
  for (const kind of ['decide','write','review']) assert.match(s.prompts(kind).at(-1),/RULE-7/u,kind);
});

test('a commit is left to the user and no agent can claim it',async t => {
  const s = await studio(t,{
    decide:[{commit:true},answer('cart.js의 변경을 커밋할 수 있습니다.',{commit:true}),{}],
    write:[{edit:'cart.js',message:'합계를 고쳤습니다. 커밋은 하지 않았습니다.'},
      {edit:'cart.js',message:'환불을 고치고 커밋했습니다.'}],
  },{git:true});
  const send = async text => s.ended((await s.post('message',{mode:'auto',text})).runId);
  const first = await send('합계를 고치고 커밋까지 해줘');
  assert.match(s.prompts('decide')[0],/"uncommitted":\{"count":0,"files":\[\]\}/u);
  assert.match(s.prompts('write')[0],/커밋 권한이 없습니다/u);
  assert.match(s.prompts('review')[0],/커밋은 이번 검토 대상이 아닙니다/u);
  const {status,outcome} = first.run;
  assert.deepEqual([status,outcome.state,outcome.cause,outcome.commits],['done','blocked','user_action',[]]);
  assert.deepEqual(actions(first.run),['commit','accept','view_changes','undo']);

  // A request for nothing but the commit starts no work.
  const before = s.calls().length;
  const asked = await send('지금 바뀐 것 커밋해줘');
  assert.deepEqual(s.kinds().slice(before),['decide']);
  assert.match(s.prompts('decide')[1],/"uncommitted":\{"count":1,"files":\["cart.js"\]\}/u);
  assert.equal(asked.run.outcome.state,'answered');
  assert.deepEqual(asked.run.outcome.actions,[{id:'commit',primary:true}]);
  assert.match(asked.messages.at(-1).text,/아직 커밋하지 않았습니다/u);
  assert.equal(asked.openRun.id,first.run.id);

  // The commit of the user completes both.
  const {sha} = await s.post('git-commit',{message:'합계 수정'},200);
  const room = await s.classic(s.path);
  assert.equal(room.openRun ?? null,null);
  const settled = room.history.find(run => run.id === first.run.id).outcome;
  assert.deepEqual([settled.state,settled.commits],['done',[{sha,subject:'합계 수정'}]]);
  assert.deepEqual(actions(room.run),[]);

  // Nobody asked for the one that this agent reports.
  const claimed = await send('환불도 고쳐줘');
  assert.equal(claimed.run.outcome.state,'done');
  assert.match(claimed.run.outcome.notes[0],/새 커밋이 없습니다/u);
  assert.deepEqual(actions(claimed.run),['view_changes','commit','undo']);
});

// Both installed agents of a vote. The third one is enabled but missing.
async function voter() {
  const fs = require('node:fs');
  const {basename} = require('node:path');
  const args = process.argv.slice(2);
  const agent = basename(process.argv[1]);
  const emit = row => console.log(JSON.stringify(row));
  if (args.join(' ') === 'auth status --json') return emit({loggedIn:true});
  if (args.join(' ') === 'login status') return console.log('Logged in using ChatGPT');
  const reply = prompt => {
    const form = prompt.includes('"answer":');
    const kind = form ? 'form' : prompt.includes('교차 검토한 뒤') ? 'vote' :
      prompt.includes('독립적으로 의견') ? 'opinion' : 'conclusion';
    fs.appendFileSync(__dirname+'/turns',agent+':'+kind+'\n');
    if (kind === 'vote' && agent === 'codex') return '저는 찬성합니다. 7일이 좋겠습니다.';
    if (!form && kind !== 'vote') return kind === 'conclusion' ? '7일로 정합니다.' : '7일이 낫습니다.';
    return JSON.stringify({vote:'approve',summary:agent+'의 근거',confidence:'high',conditions:[],critiques:[]});
  };
  if (agent === 'claude') {
    const text = reply(fs.readFileSync(0,'utf8'));
    const structured_output = args.includes('--json-schema') ? JSON.parse(text) : {message:text};
    return emit({type:'result',result:text,structured_output});
  }
  for await (const line of require('node:readline').createInterface({input:process.stdin})) {
    const {id,method,params} = JSON.parse(line);
    if (id == null) continue;
    if (method === 'thread/start') emit({id,result:{thread:{id:'thread'},model:'fixture'}});
    else emit({id,result:{}});
    if (method !== 'turn/start') continue;
    emit({method:'item/agentMessage/delta',params:{threadId:'thread',delta:reply(params.input[0].text)}});
    emit({method:'turn/completed',params:{threadId:'thread',turn:{status:'completed'}}});
  }
}

test('a vote of two gets its result, asks once for the form and names who is missing',async t => {
  const {home,projects,start} = fixture(t);
  for (const name of ['claude','codex'])
    writeFileSync(join(home,name),'#!'+process.execPath+'\n('+voter.toString()+')();\n',{mode:0o700});
  const {classic} = await start();
  const created = await classic('rooms',{status:201,
    body:{name:'투표',workspace:projects[0].root,coordinator:'claude',enabledAgents:['claude','codex','anti']}});
  const path = 'rooms/'+created.id;
  await classic(path+'/message',{body:{mode:'consensus',text:'환불 기한을 7일로 할까?'},status:202});
  let room;
  do { await delay(50); room = await classic(path); } while (room.run.status === 'running');
  assert.equal(room.run.status,'done',room.run.error);
  assert.equal(room.run.outcome.state,'answered');
  const {quorum} = room.messages.at(-1);
  assert.deepEqual(quorum.votes.map(v => [v.agent,v.vote]),[['claude','approve'],['codex','approve']]);
  assert.deepEqual([quorum.statusLabel,quorum.missing],['정족수 합의 · 2명 기준',['anti']]);
  assert.deepEqual(room.run.outcome.notes,['안티의 투표를 받지 못해 2명 기준으로 정했습니다.']);
  const turns = readFileSync(join(home,'turns'),'utf8').trim().split('\n');
  assert.deepEqual(turns.filter(turn => turn.startsWith('codex')),['codex:opinion','codex:vote','codex:form']);
});

test('a slip in the form of a plan never ends a run before any work',async t => {
  const s = await studio(t);
  const task = {agent:'claude',stepId:'edit',title:'수정',instruction:'합계를 고치세요.',phase:'implement',
    scope:'workspace',dependsOn:[],computerUse:false};
  const send = async (text,...decisions) => {
    const before = s.calls().length;
    s.reply('decide',...decisions);
    const room = await s.ended((await s.post('message',{mode:'auto',text})).runId);
    assert.equal(room.run.status,'done',room.run.error);
    const calls = s.calls().slice(before);
    return {room,kinds:calls.map(call => call.kind),
      prompt:kind => calls.filter(call => call.kind === kind).at(-1).prompt};
  };
  const slip = {tasks:[{...task,title:'합계 '.repeat(60)}],
    requirements:[{id:'edit',source:'S1',criterion:'합계가 맞다.',stepIds:['edit'],browser:false}]};
  const titled = await send('합계를 고쳐줘',slip,{});
  assert.deepEqual(titled.kinds,['decide','decide','write','review']);
  assert.match(titled.prompt('decide'),/tasks\[0\]\.title: 100자 이내로[^]*requirements\[0\]: id/u);

  const short = await send('합계를 고쳐줘. 결제 문구도 바꿔줘.',{});
  assert.deepEqual(short.kinds,['decide','decide','write','review']);
  assert.match(short.prompt('decide'),/원문 구간 S2\(결제 문구도 바꿔줘\.\)을 확인할 기준이 없습니다/u);
  assert.match(short.prompt('write'),/요청의 다음 내용을 이 단계에서 반영하세요[^]*결제 문구도 바꿔줘/u);
  assert.match(short.prompt('review'),/요청 내용: 결제 문구도 바꿔줘/u);

  // Nobody guesses an edit. The user is asked, and only once.
  const lost = {tasks:[{...task,dependsOn:['없음']}]};
  const asked = await send('합계를 고쳐줘. 푸시는 하지 마.',lost,lost);
  assert.deepEqual(asked.kinds,['decide','decide']);
  assert.match(asked.prompt('decide'),/tasks\[0\]\.dependsOn: /u);
  assert.equal(asked.room.run.awaitingReply,true);
  assert.equal(asked.room.run.outcome.state,'answered');
  assert.deepEqual(asked.room.messages.at(-1).questions,['파일을 수정할까요, 확인만 할까요?']);
  const plain = await send('수정해 주세요',lost,lost);
  assert.deepEqual(plain.kinds,['decide','decide','answer']);
  assert.equal(plain.room.run.write,false);
  assert.match(plain.room.run.outcome.notes.join(),/파일을 바꾸지 않고 답변만 했습니다/u);

  // A plan only proposes, so nobody has to write it again.
  const planned = await send('합계를 고칠 계획을 세워줘',{...slip,action:'plan',write:false});
  assert.deepEqual(planned.kinds,['decide']);
  assert.equal(planned.room.plan.status,'pending');
  assert.ok(planned.room.plan.tasks[0].title.length <= 100);
});

test('words around a decision never start an edit',async t => {
  const s = await studio(t);
  const quoted = {prose:'이전 답변을 옮깁니다.\n```json\n@\n```\n아직 실행하지 마세요.'};
  s.reply('decide',quoted,{});
  const {runId} = await s.post('message',{mode:'auto',text:'합계를 고쳐줘'});
  const room = await s.ended(runId);
  assert.deepEqual(s.kinds(),['decide','decide','write','review']);
  assert.match(s.prompts('decide')[1],/응답 전체를 JSON 객체 하나로만 쓰세요/u);
  assert.equal(room.run.outcome.state,'done');
  const calls = s.calls().length;
  s.reply('decide',quoted,quoted);
  const second = await s.ended((await s.post('message',{mode:'auto',text:'환불도 고쳐줘'})).runId);
  assert.deepEqual(s.kinds().slice(calls),['decide','decide','answer']);
  assert.equal(second.tasks.length,room.tasks.length);
});

test('a retry uses the project check that is configured now',async t => {
  const s = await studio(t,{},{npm:'echo "$@" >> ../npm-calls; [ "$1" != test ] || ! /usr/bin/grep -q edited cart.js'});
  const check = verifyCommand => s.classic(s.path+'/settings',{body:{name:'장바구니',verifyCommand}});
  const calls = () => readFileSync(join(s.workspace,'../npm-calls'),'utf8').trim().split('\n');
  writeFileSync(join(s.workspace,'package.json'),TESTED);
  await check('npm test');
  const failed = await s.ended((await s.post('message',{mode:'auto',text:'합계를 고쳐줘'})).runId);
  assert.equal(failed.run.outcome.cause,'check_failed');
  assert.equal(actions(failed.run)[0],'fix_findings');
  await check('npm run check');
  const rounds = calls().length;
  const {runId} = await s.post('run-action',{runId:failed.run.id,action:'retry_review'});
  const fixed = await s.ended(runId);
  assert.equal(fixed.run.outcome.state,'done',fixed.run.error);
  assert.match(fixed.run.outcome.notes.join(),/npm run check/u);
  assert.deepEqual(calls().slice(rounds),['run check']);
});

// Whoever repairs a failed check has to know what failed, and may have no
// right to run it. Nobody else gets it, and it is gone when it was repaired.
test('a repair sees how the output of the failed project check ends',async t => {
  const npm = `[ "$1" = test ] && [ ! -e fixed ] || exit 0
/usr/bin/grep -q edited cart.js || exit 0
i=0; while [ $i -lt 400 ]; do echo "ok $i - 장바구니 $i"; i=$((i+1)); done
printf '\\033[31mnot ok 401 - 할인 합계\\033[0m\\n'
echo 'expected 18000, got 17100'
echo 'token=q8Zk2LmN4pRt' >&2
exit 1`;
  for (const text of ['합계를 고쳐줘','@클로드 합계를 고쳐줘']) {
    const s = await studio(t,{},{npm});
    writeFileSync(join(s.workspace,'package.json'),TESTED);
    await s.classic(s.path+'/settings',{body:{name:'장바구니',verifyCommand:'npm test'}});
    const seen = (prompt,say) => {
      assert.match(prompt,/not ok 401 - 할인 합계/u,say);
      assert.match(prompt,/expected 18000, got 17100/u,say);
      assert.match(prompt,/자동 검증 실패 항목만/u,say);
      assert.doesNotMatch(prompt,/q8Zk2LmN4pRt|ok 1 - |\\u001b/u,say);
    };
    const failed = await s.ended((await s.post('message',{mode:'auto',text})).runId);
    assert.equal(failed.run.outcome.cause,'check_failed',text);
    const rounds = s.prompts('write');
    assert.doesNotMatch(rounds[0],/할인 합계/u);
    assert.ok(rounds.length > 1);
    rounds.slice(1).forEach(prompt => seen(prompt,text));
    // The same for the round that the user asks for.
    const {runId} = await s.post('run-action',{runId:failed.run.id,action:'fix_findings'});
    const again = await s.ended(runId);
    assert.equal(s.prompts('write').length,rounds.length+1);
    seen(s.prompts('write').at(-1),text);
    const printed = /할인 합계|17100/u;
    const {backups} = await s.classic('storage/backup',{body:{}});
    const places = ['rooms',s.path,'storage/export','storage/backups/'+backups[0].name];
    const answers = [failed,again,await s.native('state'),await s.native('rooms')];
    for (const place of places) answers.push(await s.classic(place));
    for (const answer of answers) assert.doesNotMatch(JSON.stringify(answer),printed);
    assert.equal(s.saved().split('할인 합계').length,2);
    writeFileSync(join(s.workspace,'fixed'),'');
    const last = await s.post('run-action',{runId,action:'fix_findings'});
    assert.equal((await s.ended(last.runId)).run.outcome.state,'done');
    assert.doesNotMatch(s.saved(),printed);
  }
});

test('a result in its own copy reaches the project without proof only when the user accepts it',async t => {
  const s = await studio(t,{review:[{verdict:'FIX',status:'not_run'}],write:[{edit:'cart.js'},{edit:'pay.js'}],
    decide:[{tasks:[step('cart'),step('pay')],
      requirements:[{id:'R1',source:'S1',criterion:'합계가 맞다.',stepIds:['cart','pay'],browser:false}]}]},{git:true});
  const cart = () => readFileSync(join(s.workspace,'cart.js'),'utf8');
  await s.classic(s.path+'/settings',{body:{name:'장바구니',parallelWorktrees:true}});
  const {runId} = await s.post('message',{mode:'auto',text:'합계를 고쳐줘'});
  const waiting = await s.ended(runId);
  assert.equal(waiting.run.outcome.state,'unverified',waiting.run.error);
  assert.deepEqual(actions(waiting.run).slice(-2),['keep_copy','discard_copy']);
  assert.equal(waiting.run.outcome.files.count,2);
  assert.equal(cart(),'export const total = 0;\n');
  const before = s.calls().length;
  const next = await s.post('run-action',{runId,action:'accept'});
  const merged = await s.ended(next.runId);
  assert.equal(merged.run.outcome.state,'accepted',merged.run.error);
  assert.ok(merged.run.outcome.notes.includes('확인하지 못한 항목을 남기고 완료로 처리했습니다.'));
  assert.equal(cart(),'export const total = 0;\nedited\n');
  assert.equal(s.calls().length,before);
});

// The click counts for the files that the card was about. Afterwards the card
// is there again, for the files as they are now.
async function refused(s,runId) {
  const {code} = await s.post('run-action',{runId,action:'accept'},409);
  assert.equal(code,'WORKTREE_REVIEW_CHANGED');
  const {run} = await s.classic(s.path);
  assert.deepEqual([run.id,run.outcome.state,run.outcome.cause],[runId,'unverified','source_changed']);
  assert.ok(actions(run).includes('accept'),JSON.stringify(run.outcome));
  return run;
}

for (const git of [true,false]) test(`work in a project ${git ? 'with' : 'without'} Git is accepted only as its card showed it`,async t => {
  const s = await studio(t,{review:[{verdict:'BLOCKED',status:'not_run'}]},{git});
  const cart = join(s.workspace,'cart.js');
  const {runId} = await s.post('message',{mode:'auto',text:'합계를 고쳐줘'});
  assert.ok(actions((await s.ended(runId)).run).includes('accept'));
  writeFileSync(cart,'export const total = 0;\nsomebody else\n');
  await refused(s,runId);
  await s.post('run-action',{runId,action:'accept'});
  const {run} = await s.classic(s.path);
  assert.deepEqual([run.id,run.outcome.state],[runId,'accepted']);
  assert.equal(readFileSync(cart,'utf8'),'export const total = 0;\nsomebody else\n');
});

test('a private copy is accepted and merged only as its card showed it',async t => {
  const s = await studio(t,{review:[{verdict:'FIX',status:'not_run'}],write:[{edit:'cart.js'},{edit:'pay.js'}],
    decide:[{tasks:[step('cart'),step('pay')],
      requirements:[{id:'R1',source:'S1',criterion:'합계가 맞다.',stepIds:['cart','pay'],browser:false}]}]},{git:true});
  const late = join(s.workspace,'late.js');
  await s.classic(s.path+'/settings',{body:{name:'장바구니',parallelWorktrees:true}});
  const {runId} = await s.post('message',{mode:'auto',text:'합계를 고쳐줘'});
  const {run} = await s.ended(runId);
  const copy = join(run.worktree,'late.js');
  writeFileSync(copy,'before the click\n');
  assert.equal((await refused(s,runId)).outcome.files.count,3);

  // Another session is at work in the project itself, so the merge has to wait.
  const {id} = await s.classic('rooms',{body:{name:'배송',workspace:s.workspace,enabledAgents:['claude']},status:201});
  s.reply('write',{});
  s.hold('write');
  await s.classic('rooms/'+id+'/message',{body:{mode:'work',text:'@클로 배송비를 확인하고 필요하면 고쳐줘'},status:202});
  await s.started('write',3);
  const next = await s.post('run-action',{runId,action:'accept'});
  await s.until('the merge to wait',async () => (await s.classic(s.path)).run.stage === 'mergeWait');
  writeFileSync(copy,'after the click\n');
  s.release('write');
  const held = await s.ended(next.runId);
  assert.deepEqual([held.run.outcome.state,held.run.outcome.cause],['unverified','source_changed'],held.run.error);
  assert.ok(!existsSync(late));

  const last = await s.post('run-action',{runId:next.runId,action:'accept'});
  const merged = await s.ended(last.runId);
  assert.equal(merged.run.outcome.state,'accepted',merged.run.error);
  assert.equal(readFileSync(late,'utf8'),'after the click\n');
});

const cartTest = 'node --test tests/cart.test.mjs';

// A project with a test that passes, and a writer that asks to run it.
async function tested(t,review) {
  const s = await studio(t,{review,
    write:[{edit:'notes.txt',permission:{capability:'testShell',why:'합계 테스트를 실행해야 합니다.',command:cartTest}},{}]});
  symlinkSync(process.execPath,join(s.workspace,'..','node'));
  mkdirSync(join(s.workspace,'tests'));
  writeFileSync(join(s.workspace,'tests','cart.test.mjs'),
    "import test from 'node:test';\ntest('total',() => {});\n");
  writeFileSync(join(s.workspace,'package.json'),JSON.stringify({scripts:{test:'node --test'}}));
  return s;
}

test('a test allowed for this run alone reaches its review and nothing else',async t => {
  const other = 'node --test tests/other.test.mjs';
  const s = await tested(t,[{run:[cartTest,other]}]);
  const {runId} = await s.post('message',{mode:'auto',text:'합계를 고쳐줘'});
  const card = await s.card();
  assert.deepEqual(card.checks,[cartTest,'npm test']);
  await s.classic(s.path+'/mcp-permission',{body:{id:card.id,allow:true}});
  const room = await s.ended(runId);
  assert.deepEqual(s.kinds(),['decide','write','write','review']);
  const [,ran,refused] = s.used();
  assert.deepEqual(ran.offered,card.checks);
  assert.ok(ran.answer.verification.complete,JSON.stringify(ran));
  assert.ok(refused.command === other && refused.refused,JSON.stringify(refused));
  assert.equal(room.run.outcome.state,'done',JSON.stringify(room.run.outcome));
  assert.equal(room.allowTestShell,false);
});

// The field for the folder is empty for the project itself. Agents also write
// a dot or the path.
test('a check that a review left out in the project folder is asked for once more',async t => {
  for (const [left,folder] of [['.','.'],['./','./'],['the path',''],['another folder','/']]) {
    const s = await tested(t,[]);
    const {id,workspace} = await s.classic(s.path);
    await s.classic(s.path+'/settings',{body:{name:'장바구니',workspace,allowTestShell:true,nativeConfirmAccess:id}});
    s.reply('write',{edit:'notes.txt'});
    const report = {verdict:'BLOCKED',status:'not_run',command:cartTest,folder:folder || workspace};
    s.reply('review',report,{run:[cartTest]});
    const {runId} = await s.post('message',{mode:'auto',text:'합계를 고쳐줘'});
    const {run} = await s.ended(runId);
    assert.deepEqual(s.kinds(),['decide','write','review','review'],left);
    assert.equal(run.outcome.state,'done',left+' '+JSON.stringify(run.outcome));
  }
});

test('a test permission can be switched off while the run goes on',async t => {
  const s = await tested(t,[{run:[cartTest]}]);
  s.hold('review');
  const {runId} = await s.post('message',{mode:'auto',text:'합계를 고쳐줘'});
  const card = await s.card();
  await s.classic(s.path+'/mcp-permission',{body:{id:card.id,allow:true,remember:true}});
  await s.started('review');
  const {id,name,notes,coordinator,fullAccess,allowTestShell} = await s.classic(s.path);
  assert.equal(allowTestShell,true);
  // The page sends the settings around the switch as they are.
  const settings = {name,notes,coordinator,fullAccess,ghAccount:''};
  const lowered = await s.classic(s.path+'/settings',{body:{...settings,allowTestShell:false}});
  assert.deepEqual([lowered.allowTestShell,lowered.run.status],[false,'running']);
  await s.classic(s.path+'/settings',{status:409,
    body:{...settings,allowTestShell:true,nativeConfirmAccess:id,workspace:s.workspace}});
  s.release('review');
  const room = await s.ended(runId);
  const refused = s.used().filter(call => call.name === 'quorum_run_command');
  assert.ok(refused.length && refused.every(call => call.refused),JSON.stringify(refused));
  assert.deepEqual([room.run.outcome.state,room.run.outcome.cause],['unverified','permission_tests']);
  assert.equal(actions(room.run)[0],'allow_tests_retry');
});
