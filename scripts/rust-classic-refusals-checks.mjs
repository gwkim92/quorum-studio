// A refused request says in a sentence what stands in the way and names it.
// Only the provider is scripted; Git, files and room state are real.
import assert from 'node:assert/strict';
import {chmodSync, existsSync, mkdirSync, readFileSync, renameSync, rmSync} from 'node:fs';
import {createHash} from 'node:crypto';
import {join} from 'node:path';
import test from 'node:test';
import {studio} from './rust-classic-sessions-fixture.mjs';

// Every answer goes through here: a code alone helps nobody.
const speaking = s => async (path, body, status, code, words = /[가-힣](?:습니다|세요)\./u) => {
  const answer = await s.api(path,{body,status});
  assert.equal(answer.code,code,path + ' ' + answer.error);
  assert.match(answer.error,words,path);
  return answer;
};

test('every request that needs the project folder says that it is missing', async t => {
  const s = await studio(t);
  const id = await s.room('정리'), refused = speaking(s);
  s.job('alpha',{'shared.txt':'agent\n'});
  const runId = await s.ask(id,'alpha',{isolate:true});
  const {run} = await s.settled(id,runId);
  assert.equal(run.status,'done',run.error);
  const away = s.root + ' elsewhere';
  renameSync(s.root,away);
  const confirmed = {confirmed:true}, worktree = 'unknown';
  for (const [path, body] of [
    ['git-info'],['git-workflow'],['diff?path=shared.txt'],['diff?path=shared.txt&runId=' + runId],
    ['rollback?runId=' + runId],['worktree-merge?worktree=' + worktree],
    ['rollback',{runId,...confirmed}],['restore-file',{path:'shared.txt',runId,...confirmed}],
    ['git-commit',{message:'저장'}],['worktree-merge',{worktree,...confirmed}],
    ['worktree-keep',{worktree}],['worktree-remerge',{worktree}],['worktree-discard',{worktree,...confirmed}],
  ]) await refused('rooms/' + id + '/' + path,body,409,'PROJECT_FOLDER',/프로젝트 폴더를 찾을 수 없습니다/u);
  renameSync(away,s.root);
  await s.api('rooms/' + id + '/git-info');
});

test('a request that cannot be saved says so and works again later', async t => {
  if (process.getuid() === 0) return t.skip('root ignores permissions');
  const s = await studio(t);
  const id = await s.room('저장'), refused = speaking(s);
  s.job('alpha',{'shared.txt':'agent\n'});
  const store = join(s.dir,'projects',createHash('sha256').update(s.root).digest('hex'));
  t.after(() => existsSync(store) && chmodSync(store,0o700));
  chmodSync(store,0o500);
  const message = {mode:'work',text:'@클로 job-alpha 고쳐 줘.'};
  await refused('rooms/' + id + '/message',message,503,'SAVE_FAILED',/저장하지 못했습니다/u);
  await refused('rooms/' + id + '/rename',{name:'새 이름'},503,'SAVE_FAILED',/저장하지 못했습니다/u);
  assert.equal(s.text('shared.txt'),'one\ntwo\nthree\nfour\nfive\n');
  chmodSync(store,0o700);
  const {run} = await s.settled(id,await s.ask(id,'alpha'));
  assert.equal(run.status,'done',run.error);
  assert.equal(s.text('shared.txt'),'agent\n');

  // What the user does with the files tries to save again as well.
  const undo = {runId:run.id,confirmed:true};
  chmodSync(store,0o500);
  await refused('rooms/' + id + '/rename',{name:'새 이름'},503,'SAVE_FAILED',/저장하지 못했습니다/u);
  await refused('rooms/' + id + '/rollback',undo,503,'SAVE_FAILED',/저장하지 못했습니다/u);
  assert.equal(s.text('shared.txt'),'agent\n');
  chmodSync(store,0o700);
  await s.api('rooms/' + id + '/rollback',{body:undo});
  assert.equal(s.text('shared.txt'),'one\ntwo\nthree\nfour\nfive\n');
});

test('a commit says what is missing', async t => {
  const s = await studio(t,{repository:false});
  const id = await s.room('커밋'), refused = speaking(s);
  const commit = (code, words, body = {}) =>
    refused('rooms/' + id + '/git-commit',{message:'저장',...body},409,code,words);
  await commit('GIT_ROOT_REQUIRED',/Git 저장소가 아닌 폴더입니다/u);

  s.git('init','-q','--initial-branch=main','..');
  await commit('GIT_ROOT_REQUIRED',/저장소의 최상위 폴더를 프로젝트로 추가하세요/u);
  rmSync(join(s.root,'../.git'),{recursive:true});

  s.git('init','-q','--initial-branch=main');
  s.git('config','user.name','Fixture');
  s.git('config','user.email','local@example.invalid');
  s.git('add','.');
  s.git('commit','-qm','base');
  s.put('shared.txt','changed\n');
  const wrong = await commit('STALE_RUN',/커밋할 변경이 없습니다.*other\.txt/u,{files:['other.txt']});
  assert.deepEqual(wrong.paths.map(row => row.path),['other.txt']);

  s.git('config','url.https://login@example.invalid/.insteadOf','x:');
  const setting = await commit('WORKTREE_UNSAFE',/Git 설정은 앱에서 다룰 수 없습니다.*해당 설정: url$/u);
  assert.doesNotMatch(JSON.stringify(setting),/login/u);
  s.git('config','--unset','url.https://login@example.invalid/.insteadOf');
  s.git('checkout','-q','--detach');
  await commit('GIT',/선택된 브랜치가 없어/u);
  assert.equal(s.git('log','-1','--format=%s'),'base');
  s.git('checkout','-q','main');
  await s.api('rooms/' + id + '/git-commit',{body:{message:'저장'}});
  assert.equal(s.git('log','-1','--format=%s'),'저장');
});

test('a comparison names a file that the run did not change, and never shows a secret', async t => {
  const s = await studio(t);
  const id = await s.room('비교'), refused = speaking(s);
  mkdirSync(join(s.root,'src'));
  s.put('src/mine.js','mine\n');
  s.job('alpha',{'shared.txt':'agent\n','.env':'TOKEN=1\n'});
  const {run} = await s.settled(id,await s.ask(id,'alpha'));
  assert.equal(run.status,'done',run.error);
  const diff = name => 'rooms/' + id + '/diff?path=' + encodeURIComponent(name) + '&runId=' + run.id;
  assert.match((await s.api(diff('shared.txt'))).content,/\+agent/u);
  const answer = await refused(diff('src/mine.js'),undefined,409,'UNDO_NO_RECORD',/이 실행이 이 파일을 바꾼 기록이 없습니다.*src\/mine\.js/u);
  assert.deepEqual(answer.paths.map(row => row.path),['src/mine.js']);
  const secret = await s.api(diff('.env'));
  assert.deepEqual([secret.kind,secret.content],['denied','']);
  assert.equal(readFileSync(join(s.root,'src/mine.js'),'utf8'),'mine\n');
});
