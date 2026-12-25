// 모든 창이 한 껍데기를 쓰고, 설정이 한 창에 모여 있는지 확인한다.
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import test from 'node:test';
import { createSettingsHub } from '../public/sidebar-ui.js';
import { fakeDocument, runPart } from './fixtures/dom.js';

const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');
const rules = [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map(match => ({ selector: match[1].trim(), body: match[2] }));
const dialogs = [...html.matchAll(/<dialog id="([\w-]+)"[\s\S]*?<\/dialog>/g)].map(match => ({ id: match[1], source: match[0], open: match[0].slice(0, match[0].indexOf('>') + 1) }));
const dialogOf = id => dialogs.find(dialog => dialog.id === id)?.source || '';

// 변경 보기를 크게 볼 때 쓰는 창(#run-dialog)은 패널의 화면을 옮겨 담는 자리라 창 크기를 다 쓰고, 닫기도 그 화면의 '작게 보기'입니다.
const shells = dialogs.filter(({ id }) => id !== 'run-dialog');

test('창의 폭은 세 가지이고 위쪽 자리는 하나다', () => {
  const widths = new Set(rules.flatMap(({ body }) => [...body.matchAll(/--dialog-w:\s*([^;]+);/g)].map(match => match[1].trim())));
  assert.deepEqual([...widths].sort(), ['480px', '640px', '880px']);
  const shell = rules.find(rule => rule.selector === 'dialog');
  assert.match(shell.body, /width: min\(var\(--dialog-w\), calc\(100vw - 32px\)\);/);
  assert.match(shell.body, /margin: var\(--dialog-top\) auto auto;/, '내용 길이가 바뀌어도 창 머리는 움직이지 않는다');
  for (const { open } of shells) {
    const names = [...open.matchAll(/(?:id|class)="([^"]+)"/g)].flatMap(([whole, value]) => value.split(' ').map(name => (whole.startsWith('id') ? '#' : '.') + name));
    for (const name of names) {
      const own = rules.filter(rule => rule.selector.split(',').some(one => one.trim() === name || one.trim() === name + '[open]'));
      for (const rule of own) assert.doesNotMatch(rule.body, /(^|[;\s])(max-)?width:/, name + '은 공용 폭만 쓴다');
    }
  }
});

test('창마다 닫기는 머리의 ✕ 하나이고, 아래 줄은 저장하거나 실행할 것이 있을 때만 있다', () => {
  for (const { id, source } of shells) {
    const icons = [...source.matchAll(/<button[^>]*data-close="([\w-]+)"[^>]*aria-label="닫기"[^>]*>/g)];
    assert.equal(icons.length, 1, id + ': 닫기 버튼은 하나');
    assert.equal(icons[0][1], id, id + ': 자기 창을 닫는다');
    assert.match(icons[0][0], /class="icon-button[^"]*"/, id + ': 같은 모양');
    assert.doesNotMatch(source, />\s*닫기\s*<\/button>/, id + ': 글자로 된 닫기를 따로 두지 않는다');
  }
});

// 칸 너비를 정하지 않은 grid는 말줄임으로 자르려던 한 줄 글의 전체 길이만큼 넓어진다.
test('줄 제목이 아무리 길어도 줄 끝의 단추는 창 안에 있다', () => {
  const body = head => {
    const at = css.indexOf('\n' + head + ' {');
    assert.notEqual(at, -1, head);
    return css.slice(at, css.indexOf('}', at));
  };
  for (const head of ['.doctor-list, .adopt-session-list, .automation-list', '.adopt-session-info, .automation-info', '.storage-backups-section', '.storage-backups', '.storage-sessions']) {
    assert.match(body(head), /grid-template-columns: minmax\(0, 1fr\);/u, head);
  }
  assert.match(body('.storage-backup-meta'), /min-width: 0; overflow-wrap: anywhere;/u, '빈칸 없는 폴더 이름도 줄 안에서 바꿔 적는다');
});

test('설정은 한 창이고, 왼쪽 목록의 항목마다 자기 묶음이 있다', () => {
  const settings = dialogOf('app-settings');
  const tabs = [...settings.matchAll(/<button[^>]*role="tab"[^>]*>/g)].map(([tag]) => ({
    id: tag.match(/id="([\w-]+)"/)?.[1], pane: tag.match(/aria-controls="([\w-]+)"/)?.[1], selected: tag.match(/aria-selected="(\w+)"/)?.[1],
  }));
  assert.deepEqual(tabs.map(tab => tab.pane), ['connection-dialog', 'mcp-dialog', 'remote-dialog', 'projects-settings', 'storage-dialog', 'display-settings', 'notify-settings', 'run-metrics-view']);
  assert.match(settings, /<button[^>]*id="open-projects"[^>]* hidden>/, '프로젝트 목록을 주지 않는 호스트에서는 보이지 않는다');
  assert.deepEqual(tabs.filter(tab => tab.selected === 'true').map(tab => tab.pane), ['connection-dialog'], '하나만 고른 상태로 시작한다');
  for (const { id, pane } of tabs) {
    assert.match(settings, new RegExp(`<section id="${pane}" class="settings-pane[^"]*" role="tabpanel" aria-labelledby="${id}"`), pane);
  }
  assert.match(settings, /role="tablist" aria-orientation="vertical"/);
  assert.doesNotMatch(html, /settings-hub-tabs|data-hub-target/, '창마다 되풀이하던 탭 줄은 없다');
  for (const id of ['theme-switcher', 'locale-switcher', 'toggle-notify', 'toggle-sound']) assert.ok(settings.includes(`id="${id}"`), id + '은 설정 안에 있다');
});

function hubFixture() {
  const doc = fakeDocument();
  const previous = globalThis.document;
  globalThis.document = doc;
  const dialog = doc.element('dialog', { id: 'app-settings' });
  const list = doc.element('div', { role: 'tablist' });
  dialog.append(list);
  const closed = [];
  for (const [tabId, paneId] of [['tab-a', 'pane-a'], ['tab-b', 'pane-b'], ['tab-c', 'pane-c']]) {
    list.append(doc.element('button', { id: tabId, role: 'tab', 'aria-controls': paneId, 'aria-selected': String(paneId === 'pane-a') }));
    const pane = doc.element('section', { id: paneId, role: 'tabpanel' });
    pane.hidden = paneId !== 'pane-a';
    pane.addEventListener('close', () => closed.push(paneId));
    dialog.append(pane);
  }
  doc.body.append(dialog);
  const $ = id => doc.getElementById(id);
  const hub = createSettingsHub(dialog, item => item.showModal());
  return { $, doc, dialog, hub, closed, list, restore: () => { globalThis.document = previous; } };
}

test('설정 묶음은 보일 때만 열린 것이고, 가려지거나 창이 닫힐 때 한 번씩 닫힘을 알린다', t => {
  const { $, doc, dialog, hub, closed, restore } = hubFixture();
  t.after(restore);
  assert.equal($('pane-a').open, false, '창이 닫혀 있으면 묶음도 닫혀 있다');

  hub.show($('pane-b'));
  assert.equal(dialog.open, true);
  assert.equal($('pane-b').open, true);
  assert.equal($('pane-a').hidden, true);
  assert.equal(doc.activeElement.id, 'tab-b', '연 항목에서 시작한다');
  assert.deepEqual(closed, [], '창을 여는 것은 닫힘이 아니다');

  $('tab-c').click();
  assert.deepEqual(closed, ['pane-b']);
  assert.equal($('tab-c').getAttribute('aria-selected'), 'true');
  assert.equal($('tab-b').getAttribute('aria-selected'), 'false');
  $('tab-c').click();
  assert.deepEqual(closed, ['pane-b'], '이미 보고 있는 항목을 다시 눌러도 입력하던 것을 닫지 않는다');

  $('pane-c').close();
  assert.equal(dialog.open, false);
  assert.deepEqual(closed, ['pane-b', 'pane-c']);
});

test('설정 목록은 방향키로 옮기고 Enter로 연다', t => {
  const { $, doc, hub, list, restore } = hubFixture();
  t.after(restore);
  hub.show($('pane-a'));
  const press = key => doc.activeElement.dispatch('keydown', { key });
  assert.equal(press('ArrowDown').defaultPrevented, true);
  assert.equal(doc.activeElement.id, 'tab-b');
  assert.equal($('pane-a').open, true, '초점만 옮기고 내용은 누를 때 바꾼다');
  press('End');
  assert.equal(doc.activeElement.id, 'tab-c');
  press('ArrowDown');
  assert.equal(doc.activeElement.id, 'tab-a', '끝에서 처음으로 돈다');
  $('tab-b').hidden = true;
  press('ArrowDown');
  assert.equal(doc.activeElement.id, 'tab-c', '숨긴 항목은 건너뛴다');
  assert.equal(list.querySelectorAll('[tabindex="0"]').length, 1, 'tabindex는 한 항목만 0이다');
  assert.deepEqual(['tab-a', 'tab-b', 'tab-c'].map(id => $(id).tabIndex), [0, -1, -1]);
});

test('세션 설정은 네 묶음이고 설명은 자기 칸 바로 아래에 있다', () => {
  const settings = dialogOf('settings-dialog');
  assert.match(settings, /<h2 id="settings-title"[^>]*>세션 설정<\/h2>/);
  const groups = [...settings.matchAll(/<h3 id="settings-group-[\w-]+">([^<]+)<\/h3>|<summary[^>]*>(고급)<\/summary>/g)].map(match => match[1] || match[2]);
  assert.deepEqual(groups, ['세션', '에이전트 권한', '테스트', '고급']);
  for (const [, id] of settings.matchAll(/aria-describedby="([\w-]+-hint)"/g)) {
    const field = settings.indexOf(`aria-describedby="${id}"`);
    const hint = settings.indexOf(`id="${id}"`);
    assert.ok(hint > field, id + ': 설명은 칸 뒤에 온다');
    assert.doesNotMatch(settings.slice(field, hint), /<(input|textarea|select)\b/, id + ': 사이에 다른 칸이 끼지 않는다');
  }
  const rules = settings.slice(settings.indexOf('name="notes"'));
  assert.match(rules.slice(0, 700), /모든 요청에 함께 전달합니다/, '프로젝트 규칙의 설명은 규칙 칸 아래에 있다');
  for (const name of ['name', 'workspace', 'coordinator', 'notes', 'allowTestShell', 'fullAccess', 'verifyCommand', 'outputFiles', 'autoReview', 'smartRouting', 'parallelWorktrees', 'allowSiblingRepos', 'relatedWorkspaces', 'autoResumeOnLimit', 'autoSessionMemory']) {
    assert.match(settings, new RegExp(`name="${name}"`), name);
  }
});

test('테스트 제한 시간은 이 설정이 있는 호스트에서만 보이고 숫자로 저장된다', () => {
  const settings = dialogOf('settings-dialog');
  assert.match(settings, /<div class="setting" id="settings-verify-limit-field" hidden>/);
  assert.match(settings, /name="verifyLimit"[^>]*type="number" min="1" max="60"/);
  assert.match(settings, /id="settings-verify-command-hint">[^<]*비워 두면 프로젝트의 테스트를 찾아 실행합니다/, '비워 두어도 테스트를 실행한다');

  const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
  const part = (head, end) => app.slice(app.indexOf(head), app.indexOf(end, app.indexOf(head)) + end.length);
  const show = verifyLimit => {
    const block = { hidden: true };
    const fields = { verifyLimit: { value: '', disabled: false } };
    runPart('(() => {' + part('if (fields.verifyLimit) {', '\n  }') + '})()', { fields, room: { verifyLimit }, $: () => block });
    return [block.hidden, fields.verifyLimit.disabled, fields.verifyLimit.value];
  };
  assert.deepEqual(show(12), [false, false, 12]);
  assert.deepEqual(show(undefined), [true, true, ''], '숨긴 칸은 저장을 막지도, 값을 보내지도 않는다');

  const payload = { verifyLimit: '12' };
  runPart('(() => {' + part('if (payload.verifyLimit)', ';') + '})()', { payload });
  assert.equal(payload.verifyLimit, 12);
});

test('사이드바 바닥은 한 줄이다: 에이전트 상태, 켜져 있을 때만 원격, 설정', () => {
  const footer = html.slice(html.indexOf('<div class="sidebar-footer">'), html.indexOf('</aside>'));
  const ids = [...footer.matchAll(/<button[^>]*id="([\w-]+)"/g)].map(match => match[1]);
  assert.deepEqual(ids, ['sidebar-engines', 'sidebar-remote', 'open-app-settings']);
  assert.match(footer, /id="sidebar-remote"[^>]*hidden/);
  assert.match(css, /\.sidebar-footer \{[^}]*height: 40px;/);
  // 원격 접속을 켜 두면 세 단추의 글자가 한 줄에 다 들어가지 않는다. 톱니바퀴만으로 알 수 있는 설정의 글자를 접는다.
  assert.match(footer, /id="open-app-settings"[^>]*title="설정" data-i18n-title="settings\.title"[^>]*>[\s\S]*<span data-i18n="settings\.title">설정<\/span><\/button>/);
  assert.match(css, /\n#sidebar-remote:not\(\[hidden\]\) \+ #open-app-settings > span \{ position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset\(50%\); \}/, '글자는 화면에서만 숨긴다');
  assert.deepEqual([...footer.matchAll(/data-engine="(\w+)"/g)].map(match => match[1]), ['anti', 'claude', 'codex']);
});

test('알림음은 설정의 스위치 하나로만 켜고 끈다', async t => {
  const screens = readdirSync(new URL('../public/', import.meta.url)).filter(name => name.endsWith('.js'));
  const players = screens.filter(name => /AudioContext/.test(readFileSync(new URL('../public/' + name, import.meta.url), 'utf8')));
  assert.deepEqual(players, ['sound-ui.js'], '소리를 내는 곳은 스위치를 따르는 하나뿐이다');

  let sounds = 0;
  const { window: savedWindow } = globalThis;
  globalThis.window = { AudioContext: class { constructor() { sounds += 1; throw new Error('소리를 내지 않는 시험'); } } };
  t.after(() => { globalThis.window = savedWindow; });
  const { createSoundController } = await import('../public/sound-ui.js');
  const sound = createSoundController();
  sound.setEnabled(false);
  sound.playCompletion();
  sound.playAttention();
  assert.equal(sounds, 0);
  sound.setEnabled(true);
  sound.playCompletion();
  assert.equal(sounds, 1);
});

test('세션 설정을 저장해도 목록의 줄은 상태와 시각, 바꾼 프로젝트 이름을 지킨다', async () => {
  const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
  const part = head => app.slice(app.indexOf(head), app.indexOf('\n}\n', app.indexOf(head)) + 2);
  const listed = { id: 'a', name: '결제', workspace: '/work/shop', demo: false, coordinator: 'claude', status: 'error', attention: 'failed', updatedAt: '2026-12-20T01:00:00Z', ghAccount: '', projectName: '가게' };
  const scope = {
    rooms: [listed], room: { id: 'a' }, byId: (items, id) => items.find(item => item.id === id), route: id => '/api/rooms/' + id,
    collectProjects: () => [{ workspace: '/work/shop', hasCustomName: true, name: '가게' }], updateRoomSummary: next => { scope.rooms = [next]; },
    api: async () => ({ id: 'a', name: '결제 오류', workspace: '/work/shop', coordinator: 'claude' }),
  };
  for (const name of ['relistRoom', 'customProjectName']) if (app.includes('function ' + name + '(')) scope[name] = runPart(part('function ' + name + '('), scope);
  await runPart(part('async function saveSettingsForm('), scope)({ name: '결제 오류' }, {});
  assert.deepEqual(scope.rooms, [{ ...listed, name: '결제 오류' }]);
});
