import {mountAutomation} from './automation.js';
import {shortPath} from './layout-rules.js';
import {attachInlineTitleEdit, renderGenerationRail, renderReviewProgress} from './uistacks-ui.js';
import {people} from './conversation.js';

const $ = id => document.getElementById(id);
const providers = ['anti','claude','codex'];
const number = value => Number.isFinite(value) ? value.toLocaleString('ko-KR') : '미제공';
const hide = el => { if (el.matches(':popover-open')) el.hidePopover(); };
const text = (el,value) => { if(el.textContent!==value)el.textContent=value; };
const valueOf = (form,key) => form.elements.namedItem(key);
const coordinator = room => room?.coordinator || 'auto';

export function mountWorkspace({node,label,projects,getState,current,report,api,refresh,create,connect,inspect,restoreButton,openInspector}) {
  // Keep the same HTML, title editor and narrow-screen layout. Session settings
  // can change the preferred provider but never the startup directory or grants.
  const more=$('header-more');
  const telemetry=$('telemetry-bar');
  const host=$('room-coordinator-select');
  const title=$('room-title');
  more.addEventListener('click',e=>{if(e.target.closest('button'))hide(more);});
  $('open-team-panel').hidden=false;
  $('open-team-tab').onclick=()=>{hide($('team-popover'));openInspector('team');};
  $('open-panel-mobile').onclick=()=>$('toggle-inspector').click();
  document.addEventListener('click',e=>{
    const id=e.target.closest('[data-close]')?.dataset.close;
    if(id && $(id)?.open)$(id).close();
  });
  const newForm=$('create-form'), settings=$('settings-form');
  const controls=settings.querySelector('.settings-actions');
  $('delete-room').remove();
  const access=node('p','','field-hint');
  const shortcuts=node('div','','settings-tools-row');
  for(const [name,action] of [['계정 연결',connect],['도구 · Git',inspect]]){
    const btn=node('button',name,'quiet-button');
    btn.type='button';
    btn.onclick=action;
    shortcuts.append(btn);
  }
  settings.replaceChildren(...['name','workspace','coordinator'].map(name=>valueOf(settings,name).closest('label')), $('settings-path-hint'),access,shortcuts,$('settings-error'),controls);
  const automation=mountAutomation({node,label,getState,current,api,refresh,report,shortcuts});
  // This client asks for a name and a coordinator only; it does not read the other fields.
  for(const id of ['create-project-picks','create-request-wrap','create-participants','create-gh-account-wrap','create-allow-tests','create-options-summary'])$(id).hidden=true;
  valueOf(newForm,'name').placeholder='예: 결제 오류 조사';
  const path=valueOf(newForm,'workspace');
  path.closest('.field').querySelector('.optional').textContent='선택한 프로젝트';
  for(const field of [host,valueOf(newForm,'coordinator'),valueOf(settings,'coordinator')]){
    field.prepend(new Option(field===host?'자동':'자동 배정', 'auto'));
  }
  for(const form of [newForm,settings]){
    valueOf(form,'workspace').readOnly=true;
    valueOf(form,'workspace').removeAttribute('list');
    valueOf(form,'name').maxLength=80;
  }
  $('create-connection-action').hidden=false;
  $('create-connection-status').textContent='진행자가 연결되지 않으면 사용 가능한 다른 계정으로 진행합니다.';
  $('create-open-connections').onclick=connect;
  let defaultHost='auto';
  function openForm(edit=false){
    const room=edit?current():null;
    const form=room?settings:newForm;
    form.reset();
    form.dataset.id=room?.id||'';
    valueOf(form,'workspace').value=getState().project;
    valueOf(form,'name').value=room?.name || '';
    valueOf(form,'coordinator').value=room?coordinator(room):defaultHost;
    $('create-error').textContent=$('settings-error').textContent='';
    $('settings-path-hint').textContent='이 세션의 프로젝트는 생성할 때 지정한 폴더로 고정됩니다.';
    access.textContent=getState().edits?'편집 권한과 Git 사본 사용은 입력창에서 요청마다 선택합니다.':'읽기 전용으로 연 프로젝트입니다.';
    if(!room){projects.populate();$('create-options').open=true;}
    form.closest('dialog').showModal();
    valueOf(form,'name').focus();
  }
  async function change(id,patch){
    await api('rooms/'+encodeURIComponent(id)+'/settings',patch);
    await refresh(true);
  }
  for(const form of [newForm,settings])form.onsubmit=async e=>{
    e.preventDefault();
    const name=valueOf(form,'name').value.trim();
    const provider=valueOf(form,'coordinator').value;
    const error=$(form===newForm?'create-error':'settings-error');
    if(!name){error.textContent='세션 이름을 입력하세요.';return;}
    const button=form.querySelector('[type=submit]');
    if(button.disabled)return;
    button.disabled=true;
    try{
      if(form===newForm)await projects.createRoom(name,provider,create);
      else await change(form.dataset.id,{name,coordinator:provider});
      form.closest('dialog').close();
      $('draft').focus();
    }catch(err){error.textContent=err.message;}
    finally{button.disabled=false;}
  };
  const editing=attachInlineTitleEdit({
    titleEl:title,canEdit:()=>!!current()&&current().run?.status!=='running',
    getCurrentName:()=>current()?.name,
    onSave:async name=>{try{await change(current().id,{name});}catch(e){report(e);}},
  });
  host.onchange=async()=>{
    const room=current();
    if(!room){defaultHost=host.value;return;}
    host.disabled=true;
    try{await change(room.id,{coordinator:host.value});}
    catch(err){host.value=coordinator(current());report(err);}
    finally{host.disabled=current()?.run?.status==='running';}
  };
  $('open-settings').onclick=()=>openForm(true);
  const usage=node('dialog','','native-tools native-usage');
  const rows=node('section');
  const close=node('button','닫기','secondary');
  close.onclick=()=>usage.close();
  const titleUsage=node('h2','세션 사용량');
  usage.setAttribute('aria-label','세션 사용량');
  usage.append(titleUsage,node('p','이 세션에서 CLI가 응답과 함께 보고한 토큰만 집계합니다. 계정의 전체 사용량이나 남은 한도는 포함하지 않습니다.','field-hint'),rows,close);
  document.body.append(usage);
  $('open-usage').onclick=()=>{showUsage(current());usage.showModal();};
  function readings(room,id){
    return (room?.messages||[]).filter(m=>m.author===id&&m.usage).map(m=>m.usage);
  }
  function showUsage(room){
    rows.replaceChildren();
    for(const id of providers){
      const data=readings(room,id);
      const latest=data.at(-1);
      const sum=key=>{
        const values=data.map(v=>v[key]).filter(Number.isFinite);
        return values.length ? number(values.reduce((a,b)=>a+b,0)) : '미제공';
      };
      const row=node('article');
      row.append(node('strong',[people[id].product,data.findLast(v=>v.model)?.model].filter(Boolean).join(' · ')));
      if(!latest)row.append(node('p','아직 보고된 사용량이 없습니다.','field-hint'));
      else{
        row.append(node('p','입력 '+sum('input')+'  ·  출력 '+sum('output')+'  ·  합계 '+sum('total')));
        if(Number.isFinite(latest.contextUsed))row.append(node('p','최근 컨텍스트 '+number(latest.contextUsed)+' / '+number(latest.contextWindow),'field-hint'));
      }
      rows.append(row);
    }
  }
  const models=$('room-models');
  function updateModels(room){
    const latest=providers.map(id=>readings(room,id).at(-1));
    const key=JSON.stringify(latest);
    if(models.dataset.key===key)return;
    models.dataset.key=key;
    models.replaceChildren(...providers.map((id,i)=>{
      const item=node('li','','room-model '+id);
      const stats=latest[i];
      item.append(node('span','','room-model-dot'),node('strong',people[id].name));
      if(stats?.model)item.append(node('span',stats.model,'room-model-id'));
      if(Number.isFinite(stats?.contextUsed)&&stats.contextWindow>0){
        const percent=Math.round(stats.contextUsed*100/stats.contextWindow);
        const badge=node('span',percent+'%','room-model-ctx is-'+(percent>=90?'danger':percent>=75?'warn':'ok'));
        badge.title='컨텍스트 '+number(stats.contextUsed)+' / '+number(stats.contextWindow);
        item.append(badge);
      }
      item.title=[people[id].product,stats?.model,Number.isFinite(stats?.total)?'최근 응답 '+number(stats.total)+' 토큰':''].filter(Boolean).join(' · ');
      return item;
    }));
  }

  const branch=$('git-branch-pill');
  const quick=$('git-quickbar-popover');
  const changes=node('p','','field-hint');
  const viewDiff=node('button','변경 내용 보기','quiet-button');
  viewDiff.onclick=()=>{hide(quick);openInspector('history');};
  const checkGit=node('button','새로고침','quiet-button');
  const tools=node('button','도구 · Git','quiet-button');
  tools.onclick=()=>{hide(quick);inspect();};
  quick.append(changes,viewDiff,checkGit,tools,restoreButton);
  let checking=false,gitKey;
  async function git(statusRequested=false){
    if(checking)return;
    checking=true;
    checkGit.disabled=true;
    try {
      if(!statusRequested){
        const {branch:name}=await api('git/branch');
        branch.hidden=!name;
        branch.textContent='⑂ '+name;
        branch.title='Git · '+name;
        return;
      }
      changes.textContent='확인 중…';
      const {text:status,truncated}=await api('git/status');
      const [line,...rest]=status.trimEnd().split('\n');
      const name=line.replace(/^## (?:No commits yet on |Initial commit on )?/,'').split('...')[0];
      branch.hidden=!name || !line.startsWith('## ');
      branch.textContent='⑂ '+name;
      branch.title='Git · '+name;
      changes.textContent=rest.length?'변경 경로 '+rest.length+(truncated?'개 이상':'개'):'작업 폴더가 깨끗합니다.';
    }catch{branch.hidden=true;}
    finally{checking=checkGit.disabled=false;}
  }
  checkGit.onclick=()=>git(true);
  quick.addEventListener('toggle',e=>{if(e.newState==='open')void git(true);});
  window.addEventListener('focus',()=>{if(!document.hidden)void git();});

  const jump=$('chat-jump-latest'), scroll=$('scroll');
  jump.onclick=()=>{scroll.scrollTop=scroll.scrollHeight;};
  scroll.addEventListener('scroll',()=>{jump.hidden=scroll.scrollHeight-scroll.clientHeight-scroll.scrollTop<90;},{passive:true});
  const live=$('room-progress'),elapsed=$('run-live-elapsed');
  function tick(){
    if(live.hidden)return;
    const start=Date.parse(current()?.run?.startedAt);
    const seconds=Math.max(0,Math.floor((Date.now()-start)/1000));
    elapsed.textContent=Number.isFinite(seconds)?(seconds>59?Math.floor(seconds/60)+'분 ':'')+seconds%60+'초':'';
  }
  setInterval(tick,1000);
  function render(){
    automation.render();
    const state=getState(),room=current(),run=room?.run;
    const running=run?.status==='running';
    text(title,room?.name||'새 세션');
    document.title=title.textContent+' · Quorum';
    editing.sync();
    text($('workspace-detail'),shortPath(state.project));
    $('workspace-detail').title=state.project||'';
    host.value=room?coordinator(room):defaultHost;
    host.disabled=running;
    telemetry.hidden=$('room-coordinator-wrap').hidden=false;
    $('open-settings').hidden=!room;
    $('open-settings').disabled=running;
    updateModels(room);
    if(usage.open)showUsage(room);
    const key=JSON.stringify([room?.id,run?.id,run?.status]);
    if(key!==gitKey){gitKey=key;void git();}
    renderReviewProgress($('review-progress'),run);
    live.hidden=!running;
    if(running){
      const count=run.steps.filter(s=>s.status==='done').length;
      const focus=run.steps.filter(s=>s.status==='running').map(s=>[label(s.agent),s.title||label(s.role)].join(' · '));
      text($('run-live-stage'),focus.join(' / ')||label(run.stage));
      $('run-live-count').hidden=run.steps.length<2;
      text($('run-live-count'),count+'/'+run.steps.length);
      const rail=$('run-live-rail');
      rail.hidden=run.steps.length<2;
      if(!rail.hidden)renderGenerationRail(rail,{run:{...run,stage:run.merge?'정리':run.stage},active:true});
      tick();
    }
  }
  return {render,create:()=>openForm(),rename:()=>openForm(true),defaultHost:()=>defaultHost};
}
