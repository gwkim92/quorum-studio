import installedHost from './host-mode.js';
import {connectBrowser} from './browser-link.js';
import {mountProjects,scopeHeaders,storageKey} from './projects.js';
import {mountTerminal} from './terminal.js';
import { mountNavigation } from './navigation.js';
import { mountWorkspace } from './workspace.js';
import { mountInspector } from './inspector.js';
import { mountComposer } from './composer.js';
import { conversation } from './conversation.js';
import { profileSelection, profileControls, profileLabels } from './profiles.js';
import { mountCustom } from './custom.js';
import { mountSharing, sharingLabels } from './sharing.js';

// Keep the standard Quorum shell, brand, navigation, draft and send controls.
// Only mount controls backed by the native host.
const $ = id => document.getElementById(id);
const one = selector => document.querySelector(selector);
const node = (tag, text = '', cls = '') => {
  const el = document.createElement(tag);
  el.textContent = text;
  el.className = cls;
  return el;
};
let key = installedHost ? null : location.hash.slice(1) || sessionStorage.getItem('native-key');
history.replaceState(null, '', '/');
const labels = new Map(Object.entries({
  ...profileLabels, ...sharingLabels,
  PROJECT_MISSING:'이 프로젝트가 닫혔습니다. 앱에서 다시 열어 주세요.',
  PROJECT_OVERLAP:'열려 있는 프로젝트나 데이터 폴더와 겹치지 않는 폴더를 선택하세요.',
  DIALOG:'폴더 선택 창을 열지 못했습니다.',
  DATA_DIR:'프로젝트 기록을 저장할 폴더의 권한을 확인하세요.',
  TERMINAL_BLOCKED:'위험하거나 민감한 정보에 접근하는 명령은 실행할 수 없습니다.',
  CONFIRM_REQUIRED:'실행하기 전에 확인이 필요합니다.',
  LOGIN_REQUIRED:'로그인한 에이전트가 없거나 로그인이 만료됐습니다. 계정을 연결하고 이어가세요.',
  OVERLOADED:'제공사 서버가 혼잡해 응답을 받지 못했습니다. 잠시 뒤 이어가세요.',
  OFFLINE:'제공사 서버에 연결하지 못했습니다. 인터넷 연결을 확인하고 이어가세요.',
  CONTEXT_FULL:'대화가 너무 길어 이어갈 수 없습니다. 새 대화에서 요청하세요.',
  MODEL_UNAVAILABLE:'선택한 모델을 쓸 수 없습니다. 다른 모델을 고르세요.',
  WORKTREE_GRANT:'원래 요청과 같은 Git 사본 설정으로 이어가세요.',
  WORKTREE_PENDING:'보존 중인 사본이 있습니다. 이어가거나 사본을 따로 보관한 뒤 새 요청을 보내세요.',
  WORKTREE_UNAVAILABLE:'커밋이 있는 Git 저장소의 최상위 폴더에서 브랜치를 선택하세요.',
  WORKTREE_DIRTY:'원본에 수정 중인 파일이나 Git 작업이 있습니다. 정리 후 이어가세요.',
  WORKTREE_UNSAFE:'보호된 파일, 링크, 용량 제한 또는 지원하지 않는 Git 설정을 확인하세요.',
  WORKTREE_APPROVED_CHANGED:'검토한 신규 파일의 상태가 달라졌습니다. 원본과 사본을 비교해 주세요.',
  WORKTREE_CHANGED:'원본 브랜치나 사본의 기준 커밋이 변경됐습니다. 경로와 Git 상태를 확인하세요.',
  WORKTREE_CONFLICT:'원본과 충돌해 병합을 멈췄습니다. 사본에서 충돌을 해결한 뒤 이어가세요.',
  WORKTREE_MISSING:'Git 작업 사본을 찾을 수 없습니다.',
  WORKTREE_FAILED:'사본 준비 또는 병합에 실패했습니다. Git 버전과 저장소를 확인하세요.',
  WORKTREE_REVIEW_CHANGED:'검토 후 파일이 변경됐습니다. 이어가면 검토부터 다시 실행합니다.',
  INVALID_PLAN:'작업 계획을 확인할 수 없습니다.', INVALID_RESPONSE:'응답 내용을 확인할 수 없습니다.',
  queued:'시작 대기', connecting:'계정 확인 중', preparing:'Git 사본 준비 중', mergeWait:'병합 대기', merging:'병합 중', cleanup:'사본 정리 중',
  CUSTOM_URL:'인증 정보와 쿼리가 없는 HTTPS 주소나 로컬 HTTP 주소를 확인하세요.',
  CUSTOM_HTTP:'MCP 서버에 연결할 수 없습니다. 주소와 서버 실행 상태를 확인하세요.',
  CUSTOM_HTTP_AUTH:'서버에서 인증을 요구합니다. 인증 정보가 필요한 HTTP 서버는 지원하지 않습니다.',
  CUSTOM_CHANGED:'MCP 설정이나 실행 파일이 변경됐습니다. 도구 · Git에서 확인한 뒤 새 요청으로 진행하세요.',
  CUSTOM_DISABLED:'사용 중지된 MCP입니다.', CUSTOM_CONFIG:'사용자 MCP 설정 파일을 확인하세요.',
  CUSTOM_INPUT:'MCP 이름과 절대 실행 경로, 인수를 확인하세요. 인증 정보는 입력하지 마세요.',
  CUSTOM_NAME:'MCP 이름은 영문자로 시작하고 영문자, 숫자, -, _만 쓸 수 있습니다.',
  CUSTOM_PROGRAM:'실행 파일의 절대 경로를 입력하세요. 셸이나 sudo는 쓸 수 없습니다.',
  CUSTOM_ARGUMENTS:'인수에 암호나 토큰을 넣을 수 없습니다.', CUSTOM_PAIRS:'쓸 수 없는 환경변수나 헤더가 있습니다.',
  CUSTOM_BUSY:'다른 창에서 MCP 설정을 사용 중입니다.', CUSTOM_EXISTS:'이미 사용 중인 MCP 이름입니다.',
  CUSTOM_LIMIT:'사용자 MCP는 최대 32개입니다.', CUSTOM_CONFIRM:'서버 주소나 실행 파일과 인수를 먼저 확인하세요.',
  codex: 'Codex', claude: 'Claude', anti: 'Antigravity', user: '나',
  running: '응답 중', done: '응답 완료', waiting: '대기', failed: '실패', stopped: '중단',
  RESTORED:'파일을 복구했습니다. 이어하기는 해당 단계부터 다시 실행합니다.',
  UNDO_CONFLICT:'기록 이후 파일이 변경됐습니다. 현재 내용을 보존했습니다.',
  UNDO_GIT_CHANGED:'브랜치, 커밋 또는 스테이징이 변경돼 복구를 중단했습니다.',
  UNDO_IO:'복구 기록과 파일 권한을 확인해 주세요.',
  UNDO_RACE:'다른 프로그램이 동시에 파일을 변경했습니다. 같은 폴더의 .quorum-old- 파일을 확인하세요.',
  MISSING_MEDIA:'누락된 파일이 있어 전체 백업을 만들지 못했습니다.', COPY_FAILED:'백업 복사에 실패했습니다.',
  INVALID_EXE:'mcp-for-blender 실행 파일을 선택하세요.', CANCELLED:'선택을 취소했습니다.',
  SOURCE_UNAVAILABLE:'Git에서 추적하는 512 KiB 이하 일반 텍스트 파일만 열 수 있습니다.',
  GIT:'저장소나 커밋을 찾을 수 없습니다.', EDIT_DISABLED:'편집을 허용한 작업에서만 MCP 연결을 선택할 수 있습니다.',
  protocol:'MCP 응답을 확인할 수 없습니다.', empty:'사용 가능한 도구가 없습니다.', outdated:'Blender 애드온을 업데이트하세요.',
  process:'MCP 서버를 실행하지 못했습니다.', MEDIA_SIZE:'이미지당 6MB, 전체 64MB까지 첨부할 수 있습니다.', MEDIA_FORMAT:'지원하지 않는 이미지 또는 영상입니다.',
  MEDIA_ID:'첨부 파일을 다시 선택해 주세요.', MEDIA_COUNT:'첨부는 최대 4개입니다.',
  plan: '계획', work: '실행', review: '검토',
  RETRY_GRANT: '원래 요청과 같은 편집 권한으로 다시 시도하세요.',
  REVIEW_BLOCKED: '검증이 끝나지 않았습니다. 검토 결과를 확인하세요.',
  LOGIN_EXPIRED:'로그인 요청이 만료됐습니다.', LOGIN_CODE:'인증 페이지의 코드를 확인해 주세요.',
  LOGIN_BUSY:'설치나 로그인이 진행 중입니다. 완료하거나 취소한 뒤 다시 시도하세요.',
  INSTALL_EXISTS:'기존 실행 파일이나 링크가 있습니다. 덮어쓰지 않았습니다. 경로를 확인하고 재확인하세요.',
  INSTALL_DIR:'설치용 폴더를 만들 수 없습니다. 홈 폴더 권한과 저장 공간을 확인하세요.',
  INSTALL_UNSUPPORTED:'이 환경에서는 설치 안내를 따라 직접 설치하세요.',
  INSTALL_DOWNLOAD:'설치 파일을 받지 못했습니다. 네트워크와 공식 설치 안내를 확인하세요.',
  INSTALL_FAILED:'설치 프로그램이 실패했습니다. 설치 안내를 확인하고 재확인하세요.',
  INSTALL_VERIFY:'버전을 확인할 수 없습니다. 설치 파일을 확인하고 재확인하세요.',
  INSTALL_TIMEOUT:'3분이 지나 설치를 중단했습니다. 일부 파일이 남아 있을 수 있습니다.',
  CLI_MISSING: 'CLI가 없습니다. 설치 후 실행 경로를 확인해 주세요.',
  CLI_START: 'CLI 실행 권한을 확인해 주세요.', PERMISSION_REQUIRED: '추가 권한 요청을 거절했습니다.',
  PROVIDER_ERROR: '에이전트가 요청을 거절했습니다. 로그인과 사용량을 확인해 주세요.',
  DISCONNECTED: 'CLI 연결이 끊겼습니다. 설치와 로그인을 확인해 주세요.',
  TIMEOUT: '응답 시간이 15분을 넘었습니다.', STOPPED: '작업을 중단했습니다.',
  INTERRUPTED: '이전 실행이 중단됐습니다.', BUSY: '다른 작업이 진행 중입니다. 동시 편집에는 Git 사본을 사용하세요.',
  AUTH: installedHost?'브라우저 연결이 해제됐습니다. 새로고침한 뒤 다시 연결하세요.':'터미널의 주소로 다시 연결해 주세요.', STALE_RUN: '실행 상태가 변경됐습니다.',
  INVALID_INPUT: '입력 내용을 확인해 주세요.', SAVE_FAILED: '저장할 수 없어 중단했습니다. 저장 공간과 권한을 확인해 주세요.',
}));
const label = key => labels.get(key) || key;
async function api(path, data, target, credential = key) {
  const projectHeaders=target?{'x-quorum-project':target}:scopeHeaders;
  const response = await fetch(new URL('/api/' + path, location.origin), {
    method: data ? 'POST' : 'GET', redirect: 'error', credentials: 'omit',
    headers: { ...projectHeaders,'x-quorum-auth': credential || '', 'content-type': 'application/json' },
    body: data ? JSON.stringify(data) : undefined,
  });
  const result = await response.json();
  if (!response.ok) throw Error(label(result.error));
  return result;
}
const workspace=one('.workspace');
const messages=$('messages');
const composer=$('composer');
const draft=$('draft');
const status=$('compose-status');
const hint=$('composer-hint');
const picker = node('select');
picker.setAttribute('aria-label', '에이전트');
const edit = node('input');
edit.type = 'checkbox';
const permission = node('label');
permission.append(edit, ' 이번 요청 편집 허용');
const isolated=node('input');
isolated.type='checkbox';
const mergePermission=node('label');
mergePermission.append(isolated,'Git 사본에서 작업하고 검토 통과 시 로컬 커밋·병합');
mergePermission.hidden=true;
const retry = node('button', '이어하기', 'secondary');
retry.type = 'button';
document.body.classList.add('inspector-collapsed');
const agents = ['codex','claude','anti'];
picker.add(new Option('자동 배정','auto'));
picker.title='자동 배정은 연결된 에이전트를 선택해 요청과 첨부 자료를 전달합니다.';
for (const a of [...agents, 'team']) picker.add(new Option(a === 'team' ? '세 명 순차 실행' : label(a), a));
let state = { rooms: [] }, selected = '', busy = false, previous = '', polling = false;
const drafts = new Map();
let snapshot, partial;
const selectedAgents=new Map();
const current = () => state.rooms.find(r => r.id === selected);
const route = (id, action) => 'rooms/' + encodeURIComponent(id) + '/' + action;
const report = error => { status.textContent = error.message || '연결을 확인하세요.'; };
function choose(id) {
  if (selected !== id) {
    if (selected) {
      drafts.set(selected,draft.value);
      selectedAgents.set(selected,picker.value);
    }
    picker.value=selectedAgents.get(id)||'auto';
    selected = id;
    draft.value = drafts.get(id) || '';
    edit.checked = isolated.checked = false;
    mcpPicker.value = "";
    sessionStorage.setItem(storageKey('native-room'), id);
  }
  document.body.classList.remove('show-rooms');
  render();
}
const chat=conversation({node,draft,report});
function render() {
  navigation.render();
  terminal.render();
  controls.render();
  inspector.render();
  const r = current();
  const running = r?.run?.status === 'running';
  const scroll = $('scroll');
  const stick = previous !== selected || scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 72;
  previous = selected;
  updateRecovery(r);
  // Preserve playing media, text selections and expanded cards on updates.
  // Rebuild the archived task foldouts only when those records actually change.
  partial?.remove();
  const signature=JSON.stringify([selected,r?.tasks,state.rooms.length>1]);
  if(signature!==snapshot){
    clearMedia();
    snapshot=signature;
    messages.replaceChildren();
    for (const task of r?.tasks || []) {
      const detail=node('details');
      detail.append(node('summary',[task.title,label(task.agent),label(task.status)].filter(Boolean).join(' · ')));
      for (const m of task.messages) detail.append(renderContent(m));
      messages.append(detail);
    }
  }
  $('empty-state').hidden=!!(r?.messages.length||r?.tasks.length);
  const previousRows=messages.querySelectorAll(':scope > article[data-message-index]');
  const rows=r?.messages || [];
  const peers=new Map(state.rooms.map(room=>[room.id,room]));
  for(const [index,m] of rows.entries()){
    const old=previousRows[index];
    const peer=m.mail && peers.get(m.mail.from===selected?m.mail.to:m.mail.from);
    const fingerprint=JSON.stringify([m,peer?.name,m.mail?r.name:null]);
    if(old?.fingerprint===fingerprint)continue;
    const article=renderContent(m);
    article.dataset.messageIndex=String(index);
    article.fingerprint=fingerprint;
    if(old){clearMedia(old);old.replaceWith(article);}
    else messages.append(article);
  }
  for(let i=rows.length;i<previousRows.length;i++){
    clearMedia(previousRows[i]);
    previousRows[i].remove();
  }
  if (r?.partial) {
    const active=r.run.steps.filter(s=>s.status==='running').map(s=>s.agent);
    partial=chat.bubble(active.length===1?active[0]:active.map(label).join(' · '),r.partial,{pending:true});
    messages.append(partial);
  }
  showPlan(r);
  hint.textContent = '@로 참여자 지정 · /로 명령 검색';
  status.textContent = state.fault ? label('SAVE_FAILED') : label(r?.run?.error) || '';
  $('stop').hidden = !running || ['merging','cleanup'].includes(r.run.stage);
  retry.textContent=r?.run?.isolated && r.run.steps.every(s=>s.status==='done')?'병합 재시도':'이어하기';
  $('send').hidden = running;
  $('send').disabled = busy;
  if(!state.fault && ['CLI_MISSING','CLI_START','DISCONNECTED','PROVIDER_ERROR','PROFILE_MISSING','LOGIN_REQUIRED'].includes(r?.run?.error)){
    const fix=node('button','계정 연결','quiet-button');
    fix.type='button';
    fix.onclick=()=>connect.click();
    status.append(' ',fix);
  }
  retry.hidden = !['failed','stopped'].includes(r?.run?.status);
  retry.disabled = busy;
  permission.hidden = !state.edits;
  edit.disabled = !!running;
  if (!edit.checked) mcpPicker.hidden=true;
  picker.disabled = !!running;
  renderDelivery();
  if (stick) scroll.scrollTop = scroll.scrollHeight;
}
async function refresh(force = false) {
  if (!force && (await api('revision')).revision === state.revision) return;
  const incoming = await api('state');
  if (incoming.revision < state.revision) return;
  state = incoming;
  if (!current()) choose(state.rooms.find(r => r.id === sessionStorage.getItem(storageKey('native-room')))?.id || state.rooms[0]?.id || '');
  else render();
}
async function act(fn) {
  if (busy) return;
  busy = true;
  try { await fn(); await refresh(true); }
  catch (error) { report(error); }
  finally {
    busy=false;
    $('send').disabled=retry.disabled=false;
    renderDelivery();
  }
}
async function create(name,coordinator=controls.defaultHost()) {
  const {id} = await api('rooms', {name,coordinator});
  await refresh(true);
  choose(id);
  draft.focus();
  return id;
}
function grant() {
  const write = !!state.edits && edit.checked;
  edit.checked = false;
  return write;
}
composer.onsubmit = event => {
  event.preventDefault();
  const b = bundle();
  const content = draft.value.trim();
  const text = content || (b.files.length ? '첨부 자료를 확인해 주세요.' : '');
  if (busy || !text || (!b.to && current()?.run?.status === 'running')) return;
  const outgoing = {...b,files:[...b.files]};
  const source = selected;
  const aliases={코덱:'codex',코덱스:'codex',클로:'claude',클로드:'claude',안티:'anti',antigravity:'anti'};
  const mentions=Array.from(text.matchAll(/(?:^|\s)@(codex|claude|anti(?:gravity)?|코덱스?|클로드?|안티)(?=\s|$|[.,!?])/gi),
    m=>aliases[m[1].toLowerCase()]||m[1].toLowerCase());
  const plan = mentions.length ? mentions : picker.value === 'team' ? agents : picker.value==='auto'?undefined:[picker.value];
  const auto=!plan || plan.length===1;
  const isolate=!!state.edits && edit.checked && isolated.checked;
  isolated.checked=false;
  const write = grant();
  const mcp = selectedTool(write);
  act(async () => {
    const profiles=outgoing.to?{}:Object.fromEntries(Object.entries(profileSelection()).filter(([agent])=>!plan||plan.includes(agent)));
    const attachments=await upload(outgoing.files);
    const id=source || await create(Array.from(text).slice(0,32).join(''));
    if (!source) {
      bundles.set(id,b);bundles.delete('');
      if (selected===id) {draft.value=content;renderDelivery();}
    }
    if (outgoing.to) await api(route(id,'mail'),{text,attachments,to:outgoing.to,kind:outgoing.kind,replyTo:outgoing.replyTo});
    else await api(route(id,'message'),{text,agents:plan,auto,isolate,write,attachments,mcp,profiles});
    if (selected===id && draft.value.trim()===content) draft.value='';
    bundles.delete(id);
    drafts.delete(id);
    if(selected===id)renderDelivery();
  });
};
retry.onclick = () => act(() => {
  const write = grant();
  const isolate=write && isolated.checked;
  isolated.checked=false;
  return api(route(selected,'retry'),{runId:current().run.id,write,isolate,mcp:selectedTool(write)});
});
$('stop').onclick = () => act(() => api(route(selected,'stop'),{runId:current().run.id}));
// Per-session drafts never span different recipients. Blob URLs are scoped to
// the mounted conversation and revoked when switching rooms.
const bundles = new Map();
const recipients = node('select');
recipients.setAttribute('aria-label', '전송 대상');
const kind = node('select');
kind.setAttribute('aria-label', '전달 유형');
for (const [id, text] of [['message','메시지'], ['request','작업 요청'], ['result','결과 전달']])
  kind.add(new Option(text, id));
const input=$('attach-file-input');
input.accept='image/png,image/jpeg,image/webp,image/gif,video/mp4,video/webm,video/quicktime';
const strip=$('composer-attachments');
const bundle = () => {
  if (!bundles.has(selected)) bundles.set(selected,{ files:[], to:'', kind:'message' });
  return bundles.get(selected);
};
function renderDelivery() {
  const b = bundle();
  recipients.replaceChildren(new Option('에이전트에게',''));
  for (const r of state.rooms) if (r.id !== selected)
    recipients.add(new Option('→ ' + r.name + ' · ' + r.id.slice(0,5), r.id));
  recipients.value = b.to;
  kind.value = b.kind;
  recipients.hidden = !selected || recipients.length === 1;
  kind.hidden = !b.to;
  picker.hidden = !!b.to;
  permission.hidden = !state.edits || !!b.to;
  mergePermission.hidden=mcpPicker.hidden = permission.hidden || !edit.checked;
  if(mergePermission.hidden)isolated.checked=false;
  $('send').hidden = !b.to && current()?.run?.status === 'running';
  $('send').setAttribute('aria-label', b.to ? '다른 세션에 보내기' : '에이전트에게 보내기');
  chat.renderFiles(strip,b.files,file=>{
    const index=b.files.indexOf(file);
    if(index>=0)b.files.splice(index,1);
    renderDelivery();
  });
  editor.render({room:current(),state,to:b.to,files:b.files});
  draft.required = !b.files.length;
}
recipients.onchange = () => {
  bundle().to = recipients.value;
  delete bundle().replyTo;
  edit.checked = false;
  renderDelivery();
};
kind.onchange = () => { bundle().kind = kind.value; };
function addFiles(files) {
  const b = bundle();
  if (b.files.length + files.length > 4) return report(Error('첨부는 최대 4개입니다.'));
  if ([...files].some(f=>f.size > (f.type.startsWith('image/') ? 6 : 64)*1024*1024) ||
      [...files,...b.files].reduce((n,f)=>n+(f.size || f.bytes || 0),0) > 64*1024*1024)
    return report(Error('이미지당 6MB, 전체 64MB까지 첨부할 수 있습니다.'));
  b.files.push(...files);
  renderDelivery();
}
input.onchange = () => { addFiles(input.files); input.value=''; };
draft.onpaste = event => {
  if (event.clipboardData.files.length) {event.preventDefault();addFiles(event.clipboardData.files);}
};
workspace.ondragover = e => e.preventDefault();
workspace.ondrop = e => {e.preventDefault();addFiles(e.dataTransfer.files);};
async function upload(files) {
  const results = [];
  for (const file of files) {
    if (!(file instanceof File)) {results.push(file); continue;}
    const res = await fetch(new URL('/api/uploads',location.origin),{
      method:'POST',body:file,headers:{...scopeHeaders,'x-quorum-auth':key},redirect:'error',credentials:'omit'
    });
    const info = await res.json();
    if (!res.ok) throw Error(label(info.error));
    results.push({...info,name:file.name});
  }
  return results;
}
const urls = new WeakMap();
const loadMedia = new IntersectionObserver(entries => {
  for (const entry of entries) if (entry.isIntersecting) {
    loadMedia.unobserve(entry.target);
    void displayFile(entry.target);
  }
},{rootMargin:'200px'});
async function displayFile(figure) {
  try {
    const res = await fetch(new URL('/api/media/'+encodeURIComponent(figure.dataset.id),location.origin),
      {headers:{...scopeHeaders,'x-quorum-auth':key},redirect:'error',credentials:'omit'});
    if (!res.ok) throw Error();
    const blob = await res.blob();
    if (!figure.isConnected) return;
    const url=URL.createObjectURL(blob);
    urls.set(figure,url);
    const player=node(blob.type.startsWith('video/')?'video':'img');
    player.controls=true;
    player.playsInline=true;
    player.alt=figure.dataset.name;
    player.onerror=()=>player.replaceWith(node('p','미리보기를 지원하지 않습니다. 원본을 내려받아 주세요.'));
    if(!player.matches('video')){
      const expand=()=>chat.showMedia(url,false,figure.dataset.name);
      player.tabIndex=0;
      player.setAttribute('role','button');
      player.onclick=expand;
      player.onkeydown=e=>{if(e.key==='Enter'||e.key===' '){e.preventDefault();expand();}};
    }
    player.src=url;
    const link=node('a',figure.dataset.name + ' ↓');
    link.href=url;
    link.download=figure.dataset.name;
    figure.replaceChildren(player,link);
  } catch { figure.textContent='첨부 파일을 열지 못했습니다.'; }
}
function clearMedia(container=messages) {
  for(const figure of container.querySelectorAll('figure[data-id]')){
    loadMedia.unobserve(figure);
    const url=urls.get(figure);
    if(url)URL.revokeObjectURL(url);
    urls.delete(figure);
    figure.remove();
  }
}
function renderMedia(container,file) {
  const figure=node('figure','첨부 파일 불러오는 중…');
  figure.dataset.id=file.id;
  figure.dataset.name=file.name;
  container.append(figure);
  loadMedia.observe(figure);
}
function renderContent(m) {
  const mail=m.mail;
  const item=chat.bubble(m.author,m.text,m);
  const content=item.querySelector('.message-content');
  if (m.missing) content.append(node('p','결과 파일을 읽지 못했습니다. 경로와 형식을 확인해 주세요.'));
  for(const file of m.attachments||[])renderMedia(content,file);
  const action=(text,click)=>chat.action(item,text,click);
  function prepare(to, type, text, files, replyTo) {
    if ((draft.value.trim() || bundle().files.length) && !confirm('현재 입력 중인 내용을 바꿀까요?')) return;
    bundles.set(selected,{to,kind:type,files:[...(files||[])],replyTo});
    draft.value=text;
    edit.checked=false;
    renderDelivery();draft.focus();
  }
  if(mail) {
    const incoming=selected===mail.to;
    const other=incoming?mail.from:mail.to;
    const type={request:'작업 요청',message:'메시지',result:'결과 전달'}[mail.kind]||'전달';
    const from=(state.rooms.find(r=>r.id===mail.from)?.name||mail.sender)+' ('+String(mail.from).slice(0,5)+')';
    const to=(state.rooms.find(r=>r.id===mail.to)?.name||mail.recipient)+' ('+String(mail.to).slice(0,5)+')';
    item.querySelector('.message-author').textContent=from+' → '+to+' · '+type+(mail.replyTo?' · 답장':'');
    if (state.rooms.some(r=>r.id===other)) action('세션 열기',()=>choose(other));
    if (incoming) {
      if (mail.unread) action('읽음',()=>act(()=>api(route(selected,'read'),{mailId:mail.id})));
      action('답장',()=>prepare(other,mail.kind==='request'?'result':'message','',[],mail.id));
      action('요청 검토',()=>prepare('','message',m.text,m.attachments));
    }
  } else if (state.rooms.length>1) {
    action('다른 세션에 전달',()=>prepare(state.rooms.find(r=>r.id!==selected).id,'result',m.text,m.attachments));
  }
  return item;
}

const mcpPicker=node('select');
mcpPicker.setAttribute('aria-label','이번 작업에 연결할 MCP');
mcpPicker.add(new Option('MCP 사용 안 함',''));
mcpPicker.add(new Option('Blender MCP','blender'));
mcpPicker.add(new Option('Unity MCP','unity'));
mcpPicker.hidden=true;
edit.onchange=()=>{
  mcpPicker.value='';
  isolated.checked=false;
};
function selectedTool(write) {
  const tool=write?mcpPicker.value:'';
  mcpPicker.value='';
  mergePermission.hidden=mcpPicker.hidden=true;
  return tool;
}
// Keep rollback out of the message stream. Only a deliberate confirmation
// of one preview can change one file, and the server rechecks its identity.
// The same conversation shows both automatic and explicit assignments.
// Preserve the user's expanded/collapsed choice across streaming updates.
const progress=$('room-brief');
const progressSummary=$('room-brief-goal');
const progressBody=$('room-brief-body');
const progressToggle=$('room-brief-toggle');
function expandProgress(open){
  progressBody.hidden=!open;
  progress.classList.toggle('is-open',open);
  progressToggle.setAttribute('aria-expanded',String(open));
}
progressToggle.onclick=()=>expandProgress(progressBody.hidden);
document.addEventListener('keydown',event=>{
  if(event.key==='Escape'&&!progressBody.hidden)expandProgress(false);
});
document.addEventListener('click',event=>{
  if(!progressBody.hidden&&!progress.contains(event.target))expandProgress(false);
});
progressBody.classList.add('native-progress');
let progressKey,progressRun,progressState;
function showPlan(room){
  const run=room?.run;
  const saved=room?.savedTrees||[];
  const steps=run?.steps||[];
  const count=steps.filter(step=>step.status==='done').length;
  const running=run?.status==='running';
  const key=JSON.stringify([selected,run?.id,steps,run?.stage,run?.error,run?.status,run?.merge,saved]);
  if(progressKey===key)return;
  progressKey=key;
  progress.hidden=steps.length<2 && !run?.isolated && !saved.length;
  if(progress.hidden)return;
  if(progressRun!==run?.id || progressState!==run?.status){
    expandProgress(false);
    progressRun=run?.id;
    progressState=run?.status;
  }
  const focus=steps.filter(s=>s.status==='running').map(s=>s.title||label(s.role));
  const phase=running?(focus.join(' · ')||label(run.stage)):label(run?.status);
  const merged=run?.merge?.head?.slice(0,8);
  const result=merged?(run.merge.changed?'로컬 병합 완료 · '+merged:'변경 없음'):'';
  progressSummary.textContent=run?'진행 '+count+'/'+steps.length+'   '+(result||phase):'보관한 Git 사본';
  progressBody.replaceChildren();
  const list=node('ol');
  for(const step of steps){
    const row=node('li');
    row.dataset.state=step.status;
    const name=node('span',step.title||label(step.role));
    if(step.instruction)name.title=step.instruction;
    const pending=step.status==='waiting' && step.dependsOn?.some(dep=>!steps.some(s=>s.stepId===dep && s.status==='done'));
    row.append(name,node('small',label(step.agent)+' · '+(pending?'선행 작업 대기':label(step.status))));
    list.append(row);
  }
  progressBody.append(list);
  const tasks=node('button','작업대에서 보기','quiet-button');
  tasks.onclick=()=>{expandProgress(false);inspector.open('tasks');};
  progressBody.append(tasks);
  if(run?.repairCount>1)progressBody.append(node('p',`검토에서 확인된 문제를 수정하고 다시 검토합니다 (${run.repairCount}차).`));
  else if(run?.repaired)progressBody.append(node('p','검토에서 확인된 문제를 한 차례 수정하고 다시 검토합니다.'));
  if(run?.worktree){
    const tree=run.worktree;
    const retained=!run.merge||run.merge.retained;
    const base=tree.branch+' · '+tree.base.slice(0,8);
    if(retained){
      const path=node('details');
      path.open=!running || (progress.dataset.tree===tree.id && progress.dataset.expanded==='true');
      path.ontoggle=()=>{
        if(!path.isConnected)return;
        progress.dataset.tree=tree.id;
        progress.dataset.expanded=String(path.open);
      };
      path.append(node('summary',base+' · 사본 경로'),node('code',tree.path));
      progressBody.append(path);
    }else progressBody.append(node('p',base));
    if(!running&&!run.merge && state.edits){
      const keep=node('button','사본 보관 후 새 요청 허용','secondary');
      keep.type='button';
      keep.onclick=()=>{
        if(confirm('사본은 표시한 경로에 그대로 둡니다. 이 요청은 이후 자동으로 이어가거나 병합할 수 없습니다. 보관할까요?')){
          act(()=>api(route(room.id,'keep'),{runId:run.id,confirmed:true}));
        }
      };
      progressBody.append(keep);
    }
  }
  for(const tree of saved)progressBody.append(node('p','보관한 사본 · '+new Date(tree.at).toLocaleString('ko-KR')),node('code',tree.path));
}

const restoreButton=node('button','변경 복구','quiet-button');
restoreButton.type='button';

const recovery=node('dialog','','native-tools native-recovery');
const recoveryTitle=node('h2','변경 복구');
const recoveryNote=node('p');
recoveryNote.setAttribute('role','status');
const historyList=node('section');
const closeRecovery=node('button','닫기','secondary');
closeRecovery.onclick=()=>recovery.close();
recovery.append(recoveryTitle,recoveryNote,historyList,closeRecovery);
document.body.append(recovery);
function historyNotice(room) {
  const issues=room?.run?.steps?.map(step=>step.undo).filter(s=>s && s!=='ready')||[];
  if (issues.some(reason=>reason!=='partial')) return '일부 단계에 복구 기록이 없습니다. Git 상태와 저장 공간을 확인해 주세요.';
  return issues.length?'숨김 파일, 링크 또는 용량 제한을 넘긴 파일이 제외됐습니다.':'';
}
function updateRecovery(room) {
  const count=room?.checkpoints?.length || 0;
  restoreButton.hidden=!count && !historyNotice(room);
  restoreButton.textContent=count?'변경 복구 · '+count:'복구 기록 없음';
}
function fileView(title, image) {
  const pane=node('section');
  pane.append(node('h3',title));
  if (!image) pane.append(node('p','파일 없음'));
  else {
    pane.append(node('small',image.bytes.toLocaleString()+' 바이트 · 권한 '+image.mode));
    pane.append(node('pre',image.text===null?'바이너리 파일':image.text+(image.truncated?'\n… 일부만 표시됨':'')));
  }
  return pane;
}
function showHistory() {
  const room=current();
  const revision=state.revision;
  const canChange=state.edits && !state.fault && !state.rooms.some(item=>item.run?.status==='running');
  recoveryTitle.textContent=(room?.name||'')+' · 변경 복구';
  recoveryNote.textContent=[historyNotice(room),!state.edits?'복구하려면 편집을 허용해 앱을 여세요.':
    !canChange?'모든 작업이 끝나면 복구할 수 있습니다.':'편집 중 바뀐 파일입니다. 다른 프로그램에서 바꾼 내용도 포함될 수 있습니다.'].filter(Boolean).join(' ');
  historyList.replaceChildren();
  for (const record of room?.checkpoints||[]) {
    const group=node('details');
    group.open=!historyList.childElementCount;
    const when=new Date(record.at).toLocaleString('ko-KR');
    group.append(node('summary',when+' · '+label(record.agent)+' · '+record.changes.length+'개'));
    for (const [index,file] of record.changes.entries()) {
      const entry=node('article');
      const description=({modify:'수정',add:'추가',delete:'삭제'})[file.kind];
      const toggle=node('button',(file.undone?'복구됨':description)+'   '+file.path,'quiet-button');
      const details=node('section');
      details.hidden=true;
      toggle.onclick=async()=>{
        if (!details.hidden) {details.hidden=true;return;}
        const request={room:room.id,checkpoint:record.id,index,redo:file.undone,revision};
        details.hidden=false;
        details.textContent='기록 읽는 중…';
        try {
          const image=await api('git/preview',request);
          const panes=node('div');
          panes.append(fileView('편집 전',image.before),fileView('편집 후',image.after));
          const target=file.undone?image.after:image.before;
          const verb=!target?'파일 삭제':file.undone?'편집 후로 되돌리기':'편집 전으로 복구';
          const apply=node('button',verb,'secondary');
          apply.disabled=!canChange;
          apply.onclick=async()=>{
            if (!confirm(file.path+'\n'+verb+' 작업을 진행할까요? Git 스테이징은 유지됩니다.')) return;
            apply.disabled=true;
            try {
              await api('git/restore',{...request,confirm:true});
              await refresh(true);
              showHistory();
              recoveryNote.textContent=file.path+' · '+verb+' 완료';
            } catch(e) {
              details.append(node('p',e.message));
            }
          };
          details.replaceChildren(panes,apply);
        } catch(e) {details.textContent=e.message;}
      };
      entry.append(toggle,details);
      group.append(entry);
    }
    historyList.append(group);
  }
}
restoreButton.onclick=()=>{showHistory();recovery.showModal();};

const connect=node('button','계정 연결','quiet-button');
const connections=new Map();
const accounts=node('dialog','','native-tools native-accounts');
const accountRows=node('section');
const accountForm=node('section');
const notice=node('p');
notice.setAttribute('role','status');
const dismiss=node('button','닫기','secondary');
dismiss.onclick=()=>accounts.close();
accounts.append(node('h2','에이전트 연결'),node('p','프로필 선택은 이 탭의 새 요청에 적용됩니다. 이어하기는 원래 프로필을 유지합니다. 기본 계정 로그인은 같은 CLI를 쓰는 앱에도 반영됩니다.'),accountRows,accountForm,notice,dismiss);
document.body.append(accounts);
const accountLabels={
  missing:'CLI 없음',connected:'로그인 확인',models:'모델 조회 성공',signedOut:'로그인 필요',
  unknown:'상태 확인 불가',timeout:'확인 시간 초과',cancelled:'로그인을 취소했습니다.',
  finished:'로그인 명령 종료 · 연결 상태를 다시 확인합니다.',failed:'로그인에 실패했습니다. 다시 시도하세요.',
  expired:'3분이 지나 로그인이 만료됐습니다.',
  downloading:'공식 설치 파일을 받는 중…',installing:'CLI를 설치하는 중…',verifying:'설치된 CLI 버전 확인 중…',
  installed:'설치와 버전 확인을 마쳤습니다. 로그인 상태를 확인하세요.',
  installCancelled:'설치를 취소했습니다. 일부 파일이 남아 있을 수 있습니다. 재확인으로 상태를 확인하세요.',
};
const installPages={codex:'https://chatgpt.com/codex',claude:'https://code.claude.com/docs/en/setup',anti:'https://antigravity.google/cli'};
const accountButtons=[];
const checks=new Map();
const accountApi=data=>api('accounts',data);
let login=null;
let checkingLogin=false;
const profiles=profileControls({node,label,api:accountApi,notice,connect,composer,checks});
function accountLink(text,url) {
  const a=node('a',text);
  a.href=url;
  a.target='_blank';
  a.rel='noopener noreferrer';
  return a;
}
function lockLogin(value) {
  for(const b of accountButtons) b.disabled=value;
  profiles.lock(value);
}
for(const provider of ['codex','claude','anti']){
  const row=node('div');
  const info=node('span');
  const refreshAccount=node('button','재확인','secondary');
  const signIn=node('button','로그인','secondary');
  const install=accountLink('설치 안내',installPages[provider]);
  accountButtons.push(signIn);
  row.append(node('strong',label(provider)),info,install,refreshAccount,signIn);
  accountRows.append(row);
  let queued=false;
  let missing=false;
  signIn.hidden=true;
  const check=async()=>{
    if(login?.install && login.provider===provider)return;
    if(refreshAccount.disabled){queued=true;return;}
    refreshAccount.disabled=true;
    const profile=profileSelection()[provider];
    signIn.hidden=true;
    install.hidden=true;
    info.textContent='확인 중…';
    try{
      const {state}=await accountApi({action:'check',provider,profile});
      if(profileSelection()[provider]!==profile)return;
      info.textContent=accountLabels[state];
      connections.set(provider,info.textContent);
      inspector.render();
      const pill=one('[data-engine="'+provider+'"]');
      pill.title=info.textContent;
      pill.classList.toggle('is-ok',['connected','models'].includes(state));
      pill.classList.toggle('is-warn',['missing','signedOut'].includes(state));
      missing=state==='missing';
      install.hidden=!missing;
      signIn.hidden=false;
      signIn.textContent=missing?'설치':state==='connected'||state==='models'?'다시 로그인':'로그인';
    }catch(e){info.textContent=e.message;}
    finally{refreshAccount.disabled=false;if(queued){queued=false;check();}}
  };
  checks.set(provider,check);
  profiles.attach(provider,row);
  refreshAccount.onclick=check;
  install.hidden=true;
  signIn.onclick=async()=>{
    const installing=missing;
    if(installing && !confirm(label(provider)+' CLI를 설치할까요?\n공급자의 공식 설치 스크립트를 내려받아 현재 사용자 권한으로 실행합니다. 홈 폴더와 셸 설정이 변경될 수 있습니다.'))return;
    lockLogin(true);
    notice.textContent=installing?'설치 준비 중…':'로그인 시작 중…';
    try{
      const profile=profileSelection()[provider];
      const {id}=await accountApi(installing?{action:'install',provider,confirmed:true}:{action:'start',provider,profile});
      login={provider,id,install:installing,profile:installing?undefined:profile};
      sessionStorage.setItem('native-login',JSON.stringify(login));
      showLogin();
      await pollLogin();
    }catch(e){notice.textContent=e.message;lockLogin(false);}
  };
}
function showLogin(){
  const job=login;
  const cancel=node('button',job.install?'설치 취소':'로그인 취소','secondary');
  cancel.onclick=async()=>{
    cancel.disabled=true;
    try{await accountApi({...job,action:'cancel'});}
    catch(e){notice.textContent=e.message;cancel.disabled=false;}
  };
  accountForm.replaceChildren(node('strong',label(job.provider)+(job.install?' 설치':' 로그인')),cancel);
  notice.textContent=job.install?accountLabels.downloading:'인증 창을 기다리는 중입니다. 3분 안에 완료하세요.';
}
function offerCode(job,url){
  const link=accountLink('인증 페이지 열기 ↗',url);
  accountForm.append(link);
  notice.textContent='인증 페이지에서 로그인을 완료하세요.';
  if(job.provider==='codex')return;
  const input=node('input');
  input.type='password';
  input.autocomplete='off';
  input.placeholder='인증 페이지에 코드가 표시되면 붙여넣기';
  input.setAttribute('aria-label','일회용 인증 코드');
  const submit=node('button','코드 확인','secondary native-submit-code');
  accountForm.append(input,submit);
  submit.onclick=async()=>{
    if(submit.disabled || job!==login)return;
    submit.disabled=true;
    const code=input.value;
    input.value='';
    try{
      await accountApi({...job,action:'code',code});
      if(job===login){input.remove();submit.remove();link.remove();notice.textContent='코드를 확인하고 있습니다.';}
    }catch(e){notice.textContent=e.message;submit.disabled=false;}
  };
  input.onkeydown=e=>{if(e.key==='Enter') submit.click();};
}
function finishLogin(message,recheck=true){
  const provider=login.provider;
  login=null;
  sessionStorage.removeItem('native-login');
  lockLogin(false);
  accountForm.replaceChildren();
  notice.textContent=message;
  if(!recheck)return;
  checks.get(provider)?.().then(()=>{
    if(!login && notice.textContent===accountLabels.finished)notice.textContent='로그인 명령이 종료됐습니다. 위 연결 상태를 확인하세요.';
  });
}
async function pollLogin(){
  if(!login || checkingLogin || !accounts.open)return;
  checkingLogin=true;
  try{
    const {state,url}=await accountApi({...login,action:'status'});
    if(!accounts.open)return;
    if(['downloading','installing','verifying'].includes(state))notice.textContent=accountLabels[state];
    else if(!['pending','submitted','cancelling'].includes(state))finishLogin(accountLabels[state]||label(state),!login.install||state==='installed');
    else if(state==='submitted'||state==='cancelling'){
      for(const el of accountForm.querySelectorAll('input,a,.native-submit-code'))el.remove();
      notice.textContent=state==='submitted'?'코드를 확인하고 있습니다.':'취소 중…';
    }else if(url && !accountForm.querySelector('a'))offerCode(login,url);
  }catch(e){
    if(e.message===label('LOGIN_EXPIRED'))finishLogin(e.message);
    else notice.textContent=e.message;
  }finally{checkingLogin=false;}
}
accounts.onclose=()=>accountForm.replaceChildren();
connect.onclick=async()=>{
  accounts.showModal();
  notice.textContent='';
  if(!login){
    try{login=JSON.parse(sessionStorage.getItem('native-login'));}catch{}
  }
  if(login){lockLogin(true);showLogin();pollLogin();}
  await profiles.load();
  for(const check of checks.values())check();
};
setInterval(pollLogin,800);

const inspect=node('button','도구 · Git','quiet-button');

const panel=node('dialog','','native-tools');
const closePanel=node('button','닫기','secondary');
closePanel.onclick=()=>panel.close();
const title=node('h2','연결 및 변경 사항');
const summary=node('p');
const commands=node('div');
const output=node('pre');
output.setAttribute('role','status');
panel.append(title,summary,commands,output,closePanel);
document.body.append(panel);
for (const [title,path] of [...(navigator.platform.startsWith('Mac')? [['Blender 경로 선택','tools/choose-blender'],['세션 및 미디어 백업','tools/export']]:[]),['Blender 진단','tools/blender'],['Unity 진단','tools/unity'],['Git 상태','git/status'],['변경 내용','git/diff']]) {
  const button=node('button',title,'secondary');
  commands.append(button);
  button.onclick=async()=>{
    for (const el of commands.children) el.disabled=true;
    output.textContent='확인 중…';
    try {
      const result=await api(path,path.startsWith('tools/')?{}:undefined);
      if (path.endsWith('export')) output.textContent='백업 완료 · 세션 '+result.rooms+'개 · 파일 '+result.files+'개';
      else if (path.endsWith('choose-blender')) output.textContent='실행 경로를 저장했습니다. Blender 진단으로 연결을 확인하세요.';
      else if (path.startsWith('git/')) output.textContent=(result.text || '표시할 변경이 없습니다.')+(result.truncated?'\n일부 내용만 표시했습니다.':'');
      else output.textContent=['MCP 응답 확인 · 도구 '+result.toolCount+'개',
        result.blenderVersion?'Blender '+result.blenderVersion+' · 장면 조회 성공':'',
        path.endsWith('unity')?(result.editorTools?'Editor 도구 있음':'Editor 도구를 찾지 못했습니다.'):''].filter(Boolean).join('\n');
    } catch(e) {output.textContent=e.message;}
    finally {for (const el of commands.children) el.disabled=false;}
  };
}
mountCustom({api,node,picker:mcpPicker,commands});
const share=mountSharing({api,node,current,rooms:()=>state.rooms});
inspect.onclick=async()=>{
  panel.showModal();
  output.textContent='';
  summary.textContent='설치 경로 확인 중…';
  try {
    const available=await api('tools');
    summary.textContent='실행 파일 · '+Object.entries(available).map(([k,ok])=>label(k)+' '+(ok?'있음':'없음')).join(' / ');
  } catch(e){summary.textContent=e.message;}
};
const getState=()=>state;
async function savePreferences(patch){
  await api('preferences',patch);
  await refresh(true);
}
function composeMail(to,kind){
  const b=bundle();
  b.to=to;
  b.kind=kind;
  delete b.replyTo;
  edit.checked=isolated.checked=false;
  mcpPicker.value='';
  renderDelivery();
  draft.focus();
}
const backup=node('dialog','','native-tools');
const closeBackup=node('button','닫기','secondary');
const exportBundle=node('button','세션 및 미디어 백업','primary');
const result=node('p','','field-hint');
result.setAttribute('role','status');
closeBackup.onclick=()=>backup.close();
exportBundle.onclick=async()=>{
  exportBundle.disabled=true;
  result.textContent='저장 위치를 선택하세요.';
  try{
    const copy=await api('tools/export',{});
    result.textContent='백업 완료 · 세션 '+copy.rooms+'개 · 파일 '+copy.files+'개';
  }catch(e){result.textContent=e.message;}
  finally{exportBundle.disabled=false;}
};
backup.append(node('h2','데이터 백업'),node('p','현재 프로젝트의 세션과 첨부 파일을 새 폴더에 복사합니다. 작업 중인 프로젝트 파일과 Git 사본은 포함되지 않습니다.'),result,exportBundle,closeBackup);
document.body.append(backup);
const commandsUI={
  connect:()=>connect.click(),inspect:()=>inspect.click(),sharing:()=>share.click(),
  backup:()=>{
    if(!navigator.platform.startsWith('Mac')){
      exportBundle.hidden=true;
      result.textContent='터미널에서 quorum-native bundle 명령을 사용하세요.';
    }
    backup.showModal();
  },
};
const projects=mountProjects({node,api,report,canSwitch(){
  if(busy||login){
    report(Error('진행 중인 전송 또는 계정 연결을 마친 뒤 전환하세요.'));
    return false;
  }
  const unsent=draft.value.trim()||[...drafts].some(([id,text])=>id!==selected&&text.trim())||
    [...bundles.values()].some(b=>b.files.length)||$('terminal-input').value.trim();
  return !unsent||confirm('프로젝트를 전환하면 보내지 않은 입력과 첨부가 사라집니다. 전환할까요?');
}});
const terminal=mountTerminal({node,api,getState,report});
const inspector=mountInspector({node,getProjects:()=>projects.rows(),label,renderMedia,clearPreview:clearMedia,current,getState,savePreferences,api,report,...commandsUI,
  recover:()=>restoreButton.click(),getConnection:id=>connections.get(id)||''});
const controls=mountWorkspace({node,label,projects,getState,current,report,api,refresh,create,...commandsUI,restoreButton,openInspector:tab=>inspector.open(tab)});
const actions={...commandsUI,create:controls.create,rename:controls.rename,search:()=>navigation.search()};
const navigation=mountNavigation({node,label,renderOtherProjects:projects.render,getState,current,choose,composeMail,savePreferences,...actions});
const editor=mountComposer({node,label,draft,composer,picker,edit,isolated,mcpPicker,permission,mergePermission,retry,recipients,kind,input,strip,actions});
try {
  if (installedHost) {
    key = await connectBrowser(node, async token =>
      (await api('local-auth/status',undefined,undefined,token)).authenticated === true);
  }
  await projects.refresh();
  await refresh(true);
  if(!installedHost)sessionStorage.setItem('native-key',key);
  setInterval(()=>{if(!document.hidden)projects.refresh().catch(report);},3000);
  setInterval(async () => {
    if (polling || busy || document.hidden) return;
    polling = true;
    try { await refresh(); } catch (e) { report(e); } finally { polling = false; }
  },500);
} catch (e) { report(e); }
finally { document.body.classList.add('native-ready'); }
