// Isolated installed-mode regression tests. Use a temporary HOME, fake browser
// credentials, blank stores, a private config directory and ephemeral ports.
import assert from 'node:assert/strict';
import {spawn, spawnSync} from 'node:child_process';
import {createHash, randomBytes, randomUUID} from 'node:crypto';
import {once} from 'node:events';
import {mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import {createInterface} from 'node:readline';
import {rustBinary} from './rust-binary.mjs';

let built;

const hash=value=>createHash('sha256').update(value).digest('hex');
const save=(path,value)=>writeFileSync(path,JSON.stringify(value),{mode:0o600});

export function fixture(t,{env={},groupProjects=false,names=['workspace 0','workspace 1'],binary=(built ??= rustBinary('quorum-native'))}={}){
  const home=realpathSync(mkdtempSync(join(tmpdir(),'quorum-installed-')));
  const dir=join(home,'private host');
  const auth=join(dir,'local-auth.json');
  const config=join(dir,'host.json');
  const options={cwd:home,env:{HOME:home,PATH:home,...env}};
  const shutdown=new Set();
  t.after(async()=>{
    await Promise.all([...shutdown].map(close=>close()));
    rmSync(home,{recursive:true,force:true});
  });
  mkdirSync(dir,{mode:0o700});
  const parent=groupProjects ? join(home,'group') : home;
  if(groupProjects) mkdirSync(parent,{mode:0o700});
  const projects=[true,false].map((edits,i)=>{
    const root=join(parent,names[i]);
    mkdirSync(root,{recursive:true,mode:0o700});
    const store=join(dir,'projects',hash(root));
    mkdirSync(store,{recursive:true,mode:0o700});
    const data={version:1,rooms:[],nativeProject:root};
    save(join(store,'native-rooms.json'),{...data,checksum:hash(JSON.stringify(data))});
    return {root,edits};
  });
  save(config,{port:0,projects});
  const id=randomUUID(),secret=randomBytes(32).toString('base64url');
  const token='qa1.'+id+'.'+secret;
  const device={kind:'browser',id,tokenHash:hash(secret),ticketHash:hash(secret)};
  save(auth,{version:1,devices:[device]});

  async function start(){
    const child=spawn(binary,['host',dir],{...options,stdio:['ignore','pipe','pipe']});
    const exit=once(child,'close');
    const close=async()=>{
      if(child.exitCode===null&&!child.signalCode)child.kill();
      await exit;
      shutdown.delete(close);
    };
    shutdown.add(close);
    const lines=createInterface({input:child.stdout});
    const [address]=await Promise.race([
      once(lines,'line',{signal:AbortSignal.timeout(5000)}),
      exit.then(()=>{throw Error('Host exited before binding its ephemeral port');}),
    ]);
    // Installed mode must never write a secret fragment to a service log.
    assert.match(address,/^http:\/\/127\.0\.0\.1:[1-9][0-9]*\/?$/u);
    async function request(path,{key=token,scope,body,status=200}={}){
      const headers={'content-type':'application/json'};
      if(key)headers['x-quorum-auth']=key;
      if(scope)headers['x-quorum-project']=scope;
      const res=await fetch(new URL('/api/'+path,address),{
        method:body?'POST':'GET',headers,body:body?JSON.stringify(body):undefined,
        redirect:'error',credentials:'omit',signal:AbortSignal.timeout(3000),
      });
      assert.equal(res.status,status,path);
      if(status===200)return res.json();
    }
    async function classic(path,{key=token,body,status=200,patience=10000}={}){
      // Without a folder or a name the host would ask for one in a window on this Mac.
      if(/^projects\/(?:choose|relocate)$/u.test(path))assert.equal(typeof (body?.workspace??body?.name),'string');
      const headers={'content-type':'application/json','x-quorum-classic':'1'};
      if(key)headers['x-quorum-auth']=key;
      const res=await fetch(new URL('/api/'+path,address),{
        method:body===undefined?'GET':'POST',headers,body:JSON.stringify(body),
        redirect:'error',credentials:'omit',signal:AbortSignal.timeout(patience),
      });
      const data=await res.json();
      assert.equal(res.status,status,path+' '+(data.code||data.error||''));
      return data;
    }
    return {address,request,close,classic,child};
  }
  function expectRefusal(error){
    const result=spawnSync(binary,['host',dir],{...options,encoding:'utf8',timeout:3000});
    assert.ok(result.status>0);
    assert.equal(result.stdout,'');
    assert.equal(result.stderr.trim(),error);
  }
  return {dir,auth,config,projects,device,token,start,expectRefusal,home};
}
