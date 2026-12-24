// What a run changed, and the way back from it, in projects that make that
// hard. Only the provider is scripted; Git, files and room state are real.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {chmodSync, existsSync, mkdirSync, readdirSync, renameSync, rmdirSync} from 'node:fs';
import {join} from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {studio} from './rust-classic-sessions-fixture.mjs';

const plan = (s, id, runId) => s.api('rooms/' + id + '/rollback?runId=' + runId);
const undo = (s, id, runId, extra = {}, status = 200) =>
  s.api('rooms/' + id + '/rollback',{body:{runId,confirmed:true,...extra},status});
const names = list => list.files.map(file => file.path);

test('a project with a filter program that is not installed keeps its change list and undo', async t => {
  const s = await studio(t);
  s.put('.gitattributes','*.bin filter=lfs diff=lfs merge=lfs -text\n');
  s.put('photo.bin','pointer\n');
  s.git('add','.');
  s.git('-c','user.name=Fixture','-c','user.email=local@example.invalid','commit','-qm','assets');
  for (const [key, value] of [['clean','git-lfs clean -- %f'],['process','git-lfs filter-process'],['required','true']]) {
    s.git('config','filter.lfs.' + key,value);
  }
  s.put('photo.bin','my unsaved photo\n');
  const id = await s.room('그림 바꾸기');
  s.job('alpha',{'photo.bin':'agent\n','shared.txt':'agent\n'});
  const {run} = await s.settled(id,await s.ask(id,'alpha'));
  assert.equal(run.status,'done',run.error);
  assert.deepEqual(names(await plan(s,id,run.id)),['photo.bin','shared.txt']);
  await undo(s,id,run.id,{files:['photo.bin','shared.txt']});
  assert.equal(s.text('photo.bin'),'my unsaved photo\n');
  assert.equal(s.text('shared.txt'),'one\ntwo\nthree\nfour\nfive\n');
});

test('a run names the ignored files that its commands changed', async t => {
  const s = await studio(t);
  s.put('.gitignore','*.local.json\nlocal/\n*.log\n');
  s.git('add','.');
  s.git('-c','user.name=Fixture','-c','user.email=local@example.invalid','commit','-qm','ignored');
  s.put('mine.local.json','mine\n');
  const id = await s.room('설정 정리');
  const quiet = {run:'npm run prepare',text:'agent\n'};
  s.job('alpha',{'shared.txt':'agent\n','mine.local.json':quiet,'local/deep/new.json':quiet,'server.log':quiet});
  const {run} = await s.settled(id,await s.ask(id,'alpha'));
  assert.equal(run.status,'done',run.error);
  const list = await plan(s,id,run.id);
  assert.deepEqual(names(list),['shared.txt']);
  assert.equal(list.partial,true);
  assert.deepEqual(list.unrecorded.map(file => file.path + ': ' + file.label),
    ['local/deep/new.json: Git이 무시하는 파일','mine.local.json: Git이 무시하는 파일']);
  await undo(s,id,run.id);
  assert.equal(s.text('shared.txt'),'one\ntwo\nthree\nfour\nfive\n');
  const {messages} = await s.api('rooms/' + id);
  assert.match(messages.at(-1).text,/이전 내용을 저장하지 못한 파일 2개는 되돌리지 못했습니다/u);
});

test('an undo of everything stops at a later commit, a chosen file goes back', async t => {
  const s = await studio(t);
  const id = await s.room('문구 고치기');
  s.job('alpha',{'shared.txt':'agent\n','page.txt':'agent\n'});
  const {run} = await s.settled(id,await s.ask(id,'alpha'));
  assert.equal(run.status,'done',run.error);
  assert.equal((await plan(s,id,run.id)).moved,false);
  s.git('add','.');
  s.git('-c','user.name=Fixture','-c','user.email=local@example.invalid','commit','-qm','mine');

  assert.equal((await plan(s,id,run.id)).moved,true);
  assert.equal((await undo(s,id,run.id,{},409)).code,'UNDO_GIT_CHANGED');
  assert.equal(s.git('status','--porcelain'),'');
  await undo(s,id,run.id,{files:['shared.txt']});
  assert.equal(s.text('shared.txt'),'one\ntwo\nthree\nfour\nfive\n');
  assert.equal(s.text('page.txt'),'agent\n');
});

test('a question to Git that fails once does not cost an edit its way back', async t => {
  const s = await studio(t);
  s.put('.tool.json','{}\n');
  // A repository of its own inside the project.
  mkdirSync(join(s.root,'inner'));
  s.put('inner/page.txt','old\n');
  for (const args of [['init','-q'],['add','.'],['commit','-qm','page']]) {
    s.git('-C','inner','-c','user.name=Fixture','-c','user.email=local@example.invalid',...args);
  }
  const id = await s.room('문구 고치기');
  for (const [job, words] of Object.entries({
    alpha:'rev-parse --verify HEAD',beta:'ls-files --stage',gamma:'logs/HEAD',
    delta:'ls-files -t',epsilon:'--others --ignored',zeta:'ls-tree',eta:'--show-toplevel',
  })) {
    s.job(job,{'inner/page.txt':job + '\n','shared.txt':job + '\n'});
    s.hold(job);
    const runId = await s.ask(id,job);
    await s.ready(job);
    const happened = s.disturb(words);
    s.release(job);
    assert.equal((await s.settled(id,runId)).run.status,'done');
    assert.ok(happened(),words);
    const list = await plan(s,id,runId);
    assert.deepEqual([names(list),list.moved],[['inner/page.txt','shared.txt'],false],words);
    await undo(s,id,runId);
    assert.equal(s.text('inner/page.txt'),'old\n');
    assert.equal(s.text('shared.txt'),'one\ntwo\nthree\nfour\nfive\n');
  }
});

test('edits that ended while nothing could be saved can be undone later', async t => {
  const s = await studio(t);
  const store = join(s.dir,'projects',createHash('sha256').update(s.root).digest('hex'));
  const records = join(store,'native-rooms.json');
  const undos = () => readdirSync(store).filter(name => name.startsWith('undo-')).length;
  const failed = async () => (await s.api('storage')).health === 'error';
  const other = await s.room('다른 세션');
  const rename = extra => s.api('rooms/' + other + '/rename',{body:{name:'새 이름'},...extra});
  const blocked = () => {
    renameSync(records,records + '.held');
    mkdirSync(records);
  };
  const free = () => {
    rmdirSync(records);
    renameSync(records + '.held',records);
  };
  const full = () => chmodSync(store,0o500);
  const empty = () => existsSync(store) && chmodSync(store,0o700);
  t.after(empty);
  for (const [job, close, open, stopped] of [
    ['alpha',blocked,free],
    // The agent is still at work when another failure stops everything.
    ['beta',blocked,free,true],
    // Not even the earlier versions of the files can be put down.
    ['gamma',full,empty],
  ]) {
    const id = await s.room(job);
    s.job(job,{'shared.txt':job + '\n'});
    s.hold(job);
    const runId = await s.ask(id,job);
    await s.ready(job);
    const before = undos();
    close();
    if (stopped) await rename({status:503});
    else s.release(job);
    await s.until(failed);
    if (close === blocked) await s.until(() => undos() > before);
    else await delay(1500);
    await delay(200);
    assert.equal(undos() > before,close === blocked);
    open();
    // Any request that saves something settles the run.
    await rename();

    const {run} = await s.settled(id,runId);
    assert.deepEqual([run.status,run.error],['stopped','SAVE_FAILED']);
    assert.deepEqual(names(await plan(s,id,runId)),['shared.txt'],job);
    await undo(s,id,runId);
    assert.equal(s.text('shared.txt'),'one\ntwo\nthree\nfour\nfive\n');
    assert.equal((await s.api('storage')).health,'ok');
    const {messages} = await s.api('rooms/' + id);
    assert.ok(messages.every(message => !/앱에서 되돌릴 수 없습니다/u.test(message.text)));
    // The run tries to end once more by itself.
    await delay(1500);
    assert.equal((await s.api('rooms/' + id)).run.error,'RESTORED');
  }
});

test('a run without a way back says so once and names its files', async t => {
  const s = await studio(t,{repository:false});
  const id = await s.room('메모 정리');
  for (const name of ['alpha','beta']) {
    s.job(name,{'shared.txt':name + '\n'});
    const {run} = await s.settled(id,await s.ask(id,name));
    assert.equal(run.status,'done',run.error);
  }
  const {messages} = await s.api('rooms/' + id);
  const notes = messages.filter(message => /앱에서 되돌릴 수 없습니다/u.test(message.text));
  assert.equal(notes.length,1);
  assert.match(notes[0].text,/Git 저장소가 아닌 폴더/u);
});

const MANY = Array.from({length:240},(_, i) => 'part-' + String(i).padStart(3,'0') + '.txt');
const each = (names, content) => Object.fromEntries(names.map(name => [name,content]));

// Many files, one of them with a line that is saved nowhere else.
async function large(s) {
  for (const name of MANY) s.put(name,'old\n');
  s.git('add','.');
  s.git('-c','user.name=Fixture','-c','user.email=local@example.invalid','commit','-qm','many');
  s.put('part-200.txt','old\nmy unsaved line\n');
  const before = () => MANY.map(name => s.text(name)).join('');
  return {before,all:before()};
}

const finished = (s, id) => s.until(async () => {
  const view = await s.api('rooms/' + id);
  if (!['running','stopping'].includes(view.run.status)) return view;
});

// The result of a private copy, up to the moment when the app publishes it.
async function reviewed(s, files) {
  const id = await s.room('여러 파일 고치기');
  s.job('alpha',files);
  s.hold('alpha');
  const runId = await s.ask(id,'alpha',{isolate:true});
  await s.ready('alpha');
  return {id,runId};
}

test('an app that ends while a result arrives leaves every file as it was', async t => {
  const s = await studio(t);
  const {before, all} = await large(s);
  const head = s.git('rev-parse','HEAD');
  const {id, runId} = await reviewed(s,each(MANY,'agent\n'));
  s.release('alpha');
  await s.crash('part-000.txt');

  assert.equal(before(),all);
  assert.equal(s.git('status','--porcelain'),'M part-200.txt');
  assert.equal(s.git('rev-parse','HEAD'),head);
  assert.ok(!readdirSync(s.root).some(name => name.startsWith('.quorum-')));
  const {messages} = await s.api('rooms/' + id);
  assert.match(messages.at(-1).text,/반영하다가 중간에 끊겼습니다/u);

  // The same work goes on and has a way back.
  await s.again(id);
  const {run} = await finished(s,id);
  assert.equal(run.status,'done',run.error);
  assert.equal(before(),MANY.map(() => 'agent\n').join(''));
  await undo(s,id,run.id);
  assert.equal(before(),all);
});

test('an app that ends in the middle of an undo leaves nothing half way', async t => {
  const s = await studio(t);
  const {before, all} = await large(s);
  const names = MANY.slice(100);
  const id = await s.room('여러 파일 고치기');
  s.job('alpha',each(names,'agent\n'));
  const {run} = await s.settled(id,await s.ask(id,'alpha'));
  assert.equal(run.status,'done',run.error);
  const changed = before();
  const undoing = undo(s,id,run.id).catch(() => {});
  await new Promise(resolve => setTimeout(resolve,0));
  await s.crash('part-100.txt');
  await undoing;

  assert.equal(before(),changed);
  assert.ok(!s.git('status','--porcelain').includes('.quorum-'));
  const {messages} = await s.api('rooms/' + id);
  assert.match(messages.at(-1).text,/되돌리다가 중간에 끊겼습니다/u);
  await undo(s,id,run.id);
  assert.equal(before(),all);
});

test('a folder that takes no files costs the project nothing', async t => {
  const s = await studio(t);
  const locked = join(s.root,'locked');
  mkdirSync(locked);
  s.put('locked/page.txt','old\n');
  s.git('add','.');
  s.git('-c','user.name=Fixture','-c','user.email=local@example.invalid','commit','-qm','page');
  s.put('a.txt','my unsaved file\n');
  const {id} = await reviewed(s,{'a.txt':'agent\n','locked/page.txt':'agent\n','shared.txt':'agent\n'});
  chmodSync(locked,0o500);
  s.release('alpha');
  const {run} = await finished(s,id);
  chmodSync(locked,0o700);
  assert.equal(run.error,'WORKTREE_FAILED');
  const {messages} = await s.api('rooms/' + id);
  assert.match(messages.at(-1).text,/저장 공간과 폴더 권한을 확인한 뒤 다시 시도하세요/u);
  assert.equal(s.text('a.txt'),'my unsaved file\n');
  assert.equal(s.git('status','--porcelain'),'?? a.txt');
});
