import { agentEffortLevels } from './model-info.js';

// Honest per-provider capability declarations (inspired by T3 Code's ProviderAdapter capabilities).
// Each adapter exposes what its CLI natively supports vs. what Quorum provides via MCP bridges.
export const providerCapabilities = Object.freeze({
  claude: Object.freeze({
    id: 'claude',
    streaming: true,
    sessionResume: true,
    effortLevels: Object.freeze([...(agentEffortLevels.claude || [])]),
    mcpTransport: 'stdio-config',
    nativeStructuredOutput: true,
    nativeShellControl: 'allowedTools',
    nativeComputerUse: false,
    nativeBrowser: false,
    supportsSkipPermissions: true,
    supportsApprovalPrompt: true,
  }),
  codex: Object.freeze({
    id: 'codex',
    streaming: true,
    sessionResume: true,
    effortLevels: Object.freeze([...(agentEffortLevels.codex || [])]),
    mcpTransport: 'cli-override',
    nativeStructuredOutput: true,
    nativeShellControl: 'sandbox',
    nativeComputerUse: true,
    nativeBrowser: false,
    supportsSkipPermissions: true,
    supportsApprovalPrompt: true,
  }),
  anti: Object.freeze({
    id: 'anti',
    streaming: true,
    sessionResume: true,
    effortLevels: Object.freeze([...(agentEffortLevels.anti || [])]),
    mcpTransport: 'settings-overlay',
    nativeStructuredOutput: false,
    nativeShellControl: 'approvalMode',
    nativeComputerUse: false,
    nativeBrowser: false,
    supportsSkipPermissions: true,
    supportsApprovalPrompt: false,
  }),
});

export function capabilitiesOf(agent) {
  return providerCapabilities[agent] || {
    id: String(agent || ''),
    streaming: false,
    sessionResume: false,
    effortLevels: [],
    mcpTransport: 'none',
    nativeStructuredOutput: false,
    nativeShellControl: 'none',
    nativeComputerUse: false,
    nativeBrowser: false,
    supportsSkipPermissions: false,
    supportsApprovalPrompt: false,
  };
}
