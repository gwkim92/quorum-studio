// The host and MCP relay are real. A scripted reviewer claims PASS even
// when Chrome is unavailable or the requested browser flow was skipped.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {once} from 'node:events';
import {existsSync, readFileSync, realpathSync, symlinkSync, writeFileSync} from 'node:fs';
import {createServer} from 'node:http';
import {join} from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';
import {binary} from './rust-native-fixture.mjs';

async function provider({scenario, url, executable}) {
  const assert = require('node:assert/strict');
  const fs = require('node:fs');
  const args = process.argv.slice(2);
  const emit = obj => console.log(JSON.stringify(obj));
  if (args.join(' ') === 'auth status --json') return emit({loggedIn:true});
  const done = structured_output => emit({type:'result', structured_output});
  const flag = key => args[args.indexOf(key) + 1];
  const log = row => fs.appendFileSync(__dirname + '/observations', JSON.stringify(row) + '\n');
  const schema = args.includes('--json-schema') && JSON.parse(flag('--json-schema'));
  const actions = schema?.properties?.action?.enum;
  fs.readFileSync(0);
  if (actions?.includes('decline')) return done({action:'decline',github:'none'});
  if (actions) {
    return done({action:'work',write:true,computerUse:false,message:'Implement and verify the form.',
      questions:[], questionOptions:[], consultations:[], planTaskIds:[], taskId:'', preset:'',
      participants:[], temporaryRoles:[],
      tasks:[{agent:'claude',stepId:'edit',title:'Form',instruction:'Implement the form at ' + url,
        phase:'implement',scope:'workspace',dependsOn:[],computerUse:false}],
      requirements:[{id:'R1',source:'S1',criterion:'Clicking save shows the entered name.',stepIds:['edit'],browser:true}]});
  }
  if (flag('--tools').includes('Edit')) {
    log('write');
    fs.writeFileSync('form.js', 'document.querySelector("#save").onclick = () => {\n' +
      '  document.querySelector("#result").textContent = "Saved " + document.querySelector("#name").value;\n};\n');
    return done({message:'Implemented the form.',status:'done',reason:'none',need:''});
  }
  assert.equal(flag('--tools'), 'Read,Glob,Grep');
  assert.equal(flag('--permission-mode'), 'dontAsk');
  const servers = JSON.parse(flag('--mcp-config')).mcpServers;
  const checkIds = schema.properties.checks.items.properties.id.enum;
  assert.deepEqual(checkIds, ['edit','R1']);
  const checks = checkIds.map(id => ({id,status:'passed',basis:'inspection',evidence:'form.js:2 displayed the saved name',
    verificationId:'',recheckCommand:'',recheckCwd:''}));
  const config = servers.quorum_local;
  if (scenario === 'denied' || scenario === 'missing-url') {
    assert.deepEqual(Object.keys(servers), []);
    log('no-browser');
  } else {
    assert.deepEqual(Object.keys(servers), ['quorum_local']);
    assert.equal(fs.realpathSync(config.command), executable);
    assert.equal(config.args[0], 'local-stdio');
    assert.match(config.args[1], /^\/tmp\/quorum-chrome-[a-zA-Z0-9_-]+\/mcp\.sock$/);
    const child = require('node:child_process').spawn(executable, config.args, {stdio:['pipe','pipe','ignore']});
    const closed = require('node:events').once(child, 'close');
    const replies = require('node:readline').createInterface({input:child.stdout})[Symbol.asyncIterator]();
    let id = 0;
    const rpc = async (method, params = {}) => {
      child.stdin.write(JSON.stringify({jsonrpc:'2.0', id:++id, method, params}) + '\n');
      const response = JSON.parse((await replies.next()).value);
      assert.equal(response.id, id);
      return response.result;
    };
    const call = (name, input) => rpc('tools/call', {name, arguments:input});
    const act = async (suffix, input) => {
      const result = await call('quorum_browser_' + suffix, {checkId:'R1', ...input});
      if (result.isError) log({failed:suffix,error:result.content[0].text});
      assert.ok(!result.isError);
      return result;
    };
    try {
      await rpc('initialize', {protocolVersion:'2025-06-18'});
      const {tools} = await rpc('tools/list');
      const command = 'node --check form.js';
      if (scenario === 'correction' && fs.existsSync(__dirname + '/recheck')) {
        assert.deepEqual(tools.map(t => t.name).sort(), ['quorum_inspect_tfvars','quorum_run_command']);
        assert.deepEqual(tools.find(t => t.name === 'quorum_run_command').inputSchema.properties.checkId.enum, ['edit']);
        assert.equal((await call('quorum_browser_open',{url})).isError, true);
        const result = await call('quorum_run_command', {command,checkId:'edit'});
        if (result.isError) log({failed:'correction',error:result.content[0].text});
        const receipt = JSON.parse(result.content[0].text).verification;
        assert.equal(receipt.complete, true);
        log('command-only');
        Object.assign(checks[0], {basis:'command',verificationId:receipt.id,evidence:command+' exit 0'});
        return done({message:'Browser verified and syntax check complete.',verdict:'PASS',findings:[],checks});
      }
      const allowed = ['click','inspect','open','type'].map(key => 'quorum_browser_' + key);
      if (scenario === 'correction') allowed.push('quorum_inspect_tfvars', 'quorum_run_command');
      const names = tools.map(t => t.name).sort();
      if (names.join() !== allowed.join()) log({names});
      assert.deepEqual(names, allowed);
      const open = tools.find(t => t.name === 'quorum_browser_open');
      assert.deepEqual(open.inputSchema.properties.url.enum, [url]);
      assert.deepEqual(open.inputSchema.properties.checkId.enum, ['R1']);
      for (const [name, input] of [
        ['quorum_computer_click',{}],
        ['quorum_screenshot',{url}],['quorum_browser_eval',{expression:'document.title'}],
        ['quorum_browser_open',{url:url + '/other'}],
        ['quorum_browser_open',{url:'http://localhost:4387/'}],
        ['quorum_browser_open',{url,checkId:'edit'}],
        ['quorum_browser_inspect',{}],
      ]) {
        assert.equal((await call(name, input)).isError, true);
      }
      if (scenario !== 'correction') {
        assert.equal((await call('quorum_run_command',{command:'git status'})).isError, true);
      }
      log('restricted-browser');
      if (scenario === 'live' || scenario === 'correction' ||
          (scenario === 'retry' && fs.existsSync(__dirname + '/retry'))) {
        await act('open', {url});
        const inspect = () => act('inspect', {capture:false});
        assert.equal((await inspect())._meta.browserVerification.reason, 'BROWSER_ACTION_REQUIRED');
        await act('click', {selector:'#noop',capture:false});
        assert.equal((await inspect())._meta.browserVerification.reason, 'BROWSER_UNCHANGED');
        await act('type', {text:'PRIVATE_INPUT',selector:'#name',capture:false});
        const clicked = await act('click', {selector:'#save',capture:false});
        assert.equal(clicked._meta.browserVerification.reason, 'BROWSER_RESULT_REQUIRED');
        const result = await inspect();
        assert.match(result.content[0].text, /Saved PRIVATE_INPUT/);
        assert.equal(result._meta.browserVerification.status, 'observed');
        log('result-observed');
        if (scenario === 'correction') {
          fs.writeFileSync(__dirname+'/recheck','');
          Object.assign(checks[0], {status:'not_run',basis:'command',recheckCommand:command,evidence:'Syntax check pending.'});
          return done({message:'Browser verified, syntax check pending.',verdict:'BLOCKED',findings:[],checks});
        }
      }
    } finally {
      child.stdin.end();
      assert.equal((await closed)[0], 0);
    }
  }
  return done({message:'Verified saving the name.',verdict:'PASS',findings:[],checks});
}

async function exercise(t, scenario) {
  const {home, dir, projects, start} = fixture(t);
  const workspace = projects[0].root;
  const success = ['live','correction','retry'].includes(scenario);
  if (scenario === 'correction') symlinkSync(process.execPath, join(home,'node'));
  let requests = 0;
  const page = createServer((req, res) => {
    if (req.method !== 'GET' || req.url !== '/app') return res.writeHead(404).end();
    requests++;
    res.writeHead(200, {'content-type':'text/html; charset=utf-8', 'cache-control':'no-store'});
    res.end('<!doctype html><title>Private page</title><link rel=icon href="data:,">' +
      '<input id="name"><button id="save">Save</button><button id="noop">No change</button><p id="result">Ready</p>' +
      '<script>' + readFileSync(join(workspace, 'form.js'), 'utf8') + '</script>');
  });
  page.listen(0, '127.0.0.1');
  await once(page, 'listening');
  t.after(() => new Promise(resolve => {page.close(resolve); page.closeAllConnections();}));
  const url = 'http://127.0.0.1:' + page.address().port + '/app';
  const options = {scenario, url, executable:realpathSync(binary)};
  writeFileSync(join(home, 'claude'), '#!' + process.execPath + '\n(' + provider.toString() + ')(' +
    JSON.stringify(options) + ').catch(error => {require("node:fs").appendFileSync(__dirname + "/observations", ' +
    'JSON.stringify({error:error.code || error.name, at:error.stack.split("\\n").find(line => line.includes(__filename))}) + "\\n"); process.exit(1);});\n',
    {mode:0o700});
  const {classic} = await start();
  const name = 'Browser review';
  const {id} = await classic('rooms', {body:{name,workspace},status:201});
  const path = 'rooms/' + id;
  const grant = scenario === 'denied' ? {} : {computerUse:true,nativeConfirmAccess:id};
  if (scenario === 'correction') grant.allowTestShell = true;
  await classic(path + '/settings', {body:{name,workspace,enabledAgents:['claude'],...grant}});
  const text = 'Implement a web form and verify that clicking Save displays the entered name at ' +
    (scenario === 'missing-url' ? 'the local project page' : url);
  let {runId} = await classic(path + '/message', {body:{mode:'auto',text,computerUse:false},status:202});
  let retried = false;
  const log = join(home, 'observations');
  const end = Date.now() + (success ? 65000 : 20000);
  do {
    const room = await classic(path);
    if (room.run?.id === runId && !['running','stopping'].includes(room.run.status)) {
      const events = existsSync(log) ? readFileSync(log,'utf8').trim().split('\n').map(line => JSON.parse(line)) : [];
      const detail = JSON.stringify({error:room.run.error,events});
      if (!retried && (scenario === 'retry' || scenario === 'revoked')) {
        assert.equal(room.run.outcome.code, 'REVIEW_BLOCKED', detail);
        assert.equal(room.run.reviewProgress.browser, 'not_run');
        assert.deepEqual(events, ['write','restricted-browser']);
        const failed = room.messages.findLast(m => m.runId === runId && m.failure?.retryable);
        assert.ok(failed, detail);
        const [action, body] = failed.taskId ? ['/retry-task',{taskId:failed.taskId}] : ['/retry-message',{messageId:failed.id}];
        if (scenario === 'revoked') {
          await classic(path + '/settings', {body:{name,workspace,computerUse:false}});
          const denied = await classic(path + action, {body,status:400});
          assert.equal(denied.code, 'RETRY_GRANT');
          assert.equal((await classic(path)).run.id, runId);
          assert.equal(requests, 0);
          return;
        }
        retried = true;
        writeFileSync(join(home,'retry'), '');
        const next = await classic(path + action, {body,status:202});
        assert.notEqual(next.runId, runId);
        runId = next.runId;
        continue;
      }
      const {state, cause} = room.run.outcome;
      assert.deepEqual([room.run.status, state, cause],
        success ? ['done','done',null] : ['done','unverified','browser_check'], detail);
      assert.equal(room.messages.some(m => m.runId === runId && m.reviewPassed), success, detail);
      assert.equal(events.filter(e => e === 'write').length, 1, detail);
      assert.ok(events.includes(['denied','missing-url'].includes(scenario) ? 'no-browser' : 'restricted-browser'), detail);
      assert.equal(events.some(e => e.error), false, detail);
      assert.equal(requests, success ? 1 : 0, detail);
      assert.equal(room.run.reviewProgress?.browser, success ? 'observed' : 'not_run', detail);
      assert.deepEqual(room.run.reviewProgress?.requirements, {done:success ? 1 : 0,total:1}, detail);
      if (scenario === 'correction') {
        assert.deepEqual(events, ['write','restricted-browser','result-observed','command-only']);
        assert.equal(room.run.reviewProgress.executed, 1);
      }
      if (scenario === 'retry') {
        assert.deepEqual(events, ['write','restricted-browser','restricted-browser','result-observed']);
      }
      const file = join(dir,'projects',createHash('sha256').update(workspace).digest('hex'),'native-rooms.json');
      const data = JSON.parse(readFileSync(file,'utf8'));
      const run = data.rooms.find(r => r.id === id).nativeRun;
      const review = run.steps.find(step => step.browserRequired);
      const proof = review?.browserProof;
      assert.equal(proof?.runId, runId, detail);
      assert.equal(proof.stepId, review.stepId);
      assert.equal(proof.status, success ? 'observed' : 'not_run');
      assert.equal(proof.checks[0].id, 'R1');
      assert.doesNotMatch(JSON.stringify(proof), /PRIVATE_INPUT|\/app|Private page|#save/);
      if (success) {
        assert.ok(events.includes('result-observed'));
        assert.equal(proof.checks[0].clicks, 2);
        assert.equal(proof.checks[0].types, 1);
        assert.match(proof.checks[0].digest, /^[a-f0-9]{64}$/);
        assert.match(proof.revision, /^[a-f0-9]{64}$/);
      }
      return;
    }
    await delay(50);
  } while (Date.now() < end);
  assert.fail('Timed out awaiting browser review');
}

test('a claimed browser pass without local permission cannot finish an automatic review', t => exercise(t, 'denied'));
test('a planner cannot supply the browser target on behalf of the user',
  {skip:process.platform !== 'darwin'}, t => exercise(t, 'missing-url'));
test('a browser grant without navigation, action and observed result does not satisfy a review',
  {skip:process.platform !== 'darwin'}, t => exercise(t, 'skipped'));
test('the authorized review uses a private Chrome and verifies the ephemeral project page',
  {skip:process.platform !== 'darwin' || process.env.QUORUM_TEST_PRIVATE_CHROME !== '1'}, t => exercise(t, 'live'));
test('a targeted syntax check preserves successful browser evidence without a second navigation',
  {skip:process.platform !== 'darwin' || process.env.QUORUM_TEST_PRIVATE_CHROME !== '1'}, t => exercise(t, 'correction'));
test('explicit browser retry rejects a revoked grant before launching another reviewer',
  {skip:process.platform !== 'darwin'}, t => exercise(t, 'revoked'));
test('explicit browser retry verifies the new run without repeating the original edit',
  {skip:process.platform !== 'darwin' || process.env.QUORUM_TEST_PRIVATE_CHROME !== '1'}, t => exercise(t, 'retry'));
