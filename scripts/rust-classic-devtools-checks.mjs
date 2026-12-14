// Authenticated requests matching public/app.js, code-ui.js and the terminal
// drawer. Real Git is confined to a disposable HOME. No network publication.
import test from 'node:test';
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {createHash, randomUUID} from 'node:crypto';
import {existsSync, linkSync, mkdirSync, readFileSync, rmSync, statSync, symlinkSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {setTimeout as wait} from 'node:timers/promises';
import {extractLocalPorts} from '../public/preview-ui.js';
import {api, startNativeSession} from '../public/api-client.js';
import {fixture} from './rust-classic-fixture.mjs';

function repository(t, options) {
  const f = fixture(t, options);
  const root = f.projects[0].root;
  const binary = execFileSync('/bin/sh', ['-c', 'command -v git'], {encoding:'utf8'}).trim();
  const git = (...args) => execFileSync(binary, args, {
    cwd:root, env:{HOME:f.home, PATH:f.home, GIT_CONFIG_NOSYSTEM:'1', GIT_TERMINAL_PROMPT:'0', GIT_ALLOW_PROTOCOL:''},
    encoding:'utf8', timeout:5000,
  }).trim();
  symlinkSync(binary, join(f.home,'fixture-git'));
  writeFileSync(join(f.home,'git'), [
    '#!/bin/sh',
    'for arg do case "$arg" in push|fetch|pull|clone) exit 71;; esac; done',
    'exec "${0%/*}/fixture-git" "$@"',
  ].join('\n'), {mode:0o700});
  git('init','-q','--initial-branch=fiture/local');
  git('config','user.name','Quorum fixture');
  git('config','user.email','local@example.invalid');
  mkdirSync(join(root,'src'));
  writeFileSync(join(root,'.gitignore'),'private.js\n');
  writeFileSync(join(root,'src','one file.js'),'// before\nexport function alpha() {}\n');
  writeFileSync(join(root,'other.txt'),'base\n');
  git('add','--','src/one file.js','other.txt','.gitignore');
  git('commit','-qm','Initial fixture');
  return {...f,git,root};
}

async function room(classic, root, name='Test') {
  const created = await classic('rooms',{body:{name,workspace:root},status:201});
  assert.equal(created.workspace,root);
  assert.ok(created.id);
  return 'rooms/'+encodeURIComponent(created.id)+'/';
}

test('classic code panel lists and reads granted files, searches symbols, and checks JSON',async t => {
  const {home,root,start} = repository(t);
  writeFileSync(join(root,'new.js'),'export function beta() {}\n');
  writeFileSync(join(root,'bad.json'),'{"missing":}');
  writeFileSync(join(root,'private.js'),'// ignored\n');
  writeFileSync(join(root,'.env'),'hidden\n');
  writeFileSync(join(root,'private.key'),'hidden\n');
  writeFileSync(join(home,'outside'),'outside\n');
  symlinkSync(join(home,'outside'),join(root,'link.js'));
  linkSync(join(home,'outside'),join(root,'hard.js'));
  const {classic}=await start();
  const path=await room(classic,root);
  await classic(path+'tree',{key:null,status:401});
  const tree=await classic(path+'tree?dir=');
  assert.deepEqual(tree.entries.map(x=>x.name),['src','bad.json','new.js','other.txt']);
  assert.equal(tree.entries[0].kind,'dir');
  const inner=await classic(path+'tree?dir=src');
  assert.equal(inner.entries[0].path,'src/one file.js');
  assert.equal(inner.entries[0].size,Buffer.byteLength('// before\nexport function alpha() {}\n'));
  const file=await classic(path+'file?path=src%2Fone%20file.js&start=2&end=250');
  assert.deepEqual(file.lines,[{num:2,text:'export function alpha() {}'}]);
  assert.equal(file.totalLines,2);
  assert.equal(file.truncated,false);
  const files=await classic(path+'files?q=one+file');
  assert.deepEqual(files.files,['src/one file.js']);
  const matches=await classic(path+'symbols?q=beta');
  assert.deepEqual(matches.matches.map(({path,line,kind,name})=>[path,line,kind,name]),[['new.js',1,'symbol','beta']]);
  for(const file of ['../outside','private.js','private.key','.env','link.js','hard.js','.git/config','src/*']){
    const err=await classic(path+'file?path='+encodeURIComponent(file),{status:403});
    assert.equal(err.code,'SOURCE_UNAVAILABLE');
  }
  const diagnostics=await classic(path+'diagnostics',{body:{}});
  assert.equal(diagnostics.ok,false);
  assert.equal(diagnostics.count,1);
  assert.equal(diagnostics.diagnostics[0].file,'bad.json');
  assert.equal(diagnostics.diagnostics[0].line,1);
});

test('classic Git panel status, literal diff, restore, selected commit and offline draft PR arguments',async t=>{
  const {start,home,root,git,projects}=repository(t);
  writeFileSync(join(root,'src','one file.js'),'// changed\n');
  writeFileSync(join(root,'new.txt'),'added\n');
  writeFileSync(join(root,'other.txt'),'staged\n');
  writeFileSync(join(root,'.env'),'must not be committed\n');
  git('add','--','other.txt');
  const {classic}=await start();
  const path=await room(classic,root);
  const info=await classic(path+'git-info');
  assert.equal(info.isGit,true);
  assert.equal(info.branch,'fiture/local');
  assert.equal(info.head,git('rev-parse','HEAD'));
  assert.match(info.diffHash,/^[0-9a-f]{16}$/u);
  assert.equal(info.worktrees[0].path,root);
  assert.deepEqual([info.dirtyCount,info.stagedCount,info.unstagedCount,info.untrackedCount],[3,1,1,1]);
  const state=await classic(path+'git-workflow');
  assert.equal(state.hasChanges,true);
  assert.equal(state.skippedSensitive,1);
  assert.deepEqual(state.staged,['other.txt']);
  assert.deepEqual(state.unstaged,['src/one file.js']);
  assert.deepEqual(state.untracked,['new.txt']);
  assert.match(state.draft.message,/^Update /u);
  assert.ok(!JSON.stringify(state).includes('.env'));
  const diff=await classic(path+'diff?path=src%2Fone%20file.js');
  assert.equal(diff.kind,'diff');
  assert.ok(diff.content.includes('+// changed'));
  assert.equal((await classic(path+'diff?path=new.txt')).kind,'new');
  assert.equal((await classic(path+'diff?path=.env')).kind,'denied');
  assert.equal((await classic(path+'diff?path=src')).kind,'unavailable');
  await classic(path+'diff?path=other.txt&worktree='+encodeURIComponent(projects[1].root),{status:409});
  await classic(path+'restore-file',{body:{path:'src'},status:403});
  await classic(path+'restore-file',{body:{path:'src/one file.js'}});
  assert.match(readFileSync(join(root,'src','one file.js'),'utf8'),/^\/\/ before/u);
  const commit=await classic(path+'git-commit',{body:{message:'Add fixture file',files:['new.txt']}});
  assert.equal(commit.committed,true);
  assert.equal(commit.sha,git('rev-parse','--short','HEAD'));
  assert.deepEqual(commit.filesCommitted,['new.txt']);
  assert.equal(git('diff','--cached','--name-only'),'other.txt');
  assert.equal(git('show','--format=','--name-only','HEAD'),'new.txt');
  assert.equal(commit.room.id,path.split('/')[1]);
  const all=await classic(path+'git-commit',{body:{message:'Update fixture text'}});
  assert.deepEqual(all.filesCommitted,['other.txt']);
  assert.equal(git('ls-files','.env'),'');
  git('remote','add','origin','https://github.com/fixture/isolated.git');
  writeFileSync(join(home,'gh'),[
    '#!/bin/sh',
    'test "$1 $2" = "pr create" || exit 72',
    'test "$3 $4" = "--repo fixture/isolated" || exit 73',
    'test "$5 $6" = "--head fiture/local" || exit 74',
    'test "${11}" = "--draft" || exit 75',
    'echo https://github.com/fixture/isolated/pull/42',
  ].join('\n'),{mode:0o700});
  const pr=await classic(path+'git-pr',{body:{title:'Fixture draft',body:'Fixture',draft:true,push:false}});
  assert.equal(pr.draft,true);
  assert.equal(pr.url,'https://github.com/fixture/isolated/pull/42');
  await classic(path+'git-pr',{body:{title:'Invalid base',base:'--head',push:false},status:400});
});

test('classic terminal uses explicit confirmation, split streams, room ownership and project grants',async t=>{
  const {projects,start}=fixture(t);
  const {classic,request}=await start();
  const root=projects[0].root;
  const path=await room(classic,root,'Console');
  const other=await room(classic,root,'Other');
  const readonly=await room(classic,projects[1].root,'Reader');
  const command='printf hello; printf problem >&2; exit 7';
  await classic(path+'terminal',{body:{command},status:409});
  await classic(path+'terminal',{body:{command:'cat .env',confirmed:true},status:403});
  const result=await classic(path+'terminal',{body:{command,confirmed:true}});
  assert.equal(result.cwd,root);
  assert.equal(result.command,command);
  assert.deepEqual([result.ok,result.exitCode,result.stdout,result.stderr,result.timedOut],[false,7,'hello','problem',false]);
  assert.ok(result.durationMs>=0);
  for(const action of ['git-commit','git-pr','restore-file','worktree-remove','rollback','terminal']){
    const denied=await classic(readonly+action,{body:{command:'printf failed > marker',confirmed:true},status:403});
    assert.equal(denied.code,'EDIT_DISABLED');
  }
  assert.equal(existsSync(join(projects[1].root,'marker')),false);
  const pending=classic(path+'terminal',{body:{command:'echo http://localhost:3210; /bin/sleep 5',confirmed:true}});
  let jobs=[];
  for(let i=0;i<80;i++){
    jobs=(await classic(path+'daemons')).daemons;
    if(jobs[0]?.logsTail?.length)break;
    await wait(25);
  }
  assert.ok(jobs[0].pid>1);
  const activeVersion=await request('version',{key:null});
  assert.deepEqual([activeVersion.runningRooms,activeVersion.runningTerminals],[0,1]);
  assert.equal((await classic('diagnostics')).keepAwake.activeRuns,1);
  assert.deepEqual(extractLocalPorts(jobs),[3210]);
  assert.deepEqual((await classic(other+'daemons')).daemons,[]);
  const body={id:jobs[0].id};
  await classic(other+'daemons/stop',{body,status:409});
  await classic(path+'git-commit',{body:{message:'Busy'},status:409});
  await classic(path+'daemons/stop',{body});
  assert.equal((await pending).exitCode,130);
  assert.deepEqual((await classic(path+'daemons')).daemons,[]);
  const idleVersion=await request('version',{key:null});
  assert.deepEqual([idleVersion.runningRooms,idleVersion.runningTerminals],[0,0]);
  assert.equal((await classic('diagnostics')).keepAwake.activeRuns,0);
  assert.ok(!JSON.stringify(await classic(path.slice(0,-1))).includes('problem'));
});

test('a selected GitHub account leaves test filters named gh in the isolated shell',async t=>{
  const {home,projects,start}=fixture(t,{env:{
    GH_TOKEN:'ambient-only',GITHUB_TOKEN:'ambient-only',GH_CONFIG_DIR:'/fixture/gh',
  }});
  const root=projects[0].root;
  mkdirSync(join(root,'gh'));
  for(const tool of ['npm','node','pytest','go']){
    writeFileSync(join(home,tool),[
      '#!/bin/sh',
      'test "$GH_CONFIG_DIR:$GH_PROMPT_DISABLED" = "/dev/null:1" || exit 71',
      'test -z "$GH_TOKEN$GITHUB_TOKEN" || exit 72',
      'printf "%s" "$*"',
    ].join('\n'),{mode:0o700});
  }
  writeFileSync(join(home,'gh'),'#!/bin/sh\n: > "$HOME/gh-invoked"\nexit 73\n',{mode:0o700});
  const {classic}=await start();
  const created=await classic('rooms',{body:{name:'Filters',workspace:root,ghAccount:'room-reader'},status:201});
  const run=(command,status=200)=>classic('rooms/'+created.id+'/terminal',{body:{command,confirmed:true},status});
  for(const command of ['npm test -- gh','npm test -- --grep=gh','node --test --test-name-pattern=gh','pytest -k gh','go test -run gh ./...']){
    const result=await run(command);
    assert.equal(result.exitCode,0,command);
    assert.equal(result.stdout,command.slice(command.indexOf(' ')+1));
  }
  assert.equal((await run('cd gh')).exitCode,0);
  for(const command of ['npm exec -- gh pr list','npm test -- gh && gh pr list','go test -exec gh ./...','git grep -O gh pattern','command gh run list','gh auth token']){
    assert.equal((await run(command,403)).code,'TERMINAL_BLOCKED');
  }
  assert.equal(existsSync(join(home,'gh-invoked')),false);
});

test('the shared browser API confirms the exact command and supplies the native grant',async t=>{
  const {projects,start,token}=fixture(t);
  const {classic,address}=await start();
  const root=projects[0].root;
  const path=await room(classic,root);
  const originalFetch=globalThis.fetch;
  const confirm=globalThis.confirm;
  const command='printf approved > marker';
  const requests=[];
  let approved=false;
  t.after(()=>{
    globalThis.fetch=originalFetch;
    if(confirm===undefined)delete globalThis.confirm;
    else globalThis.confirm=confirm;
  });
  globalThis.fetch=(path,options)=>{
    if(path.endsWith('/terminal'))requests.push(JSON.parse(options.body));
    return originalFetch(new URL(path,address),options);
  };
  globalThis.confirm=message=>{
    assert.ok(message.endsWith(command));
    return approved;
  };
  assert.equal(await startNativeSession(token),true);
  await assert.rejects(api('/api/'+path+'terminal',{command}));
  assert.deepEqual(requests,[]);
  assert.equal(existsSync(join(root,'marker')),false);
  approved=true;
  assert.equal((await api('/api/'+path+'terminal',{command})).ok,true);
  assert.deepEqual(requests,[{command,confirmed:true}]);
  assert.equal(readFileSync(join(root,'marker'),'utf8'),'approved');
});

function checkpointFixture(t) {
  const f=repository(t);
  const {dir,root,git}=f;
  const hash=value=>createHash('sha256').update(value).digest('hex');
  const store=join(dir,'projects',hash(root));
  const id=randomUUID(), runId=randomUUID(), batch=randomUUID(), taskId=randomUUID();
  const key=hash([git('rev-parse','--verify','HEAD'),git('rev-parse','--abbrev-ref','HEAD'),git('ls-files','--stage','-z','--','.')].join('\n'));
  const files=['other.txt','src/one file.js'];
  const rows=files.map(path=>{
    const name=join(root,path);
    const mode=statSync(name).mode & 0o777;
    const before={mode,data:readFileSync(name).toString('base64')};
    writeFileSync(name,'changed\n');
    return {path,before,after:{mode,data:readFileSync(name).toString('base64')}};
  });
  const undo=JSON.stringify({key,rows});
  writeFileSync(join(store,'undo-'+id+'.json'),undo,{mode:0o600});
  const checkpoint={id,hash:hash(undo),index:0,batch,skipped:0,changes:files.map(path=>({path,kind:'modify',undone:false}))};
  const data={version:1,nativeProject:root,rooms:[{
    id:'local',name:'Local',workspace:root,messages:[],tasks:[{id:taskId,messages:[],title:'Work',agent:'codex',status:'stopped'}],
    nativeRun:{classic:true,id:runId,batch,mode:'work',status:'stopped',error:'INTERRUPTED',
      steps:[{taskId,role:'work',agent:'codex',status:'stopped',title:'Work'}]},
    nativeCheckpoints:[checkpoint],
    artifacts:[{id:'report',title:'Check',kind:'verify',content:'ok',token:'hidden'}],
  }]};
  writeFileSync(join(store,'native-rooms.json'),JSON.stringify({...data,checksum:hash(JSON.stringify(data))}));
  return {...f, runId, batch, taskId, files};
}

test('checkpoint rollback compensates previous files on conflict and only restores the approved step',async t=>{
  const {root,git,start,runId,batch,taskId,files}=checkpointFixture(t);
  const {classic}=await start();
  const path='rooms/local/';
  const r=await classic('rooms/local');
  assert.equal(r.run.checkpoint.id,batch);
  assert.equal(r.run.resumePoint.taskId,taskId);
  const unconfirmed=await classic(path+'restore-step',{body:{runId,taskId},status:409});
  assert.equal(unconfirmed.code,'CONFIRM_REQUIRED');
  const second=join(root,files[1]);
  writeFileSync(second,'independent change\n');
  const conflict=await classic(path+'rollback',{body:{runId},status:409});
  assert.equal(conflict.code,'UNDO_CONFLICT');
  assert.equal(readFileSync(join(root,files[0]),'utf8'),'changed\n');
  assert.equal(readFileSync(second,'utf8'),'independent change\n');
  writeFileSync(second,'changed\n');
  const restored=await classic(path+'restore-step',{body:{runId,taskId,confirm:true}});
  assert.equal(restored.id,'local');
  assert.equal(restored.run.checkpoint,undefined);
  assert.equal(git('status','--porcelain'),'');
  await classic(path+'rollback',{body:{runId},status:409});
  assert.deepEqual((await classic(path+'artifacts')).artifacts,[{id:'report',title:'Check',kind:'verify',content:'ok'}]);
  assert.deepEqual((await classic(path+'artifacts/delete',{body:{id:'report'}})).room.artifacts,[]);
});

test('a disconnected client cannot release the checkout gate mid-rollback',async t=>{
  const {home,root,git,start,runId,token}=checkpointFixture(t);
  const wrapper=join(home,'git');
  // Pause the second file's Git identity check after the first was restored.
  const script=readFileSync(wrapper,'utf8').replace('exec "',[
    'read -r current < other.txt',
    'if [ "$current" = base ]; then',
    '  touchfile="${0%/*}/second-file"',
    '  printf ready > "$touchfile"',
    '  for i in 1 2 3 4 5 6 7 8 9 10; do',
    '    [ -f "${0%/*}/release" ] && break',
    '    /bin/sleep 0.1',
    '  done',
    'fi',
    'exec "',
  ].join('\n'));
  writeFileSync(wrapper,script);
  const {classic,address}=await start();
  const controller=new AbortController();
  const response=fetch(new URL('/api/rooms/local/rollback',address),{
    method:'POST',body:JSON.stringify({runId}),signal:controller.signal,
    headers:{'x-quorum-classic':'1','x-quorum-auth':token,'content-type':'application/json'},
  });
  for(let i=0;i<200 && !existsSync(join(home,'second-file'));i++)await wait(10);
  assert.ok(existsSync(join(home,'second-file')));
  assert.equal(readFileSync(join(root,'other.txt'),'utf8'),'base\n');
  controller.abort();
  await assert.rejects(response,{name:'AbortError'});
  const busy=await classic('rooms/local/git-commit',{body:{message:'Busy'},status:409});
  assert.equal(busy.code,'BUSY');
  writeFileSync(join(home,'release'),'ok');
  for(let i=0;i<200 && (await classic('rooms/local')).run.checkpoint;i++)await wait(10);
  assert.equal((await classic('rooms/local')).run.checkpoint,undefined);
  assert.equal(git('status','--porcelain'),'');
});

test('native code panel opens deep folders and larger files while preserving ignore and link boundaries', async t=>{
  const {home,projects,start}=fixture(t);
  const root=projects[0].root;
  const deep='a/b/c/d/e/f/g/h';
  for(const folder of ['empty','private',deep]) mkdirSync(join(root,folder),{recursive:true});
  writeFileSync(join(root,deep,'big.txt'),'x'.repeat(530*1024)+'\r\nsecond\n');
  writeFileSync(join(root,'huge.txt'),'x'.repeat(2*1024*1024+1));
  writeFileSync(join(root,'private','.gitignore'),'*');
  writeFileSync(join(root,'private','ignored.js'),'not visible');
  writeFileSync(join(home,'outside'),'not visible');
  symlinkSync(home,join(root,'link'));
  linkSync(join(home,'outside'),join(root,'hard.js'));
  for(let i=0;i<22;i++) writeFileSync(join(root,'sample'+i+'.cts'),'');
  writeFileSync(join(root,deep,'exports.mts'),Array.from({length:70},(_,i)=>'export function* shared'+i+'() {}').join('\n'));
  const {classic}=await start();
  const path=await room(classic,root);
  assert.deepEqual((await classic(path+'tree?dir=empty')).entries,[]);
  assert.equal((await classic(path+'tree?dir='+deep)).entries[0].name,'big.txt');
  const file=await classic(path+'file?path='+deep+'/big.txt&start=2');
  assert.equal(file.totalLines,2);
  assert.deepEqual(file.lines,[{num:2,text:'second'}]);
  for(const name of ['private/ignored.js','link/outside','hard.js','huge.txt']) {
    await classic(path+'file?path='+name,{status:403});
  }
  for(const dir of ['link','private','%2F','..']) await classic(path+'tree?dir='+dir,{status:403});
  const files=await classic(path+'files?q=sample&limit=20');
  assert.equal(files.files.length,20);
  assert.equal(files.truncated,true);
  const symbols=await classic(path+'symbols?q=shared&limit=65');
  assert.equal(symbols.matches.length,65);
  assert.ok(symbols.matches.every(x=>x.kind==='symbol'));
});

test('native code diagnostics check JS and typed literals without executing config, scripts or tools',async t=>{
  const {home,projects,start}=fixture(t);
  const root=projects[0].root;
  const marker=join(home,'executed');
  for(const bin of ['esbuild','node','npx','tsc']) writeFileSync(join(home,bin),'#!/bin/sh\n: > "'+marker+'"\n',{mode:0o700});
  writeFileSync(join(root,'tsconfig.json'),JSON.stringify({compilerOptions:{plugins:[{name:'test-plugin'}]}}));
  writeFileSync(join(root,'package.json'),JSON.stringify({scripts:{check:'node'}}));
  writeFileSync(join(root,'a.js'),'export const missing = ;');
  writeFileSync(join(root,'b.ts'),'export const value: string = true;\nconst okay: string = "x";');
  writeFileSync(join(root,'c.mts'),"let age: number = 'x';");
  writeFileSync(join(root,'good.js'),'// const broken = ;\nconst re=/[(]/g;\nconst html="const = ;";');
  const {classic}=await start();
  const path=await room(classic,root);
  const d=await classic(path+'diagnostics',{body:{}});
  assert.equal(existsSync(marker),false);
  assert.equal(d.ok,false);
  assert.equal(d.projectTypeChecked,false);
  assert.deepEqual(d.diagnostics.map(x=>[x.file,x.line]).sort(),[['a.js',1],['b.ts',1],['c.mts',1]]);
});

test('project type checks use the exact confirmed local compiler and never install a dependency', async t => {
  const {projects,home,start}=fixture(t);
  for (const {root} of projects) {
    mkdirSync(join(root,'node_modules','.bin'),{recursive:true});
    writeFileSync(join(root,'tsconfig.json'),'{}');
    writeFileSync(join(root,'caller.ts'),'import { id } from "./model"; id("wrong");');
    writeFileSync(join(root,'model.ts'),'export function id(value: number) { return value }');
    writeFileSync(join(root,'node_modules','.bin','tsc'),[
      '#!/bin/sh',
      'test "$1 $2 $3 $4" = "--noEmit --pretty false --listFiles" || exit 70',
      'test "$npm_config_offline" = true || exit 71',
      'printf "%s\\n" "$PWD/caller.ts" "$PWD/model.ts"',
      'echo "caller.ts(1,36): error TS2345: Argument must be a number."',
      'echo "../external.ts(9,2): error TS2345: do not show"',
      'exit 2',
    ].join('\n'), {mode:0o700});
  }
  const outside=join(home,'wrong');
  for(const bin of ['npx','tsc','node','npm'])writeFileSync(join(home,bin),
    '#!/bin/sh\n: > "'+outside+'"\nexit 76\n',{mode:0o700});
  const {classic}=await start();
  const root=projects[0].root;
  const path=await room(classic,root);
  const readonly=await room(classic,projects[1].root);
  const probe=async path=>(await classic(path+'diagnostics',{body:{probeProject:true}})).compiler;
  const compiler=await probe(path);
  assert.equal(compiler.path,'node_modules/.bin/tsc');
  assert.equal(await probe(readonly),null);
  const body={projectCompiler:compiler,confirmed:true};
  await classic(readonly+'diagnostics',{body,status:403});
  await classic(path+'diagnostics',{body:{projectCompiler:compiler},status:409});
  const d=await classic(path+'diagnostics',{body});
  assert.equal(d.tool,'tsc');
  assert.equal(d.projectTypeChecked,true);
  assert.equal(d.ok,false);
  assert.equal(d.checkedFiles,2);
  assert.equal(d.skipped,1);
  assert.equal(d.count,1);
  assert.equal(d.diagnostics[0].file,'caller.ts');
  assert.equal(d.diagnostics[0].column,36);
  assert.ok(!JSON.stringify(d).includes('external.ts'));
  writeFileSync(join(root,'node_modules','.bin','tsc'),'#!/bin/sh\n: > "'+outside+'"\n');
  const refused=await classic(path+'diagnostics',{body,status:409});
  assert.equal(refused.code,'STALE_RUN');
  assert.equal(existsSync(outside),false);
});

test('code search reaches symbols beyond the previous half-megabyte scan window', async t => {
  const {projects,start}=fixture(t);
  const root=projects[0].root;
  writeFileSync(join(root,'large.ts'),'// '+ 'z'.repeat(530*1024)+'\nexport function lastSymbol() {}\n');
  const {classic}=await start();
  const path=await room(classic,root);
  const results=await classic(path+'symbols?q=lastSymbol');
  assert.equal(results.matches[0].name,'lastSymbol');
  assert.equal(results.matches[0].line,2);
});

test('without a room account the mock HTTPS push helper and PR use the same gh config', async t => {
  const {start,home,root,git}=repository(t,{env:{GH_CONFIG_DIR:'/fixture/gh config',GH_TOKEN:'ambient-only'}});
  git('remote','add','origin','https://github.com/fixture/isolated.git');
  const wrapper=join(home,'git');
  const original=readFileSync(wrapper,'utf8');
  const mockPush=[
    '#!/bin/sh',
    'for arg do',
    '  if [ "$arg" = push ]; then',
    '    case "$*" in *"credential.https://github.com.helper=!gh auth git-credential"*) exec gh auth git-credential get;; esac',
    '    exit 75',
    '  fi',
    'done',
  ].join('\n');
  writeFileSync(wrapper,original.replace('#!/bin/sh',mockPush));
  writeFileSync(join(home,'gh'),[
    '#!/bin/sh',
    'test "$GH_CONFIG_DIR" = "/fixture/gh config" && test -z "$GH_TOKEN" || exit 70',
    'case "$*" in',
    '  "auth git-credential get") exit 0;;',
    '  "pr create "*) echo https://github.com/fixture/isolated/pull/42;;',
    '  *) exit 72;;',
    'esac',
  ].join('\n'),{mode:0o700});
  const {classic}=await start();
  const path=await room(classic,root);
  const result=await classic(path+'git-pr',{body:{title:'Mock only',push:true}});
  assert.equal(result.url,'https://github.com/fixture/isolated/pull/42');
  assert.equal(result.pushed,true);
});

test('a chosen GitHub account covers the mock push and default ready PR without changing the active login', async t => {
  const {start,home,root,git}=repository(t);
  git('remote','add','origin','git@github.com:fixture/isolated.git');
  const wrapper=join(home,'git');
  const original=readFileSync(wrapper,'utf8');
  const replacement=[
    'for arg do',
    '  if [ "$arg" = push ]; then',
    '    test "$GH_TOKEN" = mock-credential || exit 74',
    '    case "$*" in *"protocol.ssh.allow=never"*"push --no-force"*"refs/heads/fiture/local:refs/heads/fiture/local") exit 0;; esac',
    '    exit 75',
    '  fi',
    'done',
  ].join('\n');
  // Never pass a push to Git. The original wrapper also blocks all network commands.
  writeFileSync(wrapper,original.replace('#!/bin/sh','#!/bin/sh\n'+replacement));
  writeFileSync(join(home,'gh'),[
    '#!/bin/sh',
    'case "$1 $2" in',
    '  "auth token") test "$6" = example-test || exit 70; echo mock-credential;;',
    '  "pr create") test "$GH_TOKEN" = mock-credential || exit 71; case "$*" in *--draft*) exit 73;; esac; echo https://github.com/fixture/isolated/pull/43;;',
    '  *) exit 72;;',
    'esac',
  ].join('\n'),{mode:0o700});
  const {classic}=await start();
  const created=await classic('rooms',{body:{name:'Fixture',workspace:root,ghAccount:'example-test'},status:201});
  const url='rooms/'+created.id+'/git-pr';
  const result=await classic(url,{body:{title:'Mock only',push:true,base:'main'}});
  assert.equal(result.url,'https://github.com/fixture/isolated/pull/43');
  assert.equal(result.pushed,true);
  assert.equal(result.draft,false);
  assert.ok(!JSON.stringify(result).includes('mock-credential'));
  git('remote','set-url','--push','origin','https://github.com/fixture/wrong.git');
  await classic(url,{body:{title:'Wrong repo',push:true},status:409});
});

async function ciFixture(t) {
  const {home,root,git,start}=repository(t,{env:{GIT_ALLOW_PROTOCOL:'',GIT_TERMINAL_PROMPT:'0'}});
  git('remote','add','origin','https://github.com/fixture/isolated.git');
  const headSha=git('rev-parse','HEAD');
  const fail={headSha,headBranch:'fiture/local',event:'push',number:4,attempt:2,status:'completed',
    conclusion:'failure',workflowName:'Unit tests',workflowDatabaseId:11,databaseId:52};
  const pass={...fail,workflowName:'Lint',workflowDatabaseId:12,databaseId:53,conclusion:'success'};
  const pr={number:42,headRefName:fail.headBranch,headRefOid:headSha,isCrossRepository:false,mergeStateStatus:'CLEAN'};
  const checks=[{name:'build',workflow:'Unit tests',bucket:'pass'}];
  const save=(name,data)=>writeFileSync(join(home,name+'.json'),JSON.stringify(data));
  save('prs',[pr]);
  save('checks',checks);
  writeFileSync(join(home,'gh'),[
    '#!/bin/sh',
    'case "$*" in',
    '  "run list --branch fiture/local --commit '+headSha+' --limit 1000 --json "*" --repo fixture/isolated" | "run list --branch fiture/other --commit '+headSha+' --limit 1000 --json "*" --repo fixture/isolated") /bin/cat "$HOME/runs.json";;',
    '  "pr list --head fiture/local --state open --limit 2 --json "*" --repo fixture/isolated" | "pr list --head fiture/other --state open --limit 2 --json "*" --repo fixture/isolated") /bin/cat "$HOME/prs.json";;',
    '  "pr checks 42 --required --json "*" --repo fixture/isolated")',
    '    if test -f "$HOME/changed.json"; then /bin/mv "$HOME/changed.json" "$HOME/prs.json"; fi',
    '    /bin/cat "$HOME/checks.json";;',
    '  "run view 52 --attempt 2 --json jobs --repo fixture/isolated") echo \'{"jobs":[{"name":"build","conclusion":"failure","steps":[{"name":"Type check","conclusion":"failure"}]}]}\';;',
    '  "run view 52 --attempt 2 --log-failed --repo fixture/isolated")',
    '    if test -f "$HOME/move.json"; then "$HOME/git" remote set-url origin https://github.com/fixture/moved.git || exit 74; fi',
    '    echo "file.ts(3,2): error TS2345: type mismatch"; echo "Error: GH_TOKEN=unsafe-fixture";;',
    '  "run view 54 --attempt 1 --log-failed --repo fixture/isolated") echo "Error: missing package";;',
    '  *) exit 75;;',
    'esac',
  ].join('\n'),{mode:0o700});
  const prompt=join(home,'ci-prompt');
  writeFileSync(join(home,'claude'),[
    '#!/bin/sh',
    'case "$*" in',
    '  *Read,Glob,Grep,Edit,Write*|*bypassPermissions*)',
    '    echo "$*" > "${0%/*}/ci-args"',
    '    /bin/cat > "${0%/*}/ci-prompt"',
    '    printf "%s\\n" \'{"type":"result","result":"Local fix checked\\nHABLYU_RESULT done"}\';;',
    '  *Read,Glob,Grep*)',
    '    /bin/cat >/dev/null',
    '    printf "%s\\n" \'{"type":"result","structured_output":{"message":"검토 결과","verdict":"PASS","checks":[{"id":"execute","status":"passed","evidence":"file.ts:1"}]}}\';;',
    '  *) exit 81;;',
    'esac',
  ].join('\n'),{mode:0o700});
  const {classic}=await start();
  const path=await room(classic,root);
  const id=path.split('/')[1];
  const grant=()=>classic(path+'settings',{body:{name:'Test',workspace:root,fullAccess:true,nativeConfirmAccess:id}});
  const send=async(runs,text='/heal-ci @클로 CI를 확인해줘',expected='done',mode='auto')=>{
    writeFileSync(prompt,'');
    save('runs',runs);
    const {runId}=await classic(path+'message',{body:{mode,text},status:202});
    for(let i=0;i<250;i++){
      const current=await classic(path.slice(0,-1));
      if(current.run?.id===runId && !['running','stopping'].includes(current.run.status)){
        assert.equal(current.run.status,expected,current.run.error);
        const note=current.messages.filter(m=>m.runId===runId).map(m=>m.text).join('\n');
        return {run:current.run,note,prompt:readFileSync(prompt,'utf8'),args:readFileSync(prompt,'utf8') && readFileSync(join(home,'ci-args'),'utf8')};
      }
      await wait(40);
    }
    assert.fail('Timed out waiting for mock CI');
  };
  return {classic,root,id,grant,git,fail,pass,pr,checks,save,send};
}

test('heal-ci checks the exact commit, latest attempts and required PR checks without clearing a dependent room',async t=>{
  const {classic,root,id,send,save,fail,pass,pr,checks}=await ciFixture(t);
  const dependent=await classic('rooms',{body:{name:'Dependent',workspace:root},status:201});
  const board=()=>classic('projects/board?roomId='+dependent.id);
  await classic('projects/coordination',{body:{workspace:root,roomId:dependent.id,prerequisites:[id],
    protectOutputs:true,version:(await board()).coordination.version}});
  const blocked=async()=>{
    const state=(await board()).coordination.states.find(row=>row.id===dependent.id);
    assert.ok(state.blocked);
    const error=await classic('projects/readiness',{body:{workspace:root,roomId:dependent.id},status:409});
    assert.equal(error.code,'PREREQUISITES_BLOCKED');
  };
  await blocked();
  const passed=await send([pass,{...fail,attempt:1},{...fail,conclusion:'success'}]);
  assert.equal(passed.run.ciStatus,'passing');
  assert.match(passed.note,/통과했습니다/);
  assert.equal(passed.prompt,'');
  assert.equal(passed.run.write,false);
  await blocked();
  for(const [runs,prs,required,expected] of [
    [[],[pr],checks,'none'],
    [[{...fail,headSha:'b'.repeat(40)}],[pr],checks,'none'],
    [[pass,{...pass,attempt:3,status:'in_progress',conclusion:''}],[pr],checks,'pending'],
    [[pass,{...fail,conclusion:'cancelled'}],[pr],checks,'incomplete'],
    [[pass],[],checks,'observed'],
    [[pass],[{...pr,headRefOid:'c'.repeat(40)}],checks,'unconfirmed'],
    [[pass],[pr],[],'unconfirmed'],
    [[pass],[{...pr,mergeStateStatus:'BLOCKED'}],checks,'unconfirmed'],
    [[pass],[pr],[...checks,{name:'test',bucket:'pending'}],'pending'],
    [[pass],[pr],[...checks,{name:'test',bucket:'fail'}],'required_failed'],
  ]){
    save('prs',prs);
    save('checks',required);
    const result=await send(runs);
    assert.equal(result.run.ciStatus,expected);
    assert.equal(result.run.write,false);
    assert.equal(result.prompt,'');
    assert.doesNotMatch(result.note,/통과했습니다/);
    await blocked();
  }
  save('checks',checks);
  save('changed',[{...pr,headRefOid:'d'.repeat(40)}]);
  assert.equal((await send([pass])).run.ciStatus,'unconfirmed');
  const mixed=await send([pass,...Array(6).fill(pass),fail,{...fail,databaseId:54,workflowDatabaseId:14,attempt:1}]);
  assert.equal(mixed.run.ciStatus,'failed');
  assert.match(mixed.prompt,/Type check/);
  assert.match(mixed.prompt,/TS2345/);
  assert.match(mixed.prompt,/missing package/);
  assert.doesNotMatch(JSON.stringify(mixed),/unsafe-fixture/);
  assert.doesNotMatch(mixed.note,/통과했습니다/);
  await blocked();
});

test('heal-ci retains an archived pending check when a different branch passes at the same SHA',async t=>{
  const {classic,root,id,send,save,git,pass,pr}=await ciFixture(t);
  const dependent=await classic('rooms',{body:{name:'Dependent',workspace:root},status:201});
  const board=()=>classic('projects/board?roomId='+dependent.id);
  await classic('projects/coordination',{body:{workspace:root,roomId:dependent.id,prerequisites:[id],
    protectOutputs:true,version:(await board()).coordination.version}});
  const readiness=status=>classic('projects/readiness',{body:{workspace:root,roomId:dependent.id},status});
  await send([],'@클로 변경해줘','done','work');
  await readiness(200);
  const pending=await send([{...pass,status:'in_progress',conclusion:''}]);
  assert.equal(pending.run.ciStatus,'pending');
  await readiness(409);
  git('branch','-m','fiture/other');
  save('prs',[{...pr,headRefName:'fiture/other'}]);
  const other=await send([{...pass,headBranch:'fiture/other'}]);
  assert.equal(other.run.ciStatus,'passing');
  assert.notEqual(other.run.ciTarget,pending.run.ciTarget);
  assert.equal((await readiness(409)).code,'PREREQUISITES_BLOCKED');
  git('branch','-m','fiture/local');
  save('prs',[pr]);
  const same=await send([pass]);
  assert.equal(same.run.ciStatus,'passing');
  assert.equal(same.run.ciTarget,pending.run.ciTarget);
  await readiness(200);
});

test('heal-ci only grants an explicit first --push with current access, HEAD and matching origin',async t=>{
  const {send,save,grant,fail,git}=await ciFixture(t);
  const explicit='/heal-ci --push @클로 CI를 수정해줘';
  const deny=result=>{
    assert.match(result.args,/--permission-mode acceptEdits/);
    assert.doesNotMatch(result.args,/bypassPermissions/);
    assert.match(result.prompt,/푸시, 배포는 실행하지 마세요/);
    assert.doesNotMatch(result.prompt,/푸시만 허용|일반 푸시한 뒤/);
  };
  deny(await send([fail],explicit));
  await grant();
  for(const text of ['푸시해도 된다는 승인은 아직 없어. CI만 고쳐','수정 후 푸시해','fix and push changes','예시 --push']){
    deny(await send([fail],'/heal-ci @클로 '+text));
  }
  const approved=await send([fail],explicit);
  assert.match(approved.args,/--permission-mode bypassPermissions/);
  assert.match(approved.prompt,/푸시만 허용/);
  assert.ok(approved.prompt.includes(fail.headSha));
  assert.match(approved.prompt,/fixture\/isolated/);
  git('remote','set-url','--push','origin','https://github.com/fixture/wrong.git');
  deny(await send([fail],explicit));
  git('remote','set-url','--push','origin','https://github.com/fixture/isolated.git');
  save('move',true);
  const moved=await send([fail],explicit,'error');
  assert.equal(moved.run.error,'CI_UNAVAILABLE');
  assert.equal(moved.prompt,'');
  assert.equal(git('rev-parse','HEAD'),fail.headSha);
  assert.equal(git('status','--porcelain'),'');
});

test('rollback requires the confirmed local tip, matches the checkpoint parent and preserves the original history in the reflog',async t=>{
  const {root,git,start,runId,files}=checkpointFixture(t);
  const parent=git('rev-parse','HEAD');
  git('add','--',...files);
  git('commit','-qm','Only checkpoint files');
  const head=git('rev-parse','HEAD');
  const {classic}=await start();
  const path='rooms/local/rollback';
  const info=await classic('rooms/local/git-info');
  assert.equal(info.head,head);
  assert.equal(info.hasChanges,false);
  const blocked=await classic(path,{body:{runId},status:409});
  assert.equal(blocked.code,'UNDO_GIT_CHANGED');
  await classic(path,{body:{runId,confirmedHead:parent},status:409});
  assert.equal(git('rev-parse','HEAD'),head);
  writeFileSync(join(root,'note.txt'),'independent');
  await classic(path,{body:{runId,confirmedHead:head},status:409});
  assert.equal(git('rev-parse','HEAD'),head);
  assert.equal(readFileSync(join(root,'note.txt'),'utf8'),'independent');
  rmSync(join(root,'note.txt'));
  const restored=await classic(path,{body:{runId,confirmedHead:head}});
  assert.equal(restored.rolledBack,true);
  assert.equal(git('rev-parse','HEAD'),parent);
  assert.equal(git('rev-parse','HEAD@{1}'),head);
  assert.equal(git('status','--porcelain'),'');
  assert.equal(readFileSync(join(root,'other.txt'),'utf8'),'base\n');
});

test('commit rollback cannot include an unrelated file or move a branch with a different checkpoint',async t=>{
  const {root,git,start,runId,files}=checkpointFixture(t);
  writeFileSync(join(root,'unrelated.txt'),'untouched');
  git('add','--',...files,'unrelated.txt');
  git('commit','-qm','Also unrelated');
  const head=git('rev-parse','HEAD');
  const {classic}=await start();
  await classic('rooms/local/rollback',{body:{runId,confirmedHead:head},status:409});
  assert.equal(git('rev-parse','HEAD'),head);
  assert.equal(git('status','--porcelain'),'');
  assert.equal(readFileSync(join(root,'unrelated.txt'),'utf8'),'untouched');
});
