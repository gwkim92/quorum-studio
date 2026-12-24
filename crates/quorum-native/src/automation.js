import {profileSelection} from './profiles.js';

const $ = id => document.getElementById(id);
const when = ms => new Date(ms).toLocaleString('ko-KR', {
  month:'short', day:'numeric', hour:'2-digit', minute:'2-digit',
});
const roles = {plan:'계획',work:'읽기',edit:'편집',review:'검토'};
const skipped = {
  remote:'원격 접속 중',busy:'다른 작업 실행 중',held:'이전 작업이 미완료',
  missed:'실행 시각 경과',scope:'프로젝트 변경',invalid:'계정 또는 입력 확인 필요',
};
const periods = new Map([
  ['manual','수동 실행만'],['once','한 번'],['weekdays','평일'],['daily','매일'],
  ['hourly','매시간 정각'],['interval:30m','30분마다'],
]);
const offsetLabel = offset => 'UTC'+(offset<0?'−':'+')+
  String(Math.floor(Math.abs(offset)/60)).padStart(2,'0')+':'+String(Math.abs(offset)%60).padStart(2,'0');

function describe(job){
  const {schedule,offsetMinutes,atMs}=job;
  if(schedule==='once')return when(atMs)+' 한 번';
  if(schedule==='manual'||schedule==='interval:30m')return periods.get(schedule);
  const [pattern,h,m]=schedule.split(':');
  return [periods.get(pattern),h&&h+':'+m,offsetLabel(offsetMinutes)].filter(Boolean).join(' ');
}

export function mountAutomation({node,label,getState,current,api,refresh,report,shortcuts}){
  const dialog=$('workspace-hub-dialog'),title=$('workspace-hub-title');
  const form=$('automation-form'),list=$('automation-list'),empty=$('automation-empty');
  const tabs=$('workspace-hub-tabs'),jobsPane=$('hub-pane-automations');
  const error=$('automation-error');
  const input=name=>form.elements.namedItem(name);
  const button=(caption,action,cls='quiet-button')=>{
    const btn=node('button',caption,cls);
    btn.type='button';
    btn.onclick=action;
    return btn;
  };
  const field=(caption,name,type,cls='field')=>{
    const wrap=node('label','',cls);
    const control=node('input');
    control.name=name;
    control.type=type;
    if(type==='checkbox')wrap.append(control,caption);
    else wrap.append(caption,control);
    return wrap;
  };
  const trigger=button('예약 작업 · 자동 배정',()=>open(false));
  trigger.id='open-room-automations';
  shortcuts.append(trigger);
  // The session settings button is disabled during a run. Keep the existing
  // header shortcut accessible for schedules that need pausing or deleting.
  const quick=$('open-reputation');
  quick.title='예약 작업 · 자동 배정';
  quick.setAttribute('aria-label',quick.title);
  quick.querySelector('.quiet-label').textContent='예약';
  quick.onclick=()=>open(false);

  $('hub-pane-memory').hidden=true;
  const routing=node('section','','hub-pane native-routing');
  jobsPane.after(routing);
  const jobsTab=button('예약 작업',()=>select(false),'quiet-button workspace-hub-tab');
  const routeTab=button('자동 배정',()=>select(true),'quiet-button workspace-hub-tab');
  routeTab.id='automation-routing-tab';
  tabs.setAttribute('role','group');
  tabs.setAttribute('aria-label','예약 작업과 자동 배정 설정');
  tabs.replaceChildren(jobsTab,routeTab);
  const toggle=field('최근 실행 기록을 자동 배정에 반영','smartRouting','checkbox','checkbox-field');
  const enabled=toggle.querySelector('input');
  enabled.id='settings-smart-routing';
  const evidence=node('div','','native-routing-rows');
  const changes=node('div','','native-routing-rows');
  routing.append(toggle,node('p','이 세션에서 같은 역할과 계정, 최근 확인된 모델의 기록을 비교합니다. 최근 30일 동안 에이전트별로 최대 30건까지 반영합니다.','field-hint'),
    node('p','응답 성공률, 성공한 작업의 소요 시간, CLI가 보고한 컨텍스트 사용량을 봅니다. 남은 계정 한도는 추정하지 않습니다. 비교 대상 중 한쪽에 기록이 3건 이상 있고 점수 차이가 7점 이상일 때만 배정을 바꿉니다. 직접 선택한 진행자와 에이전트, 재시도 단계는 그대로 둡니다.','field-hint'),changes,evidence);
  const schedule=input('schedule');
  schedule.replaceChildren(...Array.from(periods,([key,text])=>new Option(text,key,key==='manual',key==='manual')));
  const provider=input('mode');
  provider.name='provider';
  provider.closest('label').firstChild.textContent='읽기만 할 에이전트';
  provider.replaceChildren(new Option('자동 배정 · Codex 또는 Claude Code','auto'),new Option('Codex','codex'),new Option('Claude Code','claude'));
  const clock=field('실행 시각','clock','time');
  const date=field('실행 날짜와 시각','date','datetime-local');
  provider.closest('label').before(clock,date);
  input('clock').defaultValue='09:00';
  const confirm=field('이 프로젝트에서 선택한 프로필로 읽기 전용 작업을 허용합니다. 기본 프로필은 실행 당시 로그인한 계정을 사용합니다.','confirmed','checkbox','checkbox-field');
  const info=node('p','','field-hint native-schedule-info');
  error.before(confirm);
  input('confirmed').required=true;
  error.setAttribute('aria-live','polite');
  tabs.after(error);
  form.querySelector('h3').textContent='새 예약 작업';
  const submit=form.querySelector('[type=submit]');
  submit.textContent='작업 등록';
  jobsPane.prepend(info);
  function options(){
    const repeat=['daily','weekdays'].includes(schedule.value);
    clock.hidden=!repeat;
    input('clock').required=repeat;
    date.hidden=schedule.value!=='once';
    input('date').required=!date.hidden;
    input('confirmed').checked=false;
  }
  function select(showRouting){
    jobsPane.hidden=showRouting;
    routing.hidden=!showRouting;
    for(const [button,selected] of [[jobsTab,!showRouting],[routeTab,showRouting]]){
      button.classList.toggle('is-active',selected);
      button.setAttribute('aria-pressed',String(selected));
    }
    error.textContent='';
  }
  schedule.onchange=options;
  provider.onchange=()=>{input('confirmed').checked=false;};
  let id, jobsSignature, routeSignature, busy=false;
  function open(showRouting){
    const room=current();
    if(!room||dialog.open||busy)return;
    if(id!==room.id)form.reset();
    id=room.id;
    jobsSignature=routeSignature=null;
    options();
    select(showRouting);
    dialog.showModal();
    render();
  }
  async function update(path,payload,control,onSuccess){
    if(busy || !dialog.open || current()?.id!==id)return;
    busy=true;
    error.textContent='';
    control.disabled=true;
    try{
      await api('rooms/'+encodeURIComponent(id)+'/'+path,payload);
      onSuccess?.();
      await refresh(true);
    }catch(e){
      if(dialog.open)error.textContent=e.message;
      else report(e);
    }finally{
      control.disabled=control===submit&&(current()?.automations?.length||0)>=24;
      busy=false;
      render();
    }
  }
  form.onsubmit=e=>{
    e.preventDefault();
    const atMs=schedule.value==='once'?new Date(input('date').value).getTime():null;
    if(atMs!==null&&(!Number.isFinite(atMs)||atMs<=Date.now()||atMs>Date.now()+366*86400000)){
      error.textContent='지금부터 366일 이내의 미래 시각을 선택하세요.';
      return;
    }
    const period=clock.hidden?schedule.value:schedule.value+':'+input('clock').value;
    const payload={action:'create',name:input('name').value.trim(),prompt:input('prompt').value.trim(),
      schedule:period,atMs,offsetMinutes:-new Date().getTimezoneOffset(),provider:provider.value,
      profiles:profileSelection(),confirmed:input('confirmed').checked};
    if(!payload.name||!payload.prompt){error.textContent='이름과 요청을 입력하세요.';return;}
    update('automation',payload,submit,()=>{form.reset();options();});
  };
  enabled.onchange=()=>update('routing',{enabled:enabled.checked},enabled);
  function jobRow(job){
    const row=node('li','','automation-row');
    row.dataset.job=job.id;
    row.classList.toggle('is-paused',!job.enabled);
    const detail=node('details','','automation-info');
    const summary=node('summary',job.name);
    const state=job.enabled?(job.nextAt?'다음 실행 '+when(job.nextAt):'수동 대기'):
      (job.schedule==='once'?'예약 종료':'일시 중지');
    detail.append(summary,node('p',job.prompt,'native-schedule-prompt'));
    const info=node('div','','automation-info');
    info.append(detail,node('p',[describe(job),job.provider==='auto'?'자동 배정':label(job.provider),state].join(' · '),'field-hint'));
    if(job.lastAt)info.append(node('p','최근 실행 '+when(job.lastAt)+' · '+label(job.lastStatus),'field-hint'));
    if(job.skippedAt)info.append(node('p','건너뜀 '+when(job.skippedAt)+' · '+skipped[job.skipReason],'field-hint'));
    const actions=node('div','','automation-actions');
    const action=(text,mode,payload,question)=>{
      const btn=button(text,()=>{
        if(question&&!window.confirm(question))return;
        update('automation',{action:mode,id:job.id,...payload},btn);
      });
      btn.dataset.action=mode;
      btn.setAttribute('aria-label',job.name+' '+text);
      actions.append(btn);
    };
    if(job.enabled)action('지금 실행','run',{confirmed:true},job.name+' 작업을 읽기 전용으로 실행할까요?');
    if(job.schedule!=='once'||job.atMs>Date.now()&&!job.lastAt)
      action(job.enabled?'중지':'재개','enable',{enabled:!job.enabled});
    action('삭제','delete',{confirmed:true},job.name+' 예약을 삭제할까요? 이미 실행 중인 작업은 계속됩니다.');
    row.append(info,actions);
    return row;
  }
  function showJobs(room){
    const jobs=room.automations||[];
    const key=JSON.stringify([jobs,room.automationRemote]);
    if(jobsSignature===key)return;
    jobsSignature=key;
    const expanded=new Set([...list.querySelectorAll('details[open]')].map(detail=>detail.closest('li').dataset.job));
    const focused=document.activeElement;
    const focusedId=focused?.closest?.('li')?.dataset.job;
    const action=focused?.dataset.action;
    list.replaceChildren(...jobs.map(job=>{
      const row=jobRow(job);
      const run=row.querySelector('[data-action=run]');
      if(run)run.disabled=room.automationRemote;
      if(expanded.has(job.id))row.querySelector('details').open=true;
      return row;
    }));
    if(focusedId&&action){
      const row=[...list.children].find(row=>row.dataset.job===focusedId);
      ([...row?.querySelectorAll('button')||[]].find(btn=>btn.dataset.action===action)||jobsTab).focus({preventScroll:true});
    }
    empty.hidden=jobs.length>0;
    submit.disabled=jobs.length>=24;
    info.textContent=(room.automationRemote?'공유 중인 세션이나 마지막 요청이 원격인 세션에서는 예약이 실행되지 않습니다. ':'')+'이 프로젝트가 열려 있는 동안 실행합니다. 이전 대화는 전달하지 않습니다. 다른 작업이 진행 중이거나 이전 작업이 미완료인 경우, 원격 접속 중인 세션, 앱 종료 중 놓쳤거나 1분 넘게 지난 예약은 건너뜁니다. 반복 시각은 등록 시점의 시간대('+offsetLabel(-new Date().getTimezoneOffset())+')로 고정됩니다.'+
      (jobs.length>=24?' 이 세션에는 최대 24개까지 등록할 수 있습니다.':'');
  }
  function showRouting(room){
    if(!busy)enabled.checked=room.routing?.enabled!==false;
    const rows=room.routing?.rows||[], moves=room.run?.routing||[];
    const key=JSON.stringify([rows,moves]);
    if(routeSignature===key)return;
    routeSignature=key;
    changes.replaceChildren();
    if(moves.length)changes.append(node('strong','최근 요청에서 바뀐 배정'));
    const score=row=>label(row.agent)+' '+(row.count?row.score+'점':'기록 없음');
    for(const {from,to,stepId} of moves){
      changes.append(node('p',stepId+' · '+score(from)+' → '+score(to)));
    }
    evidence.replaceChildren(node('strong','역할별 응답 기록'));
    if(!rows.length)evidence.append(node('p','이 세션에 비교할 기록이 없습니다.','field-hint'));
    for(const row of rows){
      const metrics=[row.successes+'/'+row.count+'건 성공'];
      if(row.ms!=null)metrics.push('중앙값 '+(row.ms/1000).toLocaleString('ko-KR')+'초');
      if(row.tokens!=null)metrics.push('컨텍스트 중앙값 '+row.tokens.toLocaleString('ko-KR')+'토큰');
      const item=node('div');
      item.append(node('span',[roles[row.role],label(row.agent),row.model].filter(Boolean).join(' · ')),
        node('p',metrics.join(' · '),'field-hint'));
      evidence.append(item);
    }
  }
  function render(){
    const room=current();
    quick.hidden=!room?.automations?.length;
    if(!dialog.open)return;
    if(room?.id!==id){dialog.close();return;}
    title.textContent='예약 작업 · 자동 배정 — '+room.name;
    info.title=getState().project;
    showJobs(room);
    showRouting(room);
  }
  return {render};
}
