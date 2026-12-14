import {projectIcons} from './sidebar-ui.js';
import {createStatusIcon} from './uistacks-ui.js';

// The scope is immutable for the life of the document. In-flight requests
// and lazy media loads always target the original project, even during reload.
const chosen='native-project';
if(location.hash && location.hash.slice(1)!==sessionStorage.getItem('native-key')){
  sessionStorage.removeItem(chosen);
  for(const key of Object.keys(sessionStorage))if(/^native-(room|login|profiles)(?:$|:)/u.test(key))sessionStorage.removeItem(key);
}
const scope=sessionStorage.getItem(chosen)||'';
export const scopeHeaders=scope?{'x-quorum-project':scope}:{};
export const storageKey=(name,id=scope)=>id?name+':'+id:name;

export function mountProjects({node,api,report,canSwitch}){
  const rooms=document.getElementById('rooms');
  const more=node('div','','native-other-projects');
  const add=node('button','＋ 열기');
  add.type='button';
  add.id='native-add-project';
  add.title='다른 프로젝트 열기';
  add.setAttribute('aria-label',add.title);
  add.hidden=true;
  document.getElementById('open-project-board').before(add);
  let rows=[],signature='',switching=false,pending;
  function visit(project,room){
    if(!project||project.active||switching||!canSwitch())return;
    switchTo(project,room);
  }
  function switchTo(project,room){
    switching=true;
    const id=rows[0].id===project.id?'':project.id;
    if(room)sessionStorage.setItem(storageKey('native-room',id),room.id);
    sessionStorage.setItem(chosen,id);
    location.reload();
  }
  function render(){
    if(rows.length<2)return;
    if(more.parentElement!==rooms)rooms.append(more);
    const others=rows.filter(p=>!p.active);
    const next=JSON.stringify(others);
    if(next===signature)return;
    signature=next;
    const collapsed=new Set([...more.querySelectorAll('.is-collapsed')].map(el=>el.dataset.id));
    more.replaceChildren();
    for(const project of others){
      const group=node('div','','project-group');
      const header=node('div','','project-header');
      const button=node('button','','project-toggle native-switch-project');
      button.type='button';
      button.title=project.project;
      group.dataset.id=project.id;
      const [chevron,folder]=projectIcons(true);
      button.append(folder,node('span',project.name,'project-name'));
      const live=[project.running&&project.running+'개 실행 중',project.terminalRunning&&'터미널 실행 중'].filter(Boolean);
      const info=live.join(' · ')||'세션 '+project.rooms.length+'개';
      button.append(node('span',info,'session-time'));
      button.classList.toggle('is-running',!!live.length);
      button.setAttribute('aria-label',project.project+' 열기 · '+info);
      button.onclick=()=>visit(project);
      header.append(button);
      group.append(header);
      if(project.rooms.length){
        const list=node('div','','project-sessions');
        const toggle=node('button','','project-action-btn native-fold-project');
        toggle.type='button';
        toggle.setAttribute('aria-label',project.name+' 세션 목록');
        toggle.append(chevron);
        function fold(hidden){
          list.hidden=hidden;
          group.classList.toggle('is-collapsed',hidden);
          toggle.setAttribute('aria-expanded',String(!hidden));
        }
        fold(collapsed.has(project.id));
        toggle.onclick=()=>fold(!list.hidden);
        header.prepend(toggle);
        for(const room of project.rooms){
          const row=node('button','','room-link native-switch-room');
          row.append(createStatusIcon(room.status||'queued',13),node('span',room.name,'room-name'));
          row.type='button';
          row.title=project.name+' · '+room.name;
          row.onclick=()=>visit(project,room);
          list.append(row);
        }
        group.append(list);
      }
      more.append(group);
    }
  }
  function refresh(){
    if(!pending)pending=api('projects').then(result=>{
      rows=result.projects;
      add.hidden=!result.canAdd;
      render();
    }).finally(()=>{pending=null;});
    return pending;
  }
  async function choose(){
    add.disabled=true;
    try{
      const {id}=await api('projects',{action:'choose'});
      await pending;
      await refresh();
      return rows.find(p=>p.id===id);
    }finally{add.disabled=false;}
  }
  add.onclick=async()=>{
    try{visit(await choose());}
    catch(e){if(e.message!=='CANCELLED')report(e);}
  };
  // The session form can create a room in another *already granted* root.
  // Only the host-issued ID is sent. The path is a read-only label.
  const picks=document.getElementById('create-project-picks');
  const field=document.getElementById('create-form').elements.namedItem('workspace');
  let target;
  function populate(selected=rows.find(p=>p.active)){
    target=selected;
    field.value=selected.project;
    picks.hidden=rows.length<2&&add.hidden;
    picks.replaceChildren(...rows.map(p=>{
      const chip=node('button',p.name,'project-pick-chip');
      chip.type='button';
      chip.title=p.project;
      chip.classList.toggle('is-active',p.id===selected.id);
      chip.setAttribute('aria-pressed',String(p.id===selected.id));
      chip.onclick=()=>populate(p);
      return chip;
    }));
    if(!add.hidden){
      const open=node('button','＋ 폴더 열기','project-pick-chip');
      open.type='button';
      open.onclick=async()=>{
        open.disabled=true;
        try{populate(await choose());}
        catch(e){if(e.message!=='CANCELLED')document.getElementById('create-error').textContent=e.message;}
        finally{open.disabled=false;}
      };
      picks.append(open);
    }
  }
  async function createRoom(name,coordinator,local){
    if(!target||target.active)return local(name,coordinator);
    if(!canSwitch())throw Error('현재 입력을 확인한 후 다시 시도하세요.');
    const project=target;
    const room=await api('rooms',{name,coordinator},project.id);
    switchTo(project,room);
  }
  return {render,refresh,rows:()=>rows,populate,createRoom};
}
