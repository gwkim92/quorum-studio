// Account action & OAuth polling helpers extracted from app.js (strict CSP safe).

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
  let loginPollTimer = null;

  function focusKey(element, key) {
    element.dataset.focusKey = key;
    return element;
  }

  const withObject = name => name + (/[가-힣]$/u.test(name) && (name.at(-1).charCodeAt(0) - 0xac00) % 28 ? '을' : '를');
  const variableSubject = names => names.join(', ') + (/TOKEN$/u.test(names.at(-1)) ? '이' : '가');

  function profileStatus(profile, link) {
    if (link?.installed === false) return ['unknown', 'CLI 설치 필요'];
    if (profile.loggedIn === true) return ['ok', '로그인됨'];
    if (profile.loggedIn === false) return ['warn', '로그인 필요'];
    if (profile.loggedIn === null && !isChecking()) return ['unknown', '로그인 확인 못 함'];
    return ['unknown', '확인 중'];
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

  function stopLoginPolling() {
    if (loginPollTimer) {
      clearTimeout(loginPollTimer);
      loginPollTimer = null;
    }
  }

  async function pollOneClickLogin(id, profileId = 'default', attempt = 0) {
    stopLoginPolling();
    const key = liveKey(id, profileId);
    if (!$('connection-dialog')?.open || attempt >= 24) return;
    loginPollTimer = setTimeout(async () => {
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
  }

  async function startOneClickLogin(id, profile) {
    const profileId = profile?.id || 'default';
    const key = liveKey(id, profileId);
    loginLive[key] = { status: 'pending', url: '', message: t('account.openingLogin') };
    renderConnections();
    try {
      const res = await api(`/api/accounts/${encodeURIComponent(id)}/login`, { profileId });
      loginLive[key] = {
        status: res.status === 'error' ? 'error' : res.status === 'done' ? 'done' : 'pending',
        url: res.url || '',
        message: res.message || t('account.loginPending'),
      };
      renderConnections();
      if (res.status === 'done') {
        await refreshConnections(true, true, { agent: id });
      } else if (res.status !== 'error') {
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
        ...(prev?.plan && { plan: prev.plan }),
        ...(prev?.email && { email: prev.email }),
      };
    });
    const current = link.profiles.find(profile => profile.active);
    link.profile = current ? { id: current.id, name: current.name } : link.profile;
    if (switched) {
      if (typeof current?.loggedIn === 'boolean') link.loggedIn = current.loggedIn;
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
      ui.message = `‘${profile.name}’ 계정으로 바꿨습니다. 이 계정에서 처음 이어가는 대화는 새 세션으로 시작하고, 원래 계정으로 돌아오면 이전 세션을 다시 씁니다.`;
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
    return box;
  }

  return {
    focusKey,
    withObject,
    variableSubject,
    profileStatus,
    stopLoginPolling,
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
