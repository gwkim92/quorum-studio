import { claudePlanTracker, providerPlan } from './provider-plan.js';
import { antigravityModel, modelInfo } from './model-info.js';
import { contextTokens } from './usage.js';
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
  maxOutput = DEFAULT_MAX_PROVIDER_OUTPUT,
} = {}) {
  const observePlan = claudePlanTracker(onPlan);
  let answer;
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
    const activity = claudeActivity(event);
    if (activity) onActivity?.(activity);
    const trace = claudeTrace(event);
    if (trace) onTrace?.(trace);
    if (event.type === 'assistant') {
      if (!event.parent_tool_use_id) {
        report(event.message?.model, 'reported');
        const usage = event.message?.usage;
        if (Number.isSafeInteger(usage?.input_tokens)) {
          lastInput = usage.input_tokens + (usage.cache_creation_input_tokens || 0) + (usage.cache_read_input_tokens || 0);
        }
      }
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
      throw Error(answer?.errors?.join(' ') || answer?.result || stderr || 'Claude turn failed');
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
  maxOutput = DEFAULT_MAX_PROVIDER_OUTPUT,
} = {}) {
  let text = '';
  let receiving = false;
  let outline = [];
  const edits = new Map();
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
      onText?.(text);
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
