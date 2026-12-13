import test from 'node:test';
import assert from 'node:assert/strict';
import { once } from 'node:events';
import { createServer } from 'node:http';
import { mkdir, mkdtemp, readFile, realpath, rm, symlink, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { setTimeout as wait } from 'node:timers/promises';
import { createSessionMail } from '../lib/session-mail.js';
import { createTurnProtocolService } from '../lib/turn-protocol-mcp.js';
import { createCollaboration } from '../lib/collaboration.js';
import { planLimitRecovery } from '../lib/usage-limit-recovery.js';

async function fixture(t) {
  const root = await realpath(await mkdtemp(join(tmpdir(),'quorum-mail-')));
  t.after(() => rm(root,{recursive:true,force:true}));
  const workspace = join(root,'project');
  await mkdir(workspace);
  const make = id => ({id,name:id,workspace,enabledAgents:['codex'],coordinator:'codex',sessions:{},messages:[],tasks:[],history:[],autoSessionMemory:false});
  const [a,b,c] = ['a','b','c'].map(make);
  const store = {data:{rooms:[a,b,c]}, save() {}};
  const engine = {isActive:() => false, start(r,opts) {r.run = {...opts,id:'r1',status:'running'};}};
  const files = join(root,'attachments');
  const input = {root:files,store,checkWorkspace:async () => {},checkWorktree:async () => undefined,publish(){},engine:() => engine};
  return {a,b,c,root,workspace,store,files,engine,input,mail:createSessionMail(input)};
}
const question = {action:'send', to:'b',kind:'question', text:'이 결과를 확인해 주세요.'};

test('실패한 세션 질문은 원래 협의에서만 재시도하고 프로젝트 메모리를 바꾸지 않는다', async t => {
  const {a,b,input,workspace,root,store} = await fixture(t);
  let app;
  const calls = [];
  const mail = createSessionMail({...input,engine:() => app});
  app = createCollaboration({store,mail,emptyWorkspace:join(root,'empty'),publish(){},publishDelta(){},
    async provider(agent, opts) {
      calls.push({agent,fullAccess:opts.fullAccess,writable:opts.writable});
      if (calls.length === 1) throw Error('일시적인 응답 오류');
      return '질문에 답했습니다.';
    }});
  Object.assign(b,{fullAccess:true,computerUse:true,autoSessionMemory:true,enabledAgents:['codex','claude']});
  const memory = join(workspace,'.quorum','memory.md');
  await mkdir(join(workspace,'.quorum'));
  await writeFile(memory,'원래 기록');
  async function finished() {
    for (let i=0;i<400 && app.isActive(b.id);i++) await wait(20);
    assert.equal(app.isActive(b.id),false);
    return mail.view(a).threads[0];
  }
  await mail.action(a,{...question,requestReply:true});
  const blocked = await finished();
  assert.equal(blocked.state,'blocked');
  const entry = b.messages.findLast(m => m.author === 'codex' && m.failure);
  assert.equal(entry.failure.retryable,false);
  entry.failure.retryable = true; // Older sessions may still display the generic retry button.
  assert.throws(() => app.retryMessage(b,entry.id),e => e.status === 409 && /세션 메시지/.test(e.message));
  const limited = {...b,autoResumeOnLimit:true,run:{...b.run,lastErrorClass:'usage_limit'}};
  assert.equal(planLimitRecovery({room:limited,justRecovered:[{agent:'codex'}]}),null);
  await mail.action(b,{action:'run',id:blocked.id,rev:blocked.rev,mode:'discuss'});
  const answered = await finished();
  assert.equal(answered.state,'replied');
  assert.equal(answered.id,blocked.id);
  assert.equal(mail.feed(a).at(-1).text,'질문에 답했습니다.');
  assert.equal(calls.length,2);
  assert.ok(calls.every(c => c.agent === 'codex' && !c.fullAccess && !c.writable));
  assert.equal(await readFile(memory,'utf8'),'원래 기록');
});

test('파일은 사본으로 보존하고 대상과 경로, 해시, 이전 답변, 저장 오류를 검사한다', async t => {
  const {a,b,c,mail,workspace,store,files} = await fixture(t);
  await writeFile(join(workspace,'a.txt'),'original');
  await symlink(join(workspace,'a.txt'),join(workspace,'other'));
  for (const p of ['other','/tmp/demo','../a','.env','id_rsa','missing']) {
    await assert.rejects(mail.action(a,{...question,paths:[p]}),{status:400});
  }
  await assert.rejects(mail.action(a,{...question,text:'password=private'}),{status:400});
  const thread = await mail.action(a,{...question,paths:['a.txt']});
  const f = thread.posts[0].files[0];
  await writeFile(join(workspace,'a.txt'),'modified');
  const {handle} = await mail.download(b,f.id);
  try { assert.equal(await handle.readFile('utf8'),'original'); } finally { await handle.close(); }
  await assert.rejects(mail.download(c,f.id),{status:404});
  await writeFile(join(files,f.thread,f.id,f.path),'tampered');
  await assert.rejects(mail.download(b,f.id),{status:409});
  const input = {id:thread.id,rev:thread.rev};
  await assert.rejects(mail.action(b,{...input,action:'run',mode:'discuss'}),{status:409});
  const reply = {action:'send',...input,kind:'reply',text:'확인했습니다.'};
  store.save = () => { throw Error('disk'); };
  await assert.rejects(mail.action(b,reply),/disk/u);
  assert.equal(mail.view(a).threads[0].posts.length,1);
  store.save = () => {};
  await mail.action(b,reply);
  await assert.rejects(mail.action(b,reply),{status:409});
  assert.equal(mail.summary(a).unread,1);
  b.workspace = 'elsewhere';
  assert.equal(mail.view(a).threads.length,0);
});

test('승인 범위는 다음 새 질문 하나이며 실행 중단 후 자동 재시작하지 않는다', async t => {
  const {a,b,c,mail,input} = await fixture(t);
  const tool = r => mail.tool(r,{id:'caller'},'codex',r.workspace,() => true);
  await mail.action(b,{action:'arm',from:'a'});
  const send = async (r,kind) => JSON.parse(await tool(r).invoke({...question,kind}));
  assert.equal((await send(c,'question')).state,'waiting');
  assert.equal((await send(a,'task')).state,'waiting');
  assert.equal(b.run,undefined);
  const t1 = await send(a,'question');
  assert.equal(t1.autoReply,true);
  assert.equal(b.run.mode,'discuss');
  assert.equal(b.run.computerUse,false);
  assert.equal(mail.tool(b,b.run,'codex',b.workspace,() => true),null);
  assert.equal((await send(a,'question')).state,'waiting');
  b.run.status='stopped';
  const restored = createSessionMail(input);
  restored.recover();
  const interrupted = restored.view(a).threads.find(x => x.id === t1.id);
  assert.equal(interrupted.state,'blocked');
  assert.equal(interrupted.posts[1].outcome,'blocked');
  assert.equal(restored.view(b).auto,undefined);
  restored.recover();
  assert.equal(restored.view(a).threads[0].posts.length,2);
});

test('에이전트 MCP가 같은 프로젝트에 질문하고 1회 답변을 받아 작업과 파일 회신까지 연결한다', {timeout:30000}, async t => {
  const {a,b,input,workspace,root,store} = await fixture(t);
  let engine, origin, sent, response, attached;
  const mail = createSessionMail({...input,engine:() => engine});
  const protocol = createTurnProtocolService({endpoint:() => origin});
  const server = createServer(protocol.handle);
  server.listen(0,'127.0.0.1');
  await once(server,'listening');
  t.after(() => server.close());
  origin = 'http://127.0.0.1:' + server.address().port;
  engine = createCollaboration({store,protocol,mail,emptyWorkspace:join(root,'empty'),publish(){},publishDelta(){},
    snapshot:async () => ({kind:'not-git'}),
    async provider(agent, opts) {
      const call = async args => {
        const res = await fetch(origin,{method:'POST',headers:{'content-type':'application/json',authorization:'Bearer '+opts.protocol.mcp.env.QUORUM_PROTOCOL_TOKEN},
          body:JSON.stringify({tool:'quorum_session_mail',args})});
        const data = await res.json();
        assert.equal(res.status,200,data.error);
        return data.text;
      };
      if (opts.writable) {
        await writeFile(join(workspace,'reply.txt'),'confirmed');
        attached = await call({action:'attach',paths:['reply.txt']});
        return '결과물을 작성했습니다.\nHABLYU_RESULT done';
      }
      if (opts.protocol?.tools.includes('quorum_session_mail')) {
        const peers = JSON.parse(await call({action:'list'}));
        assert.equal(peers.sessions[0].id,'b');
        sent = JSON.parse(await call(question));
        response = JSON.parse(await call({action:'wait',id:sent.id}));
        return '상대방 의견을 받았습니다.';
      }
      assert.equal(opts.fullAccess,false);
      return '두 번째 안이 적합합니다.';
    }});
  const finished = async r => {
    for (let i=0; i<500 && engine.isActive(r.id);i++) await wait(25);
    assert.equal(r.run?.status,'done',r.messages.at(-1)?.text);
  };
  b.fullAccess=true;
  engine.start(a,{mode:'discuss',directMail:true,text:'@코덱 다른 세션에 질문해 주세요.'});
  await finished(a);
  assert.equal(sent?.autoReply,true);
  assert.equal(mail.view(a).threads[0].calls[0].auto,true);
  assert.equal(mail.feed(a)[0].text,'두 번째 안이 적합합니다.');
  assert.equal(mail.feed(a)[0].direction,'b → a');
  assert.deepEqual(mail.feed(b),[]);
  assert.equal(response?.posts.at(-1).text,'두 번째 안이 적합합니다.');
  const request = await mail.action(a,{...question,id:response.id,rev:response.rev,kind:'task',text:'답을 파일로 작성하세요.'});
  await mail.action(b,{action:'run',id:request.id,rev:request.rev,mode:'work'});
  await finished(b);
  assert.ok(attached);
  const result = mail.view(a).threads[0].posts.at(-1);
  assert.equal(result.kind,'result');
  assert.equal(result.files[0].path,'reply.txt');
});

test('로컬 질문만 한 실행에서 상대별 한 번 시작하고 자동화 해제와 작업 수락을 존중한다', async t => {
  const {a,b,mail,input} = await fixture(t);
  const run = {id:'caller'};
  const ask = agent => mail.tool(a,run,agent,a.workspace,() => true,true).invoke(question).then(JSON.parse);
  const off = createSessionMail({...input,disabled:true});
  assert.equal((await off.action(a,{...question,requestReply:true})).state,'waiting');
  assert.equal((await mail.action(a,{...question,kind:'task',requestReply:true})).state,'waiting');
  assert.equal(b.run,undefined);
  assert.equal((await ask('codex')).autoReply,true);
  assert.equal((await ask('claude')).state,'waiting');
  assert.equal(b.run.mode,'discuss');
  assert.equal(mail.feed(a).filter(p => p.status === '답변 작성 중').length,1);
});

test('작업 중인 상대는 성공 후에만 대기 중인 질문 하나에 답하고 종료된 요청은 건너뛴다', async t => {
  const {a,b,mail,engine} = await fixture(t);
  engine.isActive = () => b.run.status === 'running';
  for (const end of ['stopped','closed','done']) {
    const work = b.run = {status:'running',id:end};
    const sent = await mail.action(a,{...question,requestReply:true});
    assert.equal(mail.feed(a).find(p => p.threadId === sent.id).status,'상대 작업 종료 대기');
    assert.equal(b.run,work);
    if (end === 'closed') await mail.action(a,{action:'close',id:sent.id,rev:sent.rev});
    work.status = end === 'stopped' ? end : 'done';
    await mail.onIdle(b);
    if (end === 'done') assert.equal(b.run.mailId,sent.id);
    else assert.equal(b.run,work);
  }
});
