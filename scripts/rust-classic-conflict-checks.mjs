// Only the provider is scripted. The installed host owns the workflow,
// permissions and room state in the fixture's private HOME.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {readFileSync, symlinkSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';

function provider() {
  const fs = require('node:fs');
  const args = process.argv.slice(2);
  const emit = row => console.log(JSON.stringify(row));
  if (args.join(' ') === 'auth status --json') return emit({loggedIn:true});
  const flag = name => args.includes(name) && args[args.indexOf(name) + 1];
  const schema = JSON.parse(flag('--json-schema'));
  const tools = flag('--tools');
  const call = {
    schema, tools, permission:flag('--permission-mode'), resumed:args.includes('--resume'),
    servers:Object.keys(JSON.parse(flag('--mcp-config')).mcpServers),
    prompt:fs.readFileSync(0,'utf8'),
  };
  // Record unexpected calls before rejecting them. Never run a project command.
  fs.appendFileSync(__dirname + '/calls', JSON.stringify(call) + '\n');
  const file = __dirname + '/queue';
  const queue = JSON.parse(fs.readFileSync(file,'utf8'));
  const response = queue.replies.shift();
  if (!response) process.exit(2);
  const edit = tools.includes('Edit') && queue.edits.shift();
  fs.writeFileSync(file, JSON.stringify(queue));
  if (tools.includes('Edit') && process.cwd() !== queue.root) process.exit(3);
  if (edit) fs.appendFileSync(edit,'partial\n');
  if (queue.drift && response.route) fs.writeFileSync('other.txt','user edit');
  if (!queue.unchanged && tools.includes('Edit') && response.status === 'done') fs.appendFileSync('result.txt','added\n');
  emit({type:'result', session_id:tools.includes('Edit') ? 'writer' : 'reader', structured_output:response});
}

const conflict = {message:'첫 줄에 보존해야 할 기록이 있습니다.',status:'blocked',reason:'conflict',need:''};
const workspace = {route:'workspace',evidence:'result.txt:1 original',alternative:'첫 줄을 유지하고 끝에 추가합니다.',
  nextStep:'result.txt 마지막에 added 한 줄을 덧붙입니다.'};
const done = {message:'기존 기록 아래에 새 줄을 추가했습니다.',status:'done',reason:'none',need:''};
const review = {message:'기존 기록과 새 줄을 확인했습니다.',verdict:'PASS',findings:[],
  checks:[{id:'execute',status:'passed',evidence:'result.txt:2 added'}]};

async function finished(classic, path, runId) {
  for (let i = 0; i < 200; i++) {
    const room = await classic(path);
    if (room.run?.id === runId && !['running','stopping'].includes(room.run.status)) return room;
    await delay(40);
  }
  assert.fail('Timed out waiting for conflict handling in the isolated host');
}

function assertCalls(calls, replies, direct) {
  const stage = fields => fields?.route ? 'inspect' : fields?.verdict ? 'review' : fields?.status ? 'write' : 'unknown';
  assert.deepEqual(calls.map(c => stage(c.schema?.properties)), replies.map(stage));
  for (const [index, call] of calls.entries()) {
    if (stage(call.schema.properties) === 'write') {
      const full = direct && index === 0;
      assert.equal(call.permission, full ? 'bypassPermissions' : 'acceptEdits');
      assert.equal(call.tools, full ? 'Read,Glob,Grep,Edit,Write,Bash' : 'Read,Glob,Grep,Edit,Write');
    } else {
      assert.equal(call.permission,'dontAsk');
      assert.equal(call.tools,'Read,Glob,Grep');
      assert.equal(call.resumed,false);
    }
  }
  if (calls[1]) {
    const {schema, prompt, servers} = calls[1];
    const fields = ['alternative','evidence','nextStep','route'];
    assert.equal(schema.additionalProperties,false);
    assert.deepEqual(Object.keys(schema.properties).sort(),fields);
    assert.deepEqual(schema.required.toSorted(),fields);
    assert.deepEqual(schema.properties.route.enum.toSorted(),['blocked','decision','workspace']);
    assert.deepEqual(servers,[]);
    assert.ok(prompt.includes(replies[0].message));
  }
}

const offline = {GIT_CONFIG_NOSYSTEM:'1',GIT_ALLOW_PROTOCOL:'',GIT_TERMINAL_PROMPT:'0'};

function repository(home, root, files) {
  const binary = execFileSync('/bin/sh',['-c','command -v git'],{encoding:'utf8'}).trim();
  symlinkSync(binary,join(home,'git'));
  const git = (...args) => execFileSync(binary,['-c','core.hooksPath=/dev/null',...args],{
    cwd:root,env:{HOME:home,PATH:home,...offline},encoding:'utf8',timeout:5000,
  }).trim();
  git('init','-q','--initial-branch=fiture/local');
  for (const file of files) writeFileSync(join(root,file),'base\n');
  git('add','--','result.txt',...files);
  git('-c','user.name=Fixture','-c','user.email=local@example.invalid','commit','-qm','Initial fixture');
  // The original worktree is deliberately different from HEAD.
  writeFileSync(join(root,files[0]),'user edit\n');
  return git;
}

async function run(t, replies, {direct = false, edits = [], drift = false, unchanged = false} = {}) {
  const {home, projects, start} = fixture(t,{env:offline});
  const root = projects[0].root;
  const result = join(root,'result.txt');
  writeFileSync(result,'original\n');
  const git = edits.length ? repository(home,root,edits) : undefined;
  writeFileSync(join(home,'queue'),JSON.stringify({root,replies,edits,drift,unchanged}));
  writeFileSync(join(home,'calls'),'');
  writeFileSync(join(home,'claude'),'#!' + process.execPath + '\n(' + provider.toString() + ')();\n',{mode:0o700});
  const {classic} = await start();
  const settings = {name:'충돌 검토',workspace:root};
  const {id} = await classic('rooms',{body:settings,status:201});
  const path = 'rooms/' + id;
  const grant = direct ? {fullAccess:true,allowTestShell:true,nativeConfirmAccess:id} : {};
  await classic(path + '/settings',{body:{...settings,enabledAgents:['claude'],...grant}});
  const text = direct ? '@클로 프로젝트 절차에 따라 스테이징에 배포해 줘.'
    : edits.length ? '@클로 first.txt와 second.txt의 기록을 보완해 줘.' : '@클로 result.txt에 added를 기록해 줘.';
  const {runId} = await classic(path + '/message',{body:{mode:'work',text},status:202});
  const room = await finished(classic,path,runId);
  const calls = readFileSync(join(home,'calls'),'utf8').split('\n').filter(Boolean).map(line => JSON.parse(line));
  assertCalls(calls,replies,direct);
  assert.equal(room.tasks.length,1);
  assert.deepEqual(room.run.taskIds,[room.tasks[0].id]);
  assert.equal(readFileSync(result,'utf8'),!unchanged && replies.some(row => row.status === 'done') ? 'original\nadded\n' : 'original\n');
  return {room,calls,classic,path,git,root};
}

function assertBlocked(room, {reason,need}) {
  assert.equal(room.run.error,'TASK_BLOCKED');
  for (const item of [room.run,room.tasks[0]]) {
    assert.equal(item.status,'blocked');
    assert.equal(item.blockedReason,reason);
    assert.equal(item.blockedNeed,need || undefined);
  }
  assert.ok(!room.messages.some(m => m.reviewPassed));
}

test('workspace conflict tries one restricted alternative and reviews the same task once', async t => {
  const {room,calls} = await run(t,[conflict,workspace,done,review]);
  assert.ok(calls[2].prompt.includes(workspace.alternative));
  assert.deepEqual(calls[3].schema.properties.checks.items.properties.id.enum,['execute']);
  assert.equal(room.run.status,'done',room.run.error);
  assert.equal(room.tasks[0].status,'done');
  assert.equal(room.tasks[0].blockedReason,undefined);
  assert.ok(room.messages.some(m => m.runId === room.run.id && m.reviewPassed === true));
});

test('direct conflict exposes the alternative and required decision without replaying the privileged writer', async t => {
  const blocked = {...conflict,message:'배포 대상이 두 곳으로 지정되어 있습니다.',need:'userAction'};
  const decision = {route:'decision',evidence:'두 배포 대상의 설정이 다릅니다.',
    alternative:'기존 스테이징을 유지하고 후보 환경을 별도로 검증합니다.',nextStep:'배포할 환경을 A와 B 중에서 선택해 주세요.'};
  const {room,calls} = await run(t,[blocked,decision],{direct:true});
  assert.match(calls[0].prompt,/허용된 파이프라인/u);
  assert.doesNotMatch(calls[1].prompt,/허용된 파이프라인/u);
  assertBlocked(room,blocked);
  const visible = room.messages.filter(m => m.runId === room.run.id && m.author !== 'user').map(m => m.text).join('\n');
  assert.ok(visible.includes(decision.alternative));
  assert.ok(visible.includes(decision.nextStep));
});

test('a second conflict ends the task without another inspection or review', async t => {
  const again = {...conflict,message:'마지막 줄도 변경할 수 없습니다.'};
  const {room} = await run(t,[conflict,workspace,again]);
  assertBlocked(room,again);
});

test('one restore-step undoes both blocked writers and preserves pre-existing edits', async t => {
  const edits = ['first.txt','second.txt'];
  const first = {...conflict,message:'첫 번째 기록은 보완했지만 두 번째 기록의 형식이 다릅니다.'};
  const inspect = {...workspace,evidence:'first.txt:2 partial',nextStep:'second.txt에 누락된 항목만 추가합니다.'};
  const again = {...conflict,message:'두 번째 기록을 보완했지만 필요한 확인 값이 없습니다.'};
  const {room,classic,path,git,root} = await run(t,[first,inspect,again],{edits});
  assertBlocked(room,again);
  const contents = () => edits.map(file => readFileSync(join(root,file),'utf8'));
  assert.deepEqual(contents(),['user edit\npartial\n','base\npartial\n']);
  assert.deepEqual(room.run.changes.files.map(f => f.path).sort(),edits);
  const body = {runId:room.run.id,taskId:room.tasks[0].id,confirm:true};
  assert.equal(room.run.resumePoint.taskId,body.taskId);
  const restored = await classic(path + '/restore-step',{body});
  assert.deepEqual(contents(),['user edit\n','base\n']);
  assert.equal(git('status','--porcelain'),'M first.txt');
  assert.equal(restored.run.checkpoint,undefined);
  assert.equal(restored.run.resumePoint,undefined);
});

for (const [reason,need] of [['permission','testShell'],['conflict','fullAccess']]) {
  test('a writer requesting ' + need + ' stays blocked without additional calls', async t => {
    const blocked = {...conflict,reason,need,message:'작업에 추가 권한이 필요합니다.'};
    const {room} = await run(t,[blocked]);
    assertBlocked(room,blocked);
  });
}

for (const [label,reply] of [
  ['blocked',{...workspace,route:'blocked'}],
  ['incomplete',{...workspace,nextStep:'   '}],
]) {
  test('conflict inspection cannot authorize another write when ' + label, async t => {
    const {room} = await run(t,[conflict,reply]);
    assertBlocked(room,conflict);
  });
}

test('a workspace proposal never cancels an explicit user decision', async t => {
  const pending = {...conflict,need:'userAction'};
  const {room} = await run(t,[pending,workspace]);
  assertBlocked(room,pending);
});

test('a workspace proposal never replays a full access executor', async t => {
  const {room} = await run(t,[conflict,workspace],{direct:true});
  assertBlocked(room,conflict);
});

test('a file change during inspection invalidates the proposal', async t => {
  const {room,root} = await run(t,[conflict,workspace],{drift:true});
  assertBlocked(room,conflict);
  assert.equal(readFileSync(join(root,'other.txt'),'utf8'),'user edit');
  assert.ok(room.messages.some(m => m.text.includes('WORKSPACE_CHANGED')));
});

test('an unsubstantiated completion cannot advance to independent review', async t => {
  const {room} = await run(t,[conflict,workspace,done],{unchanged:true});
  assertBlocked(room,conflict);
  assert.ok(room.messages.some(m => m.text.includes('TASK_UNVERIFIED')));
});
