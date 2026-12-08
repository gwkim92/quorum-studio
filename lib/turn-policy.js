import { capabilitiesOf } from './provider-capabilities.js';

// Single authoritative per-turn execution policy resolver (inspired by T3 Code's RuntimePolicy).
// Centralizes permission, shell, daemon, browser, computer-use, and protocol MCP decisions
// that were previously computed ad-hoc across turn() setup.
export function resolveTurnPolicy({
  agent,
  room,
  stage = 'reply',
  writable = false,
  targetCwd = '',
  useComputer = false,
  deciding = false,
  reportsBrief = false,
  saveMemory = false,
  hasBrowserService = true,
} = {}) {
  const demo = Boolean(room?.demo);
  const canWrite = Boolean(writable);
  const fullAccess = Boolean(!demo && room?.fullAccess);
  const allowTestShell = Boolean(room?.allowTestShell || fullAccess);
  const ghAccount = !demo && room?.ghAccount ? String(room.ghAccount) : '';
  const capabilities = capabilitiesOf(agent);
  const computerMode = room?.computerMode === 'os' || !hasBrowserService ? 'os' : 'browser';
  const useOsComputer = Boolean(!demo && useComputer && computerMode === 'os');
  const useHeadedBrowser = Boolean(!demo && useComputer && computerMode === 'browser');

  const shellEnabled = Boolean(!demo && (canWrite ? allowTestShell : (fullAccess || ghAccount)));
  const daemonEnabled = Boolean(!demo && canWrite && allowTestShell && targetCwd);
  const protocolTools = [
    ...(deciding ? ['quorum_submit_decision'] : []),
    ...(canWrite ? ['quorum_report_result'] : []),
    ...(reportsBrief ? ['quorum_update_brief'] : []),
    ...(saveMemory && !demo ? ['quorum_save_memory'] : []),
  ];

  return {
    agent: String(agent || ''),
    stage,
    demo,
    canWrite,
    fullAccess,
    allowTestShell,
    capabilities,
    gh: {
      enabled: Boolean(ghAccount),
      account: ghAccount,
    },
    shell: {
      enabled: shellEnabled,
      readOnly: !canWrite,
      autoApprove: fullAccess,
    },
    daemon: {
      enabled: daemonEnabled,
      autoApprove: fullAccess,
    },
    browser: {
      enabled: !demo && !useOsComputer,
      headed: useHeadedBrowser,
      autoApprove: fullAccess,
    },
    capture: {
      enabled: !demo && !useComputer,
    },
    computer: {
      enabled: useOsComputer,
      mode: computerMode,
      native: Boolean(capabilities.nativeComputerUse),
    },
    protocol: {
      enabled: Boolean(!demo && protocolTools.length),
      tools: protocolTools,
    },
    sharedMcps: {
      enabled: !demo,
    },
  };
}
