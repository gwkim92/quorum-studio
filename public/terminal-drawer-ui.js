// Bottom integrated workspace terminal drawer (Cmd+J) with attach-to-chat (strict CSP safe).

export function createTerminalDrawerController({
  $,
  node,
  button,
  api,
  route,
  getRoom,
  onAttachOutput,
  onToggleState,
}) {
  const drawer = $('terminal-drawer');
  const outputEl = $('terminal-output');
  const form = $('terminal-form');
  const input = $('terminal-input');
  const clearBtn = $('terminal-clear');
  const closeBtn = $('terminal-close');

  const logsByRoom = new Map();
  const cmdHistory = [];
  let historyIdx = -1;
  let openState = false;
  let runningCmd = false;

  function entriesFor(roomId = getRoom?.()?.id) {
    if (!roomId) return [];
    let list = logsByRoom.get(roomId);
    if (!list) {
      list = [];
      logsByRoom.set(roomId, list);
    }
    return list;
  }

  function render() {
    if (!drawer) return;
    const room = getRoom?.();
    const usable = Boolean(room && !room.demo && room.workspace);
    drawer.hidden = !(openState && usable);
    if (drawer.hidden) return;

    const list = entriesFor(room.id);
    if (!list.length) {
      outputEl.replaceChildren(
        node('p', 'field-hint terminal-empty', `${room.workspace} 에서 명령을 실행하고 결과를 바로 채팅에 첨부할 수 있습니다.`),
      );
      return;
    }

    outputEl.replaceChildren(...list.map(entry => {
      const card = node('article', 'terminal-entry' + (entry.exitCode !== 0 ? ' is-error' : ''));
      const head = node('div', 'terminal-entry-head');
      head.append(
        node('code', 'terminal-entry-cmd', '$ ' + entry.command),
        node('span', 'terminal-entry-exit ' + (entry.exitCode === 0 ? 'is-ok' : 'is-err'), `exit ${entry.exitCode}`),
        node('span', 'terminal-entry-dur', `${entry.durationMs}ms`),
      );
      const text = [entry.stdout, entry.stderr].filter(Boolean).join(entry.stdout && entry.stderr ? '\n' : '').trim();
      const attachBtn = button('quiet-button terminal-attach-btn', '채팅에 첨부', () => {
        onAttachOutput?.({
          command: entry.command,
          exitCode: entry.exitCode,
          output: text || `(exit ${entry.exitCode}, 출력 없음)`,
        });
      });
      head.append(attachBtn);
      card.append(head);
      if (text) {
        const pre = node('pre', 'terminal-entry-body', text.slice(-8000));
        card.append(pre);
      }
      return card;
    }));
    outputEl.scrollTop = outputEl.scrollHeight;
  }

  async function runCommand(commandText) {
    const room = getRoom?.();
    const cmd = String(commandText || '').trim();
    if (!cmd || runningCmd || !room || room.demo || !room.workspace) return;
    if (cmdHistory.at(-1) !== cmd) cmdHistory.push(cmd);
    historyIdx = cmdHistory.length;
    runningCmd = true;
    const submitBtn = form?.querySelector('[type="submit"]');
    if (submitBtn) submitBtn.disabled = true;
    try {
      const res = await api(route(room.id) + '/terminal', { command: cmd });
      entriesFor(room.id).push(res);
      if (entriesFor(room.id).length > 30) entriesFor(room.id).shift();
      if (input) input.value = '';
    } catch (error) {
      entriesFor(room.id).push({
        command: cmd,
        exitCode: error.status || 1,
        stdout: '',
        stderr: error.message || '명령 실행 실패',
        durationMs: 0,
      });
    } finally {
      runningCmd = false;
      if (submitBtn) submitBtn.disabled = false;
      render();
      input?.focus();
    }
  }

  function setOpen(next) {
    const room = getRoom?.();
    if (next && (!room || room.demo || !room.workspace)) {
      openState = false;
    } else {
      openState = Boolean(next);
    }
    render();
    if (openState && !drawer?.hidden) input?.focus();
    onToggleState?.(openState);
  }

  form?.addEventListener('submit', event => {
    event.preventDefault();
    runCommand(input?.value);
  });

  input?.addEventListener('keydown', event => {
    if (event.key === 'ArrowUp' && cmdHistory.length) {
      event.preventDefault();
      historyIdx = Math.max(0, historyIdx - 1);
      input.value = cmdHistory[historyIdx] || '';
    } else if (event.key === 'ArrowDown' && cmdHistory.length) {
      event.preventDefault();
      historyIdx = Math.min(cmdHistory.length, historyIdx + 1);
      input.value = historyIdx >= cmdHistory.length ? '' : (cmdHistory[historyIdx] || '');
    }
  });

  drawer?.addEventListener('click', event => {
    const presetBtn = event.target.closest?.('[data-term-cmd]');
    if (presetBtn) {
      const cmd = presetBtn.dataset.termCmd;
      if (input) input.value = cmd;
      runCommand(cmd);
    }
  });

  clearBtn?.addEventListener('click', () => {
    entriesFor().length = 0;
    render();
  });

  closeBtn?.addEventListener('click', () => setOpen(false));

  return {
    open: () => setOpen(true),
    close: () => setOpen(false),
    toggle: () => setOpen(!openState),
    isOpen: () => openState && !drawer?.hidden,
    sync: render,
    runCommand,
  };
}
