// The installed host, MCP relay, Git tree and node:test runs are real. Only
// Claude is scripted. All counters and the provider live outside the project.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {once} from 'node:events';
import {appendFileSync, existsSync, mkdirSync, readFileSync, symlinkSync, unlinkSync, writeFileSync} from 'node:fs';
import {createConnection} from 'node:net';
import {join} from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';

const command = 'node --test tests/sample.test.mjs';
const other = 'node --test tests/other.test.mjs';

async function provider({scenario, command, other, linked}) {
  const fs = require('node:fs');
  const args = process.argv.slice(2);
  const emit = row => console.log(JSON.stringify(row));
  if (args.join(' ') === 'auth status --json') return emit({loggedIn:true});
  const prompt = fs.readFileSync(0,'utf8');
  const flag = key => args[args.indexOf(key) + 1];
  const done = structured_output => emit({type:'result',structured_output});
  const tools = flag('--tools');
  const log = (file,row) => fs.appendFileSync(__dirname+'/'+file,JSON.stringify(row)+'\n');
  const writer = tools.includes('Edit');
  log('calls', writer ? 'write' : [tools, flag('--permission-mode')]);
  if (writer) {
    fs.appendFileSync('ledger.mjs', 'export const total = base + 1;\n');
    return done({message:'합계 계산 추가',status:'done',reason:'none',need:''});
  }

  const config = JSON.parse(flag('--mcp-config')).mcpServers.quorum_local;
  const relay = require('node:child_process').spawn(config.command,config.args,{stdio:['pipe','pipe','ignore']});
  const replies = require('node:readline').createInterface({input:relay.stdout})[Symbol.asyncIterator]();
  const send = row => relay.stdin.write(JSON.stringify({jsonrpc:'2.0',...row})+'\n');
  let id = 0;
  async function request(method,params) {
    send({id:++id,method,params});
    return JSON.parse((await replies.next()).value).result;
  }
  async function run(input) {
    if (scenario === 'recheck') input.cwd = '.';
    const reply = await request('tools/call',{name:'quorum_run_command',arguments:input});
    if (input.testDatabase && !reply.isError) {
      // Check the MCP reply before logging anything. Only a fingerprint and
      // the length of the generated credential leave the test process.
      const {size,digest} = JSON.parse(fs.readFileSync(__dirname+'/database','utf8'));
      const raw = JSON.stringify(reply);
      const {createHash} = require('node:crypto');
      for (let i=0; i<=raw.length-size; i++) {
        if (createHash('sha256').update(raw.slice(i,i+size)).digest('hex') === digest) {
          throw Error('Database password in MCP response');
        }
      }
    }
    const result = reply.isError ? {error:reply.content[0].text} : JSON.parse(reply.content[0].text);
    log('results',result);
    return result;
  }
  try {
    await request('initialize',{protocolVersion:'2025-06-18'});
    send({method:'notifications/initialized'});
    const {tools:listed} = await request('tools/list',{});
    const tool = listed.find(t => t.name === 'quorum_run_command');
    log('grant',{readOnly:tool.annotations.readOnlyHint,required:tool.inputSchema.required,
      checkId:tool.inputSchema.properties.checkId?.type});
    if (linked) {
      const correction = prompt.split('\n').flatMap(line => {
        try { return line.startsWith('{') ? [JSON.parse(line)] : []; } catch { return []; }
      }).find(row => row.issue === 'recheck');
      if (!correction) {
        return done({message:'연결 저장소 검사 대기',verdict:'BLOCKED',findings:[],checks:[
          {id:'execute',basis:'command',status:'not_run',verificationId:'',recheckCommand:command,
            recheckCwd:linked,evidence:'연결 저장소의 합계 대조 테스트가 남았습니다.'},
        ]});
      }
      // Use the host's correction, including the working directory. The
      // negative case deliberately runs the same green suite in the primary.
      const [{check,command:retry,cwd}] = correction.pending;
      log('pending',{check,command:retry,cwd});
      const result = await run({command:retry,checkId:check,cwd:scenario === 'wrong-root' ? '.' : cwd});
      return done({message:'합계 대조 완료',verdict:'PASS',findings:[],checks:[
        {id:check,basis:'command',status:'passed',verificationId:result.verification?.id ?? '',
          recheckCommand:'',recheckCwd:'',evidence:retry+': 2 tests passed'},
      ]});
    }
    if (scenario === 'declared') {
      const recheckCommand = 'node --check ledger.mjs';
      if (!fs.existsSync(__dirname+'/requested')) {
        fs.writeFileSync(__dirname+'/requested','');
        return done({message:'구문 검사 대기',verdict:'BLOCKED',findings:[],checks:[
          {id:'execute',status:'not_run',verificationId:'',recheckCommand,evidence:'구문 검사가 남았습니다.'},
        ]});
      }
      const result = await run({command:recheckCommand,checkId:'execute'});
      return done({message:'구문 검사 완료',verdict:'PASS',findings:[],checks:[
        {id:'execute',status:'passed',verificationId:result.verification?.id ?? '',recheckCommand:'',
          evidence:recheckCommand+' exit 0'},
      ]});
    }
    if (!fs.existsSync(__dirname+'/results')) {
      await run({command});
      if (scenario !== 'mixed') {
        return done({message:'영수증 대조 대기',verdict:'BLOCKED',findings:[],checks:[
          {id:'execute',status:'not_run',verificationId:'',evidence:command+': reconciles receipt skipped'},
        ]});
      }
    }
    if (scenario === 'changed') {
      // Wait for the harness to modify an already dirty file independently.
      const marker = __dirname+'/change';
      fs.writeFileSync(marker,'');
      while (fs.existsSync(marker)) await require('node:timers/promises').setTimeout(20);
    }
    const input = {command:scenario === 'other' ? other : command,checkId:'execute'};
    if (scenario === 'postgres') input.testDatabase = {
      engine:'postgres',major:17,portVariable:'SAMPLE_TEST_PORT',
      roles:[{name:'fixture_reader',login:true,connectionLimit:1}],
    };
    const result = await run(input);
    // Even the negative cases claim PASS. Only actual matching proof can clear
    // the first skip, including when the command itself returned success.
    const evidence = scenario === 'mixed'
      ? command+': 1 skipped initially; 2 tests passed separately'
      : input.command+': 2 tests passed';
    const verificationId = scenario === 'stale'
      ? JSON.parse(fs.readFileSync(__dirname+'/results','utf8').split('\n')[0]).verification.id
      : result.verification?.id ?? '';
    return done({message:'영수증 대조 완료',verdict:'PASS',findings:[],checks:[
      {id:'execute',status:'passed',verificationId,evidence},
    ]});
  } finally {
    relay.stdin.end();
  }
}

async function checkDatabase() {
  const {spawnSync} = await import('node:child_process');
  const {createHash} = await import('node:crypto');
  const {writeFileSync} = await import('node:fs');
  const {PGHOST,PGPORT,PGUSER,PGDATABASE,PGPASSWORD,SAMPLE_TEST_PORT} = process.env;
  assert.deepEqual([PGHOST,PGUSER,PGDATABASE],['127.0.0.1','postgres','postgres']);
  assert.ok(Number(PGPORT)>1024 && PGPORT === SAMPLE_TEST_PORT && PGPASSWORD);
  function query(sql,...args) {
    const result = spawnSync('psql',['-XAtqw','-v','ON_ERROR_STOP=1',...args,'-c',sql],{encoding:'utf8',timeout:5000});
    assert.equal(result.status,0);
    return result.stdout.trim();
  }
  writeFileSync(new URL('../../database',import.meta.url),JSON.stringify({
    port:Number(PGPORT),size:PGPASSWORD.length,digest:createHash('sha256').update(PGPASSWORD).digest('hex'),
  }));
  const flags = query('SELECT rolsuper, rolcreatedb FROM pg_roles WHERE rolname = current_user');
  assert.equal(flags,'f|t');
  query('CREATE DATABASE sample_fixture');
  const rows = query(`SELECT current_setting('server_version_num')::int / 10000,
    current_database(), current_user, rolconnlimit, rolsuper FROM pg_roles WHERE rolname = current_user`,
    '-U','fixture_reader','-d','sample_fixture');
  assert.equal(rows,'17|sample_fixture|fixture_reader|1|f');
  query('DROP DATABASE sample_fixture');
}

function sample(scenario) {
  const check = scenario === 'postgres' ? checkDatabase.toString() : '()=>assert.equal(total,2)';
  return `
import assert from 'node:assert/strict';
import {appendFileSync, existsSync} from 'node:fs';
import {describe, test} from 'node:test';
import {total} from '../ledger.mjs';
const scenario = ${JSON.stringify(scenario)};
const counter = new URL('../../attempts',import.meta.url);
const first = scenario !== 'ready' && !existsSync(counter);
appendFileSync(counter,scenario === 'ready' ? process.cwd() : 'x');
if (!first && scenario === 'empty') {
  describe('empty suite',()=>{});
} else {
  test('computes total',()=>assert.equal(total,2));
  const name = !first && scenario === 'renamed' ? 'checks date' : 'reconciles receipt';
  const skip = scenario === 'postgres' ? !process.env.SAMPLE_TEST_PORT : first || scenario === 'persistent';
  test(name,{skip},${check});
}
`;
}

async function review(t,scenario) {
  const {home,projects,start} = fixture(t);
  const workspace = projects[0].root;
  const linked = ['linked','wrong-root'].includes(scenario) ? join(home,'related repo') : undefined;
  symlinkSync(execFileSync('which',['git'],{encoding:'utf8'}).trim(),join(home,'git'));
  const git = (cwd,...args) => execFileSync(join(home,'git'),['-c','core.hooksPath=/dev/null',...args],{
    cwd,env:{HOME:home,PATH:home,GIT_CONFIG_NOSYSTEM:'1'},timeout:5000,
  });
  const source = sample(linked ? 'ready' : scenario);
  for (const root of [workspace,linked].filter(Boolean)) {
    mkdirSync(join(root,'tests'),{recursive:true});
    writeFileSync(join(root,'ledger.mjs'),'const base = 1;\n'+(root === linked ? 'export const total = base + 1;\n' : ''));
    writeFileSync(join(root,'tests','sample.test.mjs'),source);
    if (scenario === 'other') writeFileSync(join(root,'tests','other.test.mjs'),source);
    git(root,'init','-q');
    git(root,'add','ledger.mjs','tests');
    git(root,'-c','user.name=Fixture','-c','user.email=test@example.invalid','commit','-qm','fixture');
  }
  symlinkSync(process.execPath,join(home,'node'));
  if (scenario === 'declared') {
    writeFileSync(join(home,'npm'),'#!'+process.execPath+'\n'+
      "require('node:fs').appendFileSync(__dirname+'/gate',process.argv.slice(2).join(' '));\n",{mode:0o700});
  }
  const args = JSON.stringify({scenario,command,other,linked});
  writeFileSync(join(home,'claude'),'#!'+process.execPath+'\n('+provider.toString()+')('+args+');\n',{mode:0o700});
  const {classic} = await start();
  const room = await submit(classic,workspace,home,scenario,linked);
  const rows = file => readFileSync(join(home,file),'utf8').trim().split('\n').map(line => JSON.parse(line));
  const reviews = scenario === 'mixed' ? 1 : 2;
  assert.deepEqual(rows('calls'),['write',...Array(reviews).fill(['Read,Glob,Grep','dontAsk'])],room.run.error);
  assert.deepEqual(rows('grant'),Array(reviews).fill({readOnly:true,required:['command'],checkId:'string'}));
  assert.deepEqual(room.tasks.map(task => [task.status,task.attempts]),[['done',1]]);
  const results = rows('results');
  assert.deepEqual(results.flatMap(r => r.error ?? []),[]);
  const passed = ['declared','linked','recheck','mixed','postgres'].includes(scenario);
  assert.equal(room.run.status,passed ? 'done' : 'error',room.run.error);
  if (!passed) assert.equal(room.run.error,'REVIEW_BLOCKED');
  assert.equal(room.messages.some(m => m.runId === room.run.id && m.reviewPassed),passed);
  if (linked) {
    const cwd = passed ? linked : workspace;
    assert.deepEqual(room.effectiveRelatedWorkspaces,[linked]);
    assert.deepEqual(rows('pending'),[{check:'execute',command,cwd:linked}]);
    assert.equal(readFileSync(join(home,'attempts'),'utf8'),cwd);
    assert.deepEqual(results.map(r => [r.command,r.cwd,r.exitCode,r.verification?.complete]),[[command,cwd,0,true]]);
    counts(results[0],2,0);
    return;
  }
  if (scenario === 'declared') {
    assert.equal(readFileSync(join(home,'gate'),'utf8'),'test');
    assert.deepEqual(results.map(r => [r.command,r.exitCode,r.verification?.complete]),[['node --check ledger.mjs',0,true]]);
    return;
  }
  assert.equal(readFileSync(join(home,'attempts'),'utf8'),'xx');
  assert.deepEqual(results.map(r => [r.command,r.exitCode]),[[command,0],[scenario === 'other' ? other : command,0]]);
  if (scenario === 'recheck') assert.deepEqual(results.map(r => r.cwd),[workspace,workspace]);
  const [initial,recheck] = results;
  assert.match(initial.stdout,/ok 2 - reconciles receipt # SKIP/u);
  function counts({verification},passed,skipped) {
    assert.ok(verification?.id);
    assert.deepEqual([verification.passed,verification.skipped,verification.failed],[passed,skipped,0]);
    assert.ok(!JSON.stringify(room).includes(verification.id));
  }
  counts(initial,1,1);
  if (scenario === 'empty') assert.match(recheck.stdout,/^# tests 0$/mu);
  else {
    if (scenario === 'persistent') assert.match(recheck.stdout,/ok 2 - reconciles receipt # SKIP/u);
    else if (scenario === 'renamed') assert.match(recheck.stdout,/^ok 2 - checks date$/mu);
    else assert.match(recheck.stdout,/^ok 2 - reconciles receipt$/mu);
    if (scenario === 'persistent') counts(recheck,1,1);
    else counts(recheck,2,0);
    assert.notEqual(initial.verification.id,recheck.verification.id);
  }
  if (scenario === 'postgres') {
    const {port} = JSON.parse(readFileSync(join(home,'database'),'utf8'));
    const socket = createConnection({host:'127.0.0.1',port});
    try {
      await assert.rejects(once(socket,'connect',{signal:AbortSignal.timeout(2000)}),{code:'ECONNREFUSED'});
    } finally { socket.destroy(); }
  }
}

async function submit(classic,workspace,home,scenario,linked) {
  const settings = {name:'영수증 대조',workspace,enabledAgents:['claude']};
  const {id} = await classic('rooms',{body:settings,status:201});
  const path = 'rooms/'+id;
  await classic(path+'/settings',{body:{...settings,allowTestShell:true,nativeConfirmAccess:id,
    ...(linked ? {fullAccess:true,relatedWorkspaces:[linked],allowSiblingRepos:false} : {}),
    ...(scenario === 'declared' ? {verifyCommand:'npm test'} : {})}});
  const text = '@클로 ledger.mjs에 합계를 추가하고 '+(linked ? '연결 저장소의 ' : '')+'영수증 대조 테스트를 실행해 줘.';
  const {runId} = await classic(path+'/message',{body:{mode:'work',text},status:202});
  const marker = join(home,'change');
  for (let i=0; i<(scenario === 'postgres' ? 900 : 400); i++) {
    if (scenario === 'changed' && existsSync(marker)) {
      appendFileSync(join(workspace,'ledger.mjs'),'// independent edit\n');
      unlinkSync(marker);
    }
    const room = await classic(path);
    if (room.run?.id === runId && !['running','stopping'].includes(room.run.status)) return room;
    await delay(50);
  }
  assert.fail('Timed out waiting for the private review');
}

for (const [scenario,description] of Object.entries({
  linked:'an omitted linked repository test runs once in the approved checkout without repeating edits',
  'wrong-root':'a passing primary suite cannot clear the same command in a linked repository',
  declared:'executes the omitted syntax check once without repeating the independent project gate',
  recheck:'one new read-only review clears a skipped test with explicit project cwd',
  mixed:'same-turn proof clears an initial skip mentioned in passing evidence',
  persistent:'a second zero-exit skip stays blocked without another review',
  other:'another green command with the same test names cannot clear a skip',
  stale:'a passing test cannot validate a report citing the earlier skipped receipt',
  changed:'a green replay on edited sources cannot clear a skip',
  renamed:'a replacement test with the same totals cannot clear a skip',
  empty:'a zero-test suite cannot clear a skip',
})) test('classic recheck: '+description,t => review(t,scenario));

if (process.env.QUORUM_TEST_RECHECK_POSTGRES === '1') {
  test('classic recheck: isolated PostgreSQL 17 enables a skipped check and closes after use',t => review(t,'postgres'));
}
