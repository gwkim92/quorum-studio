import test from 'node:test';
import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { once } from 'node:events';
import { probeMcp } from '../lib/mcp-health.js';

function server(scene = 'Scene Cube | mesh', mode = '') {
  const script = `
    const lines = require('node:readline').createInterface({ input: process.stdin });
    lines.on('line', line => {
      const { id, method, params } = JSON.parse(line);
      if (!id || process.env.MODE === 'hang') return;
      const result = method === 'initialize' ? { protocolVersion: '2025-11-25', serverInfo: { name: 'sample' } }
        : method === 'tools/list' ? (params.cursor ? { tools: [{name:'get_scene_info'}] } : {tools:[{name:'get_addon_status'}], nextCursor:'next'})
        : { content: [{type:'text', text: params.name === 'get_addon_status'
          ? JSON.stringify({blender_version:'5.3.1', up_to_date:true}) : process.env.SCENE }] };
      console.log(JSON.stringify({jsonrpc:'2.0',id,result}));
    });`;
  return {name:'blender', transport:'stdio', enabled:true, command:process.execPath, args:['-e',script], env:{SCENE:scene, MODE:mode}};
}

test('Blender 진단은 도구 목록 전체와 애드온, 씬을 확인하고 씬 내용은 반환하지 않는다', async () => {
  const result = await probeMcp(server('Scene private-name | mesh'));
  assert.equal(result.ok, true);
  assert.equal(result.toolCount, 2);
  assert.deepEqual(result.adapters, ['Codex','Claude','Antigravity']);
  assert.equal(result.blenderVersion, '5.3.1');
  assert.doesNotMatch(JSON.stringify(result), /private-name/);
  const bad = await probeMcp(server('Error: private-name'));
  assert.equal(bad.ok, false);
  assert.equal(bad.stage, 'scene');
  assert.doesNotMatch(JSON.stringify(bad), /private-name/);
});

test('비활성, 미설치, 무응답 MCP를 구분한다', async () => {
  assert.equal((await probeMcp({...server(),enabled:false})).code, 'disabled');
  assert.equal((await probeMcp({...server(),command:'/missing/mcp'})).code, 'missing');
  assert.equal((await probeMcp(server('', 'hang'),{timeoutMs:120})).code, 'timeout');
});

test('HTTP MCP 진단에서 세션과 버전을 유지하고 이벤트 스트림을 처리한다', async t => {
  const calls = [];
  const http = createServer(async (req,res) => {
    if (req.method === 'DELETE') return res.writeHead(204).end();
    let data = '';
    for await (const chunk of req) data += chunk;
    const {method,id} = JSON.parse(data);
    calls.push([method,req.headers['mcp-session-id'],req.headers['mcp-protocol-version']]);
    if (method === 'initialize') return res.writeHead(200,{'mcp-session-id':'session'}).end(JSON.stringify({
      jsonrpc:'2.0', id, result:{protocolVersion:'2025-11-25',serverInfo:{name:'test'}}}));
    if (!id) return res.writeHead(202).end();
    res.writeHead(200, {'Content-Type':'text/event-stream'});
    res.end('data: ' + JSON.stringify({jsonrpc:'2.0',id,result:{tools:[{name:'sample'}]}}) + '\n\n');
  });
  http.listen(0,'127.0.0.1');
  await once(http,'listening');
  t.after(() => http.close());
  const result = await probeMcp({name:'test',enabled:true,transport:'http',url:'http://127.0.0.1:' + http.address().port});
  assert.equal(result.ok, true);
  assert.deepEqual(calls.at(-1),['tools/list','session','2025-11-25']);
});
