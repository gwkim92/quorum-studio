// What a user can add, continue or repair around a run, against the installed
// host in a private HOME. Only the CLI is scripted.
import assert from 'node:assert/strict';
import {existsSync, mkdirSync, readFileSync, rmSync, writeFileSync} from 'node:fs';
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
  const kind = schema.action ? 'decide' : schema.verdict ? 'review' : schema.status ? 'write' :
    schema.write ? 'steer' : 'answer';
  const file = name => __dirname+'/'+name;
  fs.appendFileSync(file('calls'),JSON.stringify({kind,prompt})+'\n');
  const nth = fs.readFileSync(file('calls'),'utf8').trim().split('\n')
    .filter(line => JSON.parse(line).kind === kind).length;
  while (fs.existsSync(file('hold-'+kind))) await new Promise(next => setTimeout(next,20));
  const replies = JSON.parse(fs.readFileSync(file('replies.json'),'utf8'))[kind] ?? [];
  const {edit,...reply} = replies[Math.min(nth,replies.length)-1] ?? {};
  if (edit) fs.appendFileSync(edit,'edited\n');
  if (kind === 'decide') return done({action:'work',write:true,computerUse:false,message:'고치겠습니다.',questions:[],
    questionOptions:[],consultations:[],planTaskIds:[],taskId:'',preset:'',participants:[],temporaryRoles:[],
    tasks:[{agent:'claude',stepId:'edit',title:'수정',instruction:'요청한 부분을 수정하세요.',phase:'implement',
      scope:'workspace',dependsOn:[],computerUse:false}],
    requirements:[{id:'R1',source:'S1',criterion:'요청한 부분이 수정되었다.',stepIds:['edit'],browser:false}],...reply});
  if (kind === 'write') return done({message:'수정했습니다.',status:'done',reason:'none',need:'',...reply});
  if (kind === 'steer') return done({write:true,message:'추가로 반영하겠습니다.',...reply});
  if (kind === 'answer') return emit({type:'result',result:'답변입니다.',structured_output:{message:'답변입니다.'}});
  const {requiredCheckIds} = JSON.parse(prompt.split('\n').find(line => line.includes('"requiredCheckIds"')));
  const basis = reply.command ? {basis:'command',recheckCommand:reply.command,recheckCwd:'.'} :
    {basis:'inspection',recheckCommand:'',recheckCwd:''};
  done({message:'검토했습니다.',verdict:reply.verdict ?? 'PASS',findings:reply.findings ?? [],
    checks:requiredCheckIds.map(id => ({id,status:reply.status ?? 'passed',evidence:'cart.js:1을 확인했습니다.',
      verificationId:'',...basis}))});
}

async function studio(t,replies = {}) {
  const {home,projects,start} = fixture(t);
  const workspace = projects[0].root;
  const file = name => join(home,name);
  writeFileSync(file('claude'),'#!'+process.execPath+'\n('+provider.toString()+')();\n',{mode:0o700});
  writeFileSync(file('replies.json'),JSON.stringify({write:[{edit:'cart.js'}],...replies}));
  writeFileSync(join(workspace,'cart.js'),'export const total = 0;\n');
  const {classic} = await start();
  const {id} = await classic('rooms',{body:{name:'장바구니',workspace,enabledAgents:['claude']},status:201});
  const path = 'rooms/'+id;
  const calls = () => existsSync(file('calls'))
    ? readFileSync(file('calls'),'utf8').trim().split('\n').map(line => JSON.parse(line)) : [];
  const until = async (what,check) => {
    for (let i=0; i<400; i++) {
      const found = await check();
      if (found) return found;
      await delay(30);
    }
    assert.fail('Timed out waiting for '+what+' '+JSON.stringify(calls().map(call => call.kind)));
  };
  return {
    classic, path, workspace, calls,
    kinds: () => calls().map(call => call.kind),
    prompts: kind => calls().filter(call => call.kind === kind).map(call => call.prompt),
    post: (action,body,status = 202) => classic(path+'/'+action,{body,status}),
    hold: kind => writeFileSync(file('hold-'+kind),''),
    release: kind => rmSync(file('hold-'+kind)),
    started: (kind,count = 1) => until(kind,() => calls().filter(call => call.kind === kind).length >= count),
    ended: runId => until('the end of the run',async () => {
      const room = await classic(path);
      return room.run?.id === runId && !['running','stopping'].includes(room.run.status) && room;
    }),
  };
}

const note = (room,text) => room.messages.find(m => m.steering && m.text === text);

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
