// Split a trusted offline v1 copy. Never open the app database or a project.
// Keep output beside the snapshot so native --import can resolve its media.
import {createHash} from 'node:crypto';
import {closeSync,fsyncSync,lstatSync,openSync,readFileSync,realpathSync,unlinkSync,writeFileSync} from 'node:fs';
import {basename,dirname,isAbsolute,join,resolve} from 'node:path';
import MarkdownIt from 'markdown-it/browser';
import {agentIds} from '../lib/agents.js';
import {configureMarkdown,projectMediaFile,projectMediaPath} from '../public/markdown-text.js';

const markdown=configureMarkdown(new MarkdownIt({html:false,breaks:true}));
const digest=value=>createHash('sha256').update(JSON.stringify(value)).digest('hex');
const limit=128*1024*1024;
const requireValid=ok=>{if(!ok)throw Error('Invalid import snapshot');};

// A source path in Markdown is never read. Only an existing digest-named
// copy in this exact room's archive can become a native attachment.
async function addSnapshots(base,room){
  if(room.demo||!/^[a-z0-9-]+$/iu.test(room.id))return;
  const dir=join(base,'attachments',room.id);
  if(!lstatSync(dir,{throwIfNoEntry:false})?.isDirectory()||realpathSync(dir)!==dir)return;
  for(const row of [room,...room.tasks])for(const message of row.messages){
    if(!message.runId||message.pending||!agentIds.includes(message.author)||!message.text.includes('['))continue;
    const files=new Set((message.attachments||[]).map(item=>item.file));
    for(const block of markdown.parse(message.text,{}))for(const token of block.children||[]){
      const path=projectMediaPath(token.type==='image'?token.attrGet('src'):
        token.type==='link_open'?token.attrGet('href'):'');
      if(!path)continue;
      const file=await projectMediaFile(room.id,message.runId,path);
      if(files.has(file))continue;
      const stat=lstatSync(join(dir,file),{throwIfNoEntry:false});
      if(!stat?.isFile()||stat.nlink!==1)continue;
      (message.attachments??=[]).push({file,name:basename(path)});
      files.add(file);
    }
  }
}

// Rebuild mailbox rows for both participants. Native prompt construction
// deliberately excludes author 'mail'. Never grant automatic replies.
function importMail(data,root,threads){
  const byId=new Map(data.rooms.map(room=>[room.id,room]));
  const eligible=threads.filter(t=>root&&t.workspace===root&&t.parties?.length===2&&
    t.parties[0]!==t.parties[1]&&t.parties.every(id=>byId.has(id)));
  if(!eligible.length)return;
  data.sessionThreads=eligible;
  for(const thread of eligible){
    let previous;
    for(const post of thread.posts){
      requireValid(thread.parties.includes(post.from)&&typeof post.id==='string'&&typeof post.text==='string');
      const from=byId.get(post.from),to=byId.get(thread.parties.find(id=>id!==post.from));
      const kind=['question','task'].includes(post.kind)?'request':post.kind==='result'?'result':'message';
      const mail={id:post.id,kind,from:from.id,to:to.id,sender:from.name,recipient:to.name};
      if(previous?.from===to.id&&['reply','result'].includes(post.kind))mail.replyTo=previous.id;
      const row={id:post.id,author:'mail',text:post.text,at:post.at};
      // Legacy shared files live outside the room attachment tree.
      if(post.files?.length)row.mediaMissing=true;
      for(const room of [from,to]){
        const unread=room===to&&thread.unread===to.id&&post===thread.posts.at(-1);
        room.messages.push({...row,mail:{...mail,unread}});
      }
      previous=post;
    }
  }
  for(const room of data.rooms){
    if(room.messages.some(m=>m.author==='mail'))room.messages.sort((a,b)=>(Date.parse(a.at)||0)-(Date.parse(b.at)||0));
  }
}

async function split(path){
  const stat=lstatSync(path);
  requireValid(stat.isFile()&&stat.size<=limit);
  const base=dirname(realpathSync(path));
  const {checksum,...source}=JSON.parse(readFileSync(path,'utf8'));
  requireValid(source.version===1&&checksum===digest(source)&&Array.isArray(source.rooms)&&source.rooms.length);
  const groups=new Map(), ids=new Set();
  for(const room of source.rooms){
    const root=room.workspace??'';
    requireValid(typeof room.id==='string'&&room.id&&!ids.has(room.id)&&typeof root==='string'&&
      (!root||isAbsolute(root)&&!root.includes('\0'))&&Array.isArray(room.messages)&&Array.isArray(room.tasks));
    ids.add(room.id);
    if(!groups.has(root))groups.set(root,[]);
    groups.get(root).push(room);
  }
  const created=[],manifest=[];
  try{
    for(const [root,rooms] of groups){
      const data={version:1,rooms};
      if(root&&Object.hasOwn(source.projects||{},root))data.projects={[root]:source.projects[root]};
      for(const room of rooms)await addSnapshots(base,room);
      importMail(data,root,source.sessionThreads||[]);
      const bytes=JSON.stringify({...data,checksum:digest(data)});
      requireValid(Buffer.byteLength(bytes)<=limit);
      const file=join(base,'import-'+manifest.length+'.json');
      const fd=openSync(file,'wx',0o600);
      created.push(file);
      try{writeFileSync(fd,bytes);fsyncSync(fd);}finally{closeSync(fd);}
      manifest.push({file,root,count:rooms.length});
    }
    return manifest;
  }catch(error){
    for(const file of created)unlinkSync(file);
    throw error;
  }
}

try{
  requireValid(process.argv.length===3);
  console.log(JSON.stringify(await split(resolve(process.argv[2]))));
}catch(error){
  console.error(error.code==='EEXIST'?'Import output already exists.':'Unable to split the offline v1 rooms.json snapshot.');
  process.exitCode=1;
}
