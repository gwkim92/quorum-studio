// The installed host, MCP relay, Git tree and node:test runs are real. Only
// Claude is scripted. All counters and the provider live outside the project.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {randomBytes} from 'node:crypto';
import {once} from 'node:events';
import {appendFileSync, existsSync, mkdirSync, readFileSync, symlinkSync, unlinkSync, writeFileSync} from 'node:fs';
import {createConnection} from 'node:net';
import {join} from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';

const command = 'node --test tests/sample.test.mjs';
const other = 'node --test tests/other.test.mjs';
const listCommand = 'npm test -- --list';

async function provider({scenario, command, other, linked, discovery, testDatabase}) {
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
    if (input.testDatabase && !reply.isError && !input.testDatabase.binVariables) {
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
    if (testDatabase) {
      const db = tool.inputSchema.properties.testDatabase;
      log('database-schema',{required:db.required,...Object.fromEntries([
        'binVariable','urlVariables','testFlags','createRole','migrationScript','fixtureFrom','urlOnly',
      ].map(key => [key,db.properties[key]?.type]))});
    }
    log('grant',{readOnly:tool.annotations.readOnlyHint,required:tool.inputSchema.required,
      checkId:tool.inputSchema.properties.checkId?.type});
    if (scenario === 'coverage') {
      const options = {command:'npm test',checkId:'execute',caseCoverage:true};
      await run(options);
      const second = await run({...options,testDatabase:{engine:'postgres',major:17,
        portVariable:'PGPORT',urlOnly:true,roles:[],binVariables:['PORTABLE_PG17_BIN','OTHER_PG17_BIN']}});
      return done({message:'Both environments verified',verdict:'PASS',findings:[],checks:[
        {id:'execute',status:'passed',basis:'command',verificationId:second.verification?.id ?? '',
         recheckCommand:'',recheckCwd:'',evidence:'Both cases ran across two environments'},
      ]});
    }
    if (linked || discovery) {
      const correction = prompt.split('\n').flatMap(line => {
        try { return line.startsWith('{') ? [JSON.parse(line)] : []; } catch { return []; }
      }).find(row => row.issue === 'recheck');
      if (!correction) {
        if (discovery) {
          await run({command:discovery,checkId:'execute'});
          await run({command,checkId:'execute'});
        }
        return done({message:'합계 대조 검사 대기',verdict:'BLOCKED',findings:[],checks:[
          {id:'execute',basis:'command',status:'not_run',verificationId:'',recheckCommand:command,
            recheckCwd:linked ?? '',evidence:linked ? '연결 저장소의 합계 대조 테스트가 남았습니다.'
              : command+': reconciles receipt skipped'},
        ]});
      }
      // The negative case requests the same suite in the primary checkout.
      for (const {check,command,cwd} of correction.pending) log('pending',{check,command,cwd});
      const [{check,command:retry,cwd}] = correction.pending;
      const result = await run({command:retry,checkId:check,cwd:scenario === 'wrong-root' ? '.' : cwd,testDatabase});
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
    if (scenario === 'broad') await run({command:'node --test',checkId:'execute'});
    const input = {command:scenario === 'other' ? other : command,checkId:'execute',testDatabase};
    const result = await run(input);
    if (scenario === 'duplicate') await run(input);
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

async function checkDatabase(binRequired) {
  const {execFileSync,spawnSync} = await import('node:child_process');
  const {createHash} = await import('node:crypto');
  const {mkdtempSync,rmSync,statSync,writeFileSync} = await import('node:fs');
  const {isAbsolute,join} = await import('node:path');
  const {PGHOST,PGPORT,PGUSER,PGDATABASE,PGPASSWORD,SAMPLE_TEST_PORT,SAMPLE_PG17_BIN,TMPDIR} = process.env;
  writeFileSync(new URL('../../database',import.meta.url),JSON.stringify({
    port:Number(PGPORT),size:PGPASSWORD.length,digest:createHash('sha256').update(PGPASSWORD).digest('hex'),
    fixtureDir:binRequired ? TMPDIR : undefined,
  }));
  assert.deepEqual([PGHOST,PGUSER,PGDATABASE],['127.0.0.1','postgres','postgres']);
  assert.ok(Number(PGPORT)>1024 && PGPORT === SAMPLE_TEST_PORT && PGPASSWORD);
  assert.ok(!Object.keys(process.env).some(k => /(?:^|_)PG_URL$|_DISPOSABLE$/u.test(k)));
  if (binRequired) assert.ok(isAbsolute(SAMPLE_PG17_BIN));
  else assert.equal(SAMPLE_PG17_BIN,undefined);
  const psql = binRequired ? join(SAMPLE_PG17_BIN,'psql') : 'psql';
  function query(sql,...args) {
    const result = spawnSync(psql,['-XAtqw','-v','ON_ERROR_STOP=1',...args,'-c',sql],{encoding:'utf8',timeout:5000});
    assert.equal(result.status,0);
    return result.stdout.trim();
  }
  const flags = query('SELECT rolsuper, rolcreatedb FROM pg_roles WHERE rolname = current_user');
  assert.equal(flags,'f|t');
  if (binRequired) {
    assert.equal(query('SET ROLE fixture_group; SELECT current_user, session_user; RESET ROLE;'),
      'fixture_group|postgres');
  }
  query('CREATE DATABASE sample_fixture');
  const rows = query(`SELECT current_setting('server_version_num')::int / 10000,
    current_database(), current_user, rolconnlimit, rolsuper FROM pg_roles WHERE rolname = current_user`,
    '-U','fixture_reader','-d','sample_fixture');
  assert.equal(rows,'17|sample_fixture|fixture_reader|1|f');
  query('DROP DATABASE sample_fixture');
  if (!binRequired) return;

  // Run the project's own cluster without inheriting the host's libpq credentials.
  assert.ok(isAbsolute(TMPDIR));
  assert.equal(statSync(TMPDIR).mode & 0o077,0);
  const root = mkdtempSync(join(TMPDIR,'pg-'));
  const data = join(root,'data');
  const pid = join(data,'postmaster.pid');
  const run = (tool,...args) => execFileSync(join(SAMPLE_PG17_BIN,tool),args,{
    cwd:root,encoding:'utf8',timeout:10000,
    env:{PATH:process.env.PATH,HOME:root,TMPDIR:root,LC_ALL:'C'},
  }).trim();
  const local = sql => run('psql','-XAtqw','-v','ON_ERROR_STOP=1','-h',root,'-p','5432',
    '-U','fixture_owner','-d','postgres','-c',sql);
  try {
    run('initdb','-D',data,'-U','fixture_owner','--no-locale','--no-sync',
      '--auth-local=trust','--auth-host=reject');
    run('pg_ctl','-D',data,'-l',join(root,'server.log'),'-w','-t','5','-o',
      '-c listen_addresses= -k "$TMPDIR" -c unix_socket_permissions=0700 -p 5432','start');
    assert.equal(local(`SELECT current_setting('server_version_num')::int / 10000, current_user,
      inet_server_addr() IS NULL, current_setting('listen_addresses') = '', current_setting('data_directory')`),
      '17|fixture_owner|t|t|'+data);
    local('CREATE DATABASE nested_fixture');
    assert.equal(local("SELECT datname FROM pg_database WHERE datname = 'nested_fixture'"),'nested_fixture');
  } finally {
    if (existsSync(pid)) run('pg_ctl','-D',data,'-w','-t','5','-m','fast','stop');
    assert.ok(!existsSync(pid));
    rmSync(root,{recursive:true,force:true});
  }
}

// The npm migration and the subsequent node:test process each connect via the
// generated URL. Keep the credential out of psql arguments and assertion output.
async function checkMigration(urlOnly,migrate) {
  const {spawnSync} = await import('node:child_process');
  const {createHash} = await import('node:crypto');
  const {readFileSync,writeFileSync} = await import('node:fs');
  const {DATABASE_URL,RUN_DB_TESTS,ALLOW_LOCAL_DB} = process.env;
  assert.deepEqual([RUN_DB_TESTS,ALLOW_LOCAL_DB],['1','1']);
  assert.ok(!Object.keys(process.env).some(key => /_PG_URL$|_PG_DISPOSABLE$|^RUN_(PG|POSTGRES|DATABASE)_TESTS$/u.test(key)));
  const url = new URL(DATABASE_URL);
  assert.ok(['postgres:','postgresql:'].includes(url.protocol));
  assert.ok(url.hostname === '127.0.0.1' && Number(url.port)>1024 && url.password);
  const pg = {PGHOST:url.hostname,PGPORT:url.port,PGUSER:decodeURIComponent(url.username),
    PGDATABASE:decodeURIComponent(url.pathname.slice(1)),PGPASSWORD:decodeURIComponent(url.password)};
  if (urlOnly) {
    if (migrate) {
      for (const [key,value] of Object.entries(pg)) assert.ok(process.env[key] === value,key);
    } else assert.deepEqual(Object.keys(process.env).filter(key => key.startsWith('PG')),[]);
    const ci = readFileSync('.github/workflows/ci.yml','utf8');
    const expected = new URL(ci.match(/DATABASE_URL: (\S+)/u)[1]);
    assert.notEqual(url.port,expected.port);
    assert.ok(url.username === expected.username && url.password === expected.password && url.pathname === expected.pathname);
  } else {
    for (const [key,value] of Object.entries(pg)) assert.ok(process.env[key] === value,key);
  }
  const proof = new URL('../../database',import.meta.url);
  const fingerprint = {port:Number(pg.PGPORT),size:pg.PGPASSWORD.length,
    digest:createHash('sha256').update(pg.PGPASSWORD).digest('hex')};
  function query(sql) {
    const result = spawnSync('psql',['-XAtqw','-v','ON_ERROR_STOP=1','-c',sql],{
      encoding:'utf8',timeout:5000,env:migrate ? process.env : {...process.env,...pg},
    });
    assert.equal(result.status,0);
    return result.stdout.trim();
  }
  assert.equal(query(`SELECT current_setting('server_version_num')::int / 10000, rolsuper, rolcreaterole,
    rolreplication, rolbypassrls FROM pg_roles WHERE rolname = current_user`),'17|f|t|f|f');
  if (migrate) {
    assert.equal(process.env.npm_lifecycle_event,'db:migrate');
    assert.equal(readFileSync(new URL('../../attempts',import.meta.url),'utf8'),'x');
    writeFileSync(proof,JSON.stringify(fingerprint),{flag:'wx'});
    query(`CREATE ROLE migration_reader NOLOGIN;
      CREATE TABLE migration_probe AS SELECT pg_postmaster_start_time() AS started, current_user AS actor`);
  } else {
    assert.deepEqual(fingerprint,JSON.parse(readFileSync(proof,'utf8')));
    assert.equal(query(`SELECT started = pg_postmaster_start_time(), actor = current_user, rolsuper, rolcanlogin
      FROM migration_probe CROSS JOIN pg_roles WHERE rolname = 'migration_reader'`),'t|t|f|f');
  }
}

function sample(scenario,testDatabase) {
  let check = '()=>assert.equal(total,2)';
  if (testDatabase?.migrationScript) check = `()=> (${checkMigration.toString()})(${Boolean(testDatabase.urlOnly)},false)`;
  else if (testDatabase) check = `()=> (${checkDatabase.toString()})(${Boolean(testDatabase.binVariable)})`;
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
  const migration = scenario.startsWith('postgres-migration');
  if (migration && first) assert.ok(!Object.keys(process.env).some(k => /^(PG|DATABASE_URL$|RUN_DB_TESTS$|ALLOW_LOCAL_DB$)/u.test(k)));
  const skip = migration ? !process.env.RUN_DB_TESTS
    : scenario.startsWith('postgres') ? !process.env.SAMPLE_TEST_PORT : first || scenario === 'persistent';
  test(name,{skip},${check});
}
`;
}

async function review(t,scenario) {
  const {home,projects,start} = fixture(t);
  const workspace = projects[0].root;
  const coverage = scenario === 'coverage';
  const linked = ['linked','wrong-root'].includes(scenario) ? join(home,'related repo') : undefined;
  const discovery = ['list','postgres-list'].includes(scenario) ? listCommand : undefined;
  const migration = scenario.startsWith('postgres-migration');
  const testDatabase = migration ? {
    engine:'postgres',major:17,portVariable:'PGPORT',roles:[],urlVariables:['DATABASE_URL'],
    testFlags:['RUN_DB_TESTS','ALLOW_LOCAL_DB'],createRole:true,migrationScript:'db:migrate',
    ...(scenario === 'postgres-migration-url' ? {fixtureFrom:'.github/workflows/ci.yml',urlOnly:true} : {}),
  } : scenario.startsWith('postgres') ? {
    engine:'postgres',major:17,portVariable:'SAMPLE_TEST_PORT',
    roles:[{name:'fixture_reader',login:true,connectionLimit:1}],
  } : undefined;
  if (testDatabase && discovery) {
    testDatabase.binVariable = 'SAMPLE_PG17_BIN';
    testDatabase.roles.push({name:'fixture_group',login:false,connectionLimit:2});
  }
  if (discovery || migration || coverage) {
    symlinkSync(execFileSync('which',['npm'],{encoding:'utf8'}).trim(),join(home,'npm'));
    symlinkSync('/bin/sh',join(home,'sh'));
  }
  symlinkSync(execFileSync('which',['git'],{encoding:'utf8'}).trim(),join(home,'git'));
  const git = (cwd,...args) => execFileSync(join(home,'git'),['-c','core.hooksPath=/dev/null',...args],{
    cwd,env:{HOME:home,PATH:home,GIT_CONFIG_NOSYSTEM:'1'},timeout:5000,
  });
  const source = coverage ? `
import {test} from 'node:test';
import assert from 'node:assert/strict';
const active = Boolean(process.env.PORTABLE_PG17_BIN);
test('clean process',{skip:active},()=>assert.equal(process.env.PGHOST,undefined));
test('separate binaries',{skip:!active},async t=>{
  assert.equal(process.env.PORTABLE_PG17_BIN,process.env.OTHER_PG17_BIN);
  assert.equal(process.env.PGHOST,undefined);
  assert.equal(process.env.PGPASSWORD,undefined);
  for (const variant of ['read','filter','report']) {
    await t.test(variant,()=>assert.ok(active));
  }
});
` : sample(linked ? 'ready' : scenario,testDatabase);
  for (const root of [workspace,linked].filter(Boolean)) {
    mkdirSync(join(root,'tests'),{recursive:true});
    writeFileSync(join(root,'ledger.mjs'),'const base = 1;\n'+(root === linked ? 'export const total = base + 1;\n' : ''));
    writeFileSync(join(root,'tests','sample.test.mjs'),source);
    if (['other','broad'].includes(scenario)) writeFileSync(join(root,'tests','other.test.mjs'),source);
    if (discovery || migration || coverage) {
      writeFileSync(join(root,'.npmrc'),'offline=true\nupdate-notifier=false\n');
      const scripts = coverage ? {test:'node --test tests/sample.test.mjs'} : migration ? {'db:migrate':'node tests/migrate.mjs'} : {test:'node tests/list.mjs'};
      writeFileSync(join(root,'package.json'),JSON.stringify({private:true,scripts}));
    }
    if (migration) {
      writeFileSync(join(root,'tests','migrate.mjs'),`
import assert from 'node:assert/strict';
await (${checkMigration.toString()})(${Boolean(testDatabase.urlOnly)},true);
`);
    }
    if (testDatabase?.fixtureFrom) {
      // A literal disposable CI configuration, unique to this temporary repo.
      const user = 'test_'+randomBytes(4).toString('hex');
      const password = 'ephemeral_'+randomBytes(12).toString('hex');
      mkdirSync(join(root,'.github','workflows'),{recursive:true});
      writeFileSync(join(root,testDatabase.fixtureFrom),`jobs:
  checks:
    runs-on: ubuntu-latest
    services:
      postgres:
        image: postgres:17
        env:
          POSTGRES_USER: ${user}
          POSTGRES_PASSWORD: ${password}
          POSTGRES_DB: sample_fixture
    steps:
      - name: Test
        env:
          DATABASE_URL: postgresql://${user}:${password}@127.0.0.1:5432/sample_fixture
        run: ${command}
`);
    }
    if (discovery) {
      writeFileSync(join(root,'tests','list.mjs'),`
import {readdirSync} from 'node:fs';
// The host runs the check of the project itself. That says nothing about the
// skipped test.
if (process.argv[2] !== '--list') process.exit(0);
console.log(JSON.stringify(readdirSync('tests').filter(name => name.endsWith('.test.mjs'))));
`);
    }
    git(root,'init','-q');
    git(root,'add','ledger.mjs','tests',...(discovery || migration || coverage ? ['package.json','.npmrc'] : []),
      ...(testDatabase?.fixtureFrom ? [testDatabase.fixtureFrom] : []));
    git(root,'-c','user.name=Fixture','-c','user.email=test@example.invalid','commit','-qm','fixture');
  }
  symlinkSync(process.execPath,join(home,'node'));
  if (scenario === 'declared') {
    writeFileSync(join(home,'npm'),'#!'+process.execPath+'\n'+`
const fs = require('node:fs');
const when = fs.readFileSync('ledger.mjs','utf8').includes('total') ? 'after' : 'before';
fs.appendFileSync(__dirname+'/gate',process.argv.slice(2).join(' ')+' '+when+'\\n');
`,{mode:0o700});
  }
  const args = JSON.stringify({scenario,command,other,linked,discovery,testDatabase});
  writeFileSync(join(home,'claude'),'#!'+process.execPath+'\n('+provider.toString()+')('+args+');\n',{mode:0o700});
  const {classic} = await start();
  const room = await submit(classic,workspace,home,scenario,linked);
  const rows = file => readFileSync(join(home,file),'utf8').trim().split('\n').map(line => JSON.parse(line));
  const reviews = coverage || scenario === 'mixed' ? 1 : 2;
  assert.deepEqual(rows('calls'),['write',...Array(reviews).fill(['Read,Glob,Grep','dontAsk'])],room.run.error);
  assert.deepEqual(rows('grant'),Array(reviews).fill({readOnly:true,required:['command'],checkId:'string'}));
  assert.deepEqual(room.tasks.map(task => [task.status,task.attempts]),[['done',1]]);
  const results = rows('results');
  // Match the denial at the attempted call, then check only executed commands.
  if (['wrong-root','other','broad'].includes(scenario)) {
    const index = scenario === 'wrong-root' ? 0 : 1;
    assert.deepEqual(results.splice(index,1),[{error:'PERMISSION_REQUIRED'}]);
  }
  assert.deepEqual(results.flatMap(r => r.error ?? []),[]);
  if (scenario === 'duplicate') {
    const cached = results.pop();
    assert.equal(cached.reused,true);
    assert.equal(cached.verification.id,results.at(-1).verification.id);
    assert.equal(cached.verification.complete,true);
    assert.equal(cached.stdout,undefined);
  }
  const passed = Boolean(coverage || discovery || testDatabase || ['declared','linked','recheck','mixed','broad','duplicate'].includes(scenario));
  // The edit is finished either way. Only its proof is missing.
  assert.equal(room.run.status,'done',room.run.error);
  assert.equal(room.run.outcome.state,passed ? 'done' : 'unverified');
  assert.equal(room.run.outcome.code,passed ? null : 'REVIEW_BLOCKED');
  assert.equal(room.messages.some(m => m.runId === room.run.id && m.reviewPassed),passed);
  if (coverage) {
    assert.equal(results.length,2);
    counts(results[0],1,1);
    counts(results[1],4,1);
    for (const result of results) {
      assert.equal(result.verification.complete,false);
      assert.deepEqual(result.verification.skippedFiles,['tests/sample.test.mjs']);
    }
    assert.deepEqual(results.map(r => r.verification.coverage.complete),[false,true]);
    return;
  }
  if (linked) {
    assert.deepEqual(room.effectiveRelatedWorkspaces,[linked]);
    assert.deepEqual(rows('pending'),[{check:'execute',command,cwd:linked}]);
    if (scenario === 'wrong-root') {
      assert.equal(results.length,0);
      assert.ok(!existsSync(join(home,'attempts')),'Neither checkout should have run the suite');
      return;
    }
    assert.equal(readFileSync(join(home,'attempts'),'utf8'),linked);
    assert.deepEqual(results.map(r => [r.command,r.cwd,r.exitCode,r.verification?.complete]),[[command,linked,0,true]]);
    counts(results[0],2,0);
    return;
  }
  if (scenario === 'declared') {
    // The host compares the result with one from before the edit.
    assert.equal(readFileSync(join(home,'gate'),'utf8'),'test before\ntest after\n');
    assert.deepEqual(results.map(r => [r.command,r.exitCode,r.verification?.complete]),[['node --check ledger.mjs',0,true]]);
    return;
  }
  if (discovery) {
    const list = results.shift();
    assert.deepEqual([list.command,list.exitCode,list.discovery],[listCommand,0,true]);
    assert.ok(!Object.hasOwn(list,'verification'));
    // npm can print its script banner before the JSON file list.
    assert.deepEqual(JSON.parse(list.stdout.trim().split('\n').at(-1)),['sample.test.mjs']);
    assert.deepEqual(rows('pending'),[{check:'execute',command}]);
  }
  const launches = scenario === 'other' ? 1 : 2;
  assert.equal(readFileSync(join(home,'attempts'),'utf8'),'x'.repeat(launches));
  assert.deepEqual(results.map(r => [r.command,r.exitCode]),Array(launches).fill([command,0]));
  if (['recheck','broad'].includes(scenario)) assert.deepEqual(results.map(r => r.cwd),[workspace,workspace]);
  const [initial,recheck] = results;
  assert.match(initial.stdout,/ok 2 - reconciles receipt # SKIP/u);
  function counts({verification},passed,skipped) {
    assert.ok(verification?.id);
    assert.deepEqual([verification.passed,verification.skipped,verification.failed],[passed,skipped,0]);
    assert.ok(!JSON.stringify(room).includes(verification.id));
  }
  counts(initial,1,1);
  if (scenario === 'other') return;
  if (scenario === 'empty') assert.match(recheck.stdout,/^# tests 0$/mu);
  else {
    if (scenario === 'persistent') assert.match(recheck.stdout,/ok 2 - reconciles receipt # SKIP/u);
    else if (scenario === 'renamed') assert.match(recheck.stdout,/^ok 2 - checks date$/mu);
    else assert.match(recheck.stdout,/^ok 2 - reconciles receipt$/mu);
    if (scenario === 'persistent') counts(recheck,1,1);
    else counts(recheck,2,0);
    assert.notEqual(initial.verification.id,recheck.verification.id);
  }
  if (testDatabase) {
    assert.deepEqual(rows('database-schema'),Array(reviews).fill({
      required:['engine','major','portVariable','roles'],binVariable:'string',
      urlVariables:'array',testFlags:'array',createRole:'boolean',migrationScript:'string',
      fixtureFrom:'string',urlOnly:'boolean',
    }));
    assert.deepEqual([initial.verification.complete,recheck.verification.complete],[false,true]);
    const {port,fixtureDir} = JSON.parse(readFileSync(join(home,'database'),'utf8'));
    if (testDatabase.binVariable) {
      assert.ok(fixtureDir);
      assert.ok(!existsSync(fixtureDir),'Host should remove the private test TMPDIR');
    }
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
  for (let i=0; i<(scenario.startsWith('postgres') ? 900 : 400); i++) {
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
  'wrong-root':'the primary suite cannot start in place of a pending linked repository test',
  declared:'executes the omitted syntax check once without repeating the independent project gate',
  recheck:'one new read-only review clears a skipped test with explicit project cwd',
  list:'npm test discovery grants no receipt and only the skipped test is rechecked',
  mixed:'same-turn proof clears an initial skip mentioned in passing evidence',
  persistent:'a second zero-exit skip stays blocked without another review',
  other:'another command with the same test names cannot start in place of a skipped test',
  duplicate:'an identical successful correction is reused without another process or writer',
  broad:'a denied full suite leaves the narrow retry available without repeating edits',
  stale:'a passing test cannot validate a report citing the earlier skipped receipt',
  changed:'a green replay on edited sources cannot clear a skip',
  renamed:'a replacement test with the same totals cannot clear a skip',
  empty:'a zero-test suite cannot clear a skip',
})) test('classic recheck: '+description,t => review(t,scenario));

if (process.env.QUORUM_TEST_RECHECK_POSTGRES === '1') {
  test('classic recheck: independent Node environments cover the same skipped cases without exporting PG variables',
    t => review(t,'coverage'));
  test('classic recheck: isolated PostgreSQL 17 enables a skipped check and closes after use',t => review(t,'postgres'));
  test('classic recheck: after npm discovery PostgreSQL 17 supports SET ROLE and a test-managed cluster',
    t => review(t,'postgres-list'));
  test('classic recheck: a project migration creates a role in the private PostgreSQL 17 cluster before retry',
    t => review(t,'postgres-migration'));
  test('classic recheck: a CI fixture supplies only the private PostgreSQL URL and requested flags to migration and retry',
    t => review(t,'postgres-migration-url'));
}
