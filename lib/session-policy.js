import { chatAttachmentMime } from './chat-attachments.js';

// The Node-only host and the native host use the same inputs. Do not send
// message text, attachment contents, worktree paths or credentials to policy.
const actions = new Set([
  'events', 'message', 'mail', 'stop', 'steer', 'settings', 'approve-plan', 'dismiss-plan',
  'retry-task', 'resolve-task', 'ack-failure', 'retry-message', 'mcp-permission', 'mcp-allowed',
  'project-mcp', 'reset-session', 'git-info', 'diff', 'delete', 'files', 'restore-file', 'rollback',
  'restore-step', 'worktree-merge', 'worktree-remove', 'git-workflow', 'git-commit', 'git-pr',
  'decisions', 'consensus-decide', 'memory', 'markdown-memory', 'external-sessions', 'adopt-session',
  'automations', 'rules', 'compact', 'tree', 'file', 'symbols', 'diagnostics', 'daemons', 'artifacts',
  'attachments', 'terminal',
]);
const id = /^[a-f0-9-]{36}$/i;
const video = /^[a-f0-9-]{36}\.(?:mp4|m4v|mov|webm)$/i;

function route({ path }) {
  if (!path.startsWith('/api/rooms/')) return null;
  const parts = path.slice('/api/rooms/'.length).split('/');
  const [room, action, item, leaf] = parts;
  if (!/^[a-z0-9-]+$/i.test(room)) return null;
  if (parts.length === 1) return parts;
  if (!actions.has(action)) return null;
  if (parts.length === 2) return parts;
  if (parts.length === 4 && action === 'automations' && id.test(item) && leaf === 'trigger') return parts;
  if (parts.length !== 3) return null;
  if ((action === 'daemons' && item === 'stop') || (action === 'artifacts' && item === 'delete') ||
      (action === 'automations' && ['delete', 'toggle'].includes(item)) ||
      (action === 'mail' && id.test(item)) || (action === 'attachments' && (chatAttachmentMime(item) || video.test(item)))) return parts;
  return null;
}

export const messageErrors = Object.freeze({
  mode: '지원하지 않는 실행 요청입니다.',
  preset: '합의 검증 프리셋을 확인하세요.',
  presetMode: '프리셋은 정족수 합의 실행에서만 사용할 수 있습니다.',
  task: '작업 세션을 선택하세요.',
  computer: '컴퓨터 사용 선택을 확인하세요.',
  worktree: '작업 사본을 지정하려면 공용 채팅에서 협업 작업을 선택하세요.',
  consensusTask: '정족수 합의 검증은 공용 채팅에서 시작하세요.',
  consensusComputer: '정족수 합의 검증에서는 컴퓨터 사용을 켤 수 없습니다.',
});

export function messageFacts({ mode = 'auto', preset, taskId, fromRoom, computerUse, worktree }, presets) {
  return {
    mode: typeof mode === 'string' && /^[a-z-]{1,12}$/.test(mode) ? mode : '',
    preset: preset === undefined ? null : presets.includes(preset),
    task: taskId == null ? null : typeof taskId === 'string' && taskId.length > 0,
    fromRoom: fromRoom === undefined ? null : typeof fromRoom === 'boolean',
    computer: computerUse === true, invalidComputer: computerUse !== undefined && typeof computerUse !== 'boolean',
    worktree: worktree !== undefined,
  };
}

function message({ mode, preset, task, fromRoom, computer, invalidComputer, worktree }) {
  if (!['auto', 'discuss', 'plan', 'work', 'team', 'consensus', 'ship', 'heal-ci'].includes(mode)) return 'mode';
  if (preset === false) return 'preset';
  if (preset !== null && !['consensus', 'auto'].includes(mode)) return 'presetMode';
  if (task === false || (fromRoom !== null && (!fromRoom || !task))) return 'task';
  if (invalidComputer) return 'computer';
  if (worktree && (mode !== 'team' || task)) return 'worktree';
  if (mode === 'consensus' && task) return 'consensusTask';
  if (mode === 'consensus' && computer) return 'consensusComputer';
  return null;
}

function dispatch({ mode, enabled, preferred, limited, mail, previous, computer, mentioned, selection, task }) {
  const defaultAgent = pool => pool.includes('codex') ? 'codex' : pool[0];
  const base = enabled.includes(preferred) ? preferred : defaultAgent(enabled);
  const healthy = enabled.filter(id => !limited.includes(id));
  const coordinator = limited.includes(base) && healthy.length ? defaultAgent(healthy) : base;
  const speaker = mode === 'discuss' && !computer && healthy.includes(previous) ? previous : coordinator;
  const targets = mail ? [...mentioned, coordinator] : mentioned;
  const ids = mode === 'auto' ? [coordinator] : mode === 'team' ? enabled
    : mode === 'consensus' ? (targets.length >= 2 ? targets : enabled)
    : selection || (task ? [task] : targets.length ? targets : [speaker]);
  return { coordinator, ids, mentioned: targets };
}

function queue({ status, active, armed }) {
  if (status === 'started' && !active) return 'stop';
  if (status !== 'waiting') return 'skip';
  return armed ? 'check' : 'hold';
}

function ready({ required, baseline, overlap }) {
  const index = required.findIndex(([id, run]) => baseline.some(([key, old]) => key === id && run === old));
  return index >= 0 ? { state: 'wait', index } : { state: overlap ? 'busy' : 'ready' };
}

function approval({ current, total, choices }) {
  if (!current) return { error: 'stale' };
  if (!choices.length || choices.length > total) return { error: 'empty' };
  const selected = new Map();
  for (const [i, [index, length]] of choices.entries()) {
    if (index == null || index >= total || selected.has(index) || length < 1 || length > 2000) return { error: 'choice' };
    selected.set(index, i);
  }
  return { order: [...selected].sort(([a], [b]) => a - b) };
}

export const nodeSession = Object.freeze({ route, message, dispatch, approval, queue, ready });
