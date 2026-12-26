// Work that starts without a project. The host names, makes and connects a
// folder, but only after a yes in a window of this Mac. No script can give it,
// and none goes around it: these checks end at the question and go on with a
// folder as the host leaves it. crates/quorum-native/src/projects/fresh/tests.rs
// covers the step between them.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {once} from 'node:events';
import {existsSync, mkdirSync, readFileSync, readdirSync, rmSync, symlinkSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {createInterface} from 'node:readline';
import test from 'node:test';
import {rustBinary} from './rust-binary.mjs';
import {fixture} from './rust-classic-fixture.mjs';
import {studio} from './rust-classic-sessions-fixture.mjs';

const only = {skip:process.platform !== 'darwin' && 'the folder is made on a Mac only'};

// What the first start of the app leaves behind, with a browser signed in.
// Port 0 stands for a host that has no window.
async function installed(t) {
  const f = fixture(t,{env:{PORT:'0'}});
  const browsers = readFileSync(f.auth);
  for (const path of [f.dir,...f.projects.map(project => project.root)]) rmSync(path,{recursive:true});
  const child = spawn(rustBinary('quorum-native'),['host'],{
    cwd:f.home,env:{HOME:f.home,PATH:f.home,PORT:'0',QUORUM_DATA_DIR:f.dir},stdio:['ignore','pipe','inherit'],
  });
  const closed = once(child,'close');
  await Promise.race([once(createInterface({input:child.stdout}),'line',{signal:AbortSignal.timeout(5000)}),closed]);
  child.kill();
  await closed;
  writeFileSync(f.auth,browsers,{mode:0o600});
  return {...f,...await f.start(),place:join(f.home,'Quorum')};
}

test('an empty installation offers a place for a new folder and makes nothing without the owner',only,async t => {
  const {classic, config, home, place} = await installed(t);
  const plan = async name => (await classic('projects/choose',{body:{action:'name',name}})).name;
  const before = [readFileSync(config,'utf8'),readdirSync(home).sort()];
  const {projects} = await classic('projects/list');
  assert.deepEqual(projects.map(project => project.general),[true]);
  for (const [wanted, name] of [
    ['가계부','가계부'],['🛒 장보기','🛒 장보기'],['../x','x'],['.git','git'],['a/b','a b'],['   ','새 프로젝트'],['가'.repeat(300),'가'.repeat(60)],
  ]) assert.equal(await plan(wanted),name);
  // Without a folder an agent only answers.
  const {id} = await classic('rooms',{body:{name:'생각'},status:201});
  await classic('rooms/' + id + '/message',{body:{mode:'work',text:'만들어 줘'},status:400});

  const refused = await classic('projects/choose',{body:{action:'create',name:'가계부'},status:403});
  assert.equal(refused.code,'PROJECT_CONSENT');
  for (const body of [{action:'create',name:'a',workspace:'/tmp'},{action:'create',name:'a',path:'/tmp'}]) {
    await classic('projects/choose',{body,status:400});
  }
  await classic('projects/choose',{key:null,body:{action:'create',name:'a'},status:401});
  assert.deepEqual([readFileSync(config,'utf8'),readdirSync(home).sort()],before);

  mkdirSync(join(place,'가계부'),{recursive:true});
  mkdirSync(join(place,'가계부 2'));
  assert.equal(await plan('가계부'),'가계부 3');
  rmSync(place,{recursive:true});
  symlinkSync(home,place);
  const elsewhere = await classic('projects/choose',{body:{action:'name',name:'가계부'},status:409});
  assert.equal(elsewhere.code,'NEW_FOLDER_PLACE');
  assert.match(elsewhere.error,/Quorum/u);
});

test('a request in a new folder makes its first file, and undoing it takes the file away again',async t => {
  const s = await studio(t,{repository:false,names:['Quorum/가계부','general']});
  rmSync(join(s.root,'shared.txt'));
  s.git('init','-q','--initial-branch=main','--template=');
  s.git('-c','user.name=Quorum','-c','user.email=quorum@localhost','commit','-qm','Initial commit','--allow-empty');
  await s.restart();
  s.job('first',{'index.html':'<h1>가계부</h1>\n'});
  const id = await s.room('가계부');
  const runId = await s.ask(id,'first');
  const view = await s.settled(id,runId);
  assert.equal(view.run.status,'done');
  assert.equal(s.text('index.html'),'<h1>가계부</h1>\n');
  const {files} = await s.api('rooms/' + id + '/rollback?runId=' + runId);
  assert.deepEqual(files.map(file => file.path),['index.html']);
  await s.api('rooms/' + id + '/rollback',{body:{runId,confirmed:true}});
  assert.equal(existsSync(join(s.root,'index.html')),false);
  assert.equal(s.git('status','--porcelain'),'');
});
