// The controller test needs no browser, provider CLI or host process.
import assert from 'node:assert/strict';
import test from 'node:test';
import {createCodeController} from '../public/code-ui.js';

test('the installed diagnostics panel runs a project tool only after confirmation for the same room',async t=>{
  const {window,confirm}=globalThis;
  t.after(()=>{
    if(window===undefined)delete globalThis.window;
    else globalThis.window=window;
    if(confirm===undefined)delete globalThis.confirm;
    else globalThis.confirm=confirm;
  });
  const compiler={name:'tsgo',path:'node_modules/.bin/tsgo',digest:'test'};
  let yes=false,changed=false;
  const messages=[];
  const room={id:'room',workspace:'/fixture',nativeEditable:true};
  globalThis.window={quorumNativeClassic:true};
  globalThis.confirm=question=>{messages.push(question);return yes;};
  const requests=[];
  const controls={
    'code-diag-btn':{addEventListener(name,handler){this[name]=handler;}},
    'code-diag-summary':{},
  };
  createCodeController({
    $:id=>controls[id],route:id=>'/api/rooms/'+id,getRoom:()=>room,
    statusText:(el,value)=>{el.textContent=value;},
    api:async (url,body)=>{
      assert.equal(url,'/api/rooms/room/diagnostics');
      requests.push(body);
      if(body.probeProject){
        if(changed) room.id='other';
        return {compiler};
      }
      return {tool:body.confirmed?'tsgo':'basic',ok:true,checkedFiles:2};
    },
  }).bind();
  const click=controls['code-diag-btn'].click;
  await click();
  assert.deepEqual(requests.splice(0),[{probeProject:true},{}]);
  assert.ok(messages[0].includes(compiler.path));
  assert.ok(controls['code-diag-summary'].textContent.includes('basic'));
  yes=true;
  await click();
  assert.deepEqual(requests.splice(0),[{probeProject:true},{projectCompiler:compiler,confirmed:true}]);
  assert.ok(controls['code-diag-summary'].textContent.includes('tsgo'));
  changed=true;
  await click();
  assert.deepEqual(requests.splice(0),[{probeProject:true}]);
  assert.equal(messages.length,2);
  room.id='room';
  globalThis.window.quorumNativeClassic=false;
  await click();
  assert.deepEqual(requests,[{}]);
  assert.equal(controls['code-diag-btn'].disabled,false);
});
