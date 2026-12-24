import { encodeQrMatrix } from './qr-svg.js';

export const sharingLabels={
  REMOTE_LIMIT:"연결 기기는 최대 50대입니다. 기존 기기의 연결을 해제하세요.",
  REMOTE_URL:'공유할 HTTPS 주소를 확인하세요. 주소에 경로나 쿼리를 넣을 수 없습니다.',
  REMOTE_TOKEN:'Cloudflare 고정 주소와 터널 토큰을 확인하세요.',
  REMOTE_CONFIG:'저장한 원격 접속 설정과 파일 권한을 확인하세요.',
  REMOTE_MISSING:'선택한 연결 프로그램을 설치한 다음 다시 확인하세요.',
  REMOTE_PUBLIC:'터널 시작을 확인하지 못했습니다. CLI 설치와 연결 상태를 확인하세요. ngrok은 로그인 설정이 필요합니다.',
  REMOTE_PUBLIC_CONFIRM:'인터넷 공개 범위를 확인한 뒤 연결하세요.',
  REMOTE_OFFLINE:'Tailscale이 연결되지 않았습니다. 로그인과 네트워크 상태를 확인하세요.',
  REMOTE_SERVE:'터널을 시작하지 못했습니다. Tailscale은 포트 443 또는 8444, 직접 프록시와 고정 Cloudflare는 포트 4388을 사용합니다.',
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
  provider.setAttribute('aria-label','원격 접속 방법');
  const choices={
    tailscale:['Tailscale · 비공개','https://tailscale.com/download'],
    cloudflared:['Cloudflare Tunnel · 인터넷 공개','https://developers.cloudflare.com/cloudflare-one/connections/connect-networks/downloads/'],
    ngrok:['ngrok · 인터넷 공개','https://ngrok.com/download'],
    custom:['직접 입력 · HTTPS 프록시',''],
  };
  for(const [key,[name]] of Object.entries(choices))provider.add(new Option(name,key));
  const explanation=node('p');
  const fixed=node('label','외부 HTTPS 주소');
  const fixedInput=node('input');
  fixedInput.type='url';
  fixedInput.placeholder='https://quorum.example.com';
  fixedInput.autocomplete='off';
  fixed.append(fixedInput);
  const secret=node('label','Cloudflare 터널 토큰');
  const token=node('input');
  token.type='password';
  token.autocomplete='off';
  token.placeholder='고정 주소를 사용할 때만 입력';
  secret.append(token);
  const clear=node('button','저장된 토큰 삭제','quiet-button');
  clear.onclick=()=>{
    if(!running&&confirm('이 프로젝트에 저장된 Cloudflare 터널 토큰을 삭제할까요?'))send('clearToken');
  };
  const targetHint=node('p','직접 프록시와 고정 Cloudflare는 http://127.0.0.1:4388에 연결하세요. 원래 Host와 X-Forwarded-Proto 헤더를 전달해야 합니다.');
  const tokenHint=node('p','고정 주소와 토큰은 이 Mac의 프로젝트 전용 설정 파일에 저장됩니다. 임시 주소를 사용하려면 두 항목을 비워 두세요.');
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
  const revoke=node('button','미사용 코드 모두 폐기','quiet-button');
  const ticket=node('section');
  const devices=node('section');
  details.append(select,grant,info,issue,revoke,ticket);
  const deviceSection=node('section');
  deviceSection.append(node('h3','등록된 기기'),node('p','기기 등록은 180일간 유지되며 접속 시 하루에 한 번 갱신됩니다. 같은 주소로 다시 공유하면 등록 기기도 접속할 수 있습니다.'),devices);
  const error=node('p','','share-error');
  error.setAttribute('role','alert');
  const close=node('button','닫기','secondary');
  panel.append(title,provider,explanation,fixed,secret,clear,tokenHint,targetHint,status,controls,scope,details,deviceSection,error,close);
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
    fixed.hidden=running||!isPublic;
    secret.hidden=tokenHint.hidden=running||key!=='cloudflared';
    targetHint.hidden=running||!['custom','cloudflared'].includes(key);
    clear.hidden=secret.hidden||!result.cloudflareHost;
    if(!secret.hidden&&result.cloudflareHost&&!fixedInput.value&&document.activeElement!==fixedInput){
      fixedInput.value='https://'+result.cloudflareHost;
      token.placeholder='저장된 토큰 사용 중';
    }
    explanation.textContent=isPublic
      ? '인터넷에 기기 연결 화면이 공개됩니다. 새 기기를 등록하려면 코드가 필요합니다. 터널 제공자가 연결 내용에 접근할 수 있습니다.'+(key==='ngrok'?' 기존 ngrok CLI 계정을 사용합니다.':'')
      : '이 Mac과 기기를 같은 Tailscale 네트워크에 연결하세요.';
    guide.href=choices[key][1];
    guide.hidden=installed;
    toggle.hidden=!installed || result.otherActive===true;
    toggle.textContent=running?'공유 종료':isPublic?'인터넷 공개 연결 시작':'비공개 연결 시작';
    status.textContent=result.otherActive?'다른 프로젝트에서 원격 접속을 사용 중입니다. 그 프로젝트에서 공유를 종료하세요.':
      running?result.url:installed?'연결 꺼짐':sharingLabels.REMOTE_MISSING;
  }
  provider.onchange=()=>{error.textContent=fixedInput.value=token.value='';showProvider(lastStatus);};
  function render(result){
    running=result.active;
    open.textContent=running?'원격 접속 중':result.otherActive?'다른 프로젝트 공유 중':'원격 접속';
    const {provider:method,installed,providers,url,otherActive}=result;
    lastStatus={provider:method,installed,providers,url,otherActive,cloudflareHost:result.cloudflareHost};
    showProvider(result);
    details.hidden=!running;
    if(result.link && panel.open) owned={...result,scope:select.selectedOptions[0].text+' · '+(ask.checked?'질문 가능':'열람 전용')};
    const currentInvite=result.pending?.find(p=>p.id===owned?.pairId);
    if(!currentInvite || !running)owned=null;
    issue.textContent=result.pairExpiresIn?'새 코드 만들기':'연결 코드 만들기';
    issue.disabled=!select.value;
    revoke.hidden=!result.pairExpiresIn;
    if(!owned){
      ticket.replaceChildren();
      if(running&&result.pairExpiresIn)ticket.append(node('p','미사용 코드 '+result.pending.length+'개 · 발급한 지 10분이 지나면 만료됩니다.'));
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
      ticket.querySelector('p').textContent='한 기기 전용 · '+currentInvite.expiresIn+'초 남음 · 미사용 코드 '+result.pending.length+'개';
    }
    const list=JSON.stringify(result.devices.map(d=>[d.id,d.name,d.roomId,d.ask,Math.ceil(d.expiresIn/60)]));
    if(list!==lastList){
      lastList=list;
      devices.replaceChildren();
      if(!result.devices.length)devices.append(node('p','연결된 기기가 없습니다.'));
      for(const device of result.devices){
        const row=node('div');
        const target=rooms().find(r=>r.id===device.roomId);
        const name=node('span',device.name+' · '+(target?.name||'세션')+' · '+(device.ask?'질문 가능':'열람')+' · '+device.host+' · '+new Date(Date.now()+device.expiresIn*1000).toLocaleDateString('ko-KR')+'까지');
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
      if(action==='start'||action==='clearToken')fixedInput.value=token.value='';
      if(action==='clearToken')token.placeholder='고정 주소를 사용할 때만 입력';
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
      const tunnelToken=provider.value==='cloudflared'?token.value.trim():'';
      send('start',{provider:provider.value,confirmed:true,publicConfirmed:true,
        customUrl:fixedInput.value.trim(),...(tunnelToken?{tunnelToken}:{})});
    }
  };
  refresh.onclick=()=>{error.textContent='';send('status');};
  issue.onclick=()=>{
    if(!select.value)return;
    const name=select.selectedOptions[0].text;
    if(!confirm('“'+name+'” 세션을 '+(ask.checked?'열람과 질문':'열람 전용')+'으로 공유할까요? 코드는 10분간 유효하며 최대 20개까지 유지됩니다.'))return;
    send('pair',{roomId:select.value,ask:ask.checked});
  };
  revoke.onclick=()=>{if(confirm('아직 사용하지 않은 모든 코드를 폐기할까요?'))send('unpair');};
  close.onclick=()=>panel.close();
  panel.onclose=()=>{
    clearInterval(timer);
    fixedInput.value=token.value='';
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
