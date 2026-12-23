// Replay the repository's provider recordings through disposable native CLI
// transports so selection, session filtering and persistence are tested together.
import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { nativeServer, workspace } from './rust-native-fixture.mjs';

async function playback() {
  const { dirname, basename } = require('node:path');
  const { existsSync, readFileSync } = require('node:fs');
  const file = process.argv[1];
  if (dirname(file) !== process.env.HOME || !existsSync('.fixture')) process.exit(2);
  const name = basename(file);
  const records = JSON.parse(readFileSync(name + '.json', 'utf8'));
  const emit = data => console.log(JSON.stringify(data));
  if (name === 'claude') {
    readFileSync(0);
    for (const record of records) {
      if (record.type === 'result') record.usage = { input_tokens: 100, cache_read_input_tokens: 20, output_tokens: 3, private: 'private-value' };
      emit(record);
    }
    return;
  }
  for await (const line of require('node:readline').createInterface({input:process.stdin})) {
    const { id, method } = JSON.parse(line);
    if (method === 'initialize') emit({ id, result: {} });
    if (method === 'session/new') emit({ id, result: {sessionId:'local', models:{currentModelId:'default'}} });
    if (method === 'thread/start') emit({ id, result: {thread:{id:'codex-thread-1'}, model:'default'} });
    if (method === 'turn/start') {
      emit({ id, result:{} });
      for (const record of records) {
        if (record.method === 'turn/completed') {
          emit({ method:'model/rerouted', params:{threadId:'other',toModel:'private-model'} });
        }
        if (record.method === 'thread/tokenUsage/updated') {
          record.params.tokenUsage.total = {inputTokens:6000,outputTokens:123,totalTokens:6123};
        }
        emit(record);
      }
    }
    if (method === 'session/prompt') {
      for (const record of records) emit({...record,params:{...record.params,sessionId:'local'}});
      emit({method:'session/update',params:{sessionId:'other', update:{sessionUpdate:'usage_update',used:1,size:2}}});
      emit({ id, result:{stopReason:'end_turn'} });
    }
  }
}

test('native provider metadata is scoped to the current session and survives a restart and later turns', async t => {
  const dir = workspace(t);
  for (const [name, provider] of [['claude','claude'], ['codex','codex'], ['agy','anti']]) {
    const recording = new URL('../test/fixtures/replay/' + provider + '-turn.jsonl', import.meta.url);
    writeFileSync(join(dir,'project',name+'.json'), JSON.stringify(readFileSync(recording,'utf8').trim().split('\n').map(line => JSON.parse(line))));
    writeFileSync(join(dir,name), '#!' + process.execPath + '\n(' + playback.toString() + ')();\n', { mode:0o700 });
  }
  const app = await nativeServer(t, dir);
  const { id } = await app.api('rooms',{name:'사용량 확인'});
  const path = 'rooms/' + id + '/message';
  await app.api(path, {text:'순차 실행', agents:['codex','claude','anti']});
  const room = await app.until(r => r.run?.status !== 'running');
  assert.equal(room.run.status,'done', room.run.error);
  const expected = [
    {model:'gpt-6.2-sol',contextWindow:256000,contextUsed:4200,input:6000,output:123,total:6123},
    {model:'claude-sonnet-4-6',contextWindow:200000,contextUsed:2000,input:120,output:3,total:123},
    {model:'gemini-2.5-pro',contextWindow:1000000,contextUsed:15000},
  ];
  assert.deepEqual(room.run.steps.map(s=>s.usage),expected);
  assert.deepEqual(room.messages.slice(1).map(m=>m.stepId),['manual-0','manual-1','manual-2']);
  assert.doesNotMatch(JSON.stringify(room),/private-|claude-sess-replay|codex-thread-/);
  await app.close();

  const reopened = await nativeServer(t,dir);
  await reopened.api(path, {text:'다음 요청', agents:['anti']});
  const next = await reopened.until(r=>r.run?.status==='done');
  assert.deepEqual(next.messages.slice(1,4).map(m=>m.usage),expected);
  assert.deepEqual(next.messages.at(-1).usage,expected[2]);
  assert.ok(next.messages.slice(1,4).every(m=>!m.stepId));
});

test('model-only envelopes preserve selected model without presenting a zero token bill', async t => {
  const app = await nativeServer(t, workspace(t));
  const { id } = await app.api('rooms', {name:'미제공'});
  await app.api('rooms/'+id+'/message',{text:'확인',agents:['codex','claude','anti']});
  const room = await app.until(r=>r.run?.status!=='running');
  assert.equal(room.run.status,'done', room.run.error);
  for (const step of room.run.steps) assert.deepEqual(step.usage,{model:'fixture-v1'});
});

test('automatic planning keeps usage on each attempt and retry cannot inherit an earlier model', async t => {
  const dir = workspace(t);
  const {api,until} = await nativeServer(t,dir,['--allow-edits']);
  const {id} = await api('rooms',{name:'재검토'});
  const path = 'rooms/'+id+'/';
  const {runId} = await api(path+'message',{agents:['claude'],auto:true,text:'작업',write:true});
  const first = await until(r=>r.run?.status==='failed');
  assert.equal(first.run.error,'REVIEW_BLOCKED');
  assert.deepEqual(first.run.steps.map(s=>s.role),['plan','work','review']);
  for (const step of first.run.steps) assert.deepEqual(step.usage,{model:'fixture-v1'});
  // The repeated review has no metadata. Its verdict is still usable.
  writeFileSync(join(dir,'claude'),'#!'+process.execPath+'\n' + [
    "const {readFileSync,existsSync}=require('node:fs');",
    "if(require('node:path').dirname(process.argv[1])!==process.env.HOME || !existsSync('.fixture')) process.exit(2);",
    'readFileSync(0);',
    `console.log(JSON.stringify({type:'result',structured_output:{"message":"검사 결과 확인","verdict":"PASS","checks":[{"id":"execute","status":"passed","evidence":"result.txt:1"}]}}));`,
  ].join('\n'));
  await api(path+'retry',{runId,write:true});
  const done = await until(r=>r.run?.status!=='running');
  assert.equal(done.run.status,'done',done.run.error);
  assert.equal(done.run.steps[2].usage,undefined);
  // The first review names no verdict, so it is asked once more.
  assert.deepEqual(done.messages.slice(1).map(m=>m.stepId),['plan','execute','review','review','review']);
  assert.deepEqual(done.messages.map(m=>m.usage?.model),[undefined,...Array(4).fill('fixture-v1'),undefined]);
});
