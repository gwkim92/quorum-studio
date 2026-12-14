import {renderMarkdown, copyText} from './markdown.js';

const clock = new Intl.DateTimeFormat('ko-KR',{hour:'2-digit',minute:'2-digit'});
export const people = {
  anti: {name:'안티', product:'Antigravity', mark:'✦'},
  claude: {name:'클로', product:'Claude Code', mark:'✳'},
  codex: {name:'코덱', product:'Codex', mark:'✺'},
  user: {name:'나', mark:'나'},
  mail: {name:'세션 메시지', mark:'↔'},
};
// Translate the protocol line only for a verdict actually parsed by the host.
export function displayText(message) {
  const text=message.text||'';
  return typeof message.reviewPassed==='boolean'
    ? text.replace(/\s*\nVERIFY_VERDICT (PASS|BLOCKED)\s*$/u,'')
    : text;
}
let serial=0;
export function conversation({node,draft,report}) {
  function insert(text, atEnd=false) {
    const next=atEnd ? draft.value+text : text+draft.value;
    if(next.length>draft.maxLength)return report(Error('입력 가능한 길이를 초과했습니다.'));
    draft.value=next;
    draft.dispatchEvent(new Event('input',{bubbles:true}));
    draft.focus();
  }
  function action(article,text,run) {
    const group=article.querySelector('.message-actions');
    const btn=node('button',text,'msg-action-btn');
    btn.type='button';
    btn.onclick=()=>{
      if(group.matches(':popover-open'))group.hidePopover();
      run(btn);
    };
    group.append(btn);
  }
  function bubble(author,text,meta={}) {
    const role=Object.hasOwn(people,author)?author:'agent';
    const person=people[role] || {name:author||'메시지',mark:'·'};
    const article=node('article','','message native-message '+role);
    const avatar=node('span',person.mark,'avatar '+role);
    avatar.setAttribute('aria-hidden','true');
    const content=node('div','','message-content');
    const head=node('header','','message-head');
    head.append(node('span',meta.deviceName?'원격 · '+meta.deviceName:person.name,'message-author'));
    if(meta.stepId==='plan')head.append(node('span','진행자','message-role'));
    if(typeof meta.reviewPassed==='boolean'){
      head.append(node('span',meta.reviewPassed?'검토 통과':'수정 필요','message-role'));
    }else if(meta.stepId==='review')head.append(node('span','검토','message-role'));
    if(Number.isFinite(Date.parse(meta.at))) {
      const time=node('time',clock.format(new Date(meta.at)),'message-time');
      time.dateTime=meta.at;
      head.append(time);
    }
    if(person.product)head.append(node('span',person.product,'message-product'));
    if(meta.usage?.model)head.append(node('span',meta.usage.model,'message-model'));
    const body=node('div','','message-body');
    const raw=displayText({...meta,text});
    if(meta.pending || raw.length>180000) {
      body.classList.add('native-plain');
      body.textContent=raw;
    } else {
      // Only the native media endpoint may resolve a file. Rendering a
      // Markdown link must never fetch a remote image or a project path.
      renderMarkdown(body,raw);
    }
    content.append(head,body);
    article.append(avatar,content);
    if(meta.pending)return article;
    const group=node('div','','message-actions');
    group.id='native-message-actions-'+(++serial);
    group.popover='auto';
    group.setAttribute('role','group');
    group.setAttribute('aria-label',person.name+' 메시지 동작');
    const menu=node('button','⋯','message-menu-trigger');
    menu.type='button';
    menu.setAttribute('popovertarget',group.id);
    menu.setAttribute('aria-label','메시지 동작 열기');
    head.append(menu,group);
    if(raw){
      action(article,'복사',async btn=>{
        if(!await copyText(raw))return report(Error('메시지를 복사할 수 없습니다.'));
        btn.textContent='복사됨 ✓';
        setTimeout(()=>{btn.textContent='복사';},1400);
      });
      action(article,'인용',()=>insert('> '+person.name+' · '+raw.trim().split('\n')[0].slice(0,140)+'\n\n'));
    }
    if(person.product)action(article,'멘션',()=>insert('@'+role+' '));
    return article;
  }
  const preview=node('dialog','','native-preview');
  const close=node('button','닫기','quiet-button');
  close.onclick=()=>preview.close();
  const slot=node('div');
  preview.append(close,slot);
  preview.onclose=()=>slot.replaceChildren();
  document.body.append(preview);
  function showMedia(url,video,name) {
    const player=node(video?'video':'img');
    player.alt=name;
    player.controls=true;
    player.playsInline=true;
    player.src=url;
    slot.replaceChildren(player);
    preview.showModal();
  }

  const previews=new Map();
  function renderFiles(strip,files,remove) {
    for(const [file,url] of previews)if(!files.includes(file)){
      URL.revokeObjectURL(url);
      previews.delete(file);
    }
    if(strip.childElementCount===files.length && files.every((file,i)=>strip.children[i].file===file))return;
    strip.replaceChildren();
    for(const file of files){
      const entry=node('div','','attachment-chip');
      entry.file=file;
      if(file instanceof File){
        if(!previews.has(file))previews.set(file,URL.createObjectURL(file));
        const url=previews.get(file);
        const video=file.type.startsWith('video/');
        const thumb=node('button','','attachment-thumb');
        thumb.type='button';
        thumb.setAttribute('aria-label',file.name+' 미리보기');
        const image=node(video?'video':'img');
        image.preload='metadata';
        image.muted=true;
        image.alt='';
        image.src=url;
        thumb.append(image);
        thumb.onclick=()=>showMedia(url,video,file.name);
        entry.append(thumb);
      }
      const del=node('button','×','attachment-remove');
      del.type='button';
      del.setAttribute('aria-label',file.name+' 제거');
      del.onclick=()=>remove(file);
      entry.append(node('span',file.name),del);
      strip.append(entry);
    }
  }
  return {bubble,action,showMedia,renderFiles};
}
