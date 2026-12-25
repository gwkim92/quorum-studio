import { videoPlayer } from './markdown.js';
import { videoExtension } from './markdown-text.js';
import { fileToBase64 } from './composer-extras.js';

const kinds = { message:'메시지', question:'질문', task:'작업 요청', result:'결과물', reply:'답장' };
const states = { open:'대화 중', waiting:'답장 대기', running:'진행 중', replied:'답장 받음', blocked:'보류', closed:'끝난 대화' };
const path = id => '/api/rooms/' + encodeURIComponent(id) + '/mail';
const time = at => new Date(at).toLocaleString('ko-KR', {month:'short',day:'numeric',hour:'2-digit',minute:'2-digit'});

export function connectSessionMail({ $, node, button, openModal, api, authUrl, openImage, selectRoom, getRooms, getRoom, onFeed, sendHint = '' }) {
  const dialog = $('session-mail'), picker = $('mail-room'), log = $('mail-log'), form = $('mail-compose');
  const target = $('mail-to'), kind = $('mail-kind'), body = $('mail-text'), files = $('mail-paths'), tree = $('mail-root');
  const drafts = new Map();
  let uploads = [], previewTimer, uploading = false;
  let box, selected, loading = 0, busy = false, lastKey, timer, expiry;
  const member = id => box.sessions.find(r => r.id === id);
  const thread = () => box?.threads.find(t => t.id === selected);
  const option = (value, text) => {
    const el = node('option','',text);
    el.value = value;
    return el;
  };
  const error = message => {
    $('mail-error').textContent = message || '';
    $('mail-error').hidden = !message;
  };
  let feedKey, feedRoom, receipts = [], feedRequest = 0;
  function syncFeed(r, version) {
    const key = JSON.stringify([r?.id, r?.workspace, version]);
    if (key === feedKey) return;
    feedKey = key;
    const request = ++feedRequest;
    if (feedRoom !== r?.id || !version) {
      const clear = receipts.length > 0;
      receipts = [];
      feedRoom = r?.id;
      if (clear) queueMicrotask(onFeed);
    }
    if (!version) return;
    api(path(r.id) + '?feed=1').then(items => {
      if (request !== feedRequest || getRoom()?.id !== r.id) return;
      receipts = items;
      onFeed();
    }).catch(() => { if (request === feedRequest) feedKey = undefined; });
  }
  function sync() {
    const r = getRoom();
    const enabled = !!r?.workspace && !r.demo;
    $('open-session-mail').hidden = !enabled;
    const call = r?.run?.mailCall;
    const direction = $('mail-direction');
    direction.hidden = !enabled || !call;
    if (call && enabled) {
      direction.textContent = call.fromName + ' → ' + call.toName;
      direction.title = '세션 메시지 보기';
    }
    const rooms = enabled ? getRooms().filter(p => !p.demo && p.workspace === r.workspace) : [];
    syncFeed(r,enabled && r.mailVersion);
    if (!enabled) return;
    const n = rooms.reduce((v, p) => v + (p.mail?.unread || 0), 0);
    const active = [...new Set(rooms.map(p => p.mail?.direction).filter(Boolean))];
    $('mail-active').textContent = active.join(' · ');
    $('mail-active').hidden = !active.length;
    $('mail-count').hidden = !n;
    $('mail-count').textContent = n;
    const key = JSON.stringify(rooms.map(p => [p.id,p.name,p.status,p.mail]));
    if (key !== lastKey && dialog.open && !busy && box) {
      clearTimeout(timer);
      timer = setTimeout(() => { if (dialog.open && !busy) load(box.id, selected); }, 160);
    }
    lastKey = key;
  }
  const draftKey = () => box.id + '/' + (selected || 'new');
  function stash() {
    if (box && !form.hidden) drafts.set(draftKey(), {
      body:body.value, files:files.value, uploads:uploads.slice(), kind:kind.value, tree:tree.value, to:target.value, open:$('mail-files').open,
    });
  }
  function thumbnail(url, name, className) {
    const btn = button(className,'',() => openImage(url,name));
    btn.title = name;
    btn.setAttribute('aria-label',name + ' 크게 보기');
    const img = node('img');
    img.alt = name;
    img.addEventListener('error',() => {
      btn.textContent = name + ' · 미리보기 실패';
      btn.classList.add('mail-missing');
    });
    img.src = authUrl(url);
    btn.append(img);
    return btn;
  }
  function previews() {
    clearTimeout(previewTimer);
    const strip = $('mail-previews');
    strip.replaceChildren();
    const add = (url,name,remove) => {
      const card = node('div','mail-photo');
      const clear = button('mail-clear','×',() => { remove(); previews(); });
      clear.dataset.press = 'repeat';
      clear.setAttribute('aria-label',name + ' 첨부 제거');
      card.append(thumbnail(url,name,'mail-thumb'),clear);
      strip.append(card);
    };
    for (const u of uploads) add(u.url,u.name,() => { uploads = uploads.filter(item => item !== u); });
    const lines = [...new Set(files.value.split('\n').map(p => p.trim()).filter(Boolean))];
    for (const p of lines.slice(0,6)) {
      if (!/\.(png|jpe?g|gif|webp)$/iu.test(p)) continue;
      const query = new URLSearchParams({preview:p,tree:tree.value});
      add(path(box.id)+'?'+query,p.split('/').at(-1),() => { files.value = lines.filter(line => line !== p).join('\n'); });
    }
  }
  async function upload(items) {
    if (!box || busy || uploading || form.hidden) return;
    const id = box.id, key = draftKey();
    uploading = true;
    error('');
    $('mail-pick').disabled = $('mail-send').disabled = true;
    $('mail-pick').textContent = '첨부 중…';
    try {
      for (const file of items) {
        if (!dialog.open || key !== draftKey()) break;
        if (uploads.length >= 6) throw Error('파일을 최대 6개까지 첨부할 수 있습니다.');
        if (!/^image\/(png|jpeg|gif|webp)$/u.test(file.type) || file.size > 6*1024*1024)
          throw Error('6MB 이하의 PNG, JPEG, GIF, WebP 이미지를 선택하세요.');
        const saved = await api('/api/rooms/'+encodeURIComponent(id)+'/attachments',{
          name:file.name || 'image.png',mimeType:file.type,dataBase64:await fileToBase64(file),
        });
        if (!dialog.open || key !== draftKey()) break;
        uploads.push(saved);
        previews();
      }
    } catch(e) { error(e.message); }
    finally {
      uploading = false;
      $('mail-pick').disabled = $('mail-send').disabled = false;
      $('mail-pick').textContent = '이미지 첨부';
    }
  }
  function help() {
    if (kind.value === 'result') $('mail-files').open = true;
    $('mail-send').textContent = kind.value === 'question' && box.canArm ? '질문하고 답장 받기' : '보내기';
    $('mail-help').textContent = ({
      question:box.canArm ? '상대가 논의 모드로 한 번 답합니다. 모델 사용량이 발생합니다.' : '자동으로 답하지 않습니다. 보낸 뒤 답장을 직접 요청하세요.',
      task:'상대 세션에서 수락해야 작업을 시작합니다.',
      result:'받는 쪽에서 파일을 내려받고 검토할 수 있습니다.',
    })[kind.value] || sendHint;
  }
  function renderForm(t, to) {
    form.hidden = box.sessions.length < 2 || ['closed','running'].includes(t?.state) ||
      (t?.state === 'waiting' && t.turn !== box.id);
    if (form.hidden) return;
    const d = drafts.get(draftKey()) || {};
    target.replaceChildren(...box.sessions.filter(p => p.id !== box.id).map(r => option(r.id, r.name)));
    target.disabled = !!t;
    if (to || member(d.to)) target.value = to || d.to;
    kind.replaceChildren(...Object.entries(kinds).filter(([k]) => t || k !== 'reply').map(([k,name]) => option(k,name)));
    kind.value = d.kind || (t ? 'reply' : 'message');
    tree.replaceChildren(option('', '프로젝트 폴더'));
    if (box.latestTree) tree.append(option(box.latestTree,'최근 작업 사본 · ' + box.latestTree.split('/').at(-1)));
    if (d.tree && d.tree !== box.latestTree) tree.append(option(d.tree,'이전 사본 · 다시 선택 필요'));
    tree.value = d.tree ?? box.latestTree;
    $('mail-recent').hidden = !box.suggestions.length;
    $('mail-recent').replaceChildren(option('','＋ 최근 결과물 선택'), ...box.suggestions.map(p => option(p,p.split('/').slice(-3).join('/'))));
    body.value = d.body || '';
    files.value = d.files || '';
    uploads = d.uploads || [];
    previews();
    $('mail-files').open = !!d.open;
    help();
  }
  function render() {
    const t = thread();
    const other = x => x.parties.find(id => id !== box.id);
    picker.replaceChildren(...box.sessions.map(p => option(p.id, p.name + (p.unread ? ' · 새 글 ' + p.unread : ''))));
    picker.value = box.id;
    const from = $('mail-from');
    const prior = from.value;
    $('mail-auto').hidden = !box.canArm || box.sessions.length < 2;
    $('mail-auto-title').textContent = box.auto ? '자동 답장 대기 · ' + member(box.auto.from).name : '자동 답장';
    clearTimeout(expiry);
    if (box.auto) expiry = setTimeout(() => { if (dialog.open && !busy) load(box.id,selected); }, Math.max(500,box.auto.expires-Date.now()+100));
    from.replaceChildren(...box.sessions.filter(p => p.id !== box.id).map(p => option(p.id,p.name)));
    from.disabled = !!box.auto;
    if (box.auto) from.value = box.auto.from;
    else if (prior && member(prior) && prior !== box.id) from.value = prior;
    $('mail-arm').textContent = box.auto ? '허용 취소' : '한 번 허용';
    const list = $('mail-list');
    list.replaceChildren();
    for (const item of box.threads) {
      const last = item.posts.at(-1);
      const row = button('mail-thread', '', () => choose(item.id));
      row.setAttribute('aria-pressed',String(item === t));
      row.append(node('strong','', (item.unread === box.id ? '● ' : '') + member(last.from).name + ' → ' + member(item.parties.find(id => id !== last.from)).name),
        node('span','',last.text), node('small','',kinds[last.kind] + ' · ' + states[item.state]));
      list.append(row);
    }
    if (!box.threads.length) list.append(node('p','field-hint','아직 대화가 없습니다.'));
    const head = $('mail-head'), actions = $('mail-actions');
    head.replaceChildren();
    actions.replaceChildren();
    log.replaceChildren();
    renderForm(t,t && other(t));
    if (!t) {
      head.append(node('strong','',box.name + '에서 새 대화 시작'));
      log.append(node('p','mail-empty',box.sessions.length < 2 ? '같은 프로젝트 폴더에 세션을 하나 더 만들면 대화를 시작할 수 있습니다.' :
        '같은 프로젝트의 세션에 질문이나 작업을 보내고, 여기에서 답장과 결과물을 확인하세요.'));
      return;
    }
    const first = t.posts[0].from;
    head.append(node('strong','',member(first).name + ' → ' + member(t.parties.find(p => p !== first)).name),node('span','mail-state',states[t.state]));
    if (!['running','closed'].includes(t.state)) head.append(button('secondary','대화 끝내기',() => {
      if (confirm('이 대화를 끝낼까요? 메시지와 결과물은 그대로 남습니다.')) submit(box.id,{action:'close',id:t.id,rev:t.rev});
    }));
    for (const p of t.posts) {
      const self = p.from === box.id;
      const entry = node('article','mail-post' + (self ? ' mine' : ''));
      const by = member(p.from).name + ' → ' + member(t.parties.find(id => id !== p.from)).name + (p.agent ? ' · ' + p.agent : '') + ' · ' + kinds[p.kind] + (p.auto ? ' · 자동 답장' : '');
      entry.append(node('small','',by + ' · ' + time(p.at)),node('p','',p.text));
      for (const f of p.files) {
        const src = path(box.id)+'/'+f.id+'?inline=1';
        if (videoExtension.test(f.path)) entry.append(videoPlayer(src,f.path.split('/').at(-1)));
        else if (f.mime) entry.append(thumbnail(src,f.path.split('/').at(-1),'mail-visual'));
        const link = node('a','mail-file','↓ ' + f.path + ' · ' + Math.ceil(f.bytes / 1024) + ' KB');
        link.href = authUrl(path(box.id) + '/' + f.id);
        link.download = f.path.split('/').at(-1);
        link.title = 'SHA-256 ' + f.sha256;
        entry.append(link);
      }
      log.append(entry);
      for (const c of (t.calls || []).filter(x => x.after === p.id)) {
        const outcome = c.outcome === 'done' ? '완료' : c.outcome ? '보류' : '진행 중';
        const line = c.fromName + ' → ' + c.toName + ' · ' + (c.mode === 'work' ? '작업 요청' : c.auto ? '자동 답장' : '답장 요청');
        log.append(node('p','mail-call',line + ' · ' + outcome + ' · ' + time(c.at)));
      }
    }
    log.scrollTop = log.scrollHeight;
    if (t.unread === box.id) {
      api(path(box.id),{action:'read',id:t.id,postId:t.posts.at(-1).id}).catch(e => error(e.message));
    }
    if (t.state === 'closed') return;
    const dest = member(t.turn);
    const work = t.posts.findLast(p => p.from !== dest.id)?.kind === 'task';
    const active = ['running','stopping'].includes(dest.status);
    const jump = button('secondary',dest.name + ' 열기',() => { dialog.close(); selectRoom(dest.id); });
    if (t.state === 'running' || active) {
      actions.append(node('span','field-hint',t.state === 'running' ? '실행이 끝나면 답장합니다.' : '이 세션의 실행이 끝나면 시작할 수 있습니다.'),jump);
    } else {
      const caption = (t.state === 'blocked' ? '다시 요청' : work ? '수락하고 작업 실행' : '에이전트에게 답장 요청');
      const call = button('secondary mail-run',caption,() => {
        const warning = work ? '작업 요청을 수락하면 프로젝트 파일이 변경될 수 있습니다.' +
          (dest.fullAccess ? ' 이 세션은 전체 권한을 사용합니다.' : '') : '논의 모드로 의견을 요청합니다.';
        if (confirm(dest.name + ' 세션에서 실행할까요?\n' + warning + '\n실행 결과가 이 대화에 한 번 자동으로 전달됩니다.'))
          submit(dest.id,{action:'run',id:t.id,rev:t.rev,mode:work ? 'work' : 'discuss'});
      });
      actions.append(node('span','field-hint',dest.name + ' · ' + (work ? '작업' : '논의')),call);
      if (dest.id !== box.id) actions.append(button('secondary','상대 메시지함',() => load(dest.id,t.id)));
    }
  }
  function choose(id) {
    if (busy || !box) return;
    stash();
    selected = id;
    error('');
    render();
    if (!id) body.focus();
  }
  async function load(id, choice) {
    const seq = ++loading;
    try {
      const next = await api(path(id));
      if (!dialog.open || seq !== loading) return;
      const focused = document.activeElement;
      const cursor = [focused?.selectionStart,focused?.selectionEnd];
      const same = box?.id === id && selected === choice;
      const offset = log.scrollHeight - log.scrollTop - log.clientHeight;
      if (!busy) stash();
      box = next;
      selected = choice === undefined ? (box.threads.find(t => t.unread === id) || box.threads[0])?.id : choice;
      if (!thread()) selected = null;
      render();
      if (same && offset > 48) log.scrollTop = log.scrollHeight - offset - log.clientHeight;
      if (same && [files,body].includes(focused)) focused.setSelectionRange(...cursor);
    } catch (e) { error(e.message); }
  }
  async function submit(id, data) {
    if (busy) return;
    busy = true;
    ++loading;
    clearTimeout(timer);
    error('');
    stash();
    const controls = dialog.querySelector('.mail-grid');
    controls.inert = picker.disabled = true;
    try {
      const result = await api(path(id),data);
      if (data.action === 'send') drafts.delete(draftKey());
      await load(box.id,data.action === 'arm' ? selected : result.id);
    } catch (e) {
      await load(box.id,selected);
      error(e.message);
    } finally {
      busy = controls.inert = picker.disabled = false;
    }
  }
  function open(id) {
    const r = getRoom();
    if (!r || !r.workspace || r.demo || busy) return;
    box = null;
    selected = undefined;
    form.hidden = true;
    for (const el of [log,picker,$('mail-head'),$('mail-list'),$('mail-actions')]) el.replaceChildren();
    $('mail-auto').hidden = true;
    openModal(dialog);
    error('');
    load(r.id,typeof id === 'string' ? id : undefined);
  }
  $('open-session-mail').addEventListener('click',open);
  $('mail-direction').addEventListener('click',() => open(getRoom()?.run?.mailId));
  $('mail-pick').addEventListener('click',() => $('mail-images').click());
  $('mail-images').addEventListener('change',e => {
    const items = [...e.target.files];
    e.target.value = '';
    upload(items);
  });
  dialog.addEventListener('paste',e => {
    const items = [...(e.clipboardData?.files || [])];
    if (!items.length || form.hidden) return;
    e.preventDefault();
    e.stopPropagation();
    upload(items);
  });
  dialog.addEventListener('dragover',e => { if (e.dataTransfer?.types.includes('Files')) e.preventDefault(); });
  dialog.addEventListener('drop',e => {
    e.preventDefault();
    upload([...(e.dataTransfer?.files || [])]);
  });
  files.addEventListener('input',() => { clearTimeout(previewTimer); previewTimer = setTimeout(previews,420); });
  tree.addEventListener('change',previews);
  $('mail-arm').addEventListener('click',() => {
    const from = $('mail-from').value;
    if (box.auto || confirm(box.name + '에서 ' + member(from).name + ' 에이전트의 다음 새 질문에 자동으로 답할까요? 10분 동안 한 번만 실행하며 모델 사용량이 발생할 수 있습니다.'))
      submit(box.id,{action:'arm',from:box.auto ? null : from});
  });
  $('mail-new').addEventListener('click',() => choose(null));
  picker.addEventListener('change',() => load(picker.value));
  $('mail-recent').addEventListener('change',e => {
    const value = e.target.value;
    if (!value) return;
    if (files.value.trim() && tree.value !== box.latestTree) {
      error('다른 폴더의 결과물은 따로 전송하세요.');
    } else {
      tree.value = box.latestTree;
      files.value = [...new Set([...files.value.split('\n'),value].filter(Boolean))].join('\n');
      previews();
      error('');
    }
    e.target.value = '';
  });
  kind.addEventListener('change',help);
  body.addEventListener('keydown',e => {
    if (e.key === 'Enter' && (e.metaKey || e.ctrlKey) && !e.isComposing) { e.preventDefault(); form.requestSubmit(); }
  });
  form.addEventListener('submit',e => {
    e.preventDefault();
    if (!box || uploading) return;
    const t = thread();
    submit(box.id,{action:'send',id:t?.id,rev:t?.rev,to:target.value,kind:kind.value,text:body.value,
      requestReply:kind.value === 'question' && box.canArm,
      paths:files.value,uploads:uploads.map(({file,name}) => ({file,name})),tree:files.value.trim() ? tree.value : ''});
  });
  dialog.addEventListener('close',() => { ++loading; clearTimeout(timer); clearTimeout(expiry); if (!busy) stash(); });
  return { sync, open, feed: () => feedRoom === getRoom()?.id ? receipts : [] };
}
