// 작성창 이미지 첨부 미리보기·업로드 및 @멘션 자동완성 팝오버 컨트롤러입니다.

function fileToBase64(file) {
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
  getCommands = () => [], isRunning, isSending, setComposerError,
}) {
  let pendingAttachments = [];
  let uploadingAttachment = false;
  let mentionState = null;
  let fileListCache = { roomId: '', files: [], fetchedAt: 0 };

  function openImageModal(src, title) {
    const dialog = $('image-dialog');
    const img = $('image-dialog-img');
    if (!dialog || !img || !src) return;
    img.src = src;
    img.alt = title || '첨부 이미지 미리보기';
    statusText($('image-dialog-title'), title || '첨부 이미지');
    openModal(dialog);
  }

  function renderAttachmentsStrip() {
    const strip = $('composer-attachments');
    const draft = $('draft');
    if (!strip) return;
    const room = getRoom();
    const show = Boolean(room && !room.demo && !getComposerTaskId() && pendingAttachments.length);
    strip.hidden = !show;
    if (draft) draft.required = !show;
    if (!show) {
      strip.replaceChildren();
      return;
    }
    strip.replaceChildren(...pendingAttachments.map((att, index) => {
      const chip = node('div', 'attachment-chip');
      const preview = button('attachment-thumb', undefined, () => openImageModal(att.url, att.name));
      preview.setAttribute('aria-label', att.name + ' 크게 보기');
      const img = document.createElement('img');
      img.src = att.url;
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
  }

  async function refreshMentionPopover() {
    const draft = $('draft');
    const room = getRoom();
    if (!draft || !room || getComposerTaskId()) {
      hideMentionPopover();
      return;
    }
    const pos = draft.selectionStart ?? draft.value.length;
    const headText = draft.value.slice(0, pos);
    const slashMatch = headText.match(/^\/([^\s/]*)$/);
    if (slashMatch) {
      const qCmd = (slashMatch[1] || '').toLowerCase();
      const allCmds = getCommands() || [];
      const cmds = allCmds
        .filter(c => c.builtIn || (!room.demo && room.workspace))
        .filter(c => !qCmd || c.name.includes(qCmd) || (c.description || '').toLowerCase().includes(qCmd))
        .slice(0, 10)
        .map(c => ({ kind: 'command', value: '/' + c.name, label: '/' + c.name, meta: c.description || '' }));
      if (!cmds.length) {
        hideMentionPopover();
        return;
      }
      mentionState = { start: 0, end: pos, query: qCmd, items: cmds, activeIndex: 0 };
      renderMentionPopover();
      return;
    }
    const match = headText.match(/(?:^|\s)(@([^\s@]*))$/);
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
      if (document.activeElement?.closest('#mention-popover')) return;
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
