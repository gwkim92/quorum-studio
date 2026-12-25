import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';

const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
const scheduler = app.slice(app.indexOf('function promptRoomRender('), app.indexOf('function handleServerVersion('));

test('completed rooms, approvals and saved settings take priority over streaming updates', () => {
  const context = {};
  runInNewContext(scheduler, context);
  const immediate = context.promptRoomRender;
  const room = {name:'one', run:{id:'a', status:'running'}};
  const changed = fields => ({...room, run:{...room.run, ...fields}});
  assert.equal(immediate(null, room),true);
  assert.equal(immediate(room, changed({progress:{codex:{label:'busy'}}})),false);
  assert.equal(immediate(room, {...room,name:'two'}),true);
  assert.equal(immediate(room, changed({id:'b'})),true);
  assert.equal(immediate(room, changed({awaitingReply:true})),true);
  const first = changed({mcpPermissions:[{id:'a'}]});
  const second = changed({mcpPermissions:[{id:'b'}]});
  assert.equal(immediate(room, first),true);
  assert.equal(immediate(first, second),true);
  assert.equal(immediate(second, room),true);
  for (const status of ['done', 'stopped', 'error', 'blocked', 'partial']) {
    assert.equal(immediate(room, changed({status})),true);
  }
});

test('urgent updates replace a queued stream timer and render the newest snapshot once', () => {
  const pending = new Map();
  let seq = 0;
  const renders = [];
  const context = {
    room:{id:'initial'}, opening:null, performance:{now:()=>10},
    setTimeout(fn,ms) { pending.set(++seq,{fn,ms}); return seq; },
    clearTimeout(id) { assert.ok(pending.delete(id)); },
    render() { renders.push(context.room.id); },
  };
  runInNewContext(scheduler,context);
  function flush() {
    assert.equal(pending.size,1);
    const [[id, {fn}]] = pending;
    pending.delete(id);
    fn();
  }
  context.scheduleLiveRender(true);
  flush();
  context.scheduleLiveRender();
  assert.equal(pending.get(seq).ms,200);
  context.scheduleLiveRender(true,true);
  context.room = {id:'latest'};
  context.scheduleLiveRender(true,true);
  context.scheduleLiveRender();
  assert.equal(pending.get(seq).ms,0);
  flush();
  assert.deepEqual(renders,['initial','latest']);
  context.scheduleLiveRender();
  assert.equal(pending.get(seq).ms,200);
  // While another session opens, the former chat stays as it was.
  context.opening = {id:'next'};
  flush();
  context.scheduleLiveRender(true,true);
  flush();
  assert.equal(renders.length,2);
});
