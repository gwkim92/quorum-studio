// Desktop smoke test of the original client embedded in the installed Rust host.
// The temporary browser, host, credentials, projects and CLI lookup are isolated.
import test from 'node:test';
import assert from 'node:assert/strict';
import {spawn} from 'node:child_process';
import {createHash,randomUUID} from 'node:crypto';
import {once} from 'node:events';
import {mkdirSync,readFileSync,writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {setTimeout as wait} from 'node:timers/promises';
import {chromeArgs,findChrome,pipeClient} from '../lib/screen-capture.js';
import {fixture} from './rust-classic-fixture.mjs';

test('installed Rust uses the original workspace, agent dock, settings, document attachments and live session updates', {timeout:45000}, async t=>{
  const {dir,home,start,token,projects}=fixture(t);
  // Seed a completed automatic reply without running a provider.
  const workspace=projects[0].root, runId=randomUUID(), text='설정에 저장 버튼을 추가해 줘';
  const at=new Date().toISOString();
  const archived={id:randomUUID(),mode:'work',request:'이전 검토',startedAt:new Date(Date.parse(at)-90000).toISOString(),endedAt:at,status:'error',taskIds:[],
    reviewProgress:{passed:2,failed:1,pending:1,total:4,elapsedMs:61500,inputTokens:15000,outputTokens:740,
      costUsd:0.000041,executed:2,reused:1,requirements:{done:1,total:3},browser:'not_run',baseline:{existing:1}}};
  const room={id:randomUUID(),name:'테스트 세션',workspace,coordinator:'claude',tasks:[],history:[archived],
    nativeRun:{id:runId,batch:runId,classic:true,status:'done',mode:'discuss',requestedMode:'auto',
      hasWorkspace:true,action:'direct',write:false,automatic:true,text,coordinator:'claude',startedAt:at,endedAt:at,
      steps:[{stepId:'decide',role:'decide',agent:'claude',status:'done',write:false}]},
    messages:[{id:randomUUID(),author:'user',runId,text,at},
      {id:randomUUID(),author:'claude',runId,at,text:'저장 버튼을 추가할 수 있습니다.',coordinator:true,nativeStep:'decide'}]};
  const data={version:1,rooms:[room],nativeProject:workspace};
  const hash=value=>createHash('sha256').update(value).digest('hex');
  writeFileSync(join(dir,'projects',hash(workspace),'native-rooms.json'),
    JSON.stringify({...data,checksum:hash(JSON.stringify(data))}));
  // Hold each chunk until the browser observes the previous one. The fixture
  // uses only its private HOME and never launches a real provider.
  writeFileSync(join(home,'claude'),`#!/bin/sh
case "$*" in
  "--version") echo 'fixture 1.2.3';;
  "auth status --json") echo '{"loggedIn":true}';;
  "--print --verbose "*)
    /bin/cat >"$HOME/fixture-prompt"
    wait_for() {
      i=0
      while [ ! -f "$HOME/$1" ]; do
        [ "$i" -lt 150 ] || exit 1
        i=$((i+1))
        /bin/sleep 0.1
      done
    }
    echo '{"type":"stream_event","event":{"delta":{"type":"text_delta","text":"First chunk"}}}'
    wait_for next-chunk
    echo '{"type":"stream_event","event":{"delta":{"type":"text_delta","text":" then second"}}}'
    wait_for finish-stream
    echo '{"type":"result","session_id":"fixture","result":"First chunk then second"}';;
  *) exit 1;;
esac
`,{mode:0o700});
  const {address,classic}=await start();
  const browser=spawn(await findChrome(),chromeArgs(join(home,'browser')),{stdio:['ignore','ignore','ignore','pipe','pipe']});
  const exit=once(browser,'exit');
  const client=pipeClient(browser);
  try {
    const {targetId}=await client.send('Target.createTarget',{url:'about:blank'});
    const {sessionId}=await client.send('Target.attachToTarget',{targetId,flatten:true});
    const page=(method,params)=>client.send(method,params,sessionId);
    const origin=new URL(address).origin;
    const failures=[],documentReads=[];
    let expectSend=false;
    client.on(({sessionId:id,method,params})=>{
      if(id!==sessionId)return;
      if(method==='Network.requestWillBeSent'){
        const request=params.request,url=new URL(request.url);
        const auth=Object.entries(request.headers).find(([key])=>key.toLowerCase()==='x-quorum-auth')?.[1];
        if(request.url.includes(token)||(url.origin!==origin&&(auth||url.searchParams.has('qa')))){
          failures.push('Browser credentials must stay on the fixture origin and out of document URLs');
        }
        if(request.method==='POST'&&url.pathname.endsWith('/message')){
          if(!expectSend)failures.push('Editing a draft must not send a message');
          expectSend=false;
        }
        if(request.method==='GET'&&url.pathname.includes('/attachments/')){
          documentReads.push({path:url.pathname,authenticated:url.origin===origin&&auth===token&&!url.search});
        }
      }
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
    const setDraft=value=>run(item('#draft')+'.value='+JSON.stringify(value)+';'+item('#draft')+'.dispatchEvent(new Event("input",{bubbles:true}))');
    const viewport=async width=>{
      await page('Emulation.setDeviceMetricsOverride',{width,height:810,deviceScaleFactor:1,mobile:width<600});
      await wait(150);
      assert.ok(await run('document.documentElement.scrollWidth<=innerWidth'),'page overflows '+width);
    };
    await viewport(1350);
    await page('Page.navigate',{url:address});
    await until(item('#room-title')+'?.textContent==="테스트 세션"');
    // The installed client must confirm the current room, update the chip
    // and allow revocation without dispatching a turn or changing the draft.
    const preflight='rooms/'+room.id+'/preflight';
    await setDraft('초안 유지');
    await until('!'+item('#open-preflight')+'.hidden');
    await click('#open-preflight');
    await until(item('#preflight-dialog')+'.open && '+item('#preflight-results')+'.textContent.includes("Git HEAD")');
    await click('#preflight-results .preflight-grant summary');
    await click('#preflight-results .preflight-grant button');
    await until(item('#preflight-results')+'.textContent.includes("항상 허용 해제")');
    assert.equal((await classic(preflight)).alwaysHost,true);
    assert.match(await run(item('#open-preflight')+'.textContent'),/항상 허용/);
    await click('#preflight-results button');
    await until(item('#preflight-results .preflight-grant summary')+'?.textContent.includes("항상 허용")');
    assert.equal((await classic(preflight)).alwaysHost,false);
    await click('#preflight-dialog [data-close]');
    assert.equal(await run(item('#draft')+'.value'),'초안 유지');
    await setDraft('');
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
    const editWork='#messages .message-work-draft';
    assert.equal(await run('Boolean('+item(editWork)+')'),false);
    const granted=await classic('rooms/'+room.id+'/settings',{body:{name:room.name,workspace,
      fullAccess:true,allowTestShell:true,nativeConfirmAccess:room.id}});
    assert.deepEqual(granted.directWorkDraft,{runId,text});
    await until(item(editWork)+'?.getClientRects().length');
    await setDraft('작성 중인 요청');
    await click(editWork);
    assert.equal(await run(item('#draft')+'.value'),'작성 중인 요청');
    await setDraft('');
    await click(editWork);
    assert.equal(await run(item('#draft')+'.value'),'/work '+text);
    assert.equal(await run('document.activeElement==='+item('#draft')),true);
    assert.equal((await classic('rooms/'+room.id)).run.id,runId);
    await setDraft('');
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
    await setDraft('보관할 초안');
    await wait(500);
    await page('Page.reload',{ignoreCache:true});
    await until(item('#draft')+'?.value==="보관할 초안"');
    for(const width of [1024,768,390,320])await viewport(width);
    await click('#toggle-rooms');
    await until('document.body.classList.contains("show-rooms")');
    await click('#sidebar-engines');
    await until(item('#connection-dialog')+'.open');
    // The archived run owns the review totals. The current direct reply has no review.
    await page('Page.navigate',{url:new URL('/?room='+room.id+'&run='+archived.id,address).href});
    const review=item('#run-review');
    await until(item('#run-dialog')+'?.open && '+review+'?.getClientRects().length');
    assert.equal(await run(item('#review-progress')+'.hidden'),true);
    assert.match(await run(review+'.innerText'),/검토 2\/4 통과 · 실패 1건 · 검증 안 됨 1건 · 요구사항 1\/3 확인 · 브라우저 확인 필요/);
    assert.match(await run(review+'.innerText'),/에이전트 실행 합계 1분 1초 .*0\.000041 USD/);
    await click('#run-review summary');
    assert.match(await run(review+'.innerText'),/토큰 입력 15,000 · 출력 740 .*테스트 결과 1건 재사용 · 수정 전에도 실패한 검사 1건/);
    for(const width of [320,1350]){
      await viewport(width);
      assert.ok(await run(review+'.scrollWidth<='+review+'.clientWidth'),'review overflows '+width);
    }
    await run(item('#run-dialog')+'.close()');
    // The file picker and a failed drop must preserve the draft. Removing
    // the staged file must also remove it from the eventual provider input.
    await viewport(320);
    const draft='/discuss @클로 확인해 줘',strip=item('#composer-attachments');
    await setDraft(draft);
    await click('#composer-tools-trigger');
    await until(item('#attach-image-btn')+'?.getClientRects().length');
    assert.ok(await run(item('#attach-file-input')+'.accept.split(",").includes(".md")'));
    await click('#composer-tools-trigger');
    const removed=join(home,'removed.txt');
    writeFileSync(removed,'discarded-95127');
    const {root}=await page('DOM.getDocument');
    const {nodeId}=await page('DOM.querySelector',{nodeId:root.nodeId,selector:'#attach-file-input'});
    await page('DOM.setFileInputFiles',{nodeId,files:[removed]});
    await until(strip+'.textContent.includes("removed.txt")');
    assert.equal(await run(`(()=>{
      const dataTransfer=new DataTransfer();
      dataTransfer.items.add(new File(["unsupported"],"unsupported.exe"));
      return document.querySelector('#composer').dispatchEvent(new DragEvent('drop',{dataTransfer,bubbles:true,cancelable:true}));
    })()`),false);
    await until(item('#compose-status.error')+'?.textContent.includes("unsupported.exe")');
    assert.equal(await run(item('#draft')+'.value'),draft);
    await click('#composer-attachments .attachment-remove');
    assert.ok(await run(strip+'.hidden && '+item('#draft')+'.required'));

    // Clipboard files can have no MIME. Exercise the long, non-ASCII name
    // on the narrowest viewport, through to an actual browser download.
    const name='프로젝트 회의록과 변경 요청 사항을 정리한 문서 12월.md';
    const content='# 첨부 확인\r\nbrowser-document-64723\r\n';
    assert.equal(await run(`(()=>{
      const clipboardData=new DataTransfer();
      clipboardData.items.add(new File([${JSON.stringify(content)}],${JSON.stringify(name)}));
      return document.querySelector('#draft').dispatchEvent(new ClipboardEvent('paste',{clipboardData,bubbles:true,cancelable:true}));
    })()`),false);
    await until(item('#composer-attachments .attachment-name')+'?.textContent==='+JSON.stringify(name));
    assert.ok(await run('!'+strip+'.querySelector("img") && !'+item('#draft')+'.required'));
    assert.ok(await run(strip+'.scrollWidth<='+strip+'.clientWidth'),'attachment strip overflows 320px');
    assert.equal(await run(item('#draft')+'.value'),draft);
    expectSend=true;
    await click('#send');
    const pending=item('#messages .message-body.pending');
    await until(pending+'?.textContent.includes("First chunk")');
    assert.equal(expectSend,false);
    assert.ok(await run(strip+'.hidden && !'+item('#draft')+'.value'));
    const prompt=readFileSync(join(home,'fixture-prompt'),'utf8');
    assert.match(prompt,/browser-document-64723/);
    assert.doesNotMatch(prompt,/discarded-95127/);
    await run('window.pendingReply='+pending+'; true');
    writeFileSync(join(home,'next-chunk'),'');
    await until(pending+'?.textContent.includes("First chunk then second")');
    assert.equal(await run('window.pendingReply==='+pending),true);
    assert.equal(await run(pending+'.dataset.copy'),'First chunk then second');
    writeFileSync(join(home,'finish-stream'),'');
    await until('!'+pending+' && '+item('#messages')+'.textContent.includes("First chunk then second")');
    // The host stores a reply a moment before it ends the run.
    let saved=await classic('rooms/'+room.id);
    for(let i=0;i<40&&saved.run.status==='running';i++){
      await wait(50);
      saved=await classic('rooms/'+room.id);
    }
    assert.equal(saved.run.status,'done');
    assert.equal(saved.messages.filter(m=>m.text==='First chunk then second').length,1);
    const files=saved.messages.findLast(m=>m.author==='user').attachments;
    assert.deepEqual(files.map(f=>[f.name,f.mimeType]),[[name,'text/markdown']]);
    const download='#messages .user .document-download';
    await until(item(download)+'?.getClientRects().length');
    await run('window.beforeNavigation=true');
    await page('Page.navigate',{url:new URL('/?room='+room.id,address).href});
    await until('!window.beforeNavigation && '+item(download)+'?.getClientRects().length');
    assert.equal(await run(item(download+' .attachment-name')+'.textContent'),name);
    assert.equal(await run('Boolean('+item('#messages .user .message-attachment-img')+')'),false);
    assert.deepEqual(documentReads,[],'documents should not be fetched before clicking download');
    const downloadPath=join(home,'downloads');
    mkdirSync(downloadPath);
    await client.send('Browser.setDownloadBehavior',{behavior:'allow',downloadPath,eventsEnabled:true});
    let started,completed;
    client.on(({method,params})=>{
      if(method==='Browser.downloadWillBegin')started=params;
      if(method==='Browser.downloadProgress'&&params.state==='completed')completed=params.guid;
    });
    await click(download);
    for(let i=0;i<120&&!completed;i++)await wait(60);
    assert.ok(started?.url.startsWith('blob:'+origin+'/'),'download must use a same-origin blob');
    assert.equal(completed,started.guid);
    assert.equal(started.suggestedFilename.normalize(),name);
    assert.equal(readFileSync(join(downloadPath,name),'utf8'),content);
    assert.deepEqual(documentReads,[{path:files[0].url,authenticated:true}]);
    const menu='#messages .message:not(.user) .message-menu-trigger';
    for(const width of [390,320]){
      await viewport(width);
      assert.ok(await run(item('#messages')+'.scrollWidth<='+item('#messages')+'.clientWidth'),'chat overflows '+width);
      assert.ok(await run(item(menu)+'.offsetWidth>=44 && '+item(menu)+'.offsetHeight>=44'));
      await click(menu);
      await until(item('#messages .message-actions:popover-open')+'?.getClientRects().length');
      await run(item('#messages .message-actions:popover-open')+'.hidePopover()');
    }

    // A project's settings can only be used after every command has been in view.
    mkdirSync(join(workspace,'.claude'));
    writeFileSync(join(workspace,'.claude','settings.json'),JSON.stringify({hooks:{SessionStart:[{hooks:
      Array.from({length:30},(_,i)=>({type:'command',command:'echo '+i}))}]}}));
    await viewport(1200);
    await run('window.beforeNavigation=true');
    await page('Page.navigate',{url:new URL('/?room='+room.id,address).href});
    const approval=item('#room-project-cli .primary')+'?.getAttribute("aria-disabled")';
    await until('!window.beforeNavigation && '+approval+'==="true"');
    await run(item('#room-project-cli .project-mcp-scroll')+'.scrollTop=1e6');
    await until(approval+'==="false"');
    assert.deepEqual(failures,[]);
  }finally{
    client.send('Browser.close').catch(()=>{});
    await Promise.race([exit,wait(1500)]);
    if(browser.exitCode===null&&!browser.signalCode)browser.kill('SIGKILL');
    await exit;
  }
});
