import assert from 'node:assert/strict';
import test from 'node:test';
import { acpActivity, acpTrace, claudeActivity, claudeTrace, codexActivity, codexTrace } from '../lib/provider-activity.js';

test('Codex classifies native activity without exposing command or reasoning content', () => {
  assert.equal(codexActivity('item/reasoning/textDelta'), 'thinking');
  const command = { type: 'commandExecution', command: 'private input', commandActions: [{ type: 'read', path: 'private path' }] };
  assert.equal(codexActivity('item/started', command), 'reading');
  assert.equal(codexActivity('item/completed', command), 'waiting');
  assert.equal(codexActivity('item/started', { type: 'fileChange' }), 'editing');
  assert.equal(codexActivity('item/started', { type: 'mcpToolCall', server: 'cua_repl' }, true), 'computer');
  assert.equal(codexActivity('item/started', { type: 'custom', text: 'private text' }), undefined);
});

test('Claude tracks its main turn, tools and delegation using event types', () => {
  const thinking = { type: 'stream_event', event: { delta: { type: 'thinking_delta', thinking: 'private thought' } } };
  assert.equal(claudeActivity(thinking), 'thinking');
  assert.equal(claudeActivity({ ...thinking, parent_tool_use_id: 'background' }), undefined);
  assert.equal(claudeActivity({
    type: 'stream_event', event: { type: 'content_block_start', content_block: { type: 'tool_use', name: 'Read', input: 'private input' } },
  }), 'reading');
  assert.equal(claudeActivity({ type: 'system', subtype: 'task_progress' }), 'delegate');
  assert.equal(claudeActivity({ type: 'user', message: { content: [{ type: 'tool_result' }] } }), 'waiting');
});

test('Antigravity tracks ACP events without exposing provider-supplied text', () => {
  assert.equal(acpActivity({ sessionUpdate: 'agent_thought_chunk', content: { text: 'private thought' } }), 'thinking');
  assert.equal(acpActivity({ sessionUpdate: 'tool_call', kind: 'read', rawInput: 'private input' }), 'reading');
  assert.equal(acpActivity({ sessionUpdate: 'tool_call_update', status: 'completed' }), 'waiting');
  assert.equal(acpActivity({ sessionUpdate: 'agent_message_chunk' }), 'replying');
  assert.equal(acpActivity({ sessionUpdate: 'current_mode_update' }), undefined);
});

test('Phase 3 trace extractors summarize tool calls safely across all three CLIs', () => {
  assert.deepEqual(codexTrace('item/completed', { type: 'fileChange', path: 'a.js' }), null);
  assert.deepEqual(codexTrace('item/started', { type: 'fileChange', changes: [{ path: 'src/app.js' }] }), {
    kind: 'editing', label: '파일 수정', detail: 'src/app.js',
  });
  assert.deepEqual(codexTrace('item/started', { type: 'commandExecution', command: 'npm test' }), {
    kind: 'executing', label: '명령 실행', detail: 'npm test',
  });
  assert.deepEqual(codexTrace('item/started', { type: 'mcpToolCall', server: 'cua_repl', tool: 'click' }, true), {
    kind: 'computer', label: '컴퓨터 사용', detail: 'cua_repl/click',
  });
  assert.deepEqual(codexTrace('item/started', { type: 'mcpToolCall', server: 'github', tool: 'list' }, false), {
    kind: 'tool', label: 'MCP 도구', detail: 'github/list',
  });

  assert.equal(claudeTrace({ type: 'assistant', parent_tool_use_id: 'sub', message: { content: [{ type: 'tool_use', name: 'Read', input: { file_path: 'a.js' } }] } }), null);
  assert.deepEqual(claudeTrace({ type: 'assistant', message: { content: [{ type: 'tool_use', name: 'Read', input: { file_path: 'lib/app.js' } }] } }), {
    kind: 'reading', label: '파일 확인 중', detail: 'lib/app.js',
  });
  assert.deepEqual(claudeTrace({ type: 'assistant', message: { content: [{ type: 'tool_use', name: 'Bash', input: { command: 'node --test' } }] } }), {
    kind: 'executing', label: '명령 실행 중', detail: 'node --test',
  });

  assert.equal(acpTrace({ sessionUpdate: 'tool_call_update', kind: 'read' }), null);
  assert.deepEqual(acpTrace({ sessionUpdate: 'tool_call', kind: 'read', locations: [{ path: 'README.md' }], title: 'Read file' }), {
    kind: 'reading', label: '파일 확인 중', detail: 'README.md',
  });
  assert.deepEqual(acpTrace({ sessionUpdate: 'tool_call', kind: 'search', title: 'grep foo' }), {
    kind: 'searching', label: '검색 중', detail: 'grep foo',
  });
});
