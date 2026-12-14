// Project-scoped host memory owns the processes and history. Changing tabs,
// switching projects and reloading the page never starts or cancels a job.
const $ = id => document.getElementById(id);
const labels = {running:'실행 중',stopping:'중지 중',stopped:'중지됨',done:'완료',failed:'실패',timeout:'시간 초과'};
const clean = text => text.replace(/\u001b\[[0-?]*[ -/]*[@-~]/gu,'')
  .replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f\u202a-\u202e\u2066-\u2069]/gu,'');

export function mountTerminal({node,api,getState}) {
  const toggle=$('toggle-terminal'), drawer=$('terminal-drawer'), output=$('terminal-output');
  const form=$('terminal-form'), input=$('terminal-input'), run=form.querySelector('button');
  const clear=$('terminal-clear'), close=$('terminal-close');
  const stop=node('button','중지','quiet-button');
  stop.type='button';
  stop.id='native-terminal-stop';
  clear.before(stop);
  const notice=node('p','','field-hint native-terminal-notice');
  notice.setAttribute('role','status');
  output.before(notice);
  input.setAttribute('aria-label','프로젝트 폴더에서 실행할 명령');
  input.setAttribute('autocapitalize','none');
  input.setAttribute('autocorrect','off');
  let initialized=false, revision=-1, entries=[], timer, running=false, polling=false, busy=false;
  let activeSince=0, cursor=0, draftCommand='', error='';
  const pending=()=>entries.at(-1);
  function controls(){
    toggle.classList.toggle('is-running',running);
    toggle.title=running?'터미널 실행 중 (⌘J)':'내장 터미널 (⌘J)';
    toggle.setAttribute('aria-label',toggle.title);
    clear.disabled=busy||running||!entries.length;
    stop.hidden=!running;
    stop.disabled=busy||pending()?.status==='stopping';
    run.disabled=busy||running||!input.value.trim();
    input.readOnly=busy;
    notice.classList.toggle('is-error',!!error);
    notice.textContent=error||getState().project+' · 로컬 셸에서 직접 실행 · 입력 대기 불가 · 최대 8시간';
    notice.title=notice.textContent;
    for(const preset of drawer.querySelectorAll('[data-term-cmd]'))preset.disabled=busy;
  }
  function attach(job){
    const draft=$('draft');
    const body=clean(job.output);
    const excerpt=(job.truncated||body.length>9000?'… 앞부분 생략\n':'')+body.slice(-9000);
    const text=('$ '+job.command+'\n'+excerpt).replaceAll('@','@\u200b').replace(/^/gmu,'> ');
    const next=[draft.value,text].filter(Boolean).join('\n\n');
    if(draft.maxLength>0&&next.length>draft.maxLength){
      error='메시지 길이 제한을 넘습니다. 필요한 출력만 복사해 주세요.';
      controls();
      return;
    }
    draft.value=next;
    draft.dispatchEvent(new Event('input',{bubbles:true}));
    draft.focus();
  }
  function draw(job) {
    const article=node('article','','terminal-entry');
    const success=job.status==='done', failed=['timeout','failed'].includes(job.status);
    article.classList.toggle('is-error',failed);
    article.dataset.job=job.id;
    const header=node('div','','terminal-entry-head');
    const status=labels[job.status]+(job.exitCode!=null?' ('+job.exitCode+')':'');
    const duration=node('span',(job.durationMs/1000).toFixed(1)+'초','terminal-entry-dur');
    const code=node('span',status,'terminal-entry-exit'+(success?' is-ok':failed?' is-err':''));
    header.append(node('code','$ '+clean(job.command),'terminal-entry-cmd'),code,duration);
    article.append(header);
    if(job.output){
      const body=node('pre',(job.truncated?'… 마지막 64 KiB 표시\n':'')+clean(job.output),'terminal-entry-body');
      article.append(body);
      if(!['running','stopping'].includes(job.status)){
        const button=node('button','초안에 추가','quiet-button terminal-attach-btn');
        button.type='button';
        button.title='전송 전에 민감한 정보를 지워 주세요.';
        button.onclick=()=>attach(job);
        header.append(button);
      }
    }
    return article;
  }
  function paint(){
    const nearEnd=el=>el.scrollHeight-el.clientHeight-el.scrollTop<30;
    const follow=nearEnd(output);
    const all=output.querySelectorAll('.terminal-entry');
    if(!all.length||all.length!==entries.length||entries.some((j,i)=>all[i].dataset.job!==j.id)){
      output.replaceChildren(...entries.map(draw));
    }else{
      const old=all[all.length-1], body=old.querySelector('pre');
      const scroll=body&&!nearEnd(body)?body.scrollTop:null;
      const updated=draw(pending());
      old.replaceWith(updated);
      if(scroll!=null)updated.querySelector('pre').scrollTop=scroll;
      else if(updated.querySelector('pre'))updated.querySelector('pre').scrollTop=updated.querySelector('pre').scrollHeight;
    }
    if(!entries.length)output.append(node('p','위 명령을 선택하거나 직접 입력한 뒤 실행하세요. 기록은 앱을 종료하면 지워집니다.','task-empty'));
    if(follow)output.scrollTop=output.scrollHeight;
  }
  function update(state){
    if(state.revision<revision)return;
    running=state.running;
    if(state.entries||state.latest){
      revision=state.revision;
      if(state.entries){
        if(pending()?.id!==state.entries.at(-1)?.id)cursor=state.entries.length;
        entries=state.entries;
      }else{
        entries[entries.length-1]=state.latest;
      }
      if(running)activeSince=performance.now()-pending().durationMs;
      if(!drawer.hidden)paint();
    }
    if(!drawer.hidden&&running){
      const timerLabel=output.lastElementChild?.querySelector('.terminal-entry-dur');
      if(timerLabel)timerLabel.textContent=((performance.now()-activeSince)/1000).toFixed(1)+'초';
    }
    controls();
  }
  function schedule(){
    clearTimeout(timer);
    if(!document.hidden&&(!drawer.hidden||running))timer=setTimeout(sync,drawer.hidden?2000:running?500:1800);
  }
  async function sync(){
    if(polling||busy)return;
    polling=true;
    try{
      const state=await api('terminal',{action:'state',after:revision,latest:pending()?.id});
      if(error==='터미널 연결을 확인하고 있습니다.')error='';
      update(state);
    }catch{
      error='터미널 연결을 확인하고 있습니다.';
      controls();
    }finally{
      polling=false;
      schedule();
    }
  }
  async function request(data){
    if(busy)return;
    error='';
    busy=true;
    controls();
    try{
      update(await api('terminal',data));
      if(data.action==='start'){
        input.value='';
        cursor=entries.length;
        draftCommand='';
      }
    }catch(e){
      error=e.message==='TERMINAL_BLOCKED'?'위험하거나 민감한 정보에 접근하는 명령은 실행할 수 없습니다.':e.message;
    }finally{
      busy=false;
      controls();
      schedule();
    }
  }
  function open(show){
    if(toggle.hidden)return;
    drawer.hidden=!show;
    toggle.classList.toggle('is-active',show);
    toggle.setAttribute('aria-expanded',String(show));
    if(show){
      paint();
      output.scrollTop=output.scrollHeight;
      input.focus();
      sync();
    }else{
      toggle.focus();
      schedule();
    }
  }
  toggle.onclick=()=>open(drawer.hidden);
  close.onclick=()=>open(false);
  clear.onclick=()=>request({action:'clear'});
  stop.onclick=()=>request({action:'stop',id:pending()?.id});
  for(const preset of drawer.querySelectorAll('[data-term-cmd]')){
    preset.onclick=()=>{input.value=preset.dataset.termCmd;input.focus();cursor=entries.length;controls();};
  }
  input.oninput=()=>{error='';cursor=entries.length;controls();};
  input.onkeydown=event=>{
    if(event.isComposing||busy||!['ArrowUp','ArrowDown'].includes(event.key))return;
    event.preventDefault();
    if(cursor===entries.length)draftCommand=input.value;
    cursor=Math.min(entries.length,Math.max(0,cursor+(event.key==='ArrowUp'?-1:1)));
    input.value=entries[cursor]?.command??draftCommand;
    controls();
  };
  document.addEventListener('visibilitychange',()=>{
    if(document.hidden)clearTimeout(timer);
    else if(initialized&&!toggle.hidden)sync();
  });
  document.addEventListener('keydown',event=>{
    if(toggle.hidden||event.isComposing||event.defaultPrevented||document.querySelector('dialog[open]'))return;
    if((event.ctrlKey||event.metaKey)&&!event.altKey&&!event.shiftKey&&event.key.toLowerCase()==='j'){
      event.preventDefault();
      open(drawer.hidden);
    }else if(!drawer.hidden&&event.key==='Escape'&&drawer.contains(event.target)){
      event.preventDefault();
      open(false);
    }
  });
  form.onsubmit=event=>{
    event.preventDefault();
    const command=input.value.trim();
    if(!command||busy||running||drawer.hidden||!getState().edits)return;
    request({action:'start',confirmed:true,command});
  };
  return {render(){
    toggle.hidden=!getState().edits;
    if(!initialized&&!toggle.hidden){
      initialized=true;
      controls();
      sync();
    }
  }};
}

// Build a fresh numeric loopback URL rather than resolving a user string
// against the authenticated Studio address. No query, fragment or userinfo.
export function previewAddress(raw,studioPorts){
  if(typeof raw!=='string'||raw.length>1024)return null;
  const match=/^(?:(?:http:\/\/)?(?:localhost|127\.0\.0\.1):)?([1-9]\d{3,4})(\/[a-z0-9/.~_-]*)?$/iu.exec(raw.trim());
  if(!match)return null;
  const port=Number(match[1]), path=match[2]||'/';
  if(port<1024||port>65535||[4387,8444,...studioPorts.map(Number)].includes(port))return null;
  if(path.includes('//')||path.split('/').some(s=>s==='.'||s==='..'))return null;
  return 'http://127.0.0.1:'+port+path;
}
