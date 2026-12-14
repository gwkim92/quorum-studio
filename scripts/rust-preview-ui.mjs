// Isolated Chrome profile, temporary native host and local HTTP fixture only.
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {once} from 'node:events';
import {mkdirSync} from 'node:fs';
import {createServer} from 'node:http';
import {join} from 'node:path';
import test from 'node:test';
import {setTimeout as wait} from 'node:timers/promises';
import {chromeArgs,findChrome,pipeClient} from '../lib/screen-capture.js';
import {nativeServer,workspace} from './rust-native-fixture.mjs';

const el=selector=>'document.querySelector('+JSON.stringify(selector)+')';
async function openTab(client,server,errors){
  const {targetId}=await client.send('Target.createTarget',{url:'about:blank'});
  const {sessionId}=await client.send('Target.attachToTarget',{targetId,flatten:true});
  const page=(method,params)=>client.send(method,params,sessionId);
  client.on(message=>{
    if(message.sessionId===sessionId&&message.method==='Runtime.exceptionThrown'){
      errors.push(message.params.exceptionDetails.exception?.description||'uncaught browser exception');
    }
  });
  await page('Runtime.enable');
  const check=async expression=>{
    const {result,exceptionDetails}=await page('Runtime.evaluate',{expression,returnByValue:true});
    if(exceptionDetails)assert.fail(exceptionDetails.exception?.description||expression);
    return result.value;
  };
  const until=async expression=>{
    for(let i=0;i<200;i++){
      assert.deepEqual(errors,[]);
      try{if(await check(expression))return;}
      catch(e){if(!/Cannot find context|Execution context was destroyed/iu.test(e.message))throw e;}
      await wait(60);
    }
    assert.fail('Timeout waiting for '+expression);
  };
  const click=selector=>check(el(selector)+'.click()');
  const fill=(selector,text)=>check('(()=>{const field='+el(selector)+';field.value='+JSON.stringify(text)+';field.dispatchEvent(new Event("input",{bubbles:true}));})()');
  const viewport=async width=>{
    await page('Emulation.setDeviceMetricsOverride',{width,height:810,deviceScaleFactor:1,mobile:width<600});
    await wait(90);
    assert.ok(await check('document.documentElement.scrollWidth<=innerWidth'),'overflow at '+width);
  };
  await viewport(1300);
  await page('Page.navigate',{url:server.origin+'/#'+server.headers['x-quorum-auth']});
  await until('document.body?.classList.contains("native-ready")');
  await until(el('#toggle-terminal')+'?.hidden===false');
  return {targetId,check,until,click,fill,viewport};
}

test('프로젝트와 탭 사이의 터미널 상태 유지 및 인증 정보 없는 개발 서버 미리보기', {timeout:60000},async t=>{
  const dir=workspace(t), second=join(dir,'second');
  mkdirSync(second);
  const server=await nativeServer(t,dir,['--allow-edits','--project',second]);
  await server.api('rooms',{name:'터미널 검증'});
  const requests=[];
  const fixture=createServer((req,res)=>{
    requests.push({url:req.url,headers:req.headers});
    res.writeHead(200,{'Content-Type':'text/html'});
    res.end('<p>Fixture</p><script>try{void parent.document.title}catch{parent.postMessage("opaque","*")}</script>');
  });
  fixture.listen(0,'127.0.0.1');
  await once(fixture,'listening');
  t.after(()=>{fixture.closeAllConnections();fixture.close();});
  const chrome=await findChrome();
  assert.ok(chrome,'Set QUORUM_CHROME_BIN to a local Chromium executable');
  const child=spawn(chrome,chromeArgs(join(dir,'browser')),{stdio:['ignore','ignore','ignore','pipe','pipe']});
  const exit=once(child,'exit'), client=pipeClient(child), errors=[];
  try{
    const {check,until,click,fill,viewport}=await openTab(client,server,errors);
    await click('#toggle-terminal');
    await click('.terminal-preset-btn');
    assert.equal((await server.api('terminal',{action:'state'})).entries.length,0);
    await fill('#terminal-input','echo terminal-ui; /bin/sleep 45');
    await click('#terminal-form .terminal-run-btn');
    const ready=el('.terminal-entry-body')+'?.textContent.includes("terminal-ui")';
    await until(ready);
    for(const width of [1300,768,391,320]){
      await viewport(width);
      assert.ok(await check(el('#terminal-input')+'.offsetWidth>100'));
    }
    await viewport(1300);
    await click('.native-switch-project');
    await until(el('.native-switch-project')+'?.textContent.includes("터미널 실행 중")');
    await click('#toggle-terminal');
    await until(el('#terminal-output .task-empty')+'!==null');
    assert.equal(await check('document.querySelectorAll(".terminal-entry").length'),0);
    await click('.native-switch-project');
    await until(el('#toggle-terminal')+'?.classList.contains("is-running")');
    await click('#toggle-terminal');
    await until(ready);
    const other=await openTab(client,server,errors);
    await other.click('#toggle-terminal');
    await other.until(ready);
    await other.click('#native-terminal-stop');
    const stopped=el('.terminal-entry-exit')+'?.textContent.includes("중지됨")';
    await other.until(stopped);
    await client.send('Target.closeTarget',{targetId:other.targetId});
    await until(stopped);
    await click('.terminal-attach-btn');
    assert.ok(await check(el('#draft')+'.value.includes("terminal-ui")'));
    await click('#terminal-clear');
    await until('!document.querySelector(".terminal-entry")');
    await click('#terminal-close');

    await click('#toggle-inspector');
    await click('[data-studio-tab=preview]');
    await click('[data-media-type=server]');
    for(const invalid of ['http://example.invalid',new URL(server.origin).port]){
      await fill('#preview-url-input',invalid);
      await click('#preview-url-form [type=submit]');
      await until(el('#preview-error')+'.textContent.length>0');
      assert.equal(await check('!!document.querySelector("#preview-iframe")'),false);
    }
    await check('window.addEventListener("message",e=>{window.opaque=e.data==="opaque"&&e.origin==="null"})');
    await fill('#preview-url-input',String(fixture.address().port)+'/test');
    await click('#preview-url-form [type=submit]');
    await until('window.opaque===true');
    assert.equal(await check(el('#preview-iframe')+'.getAttribute("sandbox")'),'allow-scripts');
    await click('[data-viewport=mobile]');
    assert.ok(await check(el('#preview-stage')+'.classList.contains("is-mobile")'));
    const size=await check('['+el('#preview-iframe')+'.offsetWidth,'+el('#preview-iframe')+'.offsetHeight]');
    assert.ok(size[0]>200&&size[0]<=390&&size[1]>200);
    assert.equal(requests.length,1);
    assert.equal(requests[0].url,'/test');
    for(const name of ['authorization','x-quorum-auth','x-quorum-project','cookie','referer']){
      assert.equal(requests[0].headers[name],undefined,name);
    }
    await click('[data-media-type=image]');
    assert.equal(await check('!!document.querySelector("#preview-iframe")'),false);
    assert.deepEqual(errors,[]);
  }finally{
    client.send('Browser.close').catch(()=>{});
    await Promise.race([exit,wait(1500)]);
    if(child.exitCode===null&&!child.signalCode)child.kill('SIGKILL');
    await exit;
  }
});
