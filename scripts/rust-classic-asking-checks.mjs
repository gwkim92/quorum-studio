// With full access Claude and Codex bring each command to the host before it
// runs. Only the programs are scripted here. One that cannot ask ends its run at
// once and with one reason, instead of a row of refused commands.
import assert from 'node:assert/strict';
import {existsSync, mkdirSync, readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';

// `plan.json` names the way in which the program fails, and its commands.
async function provider() {
  const fs = require('node:fs');
  const {spawn, spawnSync} = require('node:child_process');
  const {createInterface} = require('node:readline');
  const args = process.argv.slice(2);
  const send = row => console.log(JSON.stringify(row));
  if (args.join(' ') === 'auth status --json') return send({loggedIn:true});
  if (args.join(' ') === 'login status') return console.log('Logged in using fixture');
  const {fails, commands} = JSON.parse(fs.readFileSync(__dirname + '/plan.json','utf8'));
  const note = row => fs.appendFileSync(__dirname + '/calls',JSON.stringify(row) + '\n');
  const carryOut = text => spawnSync('/bin/sh',['-c',text],{env:{PATH:'/usr/bin:/bin'}});
  // A step that only reads checks the work and runs nothing.
  const reported = fields => fields.verdict ? {message:'확인했습니다.',verdict:'PASS',findings:[],
    checks:fields.checks.items.properties.id.enum.map(id => ({id,status:'passed',evidence:'package.json'}))}
    : {message:'요청한 내용을 마쳤습니다.',status:'done',reason:'none',need:''};

  if (args[0] === 'app-server') {
    let answered;
    for await (const line of createInterface({input:process.stdin})) {
      const {id, method, params, result} = JSON.parse(line);
      if (id === 'ask') { answered(result.decision); continue; }
      if (method === 'initialize') send({id,result:{}});
      if (method === 'thread/start') {
        if (params.sandbox === 'danger-full-access') note({policy:params.approvalPolicy});
        send({id,result:{thread:{id:'t1'},approvalPolicy:fails === 'policy' ? 'on-request' : params.approvalPolicy}});
      }
      if (method !== 'turn/start') continue;
      send({id,result:{}});
      (async () => {
        const fields = params.outputSchema?.properties ?? {};
        for (const [i, text] of fields.verdict ? [] : commands.entries()) {
          const item = {type:'commandExecution',id:'i' + i,command:"/bin/zsh -lc '" + text + "'",cwd:process.cwd()};
          send({method:'item/started',params:{threadId:'t1',item:{...item,status:'inProgress'}}});
          let decision = 'accept';
          if (fails !== 'silent') {
            send({id:'ask',method:'item/commandExecution/requestApproval',params:{threadId:'t1',turnId:'u',itemId:item.id,command:item.command,cwd:item.cwd}});
            decision = await new Promise(done => { answered = done; });
          }
          note({command:text,decision});
          if (decision === 'accept') carryOut(text);
          send({method:'item/completed',params:{threadId:'t1',item:{...item,status:decision === 'accept' ? 'completed' : 'declined'}}});
          await new Promise(done => setTimeout(done,100));
        }
        send({method:'item/completed',params:{threadId:'t1',item:{type:'agentMessage',text:JSON.stringify(reported(fields))}}});
        send({method:'turn/completed',params:{threadId:'t1',turn:{status:'completed'}}});
      })();
    }
    return;
  }

  const flag = name => args.includes(name) && args[args.lastIndexOf(name) + 1];
  const fields = JSON.parse(flag('--json-schema') || '{}').properties ?? {};
  fs.readFileSync(0,'utf8');
  if (fields.verdict) return send({type:'result',session_id:'s2',structured_output:reported(fields)});
  if (fails === 'log') {
    console.error('Error: MCP tool ' + flag('--permission-prompt-tool') + ' (passed via --permission-prompt-tool) not found. Available MCP tools: none');
    process.exit(1);
  }
  const [, server, tool] = flag('--permission-prompt-tool').split('__');
  const {command, args:words} = JSON.parse(flag('--mcp-config')).mcpServers[server];
  const relay = spawn(command,words,{stdio:['pipe','pipe','inherit']});
  const waiting = [];
  createInterface({input:relay.stdout}).on('line',line => waiting.shift()(JSON.parse(line).result));
  const call = (method, params) => new Promise(done => {
    waiting.push(done);
    relay.stdin.write(JSON.stringify({jsonrpc:'2.0',id:1,method,params}) + '\n');
  });
  await call('initialize',{protocolVersion:'2025-06-18'});
  send({type:'system',subtype:'init',session_id:'s1',mcp_servers:[{name:server,status:fails === 'server' ? 'failed' : 'connected'}]});
  if (fails === 'server') await new Promise(done => setTimeout(done,500));
  for (const [i, text] of commands.entries()) {
    const id = 'c' + i, input = {command:text};
    send({type:'assistant',message:{content:[{type:'tool_use',id,name:'Bash',input}]}});
    let answer = {behavior:'deny',message:"Claude requested permissions to use Bash, but you haven't granted it yet."};
    if (fails === 'relay' && i) {
      relay.kill();
      await new Promise(done => relay.on('exit',() => setTimeout(done,200)));
      answer.message = 'MCP error -32000: Connection closed';
    } else if (fails !== 'denied') {
      const {content} = await call('tools/call',{name:tool,arguments:{tool_name:'Bash',tool_use_id:id,input}});
      answer = JSON.parse(content[0].text);
    }
    note({command:text,decision:answer.behavior});
    const allowed = answer.behavior === 'allow';
    if (allowed) carryOut(text);
    send({type:'user',message:{content:[{type:'tool_result',tool_use_id:id,is_error:!allowed,content:allowed ? 'ok' : answer.message}]}});
    await new Promise(done => setTimeout(done,100));
  }
  relay.stdin.end();
  send({type:'result',session_id:'s1',result:'마쳤습니다.',structured_output:reported(fields)});
}

async function studio(t, agent) {
  const {home, projects, start} = fixture(t);
  const {root} = projects[0];
  for (const name of ['claude','codex']) {
    writeFileSync(join(home,name),'#!' + process.execPath + '\n(' + provider.toString() + ')();\n',{mode:0o700});
  }
  mkdirSync(join(root,'dist'));
  writeFileSync(join(root,'dist/a.js'),'1\n');
  const {classic} = await start();
  const settings = {workspace:root,name:'확인',coordinator:agent,enabledAgents:['claude','codex']};
  const {id} = await classic('rooms',{body:settings,status:201});
  const path = 'rooms/' + id;
  await classic(path + '/settings',{body:{...settings,fullAccess:true,allowTestShell:true,nativeConfirmAccess:id}});
  // Every card is refused. Returns the run, its cards and what the program did.
  async function run(plan) {
    writeFileSync(join(home,'plan.json'),JSON.stringify(plan));
    writeFileSync(join(home,'calls'),'');
    const {runId} = await classic(path + '/message',{body:{mode:'work',text:'@' + {claude:'클로',codex:'코덱'}[agent] + ' 정리해 줘.'},status:202});
    const cards = new Map();
    for (let i = 0; i < 400; i++) {
      const view = await classic(path);
      for (const card of view.run?.mcpPermissions ?? []) {
        if (cards.has(card.id)) continue;
        cards.set(card.id,card);
        await classic(path + '/mcp-permission',{body:{id:card.id,allow:false}});
      }
      if (view.run?.id === runId && !['running','stopping'].includes(view.run.status)) {
        const calls = readFileSync(join(home,'calls'),'utf8').split('\n').filter(Boolean).map(line => JSON.parse(line));
        return {run:view.run,messages:view.messages.filter(message => message.runId === runId && message.author === agent),
          cards:[...cards.values()].map(card => card.tool),calls};
      }
      await delay(40);
    }
    assert.fail('the run did not end');
  }
  return {root,run};
}

const commands = ['ls','npm test','rm -rf dist','rm -rf "$X"'];

for (const [agent, yes, no] of [['claude','allow','deny'],['codex','accept','decline']]) {
  test(agent + ' asks about one deletion of these commands and goes on after the answer', async t => {
    const {root, run} = await studio(t,agent);
    const {run:ended, cards, calls} = await run({commands});
    assert.equal(ended.status,'done',ended.error);
    assert.deepEqual(cards,['rm -rf "$X"']);
    assert.deepEqual(calls.filter(row => row.command).map(row => row.decision),[yes,yes,yes,no]);
    assert.ok(!existsSync(join(root,'dist')) && existsSync(root));
  });
}

test('a Claude that cannot ask ends its run at once with one reason', async t => {
  const {root, run} = await studio(t,'claude');
  for (const [fails, asked, detail] of [
    ['server',0,/^MCP quorum_consent: failed$/u],
    ['log',0,/--permission-prompt-tool/u],
    ['denied',1,/you haven't granted it yet/u],
    // The first command has run, and only the second one is refused.
    ['relay',2,/^MCP quorum_consent: closed$/u],
  ]) {
    const {run:ended, messages, cards, calls} = await run({fails,commands});
    assert.equal(ended.error,'CLAUDE_CANNOT_ASK',fails);
    assert.equal(ended.outcome.cause,'claude_unasked');
    assert.equal(ended.outcome.state,'failed');
    assert.ok(ended.outcome.actions.some(({id}) => id === 'switch_agent'),JSON.stringify(ended.outcome.actions));
    // The program does not get to its next command.
    assert.equal(calls.length,asked,fails);
    assert.deepEqual(cards,[]);
    assert.deepEqual(ended.refusedRequests ?? [],[]);
    assert.equal(messages.length,1);
    assert.match(messages[0].text,/Claude가 실행할 명령을 미리 확인할 수 없어 멈췄습니다\. Claude Code를 업데이트하고/u);
    assert.match(ended.outcome.detail,detail);
  }
  assert.ok(existsSync(join(root,'dist/a.js')));
});

test('a Codex that does not ask ends its run at once with one reason', async t => {
  const {root, run} = await studio(t,'codex');
  const policy = await run({fails:'policy',commands});
  assert.deepEqual(policy.calls,[{policy:'untrusted'}]);
  assert.ok(existsSync(join(root,'dist/a.js')));
  // It says that it asks and still runs a command that waits for the user.
  const silent = await run({fails:'silent',commands:['ls','rm -rf "$X"','npm test']});
  assert.deepEqual(silent.calls.slice(1).map(row => row.command),['ls','rm -rf "$X"']);
  for (const {run:ended, messages, cards} of [policy,silent]) {
    assert.equal(ended.error,'CODEX_CANNOT_ASK');
    assert.equal(ended.outcome.cause,'codex_unasked');
    assert.equal(ended.outcome.actions[0].id,'switch_agent');
    assert.deepEqual(cards,[]);
    assert.equal(messages.length,1);
    assert.match(messages[0].text,/Codex 설정 때문에 실행할 명령을 미리 확인할 수 없어 멈췄습니다\. 전체 권한을 끄고/u);
  }
  // It asks about no command that only reads, whatever its options are.
  const reads = ['rg -n -M 200 "rm -rf" .','rg -n --no-messages unlinkSync src','git branch --list "rm*"'];
  const {run:done} = await run({fails:'silent',commands:reads});
  assert.equal(done.status,'done',done.error);
});
