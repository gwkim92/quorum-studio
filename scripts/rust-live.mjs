// Opt-in only. Never part of CI or a package build. No session export,
// project source or user-authored prompt is sent to a provider.
import {spawn} from 'node:child_process';
import {once} from 'node:events';
import {mkdirSync,mkdtempSync,readdirSync,rmSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import {createInterface} from 'node:readline';
import {setTimeout as wait} from 'node:timers/promises';

const args=process.argv.slice(2);
const mode=args.shift();
if(!['--accounts','--live'].includes(mode)||args.length>1){
  console.error('Usage: npm run smoke:rust -- (--accounts | --live) [path-to-quorum-native]');
  console.error('--live uses one real model request per connected CLI and may consume quota.');
  process.exit(2);
}
const binary=args.length?resolve(args[0]):(await import('./rust-native-fixture.mjs')).binary;
const dir=mkdtempSync(join(tmpdir(),'quorum-native-smoke-'));
const env=Object.fromEntries(['HOME','PATH','TMPDIR','LANG','LOGNAME','USER','SHELL','TERM','__CF_USER_TEXT_ENCODING']
  .filter(key=>process.env[key]).map(key=>[key,process.env[key]]));
const providers=['codex','claude','anti'];
let host,exited;
try{
  for(const p of providers)mkdirSync(join(dir,p));
  host=spawn(binary,['run','data',providers[0],...providers.slice(1).flatMap(p=>['--project',p])],
    {cwd:dir,env,stdio:['ignore','pipe','ignore']});
  exited=once(host,'close');
  const lines=createInterface({input:host.stdout});
  const [url]=await Promise.race([once(lines,'line',{signal:AbortSignal.timeout(8000)}),
    exited.then(()=>{throw Error('Native host could not start');})]);
  const {origin,hash,hostname}=new URL(url);
  if(hostname!=='127.0.0.1'||!hash)throw Error('Invalid local address');
  async function api(path,scope,body){
    const headers={'x-quorum-auth':hash.slice(1),'content-type':'application/json'};
    if(scope)headers['x-quorum-project']=scope;
    const res=await fetch(origin+'/api/'+path,{headers,method:body?'POST':'GET',redirect:'error',credentials:'omit',
      body:body?JSON.stringify(body):undefined,signal:AbortSignal.timeout(25000)});
    if(!res.ok)throw Error('Local request failed ('+res.status+')');
    return res.json();
  }
  const {projects}=await api('projects');
  for(const [i,provider] of providers.entries()){
    try{
      const project=projects[i];
      if(project.name!==provider||project.edits||project.rooms.length)throw Error('Expected an empty read-only project');
      const scope=project.id;
      const {state}=await api('accounts',scope,{action:'check',provider});
      console.log(provider,state);
      if(!['connected','models'].includes(state))throw Error('CLI unavailable');
      if(mode!=='--live')continue;
      const {id}=await api('rooms',scope,{name:'Smoke'});
      const {runId}=await api('rooms/'+id+'/message',scope,{agents:[provider],write:false,
        text:'Do not read any files, run any tools, or modify the workspace. Reply with exactly QS_READY.'});
      let room;
      for(let n=0;n<180;n++){
        await wait(500);
        room=(await api('state',scope)).rooms.find(r=>r.id===id);
        if(room.run?.status!=='running')break;
      }
      if(room.run.status==='running')await api('rooms/'+id+'/stop',scope,{runId});
      const answer=room.messages.filter(m=>m.author===provider).at(-1);
      const matched=answer?.text?.trim()==='QS_READY';
      const files=readdirSync(join(dir,provider)).length;
      console.log(provider,room.run.status,{matched,files,tokens:answer?.usage?.total,reportedModel:!!answer?.usage?.model});
      if(room.run.status!=='done'||!matched||files)process.exitCode=1;
    }catch(e){
      console.error(provider,e.message);
      process.exitCode=1;
    }
  }
}finally{
  if(host&&host.exitCode===null&&!host.signalCode)host.kill();
  await exited;
  rmSync(dir,{force:true,recursive:true});
}
