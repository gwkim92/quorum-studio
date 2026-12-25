// 기다리는 동안의 규칙입니다: 누른 세션을 여는 동안, 열지 못했을 때, 호스트에 닿지 않을 때.
// app.js의 진짜 함수를 작은 DOM과 손으로 돌리는 시계에서 돌립니다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { awayText, createConnectionWatch, watchTimes } from '../public/api-client.js';
import { createCodeController } from '../public/code-ui.js';
import { sendControls } from '../public/composer-extras.js';
import { busyAfter, draftPlaceholder, followAfter, offlineAfter, slowAfter } from '../public/layout-rules.js';
import { fakeDocument, runPart } from './fixtures/dom.js';

const read = path => readFileSync(new URL('../public/' + path, import.meta.url), 'utf8');
const app = read('app.js'), css = read('styles.css'), html = read('index.html');
const part = (head, end = '\n}\n') => {
  const from = app.indexOf(head);
  assert.notEqual(from, -1, head);
  return app.slice(from, app.indexOf(end, from) + end.length);
};
const settled = () => new Promise(setImmediate);

function fakeClock() {
  let at = 0, last = 0;
  const waiting = new Map();
  return {
    now: () => at,
    later: (fn, ms = 0) => (waiting.set(++last, { fn, at: at + ms }), last),
    cancel: id => waiting.delete(id),
    sleep(ms) { at += ms; },
    async run(ms) {
      const end = at + ms;
      for (;;) {
        await settled();
        const [id, due] = [...waiting].filter(([, item]) => item.at <= end).sort(([, a], [, b]) => a.at - b.at)[0] || [];
        if (!id) break;
        waiting.delete(id);
        at = Math.max(at, due.at);
        due.fn();
      }
      at = end;
      await settled();
    },
  };
}

// ── 연결을 지켜보는 규칙 ──
// answer가 없으면 물은 것마다 바로 거절합니다. 있으면 그만큼(ms) 뒤에 답하고, Infinity면 받기만 하고 답하지 않습니다.
function link({ hidden = () => false, answer } = {}) {
  const clock = fakeClock(), log = [];
  let asked = 0, open = 0, most = 0;
  const reply = signal => new Promise(resolve => {
    most = Math.max(most, ++open);
    signal.addEventListener('abort', () => resolve(false));
    if (answer < Infinity) clock.later(() => { if (!signal.aborted) { watch.answered(null); resolve(true); } }, answer);
  }).finally(() => { open -= 1; });
  const watch = createConnectionWatch({
    offlineAfter, hidden, ...clock, ask: async signal => { asked += 1; return answer === undefined ? false : reply(signal); },
    changed: offline => log.push([offline ? '끊김' : '이어짐', clock.now()]), revive: wasOffline => log.push([wasOffline ? '다시 읽기' : '다시 잇기', clock.now()]),
  });
  return { clock, log, watch, asked: () => asked, most: () => most, answerIn: ms => { answer = ms; } };
}

test('숫자: 60ms 뒤에 줄과 이름이 따라가고, 300ms 뒤에 불러오는 중, 8초 뒤에 오래 걸린다고 하며, 3초 동안 닿지 못하면 끊긴 것이다', () => {
  assert.deepEqual([followAfter, busyAfter, slowAfter, offlineAfter], [60, 300, 8000, 3000]);
});

test('연결이 끊긴 뒤 3초 동안 아무 답이 없으면 끊긴 것으로 보고, 답이 하나라도 오면 바로 이어진 것으로 본다', async () => {
  const { clock, log, watch } = link();
  watch.open();
  await clock.run(1000);
  watch.lost();
  await clock.run(2999);
  assert.deepEqual([watch.offline(), log], [false, []]);
  await clock.run(watchTimes.check);
  assert.equal(watch.offline(), true);
  assert.equal(log.length, 1);
  await clock.run(40_000);
  assert.equal(log.length, 1, '한 번만 알린다');
  watch.answered(watch.asked());
  assert.deepEqual(log.slice(1).map(([what]) => what), ['이어짐', '다시 읽기']);
  // 3초가 되기 전에 다시 이어졌으면 아무 말도 하지 않는다.
  watch.lost();
  await clock.run(2000);
  watch.beat();
  await clock.run(5000);
  assert.deepEqual([watch.offline(), log.length], [false, 3]);
});

test('요청이 두 번 이어서 닿지 못하면 기다리지 않고 끊긴 것으로 보고, 사이에 답이 있으면 다시 센다', async () => {
  const { watch } = link();
  watch.failed(watch.asked());
  assert.equal(watch.offline(), false);
  watch.answered(watch.asked());
  watch.failed(watch.asked());
  assert.equal(watch.offline(), false);
  watch.failed(watch.asked());
  assert.equal(watch.offline(), true);
});

test('느린 요청은 끊긴 것이 아니고, 호스트가 따로 물어도 답하지 않을 때만 끊긴 것이다. 그때 읽던 요청만 버린다', async () => {
  const clock = fakeClock();
  let answering = true, asked = 0;
  const watch = createConnectionWatch({ offlineAfter, hidden: () => false, ...clock, changed() {}, revive() {}, ask: async () => { asked += 1; if (answering) watch.answered(watch.asked()); return answering; } });
  const stopped = [];
  watch.asked(() => stopped.push('읽기'));
  watch.asked();
  await clock.run(60_000);
  assert.deepEqual([watch.offline(), stopped], [false, []]);
  assert.ok(asked > 3 && asked < 15, '오래 걸리는 요청을 두고 되풀이해 묻지 않는다: ' + asked);
  answering = false;
  await clock.run(watchTimes.patienceMax + offlineAfter + 2 * watchTimes.check);
  assert.deepEqual([watch.offline(), stopped], [true, ['읽기']]);
});

// 바쁜 Mac이나 느린 원격 연결에서 4.5초 걸리는 세션이 끝내 열리지 않고, 띠와 불러오는 중 사이를 돌았습니다.
test('답이 15초씩 걸려도 끊긴 것이 아니고, 읽던 요청을 버리지 않으며, 물은 것이 끝나기 전에는 또 묻지 않는다', async () => {
  for (const answer of [4500, 7000, 15_000]) {
    const { asked, clock, log, watch } = link({ answer });
    const stopped = [];
    watch.open();
    watch.asked(() => stopped.push('읽기'));
    for (let at = 0; at < 60_000; at += watchTimes.ping) {
      await clock.run(watchTimes.ping);
      watch.beat();
    }
    assert.deepEqual([watch.offline(), log, stopped], [false, [], []], answer + 'ms');
    assert.ok(asked() <= 60_000 / answer + 1, answer + 'ms: ' + asked());
  }
});

test('거절하는 호스트는 4초 안에, 받기만 하고 답하지 않는 호스트는 늦어도 20초 안에 끊긴 것으로 본다', async () => {
  const within = async (options, use) => {
    const { clock, log, watch } = link(options);
    watch.open();
    watch.beat();
    use(watch);
    await clock.run(30_000);
    return log[0]?.[1];
  };
  const refused = await within({}, watch => watch.failed(watch.asked(() => {})));
  assert.ok(refused >= offlineAfter && refused <= 4000, '거절: ' + refused);
  const pressed = await within({ answer: Infinity }, watch => watch.asked(() => {}));
  assert.ok(pressed > 15_000 && pressed <= 20_000, '세션을 누름: ' + pressed);
  const alone = await within({ answer: Infinity }, () => {});
  assert.ok(alone > watchTimes.ping + watchTimes.late && alone <= 20_000, '아무것도 누르지 않음: ' + alone);
});

test('끊긴 뒤에도 하나는 느린 답을 끝까지 기다리고, 새로 묻기를 1초마다 이어가 돌아온 것을 2초 안에 안다', async () => {
  const slow = link({ answer: 5000 });
  for (let i = 0; i < 2; i++) slow.watch.failed(slow.watch.asked());
  assert.equal(slow.watch.offline(), true);
  await slow.clock.run(6000);
  assert.deepEqual([slow.watch.offline(), slow.log.map(([what]) => what)], [false, ['끊김', '이어짐', '다시 읽기']]);

  // 멈춘 동안 물은 것은 호스트가 돌아와도 답을 받지 못할 수 있습니다.
  const frozen = link({ answer: Infinity });
  for (let i = 0; i < 2; i++) frozen.watch.failed(frozen.watch.asked());
  await frozen.clock.run(10_000);
  frozen.answerIn(10);
  await frozen.clock.run(2000);
  assert.equal(frozen.watch.offline(), false);
  assert.ok(frozen.most() <= 4, '브라우저는 한 호스트에 여섯 개까지만 묻는다: ' + frozen.most());
});

test('끊긴 동안 시작한 읽기는 3초까지만 기다린다', async () => {
  const { clock, watch } = link({ answer: Infinity });
  for (let i = 0; i < 2; i++) watch.failed(watch.asked());
  let stopped = 0;
  watch.asked(() => { stopped += 1; });
  await clock.run(offlineAfter - watchTimes.check);
  assert.equal(stopped, 0);
  await clock.run(2 * watchTimes.check);
  assert.equal(stopped, 1);
});

test('조용해진 연결은 신호가 늦은 뒤에 의심하고, 호스트가 답하면 끊겼다고 하지 않고 다시 잇는다', async () => {
  const { clock, log, watch, asked } = link();
  watch.open();
  await clock.run(watchTimes.ping);
  assert.equal(asked(), 0, '신호가 올 때까지는 묻지 않는다');
  await clock.run(watchTimes.late + watchTimes.idle + watchTimes.check);
  assert.ok(asked() > 0);
  watch.answered(watch.asked());
  assert.deepEqual(log.map(([what]) => what), ['다시 잇기']);
  assert.equal(watch.offline(), false);
  const from = clock.now();
  await clock.run(watchTimes.ping + watchTimes.late + watchTimes.idle + offlineAfter + watchTimes.check);
  assert.deepEqual([watch.offline(), log.at(-1)[1] - from >= watchTimes.ping + offlineAfter], [true, true]);
});

test('Mac이 잠든 시간은 세지 않고, 깨어나면 연결부터 다시 확인한다', async () => {
  const { clock, log, watch } = link();
  watch.open();
  watch.lost();
  await clock.run(2000);
  clock.sleep(3_600_000);
  await clock.run(0);
  assert.deepEqual([watch.offline(), log.map(([what]) => what)], [false, ['다시 잇기']]);
  await clock.run(offlineAfter - watchTimes.check);
  assert.equal(watch.offline(), false, '깨어난 때부터 3초를 새로 센다');
  await clock.run(2 * watchTimes.check);
  assert.equal(watch.offline(), true);
});

test('보이지 않는 화면은 묻지도 끊겼다고 하지도 않고, 다시 보인 때부터 센다', async () => {
  let hidden = true;
  const { clock, watch, asked } = link({ hidden: () => hidden });
  watch.open();
  watch.lost();
  watch.failed(watch.asked());
  watch.failed(watch.asked());
  await clock.run(120_000);
  assert.deepEqual([watch.offline(), asked()], [false, 0]);
  hidden = false;
  watch.wake();
  await clock.run(offlineAfter - watchTimes.check);
  assert.deepEqual([watch.offline(), asked() > 0], [false, true]);
  await clock.run(2 * watchTimes.check);
  assert.equal(watch.offline(), true);
});

test('끊긴 동안에는 1초마다 묻고, 3분이 지나면 5초마다 묻는다', async () => {
  const { clock, watch, asked } = link();
  watch.open();
  watch.lost();
  await clock.run(5000);
  const count = async ms => { const before = asked(); await clock.run(ms); return asked() - before; };
  const early = await count(20_000);
  assert.ok(early >= 15 && early <= 20, String(early));
  await clock.run(watchTimes.slowAfter);
  const late = await count(20_000);
  assert.ok(late >= 3 && late <= 4, String(late));
});

// ── 요청 ──
async function requests(t, name) {
  const client = await import('../public/api-client.js?waiting-' + name);
  const clock = fakeClock(), sent = [], calls = [];
  let answer = () => Response.json({ ok: true });
  t.mock.method(globalThis, 'fetch', async (url, options) => {
    if (url === '/api/local-auth/status') return Response.json({ authenticated: true });
    sent.push([options.method, url]);
    calls.push(options);
    return answer(options);
  });
  const watch = client.watchConnection({ offlineAfter, changed() {}, revive() {}, hidden: () => false, ...clock });
  return { api: client.api, calls, clock, sent, watch, reply: next => { answer = next; } };
}

test('끊긴 동안 바꾸는 요청은 보내지 않아 나중에 한꺼번에 실행되지 않고, 읽는 요청과 확인은 보낸다', async t => {
  const { api, sent, watch, reply } = await requests(t, 'unsent');
  reply(() => { throw TypeError('Failed to fetch'); });
  for (let i = 0; i < 2; i++) await api('/api/rooms').catch(() => {});
  assert.equal(watch.offline(), true);
  sent.length = 0;
  const error = await api('/api/rooms/r/message', { text: '고쳐 주세요' }).catch(value => value);
  assert.deepEqual([error.code, error.unsent, sent], ['OFFLINE', true, []]);
  assert.match(error.message, /연결되면 다시 시도하세요/u);
  assert.equal(await watch.retry(), false);
  reply(() => Response.json({ version: '1' }));
  assert.equal(await watch.retry(), true);
  assert.equal(watch.offline(), false, '확인에 답이 오면 이어진 것이다');
  assert.deepEqual(sent, [['GET', '/api/version'], ['GET', '/api/version']]);
  await api('/api/rooms/r/message', { text: '고쳐 주세요' });
  assert.deepEqual(sent.at(-1), ['POST', '/api/rooms/r/message']);
});

test('앞단의 서버가 호스트 대신 보낸 502는 닿지 못한 것이고, 호스트가 거절한 답은 이어진 것이다', async t => {
  const { api, watch, reply } = await requests(t, 'gateway');
  reply(() => Response.json({ error: '안 됩니다.' }, { status: 500 }));
  for (let i = 0; i < 3; i++) assert.equal((await api('/api/rooms').catch(error => error)).status, 500);
  assert.equal(watch.offline(), false);
  reply(() => new Response('Bad gateway', { status: 502 }));
  for (let i = 0; i < 2; i++) assert.equal((await api('/api/rooms').catch(error => error)).code, 'OFFLINE');
  assert.equal(watch.offline(), true);
});

test('멈춘 호스트에 걸린 읽기는 끊겼다고 정할 때 버려, 돌아온 뒤의 요청이 막히지 않는다', async t => {
  const { api, clock, watch, reply } = await requests(t, 'frozen');
  reply(({ signal }) => new Promise((_, reject) => signal.addEventListener('abort', () => reject(signal.reason))));
  let error;
  api('/api/rooms/r').catch(value => { error = value; });
  await clock.run(15_000);
  assert.equal(error, undefined);
  await clock.run(5000);
  assert.deepEqual([watch.offline(), error?.code, error?.message], [true, 'OFFLINE', awayText]);
});

// 브라우저는 같은 주소로 먼저 물은 것이 캐시에 걸려 있으면 다음 것을 보내지 않아, 돌아온 호스트를 3초 가까이 몰랐습니다.
test('호스트에 따로 묻는 것은 캐시를 거치지 않고, 답이 오기 시작한 읽기는 내용이 길어도 버리지 않는다', async t => {
  const { api, calls, clock, watch, reply } = await requests(t, 'long-body');
  reply(() => { throw TypeError('Failed to fetch'); });
  for (let i = 0; i < 2; i++) await api('/api/rooms').catch(() => {});
  await watch.retry();
  assert.deepEqual(calls.map(call => call.cache), [undefined, undefined, 'no-store']);
  reply(() => ({ ok: true, status: 200, json: () => new Promise(resolve => clock.later(() => resolve({ id: 'r' }), 5000)) }));
  let room;
  api('/api/rooms/r').then(value => { room = value; });
  await clock.run(5000);
  assert.deepEqual([room, calls.at(-1).signal.aborted, watch.offline()], [{ id: 'r' }, false, false]);
});

test('보낸 뒤에 끊긴 요청은 마치지 못했다고 하고, 끊긴 동안의 요청은 모두 연결되면 지울 수 있는 말로 실패한다', async t => {
  const { api, reply } = await requests(t, 'away-text');
  reply(() => { throw TypeError('Failed to fetch'); });
  const text = async (...request) => (await api(...request).catch(error => error)).message;
  assert.equal(await text('/api/rooms/r/message', { text: '고쳐 주세요' }), '연결이 끊겨 요청을 마치지 못했습니다. 다시 시도하세요.');
  assert.deepEqual([await text('/api/rooms'), await text('/api/rooms'), await text('/api/rooms/r/message', {})], [awayText, awayText, awayText]);
});

// ── 저장해 둔 연결로 화면을 여는 때 ──
test('전에 연결한 브라우저는 호스트에 닿지 못해도 화면을 열고, 다시 닿으면 확인을 마친다', async t => {
  const token = 'saved-token';
  const saved = new Map([['quorum.nativeBrowser.v1', JSON.stringify({ token })]]);
  globalThis.localStorage = { getItem: key => saved.get(key) ?? null, setItem: (key, value) => saved.set(key, value), removeItem: key => saved.delete(key) };
  t.after(() => { delete globalThis.localStorage; });
  const client = await import('../public/api-client.js?waiting-start');
  let answer = () => { throw TypeError('Failed to fetch'); };
  t.mock.method(globalThis, 'fetch', async () => answer());
  await assert.rejects(client.startNativeSession('another-token'), /Failed to fetch/u, '연결 창에서 온 새 토큰은 확인해야 한다');
  assert.equal(await client.startNativeSession(token), true);
  await assert.rejects(client.confirmNativeSession(), /Failed to fetch/u);
  answer = () => Response.json({ authenticated: false });
  assert.equal(await client.confirmNativeSession(), false, '그사이 연결이 풀렸다');
  answer = () => Response.json({ authenticated: true, ticket: 'read' });
  assert.equal(await client.confirmNativeSession(), true);
  assert.match(client.authUrl('/api/rooms/r/events'), /qa=read$/u);
  answer = () => { throw Error('다시 묻지 않는다'); };
  assert.equal(await client.confirmNativeSession(), true);
  assert.match(app, /rooms = await api\('\/api\/rooms'\);\n {2}if \(!await confirmNativeSession\(\)\) location\.reload\(\);/u);
});

// ── 세션을 여는 동안 ──
function page(t, { room = 'a', offline = false, studioPage = false } = {}) {
  const doc = fakeDocument(), clock = fakeClock(), store = new Map();
  globalThis.document = doc;
  t.after(() => { delete globalThis.document; });
  const boxes = Object.fromEntries(['workspace-head', 'conversation-stage', 'composer-area', 'sidebar'].map(name => [name, doc.element('section', { className: name })]));
  boxes['workspace-head'].append(...['toggle-rooms', 'room-title', 'show-result'].map(id => doc.element('button', { id })));
  boxes['conversation-stage'].append(doc.element('div', { id: 'messages' }), doc.element('div', { id: 'opening' }));
  boxes['composer-area'].append(doc.element('textarea', { id: 'draft' }), doc.element('button', { id: 'permission' }));
  boxes.sidebar.append(doc.element('button', { id: 'row' }));
  doc.body.append(...Object.values(boxes), ...['connection-banner', 'connection-lost', 'connection-kept', 'connection-retry', 'worktree-select', 'computer-use'].map(id => doc.element('div', { id })));
  doc.getElementById('connection-lost').textContent = 'Quorum과 연결이 끊겼습니다.';
  doc.body.append(doc.element('p', { id: 'rooms-failed' }), doc.element('p', { id: 'code-status', role: 'status' }));
  doc.getElementById('opening').append(...['opening-spinner', 'opening-text', 'opening-reason'].map(id => doc.element('p', { id })), doc.element('button', { id: 'opening-retry' }));
  const names = { a: '결제 오류', b: '배송비 계산', c: '환불 화면' };
  let drawer = '';
  const log = { asked: [], drawn: [], rested: [], composer: 0, seen: 0, reloads: 0, said: [], agents: 0, next: 0 };
  const asked = new Map(), clicks = [];
  const scope = {
    $: doc.getElementById, document: doc, window: { addEventListener: (type, listener) => { if (type === 'click') clicks.push(listener); } }, location: { reload: () => { log.reloads += 1; } },
    sessionStorage: { getItem: key => store.get(key) ?? null, setItem: (key, value) => store.set(key, value) }, localStorage: { getItem: () => null, setItem() {} }, performance: { now: clock.now },
    setTimeout: clock.later, clearTimeout: clock.cancel, busyAfter, followAfter, slowAfter, awayText, guard: { again: field => log.rested.push(field.id) }, staticPreview: false, studioPage, roomsRead: true,
    rooms: Object.keys(names).map(id => ({ id, name: names[id] })), room: room && { id: room, name: names[room], messages: [], history: [] },
    opening: null, followTimer: 0, switched: 0, composerTaskId: '', composerError: '', acceptedRun: undefined, drafts: new Map(), collapsedProjects: new Set(),
    byId: (list, id) => list.find(item => item.id === id), route: id => '/api/rooms/' + id, draftScope: (id, task) => (task ? id + ':' + task : id), taskById: id => (id ? { id } : undefined),
    keepDraft: (key, text) => { if (key) scope.drafts.set(key, text); }, savedDraft: key => scope.drafts.get(key) || '',
    statusText: (element, text) => { element.textContent = text; }, createStatusIcon: () => doc.createElement('i'), drawers: { current: () => drawer },
    hostLink: { offline: () => offline, retry: async () => !offline, rest() {} }, replaceRooms: list => { scope.rooms = list; }, projectKeyForRoom: () => '', planScope: '', readHidden: undefined,
    api: path => { const id = path.split('/').at(-1); log.asked.push(id); return new Promise((resolve, reject) => asked.set(id, { resolve, reject })); },
    renderRooms: () => { log.row = (scope.opening || scope.room)?.id; }, render: () => { if (!scope.opening) { log.drawn.push(scope.room?.id); doc.getElementById('room-title').textContent = scope.room?.name; } },
    markSeen: () => { log.seen += 1; }, speak: text => log.said.push(text), renderAgentStates: () => { log.agents += 1; }, openNextRoom: () => { log.next += 1; }, startWriting: () => doc.getElementById('draft').focus(),
    renderAttention() {}, renderComposer: () => { log.composer += 1; }, restChat() {}, fitDraft() {}, togglePanel: panel => { drawer = panel || ''; }, closeRoomDialogs() {}, clearContinuation() {}, connectRoom() {}, fetchGitInfo() {}, refreshConnections() {}, recoverLiveConnection() {}, codeUi: { reread: () => log.said.push('코드 다시 읽기') },
  };
  scope.draftPlace = runPart(app.match(/\nconst draftPlace = (.*);\n/)[1], scope);
  const waiting = part('\n// opening은 { id,', '// 기다리는 동안 끝');
  Object.assign(scope, runPart('(() => {' + part('async function selectRoom(') + waiting + '\nreturn { selectRoom, showOpening, endOpening, backToRoom, failOpening, openingGone, reopenLost, keepEarlyText, renderOpening, showConnection, revived, reopenPage, unsent }; })()', scope));
  const $ = doc.getElementById;
  const draft = $('draft');
  if (scope.room) scope.render();
  log.drawn.length = 0;
  return {
    $, boxes, clock, doc, draft, log, scope,
    shown: () => doc.body.classList.contains('is-opening'), title: () => $('room-title').textContent, text: () => $('opening-text').textContent,
    answer: async (id, extra) => { asked.get(id).resolve({ id, name: names[id], messages: [], history: [], ...extra }); await settled(); await settled(); },
    refuse: async (id, error) => { asked.get(id).reject(Object.assign(Error(error.message || ''), error)); await settled(); await settled(); },
    press: target => { const event = { target, prevented: false, preventDefault() { this.prevented = true; }, stopImmediatePropagation() { this.stopped = true; } }; for (const listener of clicks) listener(event); return event.prevented; },
    setOffline: value => { offline = value; scope.showConnection(value); },
  };
}

test('60ms 안에 온 대화는 줄과 이름까지 한 번에 바뀌고, 300ms 안에 온 대화는 빈 화면을 거치지 않는다', async t => {
  const view = page(t);
  view.scope.selectRoom('b');
  await view.clock.run(followAfter - 1);
  assert.deepEqual([view.title(), view.scope.opening], ['결제 오류', null]);
  await view.answer('b');
  assert.deepEqual([view.title(), view.log.row, view.log.drawn], ['배송비 계산', 'b', ['b']]);
  await view.clock.run(1000);
  assert.deepEqual([view.scope.opening, view.shown()], [null, false], '늦게 따라가려던 것도 그만둔다');

  view.scope.selectRoom('c');
  await view.clock.run(busyAfter - 1);
  assert.deepEqual([view.title(), view.log.row, view.shown(), view.text(), view.log.drawn], ['환불 화면', 'c', false, '', ['b']], '앞 대화는 그대로 있다');
  await view.answer('c');
  assert.deepEqual([view.log.drawn, view.shown()], [['b', 'c'], false]);
});

test('300ms가 지나면 앞 대화를 가리고 불러오는 중이라고 알리며, 대화가 오면 사라진다', async t => {
  const view = page(t);
  view.scope.selectRoom('b');
  await view.clock.run(busyAfter);
  assert.deepEqual([view.shown(), view.text(), view.$('messages').getAttribute('aria-busy'), view.$('opening-retry').hidden], [true, '대화를 불러오는 중입니다.', 'true', true]);
  assert.deepEqual([view.log.drawn, view.log.seen], [[], 0], '보이지 않은 대화를 본 것으로 적지 않는다');
  await view.clock.run(3000);
  await view.answer('b');
  assert.deepEqual([view.shown(), view.text(), view.$('messages').hasAttribute('aria-busy'), view.log.drawn, view.log.seen], [false, '', false, ['b'], 1]);
});

test('여는 동안 쓴 글은 여는 세션에, 앞 세션의 글은 앞 세션에 남는다', async t => {
  const view = page(t);
  const { draft, scope } = view;
  draft.value = '결제에 쓰던 글';
  scope.drafts.set('b', '배송비에 쓰던 글');
  scope.selectRoom('b');
  await view.clock.run(followAfter);
  assert.deepEqual([draft.value, scope.draftPlace(), view.doc.activeElement === draft], ['배송비에 쓰던 글', 'b', true]);
  draft.value = '배송비에 이어 쓴 글';
  scope.keepDraft(scope.draftPlace(), draft.value);
  await view.clock.run(1000);
  await view.answer('b');
  assert.deepEqual([draft.value, scope.drafts.get('a'), scope.drafts.get('b')], ['배송비에 이어 쓴 글', '결제에 쓰던 글', '배송비에 이어 쓴 글']);
});

test('기다리던 대화가 오면 그동안 초점을 받은 입력창에 알려 처음부터 다시 쉬게 한다', async t => {
  const view = page(t);
  view.scope.selectRoom('b');
  await view.answer('b');
  assert.deepEqual(view.log.rested, [], '바로 온 대화는 그때 초점을 준다');
  view.scope.selectRoom('c');
  await view.clock.run(1000);
  assert.deepEqual([view.doc.activeElement === view.draft, view.log.rested], [true, []]);
  await view.answer('c');
  assert.deepEqual(view.log.rested, ['draft']);
});

test('화면을 여는 동안 쓴 글은 그 세션이 없으면 새 세션의 글에 붙고, 있던 글을 덮지 않는다', async t => {
  const early = (id, text, kept = '', stored = '') => {
    const { draft, scope } = page(t, { room: null });
    scope.drafts.set('new', kept).set('gone', stored);
    scope.showOpening(id);
    const before = draft.value;
    if (text !== undefined) draft.value = text;
    scope.keepEarlyText(before);
    return [scope.drafts.get('new'), scope.drafts.get('gone'), draft.value];
  };
  assert.deepEqual(early('gone', '시작 중에 쓴 글'), ['시작 중에 쓴 글', '', '시작 중에 쓴 글']);
  assert.deepEqual(early('gone', '시작 중에 쓴 글', '전에 쓰던 글'), ['전에 쓰던 글\n\n시작 중에 쓴 글', '', '전에 쓰던 글\n\n시작 중에 쓴 글']);
  assert.deepEqual(early('gone', undefined, '전에 쓰던 글', '지운 세션의 글'), ['전에 쓰던 글', '지운 세션의 글', '지운 세션의 글'], '쓰지 않은 글은 옮기지 않는다');
  assert.deepEqual(early('b', '배송비에 쓴 글', '전에 쓰던 글'), ['전에 쓰던 글', '', '배송비에 쓴 글']);
  assert.match(app, /roomsRead = true;\n {2}keepEarlyText\(draftBefore\);\n {2}renderRooms\(\);/u);
});

test('8초가 지나도 여는 중이면 평소보다 오래 걸린다고 한 줄을 더 적고, 다시 누르면 새로 센다', async t => {
  const view = page(t);
  const { $, clock, log, scope } = view;
  const second = () => $('opening-reason').textContent;
  scope.selectRoom('b');
  await clock.run(followAfter + slowAfter - 1);
  assert.deepEqual([view.text(), second()], ['대화를 불러오는 중입니다.', '']);
  await clock.run(1);
  assert.deepEqual([view.text(), second(), log.said], ['대화를 불러오는 중입니다.', '평소보다 오래 걸립니다.', ['평소보다 오래 걸립니다.']]);
  await view.refuse('b', { status: 500, message: '기록을 읽지 못했습니다.' });
  assert.equal(second(), '기록을 읽지 못했습니다.');
  $('opening-retry').onclick();
  await clock.run(slowAfter - 1);
  assert.equal(second(), '');
  await clock.run(1);
  assert.equal(second(), '평소보다 오래 걸립니다.');
  scope.selectRoom('c');
  assert.equal(second(), '', '다른 세션은 처음부터 센다');
  await view.answer('c');
  await clock.run(20_000);
  assert.deepEqual([second(), log.said.length], ['', 2]);
  assert.match(css, /\n\.opening-reason \{[^}]*min-height: 20px;/u, '늦게 적혀도 첫 줄이 움직이지 않는다');
});

test('여는 중인 세션을 또 누르면 다시 묻지 않고 하던 요청을 기다리며, 걸린 시간도 이어서 센다', async t => {
  const view = page(t);
  const { $, clock, log, scope } = view;
  scope.selectRoom('b');
  await clock.run(5000);
  $('row').focus();
  scope.selectRoom('b');
  await clock.run(followAfter);
  assert.deepEqual([log.asked, view.doc.activeElement === view.draft], [['b'], true]);
  await clock.run(slowAfter - 5000);
  assert.equal($('opening-reason').textContent, '평소보다 오래 걸립니다.', '처음 누른 때부터 센다');
  await view.answer('b');
  assert.deepEqual([log.drawn, view.shown(), log.rested], [['b'], false, ['draft']], '한 번만 연다');

  // 실패한 뒤에 누른 것과 실행을 찾아 여는 것은 새로 묻습니다.
  scope.selectRoom('c');
  await clock.run(1000);
  await view.refuse('c', { status: 500, message: '기록을 읽지 못했습니다.' });
  scope.selectRoom('c');
  await view.answer('c');
  assert.deepEqual([log.asked, log.drawn], [['b', 'c', 'c'], ['b', 'c']]);
  scope.selectRoom('a');
  await clock.run(1000);
  scope.selectRoom('a', { runId: 'new' });
  assert.deepEqual(log.asked, ['b', 'c', 'c', 'a', 'a']);
});

test('여는 화면이 이미 나왔으면 목록에서 고른 뒤 답을 기다리지 않고 목록을 닫는다', async t => {
  for (const second of ['c', 'b']) {
    const view = page(t);
    const { clock, scope } = view;
    scope.togglePanel('sidebar');
    scope.selectRoom('b');
    await clock.run(busyAfter);
    assert.deepEqual([scope.drawers.current(), view.shown()], ['', true]);
    scope.togglePanel('sidebar');
    scope.selectRoom(second);
    await clock.run(followAfter);
    assert.deepEqual([scope.drawers.current(), view.shown(), view.doc.activeElement === view.draft], ['', true, true], second);
    // 사용자가 목록을 보는 동안 스스로 다시 여는 것은 목록을 닫지 않습니다.
    scope.togglePanel('sidebar');
    scope.selectRoom(second, { again: true });
    await clock.run(followAfter);
    assert.equal(scope.drawers.current(), 'sidebar');
  }
});

test('여는 중에 앞 세션을 누르면 답을 기다리지 않고 바로 돌아가고, 다른 세션을 누르면 그 세션만 열린다', async t => {
  const view = page(t);
  const { draft, scope } = view;
  scope.composerTaskId = 't1';
  draft.value = '작업에 쓰던 글';
  scope.selectRoom('b');
  await view.clock.run(busyAfter);
  assert.deepEqual([view.shown(), scope.composerTaskId], [true, '']);
  scope.selectRoom('a');
  assert.deepEqual([view.shown(), view.title(), view.log.row, view.log.drawn, draft.value, scope.composerTaskId], [false, '결제 오류', 'a', ['a'], '작업에 쓰던 글', 't1']);
  await view.answer('b');
  assert.equal(scope.room.id, 'a', '늦게 온 답은 버린다');

  scope.selectRoom('b');
  await view.clock.run(100);
  scope.selectRoom('c');
  assert.equal(view.title(), '환불 화면', '이미 여는 중이면 바로 따라간다');
  await view.answer('b');
  await view.answer('c');
  assert.equal(scope.room.id, 'c');
  assert.deepEqual(view.log.drawn, ['a', 'c']);
});

test('여는 동안에는 보낼 수 없고, 앞 세션의 단추를 눌러도 아무 일이 없다', async t => {
  const off = sendControls({ opening: true, hasRoom: true, running: true, text: '보낼 글' });
  assert.deepEqual([off.sendDisabled, off.stopHidden, off.stopDisabled], [true, true, true]);
  assert.match(part("$('composer').onsubmit", '\n};'), /preventDefault\(\);\n {2}if \(opening\) return;/u, 'Enter로도 보내지 않는다');
  const view = page(t);
  const { $, boxes, press } = view;
  assert.equal(press($('show-result')), false);
  view.scope.selectRoom('b');
  await view.clock.run(followAfter);
  assert.equal(view.shown(), false);
  assert.deepEqual(['show-result', 'permission', 'messages'].map(id => press($(id))), [true, true, true], '앞 대화가 아직 보여도 누를 수 없다');
  assert.deepEqual(['toggle-rooms', 'draft', 'opening-retry', 'row'].map(id => press($(id))), [false, false, false, false]);
  await view.answer('b');
  assert.equal(press(boxes['conversation-stage']), false);
});

test('열지 못하면 고른 줄을 그대로 두고 까닭과 다시 불러오기를 보이며, 다시 누른 것은 0.5초 동안 보인다', async t => {
  const view = page(t);
  const { $, log, scope } = view;
  scope.selectRoom('b');
  await view.clock.run(100);
  await view.refuse('b', { status: 500, message: '기록을 읽지 못했습니다.' });
  assert.deepEqual([view.shown(), view.text(), $('opening-reason').textContent, $('opening-retry').hidden, log.row, view.title()],
    [true, '대화를 불러오지 못했습니다.', '기록을 읽지 못했습니다.', false, 'b', '배송비 계산']);
  assert.equal($('messages').hasAttribute('aria-busy'), false);
  $('opening-retry').onclick();
  assert.deepEqual([log.asked, view.text()], [['b', 'b'], '대화를 불러오는 중입니다.']);
  await view.refuse('b', { status: 500, message: 'STORAGE' });
  await view.clock.run(499);
  assert.equal(view.text(), '대화를 불러오는 중입니다.');
  await view.clock.run(1);
  assert.deepEqual([view.text(), $('opening-reason').textContent], ['대화를 불러오지 못했습니다.', ''], '호스트가 보낸 코드는 적지 않는다');
  $('opening-retry').onclick();
  await view.answer('b');
  assert.deepEqual([view.shown(), scope.room.id], [false, 'b']);
});

test('고른 세션이 지워졌으면 보던 세션으로 돌아가 까닭을 말하고, 보던 세션이 없으면 다음 세션을 연다', async t => {
  const view = page(t);
  view.scope.selectRoom('b');
  await view.clock.run(100);
  await view.refuse('b', { status: 404, message: '없는 세션' });
  assert.deepEqual([view.title(), view.scope.composerError, view.scope.rooms.map(item => item.id), view.log.next], ['결제 오류', '고른 세션은 삭제되어 열 수 없습니다.', ['a', 'c'], 0]);
  // 답보다 소식이 먼저 오면 그때 돌아가고, 늦게 온 답은 버린다.
  const told = page(t);
  told.scope.selectRoom('b');
  await told.clock.run(1000);
  await told.scope.openingGone('b');
  await told.answer('b');
  assert.deepEqual([told.title(), told.shown(), told.scope.room.id, told.scope.composerError, told.log.next], ['결제 오류', false, 'a', '고른 세션은 삭제되어 열 수 없습니다.', 0]);
  const first = page(t, { room: null });
  first.scope.selectRoom('b');
  await first.clock.run(100);
  await first.refuse('b', { status: 404, message: '없는 세션' });
  assert.equal(first.log.next, 1);
});

test('연결이 끊긴 동안 고른 세션은 연결되면 스스로 열리고, 띠는 보던 내용이 없을 때 그대로 있다고 하지 않는다', async t => {
  const view = page(t);
  const { $, log, scope } = view;
  view.setOffline(true);
  assert.deepEqual([$('connection-banner').hidden, $('connection-kept').hidden, log.said.at(-1), log.agents], [false, false, 'Quorum과 연결이 끊겼습니다.', 1]);
  scope.composerError = scope.unsent;
  scope.selectRoom('b');
  await view.clock.run(100);
  await view.refuse('b', { code: 'OFFLINE', message: '연결이 끊겨 요청을 마치지 못했습니다.' });
  assert.deepEqual([view.text(), $('opening-reason').textContent, $('connection-kept').hidden], ['대화를 불러오지 못했습니다.', '연결되면 자동으로 다시 불러옵니다.', true]);
  scope.composerError = scope.unsent;
  view.setOffline(false);
  assert.deepEqual([$('connection-banner').hidden, log.said.at(-1), log.agents, log.asked, scope.composerError], [true, '다시 연결했습니다.', 2, ['b', 'b'], '']);
  await view.answer('b');
  assert.deepEqual([view.shown(), scope.room.id], [false, 'b']);
});

test('끊긴 동안 하지 못했다는 말은 연결되면 사라지고, 보던 세션을 말없이 다시 읽은 것은 실패해도 적지 않는다', async t => {
  const view = page(t);
  const { $, scope } = view;
  view.setOffline(true);
  scope.selectRoom('a');
  await view.refuse('a', { code: 'OFFLINE', message: awayText });
  assert.equal(scope.composerError, '');
  scope.selectRoom('a', { runId: 'r1' });
  await view.refuse('a', { code: 'OFFLINE', message: awayText });
  assert.equal(scope.composerError, awayText, '기록을 열려던 것은 말한다');
  $('code-status').textContent = awayText;
  const row = view.doc.element('li', { className: 'form-error' });
  view.doc.body.append(row);
  row.textContent = awayText;
  view.setOffline(false);
  assert.deepEqual([scope.composerError, $('code-status').textContent, row.textContent], ['', '', '']);
  assert.ok(view.log.said.includes('코드 다시 읽기'));
  scope.composerError = $('code-status').textContent = '기록을 읽지 못했습니다.';
  view.setOffline(true);
  view.setOffline(false);
  assert.deepEqual([scope.composerError, $('code-status').textContent], ['기록을 읽지 못했습니다.', '기록을 읽지 못했습니다.'], '호스트가 말한 까닭은 남는다');
});

test('끊긴 동안 읽지 못한 코드 목록과 파일은 연결되면 다시 읽어, 빈자리로 남지 않는다', async t => {
  const doc = fakeDocument();
  globalThis.document = doc;
  t.after(() => { delete globalThis.document; });
  doc.body.append(...['code-tree-list', 'code-file-viewer', 'code-file-head'].map(id => doc.element('div', { id })));
  let answer = () => { throw Error(awayText); };
  const asked = [];
  const code = createCodeController({
    $: doc.getElementById, node: doc.node, button: doc.button, route: () => '/r', getRoom: () => ({ id: 'a', workspace: '/p' }), isRunning: () => false, isSending: () => false,
    statusText() {}, api: async path => { asked.push(path); return answer(path); },
  });
  await code.loadTree('src');
  await code.loadFile('src/cart.js');
  asked.length = 0;
  answer = path => (path.includes('/tree') ? { entries: [{ kind: 'file', name: 'cart.js', path: 'src/cart.js' }] } : { path: 'src/cart.js', startLine: 1, endLine: 1, totalLines: 1, lines: [{ num: 1, text: 'export {}' }] });
  code.reread();
  await settled();
  assert.deepEqual([asked.length, doc.querySelectorAll('.form-error').length], [2, 0]);
  assert.match(doc.getElementById('code-tree-list').textContent + doc.getElementById('code-file-viewer').textContent, /cart\.js.*export/su);
  code.reread();
  await settled();
  assert.equal(asked.length, 2, '읽은 것은 다시 읽지 않는다');
});

test('띠가 나오기 전에 닿지 못한 세션도 띠와 같은 말로 까닭을 적는다', async t => {
  for (const [studioPage, reason] of [[false, 'Quorum과 연결이 끊겼습니다.'], [true, 'Mac의 Quorum과 연결이 끊겼습니다.']]) {
    const view = page(t, { studioPage });
    view.scope.selectRoom('b');
    await view.clock.run(100);
    await view.refuse('b', { code: 'OFFLINE', message: awayText });
    assert.deepEqual([view.text(), view.$('opening-reason').textContent], ['대화를 불러오지 못했습니다.', reason]);
  }
});

test('짝지은 기기에서는 어느 컴퓨터에 닿지 않는지 말한다', t => {
  const view = page(t, { studioPage: true });
  view.setOffline(true);
  assert.deepEqual([view.$('connection-lost').textContent, view.log.said.at(-1)], ['Mac의 Quorum과 연결이 끊겼습니다.', 'Mac의 Quorum과 연결이 끊겼습니다.']);
});

test('여는 중에 연결이 끊기면 멈춘 호스트의 늦은 답을 기다리지 않는다', async t => {
  const view = page(t);
  view.scope.selectRoom('b');
  await view.clock.run(3000);
  view.setOffline(true);
  assert.equal(view.text(), '대화를 불러오지 못했습니다.');
  await view.answer('b');
  assert.equal(view.scope.room.id, 'a');
  view.setOffline(false);
  await view.answer('b');
  assert.equal(view.scope.room.id, 'b');
});

test('화면을 처음 여는 데 실패하면 가운데에 말하고, 다시 이어지면 10초에 한 번까지만 스스로 다시 연다', async t => {
  const view = page(t, { room: null, offline: true });
  const { $, log, scope } = view;
  scope.roomsRead = false;
  scope.showOpening('');
  await view.clock.run(100);
  scope.failOpening(Object.assign(Error(), { code: 'OFFLINE' }), { start: true });
  assert.deepEqual([view.shown(), view.text(), $('opening-retry').hidden, $('connection-banner').hidden, view.title()], [true, 'Quorum을 불러오지 못했습니다.', false, true, 'Quorum']);
  assert.deepEqual([$('opening-reason').textContent, $('rooms-failed').hidden, log.agents], ['Quorum이 실행 중인지 확인한 뒤 다시 불러오세요.', false, 1]);
  await $('opening-retry').onclick();
  assert.equal(log.reloads, 0);
  await view.clock.run(500);
  assert.equal(view.text(), 'Quorum을 불러오지 못했습니다.');
  scope.revived(true);
  await view.clock.run(1000);
  assert.equal(log.reloads, 1);
  scope.revived(true);
  await view.clock.run(1000);
  assert.equal(log.reloads, 1);
  // 목록을 읽지 못하면 첫 화면(프로젝트 폴더 열기)이 아니라 이 상태로 남는다.
  assert.match(app.slice(app.indexOf("showOpening(linkedId || persisted || '');")), /\} catch \(error\) \{\n {2}checking = false;\n {2}if \(!opening\) throw error;\n {2}failOpening\(error, \{ start: true \}\);\n\}/u);
});

// 호스트가 까닭을 문장으로 보냈으면 그 문장을 적고, 목록까지 읽은 뒤에 실패했으면 목록 자리에는 적지 않습니다.
test('화면을 처음 열 때 호스트가 말한 까닭은 그대로 적고, 읽은 목록은 읽지 못했다고 하지 않는다', t => {
  const { $, scope } = page(t, { room: null });
  scope.showOpening('b');
  scope.failOpening(Object.assign(Error('기록 폴더를 읽지 못했습니다.'), { status: 500 }), { start: true });
  assert.deepEqual([$('opening-reason').textContent, $('rooms-failed').hidden], ['기록 폴더를 읽지 못했습니다.', true]);
});

const constant = (name, scope) => runPart(app.match(new RegExp(`\\nconst ${name} = (.*);\\n`, 'u'))[1], scope);
const state = ({ offline = false, opening = null } = {}) => {
  const scope = { hostLink: { offline: () => offline }, opening };
  return { ...scope, hostUnknown: constant('hostUnknown', scope), writeAhead: constant('writeAhead', scope) };
};
test('연결이 끊긴 동안과 처음 여는 데 실패한 화면에서 에이전트의 상태는 마지막으로 안 것이 아니라 확인할 수 없음이다', () => {
  const doc = fakeDocument();
  const links = [{ id: 'claude', installed: true, loggedIn: true }];
  const pill = doc.element('span', { className: 'engine-pill' });
  pill.dataset.engine = 'claude';
  doc.body.append(doc.element('div', { id: 'engine-dots' }));
  doc.getElementById('engine-dots').append(pill);
  const seen = where => {
    const scope = { ...state(where), $: id => doc.getElementById(id) || doc.element('span'), document: doc, links, checking: false, agentIds: ['claude'], people: { claude: { name: '클로' } }, byId: (list, id) => list.find(item => item.id === id), t: key => key, statusText() {}, earliestBillingAlert: () => null };
    for (const name of ['engineBroken', 'engineReady']) scope[name] = constant(name, scope);
    for (const name of ['connectionLabel', 'engineNotice', 'renderEngineStrip']) scope[name] = runPart(part(`function ${name}(`), scope);
    scope.renderEngineStrip();
    return [scope.connectionLabel('claude'), pill.classList.contains('is-ok')];
  };
  assert.deepEqual(seen(), ['연결됨', true]);
  assert.deepEqual(seen({ opening: { id: 'b' } }), ['연결됨', true]);
  assert.deepEqual(seen({ offline: true }), ['확인할 수 없음', false]);
  assert.deepEqual(seen({ opening: { start: true, error: Error() } }), ['확인할 수 없음', false]);
});

test('보낼 수 없는 동안 빈 입력란은 미리 써 두라고 하고 아래 안내는 자리만 남기며, 여는 동안에는 그대로다', () => {
  const doc = fakeDocument();
  const line = doc.element('span', { className: 'composer-hint-line' });
  doc.body.append(line);
  line.append(doc.element('span', { id: 'composer-hint' }));
  const draw = part('function renderRequestTools(').match(/\n( {2}\$\('composer-hint'\)\.parentElement.*;)\n/u)[1];
  const placeholder = part('function renderTargets(').match(/\n {2}\$\('draft'\)\.placeholder = ([\s\S]*?);\n/u)[1];
  const seen = where => {
    const scope = { ...state(where), $: doc.getElementById, room: { id: 'a' }, task: undefined, running: () => false, draftPlaceholder, narrowScreen: { matches: false } };
    runPart('(() => {' + draw + '})()', scope);
    return [runPart(placeholder, scope), line.classList.contains('is-away')];
  };
  const usual = [draftPlaceholder({ agentName: '', narrow: false }), false], away = ['미리 써 두세요. 연결되면 보낼 수 있습니다.', true];
  assert.deepEqual([seen(), seen({ opening: { id: 'b' } })], [usual, usual]);
  assert.deepEqual([seen({ offline: true }), seen({ opening: { id: 'b', error: Error() } }), seen({ opening: { start: true, error: Error() } })], [away, away, away]);
  assert.match(css, /\n\.composer-hint-line\.is-away \{ visibility: hidden; \}/u);
});

test('연결이 돌아왔을 때 보던 세션이 지워졌으면 다음 세션을 열고, 조용하던 연결은 새로 잇는다', async () => {
  const log = [];
  const scope = {
    staticPreview: false, room: { id: 'a' }, rooms: [], opening: null, lastRecoverAt: 0, lastStreamBeat: 0, stream: { readyState: 1, close: () => log.push('닫음') }, EventSource: { OPEN: 1 },
    byId: (list, id) => list.find(item => item.id === id), route: id => '/api/rooms/' + id, api: async path => (path === '/api/rooms' ? scope.listed : {}), handleServerVersion: () => false,
    replaceRooms: list => { scope.rooms = list; }, openNextRoom: () => log.push('다음'), takeRoom: () => false, connectRoom: id => log.push('이음 ' + id), reopenLost: () => log.push('다시 열기'), streamQuiet: Number(app.match(/\nconst streamQuiet = ([\d_]+);/)[1].replace('_', '')),
  };
  const recover = runPart(part('async function recoverLiveConnection('), scope);
  scope.listed = [{ id: 'b' }];
  await recover();
  assert.deepEqual(log.splice(0), ['다음']);
  Object.assign(scope, { lastRecoverAt: 0, listed: [{ id: 'a' }], lastStreamBeat: Date.now() - watchTimes.ping });
  await recover();
  assert.deepEqual(log.splice(0), ['다시 열기'], '신호를 기다리는 연결은 그대로 둔다');
  Object.assign(scope, { lastRecoverAt: 0, lastStreamBeat: Date.now() - watchTimes.ping - watchTimes.late - 1 });
  await recover();
  assert.deepEqual(log.splice(0), ['다시 열기', '닫음', '이음 a']);
  // 오류로 답한 연결은 정한 때에 다시 잇습니다. 그동안 읽기만 합니다.
  Object.assign(scope, { lastRecoverAt: 0 });
  scope.stream.readyState = 2;
  await recover({ rejoin: false });
  assert.deepEqual(log.splice(0), ['다시 열기']);
  Object.assign(scope, { lastRecoverAt: 0, room: null, opening: { id: 'b' } });
  await recover();
  assert.deepEqual(log, ['다시 열기'], '처음 여는 세션도 이어서 연다');
});

// ── 자리와 모양 ──
const rule = (source, selector) => {
  const from = source.indexOf('\n' + selector + ' {') + 1 || source.indexOf('  ' + selector + ' {') + 2;
  assert.notEqual(from, 1, selector);
  return source.slice(from, source.indexOf('}', from));
};

test('연결 띠는 머리 줄 아래에 겹쳐 놓여 대화를 밀지 않고, 높이는 36이며 터치에서 44, 좁은 창에서 두 줄 52다', () => {
  assert.match(rule(css, '.connection-place'), /position: relative;.*height: 0;/u);
  assert.match(rule(css, '.connection-banner'), /position: absolute;.*min-height: 36px;.*background: linear-gradient\(var\(--amber-wash\), var\(--amber-wash\)\), var\(--paper\);.*font-size: 14px;/u);
  assert.match(rule(css, '.connection-banner'), /border-bottom: 1px solid var\(--amber-border\);/u);
  // 글은 답변의 글과 같은 세로줄에서 시작합니다: 대화 열의 안쪽 여백에 아바타와 틈을 더합니다. 좁은 창에서는 아바타가 글 위에 있습니다.
  const [, avatar, gap] = rule(css, '.message').match(/grid-template-columns: (\d+)px [\s\S]*gap: (\d+)px;/u);
  const inside = source => Number(source.match(/\.conversation-inner(?:, \.composer-area)? \{[^}]*padding(?:-inline)?: (?:\d+px )?(\d+)px/u)[1]);
  const wide = css.slice(css.indexOf('\n.conversation-inner {')), middle = css.slice(css.indexOf('  .conversation-inner, .composer-area { padding-inline')), narrow = css.slice(css.indexOf('  .conversation-inner { padding: 16px 14px'));
  const starts = [...css.matchAll(/\.connection-place \{ --banner-start: (\d+)px;/gu)].map(match => Number(match[1]));
  assert.deepEqual(starts, [wide, middle].map(source => inside(source) + Number(avatar) + Number(gap)));
  assert.match(css, /@media \(max-width: 1180px\) \{\n {2}\.connection-place \{/u);
  assert.match(rule(css, '.connection-banner'), /padding-inline: calc\(max\(0px, \(100% - var\(--conversation-max\) - 10px\) \/ 2\) \+ var\(--banner-start\)\) /u);
  assert.match(css, new RegExp(`\\.connection-banner \\{ justify-content: space-between; min-height: 52px; padding-inline: ${inside(narrow)}px `, 'u'));
  const blocks = [...css.matchAll(/@media \((pointer: coarse|max-width: 620px)\) \{\n {2}\.connection-banner \{([^}]*)\}[\s\S]*?\n\}/gu)];
  assert.deepEqual(blocks.map(([, when, body]) => [when, body.match(/min-height: (\d+px)/u)[1]]), [['pointer: coarse', '44px'], ['max-width: 620px', '52px']]);
  assert.match(blocks[1][0], /\.connection-banner p > span \{ display: block; \}/u);
  const banner = html.slice(html.indexOf('class="connection-place"'), html.indexOf('class="app-toast-place"'));
  assert.ok(html.indexOf('</header>') < html.indexOf('class="connection-place"') && banner.length > 0);
  assert.match(banner, /<div id="connection-banner"[^>]* hidden>[\s\S]*Quorum과 연결이 끊겼습니다\.[\s\S]*보던 내용은 그대로 있습니다\.[\s\S]*<button type="button" id="connection-retry"[^>]*>다시 연결<\/button>/u);
});

test('같은 id가 두 곳에 있지 않다', () => {
  const ids = [...html.matchAll(/\sid="([^"]+)"/gu)].map(match => match[1]);
  assert.deepEqual(ids.filter((id, index) => ids.indexOf(id) !== index), []);
});

test('여는 동안의 말은 대화 자리 위에 놓이고, 앞 세션에 관한 것은 모두 가려진다', () => {
  const stage = html.slice(html.indexOf('class="conversation-stage"'), html.indexOf('class="composer-area"'));
  assert.match(stage, /<div id="opening" class="opening">[\s\S]*<p id="opening-text" role="status"><\/p>[\s\S]*<button type="button" id="opening-retry" class="primary" hidden>다시 불러오기<\/button>/u);
  assert.match(css, /\n\.opening \.primary \{ min-height: 40px;[^}]*\}\n@media \(pointer: coarse\), \(max-width: 620px\) \{\n {2}\.opening \.primary \{ min-width: 200px; min-height: 48px; \}\n\}/u);
  assert.ok(css.indexOf('\n.opening .primary {') > css.lastIndexOf('.workspace .primary'), '다른 강한 단추의 높이보다 뒤에 온다');
  assert.match(html, /<p id="rooms-failed"[^>]* hidden>목록을 불러오지 못했습니다\.<\/p>\s*<nav id="rooms"/u);
  assert.match(rule(css, '.opening'), /position: absolute; inset: 0;/u);
  const kept = css.match(/\n\.is-opening :is\(([^{]*)\) \{ visibility: hidden; \}/u)[1], gone = css.match(/\n\.is-opening :is\(([^{]*)\) \{ display: none; \}/u)[1];
  for (const id of ['#scroll', '#chat-diff-rail', '.workspace-actions', '#inspector > *', '#terminal-drawer > *']) assert.ok(kept.includes(id), id);
  for (const id of ['#room-brief', '#plan-banner', '#room-mcp-permissions', '#room-progress', '#composer-attachments', '#continuation-choice']) assert.ok(gone.includes(id), id);
  for (const [, id] of (kept + gone).matchAll(/#([\w-]+)/gu)) assert.ok(html.includes(`id="${id}"`), id + '가 화면에 있다');
});

test('입력란 아래에 있던 연결 안내는 사라졌고, 끊긴 동안 보내지 못한 글은 남는다', () => {
  assert.doesNotMatch(app, /연결을 복구하는 중/u);
  assert.match(app, /const unsent = '보내지 못했습니다\. 연결되면 다시 보내세요\.';/u);
  assert.equal(app.match(/error\.unsent \? unsent : /gu)?.length, 2, '요청과 추가 지시');
});
