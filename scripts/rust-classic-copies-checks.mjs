// Private copies from the request to the files of the project. Only the
// provider is scripted; Git, permissions, files and room state are real.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {existsSync, readFileSync, rmSync, symlinkSync, writeFileSync} from 'node:fs';
import {dirname, join} from 'node:path';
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
  emit({type:'result', session_id:job + '-' + role, result:'확인했습니다.', structured_output:role === 'review'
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

const decide = (s, id, action, runId, status = 200) =>
  s.api('rooms/' + id + '/worktree-' + action,{body:{runId,confirmed:true},status});

// A result in a copy that overlaps with what another session has changed.
async function overlapping(s) {
  const [first, second] = [await s.room('화면 정리'), await s.room('문서 정리')];
  s.job('alpha',{'shared.txt':'ALPHA\ntwo\nthree\nfour\nfive\n'});
  s.job('beta',{'shared.txt':'BETA\ntwo\nthree\nfour\nfive\n','beta.txt':'beta\n'});
  s.hold('alpha');
  s.hold('beta');
  const a = await s.ask(first,'alpha');
  await s.ready('alpha');
  const b = await s.ask(second,'beta');
  await s.ready('beta');
  s.release('alpha');
  await s.settled(first,a);
  s.release('beta');
  const {run} = await s.settled(second,b);
  assert.equal(run.error,'WORKTREE_CONFLICT');
  return {id:second,neighbour:first,run};
}
const reviews = (s, name) => s.calls(name).filter(call => call.role === 'review').length;

test('an overlap names each file with both sides, and the result goes in once it is settled', async t => {
  const s = await studio(t);
  const {id, run} = await overlapping(s);
  const preview = await s.api('rooms/' + id + '/worktree-merge?worktree=' + encodeURIComponent(run.worktree));
  const refused = await decide(s,id,'remerge',run.id,409);
  assert.equal(refused.code,'WORKTREE_CONFLICT');
  for (const [file] of [preview.files,refused.files]) {
    assert.equal(file.path,'shared.txt');
    assert.equal(file.parts[0].current,'ALPHA');
    assert.equal(file.parts[0].result,'BETA');
  }
  assert.match(refused.error,/shared\.txt/u);
  assert.equal(s.text('shared.txt'),'ALPHA\ntwo\nthree\nfour\nfive\n');
  assert.equal(reviews(s,'beta'),1);

  s.put('shared.txt','one\ntwo\nthree\nfour\nFIVE\n');
  const {runId} = await decide(s,id,'remerge',run.id);
  const done = await s.settled(id,runId);
  assert.equal(done.run.status,'done',done.run.error);
  assert.equal(s.text('shared.txt'),'BETA\ntwo\nthree\nfour\nFIVE\n');
  assert.equal(s.text('beta.txt'),'beta\n');
  // The combined text has not been seen by the reviewer before.
  assert.equal(reviews(s,'beta'),2);
  assert.equal(s.calls('beta').filter(call => call.role === 'edit').length,1);
  assert.equal(existsSync(run.worktree),false);
});

test('an unfinished result never stops a question, a new request or another session', async t => {
  const s = await studio(t);
  const {id, neighbour, run} = await overlapping(s);
  const question = await s.ask(id,'reader',{mode:'discuss'});
  const still = await s.until(async () => {
    const view = await s.api('rooms/' + id);
    if (view.history.some(entry => entry.id === question) && view.run.id === run.id) return view;
  });
  assert.equal(still.run.error,'WORKTREE_CONFLICT');
  assert.deepEqual(still.savedTrees,[]);
  await s.api('rooms/' + neighbour + '/mail',{body:{
    action:'send',to:id,kind:'question',text:'job-reader 지금 어디까지 했나요?',requestReply:true,
  }});
  const answer = await s.until(async () => {
    const {threads:[thread]} = await s.api('rooms/' + neighbour + '/mail');
    return thread.state !== 'running' && thread.posts.at(-1);
  });
  assert.equal(answer.outcome,'done',JSON.stringify(answer));
  assert.equal((await s.api('rooms/' + id)).run.id,run.id);

  s.job('gamma',{'gamma.txt':'gamma\n'});
  const next = await s.ask(id,'gamma');
  const after = await s.settled(id,next);
  assert.equal(after.run.status,'done',after.run.error);
  assert.equal(s.text('gamma.txt'),'gamma\n');
  assert.equal(s.calls('gamma')[0].shared,'ALPHA\ntwo\nthree\nfour\nfive\n');
  const [row] = after.savedTrees;
  assert.equal(row.runId,run.id);
  assert.match(row.request,/job-beta/u);
  assert.deepEqual(row.actions.map(action => action.id),['merge_retry','discard_copy']);
  assert.ok(after.messages.some(m => m.runId === run.id && /따로 보관/u.test(m.text)));

  await s.restart();
  s.put('shared.txt','one\ntwo\nthree\nfour\nfive\n');
  const {runId} = await decide(s,id,'remerge',run.id);
  const done = await s.settled(id,runId);
  assert.equal(done.run.status,'done',done.run.error);
  assert.equal(s.text('shared.txt'),'BETA\ntwo\nthree\nfour\nfive\n');
  assert.equal(s.text('gamma.txt'),'gamma\n');
  assert.deepEqual(done.savedTrees,[]);
});

test('a result can be kept and thrown away later, with a patch of everything it changed', async t => {
  const s = await studio(t);
  const {id, run} = await overlapping(s);
  assert.equal((await s.api('rooms/' + id + '/worktree-discard',{body:{runId:run.id},status:409})).code,'CONFIRM_REQUIRED');
  const {room} = await decide(s,id,'keep',run.id);
  assert.equal(room.run,null);
  assert.equal(room.savedTrees[0].why,'requested');
  assert.equal(existsSync(run.worktree),true);
  assert.equal((await decide(s,id,'keep',run.id,409)).code,'STALE_RUN');

  writeFileSync(join(run.worktree,'.env'),'TOKEN=1');
  const gone = await decide(s,id,'discard',run.id);
  assert.equal(existsSync(run.worktree),false);
  assert.deepEqual(gone.room.savedTrees,[]);
  assert.equal(gone.room.history.find(entry => entry.id === run.id).copy,'discarded');
  assert.equal(s.git('worktree','list','--porcelain').match(/^worktree /gmu).length,1);
  const kept = join(dirname(dirname(run.worktree)),gone.recoveryCopy);
  assert.equal(readFileSync(join(kept,'result/.env'),'utf8'),'TOKEN=1');
  s.put('shared.txt','one\ntwo\nthree\nfour\nfive\n');
  s.git('apply',join(kept,'result.patch'));
  assert.equal(s.text('shared.txt'),'BETA\ntwo\nthree\nfour\nfive\n');
  assert.equal(s.text('beta.txt'),'beta\n');
});

test('a session with an unfinished result can be deleted, and its copy stays', async t => {
  const s = await studio(t);
  const {id, run} = await overlapping(s);
  await s.api('rooms/' + id + '/delete',{body:{}});
  assert.equal(readFileSync(join(run.worktree,'beta.txt'),'utf8'),'beta\n');
  const other = await s.room('다음 작업');
  s.job('gamma',{'gamma.txt':'gamma\n'});
  const {run:next} = await s.settled(other,await s.ask(other,'gamma'));
  assert.equal(next.status,'done',next.error);
});
