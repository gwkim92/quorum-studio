import assert from 'node:assert/strict';
import test from 'node:test';
import { fillSilenceLimit, keepSilenceChoice } from '../public/silence-setting.js';

globalThis.Option = class { constructor(text, value) { Object.assign(this, { text, value }); } };
function field() {
  const options = ['0', '10', '20', '30'].map(value => ({ value }));
  const select = { options, value: '0', append: option => options.push(option) };
  return { hidden: false, select, querySelector: () => select };
}

test('응답 없음 설정은 지원하는 호스트에서만 보이고 목록에 없는 시간도 그대로 보여 준다', () => {
  const old = field();
  for (const room of [undefined, {}, { silenceLimit: null }]) {
    fillSilenceLimit(old, room);
    assert.equal(old.hidden, true);
  }
  const chosen = field();
  fillSilenceLimit(chosen, { silenceLimit: 20 });
  assert.deepEqual([chosen.hidden, chosen.select.value, chosen.select.options.length], [false, '20', 4]);
  for (let i = 0; i < 2; i++) fillSilenceLimit(chosen, { silenceLimit: 3 });
  assert.deepEqual([chosen.select.value, chosen.select.options.length, chosen.select.options[4].text], ['3', 5, '3분 뒤 멈추기']);
});

test('바꾼 시간만 보내고 호스트가 정한 시간은 세션에 저장하지 않는다', () => {
  const sent = (value, room) => {
    const payload = { name: '세션', silenceLimit: value };
    keepSilenceChoice(payload, room);
    return payload;
  };
  assert.deepEqual(sent('10', { silenceLimit: 0 }), { name: '세션', silenceLimit: 10 });
  assert.deepEqual(sent('0', { silenceLimit: 20 }), { name: '세션', silenceLimit: 0 });
  assert.deepEqual(sent('3', { silenceLimit: 3 }), { name: '세션' });
  assert.deepEqual(sent('0', {}), { name: '세션' });
});
