export const activityLabels = Object.freeze({
  queued: '차례 대기', connecting: 'CLI 연결 중', preparing: '세션 준비 중', waiting: '모델 응답 대기',
  thinking: '생각 중', planning: '계획 정리 중', reading: '파일 확인 중', searching: '검색 중',
  editing: '파일 수정 중', executing: '명령 실행 중', tool: '도구 사용 중', computer: '컴퓨터 사용 중', capture: '화면 캡처 중', browser: '브라우저 확인 중', daemon: '서버 관리 중',
  delegate: '하위 에이전트 작업 중', replying: '답변 작성 중', retrying: '다시 연결 중',
  done: '응답 완료', blocked: '보류 · 확인 필요', failed: '진행 확인 필요', stopped: '중단됨',
});

// Quorum 화면 캡처 도구(quorum 서버의 quorum_screenshot)입니다. 진행 기록(URL)은 캡처 요청을 받은 Quorum 서버가 남기므로
// provider 쪽 trace는 만들지 않고 활동(화면 캡처 중)만 알립니다.
const isCodexCapture = item => item?.server === 'quorum' && item?.tool === 'quorum_screenshot';
const isClaudeCapture = name => name === 'mcp__quorum__quorum_screenshot';
const isAcpCapture = update => /^Run mcp_quorum_quorum_screenshot$/u.test(update?.title || '');
const isCodexComputer = item => item?.server === 'quorum' && typeof item?.tool === 'string' && item.tool.startsWith('quorum_computer_');
const isClaudeComputer = name => typeof name === 'string' && name.startsWith('mcp__quorum__quorum_computer_');
const isAcpComputer = update => /^Run mcp_quorum_quorum_computer_/u.test(update?.title || '');
const isCodexBrowser = item => item?.server === 'quorum' && typeof item?.tool === 'string' && item.tool.startsWith('quorum_browser_');
const isClaudeBrowser = name => typeof name === 'string' && name.startsWith('mcp__quorum__quorum_browser_');
const isAcpBrowser = update => /^Run mcp_quorum_quorum_browser_/u.test(update?.title || '');
const isCodexShell = item => item?.server === 'quorum' && item?.tool === 'quorum_run_command';
const isClaudeShell = name => name === 'mcp__quorum__quorum_run_command';
const isAcpShell = update => /^Run mcp_quorum_quorum_run_command$/u.test(update?.title || '');
const isCodexDaemon = item => item?.server === 'quorum' && typeof item?.tool === 'string' && item.tool.startsWith('quorum_daemon_');
const isClaudeDaemon = name => typeof name === 'string' && name.startsWith('mcp__quorum__quorum_daemon_');
const isAcpDaemon = update => /^Run mcp_quorum_quorum_daemon_/u.test(update?.title || '');

export function codexActivity(method, item, computerUse) {
  if (method === 'turn/started') return 'waiting';
  if (method.startsWith('item/reasoning/') && method.endsWith('Delta')) return 'thinking';
  if (method === 'item/agentMessage/delta') return 'replying';
  if (method === 'turn/plan/updated') return 'planning';
  if (method !== 'item/started' && method !== 'item/completed') return;
  let kind;
  switch (item?.type) {
    case 'reasoning': kind = 'thinking'; break;
    case 'agentMessage': return 'replying';
    case 'plan': kind = 'planning'; break;
    case 'fileChange': kind = 'editing'; break;
    case 'webSearch': kind = 'searching'; break;
    case 'imageView': kind = 'reading'; break;
    case 'subAgentActivity':
    case 'collabAgentToolCall': kind = 'delegate'; break;
    case 'mcpToolCall':
      kind = (computerUse && item.server === 'cua_repl') || isCodexComputer(item) ? 'computer'
        : isCodexBrowser(item) ? 'browser'
          : isCodexDaemon(item) ? 'daemon'
            : isCodexShell(item) ? 'executing'
              : isCodexCapture(item) ? 'capture' : 'tool';
      break;
    case 'dynamicToolCall': kind = 'tool'; break;
    case 'contextCompaction': kind = 'preparing'; break;
    case 'commandExecution': {
      const actions = Array.isArray(item.commandActions) ? item.commandActions.map(action => action.type) : [];
      kind = actions.length && actions.every(type => ['read', 'listFiles', 'search'].includes(type))
        ? actions.includes('search') ? 'searching' : 'reading' : 'executing';
      break;
    }
  }
  if (kind) return method === 'item/completed' ? 'waiting' : kind;
}

function claudeTool(name) {
  if (isClaudeCapture(name)) return 'capture';
  if (isClaudeBrowser(name)) return 'browser';
  if (isClaudeDaemon(name)) return 'daemon';
  if (isClaudeShell(name)) return 'executing';
  if (isClaudeComputer(name)) return 'computer';
  if (['Glob', 'Grep', 'WebSearch'].includes(name)) return 'searching';
  if (name === 'Read') return 'reading';
  if (['Edit', 'Write', 'MultiEdit', 'NotebookEdit'].includes(name)) return 'editing';
  if (name === 'Bash') return 'executing';
  if (['Agent', 'Task'].includes(name)) return 'delegate';
  return 'tool';
}

export function claudeActivity(event) {
  if (event.type === 'system' && ['task_started', 'task_progress'].includes(event.subtype)) return 'delegate';
  if (event.parent_tool_use_id) return;
  if (event.type === 'user' && event.message?.content?.some?.(block => block.type === 'tool_result')) return 'waiting';
  if (event.type === 'assistant') {
    const tool = event.message?.content?.findLast?.(block => block.type === 'tool_use');
    if (tool) return claudeTool(tool.name);
  }
  if (event.type !== 'stream_event') return;
  const stream = event.event;
  if (stream?.type === 'message_start') return 'waiting';
  if (stream?.type === 'content_block_start') {
    if (stream.content_block?.type === 'thinking') return 'thinking';
    if (stream.content_block?.type === 'tool_use') return claudeTool(stream.content_block.name);
  }
  if (stream?.delta?.type === 'thinking_delta') return 'thinking';
  if (stream?.delta?.type === 'text_delta') return 'replying';
}

export function acpActivity(update) {
  const event = update?.sessionUpdate;
  if (event === 'agent_thought_chunk') return 'thinking';
  if (event === 'agent_message_chunk') return 'replying';
  if (event === 'plan') return 'planning';
  if (/subagent/iu.test(event || '') || update?.kind === 'delegate') return 'delegate';
  if (event !== 'tool_call' && event !== 'tool_call_update') return;
  if (['completed', 'failed'].includes(update.status)) return 'waiting';
  if (isAcpCapture(update)) return 'capture';
  if (isAcpBrowser(update)) return 'browser';
  if (isAcpDaemon(update)) return 'daemon';
  if (isAcpShell(update)) return 'executing';
  if (isAcpComputer(update)) return 'computer';
  const kinds = { read: 'reading', edit: 'editing', delete: 'editing', move: 'editing', search: 'searching',
    fetch: 'searching', execute: 'executing', think: 'thinking', other: 'tool' };
  return Object.hasOwn(kinds, update.kind) ? kinds[update.kind] : event === 'tool_call' ? 'tool' : undefined;
}

const cleanDetail = (value, max = 80) =>
  typeof value === 'string' ? value.replace(/[\u0000-\u001f\u007f]/gu, ' ').replace(/\s+/gu, ' ').trim().slice(0, max) : '';

export function codexTrace(method, item, computerUse) {
  if (method !== 'item/started' || !item?.type) return null;
  switch (item.type) {
    case 'fileChange':
      return { kind: 'editing', label: '파일 수정', detail: cleanDetail(item.changes?.[0]?.path || item.path || '') };
    case 'commandExecution':
      return { kind: 'executing', label: '명령 실행', detail: cleanDetail(item.command || item.commandActions?.[0]?.path || '') };
    case 'imageView':
      return { kind: 'reading', label: '이미지 확인', detail: cleanDetail(item.path || '') };
    case 'mcpToolCall': {
      if (isCodexCapture(item) || isCodexComputer(item) || isCodexBrowser(item) || isCodexDaemon(item) || isCodexShell(item)) return null;
      const computer = Boolean(computerUse && item.server === 'cua_repl');
      return {
        kind: computer ? 'computer' : 'tool',
        label: computer ? '컴퓨터 사용' : 'MCP 도구',
        detail: cleanDetail([item.server, item.tool].filter(Boolean).join('/')),
      };
    }
    case 'webSearch':
      return { kind: 'searching', label: '검색', detail: cleanDetail(item.query || '') };
    case 'collabAgentToolCall':
    case 'subAgentActivity':
      return { kind: 'delegate', label: '하위 에이전트', detail: cleanDetail(item.title || '') };
    default:
      return null;
  }
}

export function claudeTrace(event) {
  if (event?.type !== 'assistant' || event.parent_tool_use_id) return null;
  const tool = event.message?.content?.findLast?.(block => block?.type === 'tool_use');
  if (!tool?.name || isClaudeCapture(tool.name) || isClaudeComputer(tool.name) || isClaudeBrowser(tool.name) || isClaudeDaemon(tool.name) || isClaudeShell(tool.name)) return null;
  const kind = claudeTool(tool.name);
  const input = tool.input || {};
  let detail = '';
  if (['Read', 'Edit', 'Write', 'MultiEdit', 'NotebookEdit'].includes(tool.name)) detail = cleanDetail(input.file_path || input.notebook_path);
  else if (['Glob', 'Grep'].includes(tool.name)) detail = cleanDetail(input.pattern || input.path);
  else if (tool.name === 'Bash') detail = cleanDetail(input.command);
  else if (['Agent', 'Task'].includes(tool.name)) detail = cleanDetail(input.description || input.prompt);
  else detail = cleanDetail(tool.name);
  return { kind, label: activityLabels[kind] || '도구 사용', detail };
}

export function acpTrace(update) {
  if (update?.sessionUpdate !== 'tool_call' || isAcpCapture(update) || isAcpComputer(update) || isAcpBrowser(update) || isAcpDaemon(update) || isAcpShell(update)) return null;
  const kind = acpActivity(update) || 'tool';
  const detail = cleanDetail(update.locations?.[0]?.path || update.title || '');
  return { kind, label: activityLabels[kind] || '도구 사용', detail };
}
