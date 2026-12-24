// Only the provider is simulated. The installed host, HTTP retries and Git
// checkout/merge run in the fixture's private HOME.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {readFileSync, symlinkSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';

function provider() {
  const {appendFileSync, readFileSync} = require('node:fs');
  const args = process.argv.slice(2);
  const emit = data => console.log(JSON.stringify(data));
  if (args.join(' ') === 'auth status --json') return emit({loggedIn:true});
  const flag = name => args[args.indexOf(name) + 1];
  const fields = readFileSync(0,'utf8').split('\n').flatMap(line => {
    try { return line.startsWith('{') ? [JSON.parse(line)] : []; } catch { return []; }
  });
  const {stepId} = fields.find(row => row.stepId);
  const file = process.env.HOME + '/calls';
  const call = {stepId, tools:flag('--tools'), permission:flag('--permission-mode'), cwd:process.cwd()};
  const result = structured_output => {
    appendFileSync(file, JSON.stringify(call) + '\n');
    emit({type:'result',structured_output});
  };
  if (call.tools.includes('Edit')) {
    call.feedback = fields.find(row => row.verdict === 'FIX');
    appendFileSync('ledger.txt', stepId === 'execute' ? 'paid\n' : 'receipt\n');
    return result({message:'결제 기록 수정 완료',status:'done',reason:'none',need:''});
  }

  const {requiredCheckIds, findingScope} = fields.find(row => row.requiredCheckIds);
  const schema = JSON.parse(flag('--json-schema')).properties;
  call.ids = requiredCheckIds;
  call.schemaIds = schema.checks.items.properties.id.enum;
  call.previousReport = fields.find(row => row.report)?.report;
  const reviews = readFileSync(file,'utf8').trim().split('\n')
    .map(line => JSON.parse(line)).filter(row => row.ids).length;
  if (reviews < 3) {
    if (readFileSync('ledger.txt','utf8') !== 'initial\npaid\n') process.exit(3);
    const checks = [{id:'execute',status:'not_run',evidence:'대조용 영수증 자료 대기 중'}];
    const findings = reviews === 0 ? [] : [{scope:findingScope,evidence:'ledger.txt:2 결제 완료 시 영수증 행 누락'}];
    const verdict = reviews === 2 ? 'FIX' : 'BLOCKED';
    call.report = {message:'영수증 검토 결과',verdict,checks,findings};
    return result(call.report);
  }
  // First omit the outstanding check even though the repair itself passed, also
  // when the host asks about it.
  if (readFileSync('ledger.txt','utf8') !== 'initial\npaid\nreceipt\n') process.exit(3);
  const checks = [{id:'repair1',status:'passed',evidence:'ledger.txt:3 receipt'}];
  if (reviews >= 5) checks.push({id:'execute',status:'passed',evidence:'ledger.txt:2 paid'});
  return result({message:'결제 기록 확인 완료',verdict:'PASS',checks,findings:[]});
}

test('isolated mixed review repairs a confirmed defect once and keeps the skipped check through retry', async t => {
  const {home, projects, start} = fixture(t);
  const workspace = projects[0].root;
  const name = '결제 기록 검토';
  symlinkSync(execFileSync('which',['git'],{encoding:'utf8'}).trim(),join(home,'git'));
  const git = (...args) => execFileSync(join(home,'git'),['-c','core.hooksPath=/dev/null',...args],{
    cwd:workspace,encoding:'utf8',env:{HOME:home,GIT_CONFIG_NOSYSTEM:'1',PATH:process.env.PATH},
  }).trim();
  const ledger = root => readFileSync(join(root,'ledger.txt'),'utf8');
  writeFileSync(join(workspace,'ledger.txt'),'initial\n');
  git('init','-q');
  git('add','ledger.txt');
  git('-c','user.name=Test','-c','user.email=test@example.invalid','commit','-qm','fixture');
  const base = git('rev-parse','HEAD');
  writeFileSync(join(home,'claude'),'#!'+process.execPath+'\n('+provider.toString()+')();\n',{mode:0o700});
  const calls = () => readFileSync(join(home,'calls'),'utf8').trim().split('\n').map(line => JSON.parse(line));
  const {classic} = await start();
  const {id} = await classic('rooms',{body:{name,workspace},status:201});
  const path = 'rooms/'+id;
  await classic(path+'/settings',{body:{name,workspace,enabledAgents:['claude']}});
  async function run(action, body) {
    const {runId} = await classic(path+'/'+action,{body,status:202});
    for (let i=0; i<300; i++) {
      const room = await classic(path);
      if (room.run?.id === runId && !['running','stopping'].includes(room.run.status)) return room;
      await delay(50);
    }
    assert.fail('Timed out waiting for the isolated review');
  }
  function retry(room) {
    assert.equal(room.run.outcome.code,'REVIEW_BLOCKED');
    assert.equal(git('rev-parse','HEAD'),base);
    assert.equal(ledger(workspace),'initial\n');
    const failure = room.messages.findLast(m => m.runId === room.run.id && m.failure?.retryable);
    assert.ok(failure);
    return failure.taskId ? run('retry-task',{taskId:failure.taskId}) : run('retry-message',{messageId:failure.id});
  }

  const first = await run('message',{mode:'work',isolate:true,text:'@클로 ledger.txt에 결제 완료와 영수증을 기록해줘'});
  const initial = calls();
  assert.deepEqual(initial.map(c => c.stepId),['execute','review']);
  const checkout = initial[0].cwd;
  assert.notEqual(checkout,workspace);
  assert.equal(ledger(checkout),'initial\npaid\n');

  const held = await retry(first);
  const steps = ['execute','review','review','review','repair1','review','review'];
  const log = calls();
  assert.deepEqual(log.map(c => c.stepId),steps);
  const [,,mixed,correction,repair] = log;
  assert.deepEqual(correction.previousReport,mixed.report);
  assert.deepEqual(repair.feedback,correction.report);
  assert.equal(ledger(checkout),'initial\npaid\nreceipt\n');
  const done = await retry(held);
  assert.equal(done.run.status,'done',done.run.error);
  const all = calls();
  assert.deepEqual(all.map(c => c.stepId),[...steps,'review']);
  assert.ok(all.every(call => call.cwd === checkout));
  const reviews = all.filter(call => call.stepId === 'review');
  for (const [index,call] of reviews.entries()) {
    assert.equal(call.tools,'Read,Glob,Grep');
    assert.equal(call.permission,'dontAsk');
    const ids = index < 3 ? ['execute'] : ['execute','repair1'];
    assert.deepEqual(call.ids.toSorted(),ids);
    assert.deepEqual(call.schemaIds.toSorted(),ids);
  }
  assert.notEqual(git('rev-parse','HEAD'),base);
  assert.equal(git('status','--porcelain'),'');
  assert.equal(ledger(workspace),'initial\npaid\nreceipt\n');
});
