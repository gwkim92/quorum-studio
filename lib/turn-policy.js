import { capabilitiesOf } from './provider-capabilities.js';

// Single authoritative per-turn execution policy resolver (inspired by T3 Code's RuntimePolicy).
// Centralizes permission, shell, daemon, browser, computer-use, and protocol MCP decisions
// that were previously computed ad-hoc across turn() setup.
export function resolveTurnPolicy({
  agent,
  room,
  stage = 'reply',
  writable = false,
  workspaceOnly = false,
  targetCwd = '',
  useComputer = false,
  deciding = false,
  reportsBrief = false,
  saveMemory = false,
  hasBrowserService = true,
  // 이번 실행에서 사용자가 승인 카드로 허용한 권한입니다(quorum_request_permission). 방 설정을 손으로 켠 것과 같은 효과만 냅니다.
  grants = null,
} = {}) {
  const demo = Boolean(room?.demo);
  const canWrite = Boolean(writable);
  const fullAccess = Boolean(!demo && !workspaceOnly && (room?.fullAccess || grants?.fullAccess));
  const allowTestShell = Boolean(room?.allowTestShell || (!demo && (grants?.testShell || room?.fullAccess)) || fullAccess);
  const ghAccount = !demo && !workspaceOnly && room?.ghAccount ? String(room.ghAccount) : '';
  const capabilities = capabilitiesOf(agent);
  const computerMode = room?.computerMode === 'os' || !hasBrowserService ? 'os' : 'browser';
  const useOsComputer = Boolean(!demo && useComputer && computerMode === 'os');
  const useHeadedBrowser = Boolean(!demo && useComputer && computerMode === 'browser');

  const shellEnabled = Boolean(!demo && (canWrite ? allowTestShell : (fullAccess || ghAccount)));
  const daemonEnabled = Boolean(!demo && canWrite && allowTestShell && targetCwd);
  const protocolTools = [
    ...(deciding ? ['quorum_submit_decision'] : []),
    ...(canWrite ? ['quorum_report_result'] : []),
    ...(canWrite && !demo ? ['quorum_request_permission'] : []),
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
      // 외부 사이트 열기는 전체 권한에서도 사용자 승인을 받습니다.
      autoApprove: false,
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
      enabled: !demo && !workspaceOnly,
    },
  };
}
