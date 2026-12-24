// GitHub (gh) account menu & room selector controller (strict CSP safe).

export function createGhAccountController({
  $,
  api,
  getRoom,
  isSending,
  isStaticPreview,
  saveRoomSettings,
  endpoint = '/api/gh/accounts',
}) {
  let state = { available: false, accounts: [] };
  // 화면은 실행 중에 매초 다시 그립니다. 내용이 그대로인 목록을 다시 만들면 펼쳐 둔 목록의 초점과 고르던 값이 사라집니다.
  const drawn = new WeakMap();
  function isNew(element, content) {
    const key = JSON.stringify(content);
    if (drawn.get(element) === key) return false;
    drawn.set(element, key);
    return true;
  }

  function ghOptionEntries() {
    const room = getRoom?.();
    const saved = typeof room?.ghAccount === 'string' ? room.ghAccount.trim() : '';
    const list = [...state.accounts];
    if (saved && !list.some(item => item.account === saved)) {
      list.push({ account: saved, host: 'github.com', active: false, missing: true });
    }
    return list;
  }

  function populateGhSelect(select, defaultLabel) {
    if (!select) return;
    const room = getRoom?.();
    const current = typeof room?.ghAccount === 'string' ? room.ghAccount : '';
    // 저장 버튼이 있는 창에서 고르는 중이면 그 값을 둡니다. 나머지 선택은 고르는 대로 저장하므로 늘 세션의 값과 같습니다.
    const value = select.form && select.closest('dialog')?.open ? select.value : current;
    const options = [['', defaultLabel], ...ghOptionEntries().map(item => [item.account, item.active ? `${item.account} (시스템 기본)` : item.missing ? `${item.account} (저장됨)` : item.account])];
    if (isNew(select, options)) {
      select.replaceChildren(...options.map(([account, label]) => {
        const opt = document.createElement('option');
        opt.value = account;
        opt.textContent = label;
        return opt;
      }));
    }
    if (select.value !== value) select.value = value;
  }

  function renderGhAccountMenu() {
    const menu = $('gh-account-menu');
    if (!menu) return;
    const room = getRoom?.();
    const current = typeof room?.ghAccount === 'string' ? room.ghAccount : '';
    const disabled = !room || room.demo || !room.workspace || Boolean(isSending?.());
    const items = [
      { account: '', name: '기본 계정 (시스템 설정)', hint: '터미널에 활성화된 기본 gh 계정을 사용합니다.' },
      ...ghOptionEntries().map(entry => ({
        account: entry.account,
        name: entry.account,
        hint: entry.active ? `${entry.host} · 현재 시스템 기본 계정` : entry.missing ? '이 세션에 지정한 계정 · gh 로그인 목록에 없음' : `${entry.host} · 이 세션의 명령에만 사용`,
      })),
    ];
    if (!isNew(menu, [current, disabled, items])) return;
    const title = document.createElement('p');
    title.className = 'gh-account-menu-title';
    title.setAttribute('aria-hidden', 'true');
    title.textContent = 'GitHub 계정';
    const children = [title];
    for (const entry of items) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'gh-account-menu-item';
      btn.setAttribute('role', 'menuitemradio');
      btn.setAttribute('aria-checked', String(current === entry.account));
      btn.dataset.ghAccount = entry.account;
      btn.disabled = disabled;
      const nameEl = document.createElement('span');
      nameEl.className = 'gh-account-menu-name';
      nameEl.textContent = entry.name;
      const hintEl = document.createElement('span');
      hintEl.className = 'gh-account-menu-hint';
      hintEl.textContent = entry.hint;
      btn.append(nameEl, hintEl);
      btn.addEventListener('click', () => {
        if (btn.disabled) return;
        $('gh-account-menu')?.hidePopover();
        $('composer-gh-account')?.focus();
        if (entry.account !== (getRoom?.()?.ghAccount || '')) {
          saveRoomSettings({ ghAccount: entry.account });
        }
      });
      children.push(btn);
    }
    menu.replaceChildren(...children);
  }

  function renderGhAccountControls() {
    const room = getRoom?.();
    const sending = Boolean(isSending?.());
    const entries = ghOptionEntries();
    const hasWorkspace = Boolean(room && !room.demo && room.workspace);
    const canChoose = hasWorkspace && entries.length > 0;
    const current = hasWorkspace && typeof room?.ghAccount === 'string' ? room.ghAccount : '';

    // 좁은 창에서는 + 목록의 선택이 도구 줄의 단추를 대신합니다.
    for (const [row, choice] of [['team-gh-account-wrap', 'team-gh-account'], ['gh-account-row', 'gh-account-choice']]) {
      const select = $(choice);
      if (!select) continue;
      $(row).hidden = !canChoose;
      populateGhSelect(select, '기본 계정');
      select.disabled = !canChoose || sending;
    }

    const btn = $('composer-gh-account');
    const label = $('composer-gh-account-label');
    if (btn) {
      btn.hidden = !canChoose;
      btn.disabled = !canChoose || sending;
      btn.classList.toggle('is-custom', Boolean(current));
      btn.setAttribute('aria-label', 'GitHub 계정: ' + (current || '기본 계정'));
      if (label) label.textContent = current || 'gh 기본';
    }
    renderGhAccountMenu();
    populateGhSelect($('settings-gh-account'), '기본 계정 (시스템 설정)');
    populateGhSelect($('create-gh-account'), '기본 계정 (시스템 설정)');
  }

  async function loadGhAccounts() {
    if (isStaticPreview?.()) return;
    try {
      const res = await api(endpoint);
      if (res && typeof res === 'object') {
        state = {
          available: Boolean(res.available),
          accounts: Array.isArray(res.accounts) ? res.accounts : [],
        };
        renderGhAccountControls();
      }
    } catch {}
  }

  const ghAccountMenuItems = () => [...($('gh-account-menu')?.querySelectorAll('.gh-account-menu-item') || [])].filter(item => !item.disabled);
  $('gh-account-menu')?.addEventListener('toggle', event => {
    const open = event.newState === 'open';
    $('composer-gh-account')?.setAttribute('aria-expanded', String(open));
    if (open) {
      const items = ghAccountMenuItems();
      (items.find(item => item.getAttribute('aria-checked') === 'true') || items[0])?.focus();
    } else if (document.activeElement === document.body || $('gh-account-menu')?.contains(document.activeElement)) {
      $('composer-gh-account')?.focus();
    }
  });
  $('gh-account-menu')?.addEventListener('keydown', event => {
    const items = ghAccountMenuItems();
    const index = items.indexOf(document.activeElement);
    const next = { ArrowDown: index + 1, ArrowUp: index - 1, Home: 0, End: items.length - 1 }[event.key];
    if (next === undefined || !items.length) return;
    event.preventDefault();
    items[(next + items.length) % items.length].focus();
  });

  return {
    ghOptionEntries,
    populateGhSelect,
    renderGhAccountMenu,
    renderGhAccountControls,
    loadGhAccounts,
  };
}
