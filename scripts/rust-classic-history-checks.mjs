// A file is known when the last commit has it. Being in the index proves
// nothing: anybody can stage a file, and the app announces new ones there.
// Only the provider is scripted; Git, files and room state are real.
import assert from 'node:assert/strict';
import {existsSync, mkdirSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync} from 'node:fs';
import {dirname, join} from 'node:path';
import test from 'node:test';
import {studio} from './rust-classic-sessions-fixture.mjs';

async function project(t) {
  const s = await studio(t);
  s.git('config','user.name','Fixture');
  s.git('config','user.email','local@example.invalid');
  const put = (name, content) => {
    mkdirSync(dirname(join(s.root,name)),{recursive:true});
    s.put(name,content);
  };
  const save = () => {
    s.git('add','-A');
    s.git('commit','-qm','save');
  };
  return {...s,put,save};
}

// Every file that the app keeps for itself, in one text.
function kept(s, dir = s.dir) {
  return readdirSync(dir,{withFileTypes:true}).map(entry => {
    const path = join(dir,entry.name);
    if (entry.isDirectory()) return entry.name === 'worktrees' ? '' : kept(s,path);
    return entry.isFile() ? readFileSync(path,'latin1') : '';
  }).join('\n');
}

const index = s => [s.git('status','--porcelain','--untracked-files=all'),s.git('ls-files','--stage')];
const paths = rows => rows.map(row => row.path).sort();

test('a commit that does not happen brings no new file into the index', async t => {
  const s = await project(t);
  const id = await s.room('저장');
  const commit = (body, status = 200) => s.api('rooms/' + id + '/git-commit',{body:{message:'저장',...body},status});
  // Work of the user in every state, and new files.
  s.put('shared.txt','staged\n');
  s.put('mine.txt','mine\n');
  s.git('add','shared.txt','mine.txt');
  s.put('shared.txt','staged\nand more\n');
  for (const name of ['.npmrc','.mcp.json','new.txt']) s.put(name,'token\n');
  const before = index(s), files = ['.mcp.json','new.txt','shared.txt'];

  // Another program holds the branch.
  const lock = join(s.root,'.git/refs/heads/main.lock');
  writeFileSync(lock,'');
  assert.equal((await commit({files},409)).code,'GIT_COMMIT');
  assert.deepEqual(index(s),before);
  rmSync(lock);

  // The app ends between the two commands.
  const crash = s.crashBefore('commit --only');
  const cut = commit({files}).catch(() => {});
  await crash();
  await cut;
  assert.deepEqual(index(s),before);
  assert.equal(s.git('rev-list','--count','HEAD'),'1');

  // So the next commit still asks about them.
  const {filesCommitted, leftOut} = await commit({});
  assert.deepEqual(filesCommitted.sort(),['mine.txt','new.txt','shared.txt']);
  assert.deepEqual(paths(leftOut),['.mcp.json','.npmrc']);
  assert.equal(s.git('status','--porcelain'),'?? .mcp.json\n?? .npmrc');
});

test('a login that is only staged is not stored, shown or sent anywhere', async t => {
  const s = await project(t);
  s.put('site/.npmrc','registry=old\n');
  s.save();
  const secret = ['.npmrc','prod.tfvars'];
  for (const name of secret) s.put(name,'first-token\n');
  s.git('add','.npmrc');
  s.git('add','--intent-to-add','prod.tfvars');
  const id = await s.room('주소 바꾸기');
  const path = 'rooms/' + id + '/';
  s.job('alpha',{'.npmrc':'second-token\n','prod.tfvars':'second-token\n','site/.npmrc':'registry=new\n','shared.txt':'agent\n'});
  const {run, messages} = await s.settled(id,await s.ask(id,'alpha'));
  assert.equal(run.status,'done',run.error);

  // Named before the run, and as something that has no way back after it.
  const at = pattern => messages.findIndex(message => pattern.test(message.text));
  const warned = at(/앱이 내용을 저장하지 않는 파일이 있습니다\..*\.npmrc, prod\.tfvars/u);
  assert.ok(warned >= 0 && warned < at(/요청한 내용을 마쳤습니다/u));
  const list = await s.api(path + 'rollback?runId=' + run.id);
  assert.deepEqual(paths(list.files),['shared.txt','site/.npmrc']);
  assert.deepEqual(paths(list.unrecorded),secret);

  const encoded = ['first-token\n','second-token\n'].map(text => Buffer.from(text).toString('base64'));
  const stored = kept(s);
  for (const text of ['first-token','second-token',...encoded]) assert.ok(!stored.includes(text));
  assert.ok(stored.includes(Buffer.from('registry=new\n').toString('base64')));
  for (const {prompt} of s.calls('alpha')) assert.ok(!prompt.includes('-token'));
  const diff = async (name, run = '') => {
    const {kind, content} = await s.api(path + 'diff?path=' + encodeURIComponent(name) + run);
    return [kind,content];
  };
  for (const name of secret) assert.deepEqual(await diff(name),['denied','']);

  // The same name with a history is a file like any other.
  assert.match((await diff('site/.npmrc'))[1],/-registry=old\n\+registry=new/u);
  assert.match((await diff('site/.npmrc','&runId=' + run.id))[1],/-registry=old\n\+registry=new/u);
  await s.api(path + 'rollback',{body:{runId:run.id,confirmed:true,files:['site/.npmrc']}});
  assert.equal(s.text('site/.npmrc'),'registry=old\n');
  assert.equal(s.text('.npmrc'),'second-token\n');
});

test('the commit of a private copy waits for a new hidden file, and nothing else does', async t => {
  const s = await project(t);
  const id = await s.room('도구 추가');
  const path = 'rooms/' + id + '/';
  const files = {'.tool/session.json':'{}\n','shared.txt':'agent\n'};
  s.job('alpha',files);
  const {run, messages} = await s.settled(id,await s.ask(id,'alpha',{isolate:true}));
  assert.equal(run.status,'done',run.error);
  assert.equal(s.git('rev-list','--count','HEAD'),'1');
  assert.equal(s.git('status','--porcelain','--untracked-files=all'),'M shared.txt\n?? .tool/session.json');
  assert.match(messages.map(message => message.text).join('\n'),/커밋하지 않고 프로젝트 파일에만 반영했습니다\..*\.tool\/session\.json/u);
  const review = s.calls('alpha').find(call => call.role === 'review');
  assert.match(review.prompt,/새 숨김 파일이 생겼습니다\..*\["\.tool\/session\.json"\]/u);
  assert.deepEqual(paths(run.uncommitted),['.tool/session.json']);

  // The user agrees by picking it.
  const {filesCommitted, room} = await s.api(path + 'git-commit',{body:{message:'도구',files:Object.keys(files)}});
  assert.deepEqual(filesCommitted.sort(),Object.keys(files));
  assert.equal(room.run.uncommitted,undefined);
  // Now it has a history, and the next result is committed as chosen.
  s.job('beta',{'.tool/session.json':'{"a":1}\n'});
  const next = await s.settled(id,await s.ask(id,'beta',{isolate:true}));
  assert.equal(next.run.status,'done',next.run.error);
  assert.equal(s.git('rev-list','--count','HEAD'),'3');
  assert.equal(s.git('status','--porcelain'),'');
});

test('a selected branch is merged after the user agreed to the files that a commit asks about', async t => {
  const s = await project(t);
  const id = await s.room('브랜치 병합');
  const beside = join(realpathSync(s.home),'beside');
  s.git('worktree','add','-q','-b','topic','--',beside);
  for (const name of ['.mcp.json','feature.txt']) writeFileSync(join(beside,name),'new\n');
  s.git('-C',beside,'add','-A');
  s.git('-C',beside,'commit','-qm','topic');
  const path = 'rooms/' + id + '/worktree-merge';
  const shown = await s.api(path + '?worktree=' + encodeURIComponent(beside));
  assert.deepEqual([shown.canMerge,paths(shown.undecided)],[true,['.mcp.json']]);
  const refused = await s.api(path,{body:{worktree:beside},status:409});
  assert.equal(refused.code,'COMMIT_CONFIRM');
  assert.match(refused.error,/해당 파일: \.mcp\.json/u);
  assert.ok(!existsSync(join(s.root,'feature.txt')));
  const {merged} = await s.api(path,{body:{worktree:beside,commitFiles:['.mcp.json']}});
  assert.equal(merged,true);
  assert.equal(s.text('.mcp.json'),'new\n');
  assert.equal(s.git('status','--porcelain'),'');
});
