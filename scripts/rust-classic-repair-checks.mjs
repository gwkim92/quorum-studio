// The installed host, MCP relay and node:test suite run in a private HOME.
// Only the CLI is scripted. No second user message or retry starts the repair.
import assert from 'node:assert/strict';
import {existsSync, mkdirSync, readFileSync, symlinkSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';

const command = 'node --test tests/ledger.test.mjs';

async function provider({command, denied, injectFinding}) {
  const fs = require('node:fs');
  const args = process.argv.slice(2);
  const emit = obj => console.log(JSON.stringify(obj));
  if (args.join(' ') === 'auth status --json') return emit({loggedIn:true});
  const flag = key => args[args.indexOf(key) + 1];
  const schema = JSON.parse(flag('--json-schema')).properties;
  const fields = fs.readFileSync(0,'utf8').split('\n').flatMap(line => {
    try { return [JSON.parse(line)]; } catch { return []; }
  });
  const done = structured_output => emit({type:'result',structured_output});
  const log = event => fs.appendFileSync(__dirname+'/calls',JSON.stringify(event)+'\n');
  if (schema.action?.enum.includes('decline')) return done({action:'decline',github:'none'});
  if (schema.action) {
    log({step:'plan'});
    return done({action:'work',write:true,computerUse:false,message:'Add one entry and verify the total.',
      questions:[],questionOptions:[],consultations:[],planTaskIds:[],taskId:'',preset:'',
      participants:[],temporaryRoles:[],
      tasks:[{agent:'claude',stepId:'edit',title:'Ledger',instruction:'Append one entry and compute the total.',
        phase:'implement',scope:'workspace',dependsOn:[],computerUse:false}],
      requirements:[{id:'R1',source:'S1',criterion:'Exactly one entry was appended.',stepIds:['edit'],browser:false}]});
  }
  if (flag('--tools').includes('Edit')) {
    const {stepId} = fields.find(row => row?.stepId);
    log({step:stepId,feedback:fields.find(row => row?.verdict === 'FIX')});
    if (stepId === 'edit') fs.appendFileSync('ledger.mjs','entries.push(1);\nexport const total = 0;\n');
    else if (stepId === 'repair1') {
      const source = fs.readFileSync('ledger.mjs','utf8');
      fs.writeFileSync('ledger.mjs',source.replace('total = 0','total = entries.length'));
    }
    return done({message:'Updated the ledger.',status:'done',reason:'none',need:''});
  }

  const correction = fields.find(row => row?.issue === 'insufficient_evidence');
  const {requiredCheckIds,findingScope} = fields.find(row => row?.requiredCheckIds);
  const repaired = requiredCheckIds.includes('repair1');
  const event = {step:correction ? 'correction' : 'review',correction,requiredCheckIds,
    schemaIds:schema.checks.items.properties.id.enum,tools:flag('--tools'),permission:flag('--permission-mode')};
  const check = (id,basis,evidence) => ({id,basis,evidence,status:'passed',verificationId:'',recheckCommand:'',recheckCwd:''});
  const total = check('edit','command',command+' passed');
  const checks = [total,check('R1','inspection','ledger.mjs:2 appends one entry')];
  const report = verdict => {
    log(event);
    const findings = correction && injectFinding
      ? [{scope:findingScope,evidence:'ledger.mjs:3 total differs from the entry count'}] : [];
    done({message:'Reviewed the ledger.',verdict,checks,findings});
  };
  // Claim success before any command has been run or pinned by the host.
  if (!correction && !repaired) return report('PASS');

  const config = JSON.parse(flag('--mcp-config')).mcpServers.quorum_local;
  const child = require('node:child_process').spawn(config.command,config.args,{stdio:['pipe','pipe','ignore']});
  const replies = require('node:readline').createInterface({input:child.stdout})[Symbol.asyncIterator]();
  let id = 0;
  async function rpc(method,params = {}) {
    child.stdin.write(JSON.stringify({jsonrpc:'2.0',id:++id,method,params})+'\n');
    return JSON.parse((await replies.next()).value).result;
  }
  try {
    await rpc('initialize',{protocolVersion:'2025-06-18'});
    const {tools} = await rpc('tools/list');
    event.allowed = tools.find(t => t.name === 'quorum_run_command').inputSchema.properties.checkId.enum;
    const checkId = denied ? 'R1' : 'edit';
    const result = await rpc('tools/call',{name:'quorum_run_command',arguments:{command,checkId}});
    if (result.isError) event.error = result.content[0].text;
    else {
      const {exitCode,verification} = JSON.parse(result.content[0].text);
      Object.assign(event,{exitCode,verification});
    }
    if (correction) {
      // Even the denied invocation claims a concrete failure. Only an
      // observed failure of the authorized check can justify another write.
      Object.assign(total,{status:'failed',evidence:'ledger.mjs:3 returns 0 for one entry'});
      return report('FIX');
    }
    total.verificationId = event.verification?.id ?? '';
    checks.push(check('repair1','inspection','ledger.mjs:3 uses entries.length'));
    return report('PASS');
  } finally {
    child.stdin.end();
  }
}

async function exercise(t,{denied=false,injectFinding=false,noTests=false}={}) {
  const blocked = denied || noTests;
  const {home,projects,start} = fixture(t);
  const workspace = projects[0].root;
  const ledger = join(workspace,'ledger.mjs');
  const attempts = join(home,'attempts');
  const calls = join(home,'calls');
  symlinkSync(process.execPath,join(home,'node'));
  const install = options => writeFileSync(join(home,'claude'),'#!'+process.execPath+'\n('+provider.toString()+')('+
    JSON.stringify({command,...options})+');\n',{mode:0o700});
  install({denied,injectFinding});
  writeFileSync(ledger,'export const entries = [];\n');
  mkdirSync(join(workspace,'tests'));
  writeFileSync(join(workspace,'tests','ledger.test.mjs'),noTests ? 'process.exitCode = 0;\n' : `
import assert from 'node:assert/strict';
import {appendFileSync} from 'node:fs';
import test from 'node:test';
import {entries,total} from '../ledger.mjs';
appendFileSync(new URL('../../attempts',import.meta.url),String(total));
test('single entry',()=>assert.deepEqual(entries,[1]));
test('correct total',()=>assert.equal(total,1));
`);
  const {classic,close} = await start();
  const settings = {name:'Ledger',workspace,enabledAgents:['claude']};
  const {id} = await classic('rooms',{body:settings,status:201});
  const path = 'rooms/'+id;
  await classic(path+'/settings',{body:{...settings,allowTestShell:true,nativeConfirmAccess:id}});
  const text = 'Add one entry to ledger.mjs and verify the total with '+command;
  const {runId} = await classic(path+'/message',{body:{mode:'auto',text},status:202});
  async function finished(api,expected) {
    for (let i=0; i<400; i++) {
      const room = await api(path);
      if (room.run?.id === expected && !['running','stopping'].includes(room.run.status)) return room;
      await delay(50);
    }
    assert.fail('Timed out waiting for review completion');
  }
  const room = await finished(classic,runId);
  const history = () => existsSync(calls) ? readFileSync(calls,'utf8').trim().split('\n').map(line => JSON.parse(line)) : [];
  const events = history();
  const detail = JSON.stringify({error:room.run?.error,stop:room.run?.reviewStop,events});
  const steps = ['plan','edit','review','correction'];
  assert.equal(room.run?.id,runId,detail);
  // A finding needs a fix. Without one the finished edit only lacks proof.
  assert.equal(room.run.status,injectFinding ? 'blocked' : 'done',detail);
  assert.equal(room.run.outcome.state,injectFinding ? 'needs_fix' : blocked ? 'unverified' : 'done',detail);
  assert.deepEqual(events.map(e => e.step),blocked ? steps : [...steps,'repair1','review'],detail);
  assert.equal(room.messages.some(m => m.runId === runId && m.reviewPassed),!blocked);
  for (const review of events.filter(e => e.requiredCheckIds)) {
    assert.deepEqual([review.tools,review.permission],['Read,Glob,Grep','dontAsk']);
    assert.deepEqual(review.schemaIds,review.requiredCheckIds);
  }
  const [,,initial,retry,repair,final] = events;
  assert.deepEqual(initial.requiredCheckIds,['edit','R1']);
  assert.deepEqual(retry.requiredCheckIds,initial.requiredCheckIds);
  assert.deepEqual(retry.correction.checkIds,['edit']);
  assert.deepEqual(retry.correction.pending,[]);
  assert.deepEqual(retry.allowed,['edit']);
  assert.equal(retry.correction.report.verdict,'PASS');
  assert.equal(readFileSync(ledger,'utf8'),'export const entries = [];\nentries.push(1);\nexport const total = '+
    (blocked ? '0' : 'entries.length')+';\n');
  if (blocked) {
    assert.equal(room.run.outcome.code,'REVIEW_BLOCKED');
    assert.equal(room.run.reviewStop,injectFinding ? 'pending' : 'evidence',detail);
    assert.ok(room.messages.some(m => m.error && m.failure?.cause === room.run.outcome.cause),detail);
    if (denied) assert.ok(retry.error);
    else assert.equal(retry.exitCode,0,detail);
    assert.equal(existsSync(attempts),false);
    if (denied && !injectFinding) {
      // The corrected provider uses the right ID on explicit retry. A restart
      // alone must not consume another turn or forget why the review stopped.
      await close();
      install({denied:false});
      const {classic:api} = await start();
      const restored = await api(path);
      assert.equal(restored.run.reviewStop,room.run.reviewStop);
      assert.deepEqual(history(),events);
      const notice = restored.messages.findLast(m => m.runId === runId && m.failure?.retryable);
      assert.ok(notice);
      const next = notice.taskId
        ? await api(path+'/retry-task',{body:{taskId:notice.taskId},status:202})
        : await api(path+'/retry-message',{body:{messageId:notice.id},status:202});
      const resumed = await finished(api,next.runId);
      assert.notEqual(next.runId,runId);
      assert.equal(resumed.run.status,'done',JSON.stringify({error:resumed.run.error,steps:history().map(e=>e.step)}));
      assert.equal(resumed.run.reviewStop,undefined);
      assert.deepEqual(history().map(e=>e.step),[...steps,'review','correction','repair1','review']);
      assert.equal(readFileSync(attempts,'utf8'),'01');
    }
    return;
  }
  assert.equal(readFileSync(attempts,'utf8'),'01');
  assert.deepEqual([retry.exitCode,retry.verification.failed,retry.verification.complete],[1,1,false]);
  assert.equal(repair.feedback.verdict,'FIX');
  assert.deepEqual(repair.feedback.checks.map(c => [c.id,c.status]),[['edit','failed'],['R1','passed']]);
  assert.deepEqual(repair.feedback.pendingVerification.map(s => [s.check,s.command]),[['edit',command]]);
  assert.deepEqual(final.requiredCheckIds.toSorted(),['R1','edit','repair1']);
  assert.deepEqual([final.exitCode,final.verification.passed,final.verification.complete],[0,2,true]);
  assert.notEqual(final.verification.id,retry.verification.id);
  assert.deepEqual(room.run.reviewProgress.requirements,{done:1,total:1});
  assert.equal(room.run.reviewProgress.executed,2);
}

test('a missing receipt exposes a real failure and repairs only the defect before rechecking',t => exercise(t));
test('a denied command blocks repairs until an explicit retry establishes new evidence after restart',t => exercise(t,{denied:true}));
test('a new finding cannot bypass a denied evidence correction',t => exercise(t,{denied:true,injectFinding:true}));
test('a false failure claim after a successful exit cannot authorize a repair',t => exercise(t,{noTests:true}));
