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

test('idle room responses defer sibling discovery to local settings without changing grants',async t=>{
  const {projects,start}=fixture(t,{groupProjects:true});
  const [{root:workspace},{root:other}]=projects;
  mkdirSync(join(other,'.git'));
  const {classic}=await start();
  const path=await room(classic,workspace);
  const readOnly=await room(classic,other);
  const initial=await classic(path);
  assert.equal(initial.siblingDiscoveryDeferred,true);
  assert.deepEqual(initial.detectedSiblingRepos,[]);
  assert.equal(initial.allowSiblingRepos,false);
  await classic(path+'sibling-repos',{key:null,status:401});
  await classic(readOnly+'sibling-repos',{status:403});
  const preview=await classic(path+'sibling-repos');
  assert.equal(preview.workspace,workspace);
  assert.deepEqual(preview.detectedSiblingRepos,[{name:'workspace 1',path:other}]);
  assert.deepEqual(preview.effectiveRelatedWorkspaces,[]);
  assert.deepEqual((await classic(path)).relatedWorkspaces,[]);
  const settings={name:'Test',workspace,allowSiblingRepos:true};
  await classic(path+'settings',{body:settings});
  const allowed=await classic(path);
  assert.equal(allowed.allowSiblingRepos,true);
  assert.deepEqual(allowed.detectedSiblingRepos,[]);
  assert.deepEqual((await classic(path+'sibling-repos')).effectiveRelatedWorkspaces,[other]);
  rmSync(join(other,'.git'),{recursive:true});
  assert.deepEqual((await classic(path+'sibling-repos')).detectedSiblingRepos,[]);
  await classic(path+'settings',{body:{...settings,allowSiblingRepos:false,relatedWorkspaces:[other]}});
  assert.deepEqual((await classic(path)).effectiveRelatedWorkspaces,[other]);
  assert.deepEqual((await classic(path+'sibling-repos')).effectiveRelatedWorkspaces,[other]);
});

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
  // A secret is named, so that nobody has to guess what stayed out.
  assert.deepEqual(state.leftOut.map(f=>[f.path,f.reason,f.hidden]),[['.env','secret',true]]);
  assert.deepEqual(state.groups,[{reason:'secret',label:'비밀 파일',count:1}]);
  assert.ok(!JSON.stringify(state).includes('must not be committed'));
  const diff=await classic(path+'diff?path=src%2Fone%20file.js');
  assert.equal(diff.kind,'diff');
  assert.ok(diff.content.includes('+// changed'));
  assert.equal((await classic(path+'diff?path=new.txt')).kind,'new');
  assert.equal((await classic(path+'diff?path=.env')).kind,'denied');
  assert.equal((await classic(path+'diff?path=src')).kind,'unavailable');
  await classic(path+'diff?path=other.txt&worktree='+encodeURIComponent(projects[1].root),{status:409});
  // No run changed this file. Going back to the commit would lose the edit.
  const unknown=await classic(path+'restore-file',{body:{path:'src/one file.js'},status:409});
  assert.equal(unknown.code,'UNDO_NO_RECORD');
  assert.ok(unknown.error.includes('src/one file.js'));
  assert.equal(readFileSync(join(root,'src','one file.js'),'utf8'),'// changed\n');
  await classic(path+'restore-file',{body:{path:'.env'},status:403});
  const secret=await classic(path+'git-commit',{body:{message:'Secret',files:['new.txt','.env']},status:409});
  assert.equal(secret.code,'COMMIT_SECRET');
  assert.deepEqual(secret.paths.map(f=>f.path),['.env']);
  assert.ok(secret.error.endsWith('.env'));
  git('restore','src/one file.js');
  const commit=await classic(path+'git-commit',{body:{message:'Add fixture file',files:['new.txt']}});
  assert.equal(commit.committed,true);
  assert.equal(commit.sha,git('rev-parse','--short','HEAD'));
  assert.deepEqual(commit.filesCommitted,['new.txt']);
  assert.equal(git('diff','--cached','--name-only'),'other.txt');
  assert.equal(git('show','--format=','--name-only','HEAD'),'new.txt');
  assert.equal(commit.room.id,path.split('/')[1]);
  const all=await classic(path+'git-commit',{body:{message:'Update fixture text\n\nIn one file'}});
  assert.deepEqual(all.filesCommitted,['other.txt']);
  assert.deepEqual(all.leftOut.map(f=>f.path),['.env']);
  assert.deepEqual(all.room.messages.at(-1).text.split('\n'),[`커밋 ${all.sha} · Update fixture text`,'In one file',`브랜치 ${git('branch','--show-current')} · 파일 1개`,'other.txt','넣지 않은 파일: .env']);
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

// A run that changed other.txt and the source file. `unsaved` holds what the
// user had in a file before it, `touched` whether a tool of the agent wrote it.
function checkpointFixture(t,{unsaved={},touched={}}={}) {
  const f=repository(t);
  const {dir,root,git}=f;
  const hash=value=>createHash('sha256').update(value).digest('hex');
  const store=join(dir,'projects',hash(root));
  const id=randomUUID(), runId=randomUUID(), batch=randomUUID(), taskId=randomUUID();
  const key=hash([git('rev-parse','--verify','HEAD'),git('rev-parse','--abbrev-ref','HEAD'),git('ls-files','--stage','-z','--','.')].join('\n'));
  const files=['other.txt','src/one file.js'];
  const rows=files.map(path=>{
    const name=join(root,path);
    if(path in unsaved)writeFileSync(name,unsaved[path]);
    const mode=statSync(name).mode & 0o777;
    const before={mode,data:readFileSync(name).toString('base64')};
    writeFileSync(name,'changed\n');
    return {path,before,after:{mode,data:readFileSync(name).toString('base64')}};
  });
  const undo=JSON.stringify({key,rows});
  writeFileSync(join(store,'undo-'+id+'.json'),undo,{mode:0o600});
  const checkpoint={id,hash:hash(undo),index:0,batch,skipped:0,changes:files.map(path=>({path,kind:'modify',undone:false,touched:touched[path]}))};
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
  const {classic,address}=await start();
  // Hold the last Git check, made after the request left its connection.
  writeFileSync(wrapper,readFileSync(wrapper,'utf8').replace('exec "',[
    'if [ ! -f "${0%/*}/release" ]; then',
    '  printf ready > "${0%/*}/paused"',
    '  for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30; do',
    '    [ -f "${0%/*}/release" ] && break',
    '    /bin/sleep 0.1',
    '  done',
    'fi',
    'exec "',
  ].join('\n')));
  const controller=new AbortController();
  const response=fetch(new URL('/api/rooms/local/rollback',address),{
    method:'POST',body:JSON.stringify({runId}),signal:controller.signal,
    headers:{'x-quorum-classic':'1','x-quorum-auth':token,'content-type':'application/json'},
  });
  for(let i=0;i<1000 && !existsSync(join(home,'paused'));i++)await wait(10);
  assert.ok(existsSync(join(home,'paused')));
  controller.abort();
  await assert.rejects(response,{name:'AbortError'});
  const busy=await classic('rooms/local/git-commit',{body:{message:'Busy'},status:409});
  assert.equal(busy.code,'BUSY');
  writeFileSync(join(home,'release'),'ok');
  for(let i=0;i<1000 && (await classic('rooms/local')).run.checkpoint;i++)await wait(10);
  assert.equal((await classic('rooms/local')).run.checkpoint,undefined);
  assert.equal(git('status','--porcelain'),'');
});

test('one file goes back to the moment before the run and the diff beside it shows exactly that',async t=>{
  const {root,start,runId,dir}=checkpointFixture(t,{unsaved:{'other.txt':'my unsaved work\n'}});
  const {classic}=await start();
  const path='rooms/local/';
  const diff=await classic(path+'diff?path=other.txt&runId='+runId);
  assert.equal(diff.kind,'diff');
  assert.ok(diff.content.includes('-my unsaved work\n+changed\n'));
  assert.equal(diff.changedSince,false);
  writeFileSync(join(root,'other.txt'),'later edit\n');
  const refused=await classic(path+'restore-file',{body:{path:'other.txt'},status:409});
  assert.equal(refused.code,'UNDO_CONFLICT');
  assert.ok(refused.error.includes('other.txt'));
  assert.equal(readFileSync(join(root,'other.txt'),'utf8'),'later edit\n');
  writeFileSync(join(root,'other.txt'),'changed\n');
  const restored=await classic(path+'restore-file',{body:{path:'other.txt'}});
  assert.equal(restored.restored,true);
  assert.equal(readFileSync(join(root,'other.txt'),'utf8'),'my unsaved work\n');
  // The other file stays as the run left it, and so does the outcome.
  assert.equal(readFileSync(join(root,'src','one file.js'),'utf8'),'changed\n');
  assert.equal(restored.room.run.error,'INTERRUPTED');
  assert.deepEqual(restored.remaining,['src/one file.js']);
  const store=join(dir,'projects',createHash('sha256').update(root).digest('hex'));
  assert.equal(readFileSync(join(store,restored.recoveryCopy,'other.txt'),'utf8'),'changed\n');
});

test('an undo lists its files first, leaves what no tool touched and can be taken back',async t=>{
  const {root,start,runId,batch,files}=checkpointFixture(t,{
    unsaved:{'other.txt':'before\n'},touched:{'src/one file.js':true,'other.txt':false},
  });
  const {classic}=await start();
  const path='rooms/local/';
  const [mine,theirs]=files;
  const list=await classic(path+'rollback?runId='+runId);
  assert.deepEqual(list.files.map(f=>[f.path,f.touched,f.maybeMine,f.changedSince,f.undone]),[
    [mine,false,true,false,false],[theirs,true,false,false,false],
  ]);
  assert.deepEqual([list.files[1].added,list.files[1].removed],[1,2]);
  assert.deepEqual([list.partial,list.moved],[false,false]);
  const unknown=await classic(path+'rollback',{body:{runId,files:['nowhere.js']},status:409});
  assert.equal(unknown.code,'UNDO_NO_RECORD');
  await classic(path+'rollback',{body:{runId,files:[]},status:400});
  const undone=await classic(path+'rollback',{body:{runId}});
  assert.deepEqual([undone.files,undone.remaining,undone.checkpointId],[[theirs],[mine],batch]);
  assert.match(undone.room.messages.at(-1).text,/파일 1개를 .*그대로 두었습니다/u);
  assert.equal(readFileSync(join(root,mine),'utf8'),'changed\n');
  assert.match(readFileSync(join(root,theirs),'utf8'),/^\/\/ before/u);
  assert.equal(undone.room.run.error,'RESTORED');
  // The same button on a second screen says what happened, not that something is busy.
  const twice=await classic(path+'rollback',{body:{runId,files:[theirs]},status:409});
  assert.deepEqual([twice.code,twice.paths],['STALE_RUN',[{path:theirs}]]);
  assert.match(twice.error,/^이미 되돌린 파일입니다\..*one file\.js$/u);
  // What is left may be the user's work and needs an explicit choice.
  const choose=await classic(path+'rollback',{body:{runId},status:409});
  assert.equal(choose.code,'UNDO_CHOOSE');
  assert.deepEqual(choose.paths,[{path:mine}]);
  const redone=await classic(path+'rollback',{body:{runId,redo:true}});
  assert.deepEqual([redone.redone,redone.files],[true,[theirs]]);
  assert.equal(readFileSync(join(root,theirs),'utf8'),'changed\n');
  assert.equal(redone.room.run.error,'INTERRUPTED');
  const again=await classic(path+'rollback',{body:{runId,redo:true},status:409});
  assert.match(again.error,/^이미 이 실행의 결과가 들어 있는 파일입니다\./u);
  await classic(path+'rollback',{body:{runId,files:[mine]}});
  assert.equal(readFileSync(join(root,mine),'utf8'),'before\n');
});

test('staging or a later commit never hides which files a run can give back',async t=>{
  const {root,git,start,runId,files}=checkpointFixture(t);
  git('add','--',...files);
  git('commit','-qm','Later commit of the user');
  const head=git('rev-parse','HEAD');
  const {classic}=await start();
  const list=await classic('rooms/local/rollback?runId='+runId);
  assert.equal(list.moved,true);
  assert.equal(list.files.length,2);
  // The files the user names go back. The commit stays as it is.
  await classic('rooms/local/rollback',{body:{runId,files}});
  assert.equal(git('rev-parse','HEAD'),head);
  assert.equal(readFileSync(join(root,'other.txt'),'utf8'),'base\n');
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

async function receiptProvider({command='shasum -a 256 artifacts/receipt.json',checkId,change,omitId,defer,passEvidence}) {
  const fs = require('node:fs');
  const args = process.argv.slice(2);
  const emit = row => console.log(JSON.stringify(row));
  if (args.join(' ') === 'auth status --json') return emit({loggedIn:true});
  fs.readFileSync(0, 'utf8');
  const flag = key => args[args.indexOf(key) + 1];
  const tools = flag('--tools');
  const done = structured_output => emit({type:'result',structured_output});
  if (tools.includes('Edit')) {
    fs.appendFileSync('other.txt', 'paid\n');
    return done({message:'결제 기록 완료',status:'done',reason:'none',need:''});
  }
  if (defer && !fs.existsSync(__dirname + '/deferred')) {
    fs.writeFileSync(__dirname + '/deferred','');
    return done({message:'파일 해시 검사 대기',verdict:'BLOCKED',findings:[],checks:[
      {id:checkId,status:'not_run',evidence:'해시 확인 전',verificationId:'',recheckCommand:command},
    ]});
  }
  const config = JSON.parse(flag('--mcp-config')).mcpServers.quorum_local;
  const relay = require('node:child_process').spawn(config.command, config.args, {stdio:['pipe','pipe','ignore']});
  const replies = require('node:readline').createInterface({input:relay.stdout})[Symbol.asyncIterator]();
  const send = row => relay.stdin.write(JSON.stringify({jsonrpc:'2.0',...row}) + '\n');
  async function request(id, method, params) {
    send({id,method,params});
    return JSON.parse((await replies.next()).value).result;
  }
  try {
    await request(1, 'initialize', {protocolVersion:'2025-06-18'});
    send({method:'notifications/initialized'});
    const {tools:listed} = await request(2, 'tools/list', {});
    const check = listed.find(tool => tool.name === 'quorum_run_command');
    require('node:assert/strict').equal(check?.annotations.readOnlyHint, true);
    const reply = await request(3, 'tools/call', {name:check.name,arguments:{command,checkId}});
    const result = reply.isError ? {} : JSON.parse(reply.content[0].text);
    // A reviewer can claim PASS even when the host denied or failed the check.
    const passed = passEvidence !== undefined || result.ok;
    const message = passed ? '검증 명령 실행 완료' : '검증 명령 실행 대기';
    const evidence = passEvidence ?? (result.ok && command.startsWith('node --test ') ? command + ' exit 0' : result.stdout || message);
    const observedId = result.ok ? result.verification?.id : '';
    const verificationId = checkId && !omitId ? observedId : undefined;
    const review = {message,verdict:passed ? 'PASS' : 'BLOCKED',findings:[],checks:[
      {id:'execute',status:passed ? 'passed' : 'not_run',evidence,verificationId,recheckCommand:checkId ? '' : undefined},
    ]};
    fs.appendFileSync(__dirname + '/reviews', JSON.stringify({tools,permission:flag('--permission-mode'),reply,review}) + '\n');
    if (change && result.ok) {
      // Let the harness replace the evidence after the digest, before PASS.
      const marker = __dirname + '/change';
      fs.writeFileSync(marker,'');
      while (fs.existsSync(marker)) await require('node:timers/promises').setTimeout(20);
    }
    done(review);
  } finally { relay.stdin.end(); }
}

// The work itself is done. Only the review of it did not pass.
const unproven = run => assert.deepEqual([run.status,run.error,run.outcome.state,run.outcome.code],
  ['done',undefined,'unverified','REVIEW_BLOCKED']);

const receipt = '{"reference":"PRIVATE_RECEIPT_MARKER"}\n';
const changedReceipt = receipt.replace('PRIVATE','CHANGED');
const receiptTask = {mode:'work',text:'@클로 other.txt에 결제 완료를 기록하고 영수증 해시를 확인해 줘.'};

async function receiptReview({start,home,root,git}, options = {}) {
  mkdirSync(join(root,'.git','info'), {recursive:true});
  writeFileSync(join(root,'.git','info','exclude'), '/artifacts/\n');
  mkdirSync(join(root,'artifacts'));
  const file = join(root,'artifacts','receipt.json');
  function provideReceipt() {
    writeFileSync(file, receipt);
    assert.equal(git('check-ignore','artifacts/receipt.json'), 'artifacts/receipt.json');
  }
  writeFileSync(join(home,'claude'), '#!' + process.execPath + '\n(' + receiptProvider.toString() + ')(' + JSON.stringify(options) + ');\n', {mode:0o700});
  const {classic} = await start();
  const settings = {name:'영수증 대조',workspace:root,enabledAgents:['claude']};
  const {id} = await classic('rooms', {body:settings,status:201});
  const path = 'rooms/' + id;
  await classic(path + '/settings', {body:{...settings,allowTestShell:true,nativeConfirmAccess:id}});
  async function run(action, body) {
    const {runId} = await classic(path + '/' + action, {body,status:202});
    const marker = join(home,'change');
    for (let i = 0; i < 250; i++) {
      if (options.change && existsSync(marker)) {
        writeFileSync(file, changedReceipt);
        rmSync(marker);
      }
      const room = await classic(path);
      if (room.run?.id === runId && !['running','stopping'].includes(room.run.status)) return room;
      await wait(40);
    }
    assert.fail('Timed out waiting for receipt review');
  }
  const reviews = () => readFileSync(join(home,'reviews'), 'utf8').trim().split('\n').map(line => JSON.parse(line));
  return {run,provideReceipt,reviews};
}

test('classic /work retries only read-only review and hashes ignored evidence with shasum', async t => {
  const repo = repository(t);
  const {run,provideReceipt,reviews} = await receiptReview(repo);
  const held = await run('message', receiptTask);
  unproven(held.run);
  assert.equal(held.tasks[0].status, 'done');
  const failure = held.messages.findLast(m => m.runId === held.run.id && m.failure?.retryable && !m.taskId);
  assert.ok(failure);
  provideReceipt();
  const done = await run('retry-message', {messageId:failure.id});
  const rows = reviews();
  assert.deepEqual(rows.map(r => [r.tools,r.permission]), Array(2).fill(['Read,Glob,Grep','dontAsk']));
  assert.equal(rows[0].reply.isError, true);
  const {reply} = rows[1];
  assert.doesNotMatch(JSON.stringify([reply,done]), /PRIVATE_RECEIPT_MARKER/);
  assert.ok(!reply.isError, reply.content[0].text);
  const result = JSON.parse(reply.content[0].text);
  assert.equal(result.ok, true);
  assert.equal(result.exitCode, 0);
  assert.equal(result.stdout, createHash('sha256').update(receipt).digest('hex') + '  artifacts/receipt.json\n');
  assert.equal(done.run.status, 'done', done.run.error);
  assert.ok(done.messages.some(m => m.runId === done.run.id && m.reviewPassed));
  assert.deepEqual(done.tasks.map(t => [t.id,t.status,t.attempts]), [[held.tasks[0].id,'done',1]]);
  assert.equal(readFileSync(join(repo.root,'other.txt'), 'utf8'), 'base\npaid\n');
});

function trackExternalLink({root,home,git}) {
  symlinkSync(home,join(root,'shared'));
  git('add','--','shared');
  git('commit','-qm','Reference outside the checkout');
}

test('classic /work rechecks an outstanding file digest without reusing a checkout or a prior pass', async t => {
  const repo = repository(t);
  trackExternalLink(repo);
  const {run,provideReceipt,reviews} = await receiptReview(repo,{checkId:'execute',defer:true});
  provideReceipt();
  const room = await run('message',receiptTask);
  assert.ok(existsSync(join(repo.home,'deferred')));
  assert.equal(room.run.status,'done',room.run.error);
  assert.deepEqual(room.tasks.map(t => [t.status,t.attempts]),[['done',1]]);
  const rows = reviews();
  assert.equal(rows.length,1);
  assert.equal(JSON.parse(rows[0].reply.content[0].text).verification.complete,true);
  assert.ok(room.messages.some(m => m.runId === room.run.id && m.reviewPassed));
});

test('classic /work checks an unlabelled file observation again before PASS', async t => {
  const {run,provideReceipt,reviews} = await receiptReview(repository(t),{change:true});
  provideReceipt();
  const room = await run('message',receiptTask);
  const result = JSON.parse(reviews()[0].reply.content[0].text);
  assert.equal(result.ok,true);
  assert.equal(result.verification,undefined);
  assert.equal(result._testExecution,undefined);
  unproven(room.run);
});

for (const [description, {externalLink,command='shasum -a 256 artifacts/receipt.json',blocked=false,...options}] of [
  ['accepts a file digest despite an unrelated tracked external link',
    {externalLink:true}],
  ['accepts a verified digest on the first review despite an unrelated skip in the evidence',
    {passEvidence:'unrelated workflow skipped, install success'}],
  ['accepts a verified digest on the first review despite a hypothetical failure in Korean',
    {passEvidence:'해시가 다르면 실패.'}],
  ['rejects blank evidence even with a verified digest',
    {passEvidence:'   ',blocked:true}],
  ['rejects a digest after ignored evidence changes before PASS',
    {externalLink:true,change:true,passEvidence:'Receipt SHA-256 verified successfully.'}],
  ['rejects changed ignored evidence even without verificationId',
    {command:'sha256sum -- artifacts/receipt.json',change:true,omitId:true}],
]) {
  test('classic /work with checkId ' + description, async t => {
    const repo = repository(t);
    if (externalLink) trackExternalLink(repo);
    const {run,provideReceipt,reviews} = await receiptReview(repo,{command,checkId:'execute',...options});
    provideReceipt();
    const room = await run('message',receiptTask);
    const rows = reviews();
    assert.doesNotMatch(JSON.stringify([rows,room]), /(?:PRIVATE|CHANGED)_RECEIPT_MARKER/);
    assert.deepEqual(rows.map(r => [r.tools,r.permission]), [['Read,Glob,Grep','dontAsk']]);
    const [{reply,review}] = rows;
    const [{verificationId,evidence,status}] = review.checks;
    assert.deepEqual([review.verdict,status],['PASS','passed']);
    assert.ok(!reply.isError, reply.content[0].text);
    const result = JSON.parse(reply.content[0].text);
    assert.deepEqual([result.command,result.ok,result.exitCode],[command,true,0]);
    assert.equal(result.stdout, createHash('sha256').update(receipt).digest('hex') + '  artifacts/receipt.json\n');
    assert.equal(evidence,options.passEvidence ?? result.stdout);
    assert.equal(result.verification?.complete,true,result.verification?.reason);
    assert.ok(result.verification.id);
    assert.equal(verificationId,options.omitId ? undefined : result.verification.id);
    assert.ok(!JSON.stringify(room).includes(result.verification.id));
    if (options.change) {
      assert.equal(readFileSync(join(repo.root,'artifacts','receipt.json'),'utf8'),changedReceipt);
    }
    const rejected = options.change || blocked;
    if (rejected) unproven(room.run);
    else assert.equal(room.run.outcome.state,'done',room.run.error);
    assert.equal(room.messages.some(m => m.runId === room.run.id && m.reviewPassed),!rejected);
    assert.deepEqual(room.tasks.map(t => [t.status,t.attempts]),[['done',1]]);
    assert.equal(readFileSync(join(repo.root,'other.txt'),'utf8'),'base\npaid\n');
  });
}

for (const [description, command, denied] of [
  ['a denied digest of a missing receipt','shasum -a 256 artifacts/receipt.json',true],
  ['a failing syntax check','node --check receipt.mjs',false],
]) {
  test('classic /work with checkId rejects a claimed pass after ' + description, async t => {
    const repo = repository(t);
    if (!denied) {
      symlinkSync(process.execPath,join(repo.home,'node'));
      writeFileSync(join(repo.root,'receipt.mjs'),'export const receipt = ;\n');
    }
    const passEvidence = command + ' passed successfully';
    const {run,reviews} = await receiptReview(repo,{command,checkId:'execute',passEvidence});
    const room = await run('message',denied ? receiptTask : {
      mode:'work',text:'@클로 other.txt에 결제 완료를 기록하고 receipt.mjs 문법을 검사해 줘.',
    });
    const rows = reviews();
    assert.ok(rows.length === 1 || rows.length === 2);
    for (const {tools,permission,reply,review} of rows) {
      assert.deepEqual([tools,permission],['Read,Glob,Grep','dontAsk']);
      assert.equal(review.verdict,'PASS');
      assert.deepEqual(review.checks,[{id:'execute',status:'passed',evidence:passEvidence,verificationId:'',recheckCommand:''}]);
      if (denied) {
        assert.equal(reply.isError,true);
        assert.equal(reply.content[0].text,'PERMISSION_REQUIRED');
      } else {
        assert.ok(!reply.isError,reply.content[0].text);
        const result = JSON.parse(reply.content[0].text);
        assert.deepEqual([result.command,result.ok,result.exitCode],[command,false,1]);
        assert.equal(result.verification?.complete,false);
        assert.equal(result.verification.reason,'CHECK_FAILED');
      }
    }
    if (denied) unproven(room.run);
    else {
      // The host saw the command fail, whatever the reviewer says about it.
      const {state,cause,code,open} = room.run.outcome;
      assert.deepEqual([room.run.status,state,cause,code],['blocked','needs_fix','check_failed','REVIEW_BLOCKED']);
      assert.deepEqual(open.map(item => [item.id,item.command]),[['execute',command]]);
      assert.equal(room.run.outcome.actions[0].id,'fix_findings');
    }
    assert.ok(!room.messages.some(m => m.runId === room.run.id && m.reviewPassed));
    assert.deepEqual(room.tasks.map(t => [t.status,t.attempts]),[['done',1]]);
    assert.equal(readFileSync(join(repo.root,'other.txt'),'utf8'),'base\npaid\n');
  });
}

test('classic /work keeps the tracked external link guard for a passing test suite', async t => {
  const repo = repository(t);
  trackExternalLink(repo);
  symlinkSync(process.execPath,join(repo.home,'node'));
  writeFileSync(join(repo.root,'receipt.test.mjs'),[
    "import test from 'node:test';",
    "import assert from 'node:assert/strict';",
    "import {readFileSync} from 'node:fs';",
    "test('receipt',()=>assert.equal(readFileSync('other.txt','utf8'),'base\\npaid\\n'));",
  ].join('\n'));
  const command = 'node --test receipt.test.mjs';
  const {run,reviews} = await receiptReview(repo,{command,checkId:'execute'});
  const room = await run('message',{mode:'work',text:'@클로 other.txt에 결제 완료를 기록하고 영수증 테스트를 실행해 줘.'});
  const [{reply}] = reviews();
  assert.ok(!reply.isError,reply.content[0].text);
  const result = JSON.parse(reply.content[0].text);
  assert.deepEqual([result.command,result.ok,result.exitCode,result.verification?.passed],[command,true,0,1]);
  assert.equal(result.verification.complete,false);
  assert.equal(result.verification.reason,'SOURCE_NOT_STABLE');
  unproven(room.run);
  assert.ok(!room.messages.some(m => m.runId === room.run.id && m.reviewPassed));
});

// Only the writer uses the installed host's GitHub relay.
async function githubWriter({autoMode,repo,branch,head,baseSha,mergeSha,deny,denyMerge,hookBlocked,conclusion,pushOnly}) {
  const assert=require('node:assert/strict'), fs=require('node:fs');
  const args=process.argv.slice(2);
  if(args.join(' ')==='auth status --json')return console.log('{"loggedIn":true}');
  const prompt=fs.readFileSync(0,'utf8'), flag=key=>args[args.indexOf(key)+1];
  const done=structured_output=>console.log(JSON.stringify({type:'result',structured_output}));
  assert.ok(!process.env.GH_TOKEN && !process.env.GITHUB_TOKEN);
  assert.equal(process.env.GH_CONFIG_DIR,'/dev/null');
  const schema=args.includes('--json-schema')&&JSON.parse(flag('--json-schema'));
  const actions=schema?.properties?.action?.enum;
  const stage=actions ? (actions.includes('decline')?'confirm':'decide') : (args.includes('bypassPermissions')?'write':'review');
  fs.appendFileSync(__dirname+'/stages',stage+'\n');
  if(!args.includes('bypassPermissions')){
    assert.equal(flag('--permission-mode'),'dontAsk');
    assert.equal(flag('--tools'),stage==='confirm'?'':'Read,Glob,Grep');
    assert.doesNotMatch(prompt,/quorum_github/);
    if(stage==='confirm'){
      assert.deepEqual(actions,['direct','decline']);
      assert.deepEqual(JSON.parse(flag('--mcp-config')).mcpServers,{});
      assert.ok(!args.includes('--resume'));
      assert.doesNotMatch(prompt,/푸시, 배포는 실행하지 마세요/u);
      const github=pushOnly?'push':'merge';
      assert.ok(schema.properties.github.enum.includes(github));
      return done({action:'direct',github});
    }
    if(stage==='decide'){
      assert.deepEqual(actions,['direct','ask']);
      assert.match(prompt,/\bdirect\b/u);
      assert.match(prompt,/"mayEdit":true/u);
      assert.doesNotMatch(prompt,/푸시, 배포는 실행하지 마세요/u);
      // The coordinator's wording must not expand a push-only request.
      return done({action:'direct',write:true,tasks:[],message:'요청한 PR 제출과 병합을 진행합니다.'});
    }
    return done({message:'검사 완료',verdict:'PASS',checks:[{id:'execute',status:'passed',evidence:'other.txt:1'}]});
  }
  assert.match(prompt,/quorum_github/);
  if(pushOnly)assert.doesNotMatch(prompt,/요청한 PR 제출과 병합을 진행합니다/u);
  else {
    assert.match(prompt,/mergePlan/);
    assert.match(prompt,/in_tool/);
    assert.doesNotMatch(prompt,/별도 병합 승인을 받으세요/u);
  }
  const config=JSON.parse(args[args.indexOf('--mcp-config')+1]).mcpServers.quorum_local;
  const relay=require('node:child_process').spawn(config.command,config.args,{stdio:['pipe','pipe','ignore']});
  const replies=require('node:readline').createInterface({input:relay.stdout})[Symbol.asyncIterator]();
  let id=0;
  async function request(method,params={}){
    relay.stdin.write(JSON.stringify({jsonrpc:'2.0',id:++id,method,params})+'\n');
    const line=(await replies.next()).value;
    assert.doesNotMatch(line,/mock-credential|ambient-only/);
    return JSON.parse(line).result;
  }
  async function call(input,fail=false){
    const result=await request('tools/call',{name:'quorum_github',arguments:input});
    assert.equal(!!result.isError,fail,input.action+' '+result.content[0].text);
    return fail?result.content[0].text:JSON.parse(result.content[0].text);
  }
  try{
    await request('initialize',{protocolVersion:'2025-06-18'});
    relay.stdin.write('{"jsonrpc":"2.0","method":"notifications/initialized"}\n');
    const tool=(await request('tools/list')).tools.find(t=>t.name==='quorum_github');
    assert.equal(tool.inputSchema.additionalProperties,false);
    assert.match(tool.description,/mergePlan/);
    await call({action:'status',repo:'fixture/other'},true);
    const status=await call({action:'status'});
    assert.deepEqual([status.repo,status.defaultBranch,status.head],[repo,'main',baseSha]);
    const fetched=await call({action:'fetch',branch:'main',head:status.head});
    assert.deepEqual([fetched.fetched,fetched.head],[true,baseSha]);
    const topic={branch,head,base:'main'};
    const merge={action:'merge',...topic,pr:42,verification:'node --test passed, 3 tests on '+head};
    await call(merge,true);
    const publish={action:'publish',...topic,title:'Fixture',body:'Test changes',draft:false};
    if(pushOnly){
      assert.ok(tool.inputSchema.properties.action.enum.includes('push'));
      assert.equal(await call(publish,true),'PERMISSION_REQUIRED');
      const push={action:'push',...topic};
      assert.equal(await call({...push,title:'Fixture'},true),'INVALID_INPUT');
      assert.equal(await call({action:'push',branch,head},true),'INVALID_INPUT');
      assert.deepEqual(await call(push),{repo,...topic,pushed:true});
      assert.equal(await call(push,true),'PERMISSION_REQUIRED');
      assert.equal(await call(merge,true),'PERMISSION_REQUIRED');
      return done({message:'브랜치 전송 완료',status:'done',reason:'none',need:''});
    }
    const pr=await call(publish,deny||hookBlocked);
    if(deny||hookBlocked){
      await call(publish,true);
      return done({message:deny?'사용자가 게시를 거절했습니다.':'푸시 전 검사 실패',status:'blocked',reason:deny?'permission':'tool',need:''});
    }
    assert.deepEqual([pr.number,pr.pushed,pr.created,pr.head],[42,true,true,head]);
    assert.equal((await call(publish)).number,pr.number);
    await call({...merge,pr:43},true);
    if(conclusion!==null){
      // A failed Actions run blocks the merge even if the rollup is green.
      const failed=await call({action:'status',pr:pr.number});
      assert.equal(failed.mergePlan,undefined);
      assert.equal(await call(merge,true),'GH_MERGE_BLOCKED');
      fs.writeFileSync(__dirname+'/rerun','');
    }
    const updated=await call({action:'status',pr:pr.number});
    if(conclusion===null){
      assert.deepEqual(updated.pr.runs,[]);
      assert.deepEqual(updated.pr.statusCheckRollup,[]);
    }else assert.equal(updated.pr.runs[0].conclusion,conclusion);
    const fallback=conclusion!=='success';
    assert.deepEqual(updated.mergePlan,{
      action:'merge',verification:fallback?'equivalent_local':'remote',
      approval:fallback||!autoMode?'in_tool':'delegated',
    });
    if(denyMerge){
      assert.equal(await call(merge,true),'PERMISSION_REQUIRED');
      assert.equal((await call({action:'status',pr:pr.number})).mergePlan,undefined);
      assert.equal(await call(merge,true),'PERMISSION_REQUIRED');
      return done({message:'병합 거절',status:'blocked',reason:'permission',need:''});
    }
    const result=await call({...merge,pr:pr.number});
    assert.deepEqual([result.merged,result.sha],[true,mergeSha]);
    assert.equal(result.startupFailures,conclusion==='startup_failure'?1:0);
    done({message:'병합 완료',status:'done',reason:'none',need:''});
  }finally{relay.stdin.end();}
}

for(const scenario of ['deny publish','pre-push rejected','success','startup_failure']){
  test('direct /work GitHub delivery · '+scenario,{timeout:30000},t=>githubDelivery(t,scenario));
}
for(const scenario of ['success','startup_failure','no remote checks','deny merge','push only']){
  test('auto direct GitHub delivery · '+scenario,{timeout:30000},t=>githubDelivery(t,scenario,'auto'));
}

async function githubDelivery(t,scenario,mode='work'){
  const deny=scenario==='deny publish', denyMerge=scenario==='deny merge', hookBlocked=scenario==='pre-push rejected';
  const blocked=deny||hookBlocked||denyMerge;
  const pushOnly=scenario==='push only';
  const conclusion=scenario==='no remote checks'?null:(scenario==='startup_failure'||denyMerge)?'startup_failure':'success';
  const approvals=mode==='auto' ? (conclusion==='success'?[]:['merge']) : (blocked?['publish']:['publish','merge']);
  const {start,home,root,git}=repository(t,{env:{GH_TOKEN:'ambient-only',GITHUB_TOKEN:'ambient-only'}});
  const repo='fixture/isolated', branch='fiture/local', baseSha=git('rev-parse','HEAD'), mergeSha='c'.repeat(40);
  git('remote','add','origin','https://github.com/'+repo+'.git');
  writeFileSync(join(root,'other.txt'),'tested change\n');
  git('commit','-qam','Local topic');
  const head=git('rev-parse','HEAD');
  const inputs={autoMode:mode==='auto',repo,branch,head,baseSha,mergeSha,deny,denyMerge,hookBlocked,conclusion,pushOnly};
  mkdirSync(join(root,'.git','hooks'),{recursive:true});
  writeFileSync(join(root,'.git','hooks','pre-push'),`#!/bin/sh
test -z "$GH_TOKEN$GITHUB_TOKEN" && test "$*" = 'origin https://github.com/${repo}.git' || exit 70
read -r refs && test "$refs" = 'refs/heads/${branch} ${head} refs/heads/${branch} ${'0'.repeat(40)}' || exit 71
echo hook >> ../writes
exit ${hookBlocked?1:0}
`,{mode:0o700});
  writeFileSync(join(home,'claude'),'#!'+process.execPath+'\n('+githubWriter.toString()+')('+JSON.stringify(inputs)+
    ').catch(error=>{require("node:fs").writeFileSync(__dirname+"/writer-error",error.stack);process.exitCode=1});\n',{mode:0o700});
  const wrapper=join(home,'git'), original=readFileSync(wrapper,'utf8');
  writeFileSync(wrapper,original.replace('#!/bin/sh',`#!/bin/sh
dir="\${0%/*}"
export GIT_ALLOW_PROTOCOL=''
for arg do
  case "$arg" in
    fetch|push|ls-remote)
      test "$GH_TOKEN" = mock-credential || exit 71
      case "$*" in *"https://github.com/${repo}.git"*) ;; *) exit 72;; esac
      case "$arg" in
        fetch) case "$*" in *"refs/heads/main:refs/heads/quorum") exec "$dir/fixture-git" update-ref refs/heads/quorum ${baseSha};; esac;;
        ls-remote) printf 'ref: refs/heads/main\\tHEAD\\n${baseSha}\\tHEAD\\n${baseSha}\\trefs/heads/main\\n'; exit 0;;
        push) case "$*" in *"push --no-force "*" ${head}:refs/heads/${branch}") echo push >> "$dir/writes"; exit 0;; esac;;
      esac
      exit 73;;
  esac
done`));
  const side={full_name:repo};
  const pull={number:42,state:'open',draft:false,head:{repo:side,ref:branch,sha:head},base:{repo:side,ref:'main',sha:baseSha}};
  const check={name:'CI',status:'COMPLETED',conclusion:'SUCCESS',detailsUrl:'https://github.com/'+repo+'/actions/runs/1'};
  const contexts={pageInfo:{hasNextPage:false},nodes:conclusion==='success'?[check]:[{context:'Preview',state:'SUCCESS',targetUrl:null}]};
  const actions=(result,run_attempt)=>{
    const workflow_runs=conclusion===null?[]:[{
      id:1,workflow_id:22,event:'pull_request',run_number:55,run_attempt,head_branch:branch,head_sha:head,status:'completed',conclusion:result,
    }];
    return JSON.stringify({total_count:workflow_runs.length,workflow_runs});
  };
  const pullRequest={number:42,state:'OPEN',isDraft:false,isCrossRepository:false,mergeable:'MERGEABLE',mergeStateStatus:'CLEAN',
    headRefName:branch,headRefOid:head,baseRefName:'main',baseRefOid:baseSha,mergeCommit:null,reviewDecision:'APPROVED',
    commits:{nodes:[{commit:{oid:head,statusCheckRollup:conclusion===null?null:{contexts}}}]}};
  writeFileSync(join(home,'gh'),`#!/bin/sh
dir="\${0%/*}"
if test "$*" = 'auth token --hostname github.com -u room-writer'; then
  test -z "$GH_TOKEN$GITHUB_TOKEN" || exit 70
  echo mock-credential; exit 0
fi
test "$GH_TOKEN:$GH_HOST" = mock-credential:github.com || exit 71
case "$*" in
  "api repos/${repo}") echo '{"full_name":"${repo}","default_branch":"main"}';;
  "api repos/${repo}/branches/main") echo '{"name":"main","protected":true,"commit":{"sha":"${baseSha}"}}';;
  "api repos/${repo}/pulls --method GET -f state=open -f head=fixture:${branch}") echo head >> "$dir/pr-checks"; echo '[]';;
  "api repos/${repo}/pulls --method GET -f state=open -f base=${branch}") echo base >> "$dir/pr-checks"; echo '[]';;
  "api repos/${repo}/pulls --method POST -f head=${branch} -f base=main -f title=Fixture -f body=Test changes -F draft=false")
    echo create >> "$dir/writes"; echo '${JSON.stringify(pull)}';;
  "api graphql "*"number=42"*) echo '${JSON.stringify({data:{repository:{nameWithOwner:repo,pullRequest}}})}';;
  "api repos/${repo}/actions/runs?head_sha=${head}&per_page=100")
    if test -f "$dir/rerun"; then echo '${actions(conclusion,2)}'; else echo '${actions('failure',1)}'; fi;;
  "api repos/${repo}/pulls/42/merge --method PUT -f sha=${head} -f merge_method=merge")
    echo merge >> "$dir/writes"; echo '{"merged":true,"sha":"${mergeSha}","message":"Merged"}';;
  *) exit 72;;
esac\n`,{mode:0o700});
  const {classic}=await start();
  const settings={name:'GitHub',workspace:root,ghAccount:'room-writer',enabledAgents:['claude']};
  const {id}=await classic('rooms',{body:settings,status:201}), path='rooms/'+id;
  await classic(path+'/settings',{body:{...settings,fullAccess:true,nativeConfirmAccess:id}});
  const text=pushOnly?'main을 가져와 fiture/local 브랜치만 푸시해 줘. PR 생성과 병합은 하지 마.':
    (mode==='auto'?'':'@클로 ')+'main을 가져와 fiture/local PR을 올리고 검사 통과 후 병합해 줘.'+
    (conclusion==='success'?'':' 원격 검사가 시작되지 않으면 동등한 로컬 검사 통과 후 일반 병합해 줘.');
  const {runId}=await classic(path+'/message',{body:{mode,text},status:202});
  const writes=()=>existsSync(join(home,'writes'))?readFileSync(join(home,'writes'),'utf8'):'';
  const seen=new Set();
  for(let i=0;i<400;i++){
    const room=await classic(path);
    assert.equal(room.run.id,runId);
    assert.doesNotMatch(JSON.stringify(room),/mock-credential|ambient-only/);
    if(existsSync(join(home,'writer-error')))assert.fail(readFileSync(join(home,'writer-error'),'utf8'));
    const card=room.run.mcpPermissions?.[0];
    if(card&&!seen.has(card.id)){
      assert.equal(card.server,'GitHub');
      assert.equal(card.rememberable,false);
      assert.ok(seen.size<approvals.length,card.tool);
      const merge=approvals[seen.size]==='merge';
      const expected=['room-writer',repo,branch,'main',head,...(merge?['#42',baseSha,'node --test']:['Fixture'])];
      assert.ok(expected.every(value=>card.tool.includes(value)),card.tool);
      if(merge&&conclusion==='startup_failure')assert.match(card.tool,/startup_failure/);
      if(merge&&conclusion===null)assert.match(card.tool,/원격 검사 결과 없음/u);
      assert.equal(writes(),merge?'hook\npush\ncreate\n':'');
      seen.add(card.id);
      const body={id:card.id,allow:!deny&&!denyMerge};
      await classic(path+'/mcp-permission',{body:{...body,remember:true},status:400});
      await classic(path+'/mcp-permission',{body});
    }
    if(room.run.status!=='running'){
      assert.equal(room.run.status,blocked?'blocked':'done',room.run.error);
      if(blocked)assert.equal(room.run.error,'TASK_BLOCKED');
      assert.equal(seen.size,approvals.length);
      if(mode==='auto'){
        assert.equal(room.run.action,'direct');
        assert.equal(room.run.requestedMode,'auto');
        assert.equal(readFileSync(join(home,'stages'),'utf8'),blocked?'confirm\ndecide\nwrite\n':'confirm\ndecide\nwrite\nreview\n');
        assert.equal(room.messages.some(m=>m.runId===runId&&m.reviewPassed===true),!blocked);
      }
      if(pushOnly){
        const checks=readFileSync(join(home,'pr-checks'),'utf8').trim().split('\n');
        assert.deepEqual(new Set(checks),new Set(['head','base']));
        assert.equal(writes(),'hook\npush\n');
      }else assert.equal(writes(),deny?'':hookBlocked?'hook\n':denyMerge?'hook\npush\ncreate\n':'hook\npush\ncreate\nmerge\n');
      return;
    }
    await wait(40);
  }
  assert.fail('GitHub delivery did not finish');
}

async function ciFixture(t) {
  const {home,root,git,start}=repository(t,{env:{GIT_ALLOW_PROTOCOL:'',GIT_TERMINAL_PROMPT:'0'}});
  git('remote','add','origin','https://github.com/fixture/isolated.git');
  const headSha=git('rev-parse','HEAD');
  const fail={headSha,headBranch:'fiture/local',event:'push',number:4,attempt:2,status:'completed',
    conclusion:'failure',workflowName:'Unit tests',workflowDatabaseId:11,databaseId:52};
  const view={...fail,jobs:[{databaseId:71,name:'build',status:'completed',conclusion:'failure',
    steps:[{name:'Type check',number:2,status:'completed',conclusion:'failure'}]}]};
  const pass={...fail,workflowName:'Lint',workflowDatabaseId:12,databaseId:53,conclusion:'success'};
  const pr={number:42,headRefName:fail.headBranch,headRefOid:headSha,isCrossRepository:false,mergeStateStatus:'CLEAN'};
  const checks=[{name:'build',workflow:'Unit tests',bucket:'pass'}];
  const save=(name,data)=>writeFileSync(join(home,name+'.json'),JSON.stringify(data));
  save('prs',[pr]);
  save('checks',checks);
  save('view',view);
  writeFileSync(join(home,'gh'),[
    '#!/bin/sh',
    'case "$*" in',
    '  "run list --branch fiture/local --commit '+headSha+' --limit 1000 --json "*" --repo fixture/isolated" | "run list --branch fiture/other --commit '+headSha+' --limit 1000 --json "*" --repo fixture/isolated") /bin/cat "$HOME/runs.json";;',
    '  "pr list --head fiture/local --state open --limit 2 --json "*" --repo fixture/isolated" | "pr list --head fiture/other --state open --limit 2 --json "*" --repo fixture/isolated") /bin/cat "$HOME/prs.json";;',
    '  "pr checks 42 --required --json "*" --repo fixture/isolated")',
    '    if test -f "$HOME/changed.json"; then /bin/mv "$HOME/changed.json" "$HOME/prs.json"; fi',
    '    /bin/cat "$HOME/checks.json";;',
    '  "run view 52 --attempt 2 --json databaseId,attempt,headSha,headBranch,status,conclusion,jobs --repo fixture/isolated") /bin/cat "$HOME/view.json";;',
    '  "run view 52 --attempt 2 --log-failed --repo fixture/isolated")',
    '    if test -f "$HOME/move.json"; then "$HOME/git" remote set-url origin https://github.com/fixture/moved.git || exit 74; fi',
    '    if test -f "$HOME/log.json"; then /bin/cat "$HOME/log.json"; exit 0; fi',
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
  return {classic,root,id,grant,git,fail,pass,pr,checks,save,send,view};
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
    [[pass,{...fail,conclusion:'startup_failure'}],[pr],checks,'incomplete'],
    [[pass,{...fail,conclusion:'action_required'}],[pr],checks,'incomplete'],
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

test('heal-ci gates edits and push on matching failed jobs and steps, independently of log wording',async t=>{
  const {send,save,grant,fail,view}=await ciFixture(t);
  const explicit='/heal-ci --push @클로 CI를 수정해줘';
  const logOnly={...fail,databaseId:54,workflowDatabaseId:14,attempt:1};
  await grant();
  const mixed=await send([fail,logOnly],explicit);
  assert.match(mixed.args,/--permission-mode acceptEdits/);
  assert.doesNotMatch(mixed.args,/bypassPermissions/);
  assert.match(mixed.prompt,/missing package/);
  for(const log of ['Error: failed assertion', '검사를 마치지 못했습니다', '']){
    save('log',log);
    save('view',view);
    assert.match((await send([fail],explicit)).args,/--permission-mode bypassPermissions/);
    save('view',{...view,jobs:[]});
    const noJob=await send([fail],explicit);
    assert.equal(noJob.run.ciStatus,'incomplete');
    assert.equal(noJob.run.write,false);
    assert.equal(noJob.prompt,'');
  }
  save('log','Error: failed assertion');
  for(const changed of [
    {...view,attempt:1},
    {...view,jobs:[{...view.jobs[0],steps:[]}]},
    {...view,jobs:[{...view.jobs[0],conclusion:'action_required'}]},
  ]){
    save('view',changed);
    const result=await send([fail],explicit);
    assert.equal(result.run.ciStatus,'incomplete');
    assert.equal(result.prompt,'');
  }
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
