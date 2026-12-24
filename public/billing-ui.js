// Billing countdown & card rendering (strict CSP: DOM APIs only, no raw HTML or inline styles).

export function billingCountdown(entry, now = new Date()) {
  if (!entry) return null;
  const todayMs = Date.UTC(now.getFullYear(), now.getMonth(), now.getDate());
  let targetMs;
  let nextDate;
  if (entry.mode === 'monthly') {
    const dom = Number(entry.dayOfMonth);
    if (!Number.isInteger(dom) || dom < 1 || dom > 31) return null;
    let y = now.getFullYear();
    let m = now.getMonth();
    const dim = (yr, mo) => new Date(Date.UTC(yr, mo + 1, 0)).getUTCDate();
    let d = Math.min(dom, dim(y, m));
    targetMs = Date.UTC(y, m, d);
    if (targetMs < todayMs) {
      m += 1;
      if (m > 11) { m = 0; y += 1; }
      d = Math.min(dom, dim(y, m));
      targetMs = Date.UTC(y, m, d);
    }
    nextDate = `${String(y).padStart(4, '0')}-${String(m + 1).padStart(2, '0')}-${String(d).padStart(2, '0')}`;
  } else if (entry.mode === 'date') {
    const match = /^(\d{4})-(\d{2})-(\d{2})$/u.exec(String(entry.date || ''));
    if (!match) return null;
    targetMs = Date.UTC(Number(match[1]), Number(match[2]) - 1, Number(match[3]));
    nextDate = entry.date;
  } else {
    return null;
  }
  const daysLeft = Math.round((targetMs - todayMs) / 86400000);
  return { nextDate, daysLeft, expired: daysLeft < 0, urgent: daysLeft <= 3 };
}

export function billingKeyFor(agent, link) {
  const activeProfile = (link?.profiles || []).find(p => p.active);
  const pid = activeProfile?.id || link?.profile?.id || 'default';
  return `${agent}:${pid}`;
}

export function earliestBillingAlert({ agentIds, links, people, billingState, byId, now = new Date() }) {
  let best = null;
  for (const id of agentIds) {
    const link = byId(links, id);
    const entry = billingState.entries?.[billingKeyFor(id, link)];
    const cd = billingCountdown(entry, now);
    if (!cd || cd.daysLeft > 3 || cd.daysLeft < 0) continue;
    if (!best || cd.daysLeft < best.daysLeft) {
      best = { agent: id, agentName: people[id]?.name || id, daysLeft: cd.daysLeft };
    }
  }
  return best;
}

export function renderBillingBox({
  id, link, billingState, editing, saving, t, node, button, api,
  onToggleEdit, onStateChange, onSavingChange, onRender,
}) {
  const key = billingKeyFor(id, link);
  const [agentKey, profileId] = key.split(':');
  const entry = billingState.entries?.[key];
  const countdown = billingCountdown(entry);
  const portalUrl = billingState.portals?.[id];
  const box = node('div', 'billing-box');
  const head = node('div', 'billing-head');
  let labelText = t('billing.unset');
  let toneClass = '';
  if (countdown) {
    if (countdown.daysLeft === 0) {
      labelText = t('billing.ddayToday', { date: countdown.nextDate });
      toneClass = ' is-urgent';
    } else if (countdown.daysLeft < 0) {
      labelText = t('billing.ddayExpired', { days: Math.abs(countdown.daysLeft), date: countdown.nextDate });
      toneClass = ' is-expired';
    } else {
      labelText = t('billing.ddaySoon', { days: countdown.daysLeft, date: countdown.nextDate });
      if (countdown.urgent) toneClass = ' is-urgent';
    }
    if (entry?.note) labelText += ` · ${entry.note}`;
  }
  const pill = node('span', 'billing-pill' + toneClass, `${t('billing.title')}: ${labelText}`);
  const actions = node('div', 'billing-actions');
  const editBtn = button('quiet-button', entry ? t('billing.editBtn') : t('billing.setBtn'), () => {
    onToggleEdit(id);
    onRender();
  });
  actions.append(editBtn);
  if (portalUrl) {
    const portalLink = node('a', 'connection-link', t('billing.portalBtn'));
    portalLink.href = portalUrl;
    portalLink.target = '_blank';
    portalLink.rel = 'noreferrer';
    actions.append(portalLink);
  }
  head.append(pill, actions);
  box.append(head);

  if (editing) {
    const form = node('form', 'billing-form');
    const row = node('div', 'billing-row');
    const modeSelect = node('select');
    modeSelect.setAttribute('aria-label', t('billing.mode'));
    const optMonthly = node('option', '', t('billing.modeMonthly'));
    optMonthly.value = 'monthly';
    const optDate = node('option', '', t('billing.modeDate'));
    optDate.value = 'date';
    modeSelect.append(optMonthly, optDate);
    modeSelect.value = entry?.mode || 'monthly';

    const valueInput = node('input');
    const syncInputType = () => {
      const isDate = modeSelect.value === 'date';
      valueInput.setAttribute('aria-label', t(isDate ? 'billing.modeDate' : 'billing.modeMonthly'));
      valueInput.type = isDate ? 'date' : 'number';
      if (isDate) {
        valueInput.removeAttribute('min');
        valueInput.removeAttribute('max');
        valueInput.placeholder = 'YYYY-MM-DD';
        valueInput.value = entry?.mode === 'date' ? entry.date : '';
      } else {
        valueInput.min = '1';
        valueInput.max = '31';
        valueInput.placeholder = t('billing.dayPlaceholder');
        valueInput.value = entry?.mode === 'monthly' ? String(entry.dayOfMonth) : String(new Date().getDate());
      }
    };
    syncInputType();
    modeSelect.addEventListener('change', syncInputType);
    row.append(modeSelect, valueInput);

    const noteInput = node('input');
    noteInput.type = 'text';
    noteInput.maxLength = 80;
    noteInput.setAttribute('aria-label', t('billing.note'));
    noteInput.placeholder = t('billing.notePlaceholder');
    noteInput.value = entry?.note || '';

    const formErr = node('p', 'form-error', '');
    formErr.setAttribute('role', 'alert');

    const formActions = node('div', 'account-form-actions');
    const cancelBtn = button('secondary', t('billing.cancel'), () => {
      onToggleEdit('');
      onRender();
    });
    if (entry) {
      const clearBtn = button('quiet-button', t('billing.clear'), async () => {
        onSavingChange(true);
        try {
          const updated = await api('/api/billing', { agent: agentKey, profileId, clear: true });
          onStateChange(updated);
          onToggleEdit('');
          onRender({ refreshStrip: true });
        } catch (err) {
          formErr.textContent = err.message;
        } finally {
          onSavingChange(false);
        }
      });
      clearBtn.disabled = saving;
      formActions.append(clearBtn);
    }
    const saveBtn = node('button', 'primary', t('billing.save'));
    saveBtn.type = 'submit';
    saveBtn.disabled = saving;
    formActions.append(cancelBtn, saveBtn);
    form.append(row, noteInput, formErr, formActions);

    form.addEventListener('submit', async event => {
      event.preventDefault();
      onSavingChange(true);
      formErr.textContent = '';
      try {
        const mode = modeSelect.value;
        const payload = mode === 'monthly'
          ? { agent: agentKey, profileId, mode, dayOfMonth: Number(valueInput.value), note: noteInput.value.trim() }
          : { agent: agentKey, profileId, mode, date: valueInput.value.trim(), note: noteInput.value.trim() };
        const updated = await api('/api/billing', payload);
        onStateChange(updated);
        onToggleEdit('');
        onRender({ refreshStrip: true });
      } catch (err) {
        formErr.textContent = err.message;
      } finally {
        onSavingChange(false);
      }
    });
    box.append(form);
  }
  return box;
}
