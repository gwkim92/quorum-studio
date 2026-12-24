// In-memory browser and fetch stand-ins. No network, installed host or
// credentials are needed to exercise the transient studio adapter.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

const source = name => readFileSync(new URL(name, import.meta.url), 'utf8');
const deviceId = 'ab'.repeat(16);
const marker = 'studio.' + deviceId;
const client = new URL('../public/api-client.js?studio-test', import.meta.url).href;
const asModule = js => 'data:text/javascript;base64,' + Buffer.from(js).toString('base64');

function fixture(t) {
  const navigation = [], calls = [], stored = [];
  const elements = new Map();
  function node(tag, className, textContent) {
    return {
      tag, className, textContent, children: [], handlers: {},
      addEventListener(event, handler) { this.handlers[event] = handler; },
      setAttribute(key, value) { this[key] = value; },
      append(...items) { this.children.push(...items); },
      closest() { return this.parent; },
      getClientRects() { return [1]; },
      focus() { this.focused = true; },
    };
  }
  const $ = id => {
    if (!elements.has(id)) elements.set(id, node(id));
    return elements.get(id);
  };
  $('remote-title').nextElementSibling = node('p');
  $('remote-devices-title').parent = node('section');
  const button = (cls, label, fn) => {
    const control = node('button', cls, label);
    control.addEventListener('click', fn);
    return control;
  };
  function install(key, value) {
    const previous = Object.getOwnPropertyDescriptor(globalThis, key);
    Object.defineProperty(globalThis, key, { configurable: true, value });
    t.after(() => {
      if (previous) Object.defineProperty(globalThis, key, previous);
      else delete globalThis[key];
    });
  }
  install('window', {});
  install('confirm', () => Boolean(window.acceptCommand));
  install('document', {querySelector: $, createElement: node, body: {replaceChildren: () => assert.fail('boot failed')}});
  install('location', {origin: 'https://mobile.invalid', pathname: '/studio', replace: path => navigation.push(path)});
  install('localStorage', {
    getItem(key) { stored.push(key); return '{"token":"local-token","ticket":"local-ticket"}'; },
    setItem(key) { stored.push(key); }, removeItem(key) { stored.push(key); },
  });
  const state = {enabled: true, isRemoteClient: true, device: {id: deviceId, name: '내 폰'}};
  const next = [];
  install('fetch', async (path, options) => {
    calls.push({path, ...options});
    const [status, body] = next.shift() || [200, state];
    return Response.json(body, {status});
  });
  return {
    $, calls, next, stored, navigation,
    ui: { $, node, button, studioPage: true, togglePanel() {}, openModal: el => { el.open = true; },
      statusText: (el, text) => { el.textContent = text; } },
  };
}

test('studio binds only the selected remote device and can close independently of pairing', async t => {
  const { $, calls, next, stored, navigation, ui } = fixture(t);
  const module = await import(client);
  const { api, authUrl } = module;
  assert.throws(() => module.startStudioSession('bad'));
  await assert.rejects(api('/api/rooms'), {status:403});
  const app = asModule('window.loaded = window.quorumNativeClassic;');
  const boot = source('../crates/quorum-native/src/remote/studio-app.js')
    .replace('__QUORUM_DEVICE_ID__', deviceId)
    .replace('./classic/api-client.js', client)
    .replace('./classic/app.js', app);
  await import(asModule(boot));
  assert.equal(window.loaded, true);
  assert.equal($('.layout').hidden, false);
  assert.equal(calls[0].path, '/api/remote/status');
  assert.throws(() => module.startStudioSession('cd'.repeat(16)));
  module.saveLocalCredentials({token: 'other', ticket: 'other'});
  module.clearLocalCredentials();
  assert.equal(module.hasLocalCredentials(), false);
  assert.equal(await module.startNativeSession('local-token'), false);
  assert.equal(await module.refreshNativeSession(), true);
  for (const path of ['/api/local-auth/status', 'https://other.invalid/api/rooms', '/api/../escape']) {
    await assert.rejects(api(path), {status:403});
  }
  await api('/api/version');
  const terminal = '/api/rooms/a/terminal';
  await assert.rejects(api(terminal, {command:'fixture', confirmed:true}), /취소/u);
  assert.equal(calls.filter(call=>call.path===terminal).length, 0);
  window.acceptCommand = true;
  await api(terminal, {command:'fixture'});
  assert.equal(JSON.parse(calls.at(-1).body).confirmed, true);
  await api('/api/rooms/a/message', {text:'테스트'});
  assert.equal(module.nativeBrowserAvailable({workspace:'/p',nativeBrowserAvailable:true,nativeEditable:true}), false);
  for (const path of ['/api/rooms/a/events', '/api/rooms/a/mail/b', '/api/rooms/a/attachments/b', '/api/rooms/a/images/b',
    '/api/rooms/a/videos/b', '/api/rooms/a/captures/b', '/api/captures/a']) {
    assert.equal(authUrl(path), path + '?qa=' + marker);
  }
  const preview = '/api/rooms/a/mail?preview=one';
  assert.equal(authUrl(preview), preview + '&qa=' + marker);
  const media = '/api/rooms/a/videos/x?retry=1';
  assert.equal(authUrl(authUrl(media)), media + '&qa=' + marker);
  for (const path of ['/api/version', '/api/rooms', '/api/rooms/a/mail', '/api/storage/export',
    '/api/rooms/a/settings', 'https://x.invalid/api/captures/a', 'blob:example']) assert.equal(authUrl(path), path);

  const { createRemoteController } = await import('../public/remote-ui.js');
  const controller = createRemoteController({...ui, api});
  assert.equal(controller.isRemoteClient(), true);
  await controller.showRemote();
  assert.equal($('remote-dialog').open, true);
  assert.equal($('remote-local-section').hidden, true);
  assert.equal($('remote-client-device-name').textContent, '내 폰');
  assert.equal($('remote-devices-title').parent.hidden, true);
  const [close, error] = $('remote-client-section').children;
  assert.equal(close.textContent, '원격 접속 끝내기');
  next.push([403, {error:'요청을 확인하세요.'}]);
  await close.handlers.click();
  assert.equal(close.disabled, false);
  assert.equal(error.textContent, '요청을 확인하세요.');
  assert.deepEqual(navigation, []);
  await Promise.all([close.handlers.click(), close.handlers.click()]);
  assert.deepEqual(navigation, ['/']);
  assert.equal(calls.filter(c => c.path === '/api/studio/close').length, 2);
  assert.equal(calls.at(-1).method, 'POST');
  assert.equal(calls.at(-1).body, '{}');
  for (const call of calls) {
    assert.equal(call.headers['x-quorum-auth'], marker);
    assert.equal(call.credentials, 'same-origin');
    assert.equal(call.redirect, 'error');
    assert.equal(call.cache, 'no-store');
    assert.ok(!call.path.includes('/local-auth/'));
  }
  next.push([403, {error:'AUTH'}]);
  await assert.rejects(api('/api/version'), {status:401});
  assert.equal(authUrl('/api/rooms/a/events'), '/api/rooms/a/events');
  assert.deepEqual(navigation, ['/', '/']);
  assert.deepEqual(stored, []);
});

test('regular browser keeps its original local credentials and never installs the studio marker', async t => {
  const { calls, stored } = fixture(t);
  location.pathname = '/';
  const module = await import('../public/api-client.js?local-regression');
  assert.throws(() => module.startStudioSession(deviceId));
  await module.api('/api/rooms');
  assert.equal(calls[0].path, '/api/local-auth/status');
  assert.equal(calls[1].headers['x-quorum-auth'], 'local-token');
  assert.equal(module.authUrl('/api/rooms/a/events'), '/api/rooms/a/events?qa=local-ticket');
  assert.deepEqual(stored, ['quorum.localAuth.v1']);
});
