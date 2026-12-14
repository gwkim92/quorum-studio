import {storageKey} from './projects.js';
// Selections belong to this browser tab. The host revalidates all IDs when
// creating a run and uses its own stored selection for retries.
export const profileLabels={
  PROFILE_NAME:'프로필 이름은 1~32자로 입력하세요. 기본은 예약된 이름입니다.',
  PROFILE_DUPLICATE:'이 에이전트에 같은 이름의 프로필이 있습니다.',
  PROFILE_STORE:'프로필 목록과 설정 폴더 권한을 확인하세요.',
  PROFILE_MISSING:'프로필을 찾을 수 없습니다. 계정 연결에서 선택을 확인하세요.',
  PROFILE_LIMIT:'에이전트별로 프로필을 최대 32개까지 추가할 수 있습니다.',
  PROFILE_UNSUPPORTED:'이 에이전트는 계정 프로필을 지원하지 않습니다.',
};
const supported=['codex','claude'];
const storeKey=storageKey('native-profiles');
const selected=new Map();
try {
  const stored=JSON.parse(sessionStorage.getItem(storeKey));
  for(const provider of supported){
    const p=stored?.[provider];
    if(typeof p?.id==='string' && typeof p.name==='string')selected.set(provider,p);
  }
}catch{}
export function profileSelection(){
  return Object.fromEntries([...selected].map(([provider,p])=>[provider,p.id]));
}

export function profileControls({node,label,api,notice,connect,composer,checks}){
  const rows=new Map();
  const badge=node('button','','native-profile-badge');
  badge.type='button';
  badge.onclick=()=>connect.click();
  composer.before(badge);
  let locked=false,changing=false;
  function update(){
    const summary=[...selected].map(([provider,p])=>label(provider)+' · '+p.name).join('   /   ');
    connect.title=summary||'계정 연결';
    connect.textContent=selected.size?'계정 연결 · '+selected.size:'계정 연결';
    badge.hidden=!summary;
    badge.textContent=summary;
    sessionStorage.setItem(storeKey,JSON.stringify(Object.fromEntries(selected)));
    for(const [provider,row] of rows){
      const p=selected.get(provider);
      row.select.replaceChildren(new Option('기본','default'));
      for(const item of row.items)row.select.add(new Option(item.name,item.id));
      const stale=p && !row.items.some(item=>item.id===p.id);
      if(stale)row.select.add(new Option('확인 필요 · '+p.name,p.id));
      row.select.value=p?.id||'default';
      row.rename.hidden=row.remove.hidden=!p || stale;
      row.controls.disabled=locked||changing;
    }
  }
  function attach(provider,row){
    if(!supported.includes(provider)){
      row.append(node('small','Antigravity는 기본 계정만 사용합니다.','native-profile-note'));
      return;
    }
    const controls=node('fieldset','','native-profiles');
    controls.setAttribute('aria-label',label(provider)+' 프로필 관리');
    const select=node('select');
    select.setAttribute('aria-label',label(provider)+' 프로필');
    const add=node('button','추가','secondary');
    const rename=node('button','이름 변경','secondary');
    const remove=node('button','목록에서 제거','secondary');
    controls.append(select,add,rename,remove);
    row.append(controls);
    const model={controls,select,rename,remove,items:[]};
    rows.set(provider,model);
    select.onchange=()=>{
      const chosen=model.items.find(p=>p.id===select.value);
      if(chosen)selected.set(provider,chosen);
      else if(select.value==='default')selected.delete(provider);
      update();
      notice.textContent=label(provider)+'의 새 요청에 '+(chosen?.name||'기본')+' 프로필을 사용합니다.';
      checks.get(provider)();
    };
    async function edit(action){
      if(locked||changing)return;
      const current=selected.get(provider);
      const request={action,provider};
      if(action!=='create')request.profile=current.id;
      if(action==='remove'){
        if(!confirm(current.name+' 프로필을 목록에서 제거하고 기본 계정으로 전환할까요?\nCLI 설정과 인증 파일은 보존됩니다. 이전 요청은 이 프로필로 이어갈 수 없습니다.'))return;
      }else{
        const question=action==='create'?'새 프로필 이름을 입력하세요. 이 프로필은 별도의 로그인이 필요합니다.':'프로필 이름을 변경하세요.';
        const name=prompt(question,action==='rename'?current.name:'');
        if(name===null)return;
        request.name=name;
      }
      changing=true;
      update();
      try{
        const result=await api(request);
        if(action==='remove'){
          selected.delete(provider);
          model.items=model.items.filter(p=>p.id!==current.id);
          notice.textContent='목록에서 제거했습니다. 새 요청은 기본 계정으로 진행합니다.';
        }else{
          selected.set(provider,result);
          if(action==='create')model.items.push(result);
          else model.items=model.items.map(p=>p.id===current.id?result:p);
          notice.textContent=action==='create'?'새 프로필을 선택했습니다. 로그인 후 사용하세요.':'프로필 이름을 변경했습니다.';
        }
        update();
        await checks.get(provider)();
      }catch(e){notice.textContent=e.message;}
      finally{changing=false;update();}
    }
    add.onclick=()=>edit('create');
    rename.onclick=()=>edit('rename');
    remove.onclick=()=>edit('remove');
    update();
  }
  async function load(){
    if(changing)return;
    changing=true;
    update();
    try{
      const list=await api({action:'list'});
      for(const [provider,row] of rows){
        row.items=list[provider];
        const p=selected.get(provider);
        if(!p)continue;
        const existing=row.items.find(item=>p.id===item.id);
        if(existing)selected.set(provider,existing);
        else notice.textContent=profileLabels.PROFILE_MISSING;
      }
    }catch(e){notice.textContent=e.message;}
    finally{changing=false;update();}
  }
  return {attach,load,lock(value){locked=value;update();}};
}
