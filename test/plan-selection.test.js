import test from 'node:test';
import assert from 'node:assert/strict';
import { inlinePlanSelection } from '../public/composer-extras.js';
import { formatRemaining } from '../public/quota-ui.js';

test('an inline selection can only narrow automatic approval of the displayed plan', () => {
  const plan = {id:'p',status:'pending',tasks:[{id:'a',instruction:'one'},{id:'b',instruction:'two'}]};
  const drafts = new Map([['a',{checked:false,instruction:'one'}],['b',{checked:true,instruction:'two'}]]);
  assert.deepEqual(inlinePlanSelection(plan,'p',drafts),{planId:'p',taskIds:['b']});
  drafts.get('b').instruction = 'different';
  assert.deepEqual(inlinePlanSelection(plan,'p',drafts).taskIds,[]);
  drafts.get('b').checked = false;
  assert.deepEqual(inlinePlanSelection(plan,'p',drafts).taskIds,[]);
  assert.deepEqual(inlinePlanSelection(plan,'previous-plan',drafts).taskIds,[]);
  assert.equal(inlinePlanSelection({...plan,status:'approved'},'p',drafts),undefined);
  assert.equal(inlinePlanSelection(null,'p',drafts),undefined);
});

test('positive quota never displays as exhausted', () => {
  const fmt = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 1 });
  assert.equal(formatRemaining(0,fmt),'0%');
  assert.equal(formatRemaining(0.04,fmt),'0.1% 미만');
  assert.equal(formatRemaining(0.1,fmt),'0.1%');
  assert.equal(formatRemaining(45.34,fmt),'45.3%');
  assert.equal(formatRemaining(100,fmt),'100%');
});
