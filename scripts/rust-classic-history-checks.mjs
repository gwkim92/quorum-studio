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
