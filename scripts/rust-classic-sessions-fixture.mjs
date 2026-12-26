// Several sessions of one real project. Only the provider is scripted; Git,
// permissions, files and room state are real.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {existsSync, readFileSync, rmSync, symlinkSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';

// A request names its job. `<job>.json` holds one set of files per editing
// turn: a text, null for a file to remove, or {run, text} for one that a
// command changes without naming it. An editor waits before its first change
// while `start-<job>` exists, and stays busy after it while `hold-<job>` exists.
async function provider() {
  const fs = require('node:fs');
  const args = process.argv.slice(2);
  const emit = row => console.log(JSON.stringify(row));
  if (args.join(' ') === 'auth status --json') return emit({loggedIn:true});
  const flag = name => args.includes(name) && args[args.indexOf(name) + 1];
  const prompt = fs.readFileSync(0,'utf8');
  const job = prompt.match(/job-[a-z]+/gu)?.at(-1).slice(4);
  const fields = JSON.parse(flag('--json-schema') || '{}').properties ?? {};
  const role = (flag('--tools') || '').includes('Edit') ? 'edit'
    : fields.verdict ? 'review' : fields.action ? 'decide' : 'read';
  const at = name => __dirname + '/' + name;
  const wait = async name => {
    while (fs.existsSync(at(name))) await new Promise(resolve => setTimeout(resolve,20));
  };
  const shared = fs.existsSync('shared.txt') ? fs.readFileSync('shared.txt','utf8') : null;
  fs.appendFileSync(at(job + '.log'), JSON.stringify({role, dir:process.cwd(), shared, prompt, args}) + '\n');
  if (role === 'edit') {
    await wait('start-' + job);
    const queue = JSON.parse(fs.readFileSync(at(job + '.json'),'utf8'));
    const files = queue.shift() ?? {};
    fs.writeFileSync(at(job + '.json'), JSON.stringify(queue));
    for (const [name, content] of Object.entries(files)) {
      const tool = content?.run ? {name:'Bash', input:{command:content.run}} : {name:'Write', input:{file_path:name}};
      emit({type:'assistant', message:{content:[{type:'tool_use', ...tool}]}});
      if (content === null) { fs.rmSync(name); continue; }
      fs.mkdirSync(require('node:path').dirname(name), {recursive:true});
      fs.writeFileSync(name, content.text ?? content);
    }
    fs.writeFileSync(at(job + '.ready'), '');
  }
  if (role !== 'review') await wait('hold-' + job);
  if (role === 'decide') {
    return emit({type:'result', structured_output:JSON.parse(fs.readFileSync(at(job + '.decision'),'utf8'))});
  }
  const ids = fields.checks?.items.properties.id.enum ?? [];
  // A schedule asks for its verdict in the text.
  const result = '확인했습니다.' + (role === 'edit' && !flag('--json-schema') ? '\nHABLYU_RESULT done' : '');
  emit({type:'result', session_id:job + '-' + role, result, structured_output:role === 'review'
    ? {message:'변경한 내용을 확인했습니다.',verdict:'PASS',findings:[],checks:ids.map(id => ({id,status:'passed',evidence:'shared.txt'}))}
    : {message:'요청한 내용을 마쳤습니다.',status:'done',reason:'none',need:''}});
}

export async function studio(t, {repository = true, names} = {}) {
  const f = fixture(t,{names});
  const root = f.projects[0].root;
  const binary = execFileSync('/bin/sh',['-c','command -v git'],{encoding:'utf8'}).trim();
  symlinkSync(binary,join(f.home,'git'));
  const git = (...args) => execFileSync(binary,args,{
    cwd:root,env:{HOME:f.home,PATH:f.home,GIT_CONFIG_NOSYSTEM:'1'},encoding:'utf8',timeout:5000,
  }).trim();
  const put = (name, content = '') => writeFileSync(join(root,name),content);
  const text = name => readFileSync(join(root,name),'utf8');
  put('shared.txt','one\ntwo\nthree\nfour\nfive\n');
  if (repository) {
    git('init','-q','--initial-branch=main');
    git('add','.');
    git('-c','user.name=Fixture','-c','user.email=local@example.invalid','commit','-qm','base');
  }
  writeFileSync(join(f.home,'claude'),'#!' + process.execPath + '\n(' + provider.toString() + ')();\n',{mode:0o700});

  let {classic, close, child} = await f.start();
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
  // Every Git command with these words does this first.
  const before = (words, step) => {
    rmSync(join(f.home,'git'));
    writeFileSync(join(f.home,'git'),[
      '#!/bin/sh',
      `case "$*" in *"${words}"*) ${step};; esac`,
      `exec "${binary}" "$@"`,
    ].join('\n') + '\n',{mode:0o700});
  };
  // The next Git commands with these words fail, as on a busy machine. The
  // first ones can still work.
  const disturb = (words, times = 1, first = 0) => {
    const flags = (kind, length) => Array.from({length},(_, i) => join(f.home,kind + '-' + i));
    const [good, bad] = [flags('undisturbed',first),flags('disturb',times)];
    for (const flag of [...good,...bad]) writeFileSync(flag,'');
    const taken = list => list.map(flag => `/bin/rm "${flag}" 2>/dev/null`).join(' || ') || 'false';
    before(words,`if ${taken(good)}; then :; elif ${taken(bad)}; then exit 128; fi`);
    return () => !bad.some(existsSync);
  };
  // The button that lets a run go on after a failure.
  const again = async id => {
    const {messages} = await api('rooms/' + id);
    const {id:messageId, taskId} = messages.findLast(message => message.failure?.retryable);
    const [action, body] = taskId ? ['retry-task',{taskId}] : ['retry-message',{messageId}];
    await api('rooms/' + id + '/' + action,{body,status:202});
  };
  // A session at work on the project itself, before its first change.
  const editing = async (id, name, ...turns) => {
    job(name,...turns);
    hold(name,'start');
    const runId = await ask(id,name);
    await until(() => existsSync(join(f.home,name + '.log')));
    return runId;
  };
  const settled = (id, runId) => until(async () => {
    const view = await api('rooms/' + id);
    if (view.run?.id === runId && !['running','stopping'].includes(view.run.status)) return view;
  });
  const calls = name => readFileSync(join(f.home,name + '.log'),'utf8').trim().split('\n').map(line => JSON.parse(line));
  const restart = async () => {
    await close();
    ({classic, close, child} = await f.start());
  };
  // The app ends without a chance to finish anything, as soon as this file
  // of the project is another one.
  const crash = async name => {
    const now = () => {
      try { return text(name); } catch { return null; }
    };
    const old = now(), end = Date.now() + 20000;
    // A request of the test may still have to open its connection.
    while (now() === old) {
      if (Date.now() > end) assert.fail(name + ' did not change');
      await new Promise(resolve => setImmediate(resolve));
    }
    child.kill('SIGKILL');
    await restart();
  };
  // The same, but at the moment when it asks Git for something. Git never gets
  // to do it.
  const crashBefore = words => {
    const [wait, reached] = ['wait','reached'].map(name => join(f.home,name));
    writeFileSync(wait,'');
    before(words,`: > "${reached}"; while [ -e "${wait}" ]; do /bin/sleep 0.02; done; exit 128`);
    return async () => {
      await until(() => existsSync(reached));
      child.kill('SIGKILL');
      rmSync(wait);
      before('no such words',':');
      await restart();
    };
  };
  return {...f,root,git,put,text,api,room,job,hold,release,ready,ask,again,before,disturb,editing,settled,calls,until,restart,crash,crashBefore};
}
