// Selection-quote floating toolbar + outgoing citation & terminal chips (strict CSP safe).

export function normalizeSelectionText(raw, maxLen = 600) {
  const clean = String(raw || '')
    .replace(/\r\n?/gu, '\n')
    .replace(/\n{3,}/gu, '\n\n')
    .trim();
  if (clean.length <= maxLen) return clean;
  return clean.slice(0, Math.max(0, maxLen - 1)).trimEnd() + '…';
}

export function formatOutgoingWithCitations(citations, userText) {
  const list = Array.isArray(citations) ? citations.filter(c => c && typeof c.text === 'string' && c.text.trim()) : [];
  if (!list.length) return String(userText || '');
  const blocks = list.map(item => {
    const text = item.text.trim().replace(/\r\n?/gu, '\n');
    if (item.kind === 'terminal') {
      const cmd = String(item.command || '명령').trim().replace(/[\r\n]+/gu, ' ');
      // A terminal transcript may contain its own Markdown fences.
      const width = (text.match(/`{3,}/gu) || []).reduce((n, run) => Math.max(n, run.length + 1), 3);
      const fence = '`'.repeat(width);
      const exitLabel = Number.isInteger(item.exitCode) ? ` (exit ${item.exitCode})` : '';
      return `[터미널 출력: \`${cmd}\`${exitLabel}]\n${fence}\n${text}\n${fence}`;
    }
    const source = item.source ? ` · ${String(item.source).replace(/[\r\n]+/gu, ' ')}` : '';
    const quoted = text.split('\n').map(line => `> ${line}`).join('\n');
    return `[인용${source}]\n${quoted}`;
  });
  const body = String(userText || '').trim();
  return body ? `${blocks.join('\n\n')}\n\n${body}` : blocks.join('\n\n');
}

export function createCitationsController({
  $,
  node,
  button,
  copyText,
  statusText,
  getRoomId,
  onChipChange,
}) {
  const perRoom = new Map();
  let pendingSelection = null;

  function listFor(roomId = getRoomId?.()) {
    if (!roomId) return [];
    let list = perRoom.get(roomId);
    if (!list) {
      list = [];
      perRoom.set(roomId, list);
    }
    return list;
  }

  function hideQuoteBar() {
    pendingSelection = null;
    const bar = $('selection-quote-bar');
    if (bar) {
      bar.hidden = true;
      bar.replaceChildren();
    }
  }

  function renderChips() {
    const strip = $('composer-citations');
    if (!strip) return;
    const list = listFor();
    strip.hidden = list.length === 0;
    if (!list.length) {
      strip.replaceChildren();
      return;
    }
    strip.replaceChildren(...list.map(item => {
      const chip = node('div', 'citation-chip is-' + (item.kind || 'quote'));
      const prefix = item.kind === 'terminal'
        ? `$ ${item.command || 'cmd'}`
        : `인용 · ${item.source || '응답'}`;
      const snippet = normalizeSelectionText(item.text, 56).replace(/\s+/gu, ' ');
      chip.append(
        node('span', 'citation-chip-kind', prefix),
        node('span', 'citation-chip-preview', snippet),
      );
      chip.title = item.text;
      const remove = button('quiet-button citation-chip-remove', '✕', () => {
        const current = listFor();
        const idx = current.findIndex(entry => entry.id === item.id);
        if (idx >= 0) current.splice(idx, 1);
        renderChips();
        onChipChange?.({ focusDraft: false });
      });
      remove.dataset.press = 'repeat';
      remove.setAttribute('aria-label', `${prefix} 첨부 제거`);
      chip.append(remove);
      return chip;
    }));
  }

  function addCitation({ kind = 'quote', source = '', text = '', command = '', exitCode } = {}) {
    const clean = normalizeSelectionText(text, kind === 'terminal' ? 1800 : 600);
    if (!clean) return null;
    const list = listFor();
    if (list.length >= 6) list.shift();
    const item = {
      id: `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
      kind,
      source,
      text: clean,
      command,
      exitCode,
    };
    list.push(item);
    renderChips();
    return item;
  }

  function renderQuoteBar() {
    const bar = $('selection-quote-bar');
    if (!bar) return;
    if (!pendingSelection) {
      bar.hidden = true;
      bar.replaceChildren();
      return;
    }
    const { source, text } = pendingSelection;
    bar.hidden = false;
    const askBtn = button('primary citation-ask-btn', '인용해서 묻기', () => {
      addCitation({ kind: 'quote', source, text });
      try { window.getSelection()?.removeAllRanges(); } catch {}
      hideQuoteBar();
      onChipChange?.({ focusDraft: true });
    });
    const copyBtn = button('quiet-button', '선택 복사', async () => {
      const ok = await copyText(text);
      statusText(copyBtn, ok ? '복사됨 ✓' : '실패');
      setTimeout(() => statusText(copyBtn, '선택 복사'), 1200);
    });
    const closeBtn = button('quiet-button', '닫기', hideQuoteBar);
    bar.replaceChildren(
      node('span', 'selection-quote-label', `${source || '대화'} 선택됨:`),
      node('span', 'selection-quote-preview', `"${normalizeSelectionText(text, 90).replace(/\s+/gu, ' ')}"`),
      askBtn,
      copyBtn,
      closeBtn,
    );
  }

  function inspectSelection() {
    const messagesEl = $('messages');
    const sel = window.getSelection?.();
    if (!messagesEl || !sel || sel.isCollapsed) {
      if (pendingSelection) hideQuoteBar();
      return;
    }
    const raw = sel.toString().trim();
    if (raw.length < 4) {
      if (pendingSelection) hideQuoteBar();
      return;
    }
    const anchorEl = sel.anchorNode?.nodeType === 1 ? sel.anchorNode : sel.anchorNode?.parentElement;
    const msgEl = anchorEl?.closest?.('.message');
    if (!msgEl || !messagesEl.contains(msgEl)) {
      if (pendingSelection) hideQuoteBar();
      return;
    }
    const authorEl = msgEl.querySelector('.message-author, .author-name, strong');
    const source = authorEl?.textContent?.trim() || '에이전트';
    pendingSelection = { source, text: normalizeSelectionText(raw, 600) };
    renderQuoteBar();
  }

  if (typeof document !== 'undefined') {
    document.addEventListener('mouseup', () => setTimeout(inspectSelection, 10));
    document.addEventListener('keyup', () => setTimeout(inspectSelection, 10));
  }

  return {
    addCitation,
    getCitations: roomId => [...listFor(roomId)],
    clearCitations(roomId) {
      listFor(roomId).length = 0;
      renderChips();
    },
    renderChips,
    hideQuoteBar,
  };
}
