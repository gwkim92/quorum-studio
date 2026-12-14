import {createStatusIcon, normalizeStatusKind} from './uistacks-ui.js';
import {renderDiff} from './diff.js';
import {people,displayText} from './conversation.js';
import {renderMarkdown} from './markdown.js';
import {previewAddress} from './terminal.js';

const $ = id => document.getElementById(id);
const agents = ['anti','claude','codex'];
const amount = value => value.toLocaleString('ko-KR');
const tabNames = ['tasks','history','code','preview','team'];
const filters = {all:'전체',active:'진행·확인',held:'보류',done:'완료'};
const states = {running:'진행 중', done:'완료', failed:'실패', stopped:'중단', review:'확인 필요', approval:'승인 대기', queued:'대기'};
const moment = new Intl.DateTimeFormat('ko-KR',{month:'numeric',day:'numeric',hour:'2-digit',minute:'2-digit'});
const time = at => Number.isFinite(Date.parse(at)) ? moment.format(new Date(at)) : '';
const join = (...items) => items.filter(Boolean).join(' · ');
const author = id => Object.hasOwn(people,id) ? people[id].name : (id || '담당자 미지정');
function contextText(stats) {
  if (!stats) return '';
  const used=Number.isFinite(stats.contextUsed), cap=Number.isFinite(stats.contextWindow);
  if (!used) return cap ? '컨텍스트 한도 ' + amount(stats.contextWindow) : '';
  return '컨텍스트 ' + amount(stats.contextUsed) + (cap?' / '+amount(stats.contextWindow):'');
}

// Step IDs are scoped to a single batch by the local projection. Never
// associate a response by title, text or agent, which can all repeat.
function taskRows(room,label) {
  const steps=room?.run?.steps || [];
  const messages=new Map();
  for (const m of room?.messages || []) {
    if (!m.stepId) continue;
    if (!messages.has(m.stepId)) messages.set(m.stepId,[]);
    messages.get(m.stepId).push(m);
  }
  const rows=steps.map((s,i)=>({
    ...s, title:s.title || label(s.role) || '작업',
    key:'run-'+(s.stepId||i), number:i+1,
    messages:messages.get(s.stepId)||[],
    waiting:s.status==='waiting' && s.dependsOn?.some(id=>steps.some(parent=>parent.stepId===id && parent.status!=='done')),
  }));
  for (const [i,t] of (room?.tasks||[]).entries()) {
    rows.push({...t,key:'archive-'+i,title:t.title||'이전 작업',messages:t.messages||[]});
  }
  for (const row of rows) {
    const kind=normalizeStatusKind(row.status);
    row.state=row.waiting?'선행 단계 대기':row.status==='blocked'?'보류':states[kind];
    row.group=kind==='done'?'done':['failed','stopped','review','approval'].includes(kind)?'held':'active';
    row.meta=join(author(row.agent),row.state);
  }
  return rows;
}

export function mountInspector({node,label,getState,current,savePreferences,api,report,connect,inspect,recover,getConnection=()=>'',getProjects=()=>[],renderMedia,clearPreview}) {
  const pane=$('inspector'), toggle=$('toggle-inspector'), scrim=$('close-panels');
  const mobile=matchMedia('(max-width:880px)');
  const classes=document.body.classList;
  const tabs=[...pane.querySelectorAll('[data-studio-tab]')].filter(btn=>{
    btn.hidden=!tabNames.includes(btn.dataset.studioTab);
    return !btn.hidden;
  });
  for (const id of ['inspector-resizer','split-task-form','split-task-popout','studio-room-meta']) $(id).hidden=true;
  function button(text,onclick,cls='quiet-button') {
    const btn=node('button',text,cls);
    btn.type='button';
    btn.onclick=onclick;
    return btn;
  }
  const close=button('닫기',()=>setOpen(false),'quiet-button native-inspector-close');
  pane.querySelector('.studio-tabs').after(close);
  let tab='tasks', filter='all', selected='', batch, roomId, signature, pending;
  const visible=()=>mobile.matches ? classes.contains('show-inspector') : !classes.contains('inspector-collapsed');
  function sync() {
    const show=visible();
    pane.inert=!show;
    toggle.setAttribute('aria-expanded',String(show));
    toggle.classList.toggle('is-active',show);
    toggle.title=show?'작업대 패널 닫기':'작업대 패널 열기';
    if (mobile.matches) {
      scrim.hidden=!show && !classes.contains('show-rooms');
      scrim.setAttribute('aria-label',show?'작업대 패널 닫기':'사이드바 닫기');
    }
  }
  function setOpen(show) {
    if (mobile.matches) {
      if (show && classes.contains('show-rooms')) scrim.click();
      classes.toggle('show-inspector',show);
    } else {
      if (show===visible()) return;
      pending=!show;
      classes.toggle('inspector-collapsed',pending);
      savePreferences({inspectorCollapsed:pending}).catch(report).finally(()=>{
        if (pending===!show) {pending=undefined;render();}
      });
    }
    sync();
    if (!show) {
      code.hide();
      preview.hide();
      classes.remove('inspector-preview-wide');
      if (tab==='history') clearHistory();
      toggle.focus();
    }
  }
  function open(next='tasks') {
    setOpen(true);
    tab=tabNames.includes(next)?next:'tasks';
    for(const btn of tabs) {
      const active=btn.dataset.studioTab===tab;
      btn.setAttribute('aria-selected',String(active));
      btn.classList.toggle('is-active',active);
      btn.tabIndex=active?0:-1;
      $(btn.getAttribute('aria-controls')).hidden=!active;
      if(active)btn.focus();
    }
    render();
    if (tab==='history') loadHistory();
    else clearHistory();
  }
  toggle.onclick=()=>visible()?setOpen(false):open(tab);
  scrim.addEventListener('click',()=>{if (mobile.matches && visible()) setOpen(false);});
  mobile.addEventListener('change',()=>{
    classes.remove('show-inspector');
    if(!classes.contains('show-rooms'))scrim.hidden=true;
    render();
  });
  document.addEventListener('keydown',e=>{
    if(e.key==='Escape' && mobile.matches && visible() && !document.querySelector('dialog[open],:popover-open'))setOpen(false);
  });
  for (const [i,btn] of tabs.entries()) {
    const name=btn.dataset.studioTab;
    const view=$('studio-pane-'+name);
    btn.id='native-tab-'+name;
    btn.setAttribute('aria-controls',view.id);
    btn.tabIndex=name===tab?0:-1;
    view.setAttribute('role','tabpanel');
    view.setAttribute('aria-labelledby',btn.id);
    btn.onclick=()=>open(name);
    btn.onkeydown=e=>{
      const next={ArrowLeft:i+tabs.length-1,ArrowRight:i+1,Home:0,End:tabs.length-1}[e.key];
      if(!Number.isInteger(next))return;
      e.preventDefault();
      open(tabs[next%tabs.length].dataset.studioTab);
    };
  }

  function detail(row,room) {
    $('tasks-list-view').hidden=!!row;
    $('split-task-view').hidden=!row;
    if(!row)return;
    $('split-task-title').textContent=row.title;
    $('split-task-meta').textContent=row.meta;
    const stats=row.usage;
    const model=join(stats?.model,Number.isFinite(stats?.total)&&amount(stats.total)+' 토큰');
    $('split-task-model').textContent=model;
    $('split-task-model').hidden=!model;
    $('split-task-context').textContent=contextText(stats);
    $('split-task-context').hidden=!contextText(stats);
    const list=$('split-task-messages');
    list.replaceChildren();
    if(row.instruction)list.append(node('p',row.instruction,'field-hint'));
    for(const msg of row.messages) {
      const card=node('article','','native-task-output');
      card.append(node('strong',join(author(msg.author),time(msg.at),msg.usage?.model),'field-hint'));
      const text=node('div','','message-body');
      if(msg.text?.length>180000)text.textContent=msg.text;
      else renderMarkdown(text,displayText(msg));
      card.append(text);
      list.append(card);
    }
    if(!row.messages.length)list.append(node('p',row.state,'task-empty'));
    if(row.number && row.group==='held' && room.run?.error)list.append(node('p',label(room.run.error),'form-error'));
  }

  const pills=[...$('task-filters').querySelectorAll('[data-task-filter]')];
  for (const pill of pills) pill.onclick=()=>{filter=pill.dataset.taskFilter;render();};
  $('split-task-back').onclick=()=>{
    const key=selected;
    selected='';
    render();
    [...$('tasks').querySelectorAll('button')].find(b=>b.dataset.taskId===key)?.focus();
  };
  function showTasks(room,rows) {
    const counts={all:rows.length,done:0,held:0,active:0};
    for(const row of rows)counts[row.group]++;
    if(filter==='held'&&!counts.held)filter='all';
    for(const pill of pills) {
      const key=pill.dataset.taskFilter;
      pill.hidden=key==='held'&&!counts.held;
      pill.classList.toggle('is-active',filter===key);
      pill.setAttribute('aria-pressed',String(filter===key));
      pill.replaceChildren(node('span',filters[key],'us-chip-label'),node('span',String(counts[key]),'us-chip-count'));
    }
    const steps=room?.run?.steps||[];
    $('execution-progress').hidden=!steps.length;
    if(steps.length) {
      const done=steps.filter(t=>t.status==='done').length;
      $('execution-stage').textContent=label(room.run.status==='running'?room.run.stage:room.run.status);
      $('execution-count').textContent=done+'/'+steps.length+'단계 완료';
      const bar=$('execution-bar');
      bar.hidden=false;
      bar.max=steps.length;
      bar.value=done;
    }
    const list=$('tasks');
    const active=list.contains(document.activeElement)&&document.activeElement.dataset.taskId;
    list.replaceChildren();
    for(const row of rows) {
      if(filter!=='all'&&row.group!==filter)continue;
      const li=node('li','','task-item');
      const card=button('',()=>{selected=row.key;render();$('split-task-back').focus();},'task-card');
      card.dataset.taskId=row.key;
      const mark=node('span','',row.group==='held'?'task-mark needs-review':'task-mark');
      mark.append(createStatusIcon(row.status));
      const info=node('span','','task-info');
      const title=node('span',row.title,'task-title');
      if(row.number)title.prepend(node('span',row.number+'. ','workflow-number'));
      const last=row.messages.at(-1);
      const meta=node('span','','task-meta');
      meta.append(node('span',join(row.meta,row.usage?.model),'task-meta-text'));
      if(time(last?.at))meta.append(node('span',time(last.at),'task-time'));
      info.append(title,meta);
      if(last?.text)info.append(node('span',displayText(last).slice(0,160).replace(/\s+/gu,' '),'task-preview'));
      card.append(mark,info);
      li.append(card);
      list.append(li);
      if(active===row.key)card.focus({preventScroll:true});
    }
    $('tasks-empty').hidden=!!list.childElementCount;
    $('tasks-empty').textContent=rows.length?'선택한 필터에 맞는 작업이 없습니다.':'작업을 시작하면 담당자와 진행 상태를 여기에 표시합니다.';
    detail(rows.find(row=>row.key===selected),room);
  }

  $('members-title').parentElement.append(button('계정 연결',connect));
  $('studio-workspace-summary').hidden=false;
  $('studio-summary-title').parentElement.append(button('도구 · Git',inspect));
  function showTeam(room,connections) {
    const roster=$('members');
    const opened=[...roster.querySelectorAll('details[open]')].map(d=>d.dataset.agent);
    roster.replaceChildren();
    for(const [i,id] of agents.entries()){
      const person=people[id];
      const currentSteps=room?.run?.steps?.filter(step=>step.agent===id)||[];
      const step=currentSteps.find(s=>s.status==='running')||currentSteps.find(s=>s.status!=='done')||currentSteps.at(-1);
      const stats=room?.messages.findLast(m=>m.author===id && m.usage)?.usage;
      const row=node('li','','member-card');
      const group=node('details','','member-more');
      group.open=opened.includes(id);
      group.dataset.agent=id;
      const summary=node('summary','','member');
      const info=node('span','','member-info');
      info.append(node('span',person.name,'member-name'),node('span',stats?.model||person.product,'member-model'));
      const status=node('span','','member-state');
      status.classList.toggle('active',step?.status==='running');
      const attention=['stopped','failed'].includes(step?.status)||(!step&&/없음|필요|초과|불가/u.test(connections[i]));
      status.classList.toggle('inactive',attention);
      status.classList.toggle('native-unassigned',!step&&!connections[i]);
      status.append(node('span','','state-dot'),step?states[normalizeStatusKind(step.status)]:connections[i]||'미배정');
      summary.append(node('span',person.mark,'avatar small '+id),info,status);
      group.append(summary,node('p',join(person.product,connections[i],stats?.model),'member-detail'));
      const extras=node('div','','member-extras');
      const fields=node('div','','member-context');
      fields.append(node('span',join(Number.isFinite(stats?.total)&&'최근 응답 '+amount(stats.total)+' 토큰',contextText(stats))||'사용량 미제공','member-context-text'));
      if(stats?.contextWindow&&Number.isFinite(stats.contextUsed)){
        const meter=node('meter','','context-meter');
        meter.max=stats.contextWindow;
        meter.value=stats.contextUsed;
        meter.setAttribute('aria-label',contextText(stats));
        fields.append(meter);
      }
      extras.append(fields);
      group.append(extras);
      row.append(group);
      roster.append(row);
    }
    const fields=$('studio-workspace-fields');
    fields.replaceChildren();
    for(const [key,value] of [['프로젝트',getState().project],['세션',room?.name],['기본 진행자',agents.includes(room?.coordinator)?author(room.coordinator):'자동 배정'],['편집',getState().edits?'요청마다 허용':'읽기 전용']]){
      if(!value)continue;
      const row=node('div');
      row.append(node('dt',key),node('dd',value));
      fields.append(row);
    }
  }

  // These endpoints inspect the shared project, never the draft worktree.
  // Read only on an explicit tab open or refresh. Drop stale async results.
  const history=$('history-section'), viewer=$('studio-diff-viewer');
  const reload=button('새로고침',()=>loadHistory());
  const restore=button('변경 복구',()=>recover(),'secondary');
  const paths=node('select'), status=node('pre','','native-git-status');
  const feedback=$('history-empty');
  const count=$('history-count');
  let request=0, patches=[];
  paths.setAttribute('aria-label','변경 파일 선택');
  paths.onchange=()=>showPatch(Number(paths.value));
  $('history-title').textContent='프로젝트 변경 사항';
  $('history-title').parentElement.append(reload);
  $('history').hidden=true;
  history.append(status,paths,viewer,restore);
  function clearHistory(){
    ++request;
    patches=[];
    paths.hidden=viewer.hidden=status.hidden=count.hidden=true;
    paths.replaceChildren();
    viewer.replaceChildren();
    status.textContent='';
    reload.disabled=false;
  }
  function showPatch(index){
    const content=patches[index];
    viewer.hidden=!content;
    if(!content)return;
    const path=paths.selectedOptions[0].text;
    if(content.split('\n',4001).length>4000 || !content.includes('\n@@ ')){
      viewer.replaceChildren(node('pre',content,'native-git-status'));
      return;
    }
    renderDiff(viewer,{kind:'diff',path,content});
  }
  async function loadHistory() {
    clearHistory();
    const key=request;
    reload.disabled=true;
    feedback.hidden=false;
    feedback.textContent='Git 상태를 확인하는 중…';
    try {
      const [summary,diff]=await Promise.allSettled([api('git/status'),api('git/diff')]);
      if(key!==request)return;
      if(summary.status==='rejected')throw summary.reason;
      const lines=summary.value.text.trimEnd().split('\n');
      const changed=lines.filter(line=>line&&!line.startsWith('## '));
      count.textContent=String(changed.length)+(summary.value.truncated?'+':'');
      count.hidden=!changed.length;
      status.hidden=false;
      status.textContent=summary.value.text.trimEnd();
      if(diff.status==='rejected')throw diff.reason;
      patches=diff.value.text.split(/(?=^diff --git )/mu).filter(Boolean);
      for(const [i,patch] of patches.entries()){
        const header=patch.split('\n@@ ',1)[0];
        const path=header.match(/^\+\+\+ b\/(.+)$/mu)?.[1]||header.match(/^--- a\/(.+)$/mu)?.[1]||header.split('\n',1)[0];
        paths.add(new Option(path,String(i)));
      }
      paths.hidden=patches.length<2;
      showPatch(0);
      feedback.textContent=join('원본 폴더 · HEAD 기준',!patches.length&&(changed.length?'표시할 텍스트 변경 없음':'변경 없음'),(summary.value.truncated||diff.value.truncated)&&'일부 내용만 표시됨');
    } catch(error) {
      if(key===request)feedback.textContent=error.message||'Git 상태를 읽지 못했습니다.';
    } finally {
      if(key===request)reload.disabled=false;
    }
  }

  const code=sourceBrowser({api,node,button});
  const preview=sessionGallery({node,button,renderMedia,clearPreview,getProjects});
  function render(){
    const room=current();
    const state=getState();
    const collapsed=pending??state.preferences?.inspectorCollapsed??true;
    classes.toggle('inspector-collapsed',collapsed);
    if(room?.id!==roomId||room?.run?.batch!==batch){
      roomId=room?.id;
      batch=room?.run?.batch;
      selected='';
      filter='all';
      signature=null;
    }
    sync();
    const show=visible();
    classes.toggle('inspector-preview-wide',show && tab==='preview');
    if(show && tab==='preview')preview.show(room);
    else preview.hide();
    if(show && tab==='code')code.show();
    else code.hide();
    if(!show)return;
    const steps=room?.run?.steps||[];
    $('task-count').textContent=String(steps.length+(room?.tasks?.length||0));
    restore.hidden=!room?.checkpoints?.length;
    restore.disabled=room?.run?.status==='running';
    const connections=tab==='team'?agents.map(id=>getConnection(id)):[];
    const next=JSON.stringify([tab,selected,filter,roomId,room?.name,room?.coordinator,room?.run?.status,room?.run?.stage,steps,room?.messages.length,connections]);
    if(signature===next)return;
    signature=next;
    if(tab==='tasks')showTasks(room,taskRows(room,label));
    if(tab==='team')showTeam(room,connections);
  }
  return {render,open};
}

// The server supplies the allowed tracked paths. A search changes only the
// displayed subset. The selected entry is always the original path string.
function sourceBrowser({api,node,button}) {
  const reload=$('code-diag-btn'), notice=$('code-diag-summary'), search=$('code-symbol-input');
  const crumbs=$('code-tree-nav'), tree=$('code-tree-list');
  const head=$('code-file-head'), viewer=$('code-file-viewer');
  let files=[], folder='', opened='', limit=100, active=false, generation=0;
  reload.textContent='새로고침';
  search.placeholder='파일 이름 또는 경로 검색';
  search.setAttribute('aria-label',search.placeholder);
  const fold=s=>s.normalize('NFC').toLowerCase();
  function resetFile(){
    ++generation;
    opened='';
    head.hidden=viewer.hidden=true;
    viewer.replaceChildren();
    head.replaceChildren();
  }
  function browse(path){
    resetFile();
    search.value='';
    folder=path;
    limit=100;
    renderTree();
    tree.scrollTop=0;
  }
  function renderTree(){
    const query=fold(search.value.trim());
    crumbs.replaceChildren();
    tree.replaceChildren();
    const entries=new Map();
    if(query){
      for(const path of files)if(fold(path).includes(query))entries.set(path,path);
      crumbs.append(node('span','검색 결과 '+entries.size+'개','field-hint'));
    }else{
      crumbs.append(button('프로젝트',()=>browse(''),'quiet-button code-crumb'));
      let prefix='';
      for(const name of folder.split('/').filter(Boolean)){
        prefix+=name+'/';
        const path=prefix;
        crumbs.append(node('span','/','code-crumb-sep'),button(name,()=>browse(path),'quiet-button code-crumb'));
      }
      for(const path of files){
        if(!path.startsWith(folder))continue;
        const rest=path.slice(folder.length);
        const slash=rest.indexOf('/');
        if(slash>=0)entries.set(folder+rest.slice(0,slash+1),rest.slice(0,slash));
        else entries.set(path,rest);
      }
    }
    const sorted=[...entries].sort(([a],[b])=>Number(b.endsWith('/'))-Number(a.endsWith('/'))||a.localeCompare(b,'ko'));
    for(const [path,name] of sorted.slice(0,limit)){
      const dir=path.endsWith('/');
      const row=node('li');
      const action=button('',()=>dir?browse(path):read(path,action),'code-entry');
      action.title=path;
      action.classList.toggle('is-active',opened===path);
      action.append(node('span',dir?'폴더':'파일','code-entry-badge'),node('span',name,'code-entry-name'));
      row.append(action);
      tree.append(row);
    }
    if(sorted.length>limit){
      const more=node('li');
      more.append(button('더 보기',()=>{limit+=100;renderTree();}));
      tree.append(more);
    }else if(!sorted.length)tree.append(node('li',query?'일치하는 파일이 없습니다.':'표시할 파일이 없습니다.','task-empty'));
  }
  async function read(path,action) {
    resetFile();
    const ticket=generation;
    opened=path;
    tree.querySelector('.is-active')?.classList.remove('is-active');
    action.classList.add('is-active');
    head.hidden=false;
    head.append(node('span',path,'code-file-path'));
    const summary=node('span','읽는 중…','field-hint');
    head.append(summary);
    try{
      const result=await api('git/file',{path});
      if(ticket!==generation)return;
      const lines=result.text.split(/\r?\n/u);
      if(lines.at(-1)==='')lines.pop();
      summary.textContent=lines.length?lines.length+'줄 · 읽기 전용':'빈 파일';
      if(!lines.length)return;
      const body=node('div','','code-lines');
      if(lines.length>4000)body.append(node('pre',result.text));
      else for(const [i,text] of lines.entries()){
        const line=node('div','','code-line');
        line.append(node('span',String(i+1),'code-line-num'),node('span',text,'code-line-text'));
        body.append(line);
      }
      viewer.replaceChildren(body);
      viewer.hidden=false;
      viewer.scrollTop=viewer.scrollLeft=0;
      head.scrollIntoView({block:'nearest'});
    }catch(error){
      if(ticket===generation)summary.textContent=error.message||'파일을 열 수 없습니다.';
    }
  }
  async function load(){
    resetFile();
    const ticket=generation;
    reload.disabled=search.disabled=true;
    notice.textContent='Git 파일 목록 확인 중…';
    files=[];
    tree.replaceChildren();
    crumbs.replaceChildren();
    try{
      const data=await api('git/files');
      if(ticket!==generation)return;
      files=data.paths;
      folder='';
      limit=100;
      notice.textContent='Git 추적 파일 '+files.length+'개'+(data.truncated?' · 일부만 표시':'');
      renderTree();
    }catch(error){
      if(ticket===generation)notice.textContent=error.message||'파일 목록을 읽을 수 없습니다.';
    }finally{
      if(ticket===generation)reload.disabled=search.disabled=false;
    }
  }
  search.oninput=()=>{resetFile();limit=100;renderTree();};
  reload.onclick=load;
  return {
    show(){if(!active){active=true;load();}},
    hide(){
      if(!active)return;
      active=false;
      resetFile();
      search.value='';
      files=[];
      tree.replaceChildren();
      crumbs.replaceChildren();
    },
  };
}

function sessionGallery({node,button,renderMedia,clearPreview,getProjects}){
  const pane=$('studio-pane-preview'), modes=$('preview-mode-group'), stage=$('preview-stage');
  const status=$('preview-status'), bar=pane.querySelector('.preview-mode-row');
  const view=$('preview-interactive-view'), form=$('preview-url-form'), input=$('preview-url-input');
  const error=$('preview-error'), reload=$('preview-reload-btn'), ports=$('preview-port-chips');
  const sizes=$('preview-viewport-group'), controls=sizes.closest('.preview-controls');
  const empty=$('preview-empty'), iframe=$('preview-iframe'), shell=iframe.parentElement;
  const gallery=node('div','','native-media-gallery');
  // Remove desktop affordances that would bypass the sandbox. A frame is
  // created only for a local address deliberately opened by the operator.
  $('preview-external-link').remove();
  iframe.remove();
  input.autocomplete='off';
  input.maxLength=1024;
  pane.replaceChildren(bar,view);
  bar.replaceChildren(modes);
  modes.replaceChildren();
  stage.replaceChildren(gallery,empty,shell);
  let selected='all', source, signature, address='';
  function unload(){
    shell.replaceChildren();
    shell.hidden=true;
    empty.hidden=false;
    error.textContent='';
    status.textContent='';
    reload.disabled=true;
    address='';
  }
  function open(raw){
    const url=previewAddress(raw,[location.port,...getProjects().map(p=>p.port)]);
    unload();
    if(!url){
      error.textContent='사용 가능한 로컬 포트나 localhost 주소를 입력하세요. 앱 포트와 쿼리, 해시가 있는 주소는 열 수 없습니다.';
      input.focus();
      return;
    }
    const frame=node('iframe','','preview-iframe');
    frame.id='preview-iframe';
    frame.title='로컬 개발 서버 라이브 프리뷰';
    frame.setAttribute('sandbox','allow-scripts');
    frame.setAttribute('credentialless','');
    frame.referrerPolicy='no-referrer';
    frame.src=url;
    address=input.value=url;
    reload.disabled=false;
    shell.hidden=false;
    empty.hidden=true;
    status.textContent='격리된 미리보기 · 로그인이나 저장소가 필요한 페이지는 제한됩니다.';
    shell.append(frame);
  }
  form.onsubmit=event=>{event.preventDefault();if(selected==='server')open(input.value);};
  reload.onclick=()=>{if(address)open(address);};
  for(const port of ['3000','5173','8080']){
    ports.append(button(port,()=>{input.value=port;input.focus();},'preview-port-chip'));
  }
  for(const btn of sizes.children){
    btn.onclick=()=>{
      stage.classList.toggle('is-mobile',btn.dataset.viewport==='mobile');
      for(const other of sizes.children){
        other.setAttribute('aria-pressed',String(btn===other));
        other.classList.toggle('is-active',btn===other);
      }
    };
  }
  for(const [type,name] of [['all','전체'],['image','이미지'],['video','영상'],['server','개발 서버']]){
    const choice=button(name,()=>{selected=type;show(source);},'preview-mode-btn');
    choice.dataset.mediaType=type;
    modes.append(choice);
  }
  function show(room){
    if(source?.id!==room?.id){
      selected='all';
      input.value='';
    }
    source=room;
    const entries=[];
    const server=selected==='server';
    if(!server)for(const group of [room,...(room?.tasks||[])]){
      for(const msg of group?.messages||[]){
        for(const file of msg.attachments||[]){
          if(!file?.id || typeof file.mime!=='string' || !/^(image|video)\//u.test(file.mime))continue;
          if(selected==='all'||file.mime.startsWith(selected+'/'))entries.push({file, by:join(author(msg.author),time(msg.at),group.title)});
        }
      }
    }
    const key=JSON.stringify([room?.id,selected,entries]);
    if(key===signature)return;
    signature=key;
    clearPreview(gallery);
    gallery.replaceChildren();
    unload();
    for(const btn of modes.children){
      const on=btn.dataset.mediaType===selected;
      btn.classList.toggle('is-active',on);
      btn.setAttribute('aria-pressed',String(on));
    }
    form.hidden=controls.hidden=error.hidden=empty.hidden=!server;
    gallery.hidden=server;
    stage.setAttribute('aria-label',server?'로컬 개발 서버':'세션 첨부 미디어');
    if(server){
      input.focus();
      return;
    }
    status.textContent=entries.length?'세션 첨부 '+entries.length+'개':'';
    if(!entries.length)gallery.append(node('p','표시할 첨부 파일이 없습니다.','task-empty'));
    for(const {file,by} of entries.reverse()){
      const article=node('article','','native-media-item');
      article.append(node('p',by,'field-hint'));
      gallery.append(article);
      renderMedia(article,file);
    }
  }
  return {show,hide(){
    if(!signature)return;
    unload();
    clearPreview(gallery);
    gallery.replaceChildren();
    selected='all';
    input.value='';
    signature=source=undefined;
  }};
}
