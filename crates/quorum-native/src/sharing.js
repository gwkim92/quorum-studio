import { encodeQrMatrix } from './qr-svg.js';

export const sharingLabels={
  REMOTE_LIMIT:"연결 기기는 최대 16대입니다. 기존 기기의 연결을 해제하세요.",
  REMOTE_MISSING:'선택한 연결 프로그램을 설치한 다음 다시 확인하세요.',
  REMOTE_PUBLIC:'터널 시작을 확인하지 못했습니다. CLI 설치와 연결 상태를 확인하세요. ngrok은 로그인 설정이 필요합니다.',
  REMOTE_PUBLIC_CONFIRM:'인터넷 공개 범위를 확인한 뒤 연결하세요.',
  REMOTE_OFFLINE:'Tailscale이 연결되지 않았습니다. 로그인과 네트워크 상태를 확인하세요.',
  REMOTE_SERVE:'비공개 연결을 시작하지 못했습니다. Tailscale Serve의 HTTPS 권한과 포트 8444 사용 여부를 확인하세요.',
  REMOTE_BUSY:'다른 연결 작업이 진행 중입니다. 다른 프로젝트에서 공유 중이라면 그 연결을 종료하세요.',
  REMOTE_INACTIVE:'공유가 종료됐습니다. 다시 시작하세요.',
};
function qr(link){
  const {size,modules}=encodeQrMatrix(link);
  const canvas=document.createElement('canvas');
  const scale=6;
  canvas.width=canvas.height=(size+8)*scale;
  canvas.setAttribute('aria-label','일회용 기기 연결 QR 코드');
  const ctx=canvas.getContext('2d');
  ctx.fillStyle='#fff';
  ctx.fillRect(0,0,canvas.width,canvas.height);
  ctx.fillStyle='#10131a';
  modules.forEach((row,y)=>row.forEach((bit,x)=>{
    if(bit)ctx.fillRect((x+4)*scale,(y+4)*scale,scale,scale);
  }));
  return canvas;
}

export function mountSharing({api,node,current,rooms}){
  const open=node('button','원격 접속','quiet-button');

  const panel=node('dialog','','native-tools native-share');
  const title=node('h2','원격 접속');
  const provider=node('select');
  provider.setAttribute('aria-label','원격 연결 방법');
  const choices={
    tailscale:['Tailscale · 비공개','https://tailscale.com/download'],
    cloudflared:['Cloudflare Quick Tunnel · 인터넷 공개','https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/downloads/'],
    ngrok:['ngrok · 인터넷 공개','https://ngrok.com/download'],
  };
  for(const [key,[name]] of Object.entries(choices))provider.add(new Option(name,key));
  const explanation=node('p');
  const scope=node('p','연결한 기기는 선택한 세션의 기존 대화와 새 메시지, 첨부 파일을 볼 수 있습니다. 연결 코드나 기기 권한이 유효한 동안 이 세션의 예약 실행이 대기합니다.');
  const status=node('p');
  status.setAttribute('role','status');
  const controls=node('section');
  const toggle=node('button','','secondary');
  const guide=node('a','설치 안내 ↗');
  guide.target='_blank';
  guide.rel='noopener noreferrer';
  const refresh=node('button','재확인','quiet-button');
  controls.append(toggle,guide,refresh);
  const details=node('section');
  const select=node('select');
  select.setAttribute('aria-label','공유할 세션');
  const ask=node('input');
  ask.type='checkbox';
  const grant=node('label');
  grant.append(ask,' 에이전트에게 질문 허용');
  const info=node('p','기본 권한은 열람입니다. 질문을 허용하면 기기에서 이 Mac의 기본 CLI 계정으로 프로젝트 내용을 조회하고 사용량을 소모할 수 있습니다.');
  const issue=node('button','연결 코드 만들기','secondary');
  const revoke=node('button','코드 폐기','quiet-button');
  const ticket=node('section');
  const devices=node('section');
  details.append(select,grant,info,issue,revoke,ticket,node('h3','연결된 기기'),devices);
  const error=node('p','','share-error');
  error.setAttribute('role','alert');
  const close=node('button','닫기','secondary');
  panel.append(title,provider,explanation,status,controls,scope,details,error,close);
  document.body.append(panel);
  let running=false, pending=false, owned, timer, lastList;
  const report=e=>{error.textContent=e.message;};
  let lastStatus;
  function showProvider(result){
    if(!result)return;
    provider.disabled=running || result.otherActive===true;
    if(running)provider.value=result.provider || 'tailscale';
    const key=provider.value;
    const installed=running || (result.providers?.[key] ?? (key==='tailscale' && result.installed));
    const isPublic=key!=='tailscale';
    explanation.textContent=isPublic
      ? '인터넷에 기기 연결 화면이 공개됩니다. 코드가 있어야 세션을 볼 수 있습니다. 터널 제공자가 연결 내용에 접근할 수 있습니다.'+(key==='ngrok'?' 기존 ngrok CLI 계정을 사용합니다.':'')
      : '이 Mac과 기기를 같은 Tailscale 네트워크에 연결하세요.';
    guide.href=choices[key][1];
    guide.hidden=installed;
    toggle.hidden=!installed || result.otherActive===true;
    toggle.textContent=running?'공유 종료':isPublic?'인터넷 공개 연결 시작':'비공개 연결 시작';
    status.textContent=result.otherActive?'다른 프로젝트에서 원격 연결을 사용 중입니다. 그 프로젝트에서 공유를 종료하세요.':
      running?result.url:installed?'연결 꺼짐':sharingLabels.REMOTE_MISSING;
  }
  provider.onchange=()=>{error.textContent='';showProvider(lastStatus);};
  function render(result){
    running=result.active;
    open.textContent=running?'원격 접속 중':result.otherActive?'다른 프로젝트 공유 중':'원격 접속';
    const {provider:method,installed,providers,url,otherActive}=result;
    lastStatus={provider:method,installed,providers,url,otherActive};
    showProvider(result);
    details.hidden=!running;
    if(result.link && panel.open) owned={...result,scope:select.selectedOptions[0].text+' · '+(ask.checked?'질문 가능':'열람 전용')};
    if(!result.pairExpiresIn || !running || result.pairId!==owned?.pairId)owned=null;
    issue.textContent=result.pairExpiresIn?'새 코드 만들기':'연결 코드 만들기';
    issue.disabled=!select.value;
    revoke.hidden=!result.pairExpiresIn;
    if(!owned){
      ticket.replaceChildren();
      if(running&&result.pairExpiresIn)ticket.append(node('p','사용하지 않은 코드가 있습니다. '+result.pairExpiresIn+'초 후 만료됩니다.'));
    }
    else {
      if(!ticket.childElementCount || result.link){
        const copy=node('button','연결 링크 복사','secondary');
        copy.onclick=async()=>{
          try{await navigator.clipboard.writeText(owned.link); copy.textContent='복사 완료';}
          catch{error.textContent='QR 코드를 스캔하거나 위 주소에서 코드를 입력하세요.';}
        };
        const detail=node('article');
        detail.append(node('small',owned.scope),node('strong',owned.code.match(/.{1,4}/g).join('-')),node('p'),copy);
        ticket.replaceChildren(detail);
        try{ticket.prepend(qr(owned.link));}catch{ /* Manual pairing is still available. */ }
        ticket.scrollIntoView({block:'nearest'});
      }
      ticket.querySelector('p').textContent='한 기기 전용 · '+result.pairExpiresIn+'초 남음';
    }
    const list=JSON.stringify(result.devices.map(d=>[d.id,d.name,d.roomId,d.ask,Math.ceil(d.expiresIn/60)]));
    if(list!==lastList){
      lastList=list;
      devices.replaceChildren();
      if(!result.devices.length)devices.append(node('p','연결된 기기가 없습니다.'));
      for(const device of result.devices){
        const row=node('div');
        const target=rooms().find(r=>r.id===device.roomId);
        const name=node('span',device.name+' · '+(target?.name||'세션')+' · '+(device.ask?'질문 가능':'열람')+' · '+Math.ceil(device.expiresIn/60)+'분 남음');
        const end=node('button','연결 해제','secondary');
        end.onclick=()=>send('revoke',{id:device.id});
        row.append(name,end);
        devices.append(row);
      }
    }
  }
  async function send(action,extra={}){
    if(pending)return;
    pending=true;
    if(action!=='status')error.textContent='';
    const busy=action!=='status';
    if(busy){
      provider.inert=controls.inert=details.inert=true;
      status.textContent='처리 중…';
    }
    try{
      const result=await api('remote',{action,...extra});
      render(result);
    }catch(e){
      owned=null;
      ticket.replaceChildren();
      if(busy)status.textContent='상태를 다시 확인하세요.';
      report(e);
    }finally{
      pending=false;
      provider.inert=controls.inert=details.inert=false;
    }
  }
  toggle.onclick=()=>{
    if(running)send('stop');
    else if(provider.value==='tailscale'){
      if(confirm('이 Mac의 Tailscale에서 비공개 HTTPS 연결을 시작할까요? 기기는 별도의 연결 코드가 필요합니다.'))send('start',{confirmed:true});
    }else if(confirm(choices[provider.value][0]+'\n기기 연결 화면을 인터넷에 공개할까요? 터널 제공자가 연결 코드와 세션 내용을 볼 수 있습니다. 공유가 끝나면 연결을 종료하세요.')){
      send('start',{provider:provider.value,confirmed:true,publicConfirmed:true});
    }
  };
  refresh.onclick=()=>{error.textContent='';send('status');};
  issue.onclick=()=>{
    if(!select.value)return;
    const name=select.selectedOptions[0].text;
    if(!confirm('“'+name+'” 세션을 '+(ask.checked?'열람과 질문':'열람 전용')+'으로 공유할까요? 기존 미사용 코드는 폐기됩니다.'))return;
    send('pair',{roomId:select.value,ask:ask.checked});
  };
  revoke.onclick=()=>send('unpair');
  close.onclick=()=>panel.close();
  panel.onclose=()=>{
    clearInterval(timer);
    owned=null;
    ticket.replaceChildren();
  };
  open.onclick=()=>{
    select.replaceChildren(...rooms().map(r=>new Option(r.name,r.id)));
    if(current())select.value=current().id;
    ask.checked=false;
    error.textContent='';
    details.hidden=true;
    controls.inert=true;
    status.textContent='연결 확인 중…';
    panel.showModal();
    send('status');
    timer=setInterval(()=>{if(!document.hidden)send('status');},2500);
  };
  details.hidden=true;
  void send('status');
  return open;
}
