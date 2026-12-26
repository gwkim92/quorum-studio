// Account action & OAuth polling helpers extracted from app.js (strict CSP safe).

// 확인이 늦어진 연결을 화면이 스스로 다시 묻는 간격입니다. 앞의 답을 받은 때부터 셉니다.
const lateWaits = [6000, 15_000, 40_000];
const isLate = links => links.some(link => link.late || link.profiles?.some(profile => profile.late));

// 늦은 줄이 있는 동안 조용히 다시 묻고, 마지막까지 늦으면 그만둡니다. 화면이 새로 물으면(stop·start) 처음부터 다시 셉니다.
export function createLateCheck({ getLinks, isAway, read, show }) {
  let timer = 0, tries = 0, round = 0, waiting = false, details = false;
  const plan = () => { timer = setTimeout(ask, lateWaits[tries]); };
  function stop() {
    clearTimeout(timer);
    round += 1;
    tries = 0;
    waiting = false;
  }
  async function ask() {
    waiting = isAway();
    if (waiting) return;
    const mine = round;
    const next = await read(details).catch(() => null);
    if (mine !== round) return;
    // 묻는 사이에 연결이 끊겼으면 센 것으로 치지 않습니다.
    waiting = !next && isAway();
    if (waiting) return;
    tries += 1;
    if (isLate(next || getLinks()) && tries < lateWaits.length) plan();
    show(next);
  }
  return {
    stop,
    start(withDetails) {
      stop();
      details = withDetails;
      if (isLate(getLinks())) plan();
    },
    // 숨겨 둔 화면이 다시 보입니다. 그사이 물을 때가 지났으면 바로 묻습니다.
    wake() { if (waiting) ask(); },
    gaveUp: () => tries >= lateWaits.length,
  };
}

// 조용히 다시 그릴 때 줄마다 달라진 조각만 바꿔 끼웁니다. 그대로인 조각과 글을 쓰고 있는 칸은 건드리지 않습니다.
export function updateRows(list, rows) {
  const held = list.contains(document.activeElement) ? document.activeElement : null;
  const at = [...list.children].findIndex(row => row.contains(held));
  const writing = held?.matches('input, select, textarea') ? held : null;
  const sameKind = (part, next) => part.className === next.className && part.dataset.agent === next.dataset.agent;
  const stays = (part, next) => part.isEqualNode(next) || (writing && part.contains(writing) && sameKind(part, next));
  rows.forEach((next, index) => {
    const row = list.children[index];
    let place = row.firstElementChild;
    const drop = () => { const gone = place; place = place.nextElementSibling; gone.remove(); };
    for (const part of [...next.children]) {
      let same = place;
      while (same && !stays(same, part)) same = same.nextElementSibling;
      if (!same) { row.insertBefore(part, place); continue; }
      while (place !== same) drop();
      place = place.nextElementSibling;
    }
    while (place) drop();
  });
  if (!held || held.isConnected) return;
  // 초점이 있던 단추가 새로 그려졌으면 같은 줄의 같은 단추로 옮깁니다.
  const nameOf = item => item.dataset.focusKey || item.getAttribute('aria-label') || item.textContent;
  const seen = [...list.children[at].querySelectorAll('summary, button, a, input, select, textarea')].filter(item => !item.disabled && item.checkVisibility());
  (seen.find(item => item.tagName === held.tagName && nameOf(item) === nameOf(held)) || seen[0])?.focus({ preventScroll: true });
}

export function createAccountController({
  $,
  people,
  getLinks,
  accountState,
  loginLive,
  isChecking,
  setAccountFocus,
  renderEngineStrip,
  refreshConnections,
  renderConnections,
  showAppToast,
  byId,
  node,
  button,
  api,
  t,
}) {
  const loginPollTimers = new Map();

  function focusKey(element, key) {
    element.dataset.focusKey = key;
    return element;
  }

  const withObject = name => name + (/[가-힣]$/u.test(name) && (name.at(-1).charCodeAt(0) - 0xac00) % 28 ? '을' : '를');
  const variableSubject = names => names.join(', ') + (/TOKEN$/u.test(names.at(-1)) ? '이' : '가');

  function profileStatus(profile, link) {
    if (link?.installed === false) return ['unknown', 'CLI 설치 필요'];
    if (profile.loggedIn === true) return ['ok', '로그인됨'];
    if (profile.late) return ['unknown', isChecking() ? '확인 중' : t('account.late')];
    if (profile.loggedIn === false) return ['warn', '로그인 필요'];
    if (profile.loggedIn === null && !isChecking()) return ['unknown', '로그인 확인 못 함'];
    return ['unknown', '확인 중'];
  }

  const wasOpen = key => Boolean($('connection-list').querySelector(`details[data-agent="${key}"]`)?.open);

  // 로그인 방법을 접어 둡니다. 펼쳤으면 다시 그려도 펼친 채로 둡니다.
  function reconnectBox(key, build, open = false) {
    const box = node('details', 'connection-details');
    box.dataset.agent = key;
    box.open = open || wasOpen(key);
    box.append(node('summary', 'disclosure', t('account.reconnect')));
    if (box.open) box.append(build());
    box.addEventListener('toggle', () => {
      if (box.open && box.children.length === 1) box.append(build());
    });
    return box;
  }

  const liveKey = (id, profileId) => `${id}:${profileId || 'default'}`;
  const antigravityKey = liveKey('anti');
  const antigravityPath = '/api/accounts/anti/login';

  async function updateAntigravityLogin(action = '', code = '') {
    const live = loginLive[antigravityKey] ||= {};
    if (live.busy) return;
    clearTimeout(live.timer);
    const request = live.request = (live.request || 0) + 1;
    const polling = action === 'status';
    if (!polling) {
      live.busy = true;
      live.error = '';
      if (!action) Object.assign(live, { status: 'pending', url: '', submitted: false, draft: '' });
      if (action === 'code') live.draft = '';
      renderConnections();
    }
    let changed = !polling;
    try {
      const result = await api(antigravityPath + (action ? '/' + action : ''), {
        ...(live.sessionId && { sessionId: live.sessionId }),
        ...(action === 'code' && { code }),
      });
      if (request !== live.request) return;
      changed ||= live.status !== result.status || live.url !== result.url || live.submitted !== result.submitted;
      if (result.url && !live.url) setAccountFocus('antigravity-google-link');
      Object.assign(live, result);
      if (live.status === 'done') {
        await refreshConnections(true, false, { agent: 'anti' });
        showAppToast({ kind: 'done', title: people.anti.product, body: t('account.loginDone', { agent: people.anti.product }) });
      }
    } catch (error) {
      if (request !== live.request) return;
      live.error = error.message;
      if (polling || error.status === 404 || !action) live.status = 'error';
      changed = true;
    } finally {
      if (request === live.request) {
        live.busy = false;
        if (live.status === 'pending') live.timer = setTimeout(() => updateAntigravityLogin('status'), 1500);
        else live.draft = '';
        if (changed) renderConnections();
      }
    }
  }

  function clearAntigravityDraft() {
    const live = loginLive[antigravityKey];
    if (live) live.draft = '';
    const input = $('connection-dialog')?.querySelector('[data-focus-key="antigravity-code"]');
    if (input) input.value = '';
    for (const job of Object.values(loginLive)) job.draft = '';
    $('connection-dialog')?.querySelectorAll('input[data-login-code]').forEach(field => { field.value = ''; });
  }

  function renderAntigravityLogin(local) {
    const box = node('div', 'account-login');
    if (!local) {
      box.append(node('p', 'field-hint', t('account.antigravityLocal')));
      return box;
    }
    const live = loginLive[antigravityKey] || {};
    const pending = live.status === 'pending';
    const hasCodeField = pending && live.url && !live.submitted;
    const cancel = () => {
      const item = button('secondary', t('account.antigravityCancel'), () => updateAntigravityLogin('cancel'));
      item.disabled = live.busy;
      return item;
    };
    if (!pending) {
      const actions = node('div', 'account-actions');
      actions.append(button('secondary', t('account.antigravityStart'), () => updateAntigravityLogin()));
      box.append(actions);
    }
    const message = live.error || (hasCodeField ? t('account.antigravityInstructions') : {
      pending: live.submitted ? t('account.antigravityVerifying') : t('account.openingLogin'),
      expired: t('account.antigravityExpired'),
      error: t('account.antigravityError'),
    }[live.status]);
    if (message) {
      const error = live.error || ['expired', 'error'].includes(live.status);
      const status = node('p', 'account-login-live' + (error ? ' is-error' : ''), message);
      status.setAttribute('role', error ? 'alert' : 'status');
      box.append(status);
    }
    if (hasCodeField) {
      const google = node('a', 'connection-link', t('account.antigravityOpenGoogle'));
      google.href = live.url;
      google.target = '_blank';
      google.rel = 'noopener noreferrer';
      box.append(focusKey(google, 'antigravity-google-link'));
      const form = node('form', 'account-form');
      const label = node('label', 'field', t('account.antigravityCode'));
      const input = node('input');
      input.type = 'password';
      input.autocomplete = 'off';
      input.spellcheck = false;
      input.maxLength = 1024;
      input.required = true;
      input.disabled = live.busy;
      input.value = live.draft || '';
      input.addEventListener('input', () => { live.draft = input.value; });
      label.append(focusKey(input, 'antigravity-code'));
      const actions = node('div', 'account-actions');
      const submit = node('button', 'primary', t('account.antigravitySubmit'));
      submit.type = 'submit';
      submit.disabled = live.busy;
      actions.append(submit, cancel());
      form.append(label, actions);
      form.addEventListener('submit', event => {
        event.preventDefault();
        updateAntigravityLogin('code', input.value);
      });
      box.append(form);
    } else if (pending && live.sessionId) {
      const actions = node('div', 'account-actions');
      actions.append(cancel());
      box.append(actions);
    }
    return box;
  }

  function stopLoginPolling(key) {
    if (!key) {
      for (const timer of loginPollTimers.values()) clearTimeout(timer);
      loginPollTimers.clear();
      return;
    }
    clearTimeout(loginPollTimers.get(key));
    loginPollTimers.delete(key);
  }

  function resumeLoginPolling() {
    for (const [key, live] of Object.entries(loginLive)) {
      if (key === antigravityKey || live.status !== 'pending' || loginPollTimers.has(key)) continue;
      pollOneClickLogin(...key.split(':'));
    }
  }

  async function pollOneClickLogin(id, profileId = 'default', attempt = 0) {
    const key = liveKey(id, profileId);
    stopLoginPolling(key);
    if (!$('connection-dialog')?.open) return;
    const live = loginLive[key];
    if (attempt >= 90) {
      Object.assign(live, { status: 'error', url: '', acceptsCode: false, message: t('account.loginTimeout') });
      renderConnections();
      return;
    }
    const timer = setTimeout(async () => {
      loginPollTimers.delete(key);
      if (loginLive[key] !== live || live?.status !== 'pending') return;
      if (live.sessionId) {
        if (!live.busy) await updateBrowserLogin(id, profileId, 'status');
        if (loginLive[key]?.status === 'pending') pollOneClickLogin(id, profileId, attempt + 1);
        return;
      }
      await refreshConnections(true, true, { agent: id });
      const link = byId(getLinks(), id);
      const target = (link?.profiles || []).find(profile => profile.id === profileId);
      const loggedIn = target ? target.loggedIn === true : link?.loggedIn === true;
      if (loggedIn) {
        loginLive[key] = { status: 'done', url: '', message: t('account.loginDone', { agent: people[id]?.name || id }) };
        showAppToast({ kind: 'done', title: people[id]?.name || id, body: t('account.loginDone', { agent: people[id]?.name || id }) });
        renderConnections();
        return;
      }
      if ($('connection-dialog')?.open && loginLive[key]?.status === 'pending') {
        pollOneClickLogin(id, profileId, attempt + 1);
      }
    }, 2500);
    loginPollTimers.set(key, timer);
  }

  async function updateBrowserLogin(id, profileId, action, code) {
    const key = liveKey(id, profileId);
    const live = loginLive[key];
    if (!live?.sessionId || live.busy) return;
    const isPoll = action === 'status';
    const request = live.request = (live.request || 0) + 1;
    if (!isPoll) {
      live.busy = true;
      live.draft = '';
      renderConnections();
    }
    let changed = !isPoll;
    try {
      const result = await api(`/api/accounts/${id}/login/${action}`, {
        profileId, sessionId: live.sessionId, ...(action === 'code' && { code }),
      });
      if (live.request !== request) return;
      changed ||= result.status !== live.status || result.url !== live.url || result.acceptsCode !== live.acceptsCode
        || result.deviceCode !== live.deviceCode;
      Object.assign(live, result);
      if (result.status !== 'pending') {
        live.draft = '';
        live.url = '';
        if (result.status === 'done') {
          await refreshConnections(true, true, { agent: id });
          const link = byId(getLinks(), id);
          const profile = link?.profiles?.find(item => item.id === profileId);
          if ((profile?.loggedIn ?? link?.loggedIn) === true && !link?.connectionIssue) {
            showAppToast({ kind: 'done', title: people[id]?.name || id, body: t('account.loginDone', { agent: people[id]?.name || id }) });
          }
        }
      }
    } catch (error) {
      if (live.request !== request) return;
      live.message = error.message;
      if (isPoll || error.status === 404) Object.assign(live, { status: 'error', url: '', acceptsCode: false, draft: '' });
      changed = true;
    } finally {
      if (live.request === request) {
        live.busy = false;
        if (changed) renderConnections();
      }
    }
  }

  async function startOneClickLogin(id, profile, deviceAuth = false) {
    const profileId = profile?.id || 'default';
    const key = liveKey(id, profileId);
    loginLive[key] = { status: 'pending', url: '', message: t('account.openingLogin') };
    renderConnections();
    try {
      const res = await api(`/api/accounts/${encodeURIComponent(id)}/login`, { profileId, ...(deviceAuth && { deviceAuth }) });
      loginLive[key] = {
        ...res,
        status: res.status || 'pending',
        url: res.status === 'pending' ? res.url || '' : '',
        message: res.message || t('account.loginPending'),
      };
      renderConnections();
      if (res.status === 'done') {
        await refreshConnections(true, true, { agent: id });
      } else if (loginLive[key].status === 'pending') {
        pollOneClickLogin(id, profileId, 0);
      }
    } catch (error) {
      loginLive[key] = { status: 'error', url: '', message: error.message };
      renderConnections();
    }
  }

  function applyAccountView(id, view) {
    const link = byId(getLinks(), id);
    if (!link || !view?.profiles) return;
    const prevById = new Map((link.profiles || []).map(profile => [profile.id, profile]));
    const switched = link.profile?.id !== view.active;
    link.profiles = view.profiles.map(profile => {
      const prev = prevById.get(profile.id);
      return {
        ...profile,
        ...(prev?.loggedIn !== undefined && { loggedIn: prev.loggedIn }),
        ...(prev?.late && { late: true }),
        ...(prev?.plan && { plan: prev.plan }),
        ...(prev?.email && { email: prev.email }),
      };
    });
    const current = link.profiles.find(profile => profile.active);
    link.profile = current ? { id: current.id, name: current.name } : link.profile;
    if (switched) {
      if (typeof current?.loggedIn === 'boolean') link.loggedIn = current.loggedIn;
      link.late = current?.late;
      if (current?.email || current?.plan) {
        link.account = {
          ...(link.account || {}),
          ...(current.email && { email: current.email }),
          ...(current.plan && { plan: current.plan }),
        };
      } else {
        delete link.account;
      }
      delete link.quota;
    }
    renderEngineStrip();
    renderConnections();
  }

  async function accountAction(id, path, data, done) {
    const ui = accountState(id);
    ui.busy = true;
    ui.error = '';
    ui.message = '';
    renderConnections();
    try {
      const result = await api('/api/accounts/' + encodeURIComponent(id) + path, data);
      done?.(result);
      ui.busy = false;
      applyAccountView(id, result.accounts?.[id]);
      await refreshConnections(true, true, { agent: id });
    } catch (error) {
      ui.error = error.message;
      setAccountFocus('error-' + id);
    } finally {
      ui.busy = false;
      renderConnections();
    }
  }

  function switchProfile(id, profile, force = false) {
    const ui = accountState(id);
    if (!force && profile.loggedIn === false) {
      ui.mode = 'login:' + profile.id;
      ui.message = '';
      ui.error = '';
      setAccountFocus('confirm-' + id + '-' + profile.id);
      renderConnections();
      return;
    }
    accountAction(id, '/activate', { profileId: profile.id }, () => {
      ui.mode = '';
      ui.message = `‘${profile.name}’ 계정으로 바꿨습니다. 이 계정에서는 에이전트가 대화를 새로 시작하고, 원래 계정으로 돌아오면 하던 대화를 이어 갑니다.`;
      setAccountFocus('message-' + id);
    });
  }

  function accountForm(id, { label, submitText, fields, onSubmit }) {
    const ui = accountState(id);
    const form = node('form', 'account-form');
    form.setAttribute('aria-label', label);
    for (const field of fields) form.append(field);
    const actions = node('div', 'account-form-actions');
    const cancel = button('secondary', '취소', () => {
      ui.mode = '';
      ui.error = '';
      setAccountFocus('manage-' + id);
      renderConnections();
    });
    const submit = node('button', 'primary', submitText);
    submit.type = 'submit';
    submit.disabled = ui.busy;
    actions.append(cancel, submit);
    form.append(actions);
    form.addEventListener('submit', event => {
      event.preventDefault();
      onSubmit();
    });
    form.addEventListener('keydown', event => {
      if (event.key !== 'Escape') return;
      event.preventDefault();
      event.stopPropagation();
      cancel.click();
    });
    return form;
  }

  function textField(text, { key, value, maxLength, placeholder, optional, onInput, required }) {
    const label = node('label', 'field');
    label.append(text);
    if (optional) label.append(node('span', 'optional', '선택'));
    const input = node('input');
    input.type = 'text';
    input.value = value;
    input.maxLength = maxLength;
    input.spellcheck = false;
    if (placeholder) input.placeholder = placeholder;
    if (required) input.required = true;
    input.addEventListener('input', () => onInput(input.value));
    label.append(focusKey(input, key));
    return label;
  }

  function renderLoginLiveBox(id, profileId = 'default') {
    const live = loginLive[liveKey(id, profileId)];
    if (!live?.message) return null;
    const box = node('div', 'account-login-live' + (live.status === 'error' ? ' is-error' : ''));
    box.setAttribute('role', 'status');
    box.append(node('span', '', live.message));
    if (live.url) {
      const link = node('a', 'connection-link', t('account.loginOpenLink'));
      link.href = live.url;
      link.target = '_blank';
      link.rel = 'noreferrer';
      box.append(link);
    }
    if (live.status === 'pending' && live.deviceCode) {
      box.append(node('code', '', live.deviceCode));
    }
    if (live.status === 'pending' && live.sessionId) {
      const cancel = button('secondary', t('account.antigravityCancel'), () => updateBrowserLogin(id, profileId, 'cancel'));
      cancel.disabled = live.busy;
      const actions = node('div', 'account-actions');
      actions.append(cancel);
      if (live.acceptsCode) {
        const form = node('form', 'account-form');
        const label = node('label', 'field', t('account.claudeCode'));
        const input = node('input');
        input.type = 'password';
        input.autocomplete = 'off';
        input.spellcheck = false;
        input.maxLength = 2048;
        input.required = true;
        input.disabled = live.busy;
        input.value = live.draft || '';
        input.dataset.loginCode = '';
        input.addEventListener('input', () => { live.draft = input.value; });
        label.append(focusKey(input, 'auth-code-' + liveKey(id, profileId)));
        const submit = node('button', 'primary', t('account.antigravitySubmit'));
        submit.type = 'submit';
        submit.disabled = live.busy;
        actions.prepend(submit);
        form.append(label, actions);
        form.addEventListener('submit', event => {
          event.preventDefault();
          updateBrowserLogin(id, profileId, 'code', input.value);
        });
        box.append(form);
      } else {
        box.append(actions);
      }
    }
    return box;
  }

  // 새 버전이 나온 CLI를 그 자리에서 업데이트합니다. 어느 버전을 설치할지는 Mac의 Quorum이 정하므로 보내지 않습니다.
  async function updateCli(id) {
    const ui = accountState(id);
    const link = byId(getLinks(), id);
    if (ui.updating || !link?.update) return;
    // 설치하는 동안 연결을 다시 읽어도 진행 안내가 사라지지 않게 따로 둡니다.
    ui.updating = { version: link.update.version, current: link.version };
    ui.updated = '';
    ui.updateError = '';
    renderConnections();
    let next = '';
    try {
      const result = await api('/api/accounts/' + id + '/update', {});
      await refreshConnections(true, true, { agent: id });
      ui.updated = result.version;
      next = 'updated-' + id;
    } catch (error) {
      ui.updateError = error.message;
      next = 'update-' + id;
    } finally {
      ui.updating = null;
      // 기다리는 동안 다른 곳을 보고 있으면 초점을 빼앗지 않습니다.
      const at = document.activeElement;
      if (!at?.matches('button, a, input, select, textarea, summary') || $('connection-list').contains(at)) setAccountFocus(next);
      renderConnections();
    }
  }

  function renderCliUpdate(id, link, remote) {
    const ui = accountState(id);
    const product = people[id].product;
    const offer = ui.updating || (link?.update && { version: link.update.version, current: link.version });
    if (!offer) {
      if (!ui.updated) return null;
      const done = focusKey(node('p', 'account-message', t('account.updated', { product, version: ui.updated })), 'updated-' + id);
      done.setAttribute('role', 'status');
      done.tabIndex = -1;
      return done;
    }
    const box = node('div', 'account-update');
    const text = focusKey(node('p', 'account-message', t('account.updateReady', { product, ...offer })), 'update-' + id);
    text.tabIndex = -1;
    box.append(text, node('p', 'field-hint', t(remote ? 'account.updateLocal' : 'account.updateTerminal', { command: id })));
    if (remote) return box;
    const actions = node('div', 'account-actions');
    const update = button('secondary', t(ui.updating ? 'account.updating' : 'account.update'), () => updateCli(id));
    update.disabled = Boolean(ui.updating);
    actions.append(update);
    box.append(actions);
    if (ui.updating || ui.updateError) {
      const note = node('p', 'account-login-live' + (ui.updateError ? ' is-error' : ''), ui.updateError || t('account.updatingWait', { product }));
      note.setAttribute('role', ui.updateError ? 'alert' : 'status');
      box.append(note);
    }
    return box;
  }

  // 모델 목록은 설치된 CLI에서 옵니다. 찾는 모델이 없을 때 까닭을 알 수 있게 고르는 자리에 적습니다.
  function renderModelUpdate(id, link, open) {
    if (!link?.update) return null;
    const box = node('div', 'member-role-note member-model-update');
    box.append(node('span', '', t('account.updateModels', { product: people[id].product })));
    box.append(button('quiet-button member-reset', t('account.updateShow'), () => {
      setAccountFocus('update-' + id);
      open();
    }));
    return box;
  }

  return {
    updateCli,
    renderCliUpdate,
    renderModelUpdate,
    focusKey,
    withObject,
    variableSubject,
    profileStatus,
    wasOpen,
    reconnectBox,
    stopLoginPolling,
    resumeLoginPolling,
    clearAntigravityDraft,
    renderAntigravityLogin,
    startOneClickLogin,
    accountAction,
    switchProfile,
    accountForm,
    textField,
    renderLoginLiveBox,
  };
}
