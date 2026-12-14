// This origin only holds a session-scoped device grant. Never use the desktop token.
const $=id=>document.getElementById(id);
const pair=$('pair'),ask=$('ask'),warning=$('warning'),messages=$('messages');
const input=ask.querySelector('textarea');
const storage='quorum-device';
const invite=location.hash.slice(1);
history.replaceState(null,'','/');
$('code').value=/^[A-Fa-f0-9 -]{12,16}$/.test(invite)?invite:'';
$('device').value=/Mobile|Android/.test(navigator.userAgent)?'휴대폰':'브라우저';
let token=invite?'':sessionStorage.getItem(storage)||'';
let roomId,revision,signature,loading=false,running=false,submitting=false;
const urls=new Set();
const names={codex:'Codex',anti:'Antigravity',claude:'Claude',user:'나',mail:'세션 메시지'};
const phases={running:'응답 중…',done:'응답 완료',failed:'작업 실패 · Mac에서 확인하세요.',stopped:'작업 중단'};
const create=(tag,text='')=>{
  const el=document.createElement(tag);
  el.textContent=text;
  return el;
};
function clearMedia(){
  observer.disconnect();
  for(const url of urls)URL.revokeObjectURL(url);
  urls.clear();
}
function reset(reason){
  token='';
  sessionStorage.removeItem(storage);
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
  const key=token;
  const headers={'content-type':'application/json'};
  if(key)headers['x-quorum-auth']=key;
  if(path==='state'&&revision!=null)headers['x-quorum-revision']=String(revision);
  const response=await fetch('/api/'+path,{method:body?'POST':'GET',headers,credentials:'omit',redirect:'error',cache:'no-store',body:body?JSON.stringify(body):undefined,signal:AbortSignal.timeout(20000)});
  const result=await response.json();
  if(key!==token)throw Error('연결이 변경됐습니다.');
  if(!response.ok){
    if(path==='pair')throw Error('기기 이름과 코드를 확인하세요. 만료된 코드는 Mac에서 다시 발급하세요.');
    if(result.error==='AUTH'){
      reset('연결이 만료되거나 해제됐습니다.');
      throw Error(warning.textContent);
    }
    if(result.error==='CLI_MISSING'){revision=undefined;throw Error('Mac에서 사용할 수 있는 에이전트를 선택하세요.');}
    throw Error(result.error==='BUSY'?'작업이 진행 중이거나 Mac에서 이어가기 확인이 필요합니다.':'요청을 처리할 수 없습니다.');
  }
  return result;
}
async function media(figure,file){
  try{
    const res=await fetch('/api/media/'+encodeURIComponent(file.id),{headers:{'x-quorum-auth':token},credentials:'omit',redirect:'error'});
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
  item.append(create('strong',row.deviceName?'원격 · '+row.deviceName:names[row.author]||row.author||'메시지'),document.createTextNode(row.text||''));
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
  $('name').textContent=room.name;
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
  $('partial').textContent=room.partial||'';
  $('progress').textContent=phases[room.run?.status]||'';
  revision=data.revision;
  if(stick)window.scrollTo(0,document.documentElement.scrollHeight);
}
const offline='연결을 확인하고 있습니다. Mac과 Tailscale 상태를 확인하세요.';
async function refresh(){
  if(loading||!token||document.hidden)return;
  loading=true;
  const key=token;
  try{
    draw(await request('state'));
    if(warning.textContent===offline)warning.textContent='';
  }catch{
    if(key===token){
      warning.textContent=offline;
      $('session').hidden=ask.hidden=true;
      $('logout').hidden=false;
      revision=undefined;
    }
  }finally{loading=false;}
}
pair.onsubmit=async e=>{
  e.preventDefault();
  const button=pair.querySelector('button');
  if(button.disabled)return;
  button.disabled=true;
  try{
    const data=await request('pair',{name:$('device').value.trim(),code:$('code').value.trim()});
    token=data.token;
    sessionStorage.setItem(storage,token);
    $('code').value=warning.textContent='';
    pair.hidden=true;
    await refresh();
  }catch(error){warning.textContent=error.message;}
  finally{button.disabled=false;}
};
ask.onsubmit=async e=>{
  e.preventDefault();
  const text=input.value.trim();
  if(!text||running||submitting)return;
  submitting=true;
  ask.querySelector('button').disabled=true;
  try{
    await request('message',{roomId,text,agent:ask.querySelector('select').value});
    if(input.value.trim()===text)input.value='';
    warning.textContent='';
    await refresh();
  }catch(error){warning.textContent=error.message;}
  finally{submitting=false;ask.querySelector('button').disabled=running;}
};
$('logout').onclick=async()=>{
  try{await request('logout',{});reset('기기 연결을 해제했습니다.');}
  catch{reset('이 탭의 연결을 삭제했습니다. Mac에서도 기기 목록을 확인하세요.');}
};
document.addEventListener('visibilitychange',refresh);
setInterval(refresh,2000);
await refresh();
