// 설정 창의 프로젝트, 백업, 작업 사본: 지우거나 빼기 전에 묻는지, 무엇이 남는지 알리는지, 모르는 호스트에서는 숨기는지 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { createProjectListController, createStorageController } from '../public/storage-ui.js';
import { createSidebarController, watchEntry } from '../public/sidebar-ui.js';
import { fakeDocument, runPart } from './fixtures/dom.js';
import { t as words } from '../public/i18n.js';
import { relativeAge } from '../public/ui-format.js';

const read = file => readFileSync(new URL('../' + file, import.meta.url), 'utf8');
const app = read('public/app.js'), html = read('public/index.html'), css = read('public/styles.css');
const part = start => app.slice(app.indexOf(start), app.indexOf('\n}', app.indexOf(start)) + 2);
const tick = () => new Promise(resolve => setImmediate(resolve));

globalThis.requestAnimationFrame = run => run();
// index.html의 설정 창과 배너에 있는 자리를 그대로 만듭니다.
function settings(t, answers, more = {}) {
  const doc = fakeDocument(), calls = [], asked = [], opened = [];
  let agreed = true;
  globalThis.document = doc;
  globalThis.window = { confirm: text => { asked.push(text); return agreed; } };
  t.after(() => { delete globalThis.document; delete globalThis.window; });
  for (const [, tag, id] of html.matchAll(/<([a-z0-9]+)\b[^>]*\bid="([\w-]*(?:storage|backup|projects|run-metrics|runtime-diag)[\w-]*)"/gu)) doc.body.append(doc.element(tag, { id }));
  const hidden = new Set([...html.matchAll(/\bid="([\w-]+)"[^>]*\shidden[\s>]/gu)].map(match => match[1]));
  for (const item of doc.body.children) item.hidden = hidden.has(item.id);
  const rooms = [{ id: 'r1', name: '쿠폰 막기', workspace: '/work/shop' }];
  const tools = {
    $: doc.getElementById, node: doc.node, button: doc.button, openModal: () => {}, togglePanel: () => {},
    statusText: (item, text) => { item.textContent = text; }, runDate: at => (at ? at.slice(5, 16) : ''), relativeAge: at => (at ? relativeAge(at, (key, vars) => words(key, vars, 'ko'), Date.parse(at) + 3 * 864e5) : ''),
    pathBase: path => path.split('/').at(-1), getRooms: () => rooms, quantity: new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 1 }),
    openSession: id => opened.push(id), onSessions: async () => { calls.push(['sessions']); }, onProjects: () => { calls.push(['projects']); }, canChoose: true,
    async api(path, body) {
      calls.push(body === undefined ? [path] : [path, body]);
      const answer = answers[path.split('?')[0]];
      const value = typeof answer === 'function' ? await answer(body, path) : answer;
      if (value instanceof Error) throw value;
      if (!value) throw Error('이 기능은 현재 호스트에서 지원하지 않습니다.');
      return structuredClone(value);
    },
    ...more,
  };
  const press = (label, root = doc.body) => {
    const found = root.querySelectorAll('button').find(item => (item.getAttribute('aria-label') || item.textContent) === label);
    assert.ok(found, label + ' 단추');
    found.click();
    return found;
  };
  return { doc, $: doc.getElementById, tools, calls, asked, opened, press, refuse: () => { agreed = false; }, text: id => doc.getElementById(id).textContent };
}

const backups = [{ name: 'b2.json', createdAt: '2026-12-24T07:09:00Z', bytes: 230000 }, { name: 'b1.json', createdAt: '2026-12-23T07:09:00Z', bytes: 200000 }];
const copy = { id: 'c1', project: '/work/shop', state: 'waiting', text: '아직 프로젝트에 반영하지 않은 결과입니다.', actions: ['remove'], roomId: 'r1', room: '쿠폰 막기', runId: 'x', request: '쿠폰을 두 번 쓰지 못하게 막아줘', at: '2026-12-24T07:08:00Z', bytes: 3 * 1024 ** 3, partial: true };
const state = { health: 'ok', lastSavedAt: '2026-12-24T07:09:00Z', backups, copies: [
  copy,
  { ...copy, id: 'c2', state: 'left', text: '작업을 이어갈 세션이 없는 사본입니다.', roomId: null, room: null, request: null, at: null, bytes: 2048, partial: false },
  { ...copy, id: 'c3', state: 'working', text: '지금 작업에 쓰고 있습니다.', actions: [], bytes: 1024, partial: false },
] };

test('작업 사본은 어느 세션의 무엇이고 얼마나 차지하는지 적고, 물어본 뒤에만 지우며, 바뀐 내용을 보관한 곳을 알린다', async t => {
  const answers = { '/api/storage': state, '/api/storage/copies/remove': { ...state, copies: [], ok: true, recoveryCopy: 'recovery/2026-12-24-1', recoveryBytes: 10 } };
  const { $, tools, calls, asked, opened, press, refuse, text } = settings(t, answers);
  const ui = createStorageController(tools);
  await ui.refreshStorage();
  assert.equal($('storage-copies-section').hidden, false);
  assert.equal(text('storage-copies-size'), '3개 · 3 GiB 이상', '다 재지 못한 폴더가 있으면 그렇다고 적는다');
  const [waiting, left, working] = $('storage-copies').children;
  assert.match(waiting.textContent, /쿠폰 막기.*shop · 12-24T07:08 · 3 GiB 이상.*쿠폰을 두 번 쓰지 못하게 막아줘.*아직 프로젝트에 반영하지 않은 결과입니다\./su);
  assert.match(left.textContent, /세션 없음.*shop · 2 KiB/su);
  assert.deepEqual(working.querySelectorAll('button').length, 0, '쓰고 있는 사본은 지울 수 없다');
  press('쿠폰 막기 세션 열기', waiting);
  assert.deepEqual(opened, ['r1'], '반영하지 않은 결과는 먼저 세션에서 볼 수 있다');
  assert.equal(left.querySelectorAll('button').length, 1);

  refuse();
  press('쿠폰 막기 작업 사본 지우기');
  await tick();
  assert.match(asked[0], /아직 프로젝트에 반영하지 않은 결과입니다\..*‘쿠폰 막기’의 작업 사본을 지울까요\?.*복구용 파일로 보관합니다\./su);
  assert.equal(calls.some(([path]) => path.includes('remove')), false, '취소하면 아무것도 보내지 않는다');
  window.confirm = () => true;
  press('쿠폰 막기 작업 사본 지우기');
  await tick();
  assert.deepEqual(calls.at(-1), ['/api/storage/copies/remove', { id: 'c1', confirmed: true }]);
  assert.match(text('storage-copies-status'), /지웠습니다\. 변경 내용은 앱 데이터 폴더의 recovery\/2026-12-24-1에 보관했습니다\./u);
  assert.equal($('storage-copies-section').hidden, false, '마지막 사본을 지워도 어디에 보관했는지 읽을 수 있다');
  ui.showStorage();
  await tick();
  assert.equal(text('storage-copies-status'), '', '다시 열면 지난 안내를 지운다');
});

test('작업 사본을 지우지 못하면 호스트가 준 까닭을 보이고 단추를 다시 쓸 수 있다', async t => {
  const { $, tools, press, text } = settings(t, { '/api/storage': state, '/api/storage/copies/remove': Error('‘쿠폰 막기’ 세션이 작업하고 있습니다. 끝난 뒤 다시 시도하세요.') });
  await createStorageController(tools).refreshStorage();
  const remove = press('쿠폰 막기 작업 사본 지우기');
  assert.equal(remove.disabled, true, '두 번 보내지 않는다');
  await tick();
  assert.equal(text('storage-copies-error'), '‘쿠폰 막기’ 세션이 작업하고 있습니다. 끝난 뒤 다시 시도하세요.');
  assert.equal(text('storage-copies-status'), '');
  assert.equal(remove.disabled, false);
  assert.equal($('storage-copies').children.length, 3);
});

test('작업 사본을 모르는 호스트에서는 사본 묶음과 세션 복원을 보이지 않는다', async t => {
  const { copies, ...old } = state;
  const { $, tools } = settings(t, { '/api/storage': old });
  const ui = createStorageController(tools);
  await ui.refreshStorage();
  assert.equal(copies.length, 3);
  assert.equal($('storage-copies-section').hidden, true);
  assert.deepEqual($('storage-backups').querySelectorAll('button').length, 0);
  assert.deepEqual($('storage-backups').querySelectorAll('a').map(link => link.textContent), ['내려받기', '내려받기']);
  assert.equal(ui.canRestore(), false);
  assert.match(app, /const undo = storageUi\.canRestore\(\) \? ' 삭제한 세션은 설정의 백업에서 복원할 수 있습니다\.' : '';/u, '복원할 수 있을 때만 그렇게 약속한다');
  // 목록은 이제 사이드바의 줄도 정하므로 보관 목록을 기다리지 않고 세션과 함께 묻습니다. 묻는 곳은 여전히 앱의 호스트뿐입니다.
  assert.match(app, /const projectsRead = window\.quorumNativeClassic && !studioPage \? projectsUi\.start\(\) : Promise\.resolve\(\);/u);
});

const saved = { name: 'b2.json', sessions: [
  { id: 's1', name: '지운 세션', project: '/work/shop', messages: 5, at: '2026-12-24T07:00:00Z', state: 'deleted', text: '지금은 없는 세션입니다.', actions: ['restore'] },
  { id: 's2', name: '바뀐 세션', project: '/data/general', messages: 2, at: '2026-12-24T06:00:00Z', state: 'changed', text: '백업 이후에 내용이 바뀌었습니다.', actions: ['restore'] },
  { id: 's3', name: '남의 세션', project: '/work/gone', messages: 1, at: '2026-12-24T05:00:00Z', state: 'deleted', text: '이 세션의 프로젝트가 목록에 없습니다. 프로젝트를 추가하면 복원할 수 있습니다.', actions: [] },
  { id: 's4', name: '같은 세션', project: '/work/shop', messages: 9, at: '2026-12-24T04:00:00Z', state: 'same', text: '지금 내용과 같습니다.', actions: [] },
] };

test('백업에서 세션 하나만 복원하고, 지금과 같은 세션은 몇 개인지만 적으며, 복원한 세션을 바로 열 수 있다', async t => {
  const { $, tools, calls, opened, press } = settings(t, { '/api/storage': state, '/api/storage/sessions': saved, '/api/storage/sessions/restore': { ok: true, room: { id: 'new', name: '지운 세션' } } });
  await createStorageController(tools).refreshStorage();
  const toggle = press('12-24T07:09 백업에서 세션 복원');
  assert.equal(toggle.getAttribute('aria-expanded'), 'true');
  await tick();
  assert.deepEqual(calls.at(-1), ['/api/storage/sessions?backup=b2.json']);
  const panel = $('storage-backups').querySelector('.storage-sessions');
  const rows = panel.querySelector('ul').children;
  assert.deepEqual(rows.map(row => row.querySelector('strong').textContent), ['지운 세션', '바뀐 세션', '남의 세션']);
  assert.match(panel.querySelector('p').textContent, /지금 있는 세션은 바꾸지 않고 따로 추가합니다\. 복원한 세션의 권한과 예약은 꺼져 있습니다\. 지금과 같은 세션 1개는 뺐습니다\./u);
  assert.match(rows[0].textContent, /shop · 메시지 5개 · 12-24T07:00/u);
  assert.doesNotMatch(rows[1].textContent, /general/u, '앱이 만든 폴더의 이름은 보이지 않는다');
  assert.equal(rows[2].querySelectorAll('button').length, 0, '프로젝트가 없으면 까닭만 보인다');
  assert.match(rows[2].textContent, /프로젝트를 추가하면 복원할 수 있습니다\./u);

  const restore = press('지운 세션 세션 복원', panel);
  assert.equal(restore.disabled, true);
  await tick();
  assert.deepEqual(calls.slice(-2), [['/api/storage/sessions/restore', { backup: 'b2.json', id: 's1', confirmed: true }], ['sessions']], '복원한 뒤 세션 목록도 다시 읽는다');
  assert.equal(restore.disabled, false);
  assert.equal(restore.textContent, '세션 열기', '같은 단추라 초점이 남는다');
  assert.match(rows[0].textContent, /복원했습니다\./u);
  restore.click();
  assert.deepEqual(opened, ['new']);
  assert.equal(calls.filter(([path]) => path === '/api/storage/sessions/restore').length, 1, '한 번만 복원한다');
});

test('세션을 복원하지 못하거나 백업을 읽지 못하면 까닭을 그 자리에 보인다', async t => {
  let broken = false;
  const { $, tools, press } = settings(t, { '/api/storage': state, '/api/storage/sessions': () => (broken ? Error('백업 파일이 손상되어 열 수 없습니다.') : saved), '/api/storage/sessions/restore': Error('저장하지 못했습니다. 디스크 공간을 확인하세요.') });
  await createStorageController(tools).refreshStorage();
  press('12-24T07:09 백업에서 세션 복원');
  await tick();
  const panel = $('storage-backups').querySelector('.storage-sessions');
  const restore = press('지운 세션 세션 복원', panel);
  await tick();
  assert.equal(panel.querySelector('.form-error').textContent, '저장하지 못했습니다. 디스크 공간을 확인하세요.');
  assert.deepEqual([restore.textContent, restore.disabled], ['복원', false]);
  broken = true;
  press('12-23T07:09 백업에서 세션 복원');
  await tick();
  const other = $('storage-backups').querySelectorAll('.storage-sessions')[1];
  assert.equal(other.querySelector('.form-error').textContent, '백업 파일이 손상되어 열 수 없습니다.');
  assert.equal(other.querySelector('p').textContent, '');
});

test('저장 소식이 와도 펼친 백업과 그 단추는 그대로이고, 내려받는 주소만 새것이 된다', async t => {
  const { $, tools, press } = settings(t, { '/api/storage': state, '/api/storage/sessions': saved });
  const ui = createStorageController(tools);
  await ui.refreshStorage();
  const toggle = press('12-24T07:09 백업에서 세션 복원');
  await tick();
  const [open] = $('storage-backups').children;
  const { copies, ...news } = state;
  ui.setStorageState({ ...news, backups: [{ name: 'b3.json', createdAt: '2026-12-24T08:00:00Z', bytes: 1 }, backups[0]] });
  assert.ok($('storage-backups').children[1] === open, '같은 줄');
  assert.equal(open.querySelector('.storage-sessions').hidden, false, '펼친 채로');
  assert.ok(open.querySelector('button') === toggle);
  assert.equal($('storage-copies').children.length, copies.length, '사본 목록이 없는 소식은 사본을 지우지 않는다');
  assert.equal($('storage-backups').children.length, 2, '없어진 백업은 빠진다');
});

const shop = { id: 'p1', name: 'shop', path: '/work/shop', edits: true, rooms: 4, actions: ['remove'], status: 'ready' };
const moved = { id: 'p2', name: 'api', path: '/work/api', edits: false, rooms: 3, actions: ['relocate', 'remove'], status: 'missing', reason: 'moved', text: '프로젝트 폴더를 찾을 수 없습니다. 이름을 바꾸었거나 외장 디스크가 연결되지 않았는지 확인하세요.', movedTo: '/work/api-2' };
const own = { id: 'p3', name: '일반 세션', path: '/data/general', general: true, edits: false, rooms: 2, actions: [], status: 'ready' };

test('프로젝트 묶음은 폴더를 찾지 못한 까닭과 할 일을 보이고, 앱이 만든 폴더는 빼며, 찾은 폴더로 다시 잇는다', async t => {
  const answers = { '/api/projects/list': { projects: [shop, moved, own] }, '/api/projects/relocate': { projects: [shop, { ...moved, name: 'api-2', path: '/work/api-2', status: 'ready', actions: ['remove'] }] } };
  const { $, tools, calls, press, text } = settings(t, answers);
  const ui = createProjectListController(tools);
  assert.equal($('open-projects').hidden, true, '목록을 받기 전에는 보이지 않는다');
  await ui.start();
  assert.equal($('open-projects').hidden, false);
  assert.deepEqual([$('projects-sidebar-badge').hidden, text('projects-sidebar-badge')], [false, '확인 필요']);
  const rows = $('projects-list').children;
  assert.deepEqual(rows.map(row => row.querySelector('strong').textContent), ['shop', 'api']);
  assert.match(rows[0].textContent, /세션 4개 · 편집 허용.*목록에서 빼기.*\/work\/shop/su);
  assert.deepEqual(rows[0].querySelectorAll('button').length, 1);
  assert.match(rows[1].textContent, /읽기 전용.*프로젝트 폴더를 찾을 수 없습니다\..*옮긴 폴더를 찾았습니다\. \/work\/api-2/su);
  press('api 프로젝트를 찾은 폴더로 연결');
  assert.ok([...rows[0].querySelectorAll('button'), $('refresh-projects')].every(item => item.disabled), '바꾸는 동안 다른 것을 누르지 못한다');
  await tick();
  assert.deepEqual(calls.at(-2), ['/api/projects/relocate', { id: 'p2', workspace: '/work/api-2' }]);
  assert.equal(calls.at(-1)[0], 'projects', '세션 목록도 다시 맞춘다');
  assert.equal(text('projects-status'), '프로젝트를 다시 연결했습니다.', '폴더와 함께 바뀐 이름을 옛 이름으로 부르지 않는다');
  assert.match($('projects-list').textContent, /api-2/u);
  assert.equal($('projects-sidebar-badge').hidden, true);
  assert.equal($('refresh-projects').disabled, false);
});

// 폴더의 이름만 보고 앱의 것으로 여겨, 하나뿐인 프로젝트가 general이면 연결한 프로젝트가 없다고 했습니다.
test('이름이 general인 사용자 폴더는 프로젝트로 보이고, 앱이 만든 폴더만 뺀다', async t => {
  const mine = { id: 'p5', name: 'general', path: '/work/general', edits: true, rooms: 0, actions: [], status: 'ready' };
  const asked = [];
  const { $, tools } = settings(t, { '/api/projects/list': { projects: [mine, own] } }, { onProjects: projects => { asked.push(projects.map(project => project.path)); } });
  const ui = createProjectListController(tools);
  assert.equal(ui.isOwn('/work/general'), true, '목록을 받기 전에는 경로로 짐작한다');
  await ui.start();
  assert.deepEqual($('projects-list').children.map(row => row.querySelector('strong').textContent), ['general']);
  assert.equal($('projects-empty').hidden, true);
  assert.deepEqual(asked, [['/work/general', '/data/general']], '세션 목록과 맞출 때는 앱의 폴더도 센다');
  assert.deepEqual([ui.isOwn('/work/general'), ui.isOwn('/data/general'), ui.isOwn('/old/general'), ui.isOwn('/work/shop')], [false, true, true, false]);
  // 기록을 열지 못한 앱의 폴더는 다시 열 수 있게 보인다.
  const closed = { ...own, status: 'missing', text: '기록을 읽지 못했습니다.', actions: ['reopen'] };
  await createProjectListController({ ...tools, api: async () => ({ projects: [mine, closed] }) }).start();
  assert.deepEqual($('projects-list').children.map(row => row.querySelector('strong').textContent), ['general', '일반 세션']);
});

test('백업과 작업 사본의 줄에도 이름이 general인 사용자 폴더를 적는다', async t => {
  const { $, tools } = settings(t, { '/api/storage': { ...state, copies: [{ ...copy, project: '/work/general' }, { ...copy, id: 'c2', project: '/data/general' }] } });
  await createStorageController({ ...tools, isOwn: path => path === '/data/general' }).refreshStorage();
  const [first, second] = $('storage-copies').children;
  assert.match(first.textContent, /general · /u);
  assert.doesNotMatch(second.textContent, /general/u);
  assert.match(app, /isOwn: path => projectsUi\.isOwn\(path\)/u);
});

test('폴더 선택 창을 닫으면 오류로 알리지 않고, 폴더 선택 창을 열 수 없는 곳에서는 그 단추를 보이지 않는다', async t => {
  const { $, tools, calls, press, text } = settings(t, { '/api/projects/list': { projects: [shop, moved] }, '/api/projects/relocate': { cancelled: true } });
  await createProjectListController(tools).start();
  press('api 프로젝트의 폴더 선택');
  assert.match(text('projects-status'), /폴더 선택 창에서 폴더를 고르세요/u);
  await tick();
  assert.deepEqual(calls.at(-1), ['/api/projects/relocate', { id: 'p2' }]);
  assert.deepEqual([text('projects-status'), text('projects-error')], ['', '']);
  assert.equal($('projects-list').children.length, 2);
  await createProjectListController({ ...tools, canChoose: false }).start();
  assert.deepEqual($('projects-list').children[1].querySelectorAll('button').map(item => item.textContent), ['목록에서 빼기', '이 폴더로 연결']);
});

test('프로젝트는 무엇이 남는지 알리고 물어본 뒤에만 목록에서 빼며, 거절하면 까닭을 보인다', async t => {
  let answer = Error('마지막 프로젝트는 목록에서 뺄 수 없습니다.');
  const broken = { ...moved, id: 'p4', name: 'old', reason: 'version', text: '더 새로운 버전에서 저장한 기록입니다. 앱을 업데이트한 뒤 다시 여세요.', actions: ['reopen', 'remove'], movedTo: undefined };
  const { $, tools, calls, asked, press, refuse, text } = settings(t, { '/api/projects/list': { projects: [shop, broken] }, '/api/projects/remove': () => answer, '/api/projects/reopen': { projects: [shop, broken] } });
  await createProjectListController(tools).start();
  refuse();
  press('shop 프로젝트를 목록에서 빼기');
  await tick();
  assert.match(asked[0], /‘shop’ 프로젝트를 목록에서 뺄까요\? 세션 4개도 목록에서 사라집니다\. 폴더와 대화 기록은 지우지 않으며/u);
  assert.equal(calls.some(([path]) => path.endsWith('/remove')), false);
  window.confirm = () => true;
  press('shop 프로젝트를 목록에서 빼기');
  await tick();
  assert.deepEqual(calls.at(-1), ['/api/projects/remove', { id: 'p1', confirmed: true }]);
  assert.equal(text('projects-error'), '마지막 프로젝트는 목록에서 뺄 수 없습니다.');
  answer = { projects: [broken] };
  press('shop 프로젝트를 목록에서 빼기');
  await tick();
  assert.deepEqual([text('projects-status'), text('projects-error')], ['‘shop’ 프로젝트를 목록에서 뺐습니다.', '']);
  assert.equal($('projects-list').children.length, 1);
  press('old 프로젝트 다시 열기');
  await tick();
  assert.deepEqual(calls.at(-2), ['/api/projects/reopen', { id: 'p4' }]);
});

// 폴더도 옮긴 곳도 찾지 못한 프로젝트입니다. 목록을 열어야 찾습니다.
const gone = { ...moved, movedTo: undefined }, other = { ...gone, id: 'p5', name: 'web', path: '/work/web' };
const same = { path: '/home/me/code/api', shown: '~/code/api', same: true, branch: 'main', at: '2026-12-23T07:09:00Z' };
const named = { path: '/home/me/old/api', shown: '~/old/api', same: false, branch: null, at: null };
function openList(t, offers, projects = [shop, other, gone]) {
  const s = settings(t, { '/api/projects/list': { projects }, '/api/projects/offers': offers, '/api/projects/relocate': Error('처음 연결하는 폴더입니다.') });
  const pane = s.$('projects-settings');
  s.tools.openModal = item => { item.open = true; };
  return { ...s, pane, ui: createProjectListController(s.tools), offered: () => s.calls.filter(([path]) => path.endsWith('/offers')).map(([, body]) => body.id), row: at => s.$('projects-list').children[at] };
}

test('같은 프로젝트의 폴더는 목록을 열었을 때만 찾아 고르게 하고, 저절로 연결하지 않는다', async t => {
  const { ui, pane, offered, row, calls, press, text } = openList(t, ({ id }) => ({ folders: id === 'p2' ? [same, named] : [] }));
  await ui.start();
  await tick();
  assert.deepEqual(offered(), [], '앱을 열 때는 찾지 않는다');
  await ui.show('/work/api');
  await tick();
  assert.deepEqual(offered(), ['p2', 'p5'], '연 프로젝트부터, 옮긴 곳을 모르는 프로젝트만');
  assert.deepEqual(row(2).querySelectorAll('.project-offer').map(line => [...line.querySelectorAll('p'), line.querySelector('button')].map(item => item.textContent)), [
    ['~/code/api', '같은 프로젝트 · main · 마지막 커밋 3일 전', '이 폴더로 연결'],
    ['~/old/api', '이름만 같음 · 다른 프로젝트일 수 있음', '이 폴더로 연결'],
  ]);
  assert.deepEqual(row(2).querySelectorAll('.project-ways button').map(item => item.textContent), ['이 폴더로 연결', '이 폴더로 연결', '다른 폴더 선택…']);
  assert.equal(row(2).querySelector('[role="status"]').textContent, '연결할 수 있는 폴더 2개를 찾았습니다.', '모든 줄에 맞는 말만 한다');
  assert.equal(row(1).querySelector('[role="status"]').textContent, '연결할 수 있는 같은 프로젝트의 폴더를 찾지 못했습니다.');
  assert.equal(calls.some(([path]) => path.endsWith('/relocate')), false, '하나뿐이어도 사용자가 누른다');
  press('api 프로젝트를 ~/old/api 폴더로 연결');
  await tick();
  assert.deepEqual(calls.find(([path]) => path.endsWith('/relocate'))[1], { id: 'p2', workspace: '/home/me/old/api' });
  assert.equal(text('projects-error'), '처음 연결하는 폴더입니다.');
  assert.equal(row(2).querySelectorAll('.project-offer').length, 2, '거절해도 고를 폴더는 그대로 있다');
  // 이름만 같은 폴더뿐이면 같은 프로젝트를 찾았다고 하지 않는다.
  pane.open = false;
  await createProjectListController({ ...openList(t, { folders: [named] }).tools }).show();
  await tick();
  assert.match(document.getElementById('projects-list').textContent, /연결할 수 있는 폴더 1개를 찾았습니다\..*이름만 같음 · 다른 프로젝트일 수 있음/u);
  assert.doesNotMatch(document.getElementById('projects-list').textContent, /같은 프로젝트/u);
});

test('옮긴 폴더를 이미 찾았거나 폴더가 없어진 것이 아니면 다른 폴더를 찾지 않는다', async t => {
  const denied = { ...gone, id: 'p6', reason: 'permission', text: '프로젝트 폴더를 열 권한이 없습니다. 이 Mac에서 폴더 접근을 허용하세요.' };
  const { ui, offered, row } = openList(t, { folders: [same] }, [shop, moved, denied]);
  await ui.show();
  await tick();
  assert.deepEqual(offered(), []);
  assert.deepEqual([row(1), row(2)].map(item => item.querySelectorAll('.project-offer').length), [0, 0]);
});

test('찾는 동안 목록을 닫으면 남은 프로젝트는 찾지 않고, 늦은 답은 새로 그린 목록에 끼어들지 않는다', async t => {
  const answers = [];
  const { ui, pane, offered, row } = openList(t, () => new Promise(done => answers.push(done)));
  await ui.show('/work/api');
  assert.match(row(2).textContent, /찾는 중입니다/u);
  pane.open = false;
  answers[0]({ folders: [same] });
  await tick();
  assert.deepEqual([offered(), row(2).querySelectorAll('.project-offer').length], [['p2'], 0]);
  await ui.show('/work/api');
  await ui.show('/work/api');
  answers[1]({ folders: [named] });
  await tick();
  assert.equal(row(2).querySelectorAll('.project-offer').length, 0, '앞서 연 목록의 답');
  answers[2]({ folders: [same] });
  await tick();
  assert.equal(row(2).querySelectorAll('.project-offer').length, 1);
});

test('한 프로젝트에서 연 목록은 그 줄에 초점을 두고 첫 번째 방법으로 옮기며, 그사이 옮긴 초점은 빼앗지 않는다', async t => {
  let answer;
  const { ui, row, doc, $ } = openList(t, () => new Promise(done => { answer = done; }));
  await ui.show('/work/api');
  assert.ok(doc.activeElement === row(2), '찾는 동안에는 줄');
  answer({ folders: [same] });
  await tick();
  assert.equal(doc.activeElement.getAttribute('aria-label'), 'api 프로젝트를 ~/code/api 폴더로 연결');
  await ui.show('/work/api');
  row(2).querySelector('.project-ways button').focus();
  answer({ folders: [same] });
  await tick();
  assert.equal(doc.activeElement.textContent, '다른 폴더 선택…', '누르려던 단추가 바뀌지 않는다');
  $('refresh-projects').focus();
  await ui.show();
  assert.ok(doc.activeElement === $('refresh-projects'), '프로젝트를 대지 않고 열면 초점을 옮기지 않는다');
  // 찾을 것이 없으면 바로 첫 번째 방법이다.
  const known = openList(t, {}, [shop, moved]);
  await known.ui.show('/work/api');
  assert.equal(known.doc.activeElement.getAttribute('aria-label'), 'api 프로젝트를 찾은 폴더로 연결');
});

test('폴더를 찾지 못한 프로젝트는 목록에 표시하고, 누르면 프로젝트 묶음의 그 줄을 연다', () => {
  const doc = fakeDocument();
  globalThis.document = doc;
  for (const [tag, id] of [['nav', 'rooms'], ['button', 'needs-you-filter']]) doc.body.append(Object.assign(doc.createElement(tag), { id }));
  const lost = { id: 'a', name: '환불', workspace: '/work/api', projectStatus: 'missing', updatedAt: '' }, fine = { id: 'b', name: '결제', workspace: '/work/shop', updatedAt: '' };
  const opened = [];
  let listed = 0;
  const show = openProjects => {
    doc.getElementById('rooms').replaceChildren();
    createSidebarController({
      $: doc.getElementById, node: doc.node, button: doc.button, t: key => key, pathBase: path => path.split('/').at(-1), relativeAge: () => '', agentIds: [],
      collapsedProjects: new Set(), saveCollapsedProjects() {}, projectKeyForRoom: item => item.workspace, getRooms: () => [lost, fine], getRoom: () => null, selectRoom() {},
      isReadOnlyProject: () => true, openProjects, onList: () => { listed += 1; },
    }).renderRooms();
    return doc.querySelectorAll('.project-header');
  };
  const [api, shopHead] = show(path => opened.push(path));
  assert.deepEqual([api, shopHead].map(head => head.querySelector('.project-missing-btn').hidden), [false, true]);
  assert.deepEqual([api, shopHead].map(head => head.querySelector('.project-access-btn').hidden), [true, false], '폴더가 없으면 편집 허용보다 먼저다');
  assert.equal(api.querySelector('.project-missing-btn').getAttribute('aria-label'), '폴더를 찾을 수 없음 · 다시 연결');
  api.querySelector('.project-missing-btn').click();
  assert.deepEqual([opened, listed], [['/work/api'], 1]);
  assert.equal(show(null)[0].querySelector('.project-missing-btn').hidden, true, '목록을 열 수 없는 원격 기기에는 단추를 두지 않는다');
  delete globalThis.document;
});

const lostText = '프로젝트 폴더를 찾을 수 없어 요청을 보낼 수 없습니다.';
const problemOf = (room, rooms) => runPart('(' + part('function folderProblem()') + ')', { room, rooms, byId: (list, id) => list.find(item => item.id === id) })();

test('폴더를 찾지 못한 세션도 대화 위에는 아무것도 띄우지 않고, 쓰려 할 때 입력창 위 줄에서 까닭과 연결 단추를 보인다', () => {
  assert.doesNotMatch(html + app + css, /project-banner|projects-banner/iu);
  const session = (more = {}) => ({ id: 'a', workspace: '/work/api', projectStatus: 'missing', ...more });
  const said = item => problemOf(item, [item]);
  assert.equal(said(session()), lostText, '까닭을 주지 않는 호스트');
  assert.equal(said(session({ projectProblem: { reason: 'moved', text: '이름을 바꾸었는지 확인하세요.' } })), lostText);
  assert.equal(said(session({ projectProblem: { reason: 'permission', text: '프로젝트 폴더를 열 권한이 없습니다.' } })), '프로젝트 폴더를 열 권한이 없습니다.', '다른 까닭은 호스트의 말로');
  assert.deepEqual([said(session({ projectStatus: undefined })), said(session({ workspace: '' })), problemOf(null, [])], ['', '', '']);

  const doc = fakeDocument(), line = doc.element('span', { className: 'composer-hint-line' });
  doc.body.append(line);
  line.append(doc.element('span', { id: 'composer-hint' }), doc.element('button', { id: 'set-folder' }));
  const tools = part('function renderRequestTools(');
  const draw = tools.slice(tools.indexOf('  const lost ='), tools.lastIndexOf('}'));
  const seen = more => {
    runPart('(() => {' + draw + '})()', {
      $: doc.getElementById, statusText: (item, text) => { item.textContent = text; }, folderProblem: () => '', folderHint: '폴더를 지정하세요.', needsWorkspace: false, readOnly: false,
      computer: false, window: {}, request: {}, waitingForTeamAnswer: false, task: undefined, room: { run: {} }, writeAhead: () => false, composerError: '', studioPage: false, ...more,
    });
    const action = doc.getElementById('set-folder');
    return [doc.getElementById('composer-hint').textContent, action.hidden ? '' : action.textContent, line.classList.contains('is-lost')];
  };
  const lost = { folderProblem: () => lostText };
  assert.deepEqual(seen(), ['', '', false]);
  assert.deepEqual(seen({ needsWorkspace: true }), ['폴더를 지정하세요.', '폴더 지정', false]);
  assert.deepEqual(seen({ ...lost, readOnly: true }), [lostText, '폴더 연결', true]);
  assert.deepEqual(seen({ ...lost, studioPage: true }), [lostText, '', true], '원격 기기에서는 연결할 수 없다');
  assert.deepEqual(seen({ ...lost, composerError: lostText }), ['', '폴더 연결', true], '같은 말을 두 번 적지 않는다');
  // 읽는 동안에도 자리는 있어, 나타날 때 대화가 움직이지 않는다.
  assert.match(css, /\n\.composer-hint-line\.is-quiet \{ visibility: hidden; \}/u);
  assert.match(tools, /\n {2}showFolderLine\(\);\n\}/u);
  assert.match(app, /onList: \(\) => \{ if \(room\) renderRequestTools\(taskById\(composerTaskId\)\); \},/u, '폴더가 없어지거나 돌아온 소식은 세션 목록에 온다');
  assert.match(part("$('set-folder').onclick"), /if \(folderProblem\(\)\) return projectsUi\.show\(room\.workspace\);/u);
});

// 실제 배선 그대로 잇고, 초점은 브라우저가 옮기는 차례대로 옮긴다.
function lostSession(t, more = {}) {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const doc = fakeDocument(), { getElementById: $ } = doc;
  globalThis.document = doc;
  t.after(() => { delete globalThis.document; });
  const add = (parent, tag, id) => { const item = doc.element(tag, { id }); parent.append(item); return item; };
  const link = add(doc.body, 'a', 'session'), line = add(doc.body, 'span', 'line');
  link.setAttribute('href', '#');
  const hint = add(line, 'span', 'composer-hint'), connect = add(line, 'button', 'set-folder');
  add(doc.body, 'div', 'composer-attachments').hidden = true;
  const draft = add(doc.body, 'textarea', 'draft'), next = add(doc.body, 'button', 'next'), dialog = add(doc.body, 'dialog', 'dialog'), close = add(dialog, 'button', 'close');
  for (const id of ['target-task', 'computer-use']) add(doc.body, 'input', id);
  for (const id of ['draft', 'target-task', 'computer-use']) $(id).setAttribute('aria-describedby', 'composer-hint');
  hint.textContent = lostText;
  const scope = { $, watchEntry, room: { id: 'a' }, problem: lostText, folderProblem: () => scope.problem, writeAhead: () => false, composerError: '', citationsUi: { getCitations: () => [] }, ...more };
  scope.showFolderLine = runPart('(' + part('function showFolderLine()') + ')', scope);
  scope.draftEntry = runPart(app.match(/\nconst draftEntry = (watchEntry\(.*\));\n/u)[1], scope);
  scope.showFolderLine();
  const tell = (type, event) => { event.target.dispatch(type, event); for (const listener of doc.listeners[type] || []) listener(event); };
  const move = target => {
    const from = doc.activeElement, to = target || doc.body;
    if (from === to) return;
    doc.activeElement = doc.body;
    if (from !== doc.body) tell('focusout', { target: from, relatedTarget: target });
    doc.activeElement = to;
    if (target) tell('focusin', { target, relatedTarget: from });
  };
  const later = () => t.mock.timers.tick(1);
  return {
    body: doc.body, scope, draft, connect, next, link, dialog, close, move, later,
    tab: target => { tell('keydown', { target: doc.activeElement, key: 'Tab' }); move(target); later(); },
    press: (target, focused = target) => { tell('mousedown', { target }); move(focused); later(); },
    write: text => { draft.value = text; tell('input', { target: draft }); },
    // 줄이 보이는지와, 입력창과 그 둘레의 칸이 그 줄을 설명으로 읽는지다. 둘은 늘 같아야 한다.
    seen() {
      const shown = !line.classList.contains('is-quiet');
      for (const id of ['draft', 'target-task', 'computer-use']) assert.equal($(id).getAttribute('aria-describedby'), shown ? 'composer-hint' : null, id);
      return shown;
    },
  };
}

test('폴더를 찾지 못한 세션을 골라 화면이 입력창에 초점을 두면 안내를 보이지도 읽지도 않는다', t => {
  const { scope, draft, link, dialog, close, move, press, later, seen } = lostSession(t);
  assert.equal(seen(), false);
  press(link);
  move(draft);
  assert.equal(seen(), false, '세션을 고른 뒤');
  dialog.showModal();
  move(close);
  dialog.close();
  move(draft);
  assert.equal(seen(), false, '창을 닫고 돌아온 뒤');
  move(null);
  later();
  move(draft);
  assert.equal(seen(), false);
  scope.problem = '';
  scope.showFolderLine();
  assert.equal(seen(), true, '다른 안내는 언제나 그대로다');
});

test('폴더를 찾지 못한 세션에서 입력창을 누르면 안내가 보이고, 빈 채로 떠날 때까지 남는다', t => {
  const { body, draft, connect, next, dialog, close, move, press, tab, seen } = lostSession(t);
  move(draft);
  press(draft);
  assert.equal(seen(), true, '화면이 이미 초점을 둔 입력창을 눌러도 들어온 것이다');
  tab(connect);
  assert.equal(seen(), true, '연결 단추로 옮긴 것은 떠난 것이 아니다');
  dialog.showModal();
  move(close);
  dialog.close();
  move(connect);
  assert.equal(seen(), true, '연결 단추로 연 창에서 그 단추로 돌아온다');
  tab(draft);
  press(connect, null);
  assert.equal(seen(), true, '누른 단추에 초점을 주지 않는 브라우저에서도 누르는 동안 사라지지 않는다');
  move(draft);
  press(next);
  assert.equal(seen(), false);
  press(draft);
  press(body, null);
  assert.equal(seen(), false, '빈 곳을 눌러도');
});

test('폴더를 찾지 못한 세션에서 Tab으로 입력창에 들어가면 안내가 보인다', t => {
  const { draft, next, tab, move, seen } = lostSession(t);
  tab(next);
  assert.equal(seen(), false);
  tab(draft);
  assert.equal(seen(), true);
  tab(next);
  assert.equal(seen(), false);
  move(draft);
  assert.equal(seen(), false, '앞서 누른 Tab은 뒤에 화면이 옮긴 초점까지 이어지지 않는다');
});

test('폴더를 찾지 못한 세션에서 첫 글자를 쓰면 안내가 보이고, 지워도 입력창에 있는 동안은 남는다', t => {
  const { draft, next, move, press, write, seen } = lostSession(t);
  move(draft);
  assert.equal(seen(), false);
  write('쿠');
  assert.equal(seen(), true);
  write('');
  assert.equal(seen(), true);
  press(next);
  assert.equal(seen(), false);
});

test('폴더를 찾지 못한 세션에 쓰던 글이나 첨부, 인용, 오류가 있으면 안내가 바로 보인다', t => {
  const { scope, draft, next, press, seen } = lostSession(t);
  const after = change => { change(); scope.showFolderLine(); return seen(); };
  assert.equal(after(() => { draft.value = '쿠폰을 막아줘'; }), true, '보관한 글');
  press(draft);
  press(next);
  assert.equal(seen(), true, '글을 두고 떠나도 남는다');
  assert.equal(after(() => { draft.value = ''; }), false);
  assert.equal(after(() => { scope.$('composer-attachments').hidden = false; }), true);
  assert.equal(after(() => { scope.$('composer-attachments').hidden = true; }), false);
  assert.equal(after(() => { scope.citationsUi = { getCitations: id => [id] }; }), true);
  assert.equal(after(() => { scope.citationsUi = { getCitations: () => [] }; }), false);
  assert.equal(after(() => { scope.composerError = '연결이 끊겼습니다.'; }), true);
  assert.equal(after(() => { scope.writeAhead = () => true; }), false, '연결이 끊겨 줄을 감춘 동안에는 읽지도 않는다');
  // 화면이 글을 채우는 길은 모두 높이를 맞추는 함수를 지나고, 작업 대화에 쓴 글은 받는 곳이 같으면 입력창에도 옮긴다.
  assert.match(part('function fitDraft('), /^function fitDraft\(textarea = \$\('draft'\)\) \{\n {2}if \(textarea === \$\('draft'\)\) showFolderLine\(\);\n/u);
  for (const id of ['task-draft', 'split-task-draft']) assert.match(app.slice(app.indexOf(`\n$('${id}').addEventListener('input'`)).split('\n});\n')[0], /\.value = value;\n {2}showFolderLine\(\);$/u);
});

test('폴더를 찾지 못한 세션에서 다른 세션을 고르면 앞 세션에서 보이던 안내는 끝난다', t => {
  const { scope, draft, press, seen } = lostSession(t);
  press(draft);
  scope.draftEntry.leave();
  assert.equal(seen(), false, '초점이 입력창에 그대로 있어도');
  assert.match(part('function beginOpening('), /\$\('draft'\)\.value = savedDraft\(id \|\| 'new'\);\n {4}draftEntry\.leave\(\);/u);
  assert.match(part('async function selectRoom('), /\n {4}if \(switchingRoom && opening\?\.id !== id\) draftEntry\.leave\(\);\n/u, '여는 동안 쓰기 시작한 것은 그대로 둔다');
});

test('폴더를 찾지 못한 세션에서 보내면 폴더를 다시 확인해 돌아왔을 때만 보내고, 아니면 쓴 글을 두고 할 일로 옮긴다', async () => {
  const doc = fakeDocument();
  for (const id of ['draft', 'task-draft', 'split-task-draft', 'set-folder', 'task-error', 'split-task-error']) doc.body.append(doc.element(id.endsWith('draft') ? 'textarea' : 'button', { id }));
  const { getElementById: $ } = doc;
  const press = async ({ returns = false, leaves = false, studioPage = false, from = 'draft', taskId } = {}) => {
    const sent = [], scope = { $, room: { id: 'a' }, studioPage, composerError: '앞선 오류', problem: lostText, folderProblem: () => scope.problem, sendMessage: request => sent.push(request) };
    scope.reloadSessions = async () => { if (returns) scope.problem = ''; if (leaves) scope.room = { id: 'b' }; };
    for (const id of ['task-error', 'split-task-error']) $(id).textContent = '';
    $(from).value = '쿠폰을 막아줘';
    $(from).focus();
    await runPart('(' + part('async function sendOnceFolderIsBack(') + ')', scope)({ textarea: $(from), mode: 'work', taskId });
    assert.equal($(from).value, '쿠폰을 막아줘');
    return [sent.length, doc.activeElement.id, scope.composerError, $('task-error').textContent + $('split-task-error').textContent];
  };
  assert.deepEqual(await press({ returns: true }), [1, 'draft', '앞선 오류', '']);
  assert.deepEqual(await press(), [0, 'set-folder', '', '']);
  assert.deepEqual(await press({ leaves: true }), [0, 'draft', '앞선 오류', ''], '그사이 다른 세션으로 옮겼다');
  $('set-folder').hidden = true;
  assert.equal((await press({ studioPage: true }))[2], lostText);
  assert.deepEqual(await press({ from: 'task-draft', taskId: 't' }), [0, 'task-draft', '앞선 오류', lostText]);
  assert.deepEqual(await press({ from: 'split-task-draft', taskId: 't' }), [0, 'split-task-draft', '앞선 오류', lostText]);
  assert.match(part('async function sendMessage('), /savingComputerUse\) return;\n {2}if \(folderProblem\(\) && !writeAhead\(\)\) return sendOnceFolderIsBack\(\{ textarea, mode, preset, taskId \}\);/u, '보내는 모양으로 바꾸기 전에 확인하고, 끊겼으면 끊긴 까닭을 말한다');
});
