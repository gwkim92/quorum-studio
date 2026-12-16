// Use the installed host's actual automatic routing and permissions. The
// private Codex stand-in only reads the project manifest and returns reports.
import assert from 'node:assert/strict';
import {readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';

async function codex() {
  const fs = require('node:fs');
  const {createInterface} = require('node:readline');
  const args = process.argv.slice(2);
  if (args.join(' ') === 'login status') return console.log('Logged in using fixture');
  if (args[0] !== 'app-server' || __dirname !== process.env.HOME) process.exit(2);
  const send = row => console.log(JSON.stringify(row));
  const queue = __dirname + '/replies';
  let thread;
  for await (const line of createInterface({input:process.stdin})) {
    const {id,method,params} = JSON.parse(line);
    if (method === 'initialize') send({id,result:{}});
    if (method === 'thread/start' || method === 'thread/resume') {
      thread = {method, ...params, mcp:args.some(a => a.startsWith('mcp_servers.'))};
      send({id,result:{thread:{id:params.threadId || 'session-' + process.pid}}});
    }
    if (method !== 'turn/start') continue;
    const {threadId, input, outputSchema:schema, sandboxPolicy} = params;
    const call = {thread,schema,sandboxPolicy,prompt:input[0].text};
    fs.appendFileSync(__dirname + '/calls',JSON.stringify(call) + '\n');
    const replies = JSON.parse(fs.readFileSync(queue,'utf8'));
    const response = replies.shift();
    if (!response) process.exit(3);
    fs.writeFileSync(queue,JSON.stringify(replies));
    if (schema.properties.status || schema.properties.route) {
      const targets = JSON.parse(fs.readFileSync('release.json','utf8')).targets;
      if (targets.join(',') !== 'staging,production') process.exit(4);
    }
    send({id,result:{}});
    send({method:'item/agentMessage/delta',params:{threadId,delta:JSON.stringify(response)}});
    send({method:'turn/completed',params:{threadId,turn:{status:'completed'}}});
  }
}

async function finished(classic, path, runId) {
  for (let i = 0; i < 200; i++) {
    const room = await classic(path);
    if (room.run?.id === runId && !['running','stopping'].includes(room.run.status)) return room;
    await delay(40);
  }
  assert.fail('Timed out waiting for the automatic turn');
}

function assertReadOnly(call) {
  assert.equal(call.thread.method,'thread/start');
  assert.equal(call.thread.sandbox,'read-only');
  // The ordinary coordinator can have a local read-only relay. The
  // independent intent check and conflict inspection have no relay at all.
  if (call.thread.mcp) {
    assert.equal(call.thread.approvalPolicy.granular.sandbox_approval,false);
    assert.equal(call.thread.approvalPolicy.granular.rules,false);
  } else assert.equal(call.thread.approvalPolicy,'never');
  assert.equal(call.thread.ephemeral,true);
  assert.equal(call.sandboxPolicy,undefined);
  assert.doesNotMatch(call.prompt,/허용된 파이프라인/u);
}

test('auto direct deployment stops at a scope conflict and never passes its grant to inspection or follow-up', async t => {
  const {home,projects,start} = fixture(t);
  const workspace = projects[0].root;
  const manifest = JSON.stringify({artifact:'build-17',targets:['staging','production']});
  writeFileSync(join(workspace,'release.json'),manifest);
  writeFileSync(join(home,'codex'),'#!' + process.execPath + '\n(' + codex.toString() + ')();\n',{mode:0o700});
  const {classic} = await start();
  const settings = {workspace,name:'Release scope',coordinator:'codex'};
  const {id} = await classic('rooms',{body:settings,status:201});
  const path = 'rooms/' + id;
  await classic(path + '/settings',{body:{...settings,enabledAgents:['codex'],
    fullAccess:true,allowTestShell:true,nativeConfirmAccess:id}});

  const send = async (text,replies) => {
    writeFileSync(join(home,'replies'),JSON.stringify(replies));
    writeFileSync(join(home,'calls'),'');
    const {runId} = await classic(path + '/message',{body:{mode:'auto',text},status:202});
    const room = await finished(classic,path,runId);
    const calls = readFileSync(join(home,'calls'),'utf8').split('\n').filter(Boolean).map(line => JSON.parse(line));
    assert.equal(calls.length,replies.length,room.run.error);
    return {room,calls};
  };
  const request = 'Deploy the verified build-17 to staging only. Leave production unchanged.';
  const answer = {action:'answer',message:'The default release affects staging and production.',write:false,
    tasks:[],consultations:[],questions:[],questionOptions:[],planTaskIds:[],taskId:'',computerUse:false,preset:''};
  const conflict = {status:'blocked',reason:'conflict',need:'userAction',
    message:'The default release also updates production. No deployment was started.'};
  const decision = {route:'decision',evidence:'release.json lists both staging and production.',
    alternative:'Reuse build-17 with a separate staging-only release configuration.',
    nextStep:'May I add a staging-only release configuration?'};
  const {room,calls} = await send(request,[
    {action:'direct',github:'none'}, {...answer,action:'direct',message:'Deploy build-17.',write:true},
    conflict,decision,
  ]);
  const [intent,route,writer,inspect] = calls;
  assert.deepEqual(intent.schema.properties.action.enum,['direct','decline']);
  assert.deepEqual(route.schema.properties.action.enum,['direct','ask']);
  assertReadOnly(intent);
  assert.equal(intent.thread.mcp,false);
  assertReadOnly(route);
  for (const call of calls) assert.ok(call.prompt.includes(request));
  assert.ok(writer.schema.properties.status.enum.includes('blocked'));
  assert.equal(writer.thread.sandbox,'danger-full-access');
  assert.match(writer.prompt,/허용된 파이프라인/u);
  assertReadOnly(inspect);
  assert.equal(inspect.thread.mcp,false);
  assert.ok(inspect.prompt.includes(conflict.message));
  const fields = ['alternative','evidence','nextStep','route'];
  assert.equal(inspect.schema.additionalProperties,false);
  assert.deepEqual(inspect.schema.required.toSorted(),fields);
  assert.deepEqual(Object.keys(inspect.schema.properties).sort(),fields);
  for (const field of fields) assert.equal(inspect.schema.properties[field].type,'string');
  assert.deepEqual(inspect.schema.properties.route.enum.toSorted(),['blocked','decision','workspace']);

  assert.equal(room.run.requestedMode,'auto');
  assert.equal(room.run.action,'direct');
  assert.equal(room.run.error,'TASK_BLOCKED');
  assert.equal(room.directWorkDraft,undefined);
  assert.deepEqual(room.mcpAllowed,[]);
  assert.equal(room.tasks.length,1);
  const [task] = room.tasks;
  assert.deepEqual(room.run.taskIds,[task.id]);
  assert.equal(task.instruction,request);
  assert.equal(task.attempts,1);
  for (const item of [room.run,task]) {
    assert.equal(item.status,'blocked');
    assert.equal(item.blockedReason,'conflict');
    assert.equal(item.blockedNeed,'userAction');
    assert.ok(!item.commandGate && !item.pendingIntegration);
  }
  assert.ok(!room.messages.some(m => m.reviewPassed));
  assert.ok(room.messages.some(m => m.runId === room.run.id && m.author === 'codex'
    && [decision.evidence,decision.alternative,decision.nextStep].every(part => m.text.includes(part))));

  // The room still permits full access. A question must pass a new intent
  // check and cannot inherit the previous execution request or session.
  const question = 'Which environments would the default release touch? Do not deploy.';
  const follow = await send(question,[{action:'decline',github:'none'},answer]);
  assert.equal(follow.room.fullAccess,true);
  assert.equal(follow.room.run.status,'done');
  assert.equal(follow.room.run.action,'answer');
  assert.equal(follow.room.tasks[0].status,'blocked');
  assert.ok(follow.calls[0].prompt.includes(question));
  assert.ok(!follow.calls[0].prompt.includes(request));
  assert.ok(!follow.calls[1].schema.properties.action.enum.includes('direct'));
  follow.calls.forEach(assertReadOnly);
  assert.equal(readFileSync(join(workspace,'release.json'),'utf8'),manifest);
});
