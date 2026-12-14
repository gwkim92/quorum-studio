import { nativeTools, probeNativeMcp } from './tool-runtime.js';
import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { toAntigravityMcpList, toClaudeMcpMap, toCodexMcpArgs } from './mcp-registry.js';

const maxBytes = 2 * 1024 * 1024;
const failure = (code, message) => Object.assign(new Error(message), { probeCode: code });
const badResponse = () => failure('protocol', 'MCP 응답 형식이나 도구 목록을 확인하세요.');

export function localMcpPresets(root, home = homedir()) {
  const blender = join(root, '.tools/blender-mcp/bin/mcp-for-blender');
  const unity = join(home, '.unity/bin/unity');
  return [
    { name: 'blender', label: 'Blender', transport: 'stdio', enabled: true,
      command: blender, args: [], env: { BLENDER_HOST: '127.0.0.1', BLENDER_MCP_DISABLE_TELEMETRY: '1', BLENDER_MCP_SAFE_MODE: '1' },
      available: existsSync(blender), appInstalled: existsSync('/Applications/Blender.app/Contents/MacOS/Blender'),
      preview: true, description: '기존 장면을 유지하고 조형 결과는 별도 Blender 창에서 보여줍니다.' },
    { name: 'unity', label: 'Unity CLI', transport: 'stdio', enabled: true,
      command: unity, args: ['mcp', '--tool-groups', '--cli-tools', '--exclude-annotations', 'destructive'],
      available: existsSync(unity), description: '프로젝트별 Editor와 연결합니다. 삭제·코드 실행 등 파괴적 도구는 제외합니다.' },
  ];
}

// One outstanding RPC at a time. Never forward process output, scene contents,
// tool descriptions or configuration secrets to the browser.
function probeEnvironment(server, path) {
  const env = { PATH: path };
  for (const key of ['HOME', 'LANG', 'TMPDIR', 'USER', 'SystemRoot']) if (process.env[key]) env[key] = process.env[key];
  return { ...env, ...server.env };
}

function stdioTransport(server, signal, path) {
  const child = spawn(server.command, server.args, { env: probeEnvironment(server, path), cwd: homedir(),
    stdio: ['pipe', 'pipe', 'ignore'], shell: false, windowsHide: true });
  let pending, closed, buffer = '', size = 0;
  function fail(error) {
    closed ||= error;
    pending?.reject(closed);
    pending = null;
  }
  const ended = () => fail(failure('process', '서버가 종료됐습니다. 실행 파일과 인자를 확인하세요.'));
  child.once('error', error => fail(error.code === 'ENOENT' ?
    failure('missing', 'MCP 실행 파일이 없습니다. 설치 경로를 확인하세요.') : failure('process', 'MCP 실행 권한이나 설치 상태를 확인하세요.')));
  child.once('close', ended);
  child.stdin.on('error', ended);
  child.stdout.on('error', ended);
  child.stdout.setEncoding('utf8');
  child.stdout.on('data', chunk => {
    if (closed) return;
    size += Buffer.byteLength(chunk);
    if (size > maxBytes) return fail(badResponse());
    buffer += chunk;
    let index;
    while ((index = buffer.indexOf('\n')) >= 0) {
      const line = buffer.slice(0, index).trim();
      buffer = buffer.slice(index + 1);
      if (!line) continue;
      let message;
      try { message = JSON.parse(line); } catch { return fail(badResponse()); }
      if (!pending || message?.id !== pending.id || message.method) continue;
      pending.resolve(message);
      pending = null;
    }
  });
  const abort = () => fail(signal.reason);
  signal.addEventListener('abort', abort, { once: true });
  return {
    async send(message) {
      signal.throwIfAborted();
      if (closed) throw closed;
      const reply = message.id === undefined ? undefined : new Promise((resolve, reject) => {
        pending = { id: message.id, resolve, reject };
      });
      child.stdin.write(JSON.stringify(message) + '\n');
      return reply;
    },
    close() {
      signal.removeEventListener('abort', abort);
      child.stdin.end();
      const kill = setTimeout(() => child.kill('SIGKILL'), 1500);
      kill.unref();
      child.once('close', () => clearTimeout(kill));
    },
  };
}

function httpTransport(server, signal) {
  let session, version;
  const headers = () => ({
    ...server.headers, 'Content-Type': 'application/json', Accept: 'application/json, text/event-stream',
    ...(session && { 'Mcp-Session-Id': session }), ...(version && { 'MCP-Protocol-Version': version }),
  });
  return {
    async send(message) {
      const res = await fetch(server.url, { method: 'POST', headers: headers(), body: JSON.stringify(message), signal, redirect: 'error' });
      if (!res.ok || message.id === undefined) {
        await res.body?.cancel();
        if (!res.ok) throw failure('http', 'HTTP ' + res.status + ' · 주소와 인증 설정을 확인하세요.');
        return;
      }
      if (message.method === 'initialize') session = res.headers.get('mcp-session-id');
      const stream = res.headers.get('content-type')?.includes('text/event-stream');
      let body = '', size = 0;
      const decoder = new TextDecoder();
      for await (const chunk of res.body) {
        size += chunk.length;
        if (size > maxBytes) throw badResponse();
        body += decoder.decode(chunk, { stream: true });
        if (!stream) continue;
        const frames = body.split(/\r?\n\r?\n/u);
        body = frames.pop();
        for (const frame of frames) {
          const data = frame.split(/\r?\n/u).filter(line => line.startsWith('data:')).map(line => line.slice(5)).join('\n');
          if (!data) continue;
          const reply = JSON.parse(data);
          if (reply.id === message.id) {
            if (message.method === 'initialize') version = reply.result?.protocolVersion;
            return reply;
          }
        }
      }
      const reply = JSON.parse(body + decoder.decode());
      if (message.method === 'initialize') version = reply.result?.protocolVersion;
      return reply;
    },
    close() {
      if (session) fetch(server.url, { method: 'DELETE', headers: headers(), redirect: 'error', signal: AbortSignal.timeout(1500) })
        .then(res => res.body?.cancel()).catch(() => {});
    },
  };
}

export async function probeMcp(server, { timeoutMs = 15000, path = process.env.PATH } = {}) {
  const signal = AbortSignal.timeout(timeoutMs);
  const info = { ok: false, checkedAt: new Date().toISOString(), stage: 'config' };
  let transport;
  try {
    if (!server?.enabled) throw failure('disabled', '등록된 서버를 켠 뒤 검사하세요.');
    if (server.transport === 'sse') throw failure('legacy', '기존 SSE 방식은 자동 검사 대상에서 제외됩니다.');
    if (/\$\{(?:workspace|cwd)\}/u.test(JSON.stringify(server))) throw failure('workspace', '작업 폴더가 필요한 서버입니다. 프로젝트에서 확인하세요.');
    info.adapters = [
      ...(toCodexMcpArgs([server]).length ? ['Codex'] : []),
      ...(toClaudeMcpMap([server])[server.name] ? ['Claude'] : []),
      ...(toAntigravityMcpList([server]).length ? ['Antigravity'] : []),
    ];
    if (server.transport === 'stdio' && nativeTools()) {
      info.stage = 'initialize';
      try {
        const code = await probeNativeMcp(server, { signal, cwd: homedir(), env: probeEnvironment(server, path) }, info);
        if (code !== 0) throw Error();
        return { ...info, ok: true, stage: 'ready' };
      } catch (error) {
        if (error.code === 'ENOENT') throw failure('missing', 'MCP 실행 파일이 없습니다. 설치 경로를 확인하세요.');
        if (error.code === 'protocol') throw badResponse();
        if (error.code === 'empty') throw failure('empty', '응답은 받았지만 사용할 도구가 없습니다.');
        if (error.code === 'outdated') throw failure('outdated', 'Blender 애드온을 업데이트하고 다시 실행하세요.');
        throw failure('process', 'MCP 실행 권한이나 설치 상태를 확인하세요.');
      }
    }
    transport = server.transport === 'stdio' ? stdioTransport(server, signal, path) : httpTransport(server, signal);
    let id = 0;
    async function rpc(method, params) {
      const request = { jsonrpc: '2.0', id: ++id, method, params };
      const reply = await transport.send(request);
      if (reply?.jsonrpc !== '2.0' || reply.id !== request.id || reply.error || !reply.result) throw badResponse();
      return reply.result;
    }
    info.stage = 'initialize';
    const init = await rpc('initialize', { protocolVersion: '2025-11-25', capabilities: {}, clientInfo: { name: 'Quorum', version: '1.0' } });
    if (!init.protocolVersion || !init.serverInfo) throw badResponse();
    await transport.send({ jsonrpc: '2.0', method: 'notifications/initialized' });
    info.stage = 'tools';
    const tools = new Set();
    let cursor;
    for (let page = 0; page < 12; page++) {
      const list = await rpc('tools/list', cursor ? { cursor } : {});
      if (!Array.isArray(list.tools)) throw badResponse();
      for (const tool of list.tools) if (typeof tool?.name === 'string') tools.add(tool.name);
      cursor = list.nextCursor;
      if (!cursor) break;
    }
    if (cursor) throw badResponse();
    info.toolCount = tools.size;
    if (!tools.size) throw failure('empty', '응답은 받았지만 사용할 도구가 없습니다.');
    if (server.name === 'blender' || tools.has('get_addon_status') && tools.has('get_scene_info')) {
      async function readTool(name) {
        if (!tools.has(name)) throw badResponse();
        const reply = await rpc('tools/call', { name, arguments: {} });
        const text = reply.content?.find(item => item.type === 'text')?.text;
        if (reply.isError || typeof text !== 'string') throw badResponse();
        return text;
      }
      info.stage = 'addon';
      const addon = JSON.parse(await readTool('get_addon_status'));
      if (!/^\d+\.\d+(?:\.\d+)?$/u.test(addon.blender_version)) throw badResponse();
      info.blenderVersion = addon.blender_version;
      if (addon.up_to_date === false) throw failure('outdated', 'Blender 애드온을 업데이트하고 다시 실행하세요.');
      info.stage = 'scene';
      const scene = await readTool('get_scene_info');
      if (!/^Scene .+\|/u.test(scene) && !/^\s*\{[\s\S]*"objects"\s*:/u.test(scene)) throw badResponse();
    }
    if (server.name === 'unity') info.editorTools = tools.has('job_start');
    return { ...info, ok: true, stage: 'ready' };
  } catch (error) {
    const blender = ['addon', 'scene'].includes(info.stage);
    const message = signal.aborted ? '연결 시간이 초과됐습니다. 실행 상태를 확인하세요.'
      : blender && error.probeCode !== 'outdated' ? 'Blender를 열고 애드온에서 Start MCP Server를 확인하세요.'
      : error.probeCode ? error.message : '연결할 수 없습니다. 서버와 설정을 확인하세요.';
    return { ...info, code: signal.aborted ? 'timeout' : error.probeCode || 'connection', message };
  } finally {
    transport?.close();
  }
}
