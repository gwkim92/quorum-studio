// Private copies from the request to the files of the project. Only the
// provider is scripted; Git, permissions, files and room state are real.
import assert from 'node:assert/strict';
import {randomUUID} from 'node:crypto';
import {existsSync, readFileSync, readdirSync, rmSync, writeFileSync} from 'node:fs';
import {dirname, join} from 'node:path';
import test from 'node:test';
import {studio} from './rust-classic-sessions-fixture.mjs';

const undo = (s, id, runId, extra = {}) => s.api('rooms/' + id + '/rollback',{body:{runId,confirmed:true,...extra}});

// Beside a session that edits, a run gets a copy of its own.
async function inCopy(s, id, name) {
  const other = await s.room('다른 작업');
  const busy = await s.editing(other,'other');
  const run = await s.ask(id,name);
  await s.ready(name);
  await s.api('rooms/' + other + '/stop',{body:{runId:busy}});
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

test('a question to Git that fails once does not cost a session its copy', async t => {
  for (const words of ['rev-parse --show-toplevel','worktree add','commit-tree','--format=%s']) {
    const s = await studio(t);
    const id = await s.room('화면 정리');
    s.job('alpha',{'shared.txt':'agent\n'});
    const happened = s.disturb(words);
    const {run} = await s.settled(id,await s.ask(id,'alpha',{isolate:true}));
    assert.equal(run.status,'done',words + ' ' + run.error);
    assert.ok(happened(),words);
    assert.equal(s.text('shared.txt'),'agent\n');
  }
});

test('a step of Git that fails once neither keeps a result out nor costs it its commit', async t => {
  for (const [words, unsaved, first] of [
    ['symbolic-ref --quiet HEAD'],
    ['checkout --pathspec-from-file'],
    ['read-tree -n -m'],
    ['update-ref -m'],
    ['read-tree -i -m'],
    // The files of the user stay out of a commit, so there is none.
    ['checkout --pathspec-from-file',true],
    ['diff-files',true],
    // What the review is about, and what gets into the project.
    ['diff-tree',true,2],
    ['diff-tree',true,9],
  ]) {
    const s = await studio(t);
    if (unsaved) s.put('mine.txt','mine\n');
    const id = await s.room('화면 정리');
    s.job('alpha',{'shared.txt':'agent\n'});
    const happened = s.disturb(words,1,first);
    const {run} = await s.settled(id,await s.ask(id,'alpha',{isolate:true}));
    assert.equal(run.status,'done',words + ' ' + run.error);
    assert.ok(happened(),words);
    assert.equal(s.text('shared.txt'),'agent\n');
    assert.equal(s.git('rev-list','--count','HEAD'),unsaved ? '1' : '2',words);
    assert.equal(s.git('status','--porcelain'),unsaved ? 'M shared.txt\n?? mine.txt' : '',words);
  }
});

test('a copy beside a repeated run has what the user did since, and nothing half-finished', async t => {
  const s = await studio(t);
  const [first, second] = [await s.room('화면 정리'), await s.room('문서 정리')];
  s.put('readme.txt','old\n');
  s.job('alpha',{'shared.txt':'half\n','half.txt':'half\n'},{'shared.txt':'whole\n','half.txt':'whole\n'});
  s.hold('alpha');
  const cut = await s.ask(first,'alpha');
  await s.ready('alpha');
  await s.api('rooms/' + first + '/stop',{body:{runId:cut}});
  await s.settled(first,cut);
  assert.equal(s.text('half.txt'),'half\n');

  // The user goes on, commits and lets the same work continue.
  s.put('readme.txt','my text\n');
  s.git('add','readme.txt');
  s.git('-c','user.name=Fixture','-c','user.email=local@example.invalid','commit','-qm','my work');
  rmSync(join(s.home,'alpha.ready'));
  await s.again(first);
  await s.ready('alpha');

  s.job('beta',{'beta.txt':'beta\n'});
  s.hold('beta');
  await s.ask(second,'beta');
  await s.ready('beta');
  const [{dir}] = s.calls('beta');
  assert.notEqual(dir,s.root);
  assert.equal(readFileSync(join(dir,'readme.txt'),'utf8'),'my text\n');
  assert.equal(readFileSync(join(dir,'shared.txt'),'utf8'),'one\ntwo\nthree\nfour\nfive\n');
  assert.ok(!existsSync(join(dir,'half.txt')));
  s.release('alpha');
  s.release('beta');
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

test('a copy that nobody could test comes into the project and says so', async t => {
  const s = await studio(t);
  // The project has tests, but the user did not allow them.
  s.put('package.json',JSON.stringify({scripts:{test:'node --test'}}));
  s.git('add','.');
  s.git('-c','user.name=Fixture','-c','user.email=local@example.invalid','commit','-qm','tests');
  const id = await s.room('수정');
  s.job('beta',{'shared.txt':'changed\n','beta.js':'export {};\n'});
  const run = await inCopy(s,id,'beta');
  assert.equal(s.text('shared.txt'),'changed\n');
  assert.equal(s.text('beta.js'),'export {};\n');
  const row = (await s.api('rooms/' + id)).run;
  assert.equal(row.id,run);
  assert.deepEqual([row.status,row.outcome.state,row.outcome.cause],['done','unverified','permission_tests']);
  assert.equal(row.outcome.open[0].command,'npm test');
  // The copy is gone. The user can commit the result as it is, and the next
  // work in the project is tested as soon as that is allowed.
  assert.match(row.outcome.detail,/다음 작업부터/u);
  assert.deepEqual(row.outcome.actions.map(action => action.id),['commit','accept','view_changes','undo']);
  assert.ok(!row.outcome.actions.some(action => action.primary));

  // Only texts changed, and there is nothing that a test could look at.
  const notes = await s.room('문서');
  s.job('gamma',{'README.md':'more\n'});
  await inCopy(s,notes,'gamma');
  assert.equal(s.text('README.md'),'more\n');
  assert.equal((await s.api('rooms/' + notes)).run.outcome.state,'done');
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
  const list = await s.api('rooms/' + id + '/rollback?runId=' + run);
  assert.deepEqual(list.commits.map(commit => commit.sha),[s.git('rev-parse','HEAD')]);
  assert.equal(list.files[0].committed,true);
  const {room} = await undo(s,id,run);
  assert.equal(s.text('shared.txt'),'one\ntwo\nthree\nfour\nfive\n');
  assert.equal(s.git('rev-list','--count','HEAD'),'2');
  // It may just as well be one that the user made in the meantime.
  assert.match(room.messages.at(-1).text,/이 실행 중에 생긴 커밋 1개는 그대로 있습니다/u);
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

// Parts run side by side only with another provider. This one does its job in
// the other protocol.
async function colleague() {
  const fs = require('node:fs');
  const {createInterface} = require('node:readline');
  if (process.argv.slice(2).join(' ') === 'login status') return console.log('Logged in using fixture');
  const send = row => console.log(JSON.stringify(row));
  let dir;
  for await (const line of createInterface({input:process.stdin})) {
    const {id, method, params} = JSON.parse(line);
    if (method === 'initialize') send({id,result:{}});
    if (method?.startsWith('thread/')) {
      dir = params.cwd;
      send({id,result:{thread:{id:'session-' + process.pid}}});
    }
    if (method !== 'turn/start') continue;
    const {threadId, input:[{text:prompt}]} = params;
    const shared = fs.readFileSync(dir + '/shared.txt','utf8');
    fs.appendFileSync(__dirname + '/two.log',JSON.stringify({role:'edit',dir,prompt,shared}) + '\n');
    const [files, ...rest] = JSON.parse(fs.readFileSync(__dirname + '/two.json','utf8'));
    fs.writeFileSync(__dirname + '/two.json',JSON.stringify(rest));
    for (const [name, content] of Object.entries(files)) fs.writeFileSync(dir + '/' + name,content);
    const answer = {message:'요청한 내용을 마쳤습니다.',status:'done',reason:'none',need:''};
    send({id,result:{}});
    send({method:'item/agentMessage/delta',params:{threadId,delta:JSON.stringify(answer)}});
    send({method:'turn/completed',params:{threadId,turn:{status:'completed'}}});
  }
}

test('of two parts that change the same lines, the later one goes on alone on top of the other', async t => {
  const s = await studio(t);
  writeFileSync(join(s.home,'codex'),'#!' + process.execPath + '\n(' + colleague.toString() + ')();\n',{mode:0o700});
  const id = await s.room('화면 정리');
  await s.api('rooms/' + id + '/settings',{body:{
    name:'화면 정리',workspace:s.root,enabledAgents:['claude','codex'],parallelWorktrees:true,
  }});
  const part = (stepId, agent, title) => ({stepId,agent,title,instruction:'job-' + stepId + ' 수정',
    phase:'implement',scope:'workspace',dependsOn:[],computerUse:false});
  writeFileSync(join(s.home,'both.decision'),JSON.stringify({action:'work',message:'나눠서 고칩니다.',write:true,
    tasks:[part('one','claude','제목 변경'),part('two','codex','첫 줄 변경')]}));
  s.job('one',{'shared.txt':'ONE\ntwo\nthree\nfour\nfive\n','one.txt':'one\n'});
  s.job('two',{'shared.txt':'FIRST\ntwo\nthree\nfour\nfive\n','two.txt':'half\n'},
    {'shared.txt':'ONE, FIRST\ntwo\nthree\nfour\nfive\n','two.txt':'two\n'});
  const {run, messages} = await s.settled(id,await s.ask(id,'both',{mode:'auto',text:'job-both 두 곳을 고쳐 줘.'}));
  assert.equal(run.status,'done',run.error);
  assert.equal(s.text('shared.txt'),'ONE, FIRST\ntwo\nthree\nfour\nfive\n');
  assert.deepEqual([s.text('one.txt'),s.text('two.txt')],['one\n','two\n']);

  const turns = s.calls('two').filter(call => call.role === 'edit');
  assert.equal(turns.length,2);
  assert.notEqual(turns[0].dir,turns[1].dir);
  assert.equal(turns[1].shared,'ONE\ntwo\nthree\nfour\nfive\n');
  assert.match(turns[1].prompt,/다른 단계의 변경을 유지하면서[^\n]+shared\.txt/u);
  const [said, ...more] = messages.filter(row => /같은 부분을 다르게/u.test(row.text));
  assert.match(said.text,/‘첫 줄 변경’[^\n]+shared\.txt/u);
  assert.deepEqual(more,[]);

  // Nothing is left of the copies. The first version is kept as a patch.
  assert.deepEqual((await s.api('storage')).copies,[]);
  assert.equal(s.git('worktree','list','--porcelain').match(/^worktree /gmu).length,1);
  const kept = join(dirname(dirname(turns[0].dir)),'recovery');
  const [set] = readdirSync(kept);
  assert.match(readFileSync(join(kept,set,'part.patch'),'utf8'),/^\+FIRST$/mu);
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

test('work that was stopped half way is finished and reviewed before it comes in', async t => {
  const s = await studio(t);
  const id = await s.room('문서 정리');
  s.job('alpha',{'page.txt':'half\n'},{'page.txt':'whole\n'});
  s.hold('alpha');
  const runId = await s.ask(id,'alpha',{isolate:true});
  await s.ready('alpha');
  await s.api('rooms/' + id + '/stop',{body:{runId}});
  assert.equal((await s.settled(id,runId)).run.status,'stopped');
  s.release('alpha');
  s.job('beta',{'beta.txt':'beta\n'});
  const after = await s.settled(id,await s.ask(id,'beta'));
  assert.equal(after.run.status,'done',after.run.error);
  assert.deepEqual(after.savedTrees.map(row => row.runId),[runId]);

  await decide(s,id,'remerge',runId);
  const back = await s.api('rooms/' + id);
  assert.deepEqual([back.run.id,back.run.status],[runId,'stopped']);
  assert.match(back.messages.at(-1).text,/남은 작업을 이어서 진행할 수 있습니다/u);
  assert.equal(existsSync(join(s.root,'page.txt')),false);
  assert.equal(reviews(s,'alpha'),0);

  const {id:taskId} = back.tasks.find(task => task.id === back.run.taskIds[0]);
  const next = await s.api('rooms/' + id + '/retry-task',{body:{taskId},status:202});
  const done = await s.settled(id,next.runId);
  assert.equal(done.run.status,'done',done.run.error);
  assert.equal(s.text('page.txt'),'whole\n');
  assert.equal(reviews(s,'alpha'),1);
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

const removeCopy = (s, id, status = 200) =>
  s.api('storage/copies/remove',{body:{id,confirmed:true},status});

test('the storage names every copy with its size, and removing one keeps what only it had', async t => {
  const s = await studio(t);
  const {id, neighbour, run} = await overlapping(s);
  const folder = dirname(run.worktree);
  s.job('gamma',{'gamma.txt':'gamma\n','.env':'TOKEN=1'});
  const merged = await inCopy(s,neighbour,'gamma');
  const stray = randomUUID();
  s.git('worktree','add','-q','--detach',join(folder,stray));
  writeFileSync(join(folder,stray,'stray.txt'),'stray\n');

  const listed = async () => (await s.api('storage')).copies;
  const all = await listed();
  assert.deepEqual(new Set(all.map(row => row.state)),new Set(['waiting','merged','left']));
  const row = (rows, state) => rows.find(row => row.state === state);
  const waiting = row(all,'waiting');
  assert.deepEqual([waiting.path,waiting.roomId,waiting.room,waiting.runId],[run.worktree,id,'문서 정리',run.id]);
  assert.match(waiting.request,/job-beta/u);
  assert.equal(row(all,'merged').runId,merged);
  assert.equal(row(all,'left').room,null);
  for (const {bytes, partial, project, text, actions} of all) {
    assert.ok(bytes > 0 && !partial && text);
    assert.deepEqual([project,actions],[s.root,['remove']]);
  }

  const unsure = await s.api('storage/copies/remove',{body:{id:stray},status:409});
  assert.equal(unsure.code,'CONFIRM_REQUIRED');
  const kept = out => join(dirname(folder),out.recoveryCopy);
  let out = await removeCopy(s,row(all,'merged').id);
  assert.equal(readFileSync(join(kept(out),'result/.env'),'utf8'),'TOKEN=1');
  assert.ok(out.recoveryBytes > 0);
  assert.equal(existsSync(join(kept(out),'result.patch')),false);
  assert.equal((await s.api('rooms/' + neighbour)).run.worktree,undefined);
  out = await removeCopy(s,stray);
  assert.match(readFileSync(join(kept(out),'result.patch'),'utf8'),/\+stray/u);
  await s.api('rooms/' + id + '/delete',{body:{}});
  const [left] = await listed();
  assert.deepEqual([left.state,left.room,left.runId],['left','문서 정리',run.id]);
  out = await removeCopy(s,left.id);
  assert.match(readFileSync(join(kept(out),'result.patch'),'utf8'),/\+BETA/u);
  assert.deepEqual(out.copies,[]);
  assert.equal((await removeCopy(s,left.id,409)).code,'WORKTREE_MISSING');
  assert.equal(s.git('worktree','list','--porcelain').match(/^worktree /gmu).length,1);
  assert.equal(s.text('gamma.txt'),'gamma\n');
});

test('a copy in use stays, a waiting result can go from the storage as well', async t => {
  const s = await studio(t);
  const {id, neighbour, run} = await overlapping(s);
  s.job('gamma',{'gamma.txt':'gamma\n'});
  s.hold('gamma');
  const busy = await s.ask(neighbour,'gamma',{isolate:true});
  await s.ready('gamma');
  const copies = (await s.api('storage')).copies;
  const working = copies.find(row => row.state === 'working');
  assert.deepEqual(working.actions,[]);
  const refused = await removeCopy(s,working.id,409);
  assert.deepEqual([refused.code,refused.blockedBy.id],['BUSY',neighbour]);
  const out = await removeCopy(s,copies.find(row => row.state === 'waiting').id);
  assert.equal(existsSync(run.worktree),false);
  assert.equal(out.copies.length,1);
  const view = await s.api('rooms/' + id);
  assert.equal(view.run,null);
  assert.equal(view.history.find(entry => entry.id === run.id).copy,'discarded');
  s.release('gamma');
  assert.equal((await s.settled(neighbour,busy)).run.status,'done');
});

test('a published copy that could not be removed goes by itself later', async t => {
  const s = await studio(t);
  const [first, second] = [await s.room('화면 정리'), await s.room('문서 정리')];
  const trees = () => s.git('worktree','list','--porcelain').match(/^worktree /gmu).length;
  const copies = async () => (await s.api('storage')).copies;
  // The folder goes first. The entry of Git and the record of the session follow.
  const tidied = released => s.until(async () => (await copies()).length === 0 && trees() === 1 && await released());
  const stuck = async (id, job) => {
    // Neither the attempt after the merge nor its repetitions get through.
    const happened = s.disturb('worktree remove',4);
    s.job(job,{[job + '.txt']:job + '\n'});
    await inCopy(s,id,job);
    await s.until(happened);
    assert.equal(s.text(job + '.txt'),job + '\n');
    const rows = await copies();
    assert.deepEqual(rows.map(row => row.state),['merged']);
    assert.match(rows[0].text,/남은 사본은 자동으로 정리합니다/u);
    assert.equal(trees(),2);
  };
  await stuck(first,'alpha');
  // The next work of any session takes the old copy along.
  s.job('beta',{'beta.txt':'beta\n'});
  await inCopy(s,first,'beta');
  await tidied(async () => (await s.api('rooms/' + first)).savedTrees.length === 0);
  // So does the next start.
  await stuck(second,'gamma');
  await s.restart();
  await tidied(async () => !(await s.api('rooms/' + second)).run.worktree);
});

test('the entry of a copy whose folder somebody removed goes with it', async t => {
  const s = await studio(t);
  const {id, run} = await overlapping(s);
  const trees = () => s.git('worktree','list','--porcelain').match(/^worktree /gmu).length;
  rmSync(run.worktree,{recursive:true});
  assert.equal(trees(),2);
  await s.api('rooms/' + id + '/worktree-discard',{body:{runId:run.id,confirmed:true}});
  assert.equal(trees(),1);
});

test('build results alone never keep the copy of a merged result', async t => {
  const s = await studio(t);
  s.put('.gitignore','dist/\n');
  const id = await s.room('빌드');
  s.job('beta',{'beta.txt':'beta\n','dist/app.js':'built'});
  await inCopy(s,id,'beta');
  assert.equal(s.text('beta.txt'),'beta\n');
  assert.deepEqual((await s.api('storage')).copies,[]);
  assert.equal(s.git('worktree','list','--porcelain').match(/^worktree /gmu).length,1);
});
