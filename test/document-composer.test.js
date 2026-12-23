import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { setImmediate } from 'node:timers/promises';
import test from 'node:test';
import { documentMimeType, documentTypes, maxAttachmentBytes } from '../public/attachment-types.js';
import { attachmentErrorMessage, createComposerExtras } from '../public/composer-extras.js';

function node(tag, className, textContent) {
  return {
    tag, className, textContent, children: [], dataset: {}, events: {}, classList: { remove() {}, add() {} },
    addEventListener(name, listener) { this.events[name] = listener; },
    setAttribute(name, value) { this[name] = value; },
    removeAttribute(name) { delete this[name]; },
    append(...children) { this.children.push(...children); },
    replaceChildren(...children) { this.children = children; },
    click() { return this.events.click?.(); },
  };
}

function composer(t, api) {
  const oldReader = globalThis.FileReader;
  globalThis.FileReader = class {
    readAsDataURL(file) {
      this.result = 'data:' + file.type + ';base64,YQ==';
      this.onload();
    }
  };
  t.after(() => {
    if (oldReader) globalThis.FileReader = oldReader;
    else delete globalThis.FileReader;
  });
  const draft = node('textarea');
  const strip = node('div');
  const form = node('form');
  const input = node('input');
  const controls = { draft, 'composer-attachments': strip, 'attach-file-input': input, composer: form };
  const state = { room: { id: 'one' }, taskId: '', error: '', links: [], calls: [] };
  const route = (id = state.room.id) => '/api/rooms/' + id;
  const extras = createComposerExtras({
    $: id => controls[id],
    node: (...args) => {
      const el = node(...args);
      if (el.tag === 'a') el.events.click = () => state.links.push(el);
      return el;
    },
    button(className, text, action) {
      const btn = node('button', className, text);
      btn.events.click = action;
      return btn;
    },
    svgIcon: () => node('svg'),
    route, getRoom: () => state.room, getComposerTaskId: () => state.taskId,
    isRunning: () => false, isSending: () => false, renderComposer() {},
    setComposerError: error => { state.error = error; },
    showAppToast: toast => { state.toast = toast; },
    api: async (...args) => {
      state.calls.push(args);
      if (api) return api(...args);
      const [url, { name, mimeType }] = args;
      const file = 'id-' + state.calls.length + '.' + name.split('.').at(-1).toLowerCase();
      return { file, name, mimeType, url: url + '/' + file };
    },
  });
  return { state, draft, strip, input, form, ...extras };
}

const file = (name, type = '', size = 1) => ({ name, type, size });

test('세션의 파일 선택창에는 지원 문서와 기존 이미지 형식만 노출한다', () => {
  const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
  const accept = /id="attach-file-input"[^>]*accept="([^"]+)"/u.exec(html)[1].split(',');
  assert.deepEqual(accept, ['image/png', 'image/jpeg', 'image/webp', 'image/gif', ...Object.keys(documentTypes).map(ext => '.' + ext)]);
  for (const [ext, mime] of Object.entries(documentTypes)) assert.equal(documentMimeType('설계.v2.' + ext.toUpperCase()), mime);
  for (const name of ['readme.pdf.exe', 'constructor', 'file.constructor', 'pdf', undefined]) assert.equal(documentMimeType(name), undefined);
});

test('선택·드롭·붙여넣기에서 문서 MIME을 정규화하고 기존 이미지 미리보기와 제거 동작을 유지한다', async t => {
  const c = composer(t);
  c.input.files = [file('보고서.HWPX'), file('기존.png', 'image/png')];
  c.input.events.change({ currentTarget: c.input });
  await setImmediate();
  assert.equal(c.input.value, '');
  let prevented = 0;
  const preventDefault = () => { prevented += 1; };
  await c.form.events.drop({ preventDefault, dataTransfer: { types: ['Files'], files: [file('표.csv', 'application/vnd.ms-excel')] } });
  await c.handleDraftPaste({ preventDefault, clipboardData: { items: [{ kind: 'file', getAsFile: () => file('요약.md', 'text/plain') }] } });
  c.handleDraftPaste({ preventDefault, clipboardData: { items: [{ kind: 'string' }] } });
  assert.equal(prevented, 2);
  assert.deepEqual(c.state.calls.map(([, item]) => item.mimeType), ['application/vnd.hancom.hwpx', 'image/png', 'text/csv', 'text/markdown']);
  assert.ok(c.state.calls.every(([url, body]) => url === '/api/rooms/one/attachments' && body.dataBase64 === 'YQ=='));
  assert.equal(c.draft.required, false);
  assert.equal(c.strip.children[0].children[0].textContent, 'HWPX');
  assert.equal(c.strip.children[1].children[0].children[0].tag, 'img');
  assert.equal(c.strip.children[0].children.at(-1)['aria-label'], '보고서.HWPX 첨부 제거');
  assert.deepEqual(c.getOutgoingAttachments()[0], { file: 'id-1.hwpx', name: '보고서.HWPX', mimeType: documentTypes.hwpx });
  await c.uploadFiles([file('초과.hwp')]);
  assert.match(c.state.error, /4개/u);
  assert.equal(c.state.calls.length, 4);
  c.strip.children[0].children.at(-1).click();
  assert.equal(c.getOutgoingAttachments().length, 3);
  c.clearAttachments();
  assert.equal(c.strip.hidden, true);
  assert.equal(c.draft.required, true);
});

test('형식·용량·암호 오류를 알리고 같은 묶음의 정상 파일은 유지한다', async t => {
  const c = composer(t, async (url, data) => {
    if (data.name === '잠금.pdf') throw new Error('DOCUMENT_LOCKED');
    if (data.name === '누락.pdf') return {};
    return { file: 'id.pdf', ...data, url: url + '/id.pdf' };
  });
  await c.uploadFiles([file('스크립트.exe', 'application/pdf')]);
  assert.match(c.state.error, /스크립트.exe/u);
  await c.uploadFiles([file('빈.txt', 'text/plain', 0)]);
  assert.match(c.state.error, /내용/u);
  await c.uploadFiles([file('초과.pdf', '', maxAttachmentBytes + 1)]);
  assert.match(c.state.error, /6MB/u);
  await c.uploadFiles([file('누락.pdf')]);
  assert.match(c.state.error, /누락.pdf.*다시 선택/u);
  await c.uploadFiles([file('잠금.pdf'), file('최대.pdf', 'application/octet-stream', maxAttachmentBytes)]);
  assert.match(c.state.error, /잠금.pdf.*암호/u);
  assert.deepEqual(c.getOutgoingAttachments().map(i => i.name), ['최대.pdf']);
  assert.equal(c.state.calls.length, 3);
  for (const code of ['MEDIA_SIZE', 'MEDIA_FORMAT', 'MEDIA_COUNT', 'MEDIA_ID', 'MEDIA_IO', 'MISSING_MEDIA', 'DOCUMENT_LIMIT', 'DOCUMENT_LOCKED']) {
    assert.match(attachmentErrorMessage({ code }), /[가-힣]/u);
  }
});

test('작업·데모·중복 업로드를 차단하고, 방을 바꾼 뒤에 끝난 첨부는 올린 방에만 남는다', async t => {
  const pending = Promise.withResolvers();
  const c = composer(t, () => pending.promise);
  c.state.taskId = 'task';
  await c.handleDraftPaste({ preventDefault() {}, clipboardData: { files: [file('task.pdf')] } });
  assert.match(c.state.error, /이 세션으로 바꾼 뒤/u);
  c.state.taskId = '';
  c.state.room.demo = true;
  await c.uploadFiles([file('demo.pdf')]);
  c.state.room.demo = false;
  const upload = c.uploadFiles([file('first.pdf'), file('next.pdf')]);
  await c.uploadFiles([file('other.pdf')]);
  assert.match(c.state.error, /업로드/u);
  assert.equal(c.isUploading(), true);
  c.state.room = { id: 'two' };
  c.resetRoom();
  assert.equal(c.isUploading(), false, '다른 방의 업로드가 이 방의 보내기를 막지 않는다');
  pending.resolve({ file: 'id.pdf', name: 'first.pdf' });
  await upload;
  assert.deepEqual(c.getOutgoingAttachments(), []);
  assert.deepEqual(c.state.calls.map(([url]) => url), ['/api/rooms/one/attachments', '/api/rooms/one/attachments'], '고른 파일은 고른 방에 모두 올린다');
  c.state.room = { id: 'one' };
  c.resetRoom();
  assert.equal(c.isUploading(), false);
  assert.equal(c.getOutgoingAttachments().length, 2);
});

test('보내기를 기다리는 첨부는 다른 세션을 보고 와도 남고, 보낸 세션의 것만 비운다', async t => {
  const c = composer(t, async (url, data) => {
    if (data.name === '큰.pdf') throw new Error('MEDIA_SIZE');
    return { file: url.split('/')[3] + '-' + data.name, ...data, url: url + '/' + data.name };
  });
  const names = () => c.getOutgoingAttachments().map(item => item.name);
  const open = id => { c.state.room = { id, name: '세션 ' + id }; c.resetRoom(); };
  open('one');
  await c.uploadFiles([file('메모.txt')]);
  open('two');
  assert.deepEqual([names(), c.strip.hidden], [[], true]);
  await c.uploadFiles([file('표.csv')]);
  open('one');
  assert.deepEqual([names(), c.strip.hidden, c.strip.children.length], [['메모.txt'], false, 1]);
  open('two');
  assert.deepEqual(names(), ['표.csv']);
  c.clearAttachments('one');
  assert.deepEqual(names(), ['표.csv'], '보내는 사이에 다른 세션을 열어도 그 세션의 첨부는 남는다');
  open('one');
  assert.deepEqual(names(), []);
  const late = c.uploadFiles([file('큰.pdf')]);
  open('two');
  c.state.error = '';
  await late;
  assert.equal(c.state.error, '', '다른 세션의 오류를 이 세션의 입력창에 적지 않는다');
  assert.equal(c.state.toast.kind, 'error');
  assert.match(c.state.toast.title, /세션 one/);
  assert.match(c.state.toast.body, /큰\.pdf.*6MB/);
});

test('대화 기록에서 문서는 현재 방의 인증된 URL로만 다운로드하고 이미지 비교에서 제외한다', async t => {
  const client = await import('../public/api-client.js?download-test');
  const requests = [];
  t.mock.method(globalThis, 'fetch', async (url, options) => {
    if (url === '/api/local-auth/status') return Response.json({ authenticated: true, ticket: 'read-test' });
    requests.push({ url, options });
    if (url.endsWith('gone.pdf')) return Response.json({ error: '사라진 파일' }, { status: 404 });
    return new Response('원본', { headers: { 'content-type': 'application/octet-stream' } });
  });
  await client.startNativeSession('device-test');
  const c = composer(t, client.api);
  const doc = { file: 'kept.pdf', name: '../설계.pdf', url: 'https://untrusted.invalid/download' };
  const screenshot = { name: '캡처', mimeType: 'image/png', url: '/api/captures/room/shot.png' };
  const nodes = c.messageAttachmentNodes([doc, screenshot]);
  assert.equal(nodes.length, 2);
  assert.equal(nodes[0]['aria-label'], '설계.pdf 다운로드');
  assert.equal(nodes[1].children[0].tag, 'img');
  assert.equal(c.messageAttachmentNodes([doc, screenshot, screenshot]).at(-1).textContent, '전후 비교');
  const earlier = { ...screenshot, name: '예전 캡처', carried: true };
  const [own, folded, ...rest] = c.messageAttachmentNodes([screenshot, earlier, { ...doc, carried: true }]);
  assert.equal(rest.length, 0, '이번에 보낸 화면과 예전 화면을 전후 비교로 묶지 않는다');
  assert.equal(own['aria-label'], '캡처 크게 보기');
  assert.equal(folded.tag, 'details');
  assert.equal(folded.children[0].textContent, '함께 전달한 이전 파일 2개');
  assert.deepEqual(folded.children.slice(1).map(item => item['aria-label']), ['예전 캡처 크게 보기', '설계.pdf 다운로드']);
  await nodes[0].click();
  assert.equal(requests[0].url, '/api/rooms/one/attachments/kept.pdf');
  assert.equal(requests[0].options.headers['x-quorum-auth'], 'device-test');
  assert.equal(requests[0].options.headers['x-quorum-classic'], '1');
  assert.equal(requests[0].options.redirect, 'error');
  assert.equal(c.state.links[0].download, '설계.pdf');
  assert.match(c.state.links[0].href, /^blob:/u);
  assert.doesNotMatch(c.state.links[0].href, /device-test|read-test/u);
  const [missing] = c.messageAttachmentNodes([{ ...doc, file: 'gone.pdf' }]);
  await missing.click();
  assert.equal(c.state.links.length, 1);
  assert.equal(c.state.toast.kind, 'error');
  assert.equal(missing.disabled, false);
});
