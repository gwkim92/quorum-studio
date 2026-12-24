// Files that are easy to overlook: those in a repository inside the project,
// settings that run by themselves, and secrets.
import assert from 'node:assert/strict';
import {existsSync, mkdirSync, writeFileSync} from 'node:fs';
import {dirname, join} from 'node:path';
import test from 'node:test';
import {studio} from './rust-classic-sessions-fixture.mjs';

test('edits inside another repository are listed, can be undone and never stay out of a commit silently', async t => {
  const s = await studio(t);
  s.git('config','user.name','Fixture');
  s.git('config','user.email','local@example.invalid');
  mkdirSync(s.root + '/libs/common',{recursive:true});
  s.put('libs/common/lib.js','lib\n');
  const inside = (...args) => s.git('-C','libs/common',...args);
  inside('init','-q','--initial-branch=main');
  for (const git of [inside, s.git]) {
    git('add','.');
    git('-c','user.name=Fixture','-c','user.email=local@example.invalid','commit','-qm','save');
  }
  const id = await s.room('공용 코드');
  const path = 'rooms/' + id + '/';
  assert.equal((await s.api(path + 'git-workflow')).skippedSensitive,0);

  s.job('alpha',{'libs/common/lib.js':'agent\n','shared.txt':'agent\n'});
  const {run} = await s.settled(id,await s.ask(id,'alpha'));
  const list = await s.api(path + 'rollback?runId=' + run.id);
  assert.deepEqual(list.files.map(file => file.path),['libs/common/lib.js','shared.txt']);
  assert.equal(list.partial,false);

  const left = view => view.leftOut.map(file => [file.path,file.reason,file.label]);
  const folder = ['libs/common/','repository','안에 있는 다른 Git 저장소'];
  assert.deepEqual(left(await s.api(path + 'git-workflow')),[folder]);
  assert.equal((await s.api(path + 'diff?path=' + encodeURIComponent(folder[0]))).kind,'unavailable');
  const commit = (body, status) => s.api(path + 'git-commit',{body:{message:'작업 저장',...body},status});
  const picked = await commit({files:[folder[0]]},409);
  assert.equal(picked.code,'COMMIT_UNSAFE');
  assert.match(picked.error,/그 저장소에서 따로 커밋하세요\. 해당 폴더: libs\/common\//u);
  const saved = await commit({},200);
  assert.deepEqual([saved.filesCommitted,left(saved)],[['shared.txt'],[folder]]);
  assert.ok(saved.room.messages.at(-1).text.includes('libs/common/'));
  const nothing = await commit({},409);
  assert.equal(nothing.code,'NO_CHANGES');
  assert.ok(nothing.error.includes('libs/common/'));

  await s.api(path + 'rollback',{body:{runId:run.id,files:['libs/common/lib.js']}});
  assert.equal(s.text('libs/common/lib.js'),'lib\n');
  assert.equal(inside('status','--porcelain'),'');
  assert.deepEqual(left(await s.api(path + 'git-workflow')),[]);
});

test('no look at a project starts a program that a repository inside it names', async t => {
  const s = await studio(t);
  s.git('config','user.name','Fixture');
  s.git('config','user.email','local@example.invalid');
  const mark = join(s.home,'started');
  const program = join(s.home,'program');
  writeFileSync(program,`#!/bin/sh\necho started >> '${mark}'\nexec cat\n`,{mode:0o700});
  mkdirSync(s.root + '/libs/common/deep',{recursive:true});
  const save = (...args) => s.git(...args,'-c','user.name=Fixture','-c','user.email=local@example.invalid','commit','-qm','save');
  for (const folder of ['libs/common/deep','libs/common','.']) {
    const inside = ['-C',folder];
    if (folder !== '.') s.git(...inside,'init','-q','--initial-branch=main');
    s.put(folder + '/.gitattributes','lib.js filter=x diff=x\n');
    s.put(folder + '/lib.js','one\n');
    s.git(...inside,'add','.');
    save(...inside);
    if (folder === '.') continue;
    for (const key of ['filter.x.clean','filter.x.smudge','core.fsmonitor','diff.external','diff.x.textconv']) {
      s.git(...inside,'config',key,program);
    }
    s.git(...inside,'config','diff.submodule','diff');
  }
  s.git('checkout','-q','-b','topic');
  // The same size: Git has to read such a file to tell.
  s.put('libs/common/lib.js','two\n');
  s.put('libs/common/deep/lib.js','two\n');
  const id = await s.room('공용 코드');
  const path = 'rooms/' + id + '/';
  const folders = async () => (await s.api(path + 'git-workflow')).leftOut.map(file => file.path);
  assert.deepEqual(await folders(),['libs/common/']);
  await s.api(path + 'git-info');

  // A run in the project, its commit and the way back. The commit stays: the
  // one before it refers to a repository inside.
  s.job('alpha',{'shared.txt':'alpha\n'});
  const {run} = await s.settled(id,await s.ask(id,'alpha'));
  assert.equal(run.status,'done',run.error);
  await s.api(path + 'diff?path=shared.txt');
  await s.api(path + 'git-commit',{body:{message:'작업 저장'}});
  const whole = {runId:run.id,confirmed:true,confirmedHead:s.git('rev-parse','HEAD').trim()};
  assert.equal((await s.api(path + 'rollback',{body:whole,status:409})).code,'UNDO_GIT_CHANGED');
  await s.api(path + 'rollback',{body:{runId:run.id,confirmed:true,files:['shared.txt']}});
  // And one in a copy.
  s.job('beta',{'beta.txt':'beta\n'});
  const beta = await s.settled(id,await s.ask(id,'beta',{isolate:true}));
  assert.equal(beta.run.status,'done',beta.run.error);
  assert.equal(s.text('beta.txt'),'beta\n');
  assert.deepEqual(await folders(),['libs/common/']);
  assert.equal(s.text('libs/common/deep/lib.js'),'two\n');
  assert.equal(existsSync(mark),false);
});

test('a reviewer hears which changed files run by themselves and which hold secrets', async t => {
  const s = await studio(t);
  s.put('.env','KEY=1\n');
  const id = await s.room('자동 배포');
  const files = {'.github/workflows/ci.yml':'on: push\n','.env':'KEY=2\n','shared.txt':'agent\n'};
  const reviews = [];
  for (const [job, extra] of [['alpha',{}],['beta',{isolate:true}]]) {
    s.job(job,files);
    await s.settled(id,await s.ask(id,job,extra));
    const review = s.calls(job).find(call => call.role === 'review');
    reviews.push(review.prompt);
    s.put('shared.txt','again\n');
    s.git('add','shared.txt');
    s.git('-c','user.name=Fixture','-c','user.email=local@example.invalid','commit','-qm','again');
    s.git('clean','-fdq','.github');
  }
  for (const prompt of reviews) {
    assert.match(prompt,/저절로 실행되는 설정이 바뀌었습니다\..*\["\.github\/workflows\/ci\.yml"\]/u);
    assert.ok(!prompt.includes('KEY='));
  }
  assert.match(reviews[0],/내용을 열거나 옮겨 적지 말고.*\["\.env"\]/u);
});

test('a new file that may hold a login gets into a commit only when the user picks it', async t => {
  const s = await studio(t);
  s.git('config','user.name','Fixture');
  s.git('config','user.email','local@example.invalid');
  const id = await s.room('새 설정');
  const path = 'rooms/' + id + '/';
  const logins = ['.config/gh/hosts.yml','.dev.vars','.secrets','deploy_key','passwords.txt'];
  const waiting = ['.mcp.json','.tool/state.json'];
  for (const name of [...logins,...waiting,'.nvmrc','plain.txt']) {
    mkdirSync(dirname(join(s.root,name)),{recursive:true});
    s.put(name,'VALUE\n');
  }
  const {files, leftOut} = await s.api(path + 'git-workflow');
  assert.deepEqual(files.map(file => file.path),['.nvmrc','plain.txt']);
  assert.deepEqual(leftOut.filter(file => file.hidden).map(file => file.path).sort(),logins);
  assert.deepEqual(leftOut.filter(file => !file.hidden).map(file => [file.path,file.label]),[
    ['.mcp.json','자동 실행 설정'],['.tool/state.json','새 숨김 파일'],
  ]);
  const shown = async name => (await s.api(path + 'diff?path=' + encodeURIComponent(name))).content;
  for (const name of logins) assert.equal(await shown(name),'',name);
  for (const name of waiting) assert.match(await shown(name),/VALUE/u,name);

  const commit = async (body, status) => (await s.api(path + 'git-commit',{body:{message:'저장',...body},status}));
  assert.deepEqual((await commit({},200)).filesCommitted,['.nvmrc','plain.txt']);
  assert.equal((await commit({files:['.secrets']},409)).code,'COMMIT_SECRET');
  assert.deepEqual((await commit({files:['.tool/state.json']},200)).filesCommitted,['.tool/state.json']);

  // None of them is copied to a place where it could be forgotten.
  s.job('alpha',{'shared.txt':'agent\n'});
  s.hold('alpha');
  const run = await s.ask(id,'alpha',{isolate:true});
  await s.ready('alpha');
  const [{dir}] = s.calls('alpha');
  assert.notEqual(dir,s.root);
  assert.ok(existsSync(join(dir,'plain.txt')));
  assert.deepEqual(logins.filter(name => existsSync(join(dir,name))),[]);
  s.release('alpha');
  await s.settled(id,run);
});
