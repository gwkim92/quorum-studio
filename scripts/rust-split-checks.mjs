import assert from 'node:assert/strict';
import {spawnSync} from 'node:child_process';
import {createHash} from 'node:crypto';
import {existsSync,mkdirSync,mkdtempSync,readFileSync,rmSync,statSync,symlinkSync,writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join,resolve} from 'node:path';
import test from 'node:test';
import {fileURLToPath} from 'node:url';
import {projectMediaFile} from '../public/markdown-text.js';
import {binary} from './rust-native-fixture.mjs';

const cli=fileURLToPath(new URL('./rust-split-import.mjs',import.meta.url));
const room=(id,workspace)=>({id,name:id,workspace,tasks:[],messages:[]});
const encode=data=>JSON.stringify({...data,checksum:createHash('sha256').update(JSON.stringify(data)).digest('hex')});
function fixture(t){
  const dir=mkdtempSync(join(tmpdir(),'quorum-split-'));
  t.after(()=>rmSync(dir,{recursive:true,force:true}));
  const src=join(dir,'rooms.json');
  const run=()=>spawnSync(process.execPath,[cli,src],{encoding:'utf8',timeout:10000});
  return {dir,src,run};
}

test('offline split keeps project-specific threads, reply links, unread state, demo and digest media',async t=>{
  const {dir,src,run}=fixture(t);
  const first=room('a','/one'),second=room('b','/one'),other=room('c','/two');
  const media=join(dir,'attachments',first.id);
  mkdirSync(media,{recursive:true});
  const file=await projectMediaFile('a','run','pic a.png');
  writeFileSync(join(media,file),'snapshot');
  const video=await projectMediaFile('a','run','movie.mp4');
  writeFileSync(join(media,video),'video');
  symlinkSync(join(media,file),join(media,await projectMediaFile('a','run','symlink.png')));
  const reply={author:'codex',runId:'run',text:'![preview](pic%20a.png) [file](pic%20a.png) [movie](movie.mp4) [bad](symlink.png) [bad](../file.png)'};
  first.messages=[{...reply,author:'user'},reply];
  first.tasks.push({id:'task',messages:[reply,{...reply,pending:true}]});
  const thread={id:'thread',parties:['a','b'],workspace:'/one',unread:'a',posts:[
    {id:'q',from:'a',kind:'question',text:'secret',at:'2026-01-01T00:00:00Z'},
    {id:'r',from:'b',kind:'reply',text:'reply',at:'2026-01-01T00:00:01Z'}
  ]};
  const original=encode({version:1,rooms:[first,second,other,room('demo','')],projects:{'/one':{brief:'secret'},'/two':{}},sessionThreads:[thread]});
  writeFileSync(src,original);
  const output=run();
  assert.equal(output.status,0,output.stderr);
  assert.doesNotMatch(output.stdout,/secret/);
  const groups=JSON.parse(output.stdout);
  assert.deepEqual(groups.map(({root,count})=>[root,count]),[['/one',2],['/two',1],['',1]]);
  for(const [index,{file}] of groups.entries()){
    assert.equal(statSync(file).mode&0o777,0o600);
    assert.equal(spawnSync(binary,['check',file]).status,0);
    if(index>0)assert.doesNotMatch(readFileSync(file,'utf8'),/secret|sessionThreads/);
  }
  const [a,b]=JSON.parse(readFileSync(groups[0].file)).rooms;
  assert.equal(a.messages[0].attachments,undefined);
  assert.deepEqual(a.messages[1].attachments,[{file,name:'pic a.png'},{file:video,name:'movie.mp4'}]);
  assert.deepEqual(a.tasks[0].messages[0].attachments,a.messages[1].attachments);
  assert.equal(a.tasks[0].messages[1].attachments,undefined);
  assert.deepEqual(a.messages.slice(-2).map(m=>[m.author,m.mail.kind,m.mail.unread]),[['mail','request',false],['mail','message',true]]);
  assert.equal(b.messages.at(-1).mail.replyTo,'q');
  assert.equal(b.messages.at(-1).mail.unread,false);
  assert.equal(readFileSync(src,'utf8'),original);
});

test('a damaged source or occupied output leaves no partial project copies',t=>{
  const {dir,src,run}=fixture(t);
  const data={version:1,rooms:[room('a','/one'),room('b','/two')]};
  writeFileSync(src,encode(data).replace('/one','/secret'));
  const error=run();
  assert.notEqual(error.status,0);
  assert.doesNotMatch(error.stderr,/secret/);
  assert.equal(existsSync(join(dir,'import-0.json')),false);
  writeFileSync(src,encode(data));
  writeFileSync(join(dir,'import-1.json'),'original');
  assert.notEqual(run().status,0);
  assert.equal(existsSync(join(dir,'import-0.json')),false);
  assert.equal(readFileSync(resolve(dir,'import-1.json'),'utf8'),'original');
});
