// Measure the embedded release client through Chrome with an isolated profile.
// Wait for two animation frames after the expected rendered text appears.
import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { chromeArgs, findChrome, pipeClient } from '../lib/screen-capture.js';

export async function measureRoom({home, address, classic, token, messages, sample}) {
  const browser = spawn(await findChrome(), chromeArgs(join(home,'browser')), {
    stdio:['ignore','ignore','ignore','pipe','pipe'],
  });
  const exit = once(browser, 'exit');
  const client = pipeClient(browser);
  try {
    const {targetId} = await client.send('Target.createTarget', {url:'about:blank'});
    const {sessionId} = await client.send('Target.attachToTarget', {targetId, flatten:true});
    const page = (method, params) => client.send(method,params,sessionId);
    await page('Page.enable');
    await page('Emulation.setDeviceMetricsOverride', {width:1350,height:810,deviceScaleFactor:1,mobile:false});
    await page('Page.addScriptToEvaluateOnNewDocument', {source:
      'if(location.origin==='+JSON.stringify(new URL(address).origin)+')localStorage.setItem("quorum.nativeBrowser.v1",'+JSON.stringify(token)+')'});
    async function run(expression) {
      const {result,exceptionDetails} = await page('Runtime.evaluate', {expression,returnByValue:true,awaitPromise:true});
      if (exceptionDetails) throw Error(exceptionDetails.text);
      return result.value;
    }
    let navigation;
    const settle = async name => {
      for (let i=0;i<300;i++) {
        if (await run('location.search.includes("sample='+navigation+'") && document.querySelector("#room-title")?.textContent==='+JSON.stringify(name)
          +' && document.querySelectorAll("#messages .message-body").length==='+messages)) {
          await run('new Promise(resolve=>requestAnimationFrame(()=>requestAnimationFrame(()=>resolve(true))))');
          return;
        }
        await delay(8);
      }
      throw Error('Room did not finish rendering');
    };
    const open = await sample(async i => {
      navigation = i;
      await page('Page.navigate',{url:new URL('/?room=room-0&sample='+i,address).href});
      await settle('Workspace 0');
    },5);
    const nodes = await run('document.querySelectorAll("#messages *").length');
    const rename = await sample(async i => {
      const name = 'Reload '+i;
      await classic('rooms/room-0/rename', {body:{name}});
      await settle(name);
    },7);
    const gap = await run('(() => {const s=document.querySelector("#scroll"); return s.scrollHeight-s.clientHeight-s.scrollTop;})()');
    assert.ok(Math.abs(gap)<=2, 'long room should stay at the latest message, gap '+gap);
    const located = await run(`(() => {
      getSelection().removeAllRanges();
      return window.find("content. 123",false,false,true) &&
        getSelection().anchorNode.parentElement.closest("[data-msg-id]")?.dataset.msgId;
    })()`);
    assert.equal(located, 'message-123');
    const anchor = await run(`(async () => {
      const row = document.querySelector('[data-msg-id="message-123"]');
      row.scrollIntoView({block:"center"});
      await new Promise(done=>requestAnimationFrame(()=>requestAnimationFrame(()=>done())));
      const control = row.querySelector('summary') || row.querySelector('.msg-action-btn');
      if (!control?.getClientRects().length) throw Error('Action is not visible');
      control.focus();
      if (control.tagName === "SUMMARY") control.click();
      window.anchorControl = control;
      await new Promise(done=>requestAnimationFrame(()=>requestAnimationFrame(()=>done())));
      return row.getBoundingClientRect().top;
    })()`);
    assert.equal(await run('document.activeElement===window.anchorControl'),true);
    await classic('rooms/room-0/rename',{body:{name:'Reading history'}});
    await settle('Reading history');
    assert.equal(await run('document.activeElement===window.anchorControl'),true);
    assert.equal(await run('window.anchorControl.tagName!=="SUMMARY" || window.anchorControl.parentElement.open'),true);
    const position = await run('window.anchorControl.closest("[data-msg-id]").getBoundingClientRect().top');
    assert.ok(Math.abs(anchor-position)<=2, 'reading position moved by '+(position-anchor));
    return {open,rename,nodes};
  } finally {
    client.send('Browser.close').catch(()=>{});
    await Promise.race([exit,delay(1500)]);
    if(browser.exitCode===null && !browser.signalCode) browser.kill();
    await exit;
  }
}
