// 작성창 이미지 첨부 미리보기·업로드 및 @멘션 자동완성 팝오버 컨트롤러입니다.
import { authUrl } from './api-client.js';
import { formatOutgoingWithCitations } from './citations-ui.js';

// 요청별 명령은 입력에만 남긴다. 다음 메시지나 다른 세션에는 선택 상태가 없다.
const shortcuts = [
  { name: 'plan', description: '실행 전 검토할 계획만 작성' },
  { name: 'discuss', description: '파일을 수정하지 않고 답변' },
  { name: 'team', description: '참여자와 논의하고 협업 실행' },
  { name: 'work', description: '작업 실행 요청' },
];
const consensusCommands = ['consensus', 'review', 'arch', 'redteam'];
const pipelineCommands = ['ship', 'heal-ci'];

// A chat approval may only narrow the current selection. Edited instructions
// must be submitted through the plan editor, which sends the edited text.
export function inlinePlanSelection(plan, displayedId, drafts) {
  if (plan?.status !== 'pending') return undefined;
  const taskIds = [];
  if (plan.id !== displayedId) return { planId: plan.id, taskIds };
  for (const task of plan.tasks || []) {
    const draft = drafts.get(task.id);
    if (!draft?.checked) continue;
    if (draft.instruction !== (task.instruction || '')) return { planId: plan.id, taskIds: [] };
    taskIds.push(task.id);
  }
  return { planId: plan.id, taskIds };
}

export function composerCommands(room, commands = [], taskId, readOnly = false) {
  const shared = taskId ? [] : commands.filter(c => c.builtIn || (!room.demo && room.workspace));
  const available = shortcuts.filter(c => !shared.some(s => s.name === c.name));
  return [...available, ...shared].filter(c =>
    (room.demo || room.workspace || !['work', 'team', 'plan', ...pipelineCommands].includes(c.name)) &&
    (!taskId || c.name === 'discuss' || (!readOnly && c.name === 'work')) &&
    (c.name !== 'plan' || room.plan?.status !== 'pending'));
}

// 검색 팔레트와 + 목록에서 명령을 바꿔도 본문과 절대 경로는 보존한다.
export function commandBodyStart(value, commands) {
  const prefix = /^\/([a-z0-9_-]+)(?:\s+|$)/iu.exec(value);
  if (!prefix) return 0;
  const name = prefix[1].toLowerCase();
  return commands.some(c => c.name === name) || consensusCommands.includes(name) ? prefix[0].length : 0;
}

// 서버가 원래 요청을 제공한 실행에만 허용한다. 답변 본문이나 축약된 실행 요약은 사용하지 않는다.
export function directWorkDraft(room, { busy, taskId, commands = [] } = {}) {
  const source = room?.directWorkDraft;
  const run = room?.run;
  if (!room?.id || !source?.runId || source.runId !== run?.id || run.status !== 'done' || run.requestedMode !== 'auto'
    || !['direct', 'answer'].includes(run.action) || run.awaitingReply || run.computerUse || run.write
    || busy || taskId || room.demo || !room.workspace || room.fullAccess !== true || room.nativeEditable !== true
    || room.computerUse || room.plan?.status === 'pending') return;
  const text = typeof source.text === 'string' && source.text.trim();
  if (!text || text.startsWith('/') || commands.some(c => c.name === 'work' && !c.builtIn)) return;
  const reply = room.messages?.findLast(item => item.runId === run.id && item.coordinator && !item.taskId);
  if (!reply?.id || reply.pending || reply.error || reply.interrupted || reply.computerUse) return;
  return { messageId: reply.id, runId: run.id, roomId: room.id, inline: run.action === 'direct', value: '/work ' + text };
}

// 협업·검증 필요 여부는 서버가 판단한다. 사용자가 직접 입력한 명령만 이번 요청에 한해 우선한다.
export function composerRequest(value, { room, taskId, commands = [], citations = [], override, readOnly } = {}) {
  const raw = value.trim();
  const restricted = taskId && (readOnly || (!room?.demo && !room?.workspace));
  // 사용자가 고른 이어가기 대상과 합의 재실행은 원래 범위를 유지한다.
  if (override) return {
    mode: restricted ? 'discuss' : override, text: formatOutgoingWithCitations(citations, raw),
    allowComputer: !['plan', 'consensus'].includes(override),
  };
  const match = /^\/([a-z0-9_-]+)(?:\s+|$)/iu.exec(raw);
  const name = match?.[1].toLowerCase();
  const shortcut = shortcuts.find(c => c.name === name);
  const noComputer = !taskId && (consensusCommands.includes(name) || pipelineCommands.includes(name));
  const projectCommand = !taskId && room?.workspace && commands.some(c => !c.builtIn && c.name === name);
  const mode = shortcut?.name || 'auto';
  const body = match ? raw.slice(match[0].length) : raw;
  if (shortcut) {
    if (taskId && ['plan', 'team'].includes(mode)) return { error: '공용 채팅에서 이 명령을 사용하세요.' };
    if (mode !== 'discuss' && !room?.demo && !room?.workspace) return { error: '프로젝트 폴더를 먼저 지정하세요.' };
    if (restricted && mode === 'work') return { error: '이 작업은 읽기 전용입니다. 수정하려면 읽기 전용을 해제하세요.' };
    if (mode === 'plan' && room?.plan?.status === 'pending') return { error: '검토 중인 계획을 먼저 확인하세요.' };
    if (!body && !projectCommand) return { error: '/' + name + ' 뒤에 요청 내용을 입력하세요.' };
    // 서버가 본문 첫 단어를 다시 명령으로 해석해 /discuss 또는 /plan을 무시하지 않게 한다.
    const nested = /^\/([a-z0-9_-]+)(?:\s+|$)/iu.exec(body)?.[1].toLowerCase();
    if (nested && (pipelineCommands.includes(nested) || consensusCommands.includes(nested) || shortcuts.some(s => s.name === nested))) {
      return { error: '메시지 하나에 명령 하나만 입력하세요.' };
    }
  }
  // 프로젝트 명령과 /review, /ship 등의 해석은 서버가 담당하므로 인용보다 앞에 둔다.
  const keepPrefix = match && (!shortcut || projectCommand) && !taskId;
  let text = shortcut && !projectCommand ? body : raw;
  if (citations.length) {
    if (keepPrefix) {
      // Only an explicit first option on the command line can request a push.
      const push = name === 'heal-ci' && /^\/\S+[ \t]+--push(?=\s|$)/u.exec(raw);
      const prefix = push ? push[0] : match[0];
      text = prefix.trim() + ' ' + formatOutgoingWithCitations(citations, raw.slice(prefix.length));
    } else {
      text = formatOutgoingWithCitations(citations, text || '첨부한 인용 · 터미널 출력을 확인해 주세요.');
    }
  }
  return {
    mode: restricted ? 'discuss' : mode, text,
    allowComputer: mode !== 'plan' && !noComputer,
    hint: shortcut?.description || '',
  };
}

export function fileToBase64(file) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => {
      const res = String(reader.result || '');
      const comma = res.indexOf(',');
      resolve(comma >= 0 ? res.slice(comma + 1) : res);
    };
    reader.onerror = () => reject(reader.error || new Error('파일을 읽지 못했습니다.'));
    reader.readAsDataURL(file);
  });
}

export function createComposerExtras({
  $, node, button, svgIcon, statusText, openModal, api, route, keepDraft, draftScope,
  closeComposerTools, renderComposer, people, enabledAgentIds, getRoom, getComposerTaskId,
  getCommands = () => [], isTaskReadOnly = () => false, isRunning, isSending, setComposerError, onPinLocation,
}) {
  let pendingAttachments = [];
  let uploadingAttachment = false;
  let mentionState = null;
  let fileListCache = { roomId: '', files: [], fetchedAt: 0 };
  let modalState = { src: '', title: '첨부 이미지', peerImages: [], compare: false, pinMode: false, beforeImg: null, afterImg: null };

  function renderCompareCanvas() {
    const canvas = $('image-compare-canvas');
    const slider = $('image-compare-slider');
    if (!canvas || !slider || !modalState.beforeImg || !modalState.afterImg) return;
    const before = modalState.beforeImg;
    const after = modalState.afterImg;
    const w = Math.max(before.naturalWidth || 0, after.naturalWidth || 0, 640);
    const h = Math.max(before.naturalHeight || 0, after.naturalHeight || 0, 360);
    if (canvas.width !== w || canvas.height !== h) {
      canvas.width = w;
      canvas.height = h;
    }
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.clearRect(0, 0, w, h);
    ctx.drawImage(after, 0, 0, w, h);
    const ratio = Math.max(0, Math.min(100, Number(slider.value) || 50)) / 100;
    const splitX = Math.round(w * ratio);
    ctx.save();
    ctx.beginPath();
    ctx.rect(0, 0, splitX, h);
    ctx.clip();
    ctx.drawImage(before, 0, 0, w, h);
    ctx.restore();
    ctx.fillStyle = '#ffffff';
    ctx.fillRect(Math.max(0, splitX - 1), 0, 3, h);
    ctx.beginPath();
    ctx.arc(splitX, Math.round(h / 2), 14, 0, Math.PI * 2);
    ctx.fillStyle = '#0f172a';
    ctx.fill();
    ctx.lineWidth = 2;
    ctx.strokeStyle = '#ffffff';
    ctx.stroke();
  }

  function syncImageModalUi() {
    const img = $('image-dialog-img');
    const compareWrap = $('image-compare-wrap');
    const compareBtn = $('image-compare-toggle');
    const pinBtn = $('image-pin-toggle');
    const pinHint = $('image-pin-hint');
    const hasPair = modalState.peerImages.length >= 2;
    if (!hasPair) modalState.compare = false;
    if (compareBtn) {
      compareBtn.hidden = !hasPair;
      compareBtn.classList.toggle('is-active', modalState.compare);
      compareBtn.textContent = modalState.compare ? '단일 보기' : '전후 비교';
    }
    if (img) {
      img.hidden = modalState.compare;
      img.classList.toggle('is-pin-target', modalState.pinMode);
    }
    if (compareWrap) compareWrap.hidden = !modalState.compare;
    if (pinBtn) {
      pinBtn.classList.toggle('is-active', modalState.pinMode);
      pinBtn.setAttribute('aria-pressed', String(modalState.pinMode));
    }
    if (pinHint) pinHint.hidden = !modalState.pinMode;
  }

  function loadCompareImages() {
    if (modalState.peerImages.length < 2) return;
    const first = modalState.peerImages[0];
    const last = modalState.peerImages.at(-1);
    const before = new Image();
    const after = new Image();
    let loaded = 0;
    const onLoad = () => {
      loaded += 1;
      if (loaded >= 2) {
        modalState.beforeImg = before;
        modalState.afterImg = after;
        renderCompareCanvas();
      }
    };
    before.onload = onLoad;
    after.onload = onLoad;
    before.src = authUrl(first.url || first.src || '');
    after.src = authUrl(last.url || last.src || '');
  }

  $('image-compare-toggle')?.addEventListener('click', () => {
    if (modalState.peerImages.length < 2) return;
    modalState.compare = !modalState.compare;
    syncImageModalUi();
    if (modalState.compare) loadCompareImages();
  });

  $('image-compare-slider')?.addEventListener('input', () => renderCompareCanvas());

  $('image-pin-toggle')?.addEventListener('click', () => {
    modalState.pinMode = !modalState.pinMode;
    syncImageModalUi();
  });

  function handlePinClick(event) {
    if (!modalState.pinMode) return;
    const rect = event.currentTarget.getBoundingClientRect();
    if (!rect.width || !rect.height) return;
    const xPct = Math.max(0, Math.min(100, Math.round(((event.clientX - rect.left) / rect.width) * 100)));
    const yPct = Math.max(0, Math.min(100, Math.round(((event.clientY - rect.top) / rect.height) * 100)));
    modalState.pinMode = false;
    syncImageModalUi();
    $('image-dialog')?.close();
    onPinLocation?.({ xPct, yPct, title: modalState.title || '스크린샷' });
  }

  $('image-dialog-img')?.addEventListener('click', handlePinClick);
  $('image-compare-canvas')?.addEventListener('click', handlePinClick);

  function openImageModal(src, title, { peerImages = [], compare = false } = {}) {
    const dialog = $('image-dialog');
    const img = $('image-dialog-img');
    if (!dialog || !img || !src) return;
    const peers = Array.isArray(peerImages) ? peerImages.filter(item => item && (item.url || item.src)) : [];
    modalState = {
      src,
      title: title || '첨부 이미지',
      peerImages: peers,
      compare: Boolean(compare && peers.length >= 2),
      pinMode: false,
      beforeImg: null,
      afterImg: null,
    };
    img.src = authUrl(src);
    img.alt = title || '첨부 이미지 미리보기';
    statusText($('image-dialog-title'), title || '첨부 이미지');
    syncImageModalUi();
    openModal(dialog);
    if (modalState.compare) loadCompareImages();
  }

  function renderAttachmentsStrip() {
    const strip = $('composer-attachments');
    const draft = $('draft');
    if (!strip) return;
    const room = getRoom();
    const show = Boolean(room && !room.demo && !getComposerTaskId() && pendingAttachments.length);
    strip.hidden = !show;
    const key = show ? JSON.stringify(pendingAttachments.map(a => a.url)) : '';
    if (draft) draft.required = !show;
    if (strip.dataset.files === key) return;
    strip.dataset.files = key;
    if (!show) {
      strip.replaceChildren();
      return;
    }
    strip.replaceChildren(...pendingAttachments.map((att, index) => {
      const chip = node('div', 'attachment-chip');
      const preview = button('attachment-thumb', undefined, () => openImageModal(att.url, att.name));
      preview.setAttribute('aria-label', att.name + ' 크게 보기');
      const img = document.createElement('img');
      img.src = authUrl(att.url);
      img.alt = att.name;
      preview.append(img);
      const label = node('span', 'attachment-name', att.name);
      label.title = att.name;
      const removeBtn = button('attachment-remove', undefined, () => {
        pendingAttachments = pendingAttachments.filter((_, i) => i !== index);
        renderAttachmentsStrip();
        renderComposer();
      });
      removeBtn.append(svgIcon('close'));
      removeBtn.setAttribute('aria-label', att.name + ' 첨부 제거');
      chip.append(preview, label, removeBtn);
      return chip;
    }));
  }

  async function uploadImageFiles(fileList) {
    const room = getRoom();
    if (!room || room.demo || isRunning() || isSending() || getComposerTaskId()) return;
    const files = [...(fileList || [])].filter(f => f && f.type && f.type.startsWith('image/'));
    if (!files.length) return;
    const roomId = room.id;
    uploadingAttachment = true;
    setComposerError('');
    renderComposer();
    try {
      for (const file of files) {
        if (pendingAttachments.length >= 4) {
          setComposerError('이미지는 한 번에 최대 4개까지 첨부할 수 있습니다.');
          break;
        }
        if (file.size > 6 * 1024 * 1024) {
          setComposerError(`${file.name || '이미지'} 크기가 6MB를 초과합니다.`);
          continue;
        }
        const dataBase64 = await fileToBase64(file);
        const uploaded = await api(route(roomId) + '/attachments', {
          name: file.name || 'screenshot.png',
          mimeType: file.type,
          dataBase64,
        });
        if (getRoom()?.id === roomId) {
          pendingAttachments.push({
            file: uploaded.file,
            name: uploaded.name || file.name || 'image.png',
            mimeType: uploaded.mimeType || file.type,
            url: uploaded.url,
          });
        }
      }
    } catch (error) {
      setComposerError(error.message);
    } finally {
      uploadingAttachment = false;
      renderAttachmentsStrip();
      renderComposer();
    }
  }

  function hideMentionPopover() {
    mentionState = null;
    $('draft').removeAttribute('aria-activedescendant');
    const pop = $('mention-popover');
    if (pop) {
      pop.hidden = true;
      pop.replaceChildren();
    }
  }

  function applyMentionSelection(index) {
    if (!mentionState || !mentionState.items[index]) return false;
    const item = mentionState.items[index];
    const draft = $('draft');
    const value = draft.value;
    const before = value.slice(0, mentionState.start);
    const after = value.slice(mentionState.end);
    const inserted = item.value + ' ';
    draft.value = before + inserted + after;
    const nextPos = before.length + inserted.length;
    const room = getRoom();
    if (room) keepDraft(draftScope(room.id, getComposerTaskId()), draft.value);
    hideMentionPopover();
    draft.focus();
    draft.setSelectionRange(nextPos, nextPos);
    if (item.kind === 'command') draft.dispatchEvent(new Event('input'));
    return true;
  }

  function renderMentionPopover() {
    const pop = $('mention-popover');
    if (!pop || !mentionState || !mentionState.items.length) {
      if (pop) {
        pop.hidden = true;
        pop.replaceChildren();
      }
      return;
    }
    pop.hidden = false;
    pop.replaceChildren(...mentionState.items.map((item, idx) => {
      const active = idx === mentionState.activeIndex;
      const option = button('mention-option' + (active ? ' is-active' : ''), undefined, () => applyMentionSelection(idx));
      option.id = 'suggestion-' + idx;
      option.setAttribute('role', 'option');
      option.setAttribute('aria-selected', String(active));
      if (item.kind === 'agent') {
        const mark = node('span', 'tiny-mark ' + item.id, people[item.id].mark);
        mark.setAttribute('aria-hidden', 'true');
        option.append(mark, node('span', 'mention-option-kind', '에이전트'), node('span', 'mention-option-path', item.value));
      } else if (item.kind === 'command') {
        option.append(node('span', 'mention-option-kind', '명령'), node('span', 'mention-option-path', item.label + (item.meta ? ' — ' + item.meta : '')));
      } else {
        option.append(node('span', 'mention-option-kind', '파일'), node('span', 'mention-option-path', item.label));
      }
      return option;
    }));
    const active = pop.children[mentionState.activeIndex];
    $('draft').setAttribute('aria-activedescendant', active.id);
    active.scrollIntoView({ block: 'nearest' });
  }

  async function refreshMentionPopover({ browse = false } = {}) {
    const draft = $('draft');
    const room = getRoom();
    if (!draft || !room) {
      hideMentionPopover();
      return;
    }
    const pos = draft.selectionStart ?? draft.value.length;
    const headText = draft.value.slice(0, pos);
    const slashMatch = !isRunning() && (browse ? '/' : headText).match(/^\/([^\s/]*)$/);
    if (slashMatch) {
      const qCmd = (slashMatch[1] || '').toLowerCase();
      const taskId = getComposerTaskId();
      const allCmds = composerCommands(room, getCommands(), taskId, isTaskReadOnly(taskId));
      const cmds = allCmds
        .filter(c => !qCmd || c.name.includes(qCmd) || (c.description || '').toLowerCase().includes(qCmd))
        .map(c => ({ kind: 'command', value: '/' + c.name, label: '/' + c.name, meta: c.description || '' }));
      if (!cmds.length) {
        hideMentionPopover();
        return;
      }
      const end = browse ? commandBodyStart(draft.value, allCmds) : pos;
      mentionState = { start: 0, end, query: qCmd, items: cmds, activeIndex: 0 };
      renderMentionPopover();
      return;
    }
    const match = !getComposerTaskId() && headText.match(/(?:^|\s)(@([^\s@]*))$/);
    if (!match) {
      hideMentionPopover();
      return;
    }
    const token = match[1];
    const query = match[2] || '';
    const start = pos - token.length;
    const end = pos;
    const qLower = query.toLowerCase();

    const activeIds = enabledAgentIds();
    const agentItems = activeIds
      .filter(id => !qLower || people[id].name.toLowerCase().includes(qLower) || id.includes(qLower) || people[id].product.toLowerCase().includes(qLower))
      .map(id => ({ kind: 'agent', id, value: '@' + people[id].name, label: '@' + people[id].name, meta: people[id].product }));

    let fileItems = [];
    if (!room.demo && room.workspace) {
      const now = Date.now();
      const roomId = room.id;
      let files = fileListCache.roomId === roomId && now - fileListCache.fetchedAt < 5000 ? fileListCache.files : null;
      if (!files) {
        try {
          const res = await api(route(roomId) + '/files' + (query ? '?q=' + encodeURIComponent(query) : ''));
          if (getRoom()?.id !== roomId) return;
          files = res.files || [];
          if (!query) fileListCache = { roomId, files, fetchedAt: Date.now() };
        } catch {
          files = [];
        }
      } else if (query) {
        files = files.filter(f => f.toLowerCase().includes(qLower));
      }
      fileItems = files.slice(0, 10).map(f => ({ kind: 'file', value: '@' + f, label: f, meta: '파일' }));
    }

    const currentPos = draft.selectionStart ?? draft.value.length;
    if (draft.value.slice(0, currentPos) !== headText) return;
    const items = [...agentItems, ...fileItems].slice(0, 12);
    if (!items.length) {
      hideMentionPopover();
      return;
    }
    mentionState = { start, end, query, items, activeIndex: 0 };
    renderMentionPopover();
  }

  function handleDraftKeydown(event) {
    if (!mentionState || $('mention-popover').hidden || event.isComposing || event.keyCode === 229) return false;
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      mentionState.activeIndex = (mentionState.activeIndex + 1) % mentionState.items.length;
      renderMentionPopover();
      return true;
    }
    if (event.key === 'ArrowUp') {
      event.preventDefault();
      mentionState.activeIndex = (mentionState.activeIndex - 1 + mentionState.items.length) % mentionState.items.length;
      renderMentionPopover();
      return true;
    }
    if (event.key === 'Enter' || event.key === 'Tab') {
      event.preventDefault();
      applyMentionSelection(mentionState.activeIndex);
      return true;
    }
    if (event.key === 'Escape') {
      event.preventDefault();
      hideMentionPopover();
      return true;
    }
    return false;
  }

  $('show-commands')?.addEventListener('click', () => {
    closeComposerTools();
    $('draft').focus();
    refreshMentionPopover({ browse: true });
  });

  $('attach-image-btn')?.addEventListener('click', () => {
    closeComposerTools();
    const room = getRoom();
    if (!room || room.demo || isRunning() || isSending() || uploadingAttachment) return;
    $('attach-file-input')?.click();
  });

  $('attach-file-input')?.addEventListener('change', event => {
    const input = event.currentTarget;
    if (input.files?.length) uploadImageFiles(input.files);
    input.value = '';
  });

  function handleDraftPaste(event) {
    const room = getRoom();
    if (!room || room.demo || getComposerTaskId()) return;
    const items = [...(event.clipboardData?.items || [])];
    const files = items.filter(it => it.kind === 'file' && it.type.startsWith('image/')).map(it => it.getAsFile()).filter(Boolean);
    const direct = files.length ? files : [...(event.clipboardData?.files || [])].filter(f => f.type?.startsWith('image/'));
    if (!direct.length) return;
    event.preventDefault();
    uploadImageFiles(direct);
  }

  $('draft').addEventListener('blur', () => {
    setTimeout(() => {
      if (document.activeElement === $('draft') || document.activeElement?.closest('#mention-popover')) return;
      hideMentionPopover();
    }, 120);
  });

  const composerForm = $('composer');
  if (composerForm) {
    let dragDepth = 0;
    const canDrop = event => {
      const room = getRoom();
      return Boolean(room && !room.demo && !getComposerTaskId() && !isRunning() && !isSending() && event.dataTransfer?.types?.includes('Files'));
    };
    composerForm.addEventListener('dragenter', event => {
      if (!canDrop(event)) return;
      event.preventDefault();
      dragDepth += 1;
      composerForm.classList.add('is-drag-over');
    });
    composerForm.addEventListener('dragover', event => {
      if (!canDrop(event)) return;
      event.preventDefault();
      event.dataTransfer.dropEffect = 'copy';
      composerForm.classList.add('is-drag-over');
    });
    composerForm.addEventListener('dragleave', () => {
      dragDepth = Math.max(0, dragDepth - 1);
      if (!dragDepth) composerForm.classList.remove('is-drag-over');
    });
    composerForm.addEventListener('drop', event => {
      dragDepth = 0;
      composerForm.classList.remove('is-drag-over');
      if (!canDrop(event)) return;
      event.preventDefault();
      uploadImageFiles(event.dataTransfer.files);
    });
  }

  return {
    openImageModal,
    renderAttachmentsStrip,
    uploadImageFiles,
    hideMentionPopover,
    refreshMentionPopover,
    handleDraftKeydown,
    handleDraftPaste,
    isUploading: () => uploadingAttachment,
    getOutgoingAttachments: () => pendingAttachments.map(({ file, name, mimeType }) => ({ file, name, mimeType })),
    clearAttachments: () => {
      pendingAttachments = [];
      renderAttachmentsStrip();
    },
    resetRoom: () => {
      pendingAttachments = [];
      fileListCache = { roomId: '', files: [], fetchedAt: 0 };
      hideMentionPopover();
      renderAttachmentsStrip();
    },
  };
}
