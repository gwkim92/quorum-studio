// What a run changed, and the way back from it, in projects that make that
// hard. Only the provider is scripted; Git, files and room state are real.
import assert from 'node:assert/strict';
import test from 'node:test';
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
