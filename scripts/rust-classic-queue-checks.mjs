// Sessions of one project side by side: who reads, who edits, who waits and
// what a refusal says. Only the provider is scripted.
import assert from 'node:assert/strict';
import {existsSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import test from 'node:test';
import {studio} from './rust-classic-sessions-fixture.mjs';

const waiting = (s, id) => s.until(async () => {
  const view = await s.api('rooms/' + id);
  return view.run?.waitingFor && view;
});
const stop = async (s, id, runId) => {
  await s.api('rooms/' + id + '/stop',{body:{runId}});
  assert.equal((await s.settled(id,runId)).run.status,'stopped');
};
const editing = name => ({action:'work',message:'파일을 고칩니다.',write:true,tasks:[{
  stepId:'edit',agent:'claude',phase:'implement',scope:'workspace',title:'문서',instruction:'job-' + name + ' 수정',dependsOn:[],computerUse:false,
}]});
const decided = (s, name, decision) => writeFileSync(join(s.home,name + '.decision'),JSON.stringify(decision));

test('a question is answered beside an edit and knows about it', async t => {
  const s = await studio(t);
  const [editor, reader] = [await s.room('화면 정리'), await s.room('질문')];
  const run = await s.editing(editor,'alpha',{'shared.txt':'changed\n'});
  decided(s,'choice',{action:'answer',message:'한 줄로 답합니다.',write:false});
  for (const [name, body] of [
    ['plain',{mode:'discuss'}],
    ['choice',{mode:'auto',text:'job-choice 지금 어떤 상태인지 설명해 줘.'}],
  ]) {
    const question = await s.ask(reader,name,body);
    const view = await s.settled(reader,question);
    assert.equal(view.run.status,'done',view.run.error);
    assert.deepEqual(view.run.beside,{id:editor,name:'화면 정리'});
    assert.match(s.calls(name)[0].prompt,/다른 세션\("화면 정리"\)이 지금/u);
  }
  // A question from another session does not wait either.
  await s.api('rooms/' + editor + '/mail',{body:{
    action:'send',to:reader,kind:'question',text:'job-letter 지금 어디까지 했나요?',requestReply:true,
  }});
  const answer = await s.until(async () => {
    const {threads:[thread]} = await s.api('rooms/' + editor + '/mail');
    return thread.state !== 'running' && thread.posts.length > 1 && thread.posts.at(-1);
  });
  assert.equal(answer.outcome,'done',JSON.stringify(answer));
  assert.equal((await s.api('rooms/' + editor)).run.status,'running');
  s.release('alpha','start');
  const {run:edited} = await s.settled(editor,run);
  assert.equal(edited.status,'done',edited.error);
  assert.equal(edited.beside,undefined);
});

test('a turn that becomes an edit works in a copy only while another session edits', async t => {
  const s = await studio(t);
  const [editor, second] = [await s.room('화면 정리'), await s.room('문서 정리')];
  decided(s,'turn',editing('turn'));
  const body = {mode:'auto',text:'job-turn 문서를 고쳐 줘.'};

  s.hold('reader');
  const reader = await s.room('질문');
  const question = await s.ask(reader,'reader',{mode:'discuss'});
  s.job('turn',{'first.txt':'first\n'},{'second.txt':'second\n'});
  let view = await s.settled(second,await s.ask(second,'turn',body));
  assert.equal(view.run.status,'done',view.run.error);
  assert.equal(s.calls('turn').find(call => call.role === 'edit').dir,s.root);
  s.release('reader');
  await s.settled(reader,question);

  const run = await s.editing(editor,'alpha',{'shared.txt':'changed\n'});
  const next = await s.ask(second,'turn',body);
  const held = await waiting(s,second);
  assert.equal(held.run.stage,'mergeWait');
  assert.deepEqual(held.run.waitingFor,{id:editor,name:'화면 정리'});
  assert.notEqual(s.calls('turn').findLast(call => call.role === 'edit').dir,s.root);
  assert.equal(existsSync(join(s.root,'second.txt')),false);
  s.release('alpha','start');
  assert.equal((await s.settled(editor,run)).run.status,'done');
  view = await s.settled(second,next);
  assert.equal(view.run.status,'done',view.run.error);
  assert.equal(s.text('second.txt'),'second\n');
});

test('without a copy an edit waits in line by name and starts with what is still allowed', async t => {
  const s = await studio(t, {repository:false});
  const [editor, second, third] = [await s.room('화면 정리'), await s.room('문서 정리'), await s.room('시험')];
  const allow = fullAccess => s.api('rooms/' + second + '/settings',{
    body:{name:'문서 정리',workspace:s.root,fullAccess,nativeConfirmAccess:second},
  });
  await allow(true);
  const run = await s.editing(editor,'alpha',{'shared.txt':'changed\n'});
  s.job('beta',{'beta.txt':'beta\n'});
  s.job('gamma',{'gamma.txt':'gamma\n'});
  const next = await s.ask(second,'beta');
  const {run:held, messages} = await waiting(s,second);
  assert.equal(held.stage,'queued');
  assert.deepEqual(held.waitingFor,{id:editor,name:'화면 정리'});
  assert.equal(messages.at(-1).author,'system');
  assert.match(messages.at(-1).text,/프로젝트에서 차례로 작업합니다/u);
  const row = (await s.api('rooms')).find(entry => entry.id === second);
  assert.deepEqual(row.waitingFor,held.waitingFor);
  const last = await s.ask(third,'gamma');
  await waiting(s,third);
  await allow(false);
  await stop(s,third,last);
  assert.equal(existsSync(join(s.home,'gamma.log')),false);
  assert.equal(existsSync(join(s.home,'beta.log')),false);

  s.release('alpha','start');
  assert.equal((await s.settled(editor,run)).run.status,'done');
  const done = await s.settled(second,next);
  assert.equal(done.run.status,'done',done.run.error);
  assert.equal(done.run.waitingFor,undefined);
  const [edit] = s.calls('beta');
  assert.equal(edit.dir,s.root);
  assert.equal(edit.shared,'changed\n');
  assert.doesNotMatch(edit.args.join(' '),/Bash/u);
  assert.equal(s.text('beta.txt'),'beta\n');
});

test('a participant that leaves while its edit waits does not edit any more', async t => {
  const s = await studio(t, {repository:false});
  const [editor, second] = [await s.room('화면 정리'), await s.room('문서 정리')];
  const run = await s.editing(editor,'alpha',{'shared.txt':'changed\n'});
  s.job('beta',{'beta.txt':'beta\n'});
  const next = await s.ask(second,'beta');
  await waiting(s,second);
  await s.api('rooms/' + second + '/settings',{
    body:{name:'문서 정리',workspace:s.root,enabledAgents:['codex'],coordinator:'codex'},
  });
  s.release('alpha','start');
  assert.equal((await s.settled(editor,run)).run.status,'done');
  const {run:ended, messages} = await s.settled(second,next);
  assert.deepEqual([ended.status,ended.error],['error','INVALID_AGENTS']);
  assert.match(messages.at(-1).text,/에이전트가 이 세션에 없거나 모자랍니다/u);
  assert.equal(existsSync(join(s.home,'beta.log')),false);
  assert.equal(existsSync(join(s.root,'beta.txt')),false);
});

test('a stopped edit can be repeated while another session edits', async t => {
  const s = await studio(t);
  const [first, second] = [await s.room('화면 정리'), await s.room('문서 정리')];
  const run = await s.editing(first,'alpha',{'alpha.txt':'alpha\n'});
  await stop(s,first,run);
  s.release('alpha','start');
  const other = await s.editing(second,'beta',{'beta.txt':'beta\n'});
  const {tasks:[task]} = await s.api('rooms/' + first);
  const {runId} = await s.api('rooms/' + first + '/retry-task',{body:{taskId:task.id},status:202});
  assert.deepEqual((await waiting(s,first)).run.waitingFor,{id:second,name:'문서 정리'});
  s.release('beta','start');
  assert.equal((await s.settled(second,other)).run.status,'done');
  const done = await s.settled(first,runId);
  assert.equal(done.run.status,'done',done.run.error);
  assert.equal(s.text('alpha.txt'),'alpha\n');
});

test('undo and commit name the session that edits, and do not mind one that reads', async t => {
  const s = await studio(t);
  const [first, second, reader] = [await s.room('화면 정리'), await s.room('문서 정리'), await s.room('질문')];
  s.job('alpha',{'alpha.txt':'alpha\n'});
  const {run:{id:runId}} = await s.settled(first,await s.ask(first,'alpha'));
  const other = await s.editing(second,'beta',{'beta.txt':'beta\n'});
  for (const [action, body] of [
    ['rollback',{runId,confirmed:true}],
    ['git-commit',{message:'Save',files:['alpha.txt']}],
  ]) {
    const refused = await s.api('rooms/' + first + '/' + action,{body,status:409});
    assert.equal(refused.code,'BUSY');
    assert.deepEqual(refused.blockedBy,{id:second,name:'문서 정리'});
    assert.match(refused.error,/‘문서 정리’ 세션이 프로젝트 파일을 수정/u);
  }
  await stop(s,second,other);
  s.hold('reader');
  const question = await s.ask(reader,'reader',{mode:'discuss'});
  await s.api('rooms/' + first + '/rollback',{body:{runId,confirmed:true}});
  assert.equal(existsSync(join(s.root,'alpha.txt')),false);
  await s.api('rooms/' + first + '/rollback',{body:{runId,confirmed:true,redo:true}});
  assert.equal(s.text('alpha.txt'),'alpha\n');
  const own = await s.api('rooms/' + reader + '/message',{body:{mode:'discuss',text:'@클로 job-reader'},status:409});
  assert.equal(own.blockedBy.id,reader);
  s.release('reader');
  assert.equal((await s.settled(reader,question)).run.status,'done');
});

test('a finished copy goes in while a question is being answered', async t => {
  const s = await studio(t);
  const [first, second, reader] = [await s.room('화면 정리'), await s.room('문서 정리'), await s.room('질문')];
  const run = await s.editing(first,'alpha',{'alpha.txt':'alpha\n'});
  s.job('beta',{'beta.txt':'beta\n'});
  const copy = await s.ask(second,'beta');
  await waiting(s,second);
  s.hold('reader');
  const question = await s.ask(reader,'reader',{mode:'discuss'});
  await s.until(() => existsSync(join(s.home,'reader.log')));
  s.release('alpha','start');
  assert.equal((await s.settled(first,run)).run.status,'done');
  const done = await s.settled(second,copy);
  assert.equal(done.run.status,'done',done.run.error);
  assert.equal(s.text('beta.txt'),'beta\n');
  assert.equal((await s.api('rooms/' + reader)).run.status,'running');
  s.release('reader');
  await s.settled(reader,question);
});

test('only sessions at work count towards the limit, and the refusal names one', async t => {
  const s = await studio(t, {repository:false});
  const rooms = [];
  for (const name of ['하나','둘','셋','넷','다섯','여섯']) rooms.push(await s.room(name));
  const [editor, second, ...readers] = rooms;
  await s.editing(editor,'alpha',{'alpha.txt':'alpha\n'});
  s.job('beta',{'beta.txt':'beta\n'});
  await s.ask(second,'beta');
  await waiting(s,second);
  s.hold('reader');
  for (const id of readers.slice(0,3)) await s.ask(id,'reader',{mode:'discuss'});
  const refused = await s.api('rooms/' + readers[3] + '/message',{
    body:{mode:'discuss',text:'@클로 job-reader'},status:409,
  });
  assert.equal(refused.code,'BUSY');
  assert.deepEqual(refused.blockedBy,{id:editor,name:'하나'});
  assert.match(refused.error,/동시에 4개까지/u);
});

test('a schedule that edits waits for the project instead of being missed', async t => {
  const s = await studio(t);
  const [first, second] = [await s.room('화면 정리'), await s.room('예약')];
  const run = await s.editing(first,'alpha',{'alpha.txt':'alpha\n'});
  s.job('beta',{'beta.txt':'beta\n'});
  decided(s,'beta',editing('beta'));
  const path = 'rooms/' + second + '/automations';
  const {automation} = await s.api(path,{body:{
    name:'갱신',mode:'auto',prompt:'job-beta 문서 수정',schedule:'manual',autoEdit:true,writeConfirmed:true,
  },status:201});
  await s.api(path + '/' + automation.id + '/trigger',{body:{}});
  const held = await waiting(s,second);
  assert.deepEqual(held.run.waitingFor,{id:first,name:'화면 정리'});
  s.release('alpha','start');
  await s.settled(first,run);
  const done = await s.settled(second,held.run.id);
  assert.equal(done.run.status,'done',done.run.error);
  assert.equal(s.text('beta.txt'),'beta\n');
  assert.equal(s.calls('beta').find(call => call.role === 'edit').dir,s.root);
});
