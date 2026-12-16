import { claudePlanTracker, providerPlan } from './provider-plan.js';
import { antigravityModel, modelInfo } from './model-info.js';
import { contextTokens } from './usage.js';
import { structuredFailure } from './provider-failure.js';
import {
  acpActivity, acpTrace,
  claudeActivity, claudeTrace,
  codexActivity, codexTrace,
} from './provider-activity.js';

export const DEFAULT_MAX_PROVIDER_OUTPUT = 120000;

export function replayJsonl(jsonlText, onEvent) {
  let count = 0;
  for (const raw of String(jsonlText || '').split(/\r?\n/u)) {
    const line = raw.trim();
    if (!line) continue;
    const event = JSON.parse(line);
    onEvent(event, count);
    count += 1;
  }
  return count;
}

export function createClaudeWireHandler({
  onSession,
  onModel,
  onContext,
  onText,
  onActivity,
  onTrace,
  onPlan,
  onCommandResult,
  maxOutput = DEFAULT_MAX_PROVIDER_OUTPUT,
} = {}) {
  const observePlan = claudePlanTracker(onPlan);
  const commands = new Set();
  let answer;
  let assistantFailure;
  let rejectedLimit;
  let streamed = '';
  let reportedModel = false;
  let activeModel;
  let lastInput;

  function report(id, basis) {
    const value = modelInfo(id, basis);
    if (!value || (reportedModel && basis === 'selected')) return;
    activeModel = value.id;
    if (basis === 'reported') reportedModel = true;
    onModel?.(value);
  }

  function onLine(event) {
    if (!event || typeof event !== 'object') return;
    if (event.type === 'system' && event.subtype === 'init') {
      if (event.session_id) onSession?.(event.session_id);
      report(event.model, 'selected');
      onActivity?.('waiting');
    }
    observePlan(event);
    if (onCommandResult && !event.parent_tool_use_id && Array.isArray(event.message?.content)) {
      for (const item of event.message.content) {
        if (item?.type === 'tool_use' && item.name === 'Bash' && item.id) {
          commands.add(item.id);
          onCommandResult(null, item.id, item.input?.command);
        }
        if (item?.type === 'tool_result' && commands.delete(item.tool_use_id)) {
          const result = event.tool_use_result;
          const ok = item.is_error === false && !result?.interrupted;
          onCommandResult({ ok, exitCode: result?.exitCode,
            output: result?.stdout ?? item.content }, item.tool_use_id);
        }
      }
    }
    const activity = claudeActivity(event);
    if (activity) onActivity?.(activity);
    const trace = claudeTrace(event);
    if (trace) onTrace?.(trace);
    if (event.type === 'assistant') {
      if (!event.parent_tool_use_id) {
        assistantFailure = event.error || event.api_error_status ? structuredFailure(event) : null;
        report(event.message?.model, 'reported');
        const usage = event.message?.usage;
        if (Number.isSafeInteger(usage?.input_tokens)) {
          lastInput = usage.input_tokens + (usage.cache_creation_input_tokens || 0) + (usage.cache_read_input_tokens || 0);
        }
      }
    }
    if (event.type === 'rate_limit_event' && !event.parent_tool_use_id) {
      rejectedLimit = event.rate_limit_info?.status === 'rejected' ? event.rate_limit_info : null;
    }
    if (event.type === 'stream_event' && !event.parent_tool_use_id && event.event?.type === 'content_block_delta') {
      const delta = event.event.delta;
      const text = delta?.type === 'text_delta' ? delta.text : undefined;
      if (typeof text === 'string') {
        streamed = (streamed + text).slice(0, maxOutput);
        onText?.(streamed);
      }
    }
    if (event.type === 'result') answer = event;
  }

  function finish(code = 0, stderr = '') {
    if (!answer || answer.is_error || code !== 0) {
      // Never use a successful result as a diagnostic if the process later dies.
      // An explicit result takes precedence over intermediate assistant events.
      const failed = !answer || answer.is_error;
      const signal = failed ? structuredFailure(answer) ?? assistantFailure ?? (rejectedLimit && 'quota') : null;
      const diagnostic = answer?.is_error ? answer.errors?.join(' ') || answer.result : stderr;
      throw Object.assign(Error(diagnostic || 'Claude turn failed'), {
        providerSignal: signal,
        providerResetAt: signal === 'quota' ? answer?.resets_at ?? rejectedLimit?.resetsAt : undefined,
      });
    }
    if (answer.session_id) onSession?.(answer.session_id);
    const modelUsage = answer.modelUsage?.[activeModel]
      || Object.values(answer.modelUsage || {}).find(item => item.canonicalModel === activeModel);
    const context = contextTokens(modelUsage?.contextWindow, lastInput, 'input', modelUsage?.maxOutputTokens);
    if (context) onContext?.(context);
    return answer.structured_output == null ? answer.result || streamed : JSON.stringify(answer.structured_output);
  }

  return {
    onLine,
    finish,
    getState: () => ({ streamed, activeModel, lastInput, answer }),
  };
}

export function createCodexWireHandler({
  computerUse = false,
  legacyComputer = false,
  onModel,
  onContext,
  onText,
  onActivity,
  onTrace,
  onPlan,
  onCommandResult,
  onCompleted,
  maxOutput = DEFAULT_MAX_PROVIDER_OUTPUT,
} = {}) {
  let text = '';
  let threadId = '';

  const visibleText = () => (
    legacyComputer ? text.replace(/^::browser-complete\{[^\n]*\}\s*$/gmu, '').trim() : text
  );

  function setThreadId(id) {
    threadId = id || '';
  }

  function resetTurn() {
    text = '';
  }

  function notify(method, params) {
    if (!threadId || params?.threadId !== threadId) return;
    if (method === 'turn/plan/updated' && Array.isArray(params.plan)) onPlan?.(providerPlan(params.plan));
    if (params.item?.type === 'commandExecution' && (method === 'item/started' || method === 'item/completed')) {
      const { id, status, exitCode, aggregatedOutput } = params.item;
      const result = method === 'item/started' ? null : { ok: status === 'completed', exitCode, output: aggregatedOutput };
      onCommandResult?.(result, id, params.item.command, params.item.cwd);
    }
    const activity = codexActivity(method, params?.item, computerUse);
    if (activity) onActivity?.(activity);
    const trace = codexTrace(method, params?.item, computerUse);
    if (trace) onTrace?.(trace);
    if (method === 'model/rerouted') {
      const value = modelInfo(params.toModel, 'reported');
      if (value) onModel?.(value);
    }
    if (method === 'thread/tokenUsage/updated') {
      const usage = params.tokenUsage;
      const context = contextTokens(usage?.modelContextWindow, usage?.last?.totalTokens, 'last');
      if (context) onContext?.(context);
    }
    if (method === 'item/agentMessage/delta') {
      text = (text + (params.delta || '')).slice(0, maxOutput);
      onText?.(visibleText());
    }
    if (method === 'item/completed' && params.item?.type === 'agentMessage') {
      text = params.item.text || text;
      onText?.(visibleText());
    }
    if (method === 'turn/completed') onCompleted?.(params.turn);
  }

  return {
    setThreadId,
    resetTurn,
    notify,
    visibleText,
    getState: () => ({ threadId, text: visibleText(), rawText: text }),
  };
}

export function createAntiWireHandler({
  onModel,
  onContext,
  onText,
  onActivity,
  onTrace,
  onPlan,
  onCommandResult,
  maxOutput = DEFAULT_MAX_PROVIDER_OUTPUT,
} = {}) {
  let text = '';
  let receiving = false;
  let outline = [];
  const edits = new Map();
  const commands = new Set();
  const updates = new Set();

  function setReceiving(flag) {
    receiving = Boolean(flag);
  }

  function trackEdit(toolCallId) {
    if (toolCallId) edits.set(toolCallId, { complete: false });
  }

  function notify(method, params) {
    if (!receiving || method !== 'session/update') return;
    const update = params?.update;
    updates.add(update?.sessionUpdate);
    if (onCommandResult && update?.toolCallId && (update.kind === 'execute' || commands.has(update.toolCallId))) {
      commands.add(update.toolCallId);
      const result = update.rawOutput;
      const ok = update.status === 'completed';
      const execution = ok || update.status === 'failed'
        ? { ok, exitCode: result?.exitCode, output: result?.stdout } : null;
      onCommandResult(execution, update.toolCallId, update.rawInput?.command, update.rawInput?.cwd);
    }
    const activity = acpActivity(update);
    if (activity) onActivity?.(activity);
    const trace = acpTrace(update);
    if (trace) onTrace?.(trace);
    if (update?.sessionUpdate === 'config_option_update') {
      const value = antigravityModel(update);
      if (value) onModel?.(value);
    }
    if (update?.sessionUpdate === 'usage_update') {
      const context = contextTokens(update.size, update.used);
      if (context) onContext?.(context);
    }
    if (update?.sessionUpdate === 'agent_message_chunk' && update.content?.type === 'text') {
      text = (text + update.content.text).slice(0, maxOutput);
      // A single ⚠ line may still be an ACP failure. Keep it out of the
      // live preview until the turn returns a safe final answer.
      if (!text.trimStart().startsWith('⚠') || text.trim().includes('\n')) onText?.(text);
    }
    if (update?.sessionUpdate === 'plan' && Array.isArray(update.entries)) {
      onPlan?.(providerPlan(update.entries));
      outline = update.entries.map(entry => entry?.content).filter(value => typeof value === 'string');
    }
    if (update?.status === 'completed' && edits.has(update.toolCallId)) {
      edits.get(update.toolCallId).complete = true;
    }
  }

  function getState() {
    return {
      text,
      outline: [...outline],
      updates: [...updates],
      completedEdits: [...edits.values()].filter(edit => edit.complete).length,
    };
  }

  return {
    setReceiving,
    trackEdit,
    notify,
    getState,
  };
}
