// Private copies from the request to the files of the project. Only the
// provider is scripted; Git, permissions, files and room state are real.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {existsSync, readFileSync, rmSync, symlinkSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';

// A request names its job. `<job>.json` holds one set of files per editing
// turn. An editor waits before its first change while `start-<job>` exists,
// and stays busy after it while `hold-<job>` exists.
async function provider() {
  const fs = require('node:fs');
  const args = process.argv.slice(2);
  const emit = row => console.log(JSON.stringify(row));
  if (args.join(' ') === 'auth status --json') return emit({loggedIn:true});
  const flag = name => args.includes(name) && args[args.indexOf(name) + 1];
  const prompt = fs.readFileSync(0,'utf8');
  const job = prompt.match(/job-[a-z]+/gu)?.at(-1).slice(4);
  const fields = JSON.parse(flag('--json-schema') || '{}').properties ?? {};
  const role = (flag('--tools') || '').includes('Edit') ? 'edit' : fields.verdict ? 'review' : 'read';
  const at = name => __dirname + '/' + name;
  const wait = async name => {
    while (fs.existsSync(at(name))) await new Promise(resolve => setTimeout(resolve,20));
  };
  const shared = fs.existsSync('shared.txt') ? fs.readFileSync('shared.txt','utf8') : null;
  fs.appendFileSync(at(job + '.log'), JSON.stringify({role, dir:process.cwd(), shared, prompt}) + '\n');
  if (role === 'edit') {
    await wait('start-' + job);
    const queue = JSON.parse(fs.readFileSync(at(job + '.json'),'utf8'));
    const files = queue.shift() ?? {};
    fs.writeFileSync(at(job + '.json'), JSON.stringify(queue));
    for (const [name, content] of Object.entries(files)) {
      if (content === null) fs.rmSync(name); else fs.writeFileSync(name, content);
    }
    fs.writeFileSync(at(job + '.ready'), '');
  }
  if (role !== 'review') await wait('hold-' + job);
  const ids = fields.checks?.items.properties.id.enum ?? [];
  emit({type:'result', session_id:job + '-' + role, structured_output:role === 'review'
    ? {message:'변경한 내용을 확인했습니다.',verdict:'PASS',findings:[],checks:ids.map(id => ({id,status:'passed',evidence:'shared.txt'}))}
    : {message:'요청한 내용을 마쳤습니다.',status:'done',reason:'none',need:''}});
}

async function studio(t) {
  const f = fixture(t);
  const root = f.projects[0].root;
  const binary = execFileSync('/bin/sh',['-c','command -v git'],{encoding:'utf8'}).trim();
  symlinkSync(binary,join(f.home,'git'));
  const git = (...args) => execFileSync(binary,args,{
    cwd:root,env:{HOME:f.home,PATH:f.home,GIT_CONFIG_NOSYSTEM:'1'},encoding:'utf8',timeout:5000,
  }).trim();
  const put = (name, content = '') => writeFileSync(join(root,name),content);
  const text = name => readFileSync(join(root,name),'utf8');
  git('init','-q','--initial-branch=main');
  put('shared.txt','one\ntwo\nthree\nfour\nfive\n');
  git('add','.');
  git('-c','user.name=Fixture','-c','user.email=local@example.invalid','commit','-qm','base');
  writeFileSync(join(f.home,'claude'),'#!' + process.execPath + '\n(' + provider.toString() + ')();\n',{mode:0o700});

  let {classic, close} = await f.start();
  const api = (...args) => classic(...args);
  const until = async check => {
    for (let i = 0; i < 500; i++) {
      const found = await check();
      if (found) return found;
      await delay(40);
    }
    assert.fail('timed out: ' + check);
  };
  const room = async name => {
    const settings = {name,workspace:root};
    const {id} = await api('rooms',{body:settings,status:201});
    await api('rooms/' + id + '/settings',{body:{...settings,enabledAgents:['claude']}});
    return id;
  };
  const job = (name, ...turns) => writeFileSync(join(f.home,name + '.json'),JSON.stringify(turns));
  const hold = (name, point = 'hold') => writeFileSync(join(f.home,point + '-' + name),'');
  const release = (name, point = 'hold') => rmSync(join(f.home,point + '-' + name));
  const ready = name => until(() => existsSync(join(f.home,name + '.ready')));
  const ask = async (id, name, extra = {}) => (await api('rooms/' + id + '/message',{
    body:{mode:'work',text:'@클로 job-' + name + ' 요청한 파일을 고쳐 줘.',...extra},status:202,
  })).runId;
  const settled = (id, runId) => until(async () => {
    const view = await api('rooms/' + id);
    if (view.run?.id === runId && !['running','stopping'].includes(view.run.status)) return view;
  });
  const calls = name => readFileSync(join(f.home,name + '.log'),'utf8').trim().split('\n').map(line => JSON.parse(line));
  const restart = async () => {
    await close();
    ({classic, close} = await f.start());
  };
  return {...f,root,git,put,text,api,room,job,hold,release,ready,ask,settled,calls,until,restart};
}

const undo = (s, id, runId, extra = {}) => s.api('rooms/' + id + '/rollback',{body:{runId,confirmed:true,...extra}});

// A run that is admitted while another session works gets a copy of its own.
async function inCopy(s, id, name) {
  const reader = await s.room('질문');
  s.hold('reader');
  s.hold(name);
  const question = await s.ask(reader,'reader',{mode:'discuss'});
  const run = await s.ask(id,name);
  await s.ready(name);
  s.release('reader');
  await s.settled(reader,question);
  s.release(name);
  const view = await s.settled(id,run);
  assert.equal(view.run.status,'done',name + ' ' + view.run.error);
  assert.notEqual(s.calls(name)[0].dir,s.root);
  return run;
}

test('a copy never contains the half-finished edit of another session', async t => {
  const s = await studio(t);
  const [first, second] = [await s.room('화면 정리'), await s.room('문서 정리')];
  s.job('alpha',{'shared.txt':'ONE\ntwo\nthree\nfour\nfive\n'});
  s.job('beta',{'shared.txt':'one\ntwo\nthree\nfour\nFIVE\n','beta.txt':'beta\n'});
  s.hold('alpha');
  const a = await s.ask(first,'alpha');
  await s.ready('alpha');
  assert.equal(s.text('shared.txt').split('\n')[0],'ONE');

  const b = await s.ask(second,'beta');
  await s.ready('beta');
  const [edit] = s.calls('beta').filter(call => call.role === 'edit');
  assert.notEqual(edit.dir,s.root);
  assert.equal(edit.shared,'one\ntwo\nthree\nfour\nfive\n');
  assert.match(edit.prompt,/화면 정리/u);

  s.release('alpha');
  assert.equal((await s.settled(first,a)).run.status,'done');
  const done = await s.settled(second,b);
  assert.equal(done.run.status,'done',done.run.error);
  assert.equal(s.text('shared.txt'),'ONE\ntwo\nthree\nfour\nFIVE\n');
  assert.equal(s.text('beta.txt'),'beta\n');
});

test('an automatic copy leaves no commit, and its result can be undone and brought back', async t => {
  const s = await studio(t);
  const id = await s.room('수정');
  const head = s.git('rev-parse','HEAD');
  s.job('beta',{'shared.txt':'changed\n','beta.txt':'beta\n'});
  const run = await inCopy(s,id,'beta');
  assert.equal(s.git('rev-parse','HEAD'),head);
  assert.equal(s.git('status','--porcelain'),'M shared.txt\n?? beta.txt');
  assert.equal(s.git('worktree','list','--porcelain').match(/^worktree /gmu).length,1);

  const plan = await s.api('rooms/' + id + '/rollback?runId=' + run);
  assert.deepEqual(plan.files.map(file => [file.path,file.maybeMine]),[['beta.txt',false],['shared.txt',false]]);
  await undo(s,id,run);
  assert.equal(s.git('status','--porcelain'),'');
  await undo(s,id,run,{redo:true});
  assert.equal(s.text('shared.txt'),'changed\n');
  assert.equal(s.text('beta.txt'),'beta\n');
});

test('commits are made only for the explicit choice, and undo gives the files back beside them', async t => {
  const s = await studio(t);
  const id = await s.room('커밋하며 작업');
  s.job('beta',{'shared.txt':'changed\n'});
  const run = await s.ask(id,'beta',{isolate:true});
  const done = await s.settled(id,run);
  assert.equal(done.run.status,'done',done.run.error);
  assert.equal(s.git('rev-list','--count','HEAD'),'2');
  assert.equal(s.git('status','--porcelain'),'');
  await undo(s,id,run);
  assert.equal(s.text('shared.txt'),'one\ntwo\nthree\nfour\nfive\n');
  assert.equal(s.git('rev-list','--count','HEAD'),'2');
});

test('unsaved results of other runs never stop a merge and are part of the next copy', async t => {
  const s = await studio(t);
  const [first, second] = [await s.room('화면 정리'), await s.room('문서 정리')];
  s.job('alpha',{'shared.txt':'ONE\ntwo\nthree\nfour\nfive\n'});
  s.job('beta',{'new.txt':'first\n'});
  s.job('gamma',{'new.txt':'first\nsecond\n'});
  s.hold('alpha','start');
  const a = await s.ask(first,'alpha');
  await s.until(() => existsSync(join(s.home,'alpha.log')));
  const b = await s.ask(second,'beta');
  await s.ready('beta');
  s.release('alpha','start');
  for (const [id, run] of [[first,a],[second,b]]) {
    const {run:{status,error}} = await s.settled(id,run);
    assert.equal(status,'done',error);
  }
  await inCopy(s,second,'gamma');
  assert.equal(s.calls('gamma')[0].shared,'ONE\ntwo\nthree\nfour\nfive\n');
  assert.equal(s.text('new.txt'),'first\nsecond\n');
});
