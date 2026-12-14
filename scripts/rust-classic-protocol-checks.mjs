// No caller can select a sender, upgrade its own CLI or resolve another room's prompt.
import test from 'node:test';
import assert from 'node:assert/strict';
import {readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {setTimeout as wait} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';

async function provider(){
  const fs=require('node:fs');
  const args=process.argv.slice(2);
  const text=fs.readFileSync(0,'utf8');
  const tools=args[args.indexOf('--tools')+1];
  const config=JSON.parse(args[args.indexOf('--mcp-config')+1]).mcpServers.quorum_local;
  const done=result=>console.log(JSON.stringify({type:'result',result}));
  if(!config)return done('검증 완료\nVERIFY_VERDICT PASS');
  const record=value=>fs.appendFileSync(process.env.HOME+'/attempts',JSON.stringify(value)+'\n');
  record([tools,config.args[0]]);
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
    if(!names.includes('quorum_report_result') || names.includes('quorum_submit_decision'))throw Error('scope');
    if(tools.includes('Bash')){
      if(!text.includes('중단된 지점'))throw Error('continuation expected');
      await call('quorum_report_result',{message:'승인된 단계 완료',status:'done',reason:'none',brief:{goal:'검사 목표'}});
      return done('fallback');
    }
    const mail=await call('quorum_session_mail',{action:'list'});
    const peer=mail.sessions.find(r=>r.name==='수신');
    await call('quorum_session_mail',{action:'send',to:peer.id,kind:'message',text:'테스트 전달'});
    const answer=await call('quorum_request_permission',{capability:'testShell',why:'테스트 명령 확인'});
    record(answer);
    return done('승인 결과 확인');
  }finally{p.stdin.end();}
}

for(const choice of ['once','remember','deny']){
  test('local session mail, capability prompt and scoped continuation · '+choice,{timeout:15000},async t=>{
    const f=fixture(t);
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
      assert.equal(end.run.status,'done');
      assert.equal(end.brief.goal,'검사 목표');
      assert.ok(end.messages.some(row=>row.text==='승인된 단계 완료'));
    }else{
      assert.equal(log.length,2);
      assert.notEqual(end.run.status,'done');
    }
  });
}
