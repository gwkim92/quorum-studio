// 예약은 사람이 읽는 말로 보이고, 원하는 시각을 고를 수 있고, 실수로 지우거나 실패를 모르고 지나가지 않는지 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { createOrcaToolsController, scheduleText } from '../public/orca-tools-ui.js';
import { fakeDocument } from './fixtures/dom.js';

const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
const tick = () => new Promise(resolve => setImmediate(resolve));

function field(doc, tag, name, value = '') {
  const item = doc.element(tag, { name });
  item.setAttribute('value', value);
  item.value = value;
  return item;
}

async function schedules(t, { automations = [], answer = () => ({}), confirm = true, data = {}, modes = ['auto', 'discuss', 'work', 'team'] } = {}) {
  const doc = fakeDocument(), asked = [], calls = [];
  globalThis.document = doc;
  globalThis.window = { confirm: text => { asked.push(text); return confirm; } };
  t.after(() => { delete globalThis.document; delete globalThis.window; });
  const form = doc.element('form', { id: 'automation-form' }), clock = doc.element('label'), schedule = field(doc, 'select', 'schedule', 'weekdays');
  const mode = field(doc, 'select', 'mode', 'auto');
  for (const [select, values] of [[schedule, ['weekdays', 'daily', 'hourly', 'interval:30m', 'manual']], [mode, modes]]) {
    select.append(...values.map(value => Object.assign(doc.element('option'), { value })));
  }
  clock.append(field(doc, 'input', 'time', '09:00'));
  form.append(field(doc, 'input', 'name'), field(doc, 'textarea', 'prompt'), schedule, clock, mode, doc.element('p', { id: 'automation-error' }));
  const dialog = doc.element('dialog', { id: 'workspace-hub-dialog' });
  dialog.append(doc.element('h2', { id: 'workspace-hub-title' }), doc.element('ul', { id: 'automation-list' }), doc.element('p', { id: 'automation-empty' }), form);
  doc.body.append(dialog);
  const ui = createOrcaToolsController({
    $: doc.getElementById, node: doc.node, button: doc.button, route: id => '/api/rooms/' + id,
    getRoom: () => ({ id: 'r1', workspace: '/work/shop' }), openModal: item => item.showModal(),
    async api(path, body) {
      if (body) { calls.push([path, body]); return answer(path, body); }
      return path.endsWith('/automations') ? { automations, ...data } : {};
    },
  });
  await ui.openWorkspaceHub('automations');
  const press = async label => { dialog.querySelectorAll('button').find(item => item.textContent === label).click(); await tick(); };
  const choose = async (name, value) => { form.elements[name].value = value; form.elements[name].dispatch('change'); await tick(); };
  return { form, clock, calls, asked, press, choose, list: doc.getElementById('automation-list'), error: () => doc.getElementById('automation-error').textContent,
    save: async () => { form.dispatch('submit'); await tick(); } };
}
const morning = { id: 'a1', name: '아침 점검', prompt: '어제 변경을 살펴봐', mode: 'discuss', schedule: 'weekdays:09:00', enabled: true, runCount: 3 };

test('주기는 서버의 표기가 아니라 말로 보인다', () => {
  for (const [schedule, text] of [['weekdays:09:00', '평일 오전 9시'], ['daily:13:30', '매일 오후 1시 30분'], ['daily:00:05', '매일 오전 12시 5분'],
    ['hourly', '매시간 정각'], ['interval:30m', '30분마다'], ['interval:120m', '2시간마다'], ['manual', '직접 실행할 때만'], ['cron:0 9 * * 1', 'cron:0 9 * * 1']]) {
    assert.equal(scheduleText(schedule), text);
  }
});

test('목록에는 말로 쓴 주기가 보이고 서버의 표기는 보이지 않는다', async t => {
  const page = await schedules(t, { automations: [morning] });
  assert.match(page.list.textContent, /아침 점검평일 오전 9시/);
  assert.doesNotMatch(page.list.textContent, /weekdays/);
  assert.doesNotMatch(html.slice(html.indexOf('id="automation-form"')), />[^<]*(?:weekdays|daily|interval|manual|hourly)[^<]*</, '고르는 목록에도 서버의 표기가 없다');
});

test('평일과 매일은 시각을 고를 수 있고 다른 주기에서는 시각을 묻지 않는다', async t => {
  const page = await schedules(t);
  assert.equal(page.clock.hidden, false);
  await page.choose('time', '18:40');
  await page.save();
  await page.choose('schedule', 'interval:30m');
  assert.equal(page.clock.hidden, true);
  assert.equal(page.form.elements.time.disabled, true, '숨은 칸이 제출을 막지 않는다');
  await page.save();
  assert.deepEqual(page.calls.map(([, body]) => body.schedule), ['weekdays:18:40', 'interval:30m']);
  assert.equal(page.clock.hidden, false, '추가한 뒤에는 처음 상태로 돌아온다');
});

test('삭제는 이름을 보여 주고 물으며, 취소하면 아무것도 보내지 않는다', async t => {
  const no = await schedules(t, { automations: [morning], confirm: false });
  await no.press('삭제');
  assert.match(no.asked[0], /‘아침 점검’ 예약을 삭제할까요/);
  assert.deepEqual(no.calls, []);
  const yes = await schedules(t, { automations: [morning] });
  await yes.press('삭제');
  assert.deepEqual(yes.calls, [['/api/rooms/r1/automations/delete', { id: 'a1' }]]);
});

test('삭제, 일시정지, 지금 실행이 실패하면 왜 그대로인지 보이고 다시 누를 수 있다', async t => {
  const page = await schedules(t, { automations: [morning], answer: () => { throw Error('다른 실행이 진행 중입니다.'); } });
  for (const label of ['삭제', '일시정지', '지금 실행']) {
    page.form.querySelector('#automation-error').textContent = '';
    await page.press(label);
    assert.equal(page.error(), '다른 실행이 진행 중입니다.', label);
  }
  assert.ok(page.list.querySelectorAll('button').every(item => !item.disabled));
});

test('지금 실행을 잇따라 눌러도 다시 그린 줄에서 한 번만 실행한다', async t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const page = await schedules(t, { automations: [morning] });
  const run = () => page.list.querySelectorAll('button').find(item => item.textContent === '지금 실행');
  const first = run();
  await page.press('지금 실행');
  assert.notEqual(run(), first, '답이 오면 줄을 다시 그린다');
  assert.equal(run().getAttribute('aria-disabled'), 'true');
  await page.press('지금 실행');
  assert.equal(page.calls.length, 1);
  t.mock.timers.tick(2000);
  assert.equal(run().getAttribute('aria-disabled'), null);
  await page.press('지금 실행');
  assert.equal(page.calls.length, 2);
});

test('파일을 고치지 않는다고 아는 방식만 그냥 받고, 모르는 방식은 파일을 고치는 것으로 본다', async t => {
  const modes = ['auto', 'discuss', 'work', 'team', 'swarm'];
  const readOnly = await schedules(t, { data: { readOnly: true }, modes });
  assert.deepEqual(readOnly.form.elements.mode.options.map(item => item.value), ['auto', 'discuss', 'consensus'], '읽기 전용 프로젝트에서 고를 수 있는 방식');
  const open = await schedules(t, { data: { canReactivate: true }, modes, confirm: false });
  await open.choose('mode', 'swarm');
  await open.save();
  assert.match(open.asked[0], /파일 수정을 허용할까요/);
  assert.deepEqual(open.calls, []);
});
