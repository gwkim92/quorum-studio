// 입력창의 보내기·중단·권한 메뉴가 실행 중에도 자리를 지키는지 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { createPermissionMenu, permissionLabel, runNote, sendControls, stopAccepts } from '../public/composer-extras.js';
import { fakeDocument } from './fixtures/dom.js';

const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');

test('보내기는 실행 중에도 같은 자리에 남아 추가 지시를 전하고, 중단은 그 앞의 따로 떨어진 버튼이다', () => {
  const controls = html.slice(html.indexOf('<div class="send-controls">'), html.indexOf('</form>', html.indexOf('<div class="send-controls">')));
  assert.ok(controls.indexOf('id="stop"') < controls.indexOf('id="send"'), '중단이 나타나도 보내기가 오른쪽 끝에 남는다');
  assert.doesNotMatch(css, /#send \{ display: none; \}/, '실행 중에 보내기를 숨기지 않는다');
  assert.doesNotMatch(html, /id="steer"/, '추가 지시를 보내는 버튼은 보내기 하나다');

  const idle = sendControls({ hasRoom: true, text: '' });
  assert.deepEqual(idle, { sendLabel: '메시지 보내기', sendDisabled: false, stopHidden: true, stopDisabled: false });
  const empty = sendControls({ hasRoom: true, running: true, text: '' });
  assert.equal(empty.stopHidden, false);
  assert.equal(empty.sendDisabled, true, '보낼 글이 없으면 전할 것도 없다');
  const note = sendControls({ hasRoom: true, running: true, text: '배송비는 빼 주세요' });
  assert.deepEqual(note, { sendLabel: '실행 중인 작업에 전달', sendDisabled: false, stopHidden: false, stopDisabled: false });
});

test('보내는 중이거나 멈추는 중에는 보내기를 받지 않는다', () => {
  for (const state of [{ sending: true }, { waiting: true }, { uploading: true }, { saving: true }, { running: true, stopping: true }, { running: true, demo: true }]) {
    assert.equal(sendControls({ hasRoom: true, text: '글', ...state }).sendDisabled, true, JSON.stringify(state));
  }
  assert.equal(sendControls({ hasRoom: true, running: true, stopping: true, text: '글' }).stopDisabled, true);
});

test('중단은 나타난 뒤 0.6초 동안 누르지 않은 것으로 본다', () => {
  assert.equal(stopAccepts(1000, 1000), false);
  assert.equal(stopAccepts(1000, 1599), false);
  assert.equal(stopAccepts(1000, 1600), true);
});

test('추가 지시는 붙여 둔 인용을 함께 보내고, 서버가 받지 않는 길이는 보내기 전에 알린다', () => {
  assert.deepEqual(runNote('  배송비는 빼 주세요 '), { text: '배송비는 빼 주세요' });
  assert.match(runNote('이 부분이요', [{ text: '총액 계산', source: '클로' }]).text, /\[인용 · 클로\]\n> 총액 계산\n\n이 부분이요/);
  assert.match(runNote('가'.repeat(2001)).error, /2,000자까지.*2,001자/);
});

test('권한 이름은 넓은 권한부터 한 낱말로 보인다', () => {
  assert.equal(permissionLabel({}), '기본 권한');
  assert.equal(permissionLabel({ tests: true }), '테스트·빌드 실행');
  assert.equal(permissionLabel({ tests: true, full: true }), '전체 권한');
  assert.equal(permissionLabel({ tests: true, full: true, host: true }), 'Mac에서 직접 실행');
});

function menuFixture(state) {
  const doc = fakeDocument();
  const menu = doc.element('div', { id: 'permission-menu' });
  const radio = value => {
    const item = doc.element('button', { className: 'permission-menu-item', role: 'menuitemradio' });
    item.dataset.permission = value;
    item.append(doc.element('span', { className: 'permission-menu-hint' }));
    return item;
  };
  menu.append(doc.element('p', { id: 'permission-menu-note' }), doc.element('button', { role: 'menuitem', popovertarget: 'project-access' }), radio('safe'), radio('full'), doc.element('div', { id: 'permission-menu-extras' }));
  const trigger = doc.element('button', { id: 'composer-full-access' });
  const label = doc.element('span', { id: 'composer-full-access-label' });
  doc.body.append(menu, trigger, label);
  const saved = [];
  const controller = createPermissionMenu({
    $: id => doc.getElementById(id), node: doc.node, menu, trigger, getState: () => state, save: patch => saved.push(patch),
  });
  controller.sync();
  return { doc, menu, trigger, label, controller, saved, items: () => menu.querySelectorAll('[role^="menuitem"]:not([hidden])') };
}

test('권한 메뉴는 화면이 다시 그려져도 초점을 잃지 않고, 위아래 화살표로 모든 항목에 닿는다', () => {
  const room = { workspace: '/p', fullAccess: false, allowTestShell: false, autoReview: true };
  const { doc, controller, items } = menuFixture({ room });
  assert.equal(items().length, 5);
  items()[2].focus();
  room.allowTestShell = true;
  controller.sync();
  assert.equal(doc.activeElement, items()[2], '같은 항목이 초점을 지킨다');
  assert.equal(items()[2].getAttribute('aria-checked'), 'true');
  const press = key => doc.activeElement.dispatch('keydown', { key });
  for (const next of [3, 4, 0, 1, 2]) {
    press('ArrowDown');
    assert.equal(doc.activeElement, items()[next]);
  }
  press('End');
  assert.equal(doc.activeElement, items()[4]);
});

test('권한을 바꿀 수 없으면 까닭을 글로 보이고, 항목을 눌러도 저장하지 않는다', () => {
  const { doc, items, saved } = menuFixture({ room: { workspace: '/p' }, locked: true });
  assert.equal(doc.getElementById('permission-menu-note').hidden, false);
  assert.match(doc.getElementById('permission-menu-note').textContent, /실행이 끝나면/);
  items()[1].click();
  items()[2].click();
  assert.deepEqual(saved, []);
  assert.equal(items()[1].getAttribute('aria-disabled'), 'true');
});

test('읽기 전용 프로젝트는 권한 단추에 그렇게 적고, 메뉴에서 편집을 허용하는 방법을 바로 연다', () => {
  assert.equal(permissionLabel({ readOnly: true, tests: true }), '읽기 전용');
  const { doc, items, label } = menuFixture({ room: { workspace: '/p' }, locked: true, readOnly: true });
  assert.equal(label.textContent, '읽기 전용');
  assert.match(doc.getElementById('permission-menu-note').textContent, /고치거나 명령을 실행할 수 없습니다/);
  assert.equal(items()[0].getAttribute('popovertarget'), 'project-access');
  items().at(-1).focus();
  doc.activeElement.dispatch('keydown', { key: 'ArrowDown' });
  assert.equal(doc.activeElement, items()[0], '화살표로도 닿는다');
  const help = html.slice(html.indexOf('<div id="project-access"'), html.indexOf('</div>', html.indexOf('<div id="project-access"')));
  assert.match(help, /편집 허용/);
  assert.match(help, /Mac에서만/, '웹 화면에서 허용할 수 있는 것처럼 적지 않는다');
  assert.ok(html.indexOf('<div id="project-access"') > html.indexOf('</aside>', html.indexOf('id="inspector"')), '서랍이 본문을 멈춰도 읽을 수 있게 본문 밖에 둔다');
});

test('실행 중에는 편집할 수 있는지 알 수 없으므로 마지막으로 들은 값을 쓴다', () => {
  const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
  const source = app.slice(app.indexOf('const readOnlyProjects ='), app.indexOf('const nativeAccessLocked ='));
  const run = new Function('room', 'renderRooms', source + 'return { note: next => { room = next; noteProjectAccess(); return readOnlyProject(); } };');
  let drawn = 0;
  const { note } = run(null, () => { drawn += 1; });
  assert.equal(note({ workspace: '/p', nativeResumeAvailable: true, nativeEditable: false }), true);
  assert.equal(note({ workspace: '/p', nativeResumeAvailable: false, nativeEditable: false }), true, '실행 중');
  assert.equal(note({ workspace: '/q', nativeResumeAvailable: false, nativeEditable: false }), false, '아직 모르는 프로젝트를 읽기 전용이라 하지 않는다');
  assert.equal(note({ workspace: '/old-host' }), false, '이 값을 주지 않는 서버');
  assert.equal(drawn, 1);
  assert.equal(note({ workspace: '/p', nativeResumeAvailable: true, nativeEditable: true }), false, '허용한 뒤에는 표시를 지운다');
  assert.equal(drawn, 2);
});

test('권한 항목을 누르면 그 권한만 저장한다', () => {
  const { items, saved } = menuFixture({ room: { workspace: '/p', autoReview: true } });
  items()[2].click();
  items()[3].click();
  items()[1].click();
  assert.deepEqual(saved, [{ allowTestShell: true }, { autoReview: false }, { fullAccess: true }]);
});
