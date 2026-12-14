// Desktop smoke test of the original client embedded in the installed Rust host.
// The temporary browser, host, credentials, projects and CLI lookup are isolated.
import test from 'node:test';
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {once} from 'node:events';
import {join} from 'node:path';
import {setTimeout as wait} from 'node:timers/promises';
import {chromeArgs,findChrome,pipeClient} from '../lib/screen-capture.js';
import {fixture} from './rust-classic-fixture.mjs';

test('installed Rust uses the original workspace, agent dock, settings and live session updates', {timeout:45000}, async t=>{
  const {home,start,token,projects}=fixture(t);
  const {address,classic}=await start();
  const room=await classic('rooms',{body:{name:'테스트 세션',workspace:projects[0].root},status:201});
  const browser=spawn(await findChrome(),chromeArgs(join(home,'browser')),{stdio:['ignore','ignore','ignore','pipe','pipe']});
  const exit=once(browser,'exit');
  const client=pipeClient(browser);
  try {
    const {targetId}=await client.send('Target.createTarget',{url:'about:blank'});
    const {sessionId}=await client.send('Target.attachToTarget',{targetId,flatten:true});
    const page=(method,params)=>client.send(method,params,sessionId);
    const failures=[];
    client.on(({sessionId:id,method,params})=>{
      if(id!==sessionId)return;
      if(method==='Runtime.exceptionThrown')failures.push(params.exceptionDetails.exception?.description?.split('\n')[0]||'JS exception');
      if(method==='Network.responseReceived'&&params.response.status>=400){
        failures.push(params.response.status+' '+new URL(params.response.url).pathname);
      }
    });
    await page('Runtime.enable');
    await page('Network.enable');
    await page('Page.enable');
    await page('Page.addScriptToEvaluateOnNewDocument',{source:
      'if(location.origin==='+JSON.stringify(new URL(address).origin)+')localStorage.setItem("quorum.nativeBrowser.v1",'+JSON.stringify(token)+')'});
    const run=async expression=>{
      const {result,exceptionDetails}=await page('Runtime.evaluate',{expression,returnByValue:true});
      if(exceptionDetails)assert.fail(exceptionDetails.exception?.description||expression);
      return result.value;
    };
    const until=async expression=>{
      for(let i=0;i<120;i++){
        assert.deepEqual(failures,[]);
        if(await run(expression))return;
        await wait(60);
      }
      assert.fail('Timeout waiting for '+expression);
    };
    const item=sel=>'document.querySelector('+JSON.stringify(sel)+')';
    const click=sel=>run(item(sel)+'.click()');
    const viewport=async width=>{
      await page('Emulation.setDeviceMetricsOverride',{width,height:810,deviceScaleFactor:1,mobile:width<600});
      await wait(150);
      assert.ok(await run('document.documentElement.scrollWidth<=innerWidth'),'page overflows '+width);
    };
    await viewport(1350);
    await page('Page.navigate',{url:address});
    await until(item('#room-title')+'?.textContent==="테스트 세션"');
    await click('#sidebar-engines');
    await until(item('#connection-dialog')+'.open && document.querySelectorAll("#connection-list > li").length>=3');
    assert.deepEqual(await run('Array.from(document.querySelectorAll("#engine-dots .engine-pill"),p=>p.dataset.engine)'),['anti','claude','codex']);
    await click('#refresh-connections');
    await until('!'+item('#refresh-connections')+'.disabled');
    await run(item('#connection-dialog')+'.close()');
    await click('#open-settings');
    await until(item('#settings-dialog')+'.open');
    assert.equal(await run(item('#settings-full-access')+'.disabled'),false);
    assert.equal(await run(item('#settings-allow-shell')+'.disabled'),false);
    // Only fixture rooms are used. Cancel an elevated grant, then grant a
    // narrower test permission and revoke it without starting any CLI.
    await run('window.confirm = () => false');
    await click('#settings-full-access');
    await click('#settings-form [type=submit]');
    await until(item('#settings-error')+'.textContent.includes("권한")');
    assert.equal((await classic('rooms/'+room.id)).fullAccess,false);
    await click('#settings-full-access');
    await click('#settings-allow-shell');
    await run('window.confirm = () => true');
    await click('#settings-form [type=submit]');
    await until('!'+item('#settings-dialog')+'.open');
    assert.equal((await classic('rooms/'+room.id)).allowTestShell,true);
    await click('#open-settings');
    await click('#settings-allow-shell');
    await click('#settings-form [type=submit]');
    await until('!'+item('#settings-dialog')+'.open');
    assert.equal((await classic('rooms/'+room.id)).allowTestShell,false);
    await run('delete window.confirm');
    await classic('rooms/'+room.id+'/rename',{body:{name:'서버에서 변경'}});
    await until(item('#room-title')+'.textContent==="서버에서 변경"');
    await click('#open-create');
    await until(item('#create-dialog')+'.open');
    await run(item('#create-form [name=name]')+'.value="화면에서 생성"');
    await run(item('#create-form [name=workspace]')+'.value='+JSON.stringify(projects[1].root));
    await click('#create-form [type=submit]');
    await until(item('#room-title')+'.textContent==="화면에서 생성"');
    assert.equal((await classic('rooms')).length,2);
    await click('#open-settings');
    await until(item('#settings-dialog')+'.open');
    assert.equal(await run(item('#settings-full-access')+'.disabled'),true);
    assert.equal(await run(item('#settings-allow-shell')+'.disabled'),true);
    await run(item('#settings-dialog')+'.close()');
    await run(item('#draft')+'.value="보관할 초안";'+item('#draft')+'.dispatchEvent(new Event("input",{bubbles:true}))');
    await wait(500);
    await page('Page.reload',{ignoreCache:true});
    await until(item('#draft')+'?.value==="보관할 초안"');
    for(const width of [1024,768,390,320])await viewport(width);
    await click('#toggle-rooms');
    await until('document.body.classList.contains("show-rooms")');
    await click('#sidebar-engines');
    await until(item('#connection-dialog')+'.open');
    assert.deepEqual(failures,[]);
  }finally{
    client.send('Browser.close').catch(()=>{});
    await Promise.race([exit,wait(1500)]);
    if(browser.exitCode===null&&!browser.signalCode)browser.kill('SIGKILL');
    await exit;
  }
});
