#!/usr/bin/env node
// Quorum MCP stdio 서버(이름 quorum). 에이전트 CLI가 띄우며, Codex 격리 안에서 돌 수도 있습니다.
// 이 프로세스는 브라우저를 띄우지 않고, 턴마다 받은 일회용 토큰으로 Quorum 서버의 /api/capture에 요청만 전달합니다.
// 다른 파일을 불러오지 않습니다(격리 안에서 읽기 권한이 이 파일 하나만 있어도 돌게 합니다).
import { createInterface } from 'node:readline';

const endpoint = process.env.QUORUM_CAPTURE_URL || '';
const token = process.env.QUORUM_CAPTURE_TOKEN || '';
const versions = ['2025-06-18', '2025-03-26', '2024-11-05'];
const tool = {
  name: 'quorum_screenshot',
  title: '로컬 웹 화면 캡처',
  description: '로컬 웹 페이지(localhost, 127.0.0.1, [::1])를 headless Chrome으로 찍어 PNG 이미지와 저장 경로를 돌려줍니다. '
    + 'Quorum 앱 자신의 화면은 찍지 않으며, 페이지 안에서 로컬 밖으로 나가는 요청은 막힙니다. 클릭·입력·스크립트 실행은 하지 않습니다. 한 턴에 20장까지 찍을 수 있습니다.',
  inputSchema: {
    type: 'object', additionalProperties: false, required: ['url'],
    properties: {
      url: { type: 'string', description: '찍을 주소. 예: http://127.0.0.1:5173/' },
      width: { type: 'integer', minimum: 320, maximum: 2560, default: 1280, description: '화면 너비(px)' },
      height: { type: 'integer', minimum: 320, maximum: 2000, default: 800, description: '화면 높이(px)' },
      fullPage: { type: 'boolean', default: false, description: '페이지 전체 길이를 찍을지 여부' },
      waitMs: { type: 'integer', minimum: 0, maximum: 10000, default: 500, description: '페이지를 연 뒤 기다릴 시간(ms)' },
    },
  },
  annotations: { readOnlyHint: true, openWorldHint: false },
};

function write(message) {
  process.stdout.write(JSON.stringify({ jsonrpc: '2.0', ...message }) + '\n');
}

const textResult = (text, isError = false) => ({ content: [{ type: 'text', text }], ...(isError && { isError: true }) });

async function screenshot(args) {
  if (!endpoint || !token) return textResult('Quorum 밖에서 실행되어 화면을 찍을 수 없습니다. Quorum이 연 턴 안에서 사용하세요.', true);
  const input = {};
  for (const key of ['url', 'width', 'height', 'fullPage', 'waitMs']) if (args?.[key] !== undefined) input[key] = args[key];
  let response;
  try {
    response = await fetch(endpoint, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: 'Bearer ' + token },
      body: JSON.stringify(input),
      signal: AbortSignal.timeout(120000),
    });
  } catch (error) {
    return textResult('Quorum 서버에 연결하지 못했습니다: ' + (error.cause?.code || error.message), true);
  }
  const value = await response.json().catch(() => null);
  if (!response.ok || !value?.data) return textResult(value?.error || `화면을 찍지 못했습니다(HTTP ${response.status}).`, true);
  const lines = [
    `화면을 찍었습니다: ${value.width}×${value.height} PNG`,
    `저장 경로: ${value.path}`,
    `주소: ${value.finalUrl}`,
    value.truncated ? '페이지가 길어 위쪽 10000px까지만 찍었습니다.' : '',
    value.blocked?.length ? `막은 요청 ${value.blocked.length}건: ${value.blocked.slice(0, 5).join(', ')}` : '',
    `이 턴에 남은 캡처: ${value.remaining}장`,
  ].filter(Boolean);
  return { content: [{ type: 'text', text: lines.join('\n') }, { type: 'image', data: value.data, mimeType: value.mimeType || 'image/png' }] };
}

async function handle(message) {
  const { id, method, params } = message;
  if (method === 'initialize') {
    const requested = params?.protocolVersion;
    return {
      protocolVersion: versions.includes(requested) ? requested : versions[0],
      capabilities: { tools: { listChanged: false } },
      serverInfo: { name: 'quorum', title: 'Quorum', version: '0.2.0' },
    };
  }
  if (method === 'ping') return {};
  if (method === 'tools/list') return { tools: [tool] };
  if (method === 'tools/call') {
    if (params?.name !== tool.name) throw Object.assign(Error('Unknown tool: ' + params?.name), { code: -32602 });
    return screenshot(params.arguments || {});
  }
  if (id === undefined) return undefined;
  throw Object.assign(Error('Method not found: ' + method), { code: -32601 });
}

let pending = 0;
let ended = false;
const lines = createInterface({ input: process.stdin });
lines.on('line', line => {
  let message;
  try { message = JSON.parse(line); } catch { return write({ id: null, error: { code: -32700, message: 'Parse error' } }); }
  if (!message || typeof message !== 'object' || !message.method) return;
  pending++;
  Promise.resolve().then(() => handle(message)).then(
    result => { if (message.id !== undefined) write({ id: message.id, result }); },
    error => { if (message.id !== undefined) write({ id: message.id, error: { code: error.code || -32603, message: error.message } }); },
  ).finally(() => {
    pending--;
    if (ended && !pending) process.exit(0);
  });
});
lines.on('close', () => {
  ended = true;
  if (!pending) process.exit(0);
});
