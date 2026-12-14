// Keep the original form and popovers. The native host grants edits and
// optional publication for one request only, including on retries.
import { draftPlaceholder, draftRows } from './layout-rules.js';

const agents = [
  ['anti', '안티', '✦'], ['claude', '클로', '✳'], ['codex', '코덱', '✺'],
];
const prompts = {
  plan: '파일을 수정하거나 작업을 실행하지 말고, 다음 요청의 실행 계획과 검증 방법만 제안해 주세요.',
  discuss: '파일을 수정하지 말고 다음 질문에 답해 주세요.',
};
const slash = /^\/([a-z0-9_-]+)(?:\s+|$)/i;

export function mountComposer({
  node, label, draft, composer, picker, edit, isolated, mcpPicker, permission,
  mergePermission, retry, recipients, kind, input, strip, actions,
}) {
  const $ = id => document.getElementById(id);
  const tools = $('composer-tools');
  const access = $('composer-full-access');
  const menu = $('permission-menu');
  const extras = $('permission-menu-extras');
  const list = $('mention-popover');
  const target = $('composer-target');
  const cancelMail = $('clear-target-task');
  const attach = $('attach-image-btn');
  const narrow = matchMedia('(max-width: 620px)');
  const fieldSizing = CSS.supports('field-sizing', 'content');
  let activeRoom, recipient, options, canEdit;

  const close = pop => { if (pop.matches(':popover-open')) pop.hidePopover(); };
  function fit() {
    draft.placeholder = recipient ? '다른 세션에 보낼 내용을 입력하세요' : draftPlaceholder({narrow:narrow.matches});
    if (fieldSizing) return;
    draft.rows = 1;
    const metrics = getComputedStyle(draft);
    draft.rows = draftRows({
      scrollHeight:draft.scrollHeight, lineHeight:parseFloat(metrics.lineHeight),
      padding:parseFloat(metrics.paddingTop) + parseFloat(metrics.paddingBottom),
    });
  }
  narrow.addEventListener('change', fit);
  if (!fieldSizing) window.addEventListener('resize', fit);

  // Keep the destination visible while composing mail, including replies.
  $('target-task').replaceWith(picker);
  picker.id = 'target-task';
  const agentWrap = picker.parentElement;
  const recipientWrap = node('span', '', 'select-chevron');
  const kindWrap = node('span', '', 'select-chevron native-mail-kind');
  recipientWrap.append(recipients);
  kindWrap.append(kind);
  const mail = node('label', '다른 세션에 전달', 'native-mail-choice');
  mail.append(recipientWrap);
  tools.append(mail);
  target.hidden = false;
  cancelMail.before(kindWrap);
  cancelMail.textContent = '전달 취소';
  cancelMail.onclick = () => {
    recipients.value = '';
    recipients.dispatchEvent(new Event('change'));
    draft.focus();
  };
  recipients.addEventListener('change', () => { close(tools); draft.focus(); });
  $('send').before(retry);
  retry.addEventListener('click', () => queueMicrotask(permissions));

  // Only show permissions the host can really grant. Neither a slash
  // command nor picking a previous run is allowed to turn on these inputs.
  access.setAttribute('aria-haspopup', 'dialog');
  access.title = '이번 요청의 권한 선택';
  menu.setAttribute('role', 'dialog');
  menu.setAttribute('aria-label', '이번 요청의 권한');
  edit.id = 'native-edit';
  isolated.id = 'native-isolate';
  permission.className = mergePermission.className = 'permission-extra-item';
  const note = node('p', '', 'permission-menu-hint');
  menu.replaceChildren(node('p', '이번 요청의 권한', 'permission-menu-title'), permission, note, extras);
  extras.append(mergePermission, mcpPicker);
  menu.ontoggle = () => access.setAttribute('aria-expanded', String(menu.matches(':popover-open')));
  function permissions() {
    const running = activeRoom?.run?.status === 'running';
    const write = !!canEdit && !recipient && !running && edit.checked;
    access.hidden = !!recipient;
    access.disabled = running;
    permission.hidden = !canEdit;
    edit.disabled = !!running || !canEdit;
    extras.hidden = mergePermission.hidden = mcpPicker.hidden = !write;
    if (!write) {
      isolated.checked = false;
      mcpPicker.value = '';
    }
    note.textContent = !canEdit ? '이 창은 읽기 전용으로 열었습니다.' :
      write ? '전송하면 권한이 초기화됩니다. Git 사본을 선택하지 않으면 원본을 편집합니다.' :
      '현재 읽기 전용입니다. 파일 변경이 필요하면 이번 요청에만 편집을 허용하세요.';
    const mode = !write ? '읽기 전용' : isolated.checked ? '사본 · 병합' : '편집 허용';
    $('composer-full-access-label').textContent = mode + (write && mcpPicker.value ? ' · MCP' : '');
    access.classList.toggle('is-on', write);
    if (running || recipient) close(menu);
  }
  for (const control of [edit, isolated, mcpPicker]) control.addEventListener('change', permissions);

  const mentions = agents.map(([id, name, mark]) => ({
    id, mark, value:'@' + id, description:name + ' · ' + label(id),
  }));
  function commands() {
    const available = [
      ['plan', '파일을 수정하지 않고 실행 계획 제안'],
      ['discuss', '읽기 전용으로 답변'],
      ['new', '새 세션', actions.create],
      ['search', '통합 검색', actions.search],
      ['accounts', '에이전트 계정 연결', actions.connect],
      ['tools', 'MCP와 Git 확인', actions.inspect],
      ['remote', '원격 접속', actions.sharing],
      ['backup', '백업 관리', actions.backup],
    ];
    if (activeRoom && activeRoom.run?.status !== 'running') available.push(['rename', '세션 이름 변경', actions.rename]);
    return available.filter(([name, , action]) => Object.hasOwn(prompts, name) || typeof action === 'function')
      .map(([name, description, action]) => ({value:'/' + name, description, action}));
  }
  function hide() {
    options = null;
    list.replaceChildren();
    list.hidden = true;
    draft.removeAttribute('aria-activedescendant');
  }
  function replace(start, end, text) {
    draft.setRangeText(text, start, end, 'end');
    hide();
    draft.focus();
    draft.dispatchEvent(new Event('input', {bubbles:true}));
  }
  function choose(index) {
    const item = options?.items[index];
    if (!item) return;
    if (item.action) {
      if (options.browse) hide();
      else replace(options.start, options.end, '');
      item.action();
    } else {
      replace(options.start, options.end, item.value + ' ');
    }
  }
  function highlight(index) {
    options.index = index;
    for (const [i, button] of Array.from(list.children).entries()) {
      button.classList.toggle('is-active', index === i);
      button.setAttribute('aria-selected', String(index === i));
    }
    const selected = list.children[index];
    draft.setAttribute('aria-activedescendant', selected.id);
    selected.scrollIntoView({block:'nearest'});
  }
  function suggest(browse = false) {
    hide();
    if (recipient || (!browse && draft.selectionStart !== draft.selectionEnd)) return;
    const head = draft.value.slice(0, draft.selectionStart);
    const command = (browse ? '/' : head).match(/^\/([^\s/]*)$/u);
    const mention = head.match(/(?:^|\s)@([^\s@]*)$/u);
    if (!command && !mention) return;
    const query = (command || mention)[1].toLowerCase();
    const source = command ? commands() : mentions;
    const items = source.filter(i => (i.value + ' ' + i.description).toLowerCase().includes(query));
    if (!items.length) return;
    let start = command ? 0 : head.lastIndexOf('@');
    let end = draft.selectionStart;
    if (browse) {
      const prefix = slash.exec(draft.value);
      end = prefix && source.some(i => i.value === '/' + prefix[1].toLowerCase()) ? prefix[0].length : 0;
    }
    options = {start, end, items, browse};
    items.forEach((item, index) => {
      const row = node('button', '', 'mention-option');
      row.type = 'button';
      row.id = 'suggestion-' + index;
      row.tabIndex = -1;
      row.setAttribute('role', 'option');
      if (item.id) row.append(node('span', item.mark, 'tiny-mark ' + item.id));
      row.append(node('span', item.id ? '에이전트' : '명령', 'mention-option-kind'),
        node('span', item.value + ' — ' + item.description, 'mention-option-path'));
      row.onmousedown = event => event.preventDefault();
      row.onclick = () => choose(index);
      list.append(row);
    });
    list.hidden = false;
    highlight(0);
  }
  for (const item of mentions) {
    const button = node('button', '', 'mention-chip');
    button.type = 'button';
    button.dataset.agent = item.id;
    button.append(node('span', item.mark, 'tiny-mark ' + item.id), item.description);
    button.onclick = () => {
      close(tools);
      const prefix = /\S$/u.test(draft.value.slice(0, draft.selectionStart)) ? ' ' : '';
      replace(draft.selectionStart, draft.selectionEnd, prefix + item.value + ' ');
    };
    $('mentions').append(button);
  }
  $('composer-tools-trigger').setAttribute('aria-label', '멘션 · 첨부 · 명령 · 세션 전달');
  tools.setAttribute('aria-label', '입력 도구');
  attach.textContent = '이미지·영상 첨부';
  attach.onclick = () => { close(tools); input.click(); };
  $('show-commands').onclick = () => { close(tools); draft.focus(); suggest(true); };
  draft.oninput = event => { fit(); if (!event.isComposing) suggest(); };
  draft.oncompositionend = () => suggest();
  draft.onclick = () => suggest();
  draft.onblur = () => {
    setTimeout(() => {
      if (document.activeElement !== draft && !list.contains(document.activeElement)) hide();
    }, 120);
  };
  draft.onkeydown = event => {
    if (event.isComposing || event.keyCode === 229) return;
    const key = event.key;
    if (options && !event.shiftKey) {
      const {index, items} = options;
      if (key === 'ArrowDown' || key === 'ArrowUp') {
        event.preventDefault();
        return highlight((index + (key === 'ArrowDown' ? 1 : -1) + items.length) % items.length);
      }
      if (key === 'Enter' || key === 'Tab') {
        event.preventDefault();
        return choose(index);
      }
      if (key === 'Escape') {
        event.preventDefault();
        return hide();
      }
      if (['ArrowLeft','ArrowRight','Home','End'].includes(key)) hide();
    }
    if (key === 'Enter' && !event.shiftKey) { event.preventDefault(); composer.requestSubmit(); }
  };

  // Expand only known local commands. Absolute paths, quoted text and mail
  // remain literal. A single submit path covers keyboard and pointer input.
  composer.addEventListener('submit', event => {
    hide();
    close(tools);
    close(menu);
    if (recipient) return;
    queueMicrotask(permissions);
    const prefix = slash.exec(draft.value.trimStart());
    if (!prefix) return;
    const name = prefix[1].toLowerCase();
    const body = draft.value.trimStart().slice(prefix[0].length);
    const action = commands().find(c => c.value === '/' + name)?.action;
    if (action) {
      // Local commands never turn into a provider request, even when pasted
      // together with a search query or another draft.
      event.preventDefault();
      event.stopImmediatePropagation();
      const query = name === 'search' && body.trim() && $('run-search-query');
      draft.value = query ? '' : body;
      fit();
      action();
      if (query) {
        query.value = body.trim().slice(0, query.maxLength);
        query.dispatchEvent(new Event('input', {bubbles:true}));
      }
    } else if (Object.hasOwn(prompts, name)) {
      if (!body.trim()) {
        event.preventDefault();
        event.stopImmediatePropagation();
        $('compose-status').textContent = '/' + name + ' 뒤에 요청 내용을 입력하세요.';
        draft.focus();
        return;
      }
      edit.checked = isolated.checked = false;
      permissions();
      draft.value = prompts[name] + '\n' + body;
      fit();
    }
  }, true);

  function render({room, state, to, files}) {
    if (activeRoom?.id !== room?.id || recipient !== to) {
      hide();
      close(tools);
      close(menu);
    }
    activeRoom = room;
    recipient = to;
    canEdit = state.edits;
    if (to && recipientWrap.parentElement !== target) target.insertBefore(recipientWrap, kindWrap);
    if (!to && recipientWrap.parentElement !== mail) mail.append(recipientWrap);
    mail.hidden = !!to || recipients.hidden;
    kindWrap.hidden = cancelMail.hidden = !to;
    agentWrap.hidden = $('mentions').hidden = $('show-commands').hidden = !!to;
    composer.classList.toggle('native-mail', !!to);
    strip.hidden = !files.length;
    attach.disabled = files.length >= 4;
    permissions();
    fit();
  }
  return {render};
}
