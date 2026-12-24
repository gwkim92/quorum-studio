// The remote listener owns its own HttpOnly cookie. Never send desktop credentials.
import { api } from './api-client.js';
const $=id=>document.getElementById(id);
const pair=$('pair'),ask=$('ask'),warning=$('warning'),messages=$('messages');
const input=ask.querySelector('textarea');
const invite=location.hash.slice(1)||(location.pathname==='/pair'&&new URLSearchParams(location.search).get('code'))||'';
const openingPair=location.pathname==='/pair';
history.replaceState(null,'','/');
$('code').value=/^[A-Fa-f0-9 -]{12,16}$/.test(invite)?invite:'';
$('device').placeholder='예) 내 휴대폰';
const sessions=$('sessions'),studio=$('studio'),studioStatus=$('studio-status');
let studioAvailable=false;
let token='',discovery=0,epoch=0,changing=false;
let roomId,revision,signature,loading=false,running=false,submitting=false;
const urls=new Set();
const names={codex:'코덱',anti:'안티',claude:'클로',user:'나',mail:'세션 메시지'};
const phases={running:'응답 중…',done:'응답 완료',failed:'작업 실패 · Mac에서 확인하세요.',stopped:'작업 중단'};
const create=(tag,text='')=>{
  const el=document.createElement(tag);
  el.textContent=text;
  return el;
};
// 이 화면은 앱의 Markdown 모듈을 받지 않습니다. 답변에 자주 나오는 제목, 목록, 표, 코드, 굵은 글자만 요소로 바꾸고 나머지는 적힌 그대로 둡니다.
// 글자는 텍스트로만 넣고, 링크와 그림은 만들지 않습니다.
function inline(el,text){
  for(const [index,part] of text.split(/(`[^`]+`|\*\*\S(?:.{0,300}?\S)??\*\*)/).entries()){
    if(index%2)el.append(part[0]==='`'?create('code',part.slice(1,-1)):inline(create('b'),part.slice(2,-2)));
    else if(part)el.append(part);
  }
  return el;
}
function prose(el,text){
  let fence='',box=null;
  const open=tag=>{
    if(box?.tagName!==tag.toUpperCase())el.append(box=create(tag));
    return box;
  };
  for(const line of text.split(/\r?\n/)){
    const [,ticks,title,number,item,cells]=/^\s*(?:(`{3,}|~{3,}).*|#{1,6}\s+(.*?\S)\s*#*\s*|(?:[-*+]|(\d{1,9})[.)])\s+(\S.*)|\|(.+)\|\s*)$/.exec(line)||[];
    if(fence){
      if(line.trim()===ticks&&ticks.startsWith(fence))fence=box=null;
      else box.append(line+'\n');
    }else if(ticks){fence=ticks;box=null;open('pre');}
    else if(title){box=null;inline(open('h2'),title);box=null;}
    else if(item){
      if(number&&box?.tagName!=='OL')open('ol').start=number;
      open(number?'ol':'ul').append(inline(create('li'),item));
    }else if(cells){
      const cell=box?.tagName==='TABLE'?'td':'th',row=create('tr');
      if(/^[\s:|-]+$/.test(cells))continue;
      for(const value of cells.split('|'))row.append(inline(create(cell),value.trim()));
      open('table').append(row);
    }else if(!line.trim())box=null;
    else if(/^[UO]L$/.test(box?.tagName)&&/^\s/.test(line))inline(box.lastElementChild,'\n'+line.trim());
    else inline(open('p'),(box.childNodes.length?'\n':'')+line);
  }
}
function clearMedia(){
  observer.disconnect();
  for(const url of urls)URL.revokeObjectURL(url);
  urls.clear();
}
function reset(reason){
  discovery++;
  epoch++;
  token='';
  sessions.value='';
  studio.hidden=studioStatus.hidden=$('add').hidden=true;
  studioStatus.textContent='';
  $('device-info').textContent='원격 접속';
  clearMedia();
  roomId=revision=signature=undefined;
  messages.replaceChildren();
  for(const id of ['name','access','progress','partial'])$(id).textContent='';
  $('session').hidden=$('logout').hidden=ask.hidden=true;
  pair.hidden=false;
  input.value='';
  warning.textContent=reason;
}
async function request(path,body){
  const key=token,session=epoch;
  const response=await api(path,{marker:key,body,revision});
  const result=await response.json();
  if(session!==epoch||key!==token)throw Error('연결이 변경됐습니다.');
  if(!response.ok){
    if(path==='studio/request')throw Error(result.error==='STUDIO_WAIT'
      ?'요청을 보낸 지 1분이 지나면 다시 시도하세요.'
      :'Mac에서 허용하지 않았거나 확인 시간이 지났습니다.');
    if(result.error==='REMOTE_LIMIT')throw Error('기기를 더 등록할 수 없습니다. Mac에서 사용하지 않는 기기의 연결을 해제하세요.');
    if(path==='pair')throw Error('기기 이름과 코드를 확인하세요. 만료된 코드는 Mac에서 다시 발급하세요.');
    if(result.error==='AUTH'||result.error==='ROOM_NOT_FOUND'){
      reset('이 세션의 연결이 만료되거나 해제됐습니다. 다시 연결하려면 Mac에서 새 코드를 발급하세요.');
      void discover();
      throw Error(warning.textContent);
    }
    if(result.error==='CLI_MISSING'){revision=undefined;throw Error('Mac에서 사용할 수 있는 에이전트를 선택하세요.');}
    throw Error(result.error==='BUSY'?'작업이 진행 중이거나 Mac에서 이어가기 확인이 필요합니다.':'요청을 처리할 수 없습니다.');
  }
  return result;
}
async function media(figure,file){
  try{
    const res=await api('media/'+encodeURIComponent(file.id),{marker:token});
    if(!res.ok)throw Error();
    const blob=await res.blob();
    if(!figure.isConnected)return;
    const url=URL.createObjectURL(blob);
    urls.add(url);
    const el=create(blob.type.startsWith('video/')?'video':'img');
    el.alt=file.name;
    el.controls=el.playsInline=true;
    el.src=url;
    const save=create('a',file.name+' ↓');
    save.href=url;
    save.download=file.name;
    figure.replaceChildren(el,save);
  }catch{figure.textContent='첨부 파일을 열지 못했습니다.';}
}
const files=new WeakMap();
const observer=new IntersectionObserver(entries=>{
  for(const {target,isIntersecting} of entries)if(isIntersecting){
    observer.unobserve(target);
    void media(target,files.get(target));
  }
},{rootMargin:'200px'});
function message(row){
  const item=create('article');
  if(row.author==='user')item.className='user';
  item.append(create('strong',row.deviceName?'원격 · '+row.deviceName:names[row.author]||row.author||'메시지'));
  if(row.author==='user')item.append(row.text||'');
  else prose(item,row.text||'');
  for(const file of row.attachments||[]){
    const figure=create('figure','첨부 파일 불러오는 중…');
    files.set(figure,file);
    item.append(figure);
    observer.observe(figure);
  }
  if(row.missing)item.append(create('p','첨부 파일이 누락됐습니다.'));
  return item;
}
function draw(data){
  if(!data.rooms)return;
  const room=data.rooms[0];
  const stick=roomId!==room.id || document.documentElement.scrollHeight-window.innerHeight-window.scrollY<100;
  roomId=room.id;
  if(data.device?.id)token='device.'+data.device.id;
  $('device-info').textContent=data.device?.name?'원격 접속 · '+data.device.name:'원격 접속';
  $('name').textContent=room.name;
  studio.hidden=!studioAvailable;
  const providers=data.providers||[];
  const canAsk=data.ask&&providers.length>0;
  const picker=ask.querySelector('select');
  for(const option of picker.options)option.disabled=!providers.includes(option.value);
  if(canAsk && !providers.includes(picker.value))picker.value=providers[0];
  $('access').textContent=canAsk?'질문 가능 · Mac 기본 계정 사용':data.ask?'Mac에 에이전트를 설치한 후 새로고침하세요.':'열람 전용';
  pair.hidden=true;
  $('session').hidden=$('logout').hidden=false;
  ask.hidden=!canAsk;
  running=room.run?.status==='running';
  ask.querySelector('button').disabled=running||submitting;
  const next=JSON.stringify([room.messages,room.tasks]);
  if(next!==signature){
    clearMedia();
    messages.replaceChildren();
    for(const task of room.tasks||[]){
      const details=create('details');
      details.append(create('summary',task.title||'작업'),...(task.messages||[]).map(message));
      messages.append(details);
    }
    messages.append(...room.messages.map(message));
    signature=next;
  }
  $('partial').hidden=!room.partial;
  $('partial').replaceChildren();
  prose($('partial'),room.partial||'');
  $('progress').textContent=phases[room.run?.status]||'';
  revision=data.revision;
  if(stick)window.scrollTo(0,document.documentElement.scrollHeight);
}
const offline='Mac에 연결하지 못했습니다. 네트워크와 Mac의 원격 접속 상태를 확인하세요.';
async function refresh(){
  if(loading===epoch||!token||document.hidden)return;
  const current=epoch;
  loading=current;
  try{
    draw(await request('state'));
    if(warning.textContent===offline)warning.textContent='';
  }catch{
    if(current===epoch){
      warning.textContent=offline;
      $('session').hidden=ask.hidden=true;
      $('logout').hidden=false;
      revision=undefined;
    }
  }finally{if(loading===current)loading=false;}
}
function showSession(id){
  reset('');
  token='device.'+id;
  sessions.value=id;
  pair.hidden=true;
  $('add').hidden=false;
  window.scrollTo(0,0);
  void refresh();
}
async function discover(initial=false){
  const run=++discovery;
  try{
    const response=await api('sessions',{marker:'device'});
    if(!response.ok&&response.status!==403)throw Error();
    const result=response.ok?await response.json():{sessions:[]};
    if(run!==discovery)return;
    const rows=result.sessions;
    studioAvailable=result.studioAvailable===true;
    studio.hidden=!studioAvailable||!roomId;
    const placeholder=create('option','연결한 세션 선택');
    placeholder.value='';
    placeholder.disabled=true;
    const options=rows.map((row,index)=>{
      const suffix=rows.some(other=>other.id!==row.id&&other.name===row.name)?' ('+(index+1)+')':'';
      const option=create('option',(row.name||'세션')+suffix+' · '+(row.ask?'질문 가능':'열람 전용'));
      option.value=row.id;
      return option;
    });
    sessions.replaceChildren(placeholder,...options);
    $('switcher').hidden=!rows.length;
    sessions.value=token.slice(7);
    if(initial&&!openingPair&&!invite&&rows.length===1){
      showSession(rows[0].id);
    }else if(!token){
      pair.hidden=Boolean(rows.length&&!openingPair&&!invite&&(initial||pair.hidden));
      $('add').hidden=!pair.hidden;
    }
  }catch{
    if(run===discovery&&!token){
      pair.hidden=false;
      warning.textContent=offline;
    }
  }
}
function lockPicker(){
  sessions.disabled=studio.disabled=$('add').disabled=$('logout').disabled=submitting||changing;
}
function discard(){
  return !input.value.trim()||confirm('작성 중인 질문을 지우고 다른 세션을 열까요?');
}
studio.onclick=async event=>{
  if(!event.isTrusted||!studioAvailable||studio.hidden||studio.disabled||!roomId)return;
  const prompt='이 기기에서 전체 앱을 열도록 Mac에 요청할까요?\n\n허용하면 30분 동안 현재 등록된 모든 프로젝트와 새로 추가하는 프로젝트의 대화, 첨부 파일, 파일 목록과 작업 내역을 볼 수 있습니다. 프로젝트 파일 내용 열람과 메시지 전송 등은 Mac에서 건별로 확인합니다.';
  if(!confirm(prompt+(input.value.trim()?'\n\n앱을 열면 작성 중인 질문은 지워집니다.':'')))return;
  const current=epoch;
  changing=true;
  lockPicker();
  studioStatus.hidden=false;
  studioStatus.textContent='40초 안에 Mac에 표시된 요청을 확인하세요.';
  try{
    const result=await request('studio/request',{confirmed:true});
    if(result.ok===true&&epoch===current)location.assign('/studio');
  }catch(err){
    if(current===epoch)studioStatus.textContent=err.name==='Error'?err.message:'Mac에 연결하지 못했습니다. 네트워크를 확인하세요.';
  }finally{
    changing=false;
    lockPicker();
  }
};
sessions.onchange=()=>{
  if(!sessions.value||!discard()){sessions.value=token.slice(7);return;}
  showSession(sessions.value);
};
$('add').onclick=()=>{
  if(!discard())return;
  reset('');
  $('code').value='';
  $('code').focus();
};
pair.onsubmit=async e=>{
  e.preventDefault();
  const button=pair.querySelector('button');
  if(button.disabled)return;
  changing=button.disabled=true;
  lockPicker();
  try{
    const data=await request('pair',{name:$('device').value.trim(),code:$('code').value.trim(),browser:true});
    $('code').value='';
    showSession(data.id);
    await discover();
  }catch(error){warning.textContent=error.message;}
  finally{changing=button.disabled=false;lockPicker();}
};
ask.onsubmit=async e=>{
  e.preventDefault();
  const text=input.value.trim();
  if(!text||running||submitting||changing||ask.hidden)return;
  submitting=true;
  lockPicker();
  ask.querySelector('button').disabled=true;
  try{
    await request('message',{roomId,text,agent:ask.querySelector('select').value});
    if(input.value.trim()===text)input.value='';
    warning.textContent='';
    await refresh();
  }catch(error){warning.textContent=error.message;}
  finally{submitting=false;lockPicker();ask.querySelector('button').disabled=running;}
};
$('logout').onclick=async()=>{
  if(!confirm('현재 세션의 연결을 해제할까요? 다시 연결하려면 새 코드가 필요합니다.'))return;
  changing=true;
  lockPicker();
  try{await request('logout',{});reset('현재 세션의 연결을 해제했습니다.');await discover();}
  catch{warning.textContent='연결 해제를 확인하지 못했습니다. 다시 시도하거나 Mac에서 이 기기를 해제하세요.';}
  finally{changing=false;lockPicker();}
};
document.addEventListener('visibilitychange',()=>{
  if(!document.hidden&&!changing){void discover();void refresh();}
});
setInterval(refresh,2000);
setInterval(()=>{if(token&&!document.hidden&&!changing)void discover();},30000);
await discover(true);
