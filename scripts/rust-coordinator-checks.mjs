// Drive the same login probes and CLI transports as a desktop request.
// Only executed as a copy in the temporary HOME with a local scenario file.
import assert from 'node:assert/strict';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import test from 'node:test';
import { nativeServer, workspace } from './rust-native-fixture.mjs';

async function simulatedProvider() {
  const { readFileSync, writeFileSync, appendFileSync, existsSync } = require('node:fs');
  const { basename, dirname, join } = require('node:path');
  const { setTimeout: delay } = require('node:timers/promises');
  const [file, ...args] = process.argv.slice(1);
  const home = process.env.HOME;
  if (dirname(file) !== home) process.exit(2);
  const spec = JSON.parse(readFileSync(join(home, 'scenario.json'), 'utf8'));
  const provider = basename(file) === 'agy' ? 'anti' : basename(file);
  const probe = {codex:'login status', claude:'auth status --json', anti:'models'};
  const emit = row => console.log(JSON.stringify(row));
  if (args.join(' ') === probe[provider]) {
    const loggedIn = spec.online?.includes(provider);
    if (spec.unknown?.includes(provider)) return console.log('not available');
    if (provider === 'claude') return emit({loggedIn});
    if (!loggedIn) return console.error('Not logged in');
    return console.log(provider === 'anti' ? 'test-model\tTest Model' : 'Logged in using fixture');
  }

  if (!existsSync('.fixture')) process.exit(2);
  async function answer(prompt, write) {
    const fields = prompt.split('\n').filter(line => line.startsWith('{')).flatMap(line => {
      try { return [JSON.parse(line)]; } catch { return []; }
    });
    const step = fields.find(s => s.stepId)?.stepId;
    const id = step || (fields.some(s => s.reviewer && s.tasks) ? 'plan' : 'unknown');
    const log = join(home,'events.jsonl');
    appendFileSync(log, JSON.stringify({provider, id, write})+'\n');
    if (spec.hold?.includes(id)) {
      writeFileSync(join(home,id+'.ready'),'');
      while (!existsSync(join(home,'continue'))) await delay(20);
    }
    if (id === spec.fail) process.exit(3);
    if (id === 'plan') {
      if (spec.answer && fields.some(s => s.answer)) return JSON.stringify({answer:spec.answer});
      return JSON.stringify(spec.plan);
    }
    if (id === 'review') {
      const logText = readFileSync(log,'utf8');
      const repaired = logText.includes('"id":"repair1"');
      const repaired2 = logText.includes('"id":"repair2"');
      if (spec.ambiguous) return '검토 근거 없음\nVERIFY_VERDICT BLOCKED\nVERIFY_VERDICT PASS';
      const checks = fields.find(row=>row.requiredCheckIds)?.requiredCheckIds || [];
      const report=(verdict,status,message)=>JSON.stringify({message,verdict,checks:checks.map(id=>({id,status,evidence:message}))});
      if (spec.unverified) return report('BLOCKED','not_run','입력 파일을 읽을 권한이 없습니다.');
      if (spec.block === 'multi' || spec.block === 'integration') {
        if (!repaired) return report('FIX','failed','첫 번째 결함: 검증 함수가 누락되었습니다.');
        if (!repaired2) return report('FIX','failed','두 번째 결함: 경계 조건 처리가 누락되었습니다.');
        if (spec.block === 'integration' && !logText.includes('"id":"repair3"')) {
          const {findingScope} = fields.find(row=>row.requiredCheckIds);
          const result = {message:'통합 결함 2건',verdict:'FIX',
            checks:[{id:'repair2',status:'passed',evidence:'check.mjs:12 테스트 9건 통과'}]};
          if (spec.correct) result.findings = ['store.mjs:42 중복 저장','make.mjs:171 경계 누락']
            .map(evidence=>({scope:findingScope,evidence}));
          return JSON.stringify(result);
        }
        return report('PASS','passed','파일과 수정된 검증 결과를 모두 확인했습니다.');
      }
      if (spec.block === 'always' || (spec.block === 'once' && !repaired)) {
        return report('FIX','failed','필수 검증 함수가 누락되었습니다.');
      }
      return report('PASS','passed','파일과 검증 결과를 확인했습니다.');
    }
    if (id === 'repair3' && spec.block === 'integration') {
      const feedback = fields.find(row=>row.findings?.length === 2);
      if (feedback?.checks[0]?.status !== 'passed' || !feedback.checks[0].evidence.includes('check.mjs:12')
        || !feedback.findings[0].evidence.includes('store.mjs:42')
        || !feedback.findings[1].evidence.includes('make.mjs:171')) process.exit(3);
    }
    return id+' completed';
  }
  if (provider === 'claude') {
    const result = await answer(readFileSync(0,'utf8'),args.includes('acceptEdits'));
    return emit({type:'result',result});
  }
  const acp = provider === 'anti';
  let write = false;
  const calls = require('node:readline').createInterface({input:process.stdin});
  for await (const line of calls) {
    const {id,method,params} = JSON.parse(line);
    if (method === 'initialize') emit({id,result:{}});
    if (method === 'thread/start') {
      write = params.sandbox === 'workspace-write';
      emit({id,result:{thread:{id:'session'}}});
    }
    if (method === 'session/new') emit({id,result:{sessionId:'session'}});
    if (!['turn/start','session/prompt'].includes(method)) continue;
    const text = await answer((params.input || params.prompt)[0].text,write);
    if (acp) {
      emit({method:'session/update',params:{sessionId:'session',update:{sessionUpdate:'agent_message_chunk',content:{text}}}});
      emit({id,result:{stopReason:'end_turn'}});
    } else {
      emit({id,result:{}});
      emit({method:'item/agentMessage/delta',params:{threadId:'session',delta:text}});
      emit({method:'turn/completed',params:{threadId:'session',turn:{status:'completed'}}});
    }
  }
}

const task = (stepId,agent,dependsOn=[],write=false) => ({
  stepId, agent, dependsOn, write, title:stepId, instruction:'Confirm '+stepId+' and report evidence.',
});
const proposal = (...tasks) => ({summary:'작업 범위와 검증 근거를 확인합니다.',tasks,reviewer:tasks[0].agent});
const ids = events => events.map(event=>event.id);
const states = room => room.run.steps.map(step=>step.status);

async function setup(t, spec) {
  const dir = workspace(t);
  for (const file of ['claude','codex','agy']) {
    writeFileSync(join(dir,file),'#!'+process.execPath+'\n('+simulatedProvider.toString()+')();\n');
  }
  const configure = data => writeFileSync(join(dir,'scenario.json'),JSON.stringify(data));
  configure(spec);
  const app = await nativeServer(t,dir,['--allow-edits']);
  const {id} = await app.api('rooms',{name:'자동 조율'});
  const path = 'rooms/'+id+'/';
  const run = options => app.api(path+'message',{auto:true,text:'다음 요청을 처리하세요.',...options});
  const events = () => readFileSync(join(dir,'events.jsonl'),'utf8').trim().split('\n').map(s=>JSON.parse(s));
  return {...app,dir,configure,path,run,events};
}

test('login discovery recovers without sending to signed-out or unverified providers', async t => {
  const app = await setup(t,{online:[]});
  const {runId} = await app.run({text:'안녕하세요'});
  const failed = await app.until(r=>r.run.status==='failed');
  assert.equal(failed.run.error,'LOGIN_REQUIRED');
  assert.ok(!existsSync(join(app.dir,'events.jsonl')));
  app.configure({online:['anti'],unknown:['claude'],answer:'안녕하세요!'});
  await app.api(app.path+'retry',{runId});
  const done = await app.until(r=>r.run.status==='done');
  assert.deepEqual(done.run.pool,['anti']);
  assert.deepEqual(app.events(),[{provider:'anti',id:'plan',write:false}]);
  assert.deepEqual(done.run.steps.map(s=>s.stepId),['answer']);
  assert.equal(done.messages.at(-1).text,'안녕하세요!');
});

test('the lead can answer a long quote directly or delegate a short request without keywords', async t => {
  const app = await setup(t,{answer:'review'});
  const agents = ['codex','claude'];
  const quote = '계획 분석 조사 비교 검토 검증 원인 점검\n'.repeat(30);
  const first = await app.run({text:quote+'마지막 줄의 검토를 영어 한 단어로 옮겨 줘.',agents});
  const direct = await app.until(r=>r.run.id===first.runId && r.run.status==='done');
  assert.equal(direct.messages.at(-1).text,'review');
  assert.deepEqual(direct.run.steps.map(s=>s.role),['work']);
  assert.deepEqual(app.events(),[{provider:'codex',id:'plan',write:false}]);

  app.configure({plan:proposal(task('inspect','codex'),task('trace','claude',['inspect']))});
  const second = await app.run({text:'어디서 꼬였지?',agents});
  const planned = await app.until(r=>r.run.id===second.runId && r.run.status==='done');
  assert.equal(planned.run.fallback,false);
  assert.deepEqual(ids(app.events()),['plan','plan','inspect','trace','review']);
  assert.ok(app.events().every(call=>!call.write));
});

test('two independent read processes overlap before the writer, same-provider task and cross-review stay gated', async t => {
  const plan = proposal(
    task('edit','codex',['first','second','third'],true),
    task('first','codex'), task('second','claude'), task('third','codex'),
  );
  const app = await setup(t,{online:['codex','claude'],plan,hold:['first','second']});
  await app.run({write:true});
  // The barrier requires both provider processes to receive their prompts.
  // Checking step status alone would not prove parallel execution.
  const held = await app.until(()=>['first','second'].every(id=>existsSync(join(app.dir,id+'.ready'))));
  assert.deepEqual(held.run.pool,['codex','claude']);
  assert.deepEqual(states(held),['done','running','running','waiting','waiting','waiting']);
  assert.equal(held.messages.at(-1).text,plan.summary);
  assert.deepEqual(ids(app.events()).sort(),['first','plan','second']);
  writeFileSync(join(app.dir,'continue'),'');
  const done = await app.until(r=>r.run.status==='done');
  assert.equal(done.run.fallback,false);
  const calls = app.events();
  assert.deepEqual(ids(calls).slice(3),['third','edit','review']);
  assert.deepEqual(ids(calls.filter(c=>c.write)),['edit']);
  assert.equal(calls.at(-1).provider,'claude');
  assert.equal(done.messages.length,7);
});

test('a single provider resumes a failed dependency after restart without rewriting the plan', async t => {
  const plan = proposal(task('survey','claude'),task('fix','claude',['survey'],true),task('verify','claude',['fix']));
  const app = await setup(t,{plan,fail:'fix'});
  const {runId} = await app.run({agents:['claude'],write:true});
  const failed = await app.until(r=>r.run.status==='failed');
  assert.deepEqual(states(failed),['done','done','failed','waiting','waiting']);
  await app.close();
  app.configure({plan:{invalid:true}});
  const resumed = await nativeServer(t,app.dir,['--allow-edits']);
  await resumed.api(app.path+'retry',{runId,write:false},400);
  await resumed.api(app.path+'retry',{runId,write:true});
  const done = await resumed.until(r=>r.run.status==='done');
  assert.deepEqual(done.run.steps[3].dependsOn,['fix']);
  assert.deepEqual(ids(app.events()),['plan','survey','fix','fix','verify','review']);
  assert.deepEqual(ids(app.events().filter(c=>c.write)),['fix','fix']);
});

test('BLOCKED does not authorize a repair or a second write', async t => {
  const app = await setup(t,{plan:proposal(task('edit','codex',[],true)),unverified:true});
  await app.run({agents:['codex'],write:true});
  const held = await app.until(r=>r.run.status==='failed');
  assert.equal(held.run.error,'REVIEW_BLOCKED');
  assert.deepEqual(ids(app.events()), ['plan','edit','review']);
  assert.deepEqual(ids(app.events().filter(c=>c.write)), ['edit']);
});

test('FIX permits one repair on the original writer and requires a second review', async t => {
  const plan = proposal(task('edit','claude',[],true));
  const app = await setup(t,{plan,block:'once'});
  await app.run({agents:['codex','claude'],write:true});
  const done = await app.until(r=>r.run.status==='done');
  assert.equal(done.run.repaired,true);
  const calls=app.events();
  assert.deepEqual(ids(calls),['plan','edit','review','repair1','review']);
  assert.deepEqual(calls.map(c=>c.provider),['codex','claude','codex','claude','codex']);
  assert.deepEqual(ids(calls.filter(c=>c.write)),['edit','repair1']);
  assert.deepEqual(done.run.steps.at(-1).dependsOn,['repair1']);
});

test('distinct FIX findings permit bounded follow-up repairs up to PASS', async t => {
  const plan = proposal(task('edit','claude',[],true));
  const app = await setup(t,{plan,block:'multi'});
  await app.run({agents:['codex','claude'],write:true});
  const done = await app.until(r=>r.run.status==='done');
  assert.equal(done.run.repairCount,2);
  const calls=app.events();
  assert.deepEqual(ids(calls),['plan','edit','review','repair1','review','repair2','review']);
  assert.deepEqual(done.run.steps.at(-1).dependsOn,['repair2']);
});

test('one correction holds an inconsistent FIX, then a retry preserves repair2 and sends both findings to repair3', async t => {
  const spec = {plan:proposal(task('edit','claude',[],true)),block:'integration'};
  const app = await setup(t,spec);
  const {runId} = await app.run({agents:['codex','claude'],write:true});
  const held = await app.until(r=>r.run.status==='failed');
  assert.equal(held.run.error,'REVIEW_BLOCKED');
  assert.equal(held.run.repairCount,2);
  const before = ['plan','edit','review','repair1','review','repair2','review','review'];
  assert.deepEqual(ids(app.events()),before);
  app.configure({...spec,correct:true});
  await app.api(app.path+'retry',{runId,write:true});
  const done = await app.until(r=>r.run.status==='done');
  assert.equal(done.run.repairCount,3);
  assert.deepEqual(ids(app.events()),[...before,'review','repair3','review']);
  assert.deepEqual(ids(app.events().filter(c=>c.write)),['edit','repair1','repair2','repair3']);
  assert.deepEqual(done.run.steps.at(-1).dependsOn,['repair3']);
});

test('a second block holds the final review and retry cannot authorize another repair', async t => {
  const app = await setup(t,{plan:proposal(task('edit','codex',[],true)),block:'always'});
  const {runId} = await app.run({agents:['codex'],write:true});
  const held = await app.until(r=>r.run.status==='failed');
  assert.equal(held.run.error,'REVIEW_BLOCKED');
  assert.deepEqual(states(held),['done','done','done','failed']);
  await app.api(app.path+'retry',{runId,write:true});
  const retried = await app.until(r=>r.run.status==='failed');
  assert.equal(retried.run.error,'REVIEW_BLOCKED');
  assert.deepEqual(ids(app.events()),['plan','edit','review','repair1','review','review']);
});

test('a conflicting verdict cannot report completion or authorize repair', async t => {
  const app = await setup(t,{plan:proposal(task('edit','claude',[],true)),ambiguous:true});
  await app.run({agents:['claude'],write:true});
  const held = await app.until(r=>r.run.status==='failed');
  assert.equal(held.run.error,'REVIEW_BLOCKED');
  // The reviewer is asked once what it means.
  assert.deepEqual(ids(app.events()),['plan','edit','review','review']);
});

test('a short investigation plans automatically and a forged write falls back without leaking the rejected plan', async t => {
  const plan=proposal(task('forged','codex',[],true));
  plan.summary='rejected-private-text';
  const app = await setup(t,{plan});
  await app.run({text:'실패 원인을 조사해 줘',agents:['codex','claude']});
  const done = await app.until(r=>r.run.status==='done');
  assert.equal(done.run.fallback,true);
  assert.doesNotMatch(JSON.stringify(done),/rejected-private-text|forged/);
  const calls=app.events();
  assert.deepEqual(ids(calls),['plan','execute','review']);
  assert.ok(calls.every(c=>!c.write));
});
