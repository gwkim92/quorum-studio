// Only ephemeral hosts and fake DOMs. No system approval windows, real codes,
// browser profiles, user credentials or non-loopback connections.
import assert from 'node:assert/strict';
import {createHash, randomBytes, randomUUID} from 'node:crypto';
import {readFileSync} from 'node:fs';
import test from 'node:test';
import {connectBrowser} from '../crates/quorum-native/src/browser-link.js';
import {fixture} from './rust-classic-fixture.mjs';

const digest=s=>createHash('sha256').update(s).digest('hex');

test('ephemeral hosts cannot create approval dialogs, redeem codes or write new browser credentials',async t=>{
  const {auth,start}=fixture(t);
  const before=readFileSync(auth);
  const {address,classic,request}=await start();
  const id=randomUUID();
  const secret=randomBytes(32).toString('base64url');
  const verifier=['qb1',new URL(address).port,Math.floor(Date.now()/1000),id,digest(secret)].join('.');
  const body={request:verifier};
  const response=await classic('local-auth/request',{key:null,body});
  assert.deepEqual(response,{ok:true,dialog:false});
  await classic('local-auth/request?extra=yes',{key:null,body,status:403});
  await classic('local-auth/request',{key:null,body:{request:'x'.repeat(1025)},status:413});
  await classic('local-auth/redeem',{key:null,body:{...body,challenge:randomUUID(),code:'12345678'},status:403});
  await request('local-auth/redeem',{key:null,body:{id,verifier:digest(secret)},status:403});
  const key='qa1.'+id+'.'+secret;
  const status=await classic('local-auth/status',{key});
  assert.equal(status.authenticated,false);
  assert.equal(status.ticket,null);
  assert.deepEqual(readFileSync(auth),before);
});

function browser(t) {
  const controls=[];
  const stored=new Map();
  const node=(tag,textContent='',className='')=>{
    const element={
      tag,textContent,className,children:[],hidden:false,value:'',
      append(...items){this.children.push(...items);},
      setAttribute(key,value){this[key]=value;},
      removeAttribute(key){delete this[key];},
      showModal(){this.open=true;},
      close(){this.open=false;},
      focus(){},
      remove(){},
    };
    controls.push(element);
    return element;
  };
  const globals={
    document:{body:node('body')},
    localStorage:{getItem:key=>stored.get(key)??null,setItem:(key,value)=>stored.set(key,value)},
    location:{port:'4387'},
  };
  for(const [name,value] of Object.entries(globals)){
    const saved=Object.getOwnPropertyDescriptor(globalThis,name);
    Object.defineProperty(globalThis,name,{value,configurable:true});
    t.after(()=>{if(saved)Object.defineProperty(globalThis,name,saved);else delete globalThis[name];});
  }
  return {
    node,stored,
    element:tag=>controls.find(item=>item.tag===tag),
    button:text=>controls.find(item=>item.tag==='button' && item.textContent===text),
  };
}

test('a new tab requests a code only on click, renews the verifier and saves only its verified native token',async t=>{
  const {node,stored,button,element}=browser(t);
  const legacy='{"token":"legacy-demo","ticket":"old"}';
  stored.set('quorum.localAuth.v1',legacy);
  const issued=[];
  let approved=false;
  const api=async(path,data)=>{
    if(path==='/api/local-auth/request'){
      assert.deepEqual(Object.keys(data),['request']);
      assert.match(data.request,/^qb1\.4387\.\d+\.[a-f0-9-]{36}\.[a-f0-9]{64}$/u);
      issued.push(data.request);
      return {ok:true,dialog:true,challenge:'challenge-'+issued.length};
    }
    assert.equal(path,'/api/local-auth/redeem');
    assert.equal(data.challenge,'challenge-'+issued.length);
    assert.equal(data.request,issued.at(-1));
    assert.equal(Object.hasOwn(data,'token'),false);
    if(data.code!=='12345678')throw Object.assign(Error('invalid'),{status:401});
    approved=true;
    return {ok:true};
  };
  const authorized=async token=>{
    if(!approved)return false;
    const [kind,id,secret]=token.split('.');
    const fields=issued.at(-1).split('.');
    return kind==='qa1' && id===fields[3] && digest(secret)===fields[4];
  };
  const connected=connectBrowser(node,authorized,api);
  await Promise.resolve();
  assert.equal(issued.length,0);
  await button('이 Mac 화면에 연결 코드 띄우기').onclick();
  const input=element('input'),form=element('form');
  assert.equal(form.hidden,false);
  assert.equal(input.inputMode,'numeric');
  const submit=async value=>{
    input.value=value;
    input.oninput();
    await form.onsubmit({preventDefault(){}});
  };
  await submit('0000');
  assert.equal(button('연결').disabled,true);
  await submit('00000000');
  assert.equal(input['aria-invalid'],'true');
  assert.equal(stored.has('quorum.nativeBrowser.v1'),false);
  await button('새 코드 받기').onclick();
  assert.equal(issued.length,2);
  assert.notEqual(issued[0],issued[1]);
  await submit('1234-5678');
  assert.equal(stored.get('quorum.nativeBrowser.v1'),await connected);
  assert.equal(stored.get('quorum.localAuth.v1'),legacy);
  assert.equal(element('dialog').open,false);
  assert.equal(input.value,'');
});

test('when presentation is unavailable the independent terminal fallback displays only the public verifier',async t=>{
  const {node,stored,button,element}=browser(t);
  let approve=false;
  let verifier='';
  const connected=connectBrowser(node,async()=>approve,async(path,body)=>{
    assert.equal(path,'/api/local-auth/request');
    verifier=body.request;
    return {ok:true,dialog:false};
  });
  await button('이 Mac 화면에 연결 코드 띄우기').onclick();
  assert.equal(element('details').open,true);
  assert.equal(element('form').hidden,true);
  assert.equal(element('code').textContent,verifier);
  assert.doesNotMatch(verifier,/qa1\./u);
  await button('연결 확인').onclick();
  assert.equal(stored.size,0);
  approve=true;
  await button('연결 확인').onclick();
  assert.equal(stored.get('quorum.nativeBrowser.v1'),await connected);
});
