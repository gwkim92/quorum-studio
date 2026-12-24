// No caller can select a sender, upgrade its own CLI or resolve another room's prompt.
import test from 'node:test';
import assert from 'node:assert/strict';
import {existsSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {setTimeout as wait} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';

// Consume the real one-shot relay before reporting an expired Claude session
// or a pair of empty ACP turns. Each recovery must get its own usable relay.
async function retryProvider(){
  const fs=require('node:fs');
  const {createInterface}=require('node:readline');
  const args=process.argv.slice(2);
  const emit=row=>console.log(JSON.stringify(row));
  if(args.join(' ')==='models')return console.log('test-model\tTest Model');
  if(args.join(' ')==='auth status --json')return emit({loggedIn:true});
  async function connect(config,stage){
    const p=require('node:child_process').spawn(config.command,config.args,{stdio:['pipe','pipe','ignore']});
    const replies=createInterface({input:p.stdout})[Symbol.asyncIterator]();
    const send=data=>p.stdin.write(JSON.stringify({jsonrpc:'2.0',...data})+'\n');
    try{
      send({method:'initialize',id:1,params:{protocolVersion:'2025-06-18'}});
      if(!JSON.parse((await replies.next()).value).result)throw Error('initialize');
      send({method:'notifications/initialized'});
      send({method:'tools/list',id:2,params:{}});
      const names=JSON.parse((await replies.next()).value).result.tools.map(tool=>tool.name);
      fs.appendFileSync(process.env.HOME+'/connections',JSON.stringify({stage,path:config.args[1],names})+'\n');
    }finally{p.stdin.end();}
  }
  if(args.includes('--mcp-config')){
    fs.readFileSync(0,'utf8');
    const config=JSON.parse(args[args.indexOf('--mcp-config')+1]).mcpServers.quorum_local;
    if(!config)return emit({type:'result',structured_output:{"message":"검사 결과 확인","verdict":"PASS","checks":[{"id":"execute","status":"passed","evidence":"result.txt:1"}]}});
    const resume=args.includes('--resume');
    await connect(config,resume?'resume':'new');
    emit({type:'system',subtype:'init'});
    if(resume)return emit({type:'result',is_error:true,errors:['No conversation found with session ID: writer']});
    return emit({type:'result',session_id:'writer',structured_output:{"message":"작업 확인","status":"done","reason":"none","need":""}});
  }
  let sessions=0;
  for await(const line of createInterface({input:process.stdin})){
    const {id,method,params}=JSON.parse(line);
    if(method==='session/new'){
      const sessionId='session-'+(++sessions);
      await connect(params.mcpServers.find(s=>s.name==='quorum_local'),sessionId);
      emit({id,result:{sessionId}});
    }else if(method==='session/prompt'){
      if(sessions===2){
        const text=JSON.stringify({action:'answer',message:'복구 확인'});
        emit({method:'session/update',params:{sessionId:params.sessionId,update:{sessionUpdate:'agent_message_chunk',content:{text}}}});
      }
      emit({id,result:{stopReason:'end_turn'}});
    }else if(id!==undefined)emit({id,result:{}});
  }
}

for(const agent of ['claude','anti']){
  test('fresh local relay after session recovery · '+agent,{timeout:15000},async t=>{
    const {home,projects,start}=fixture(t);
    writeFileSync(join(home,agent==='anti'?'agy':'claude'),'#!'+process.execPath+'\n('+retryProvider.toString()+')();\n',{mode:0o700});
    const {classic}=await start();
    const settings={name:'연결 복구',workspace:projects[0].root};
    const room=await classic('rooms',{body:settings,status:201});
    const path='rooms/'+room.id;
    await classic(path+'/settings',{body:{...settings,enabledAgents:[agent],coordinator:agent}});
    const run=async taskId=>{
      const body=agent==='anti'?{mode:'auto',text:'안내서를 알려 주세요.'}:{mode:'work',text:'@클로 변경 확인',taskId};
      const {runId}=await classic(path+'/message',{body,status:202});
      for(let i=0;i<150;i++){
        const current=await classic(path);
        if(current.run?.id===runId && current.run.status!=='running'){
          assert.equal(current.run.status,'done',current.run.error);
          return current;
        }
        await wait(40);
      }
      assert.fail('Recovery did not finish');
    };
    const first=await run();
    if(agent==='claude')await run(first.tasks[0].id);
    else assert.equal(first.run.action,'answer');
    const records=readFileSync(join(home,'connections'),'utf8').trim().split('\n').map(line=>JSON.parse(line));
    assert.deepEqual(records.map(r=>r.stage),agent==='anti'?['session-1','session-2']:['new','resume','new']);
    assert.equal(new Set(records.map(r=>r.path)).size,records.length);
    for(const record of records){
      assert.equal(existsSync(record.path),false);
      assert.deepEqual(record.names,records[0].names);
      assert.ok(record.names.includes(agent==='anti'?'quorum_submit_decision':'quorum_report_result'));
      assert.ok(!record.names.includes('quorum_run_command'));
    }
  });
}

async function provider(){
  const fs=require('node:fs');
  const args=process.argv.slice(2);
  const text=fs.readFileSync(0,'utf8');
  const tools=args[args.indexOf('--tools')+1];
  const config=JSON.parse(args[args.indexOf('--mcp-config')+1]).mcpServers.quorum_local;
  const done=result=>console.log(JSON.stringify({type:'result',result}));
  const passed='{"message":"검사 결과 확인","verdict":"PASS","checks":[{"id":"execute","status":"passed","basis":"inspection","evidence":"result.txt:1","verificationId":"","recheckCommand":"","recheckCwd":""}],"findings":[]}';
  const reviewer=!tools.includes('Edit');
  if(!config){
    if(reviewer)fs.writeFileSync(process.env.HOME+'/reviewer','[]');
    return done(passed);
  }
  const record=value=>fs.appendFileSync(process.env.HOME+'/attempts',JSON.stringify(value)+'\n');
  if(!reviewer)record([tools,config.args[0]]);
  const p=require('node:child_process').spawn(config.command,config.args,{stdio:['pipe','pipe','ignore']});
  const reader=require('node:readline').createInterface({input:p.stdout})[Symbol.asyncIterator]();
  let id=0;
  const ask=async(method,params)=>{
    p.stdin.write(JSON.stringify({jsonrpc:'2.0',id:++id,method,params})+'\n');
    const reply=JSON.parse((await reader.next()).value);
    if(reply.error || reply.result.isError)throw Error('MCP failed '+method);
    return reply.result;
  };
  const call=async(name,data)=>JSON.parse((await ask('tools/call',{name,arguments:data})).content[0].text);
  try{
    await ask('initialize',{protocolVersion:'2025-06-18'});
    p.stdin.write(JSON.stringify({jsonrpc:'2.0',method:'notifications/initialized'})+'\n');
    const names=(await ask('tools/list',{})).tools.map(t=>t.name);
    if(reviewer){
      fs.writeFileSync(process.env.HOME+'/reviewer',JSON.stringify(names));
      return done(passed);
    }
    if(!names.includes('quorum_report_result') || names.includes('quorum_submit_decision'))throw Error('scope');
    if(tools.includes('Bash')){
      if(!text.includes('중단된 지점'))throw Error('continuation expected');
      if(!names.includes('quorum_save_memory'))throw Error('missing room memory');
      await call('quorum_save_memory',{note:'테스트 결정 기록',category:'decision'});
      await call('quorum_report_result',{message:process.env.REPORT_ONLY==='status'?undefined:'승인된 단계 완료',status:'done',reason:'none',brief:{goal:'검사 목표'}});
      return done(process.env.REPORT_ONLY ? '' : 'fallback');
    }
    const mail=await call('quorum_session_mail',{action:'list'});
    const peer=mail.sessions.find(r=>r.name==='수신');
    await call('quorum_session_mail',{action:'send',to:peer.id,kind:'message',text:'테스트 전달'});
    const answer=await call('quorum_request_permission',{capability:'testShell',why:'테스트 명령 확인'});
    record(answer);
    return done('승인 결과 확인');
  }finally{p.stdin.end();}
}

for(const choice of ['once','remember','deny','status']){
  test('local session mail, capability prompt and scoped continuation · '+choice,{timeout:15000},async t=>{
    const f=fixture(t,{env:{REPORT_ONLY:['once','status'].includes(choice)?choice:''}});
    writeFileSync(join(f.home,'claude'),'#!'+process.execPath+'\n('+provider.toString()+')();\n',{mode:0o700});
    const {classic}=await f.start();
    const create=name=>classic('rooms',{body:{name,workspace:f.projects[0].root},status:201});
    const owner=await create('보내기'),peer=await create('수신');
    const path='rooms/'+owner.id;
    await classic(path+'/message',{body:{mode:'work',text:'@클로 테스트 확인'},status:202});
    async function until(predicate){
      for(let i=0;i<180;i++){
        const room=await classic(path);
        if(predicate(room))return room;
        if(room.run?.status!=='running')assert.fail('Unexpected end '+room.run?.status+' '+room.run?.error);
        await wait(30);
      }
      assert.fail('Missing result');
    }
    const room=await until(v=>v.run?.mcpPermissions?.length);
    const [card]=room.run.mcpPermissions;
    assert.equal(card.kind,'capability');
    assert.equal(card.capability,'testShell');
    assert.equal(card.why,'테스트 명령 확인');
    const body={id:card.id,allow:choice!=='deny',remember:choice==='remember'};
    await classic('rooms/'+peer.id+'/mcp-permission',{body,status:409});
    await classic(path+'/mcp-permission',{body});
    await classic(path+'/mcp-permission',{body,status:409});
    const end=await until(v=>v.run?.status!=='running');
    const log=readFileSync(join(f.home,'attempts'),'utf8').trim().split('\n').map(line=>JSON.parse(line));
    assert.equal(log[0][0].includes('Bash'),false);
    assert.equal(log[1].approved,body.allow);
    assert.equal(end.allowTestShell===true,body.remember);
    assert.equal((await classic('rooms/'+peer.id+'/mail')).threads[0].posts[0].text,'테스트 전달');
    if(body.allow){
      assert.equal(log.length,3);
      assert.ok(log[2][0].includes('Bash'));
      // The review of the same run can use what the user keeps for the room.
      if(body.remember)assert.ok(JSON.parse(readFileSync(join(f.home,'reviewer'),'utf8')).includes('quorum_run_command'));
      assert.equal(end.run.status,'done');
      // This card names no check, so only a kept permission reaches the review.
      const reviewer=JSON.parse(readFileSync(join(f.home,'reviewer'),'utf8'));
      assert.deepEqual([card.checks,reviewer.includes('quorum_run_command')],[[],body.remember]);
      assert.equal(end.brief.goal,'검사 목표');
      assert.ok(end.messages.some(row=>row.text===(choice==='status'?'담당자가 이 단계의 완료를 보고했습니다.':'승인된 단계 완료')));
      const memory=await classic(path+'/markdown-memory');
      assert.equal(memory.sessionMemory.notes[0].author,'claude');
      assert.match(memory.sessionMemory.summary,/테스트 결정 기록/);
      assert.equal(memory.memory.content,'');
    }else{
      assert.equal(log.length,2);
      assert.notEqual(end.run.status,'done');
    }
  });
}
