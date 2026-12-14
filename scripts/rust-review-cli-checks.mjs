// Isolated executable contract. None of the command shims run a real provider,
// git, gh or shell command under the caller's home directory.
import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {mkdirSync,mkdtempSync,readFileSync,readdirSync,realpathSync,rmSync,writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import test from 'node:test';
import {formatConsensusMarkdown,computeQuorumVerdict} from '../lib/consensus.js';
import {binary} from './rust-native-fixture.mjs';

async function provider() {
  const {readFileSync,appendFileSync}=await import('node:fs');
  const {join,basename}=await import('node:path');
  const {createInterface}=await import('node:readline');
  const {default: check}=await import('node:assert/strict');
  const [file,...args]=process.argv.slice(1);
  const name=basename(file);
  const acp=name==='agy';
  const home=process.env.HOME;
  check.equal(process.cwd(),join(home,'project one'));
  check.equal(process.env.QUORUM_LOCAL_TOKEN,undefined);
  const send=obj=>process.stdout.write(JSON.stringify(acp?{jsonrpc:'2.0',...obj}:obj)+'\n');
  function answer(prompt) {
    const mode=process.env.SCENARIO;
    const phase=prompt.includes('독립적으로')?'draft':prompt.includes('교차 검토한 뒤')?'vote':'final';
    appendFileSync(join(home,'calls'),JSON.stringify({name,phase,prompt})+'\n');
    const summary=name+'의 판단';
    if (phase==='draft') return JSON.stringify({stance:mode==='fast'?'approve':'concern',summary,risks:[],recommendation:''});
    if (phase==='vote') {
      check.match(prompt,/claude의 판단/u);
      check.match(prompt,/codex의 판단/u);
      if(mode==='invalid')return '{"vote":"unknown","summary":"invalid"}';
      const vote=mode==='deadlock'?'block':mode==='conditional'&&acp?'block':'approve';
      return JSON.stringify({vote,summary,confidence:'high',conditions:['재검사'],critiques:[]});
    }
    return JSON.stringify({conclusion:'종합 결과',actionItems:['다음 검토'],openConflicts:[]});
  }
  if(name==='claude'){
    check.equal(args[args.indexOf('--tools')+1],'Read,Glob,Grep');
    check.equal(args[args.indexOf('--permission-mode')+1],'dontAsk');
    check.equal(args[args.indexOf('--mcp-config')+1],'{"mcpServers":{}}');
    send({type:'result',result:answer(readFileSync(0,'utf8'))});
    return;
  }
  if(acp)check.ok(args.includes('--sandbox'));
  for await (const line of createInterface({input:process.stdin})){
    const {method,params,id}=JSON.parse(line);
    const reply=result=>send({id,result});
    if(method==='initialize')reply({});
    else if(method==='session/new'){
      check.deepEqual(params.mcpServers,[]);
      reply({sessionId:'fake-session',modes:{availableModes:[{id:'plan'}],currentModeId:'plan'}});
    } else if(method==='thread/start'){
      check.equal(params.sandbox,'read-only');
      check.equal(params.approvalPolicy,'never');
      check.equal(params.ephemeral,true);
      reply({thread:{id:'fake-session'}});
    } else if(method==='session/prompt'||method==='turn/start'){
      const text=answer((params.prompt||params.input)[0].text);
      if(acp){
        send({method:'session/update',params:{sessionId:'fake-session',update:{sessionUpdate:'agent_message_chunk',content:{text}}}});
        reply({stopReason:'end_turn'});
      }else{
        send({method:'item/agentMessage/delta',params:{threadId:'fake-session',delta:text}});
        send({method:'turn/completed',params:{threadId:'fake-session',turn:{status:'completed'}}});
      }
    }
  }
}
function fixture(t,withGit=false){
  const home=realpathSync(mkdtempSync(join(tmpdir(),'rust-review-')));
  t.after(()=>rmSync(home,{recursive:true,force:true}));
  const root=join(home,'project one');
  mkdirSync(root);
  for(const name of ['agy','claude','codex']){
    writeFileSync(join(home,name),'#!'+process.execPath+'\n('+provider.toString()+')();\n',{mode:0o700});
  }
  if(withGit){
    mkdirSync(join(root,'.git'));
    writeFileSync(join(root,'new.rs'),'untracked-check');
    const diff="printf 'diff --git a/.env b/.env\\n+excluded-value\\ndiff --git a/main.rs b/main.rs\\n+checked-code\\n'";
    writeFileSync(join(home,'git'),[
      '#!/bin/sh',
      'case " $* " in',
      ' *" rev-parse --show-toplevel "*) pwd ;;',
      ' *" rev-parse --verify HEAD "*) echo 0123456789abcdef ;;',
      ' *" remote get-url origin "*) echo https://github.com/example/sample.git ;;',
      ' *" diff "*) '+diff+' ;;',
      ' *" ls-files "*) printf "new.rs\\000.env\\000" ;;',
      ' *" config "*|*" status "*) exit 0 ;;',
      ' *) exit 1 ;;',
      'esac','',
    ].join('\n'),{mode:0o700});
    writeFileSync(join(home,'gh'),'#!/bin/sh\n[ "$*" = "pr diff 47 --repo example/sample --color never" ] || exit 2\n'+diff+'\n',{mode:0o700});
  }
  const call=(mode,args,status=0)=>{
    const out=spawnSync(binary,args,{cwd:home,env:{PATH:home,HOME:home,SCENARIO:mode,QUORUM_LOCAL_TOKEN:'fixture-only'},encoding:'utf8',timeout:20000});
    assert.equal(out.status,status,out.stderr||String(out.error));
    assert.deepEqual(readdirSync(root),withGit?['.git','new.rs']:[]);
    return out;
  };
  const calls=()=>readFileSync(join(home,'calls'),'utf8').trim().split('\n').map(line=>JSON.parse(line));
  return {call,calls,home,root};
}
test('review defaults, explicit range and PR read bounded diffs through isolated tools',t=>{
  const {call,calls,root}=fixture(t,true);
  for(const args of [[],['main...HEAD'],['#47']]){
    const result=call('fast',['review','--cwd='+root,'--json',...args]);
    const q=JSON.parse(result.stdout);
    assert.equal(q.preset,'review');
    assert.equal(q.fastPath,true);
    assert.equal(q.status,'reached');
    assert.equal(q.rounds,1);
    assert.equal(q.seq,1);
    assert.equal(q.prevHash,'GENESIS');
    assert.match(q.contentHash,/^[a-f0-9]{64}$/u);
    assert.equal(q.gitHead,'0123456789abcdef');
    assert.equal(q.counts.total,3);
    assert.equal(q.requestText,args[0]||'변경된 코드의 버그, 보안, 회귀 위험을 검토하세요.');
  }
  const log=calls();
  assert.equal(log.length,12);
  assert.ok(log.filter(r=>r.phase==='draft').every(r=>r.prompt.includes('checked-code')));
  assert.ok(log.every(r=>!r.prompt.includes('excluded-value')));
  assert.equal(log.filter(r=>r.prompt.includes('untracked-check')).length,3);
});
test('cross-voting produces Node-compatible counts, conditions and verdict',t=>{
  const {call,root}=fixture(t);
  const args=['consensus','--preset','arch','--cwd',root,'설계','검토'];
  const q=JSON.parse(call('conditional',[...args,'--json']).stdout);
  const expected=computeQuorumVerdict(q.votes,{preset:'architecture',skeptic:q.skeptic});
  for(const [key,value] of Object.entries(expected))assert.deepEqual(q[key],value,key);
  assert.equal(q.status,'conditional');
  assert.equal(q.rounds,2);
  assert.equal(q.requestText,'설계 검토');
  assert.deepEqual(q.actionItems,['다음 검토']);
});

test('Markdown matches the original renderer and blocked consensus exits with a verdict',t=>{
  const {call,root}=fixture(t);
  const args=['consensus','--preset','arch','--cwd',root,'설계','검토'];
  const q=JSON.parse(call('conditional',[...args,'--json']).stdout);
  const normalized=s=>s.trim().replace(/sha256:[a-f\d]{12}/u,'sha256:HASH');
  assert.equal(normalized(call('conditional',args).stdout),normalized(formatConsensusMarkdown(q)));
  const blocked=JSON.parse(call('deadlock',['consensus','--preset=redteam','--json','--cwd',root,'가정'],1).stdout);
  assert.equal(blocked.status,'deadlock');
  assert.equal(blocked.counts.block,3);
});
test('invalid votes, missing tools, unsafe targets and missing arguments return errors with no verdict',t=>{
  const {call,home,root}=fixture(t);
  for(const args of [['consensus'],['review','--cwd=does-not-exist'],['review','--cwd',root,'--allow-edits'],['review','--cwd',root,'-x..HEAD'],['consensus','--cwd',root,'--json','결정']]){
    const out=call('invalid',args,1);
    assert.equal(out.stdout,'');
    assert.ok(out.stderr.trim());
  }
  rmSync(join(home,'agy'));
  const args=['consensus','--json','--cwd',root,'검토'];
  assert.equal(JSON.parse(call('fast',args).stdout).counts.total,2);
  rmSync(join(home,'claude'));
  assert.equal(call('fast',args,1).stdout,'');
});
