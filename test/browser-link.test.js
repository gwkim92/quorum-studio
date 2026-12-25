// 새 브라우저를 이 Mac의 Quorum에 연결하는 창입니다. 작은 DOM에서 돌리며 실제 연결과 확인 창은 쓰지 않습니다.
import assert from 'node:assert/strict';
import test from 'node:test';
import { connectBrowser } from '../crates/quorum-native/src/browser-link.js';
import { fakeDocument } from './fixtures/dom.js';

test('브라우저를 연결하는 창은 실패한 까닭을 누른 단추 바로 아래에 적는다', async t => {
  const doc = fakeDocument();
  const saved = ['document', 'localStorage', 'location', 'navigator'].map(name => [name, Object.getOwnPropertyDescriptor(globalThis, name)]);
  t.after(() => { for (const [name, own] of saved) if (own) Object.defineProperty(globalThis, name, own); else delete globalThis[name]; });
  const put = (name, value) => Object.defineProperty(globalThis, name, { value, configurable: true, writable: true });
  put('document', doc);
  put('localStorage', { getItem: () => null, setItem() {} });
  put('location', { port: '4387' });
  put('navigator', { clipboard: { writeText: async () => { throw Error('막힘'); } } });
  let answer;
  connectBrowser((tag, text = '', className = '') => doc.node(tag, className, text), async () => false, async path => answer(path));
  const button = text => doc.querySelectorAll('button').find(item => item.textContent === text);
  const errors = () => doc.querySelectorAll('.local-auth-error').filter(item => item.textContent).map(item => item.textContent);
  const below = element => element.nextElementSibling?.textContent;
  const start = button('이 Mac 화면에 연결 코드 띄우기');

  answer = () => { throw Error('끊김'); };
  await start.onclick();
  assert.match(below(start), /^등록 요청을 만들지 못했습니다/u);
  assert.equal(errors().length, 1);

  answer = () => ({ ok: true, dialog: false });
  await start.onclick();
  assert.match(below(start), /코드 창을 열지 못했습니다/u);
  await button('요청 복사').onclick();
  assert.match(below(button('요청 복사').closest('.local-auth-command') || button('요청 복사').parentElement.parentElement), /^복사할 수 없습니다/u);
  const verify = button('연결 확인');
  await verify.onclick();
  assert.match(below(verify.parentElement), /^아직 등록되지 않았습니다/u);
  assert.equal(errors().length, 1, '앞의 까닭은 지운다');

  answer = path => { if (path.endsWith('/request')) return { dialog: true, challenge: 'c' }; throw Object.assign(Error('잠시 뒤에 다시 시도하세요.'), { status: 429 }); };
  await start.onclick();
  const form = doc.querySelector('form'), input = doc.querySelector('input');
  input.value = '12345678';
  await form.onsubmit({ preventDefault() {} });
  assert.equal(below(button('연결').parentElement), '잠시 뒤에 다시 시도하세요.');
});
