import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { createOrcaToolsController } from '../public/orca-tools-ui.js';

// Minimal DOM surface for the shared controller. No browser or host required.
async function workspace(t, readOnly, canReactivate = false, canAutoEdit = false) {
  const previous = globalThis.document;
  globalThis.document = { querySelectorAll: () => [] };
  t.after(() => {
    if (previous) globalThis.document = previous;
    else delete globalThis.document;
  });
  const node = (tag, className, textContent) => ({
    tag, className, textContent, children: [], listeners: {},
    get options() { return this.children; },
    focus() {},
    addEventListener(name, callback) { this.listeners[name] = callback; },
    replaceChildren(...items) { this.children = []; this.append(...items); },
    append(...items) {
      this.children.push(...items);
      for (const item of items) {
        if (typeof item === 'object') item.remove = () => { this.children = this.children.filter(i => i !== item); };
      }
    },
  });
  const button = (cls, label, click) => ({ cls, label, click, setAttribute() {}, removeAttribute() {} });
  const submit = node('button', '', '자동화 추가');
  const form = node('form');
  const mode = node('select');
  for (const value of ['auto', 'discuss', 'work', 'team']) mode.append({ value });
  const time = Object.assign(node('input'), { closest: () => node('label') });
  form.elements = { name: node('input'), schedule: node('select'), time, prompt: node('textarea'), mode };
  form.querySelector = () => submit;
  form.reset = () => {};
  const list = node('ul');
  const controls = {
    'workspace-hub-dialog': node('dialog'), 'automation-list': list, 'automation-form': form,
    'automation-error': { before: label => form.append(label) },
  };
  const item = { id: 'legacy-1', name: 'Previous', prompt: 'Review this', mode: 'work',
    schedule: 'interval:17m', enabled: false, imported: readOnly || canReactivate, wasEnabled: canReactivate };
  const requests = [];
  let room = { id: 'one' };
  const ui = createOrcaToolsController({
    $: id => controls[id], node, button, route: id => '/rooms/' + id,
    getRoom: () => room, openModal() {},
    async api(path, body) {
      if (body) requests.push({ path, body });
      return { readOnly, canReactivate, canAutoEdit, automations: canReactivate
        ? [item, { ...item, id: 'legacy-2', mode: 'discuss' }, { ...item, id: 'legacy-3', wasEnabled: false }]
        : [item] };
    },
  });
  await ui.openWorkspaceHub('automations');
  const buttons = list.children[0].children[1].children;
  return { buttons, form, mode, submit, requests, list, switchRoom: id => { room = { id }; },
    save: () => form.listeners.submit({ preventDefault() {}, currentTarget: form }) };
}

test('reviewing a previous schedule requires a fresh mode and explicit confirmation in its own room', async t => {
  const { buttons, form, mode, requests, save, switchRoom, submit } = await workspace(t, true);
  assert.deepEqual(buttons.map(b => b.label), ['새 예약으로 검토', '삭제']);
  assert.deepEqual(mode.options.map(o => o.value), ['auto', 'discuss', 'consensus']);
  buttons[0].click();
  assert.equal(form.elements.schedule.value, 'interval:17m');
  assert.equal(form.elements.prompt.value, 'Review this');
  assert.equal(mode.value, '');
  assert.equal(form.children[0].children[0].required, true);
  mode.value = 'discuss';
  await save();
  form.children[0].children[0].checked = true;
  switchRoom('other');
  await save();
  assert.deepEqual(requests, []);
  switchRoom('one');
  form.elements.prompt.value = 'Reviewed prompt';
  form.listeners.input({ target: form.elements.prompt });
  await save();
  assert.deepEqual(requests, []);
  form.children[0].children[0].checked = true;
  await save();
  assert.deepEqual(requests, [{ path: '/rooms/one/automations', body: {
    name: 'Previous', schedule: 'interval:17m', mode: 'discuss', prompt: 'Reviewed prompt',
    confirmed: true, replaceImportedId: 'legacy-1',
  } }]);
  assert.equal(submit.textContent, '자동화 추가');
  assert.equal(form.children.length, 0);
});

test('the Node host retains existing modes and manual run controls under strict CSP', async t => {
  const { buttons, mode, requests } = await workspace(t, false);
  assert.deepEqual(buttons.map(b => b.label), ['재개', '지금 실행', '삭제']);
  assert.deepEqual(mode.options.map(o => o.value), ['auto', 'discuss', 'work', 'team']);
  await buttons[1].click();
  assert.deepEqual(requests, [{ path: '/rooms/one/automations/legacy-1/trigger', body: {} }]);
  const source = readFileSync(new URL('../public/orca-tools-ui.js', import.meta.url), 'utf8');
  assert.doesNotMatch(source, /innerHTML|\.style\.|setAttribute\(\s*['"]style['"]/u);
});

test('an editable room preserves work mode and requires explicit permission before creating the replacement', async t => {
  const { buttons, form, mode, requests, save } = await workspace(t, false, true);
  const previous = globalThis.window;
  const prompts = [];
  globalThis.window = { confirm: message => { prompts.push(message); return prompts.length === 2; } };
  t.after(() => {
    if (previous) globalThis.window = previous;
    else delete globalThis.window;
  });
  assert.deepEqual(mode.options.map(o => o.value), ['auto', 'discuss', 'work', 'team', 'consensus']);
  buttons[0].click();
  assert.equal(mode.value, 'work');
  form.children[0].children[0].checked = true;
  await save();
  assert.equal(requests.length, 0);
  await save();
  assert.match(prompts[0], /파일 수정/u);
  assert.equal(requests.length, 1);
  assert.equal(requests[0].body.mode, 'work');
  assert.equal(requests[0].body.writeConfirmed, true);
  assert.equal(requests[0].body.replaceImportedId, 'legacy-1');
});

test('batch activation only uses previously enabled schedules reviewed in the same room', async t => {
  const { list, requests, switchRoom } = await workspace(t, false, true);
  const [label, activate] = list.children.at(-1).children;
  const check = label.children[0];
  assert.equal(activate.disabled, true);
  assert.match(label.children[1], /프로젝트 파일 수정/u);
  await activate.click();
  assert.deepEqual(requests, []);
  check.checked = true;
  check.listeners.change();
  assert.equal(activate.disabled, false);
  switchRoom('other');
  await activate.click();
  assert.deepEqual(requests, []);
  switchRoom('one');
  await activate.click();
  assert.deepEqual(requests, [{ path: '/rooms/one/automations/reactivate', body: {
    ids: ['legacy-1', 'legacy-2'], confirmed: true, writeConfirmed: true,
  } }]);
});


test('automatic editing is a separate local choice with a fresh confirmation', async t => {
  const { form, mode, requests, save } = await workspace(t, false, true, true);
  assert.ok(mode.options.some(o => o.value === 'auto-edit'));
  const previous = globalThis.window;
  let allow = false;
  globalThis.window = { confirm: () => allow };
  t.after(() => {
    if (previous) globalThis.window = previous;
    else delete globalThis.window;
  });
  mode.value = 'auto-edit';
  form.elements.prompt.value = '문서를 수정해 줘';
  await save();
  assert.equal(requests.length, 0);
  allow = true;
  await save();
  assert.equal(requests[0].body.mode, 'auto');
  assert.equal(requests[0].body.writeConfirmed, true);
  assert.equal(requests[0].body.autoEdit, true);
  mode.value = 'auto';
  await save();
  assert.equal(requests[1].body.autoEdit, undefined);
  assert.equal(requests[1].body.writeConfirmed, undefined);
});
