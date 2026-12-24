import assert from 'node:assert/strict';
import test from 'node:test';
import { createProjectCliController, fileSections, settingsShape } from '../public/project-cli-ui.js';

const file = {
  path: '.claude/settings.json', commands: ['node .claude/hooks/check.mjs'], allows: ['Bash(npm run build:*)'],
  others: ['env', 'defaultMode'], starts: ['.claude/hooks/check.mjs'], text: '{\n  "hooks": {}\n}',
};
const pending = { status: 'pending', hash: 'one', changed: false, files: [file] };

// A tiny DOM and the same GET/POST boundary as the app.
function fixture(t, answers, { clientHeight = 100, scrollHeight = 100 } = {}) {
  const createElement = tag => ({
    tag, children: [], dataset: {}, listeners: {}, textContent: '', clientHeight, scrollTop: 0, scrollHeight,
    classList: { on: new Set(), add(name) { this.on.add(name); }, toggle(name, force) { this.on[force ? 'add' : 'delete'](name); } },
    append(...items) { this.children.push(...items); },
    replaceChildren(...items) { this.children = items; },
    setAttribute(key, value) { this[key] = value; },
    addEventListener(name, run) { this.listeners[name] = run; },
    focus() { focused.push(this.className); },
    querySelector(css) { return all(this).find(item => ('.' + item.className).includes(css)) || null; },
  });
  const before = { document: globalThis.document, ResizeObserver: globalThis.ResizeObserver };
  globalThis.document = { createElement };
  globalThis.ResizeObserver = class { constructor(run) { this.run = run; } observe(target) { target.resized = this.run; this.run(); } disconnect() {} };
  t.after(() => Object.assign(globalThis, before));
  const focused = [], calls = [], settled = [];
  const all = item => [item, ...item.children.flatMap(all)];
  const container = Object.assign(createElement('div'), { hidden: true });
  const ui = createProjectCliController({
    container, route: id => '/rooms/' + id, settled: () => settled.push(true),
    async api(path, body) {
      calls.push([path, body]);
      const answer = answers.shift();
      if (answer instanceof Error) throw answer;
      return answer;
    },
  });
  const find = text => all(container).find(item => item.textContent === text);
  return { ui, container, calls, settled, focused, find, text: () => all(container).map(item => item.textContent).join(' ') };
}
const room = { id: 'a', workspace: '/project', enabledAgents: ['claude', 'codex'] };

test('확인하지 않은 설정은 실행할 명령과 허용할 작업을 보여 주고 고른 답에 내용의 해시를 붙인다', async t => {
  const { ui, container, calls, settled, find, text } = fixture(t, [pending, { ...pending, status: 'approved' }]);
  await ui.refresh(room);
  assert.equal(container.hidden, false);
  assert.match(text(), /지금은 이 설정 없이 작업합니다\. CLAUDE\.md와 AGENTS\.md는 그대로 읽습니다/);
  for (const shown of ['node .claude/hooks/check.mjs', 'Bash(npm run build:*)', 'env, defaultMode', file.text]) assert.ok(find(shown), shown);
  assert.match(text(), /\.claude\/hooks\/check\.mjs 파일이 바뀌어도 다시 묻습니다/);
  await find('이 설정 사용').listeners.click();
  assert.deepEqual(calls.at(-1), ['/rooms/a/project-cli', { decision: 'approve', hash: 'one' }]);
  assert.equal(container.hidden, true);
  assert.equal(settled.length, 1);
});

test('이미 고른 설정은 스스로 뜨지 않고 실행 환경에서 열면 답을 바꿀 수 있다', async t => {
  const used = { ...pending, status: 'approved' };
  const { ui, container, calls, focused, find } = fixture(t, [used, used, { ...used, status: 'rejected' }]);
  await ui.refresh(room);
  assert.equal(container.hidden, true);
  await ui.open(room);
  assert.equal(container.hidden, false);
  assert.deepEqual(focused, ['project-mcp-scroll']);
  assert.equal(find('이 설정 사용'), undefined);
  await find('사용하지 않기').listeners.click();
  assert.deepEqual(calls.at(-1)[1], { decision: 'reject', hash: 'one' });
  assert.equal(container.hidden, true);
});

test('그 사이 설정이 바뀌면 저장하지 않고 새 내용을 이유와 함께 보여 준다', async t => {
  const conflict = Object.assign(Error('설정이 바뀌었습니다.'), { status: 409 });
  const next = { ...pending, hash: 'two', changed: true };
  const { ui, find, settled } = fixture(t, [pending, conflict, next]);
  await ui.refresh(room);
  await find('이 설정 사용').listeners.click();
  assert.ok(find('설정이 바뀌었습니다.'));
  assert.ok(find('프로젝트의 Claude 설정이 바뀌었습니다'));
  assert.equal(find('이 설정 사용').disabled, undefined);
  assert.equal(settled.length, 0);
});

test('가려진 명령이 있으면 끝까지 본 뒤에만 저장한다', async t => {
  const { ui, container, calls, focused, find, text } = fixture(t, [pending, { ...pending, status: 'approved' }], { scrollHeight: 300 });
  await ui.refresh(room);
  const approve = find('이 설정 사용');
  assert.equal(approve['aria-disabled'], 'true');
  assert.match(text(), /목록을 끝까지 내려 확인하세요/);
  await approve.listeners.click();
  assert.deepEqual(focused, ['project-mcp-scroll']);
  assert.equal(calls.length, 1);
  const scroll = container.querySelector('.project-mcp-scroll');
  scroll.scrollTop = 200;
  scroll.listeners.scroll();
  assert.equal(approve['aria-disabled'], 'false');
  await approve.listeners.click();
  assert.equal(calls.length, 2);
});

test('다른 카드 뒤에 있는 동안은 읽은 것으로 세지 않고 실행 환경에서 열면 앞에 나온다', async t => {
  const { ui, container, focused, find } = fixture(t, [pending, pending], { clientHeight: 0, scrollHeight: 0 });
  await ui.refresh(room);
  assert.equal(container.classList.on.has('is-opened'), false);
  await ui.open(room);
  assert.equal(container.classList.on.has('is-opened'), true);
  assert.deepEqual(focused, ['project-mcp-scroll']);
  const scroll = container.querySelector('.project-mcp-scroll');
  Object.assign(scroll, { clientHeight: 100, scrollHeight: 300 }).resized();
  assert.equal(find('이 설정 사용')['aria-disabled'], 'true');
});

test('Claude가 없거나 폴더가 없는 방에는 묻지 않는다', async t => {
  const { ui, container, calls } = fixture(t, []);
  for (const other of [null, { ...room, enabledAgents: ['codex'] }, { ...room, workspace: '' }, { ...room, demo: true }]) {
    await ui.refresh(other);
    assert.equal(container.hidden, true);
  }
  assert.deepEqual(calls, []);
});

test('읽을 내용이 없는 상태에는 카드가 없고 빈 항목은 줄을 차지하지 않는다', () => {
  for (const info of [undefined, { status: 'none' }, { status: 'unreadable' }, { ...pending, files: [] }]) assert.equal(settingsShape(info), null);
  assert.deepEqual(fileSections({ path: 'a', commands: [], allows: ['Read(a)'] }).map(([label]) => label), ['묻지 않고 허용하는 작업']);
});
