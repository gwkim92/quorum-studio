import { installToolRuntime } from './lib/tool-runtime.js';
import { nodeSession, messageErrors, messageFacts } from './lib/session-policy.js';
import { createServer } from 'node:http';
import { blenderPreview, openBlenderPreview } from './lib/blender-preview.js';
import { archiveMessageImages, recoverMessageImage, openVideo } from './lib/message-images.js';
import { createSessionMail } from './lib/session-mail.js';
import { createFollowupQueue } from './lib/project-followups.js';
import { checkCoordinationVersion, saveCoordination, verifyInputs, writeConditions } from './lib/project-coordination.js';
import { checkTransferApproval, previewTransfer, saveTransfer } from './lib/project-transfer.js';
import { inspectProject, projectBoard, saveProjectBrief } from './lib/project-board.js';
import { spawn } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { constants, existsSync, readFileSync } from 'node:fs';
import { lock, release } from './lib/lock.js';
import { open, mkdir, realpath, rm, stat, writeFile } from 'node:fs/promises';
import { join, isAbsolute, relative, resolve, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { homedir } from 'node:os';
import { openStore } from './lib/store.js';
import { agentIds } from './lib/agents.js';
import { modelInfo, validEffort } from './lib/model-info.js';
import { canAttachWorkspace, canSetWorkspace, createCollaboration, enabledAgentsOf, recipients } from './lib/collaboration.js';
import { cleanAgentRoles } from './lib/collab-protocol.js';
import { discoverSiblingRepos, effectiveRelatedWorkspaces, validateRelatedWorkspace } from './lib/collab-decision.js';
import { resolveAutoMode, usesCoordinator, writeBlocked } from './lib/auto-mode.js';
import { roomAttention, roomHeldCount } from './lib/room-brief.js';
import {
  accountEnv, connections, continueAntigravityLogin, continueBrowserLogin, installProvider, profileProbe, runProvider,
  startAntigravityLogin, startBrowserLogin, stopAntigravityLogin, stopBrowserLogins, stopProviderInstall,
} from './lib/providers.js';
import { accountSupport, openAccounts } from './lib/accounts.js';
import { searchMessages, searchQuery, searchRuns } from './lib/run-search.js';
import { resolveContinuation } from './lib/task-continuation.js';
import { gitFileDiff, gitProjectInfo, gitRestoreFile, isRegisteredWorktree, listProjectFiles, workspaceFingerprint } from './lib/project-changes.js';
import { createCaptureService } from './lib/screen-capture.js';
import { createComputerUseService } from './lib/computer-use.js';
import { createBrowserService } from './lib/browser-control.js';
import { classifyCommand, createShellService } from './lib/command-policy.js';
import { listGhAccounts, resolveGhToken, validGhAccount } from './lib/gh-accounts.js';
import { localMcpPresets, probeMcp } from './lib/mcp-health.js';
import { discoverLocalMcpServers, openMcpRegistry, RECOMMENDED_MCP_PRESETS, sanitizeServerForClient } from './lib/mcp-registry.js';
import { createDaemonService } from './lib/daemon-service.js';
import { createTurnProtocolService } from './lib/turn-protocol-mcp.js';
import { createProviderSessionPool } from './lib/provider-session-pool.js';
import { createKeepAwake } from './lib/keep-awake.js';
import { assertCheckoutIdle } from './lib/shared-checkout-guard.js';
import { buildRuntimeDiagnostics, createEventLoopMonitor, createStreamBudget } from './lib/runtime-diagnostics.js';
import { createUsageLimitRecoveryWorker } from './lib/usage-limit-recovery.js';
import {
  attachmentFilePattern, backupDownload, body, createAssetRegistry, errorWith,
  imageMimeFromExt, imageTypes, json, security, streamFileHandle, streamVideo, validImageBuffer,
} from './lib/http-assets.js';
import { releaseTaskWorktree } from './lib/workflow-execution.js';
import { mergeWorktree, removeTaskWorktree, rollbackCheckpoint, worktreeMergeStatus } from './lib/git-checkpoints.js';
import { builtInConsensusCommands, consensusPresetIds, matchConsensusSlash, verifyDecisionChain } from './lib/consensus.js';
import { listReputation, resetReputation } from './lib/reputation.js';
import {
  appendSessionMemoryNote, relevantJournal, loadProjectContext, readWorkspaceMarkdownDocs, resolveSlashCommand,
  saveProjectMemory, saveProjectRule, syncSessionMemoryToWorkspace, updateRoomSessionMemory, writeWorkspaceMarkdownDoc,
} from './lib/project-memory.js';
import { listExternalSessions, readExternalSessionTranscript } from './lib/session-adoption.js';
import { addRoomAutomation, createAutomationScheduler, toggleRoomAutomation } from './lib/automations.js';
import { runEnvironmentDoctor } from './lib/env-doctor.js';
import { createHangWatchdog } from './lib/hang-watchdog.js';
import { setSharedSession } from './lib/account-sessions.js';
import { builtInAutopilotCommands, matchAutopilotSlash } from './lib/ship-pipeline.js';
import { createGitHubPr, createSafeCommit, generateCommitDraft, getGitWorkflowStatus } from './lib/git-workflow.js';
import { getProjectTree, readProjectFile, runProjectDiagnostics, searchProjectSymbols } from './lib/code-intel.js';
import { removeArtifact } from './lib/artifacts.js';
import { validateVerifyCommand } from './lib/verify-loop.js';
import { withinPath as within } from './lib/mcp-http.js';
import { createRemoteAccess, normalizeHost, PROXY_CHECK_PATH } from './lib/remote-access.js';
import { createRemoteStepUp, stepUpMessage } from './lib/remote-step-up.js';
import { createNotificationManager } from './lib/notify.js';
import { openBillingStore } from './lib/billing.js';
import { renderQrSvg } from './lib/qr-svg.js';
import { computeRunMetrics } from './lib/run-metrics.js';
import { connectCodeCommand, openLocalAuth } from './lib/local-auth.js';
import { openProjectMcpApprovals } from './lib/project-mcp-approval.js';

const root = fileURLToPath(new URL('.', import.meta.url));
const publicDir = join(root, 'public');
// Select the host before opening a store or taking the data lock.
async function launchOptions() {
  if (process.argv[2] === '--rust-dev') {
    return (await import('./scripts/rust-dev.mjs')).prepareRustDev(process.argv.slice(3));
  }
  if (process.argv[2] === '--rust-app') {
    if (process.argv.length !== 3) throw Error('Unexpected installed app options');
    return (await import('./lib/rust-app.js')).installedApp(root);
  }
  return { provider: runProvider, openStore };
}
const { provider: executeProvider, workflow, openStore: openRoomStore, createAuthPolicy, httpExecutable, toolRuntime } = await launchOptions();
if (toolRuntime) installToolRuntime(toolRuntime);
const sessionPolicy = workflow?.session ?? nodeSession;
const dataDir = resolve(process.env.QUORUM_DATA_DIR || process.env.HABLYU_DATA_DIR || join(root, '.data'));
const emptyWorkspace = join(dataDir, 'conversation');
const attachmentsRoot = join(dataDir, 'attachments');
const port = Number(process.env.PORT || 4387);
await mkdir(emptyWorkspace, { recursive: true, mode: 0o700 });
await mkdir(attachmentsRoot, { recursive: true, mode: 0o700 });
// 화면 인증과 프로젝트 .mcp.json 승인은 데이터 폴더가 아닌 보호 폴더에 둡니다(데이터 폴더가 작업 폴더 안에 있을 수 있음).
// 대화상자를 띄우지 못했을 때 화면이 안내할 명령입니다. 사용자가 자기 터미널에서 직접 실행해야 코드가 나옵니다.
const connectTerminalCommand = connectCodeCommand({ cliPath: join(root, 'scripts', 'cli.js'), dataDir, defaultDataDir: join(root, '.data'), authDir: process.env.QUORUM_AUTH_DIR });
const localAuth = openLocalAuth({ dataDir, authPolicy: createAuthPolicy?.(), terminalCommand: connectTerminalCommand });
// 페어링된 원격 기기가 이 Mac에서 명령이 실행될 수 있는 요청을 할 때 Mac 화면의 허용을 받습니다(로컬 화면 요청은 해당 없음).
const remoteStepUp = createRemoteStepUp();
const projectMcpApprovals = openProjectMcpApprovals({ file: localAuth.paths.projectMcpFile });

const server = createServer();
let store;
let collaboration, mail;
let accounts;
let captures;
let computer;
let browser;
let shell;
let daemon;
let protocol;
let sessionPool;
let keepAwake;
let limitRecovery;
let hangWatchdog;
let automations, followups;
let remote;
let mcpRegistry;
const probingMcp = new Set();
function mcpCatalog() {
  return { servers: mcpRegistry.listForClient(), enabledCount: mcpRegistry.enabledCount(),
    presets: [...localMcpPresets(root), ...RECOMMENDED_MCP_PRESETS] };
}
let notifier;
let billingStore;
let shuttingDown = false;
const streams = new Set();
const startedAt = new Date().toISOString();
const eventLoopMonitor = createEventLoopMonitor();
const streamBudget = createStreamBudget();

const {
  appVersion, versionedIndexHtml, pairingPublicAssets, pairingHtml,
} = createAssetRegistry({ root, publicDir });

const staticFiles = new Map([
  ['/', [join(publicDir, 'index.html'), 'text/html; charset=utf-8']],
  ['/favicon.ico', [join(publicDir, 'favicon.ico'), 'image/x-icon']],
  ['/favicon-16x16.png', [join(publicDir, 'favicon-16x16.png'), 'image/png']],
  ['/favicon-32x32.png', [join(publicDir, 'favicon-32x32.png'), 'image/png']],
  ['/favicon.svg', [join(publicDir, 'favicon.svg'), 'image/svg+xml; charset=utf-8']],
  ['/og-image.png', [join(publicDir, 'og-image.png'), 'image/png']],
  ['/app.js', [join(publicDir, 'app.js'), 'text/javascript; charset=utf-8']],
  ['/session-mail.js', [join(publicDir, 'session-mail.js'), 'text/javascript; charset=utf-8']],
  ['/project-followups.js', [join(publicDir, 'project-followups.js'), 'text/javascript; charset=utf-8']],
  ['/project-coordination.js', [join(publicDir, 'project-coordination.js'), 'text/javascript; charset=utf-8']],
  ['/project-recovery.js', [join(publicDir, 'project-recovery.js'), 'text/javascript; charset=utf-8']],
  ['/project-transfer.js', [join(publicDir, 'project-transfer.js'), 'text/javascript; charset=utf-8']],
  ['/project-board.js', [join(publicDir, 'project-board.js'), 'text/javascript; charset=utf-8']],
  ['/diff.js', [join(publicDir, 'diff.js'), 'text/javascript; charset=utf-8']],
  ['/markdown.js', [join(publicDir, 'markdown.js'), 'text/javascript; charset=utf-8']],
  ['/markdown-text.js', [join(publicDir, 'markdown-text.js'), 'text/javascript; charset=utf-8']],
  ['/feed-groups.js', [join(publicDir, 'feed-groups.js'), 'text/javascript; charset=utf-8']],
  ['/page-title.js', [join(publicDir, 'page-title.js'), 'text/javascript; charset=utf-8']],
  ['/layout-rules.js', [join(publicDir, 'layout-rules.js'), 'text/javascript; charset=utf-8']],
  ['/quota-ui.js', [join(publicDir, 'quota-ui.js'), 'text/javascript; charset=utf-8']],
  ['/storage-ui.js', [join(publicDir, 'storage-ui.js'), 'text/javascript; charset=utf-8']],
  ['/search-ui.js', [join(publicDir, 'search-ui.js'), 'text/javascript; charset=utf-8']],
  ['/composer-extras.js', [join(publicDir, 'composer-extras.js'), 'text/javascript; charset=utf-8']],
  ['/code-ui.js', [join(publicDir, 'code-ui.js'), 'text/javascript; charset=utf-8']],
  ['/quorum-ui.js', [join(publicDir, 'quorum-ui.js'), 'text/javascript; charset=utf-8']],
  ['/remote-ui.js', [join(publicDir, 'remote-ui.js'), 'text/javascript; charset=utf-8']],
  ['/mcp-ui.js', [join(publicDir, 'mcp-ui.js'), 'text/javascript; charset=utf-8']],
  ['/voice-ui.js', [join(publicDir, 'voice-ui.js'), 'text/javascript; charset=utf-8']],
  ['/i18n.js', [join(publicDir, 'i18n.js'), 'text/javascript; charset=utf-8']],
  ['/preview-ui.js', [join(publicDir, 'preview-ui.js'), 'text/javascript; charset=utf-8']],
  ['/billing-ui.js', [join(publicDir, 'billing-ui.js'), 'text/javascript; charset=utf-8']],
  ['/ui-format.js', [join(publicDir, 'ui-format.js'), 'text/javascript; charset=utf-8']],
  ['/diagnostics-ui.js', [join(publicDir, 'diagnostics-ui.js'), 'text/javascript; charset=utf-8']],
  ['/metrics-ui.js', [join(publicDir, 'metrics-ui.js'), 'text/javascript; charset=utf-8']],
  ['/account-ui.js', [join(publicDir, 'account-ui.js'), 'text/javascript; charset=utf-8']],
  ['/citations-ui.js', [join(publicDir, 'citations-ui.js'), 'text/javascript; charset=utf-8']],
  ['/diff-review-ui.js', [join(publicDir, 'diff-review-ui.js'), 'text/javascript; charset=utf-8']],
  ['/diff-rail-ui.js', [join(publicDir, 'diff-rail-ui.js'), 'text/javascript; charset=utf-8']],
  ['/needs-you-ui.js', [join(publicDir, 'needs-you-ui.js'), 'text/javascript; charset=utf-8']],
  ['/orca-tools-ui.js', [join(publicDir, 'orca-tools-ui.js'), 'text/javascript; charset=utf-8']],
  ['/gh-account-ui.js', [join(publicDir, 'gh-account-ui.js'), 'text/javascript; charset=utf-8']],
  ['/sidebar-ui.js', [join(publicDir, 'sidebar-ui.js'), 'text/javascript; charset=utf-8']],
  ['/sound-ui.js', [join(publicDir, 'sound-ui.js'), 'text/javascript; charset=utf-8']],
  ['/git-quickbar-ui.js', [join(publicDir, 'git-quickbar-ui.js'), 'text/javascript; charset=utf-8']],
  ['/terminal-drawer-ui.js', [join(publicDir, 'terminal-drawer-ui.js'), 'text/javascript; charset=utf-8']],
  ['/uistacks-ui.js', [join(publicDir, 'uistacks-ui.js'), 'text/javascript; charset=utf-8']],
  ['/api-client.js', [join(publicDir, 'api-client.js'), 'text/javascript; charset=utf-8']],
  ['/local-auth-ui.js', [join(publicDir, 'local-auth-ui.js'), 'text/javascript; charset=utf-8']],
  ['/project-mcp-ui.js', [join(publicDir, 'project-mcp-ui.js'), 'text/javascript; charset=utf-8']],
  ['/markdown-it.js', [fileURLToPath(import.meta.resolve('markdown-it/browser')), 'text/javascript; charset=utf-8']],
  ['/styles.css', [join(publicDir, 'styles.css'), 'text/css; charset=utf-8']],
  ['/manifest.webmanifest', [join(publicDir, 'manifest.webmanifest'), 'application/manifest+json; charset=utf-8']],
  ['/icons/icon.svg', [join(publicDir, 'icons', 'icon.svg'), 'image/svg+xml; charset=utf-8']],
  ['/icons/icon-192.png', [join(publicDir, 'icons', 'icon-192.png'), 'image/png']],
  ['/icons/icon-512.png', [join(publicDir, 'icons', 'icon-512.png'), 'image/png']],
  ['/icons/icon-maskable-512.png', [join(publicDir, 'icons', 'icon-maskable-512.png'), 'image/png']],
  ['/icons/apple-touch-icon.png', [join(publicDir, 'icons', 'apple-touch-icon.png'), 'image/png']],
]);

async function workspacePath(input) {
  if (input === undefined || input === '') return '';
  if (typeof input !== 'string' || input.length > 2500) throw errorWith(400, '프로젝트 경로를 확인하세요.');
  const path = input.trim().replace(/^~(?=\/)/, homedir());
  if (!isAbsolute(path)) throw errorWith(400, '프로젝트 폴더의 전체 경로를 입력하세요.');
  let actual;
  try {
    actual = await realpath(path);
    if (!(await stat(actual)).isDirectory()) throw Error();
  } catch { throw errorWith(400, '프로젝트 폴더를 찾지 못했습니다. 경로를 확인하세요.'); }
  if (within(actual, homedir()) || within(actual, root) || within(root, actual) || within(actual, dataDir) || within(dataDir, actual)) {
    throw errorWith(400, '프로젝트 전용 폴더를 지정하세요. 홈·합류 앱·채팅 데이터 폴더는 사용할 수 없습니다.');
  }
  return actual;
}

function roomSummary(room) {
  const { id, name, workspace, demo } = room;
  const lastMessageAt = Array.isArray(room.messages) && room.messages.length ? room.messages[room.messages.length - 1]?.at : '';
  const updatedAt = room.run?.endedAt || room.run?.startedAt || lastMessageAt || '';
  return {
    id, name, workspace, demo, mail: mail?.summary(room),
    coordinator: agentIds.includes(room.coordinator) ? room.coordinator : 'codex',
    status: room.run?.status,
    pendingPlan: room.plan?.status === 'pending',
    attention: roomAttention(room),
    // 주의 표시가 '확인 필요'(review)이고 그 까닭이 보류 작업이면 그 수입니다. 화면은 이때 '보류'라고 적습니다.
    ...(roomHeldCount(room) && { held: roomHeldCount(room) }),
    updatedAt,
    ghAccount: room.ghAccount || '',
    projectName: (workspace && store.data.projects?.[workspace]?.name) || '',
  };
}

// 클라이언트로 보내는 방 데이터입니다. 이 방에서 계속 허용한 MCP 도구(mcpAllowed)는 서버 메모리에만 있어
// 보낼 때만 붙이고 store의 room 객체에는 넣지 않습니다(rooms.json에 저장되지 않습니다).
function clientRoom(room) {
  const allowed = collaboration?.mcpAllowed(room.id) || [];
  const journal = relevantJournal(store.data.rooms, room, '', 30);
  const result = { ...room, ...(allowed.length && { mcpAllowed: allowed }) };
  delete result.followup;
  const version = mail?.summary(room)?.version;
  if (version) result.mailVersion = version;
  if (journal.length) result.projectJournal = journal;
  else delete result.projectJournal;
  if (!room.demo && room.workspace) {
    const siblings = discoverSiblingRepos(room.workspace);
    const effective = effectiveRelatedWorkspaces(room);
    if (typeof room.allowSiblingRepos !== 'boolean' && room.fullAccess) {
      result.allowSiblingRepos = true;
    }
    if (effective.length) result.effectiveRelatedWorkspaces = effective;
    if (siblings.length) {
      result.detectedSiblingRepos = siblings.map(path => ({ name: path.split('/').filter(Boolean).pop() || path, path }));
    }
  }
  return result;
}

// On the private socket Rust frames these records as SSE and adds pings.
// JSON.stringify escapes CR/LF, so a record can span chunks without ambiguity.
function eventFrame(name, data, seq = 0) {
  if (httpExecutable) return seq + '\t' + name + '\t' + data + '\n';
  return (seq ? 'id: ' + seq + '\n' : '') + 'event: ' + name + '\ndata: ' + data + '\n\n';
}

const publishedSummaries = new Map();
function closeStream(stream) {
  if (!stream) return;
  streams.delete(stream);
  if (stream.ping) {
    clearInterval(stream.ping);
    stream.ping = null;
  }
}

function sendStream(stream, frame) {
  if (!stream?.res) {
    closeStream(stream);
    return false;
  }
  const ok = streamBudget.write(stream.res, frame);
  if (!ok) closeStream(stream);
  return ok;
}

function broadcast(room) {
  const roomData = JSON.stringify(clientRoom(room));
  const seq = store.appendEvent?.(room.id, 'room', roomData) || 0;
  const event = eventFrame('room', roomData, seq);
  const summary = JSON.stringify(roomSummary(room));
  const changed = publishedSummaries.get(room.id) !== summary;
  if (changed) publishedSummaries.set(room.id, summary);
  const summaryEvent = changed ? eventFrame('room-summary', summary) : '';
  for (const stream of [...streams]) {
    if (stream.roomId === room.id && !sendStream(stream, event)) continue;
    if (summaryEvent) sendStream(stream, summaryEvent);
  }
}

function broadcastDelta(roomId, payload) {
  const data = JSON.stringify(payload);
  const seq = store.appendEvent?.(roomId, 'room-delta', data) || 0;
  const event = eventFrame('room-delta', data, seq);
  for (const stream of [...streams]) {
    if (stream.roomId !== roomId) continue;
    sendStream(stream, event);
  }
}

function broadcastDaemons(roomId, daemons) {
  const event = eventFrame('room-daemons', JSON.stringify({ daemons }));
  for (const stream of [...streams]) {
    if (stream.roomId !== roomId) continue;
    sendStream(stream, event);
  }
}

const latestBrowserLive = new Map();
function broadcastBrowser(roomId, payload) {
  if (!roomId || !payload) return;
  const prev = latestBrowserLive.get(roomId);
  const next = payload.phase === 'closed'
    ? (prev ? { ...prev, phase: 'closed', at: payload.at } : null)
    : payload.phase === 'acting' && prev && !payload.imageUrl
      ? { ...prev, ...payload, imageUrl: prev.imageUrl, width: prev.width, height: prev.height }
      : payload;
  if (next) latestBrowserLive.set(roomId, next);
  const event = eventFrame('room-browser', JSON.stringify(next || payload));
  for (const stream of [...streams]) {
    if (stream.roomId !== roomId) continue;
    sendStream(stream, event);
  }
}

function broadcastRoomDeleted(id) {
  publishedSummaries.delete(id);
  latestBrowserLive.delete(id);
  const event = eventFrame('room-deleted', JSON.stringify({ id }));
  for (const stream of [...streams]) {
    sendStream(stream, event);
  }
}

function broadcastStorage(state) {
  const event = eventFrame('storage', JSON.stringify(state));
  for (const stream of [...streams]) {
    sendStream(stream, event);
  }
}

function roomName(input) {
  const name = typeof input === 'string' && input.trim();
  if (!name || name.length > 48) throw errorWith(400, '방 이름을 1자 이상, 48자 이하로 입력하세요.');
  return name;
}

async function checkWorkspace(room) {
  if (room.workspace && await workspacePath(room.workspace) !== room.workspace) {
    throw errorWith(409, '프로젝트 폴더의 실제 경로가 바뀌었습니다. 새 경로로 방을 만들어 주세요.');
  }
}

async function checkWorktree(room, input) {
  if (input === undefined) return;
  const path = await workspacePath(input);
  if (!path || room.demo || !room.workspace || !await isRegisteredWorktree(room.workspace, path)) {
    throw errorWith(400, '이 방의 Git 프로젝트에 등록된 작업 사본을 지정하세요.');
  }
  return path;
}

const connectionCache = new Map();
const lastAgentSnapshots = new Map();
const cacheTtlMs = list => (Array.isArray(list) && list.some(item => item.installed && item.loggedIn === null) ? 5000 : 60000);
// 연결 정보에 에이전트별 계정 프로필을 덧붙입니다. 비활성 프로필의 로그인 여부는 details일 때만 확인합니다.
async function withProfiles(list, details) {
  return Promise.all(list.map(async link => {
    const view = accounts.view(link.id);
    if (!view) return link;
    const accountSwitch = view.supported ? { supported: true, overrides: view.overrides } : { supported: false, reason: view.reason };
    const profiles = await Promise.all(view.profiles.map(async (profile, index) => {
      const probe = profile.active
        ? {
            loggedIn: link.loggedIn,
            ...(link.account?.plan && { plan: link.account.plan }),
            ...(link.account?.email && { email: link.account.email }),
          }
        : details && link.installed
          ? await profileProbe(link.id, view.env[index]).catch(() => ({ loggedIn: null }))
          : undefined;
      const { active, ...rest } = profile;
      return {
        ...rest,
        active,
        ...(probe?.loggedIn !== undefined && { loggedIn: probe.loggedIn }),
        ...(probe?.plan && { plan: probe.plan }),
        ...(probe?.email && { email: probe.email }),
      };
    }));
    const current = profiles.find(profile => profile.active) || profiles[0];
    return { ...link, accountSwitch, profile: current ? { id: current.id, name: current.name } : undefined, profiles };
  }));
}

function recordSnapshots(details, list) {
  if (!Array.isArray(list)) return;
  const now = Date.now();
  const bucket = lastAgentSnapshots.get(details) || new Map();
  for (const item of list) {
    if (item?.id) bucket.set(item.id, { at: now, item });
  }
  lastAgentSnapshots.set(details, bucket);
}

function checkConnections(refresh, details, onlyAgent = '') {
  const validOnly = agentIds.includes(onlyAgent) ? onlyAgent : '';
  if (validOnly) {
    const bucket = lastAgentSnapshots.get(details);
    const now = Date.now();
    const canReuseOthers = bucket && agentIds.every(id => {
      if (id === validOnly) return true;
      const snap = bucket.get(id);
      return snap && now - snap.at <= 60000;
    });
    if (canReuseOthers) {
      const value = (async () => {
        const cua = computer ? await computer.status({ refresh: false }).catch(() => null) : null;
        const partial = await connections(emptyWorkspace, details, accounts.envs(), {
          ...(cua ? { computerAvailable: Boolean(cua.ok) } : {}),
          onlyAgents: [validOnly],
        });
        const [updated] = await withProfiles(partial, details);
        const merged = agentIds.map(id => (id === validOnly ? updated : bucket.get(id).item)).filter(Boolean);
        recordSnapshots(details, merged);
        if (details) {
          try { limitRecovery?.reconcileQuota?.(merged); } catch {}
        }
        return merged;
      })();
      const entry = { at: Date.now(), ttl: 60000, value };
      value.then(list => { entry.ttl = cacheTtlMs(list); }).catch(() => connectionCache.delete(details));
      connectionCache.set(details, entry);
      return value;
    }
  }

  let cached = connectionCache.get(details);
  if (!cached || refresh || Date.now() - cached.at > (cached.ttl ?? 60000)) {
    cached = {
      at: Date.now(),
      ttl: 60000,
      value: (async () => {
        const cua = computer ? await computer.status({ refresh }).catch(() => null) : null;
        const list = await connections(emptyWorkspace, details, accounts.envs(), cua ? { computerAvailable: Boolean(cua.ok) } : {});
        const withP = await withProfiles(list, details);
        recordSnapshots(details, withP);
        if (details) {
          try { limitRecovery?.reconcileQuota?.(withP); } catch {}
        }
        return withP;
      })(),
    };
    cached.value.then(list => { cached.ttl = cacheTtlMs(list); }).catch(() => connectionCache.delete(details));
    connectionCache.set(details, cached);
  }
  return cached.value;
}

// Mac 네이티브 컴퓨터 사용 가능 여부입니다. 진행자·배정이 고른 컴퓨터 사용을 켤지 정할 때 씁니다.
async function nativeComputerReady() {
  if (computer) return Boolean((await computer.status().catch(() => null))?.ok);
  const cached = connectionCache.get(false) || connectionCache.get(true);
  const list = await (cached?.value ?? checkConnections(false, false)).catch(() => []);
  return list.some(item => item.computerUse === true);
}

function accountsChanged(agent) {
  connectionCache.clear();
  if (agent) {
    for (const bucket of lastAgentSnapshots.values()) bucket.delete(agent);
    try { limitRecovery?.markRecovered?.([agent], 'account'); } catch {}
  } else {
    lastAgentSnapshots.clear();
  }
}

function checkAgentIdle(agent, action) {
  if (collaboration.busyAgents().has(agent)) {
    throw errorWith(409, `${agentSubjects[agent]} 실행 중이라 계정을 ${action}할 수 없습니다. 진행 중인 요청이 끝난 뒤 다시 시도하세요.`);
  }
}
const agentSubjects = { anti: '안티가', claude: '클로가', codex: '코덱이' };

const CODE_DIALOG_LIMIT = 6;
const CODE_DIALOG_WINDOW_MS = 10 * 60 * 1000;
const codeDialogRequests = [];

// 리버스 프록시가 붙이는 헤더입니다. 이 가운데 하나라도 있으면 이 Mac의 직접 요청으로 보지 않습니다.
const proxyHeaderNames = [
  'x-forwarded-host', 'x-forwarded-for', 'x-forwarded-proto', 'x-forwarded-server', 'x-forwarded-port', 'x-real-ip', 'forwarded', 'via',
  'cf-connecting-ip', 'true-client-ip', 'x-client-ip', 'tailscale-user-login', 'ngrok-skip-browser-warning',
];

function headerHost(value) {
  try { return value ? new URL(String(value)).host : ''; } catch { return ''; }
}

// 원격 기기에서 온 요청이면 Mac 화면의 허용을 받은 기기인지 확인하고, 아니면 까닭과 다음 행동을 담아 거절합니다.
async function requireStepUp(remoteDevice, action) {
  if (!remoteDevice) return;
  const result = await remoteStepUp.request(remoteDevice, action);
  if (!result.ok) throw Object.assign(errorWith(403, stepUpMessage(result.reason)), { stepUp: result.reason });
}

// 화면 연결 경로입니다. 코드는 맥 화면(대화상자)이나 사용자가 직접 실행한 터미널에만 나오므로, 이 경로를 HTTP로 불러도 토큰을 얻지 못합니다.
async function handleLocalAuth(req, res, url) {
  if (req.method === 'GET' && url.pathname === '/api/local-auth/status') {
    return json(res, 200, { authenticated: Boolean(localAuth.authorize(req, url)), pending: localAuth.pendingCode() });
  }
  if (req.method === 'POST' && url.pathname === '/api/local-auth/request') {
    await body(req).catch(() => ({}));
    // 맥 화면 대화상자는 10분에 여섯 번까지만 띄웁니다. 넘으면 터미널에서 코드를 받는 안내로 돌립니다.
    const nowMs = Date.now();
    while (codeDialogRequests.length && nowMs - codeDialogRequests[0] > CODE_DIALOG_WINDOW_MS) codeDialogRequests.shift();
    if (codeDialogRequests.length >= CODE_DIALOG_LIMIT) return json(res, 200, { ok: true, dialog: false, command: connectTerminalCommand });
    codeDialogRequests.push(nowMs);
    return json(res, 200, { ok: true, ...(await localAuth.requestCode()) });
  }
  if (req.method === 'POST' && url.pathname === '/api/local-auth/redeem') {
    const input = await body(req);
    const redeemed = await localAuth.redeemCode(input?.code, { label: input?.label });
    if (!redeemed) throw errorWith(401, '코드가 맞지 않거나 만료되었습니다. 새 코드를 받아 다시 입력하세요.');
    return json(res, 200, { ok: true, ...redeemed });
  }
  throw errorWith(404, '요청한 화면을 찾을 수 없습니다.');
}

server.on('request', async (req, res) => {
  security(res);
  try {
    if (rustHttp && !rustHttp.accepts(req)) return json(res, 403, { error: '요청을 처리할 수 없습니다.' });
    const currentPort = httpPort();
    const rawHost = String(req.headers.host || '').trim();
    const forwardedHost = String(req.headers['x-forwarded-host'] || '').split(',')[0].trim();
    const hasProxyHeader = proxyHeaderNames.some(name => req.headers[name]);
    // Host만으로는 로컬이라 믿지 않습니다. 프록시 헤더가 있거나, HTTP/1.0(프록시 기본 전달 방식)이거나,
    // 리모트 주소의 페이지에서 보낸 요청(Origin·Referer)이면 원격 요청으로 다룹니다.
    const fromRemotePage = Boolean(remote?.isEnabled()) && [req.headers.origin, req.headers.referer]
      .some(value => { const host = headerHost(value); return Boolean(host) && remote.isAllowedHost(host); });
    const isDirectLocal = !hasProxyHeader && req.httpVersion !== '1.0' && !fromRemotePage
      && (rawHost === `127.0.0.1:${currentPort}` || rawHost === `localhost:${currentPort}`);
    const effectiveHost = (isDirectLocal ? rawHost : (forwardedHost || rawHost)).trim();
    const isHttps = !isDirectLocal && (
      String(req.headers['x-forwarded-proto'] || '').split(',')[0].trim().toLowerCase() === 'https'
      || Boolean(remote?.publicUrl()?.startsWith('https://'))
    );
    const originHost = isDirectLocal ? rawHost : normalizeHost(effectiveHost);
    const expectedOrigin = `${isHttps ? 'https' : 'http'}://${originHost}`;

    // 에이전트 MCP 프로세스의 화면 캡처·컴퓨터 사용 요청입니다. 브라우저·원격 요청은 받지 않고 로컬 루프백 + 턴 토큰으로만 엽니다.
    if (req.url === '/api/capture') {
      if (!isDirectLocal) throw errorWith(403, '로컬 주소에서만 열 수 있습니다.');
      if (shuttingDown || !captures) throw errorWith(503, '앱을 시작하거나 종료하는 중입니다.');
      return await captures.handle(req, res);
    }
    if (req.url === '/api/computer') {
      if (!isDirectLocal) throw errorWith(403, '로컬 주소에서만 열 수 있습니다.');
      if (shuttingDown || !computer) throw errorWith(503, '앱을 시작하거나 종료하는 중입니다.');
      return await computer.handle(req, res);
    }
    if (req.url === '/api/browser') {
      if (!isDirectLocal) throw errorWith(403, '로컬 주소에서만 열 수 있습니다.');
      if (shuttingDown || !browser) throw errorWith(503, '앱을 시작하거나 종료하는 중입니다.');
      return await browser.handle(req, res);
    }
    if (req.url === '/api/shell') {
      if (!isDirectLocal) throw errorWith(403, '로컬 주소에서만 열 수 있습니다.');
      if (shuttingDown || !shell) throw errorWith(503, '앱을 시작하거나 종료하는 중입니다.');
      return await shell.handle(req, res);
    }
    if (req.url === '/api/daemon') {
      if (!isDirectLocal) throw errorWith(403, '로컬 주소에서만 열 수 있습니다.');
      if (shuttingDown || !daemon) throw errorWith(503, '앱을 시작하거나 종료하는 중입니다.');
      return await daemon.handle(req, res);
    }
    if (req.url === '/api/protocol') {
      if (!isDirectLocal) throw errorWith(403, '로컬 주소에서만 열 수 있습니다.');
      if (shuttingDown || !protocol) throw errorWith(503, '앱을 시작하거나 종료하는 중입니다.');
      return await protocol.handle(req, res);
    }

    // 직접 입력 리모트 주소를 켤 때 보내는 확인 요청입니다. 프록시를 거쳐 어떻게 도착했는지만 기록하고 아무것도 돌려주지 않습니다.
    if (req.method === 'GET' && String(req.url || '').startsWith(PROXY_CHECK_PATH)) {
      const nonce = String(req.url).slice(PROXY_CHECK_PATH.length).split('?')[0];
      const known = /^[A-Za-z0-9_-]{16,64}$/u.test(nonce) && Boolean(remote?.recordProxyCheck(nonce, { direct: isDirectLocal, host: effectiveHost }));
      res.writeHead(known ? 204 : 404);
      res.end();
      return;
    }

    if (!isDirectLocal) {
      if (!remote?.isEnabled() || !remote.isAllowedHost(effectiveHost)) {
        throw errorWith(403, '허용된 리모트 주소에서만 열 수 있습니다.');
      }
    }

    // 외부 페이지·카메라 QR 링크로 앱을 여는 최상위 문서 이동(GET /, GET /pair)만 cross-site를 허용합니다.
    // /api/*, 정적 스크립트, POST, iframe 안 열기는 그대로 막고, Origin 불일치 검사도 그대로입니다.
    const crossSite = req.headers['sec-fetch-site'] === 'cross-site';
    const reqPath = String(req.url || '').split('?')[0];
    const openApp = req.method === 'GET' && (reqPath === '/' || reqPath === '/pair')
      && req.headers['sec-fetch-mode'] === 'navigate' && req.headers['sec-fetch-dest'] === 'document';
    if ((crossSite && !openApp) || (req.headers.origin && req.headers.origin !== expectedOrigin)) {
      throw errorWith(403, '이 앱에서 보낸 요청만 허용합니다.');
    }
    if (!['GET', 'POST'].includes(req.method)) throw errorWith(405, '지원하지 않는 요청입니다.');
    if (req.method === 'POST' && req.headers.origin !== expectedOrigin) throw errorWith(403, '이 앱에서 보낸 요청만 허용합니다.');
    if (shuttingDown || !store || !remote) throw errorWith(503, '앱을 시작하거나 종료하는 중입니다.');

    const url = new URL(req.url, expectedOrigin);

    if (url.pathname === '/pair') {
      if (req.method !== 'GET') throw errorWith(405, '지원하지 않는 요청입니다.');
      const code = url.searchParams.get('code') || '';
      if (!code) {
        res.writeHead(401, { 'content-type': 'text/html; charset=utf-8' });
        res.end(pairingHtml({ invalid: false }));
        return;
      }
      const redeemed = remote.redeemPairingCode(code, { userAgent: req.headers['user-agent'] });
      if (!redeemed) {
        res.writeHead(401, { 'content-type': 'text/html; charset=utf-8' });
        res.end(pairingHtml({ invalid: true }));
        return;
      }
      res.setHeader('Set-Cookie', remote.cookieHeader(redeemed.cookieValue, { secure: isHttps }));
      res.writeHead(302, { Location: '/' });
      res.end();
      return;
    }

    if (req.method === 'POST' && url.pathname === '/api/remote/pair') {
      const { code, label } = await body(req);
      const redeemed = remote.redeemPairingCode(code, { userAgent: req.headers['user-agent'], label });
      if (!redeemed) throw errorWith(401, '페어링 코드가 유효하지 않거나 만료되었습니다.');
      res.setHeader('Set-Cookie', remote.cookieHeader(redeemed.cookieValue, { secure: isHttps }));
      return json(res, 200, { ok: true, device: redeemed.device });
    }

    let remoteDevice = null;
    if (!isDirectLocal) {
      if (req.method === 'GET' && pairingPublicAssets.has(url.pathname)) {
        const asset = staticFiles.get(url.pathname);
        if (asset) {
          const [path, type] = asset;
          const file = await open(path);
          streamFileHandle(file, res, type);
          return;
        }
      }
      remoteDevice = remote.authenticate(req, res, { secure: isHttps });
      if (!remoteDevice) {
        if (req.method === 'GET' && url.pathname === '/') {
          res.writeHead(401, { 'content-type': 'text/html; charset=utf-8' });
          res.end(pairingHtml({ invalid: false }));
          return;
        }
        return json(res, 401, { error: '원격 기기 인증이 필요합니다. 맥에서 QR 코드를 다시 스캔하세요.', authRequired: true });
      }
    }

    // 로컬 요청은 화면 인증(헤더 토큰, GET은 읽기 표)이 있어야 /api/*를 엽니다. Host·Origin 헤더는 누구나 꾸밀 수 있어서 이것만으로는 막지 못합니다.
    // 일부 경로 정규식이 대소문자를 가리지 않으므로(/i) 소문자로 바꿔 판정합니다.
    const apiPath = url.pathname.toLowerCase();
    let localAccess;
    if (isDirectLocal && apiPath.startsWith('/api/') && url.pathname !== '/api/version') {
      if (url.pathname.startsWith('/api/local-auth/')) return await handleLocalAuth(req, res, url);
      localAccess = localAuth.authorize(req, url);
      if (!localAccess) {
        return json(res, 401, { error: '이 창은 아직 Quorum에 연결되지 않았습니다. 맥에 띄운 코드로 연결하세요.', localAuthRequired: true });
      }
    }

    if (req.method === 'GET' && url.pathname === '/api/version') {
      const runningRooms = (store.data.rooms || []).filter(item => item?.run?.status === 'running').length;
      return json(res, 200, { version: appVersion, startedAt, runningRooms });
    }

    if (url.pathname.startsWith('/api/remote/')) {
      if (req.method === 'GET' && url.pathname === '/api/remote/status') {
        if (!isDirectLocal) {
          return json(res, 200, {
            isRemoteClient: true,
            enabled: true,
            device: remoteDevice,
            appVersion,
            startedAt,
          });
        }
        return json(res, 200, {
          ...(await remote.status({ refresh: url.searchParams.get('refresh') === 'yes' })),
          isRemoteClient: false,
          appVersion,
          startedAt,
        });
      }
      if (!isDirectLocal) throw errorWith(403, '리모트 설정은 맥 로컬 화면에서만 변경할 수 있습니다.');
      if (req.method === 'GET' && url.pathname === '/api/remote/qr.svg') {
        const code = url.searchParams.get('code') || '';
        const entry = remote.getPairingEntry(code);
        if (!entry) throw errorWith(404, '유효한 페어링 코드를 찾지 못했습니다.');
        const base = remote.publicUrl() || `http://127.0.0.1:${currentPort}`;
        const svg = renderQrSvg(`${base}/pair?code=${encodeURIComponent(entry.code)}`);
        res.writeHead(200, { 'content-type': 'image/svg+xml; charset=utf-8' });
        res.end(svg);
        return;
      }
      if (req.method === 'POST' && url.pathname === '/api/remote/enable') {
        const { provider, customUrl, tunnelToken, clearTunnelToken, preventSleep } = await body(req);
        return json(res, 200, {
          ...(await remote.enable({ provider, customUrl, tunnelToken, clearTunnelToken, preventSleep })),
          isRemoteClient: false,
          appVersion,
          startedAt,
        });
      }
      if (req.method === 'POST' && url.pathname === '/api/remote/disable') {
        await body(req).catch(() => ({}));
        return json(res, 200, {
          ...(await remote.disable()),
          isRemoteClient: false,
          appVersion,
          startedAt,
        });
      }
      if (req.method === 'POST' && url.pathname === '/api/remote/sleep') {
        const { preventSleep } = await body(req);
        return json(res, 200, {
          ...(await remote.setPreventSleep(preventSleep === true)),
          isRemoteClient: false,
          appVersion,
          startedAt,
        });
      }
      if (req.method === 'POST' && url.pathname === '/api/remote/pair-code') {
        const input = await body(req).catch(() => ({}));
        const created = remote.createPairingCode({ label: input?.label || '' });
        return json(res, 201, {
          ...created,
          qrUrl: `/api/remote/qr.svg?code=${encodeURIComponent(created.code)}`,
        });
      }
      if (req.method === 'POST' && url.pathname === '/api/remote/devices/revoke') {
        const input = await body(req);
        if (input?.all === true) {
          remote.revokeAllDevices();
        } else if (typeof input?.id === 'string' && input.id.trim()) {
          if (!remote.revokeDevice(input.id.trim())) throw errorWith(404, '해당 기기를 찾지 못했습니다.');
        } else {
          throw errorWith(400, '해제할 기기를 지정하세요.');
        }
        return json(res, 200, {
          ...(await remote.status({ refresh: false })),
          isRemoteClient: false,
          appVersion,
          startedAt,
        });
      }
      throw errorWith(404, '요청한 화면을 찾을 수 없습니다.');
    }
    const captureImage = /^\/api\/captures\/([\w-]{1,90})\/((?:capture|computer|browser)-\d{2}\.png)$/u.exec(url.pathname);
    if (captureImage) {
      if (req.method !== 'GET') throw errorWith(405, '지원하지 않는 요청입니다.');
      if (!captures) throw errorWith(404, '캡처 이미지를 찾을 수 없습니다.');
      const file = await open(join(captures.root, captureImage[1], captureImage[2])).catch(() => null);
      if (!file) throw errorWith(404, '캡처 이미지를 찾을 수 없습니다.');
      streamFileHandle(file, res, 'image/png');
      return;
    }
    if (req.method === 'GET' && url.pathname === '/' && versionedIndexHtml) {
      res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' });
      res.end(versionedIndexHtml);
      return;
    }
    const staticFile = staticFiles.get(url.pathname);
    if (req.method === 'GET' && staticFile) {
      const [path, type] = staticFile;
      const file = await open(path);
      streamFileHandle(file, res, type);
      return;
    }

    if (req.method === 'GET' && url.pathname === '/api/connections') {
      const onlyAgent = url.searchParams.get('agent') || '';
      return json(res, 200, await checkConnections(url.searchParams.get('refresh') === 'yes', url.searchParams.get('details') === 'yes', onlyAgent));
    }
    if (req.method === 'GET' && url.pathname === '/api/gh/accounts') {
      return json(res, 200, await listGhAccounts());
    }
    if (req.method === 'GET' && url.pathname === '/api/mcp/servers') {
      return json(res, 200, mcpCatalog());
    }
    if (req.method === 'POST' && url.pathname === '/api/mcp/blender/preview') {
      if (!isDirectLocal) throw errorWith(403, '이 Mac에서만 미리보기를 열 수 있습니다.');
      const { roomId } = await body(req);
      const room = store.data.rooms.find(item => item.id === roomId);
      if (!room || room.demo || !blenderPreview({ roomId, writable: true, servers: mcpRegistry.enabledServers(room) })) {
        throw errorWith(400, '작업할 방을 선택하고 로컬 Blender 연결을 켜세요.');
      }
      const result = await openBlenderPreview(roomId);
      if (!result) throw errorWith(404, '아직 이 방에서 생성한 미리보기가 없습니다. 첫 조형 결과가 나오면 자동으로 열립니다.');
      return json(res, 202, result);
    }
    if (req.method === 'GET' && url.pathname === '/api/mcp/discover') {
      const { servers: found } = await discoverLocalMcpServers();
      return json(res, 200, {
        servers: found.map(item => ({ ...sanitizeServerForClient(item), source: item.source })),
      });
    }
    if (req.method === 'POST' && url.pathname === '/api/mcp/servers') {
      const input = await body(req);
      await requireStepUp(remoteDevice, 'mcpServers');
      mcpRegistry.upsert(input);
      return json(res, 200, mcpCatalog());
    }
    const probeRoute = /^\/api\/mcp\/servers\/([a-zA-Z0-9_-]{1,48})\/probe$/u.exec(url.pathname);
    if (req.method === 'POST' && probeRoute) {
      if (!isDirectLocal) throw errorWith(403, '이 Mac에서만 연결을 검사할 수 있습니다.');
      const name = probeRoute[1];
      const server = mcpRegistry.enabledServers().find(item => item.name === name);
      if (!server) throw errorWith(404, '활성화된 공용 MCP가 없습니다.');
      if (probingMcp.has(name) || probingMcp.size >= 3) throw errorWith(409, '연결 검사가 진행 중입니다.');
      probingMcp.add(name);
      try {
        return json(res, 200, await probeMcp(server, { path: accountEnv().PATH }));
      } finally {
        probingMcp.delete(name);
      }
    }
    const mcpAction = /^\/api\/mcp\/servers\/([a-zA-Z0-9_-]{1,48})\/(toggle|delete)$/u.exec(url.pathname);
    if (mcpAction && req.method === 'POST') {
      const [, name, actionKind] = mcpAction;
      if (actionKind === 'toggle') {
        const input = await body(req);
        if (input.enabled) await requireStepUp(remoteDevice, 'mcpServers');
        mcpRegistry.toggle(name, Boolean(input.enabled));
      } else {
        mcpRegistry.remove(name);
      }
      return json(res, 200, mcpCatalog());
    }
    if (req.method === 'POST' && url.pathname === '/api/mcp/import') {
      const input = await body(req);
      await requireStepUp(remoteDevice, 'mcpServers');
      const { servers: found } = await discoverLocalMcpServers();
      const names = Array.isArray(input.names) ? new Set(input.names.map(v => String(v))) : null;
      const picked = names ? found.filter(item => names.has(item.name)) : found;
      const imported = mcpRegistry.importMany(picked);
      return json(res, 200, { imported, ...mcpCatalog() });
    }
    if (req.method === 'GET' && url.pathname === '/api/computer/status') {
      if (!computer) throw errorWith(503, '앱을 시작하거나 종료하는 중입니다.');
      return json(res, 200, await computer.status({ refresh: url.searchParams.get('refresh') === 'yes' }));
    }

    const installRoute = /^\/api\/accounts\/(anti|claude|codex)\/install$/u.exec(url.pathname);
    if (installRoute) {
      if (req.method !== 'POST') throw errorWith(405, '지원하지 않는 요청입니다.');
      if (!isDirectLocal) throw errorWith(403, 'CLI 설치는 이 Mac의 Quorum에서 진행하세요.');
      const [, agent] = installRoute;
      await body(req, 1024);
      checkAgentIdle(agent, '설치');
      const result = await installProvider(agent);
      accountsChanged(agent);
      return json(res, 200, result);
    }

    const antiLogin = /^\/api\/accounts\/anti\/login(?:\/(status|code|cancel))?$/u.exec(url.pathname);
    if (antiLogin) {
      if (req.method !== 'POST') throw errorWith(405, '지원하지 않는 요청입니다.');
      if (!isDirectLocal) throw errorWith(403, 'Antigravity 로그인은 이 Mac의 Quorum에서 진행하세요.');
      const [, action] = antiLogin;
      const input = await body(req, 4096);
      const owner = localAccess.device.id;
      if (!action || action === 'code') checkAgentIdle('anti', '로그인');
      const result = action
        ? continueAntigravityLogin(owner, action, input)
        : await startAntigravityLogin(owner, emptyWorkspace);
      if (result.status === 'done') accountsChanged('anti');
      return json(res, 200, result);
    }

    const browserLogin = /^\/api\/accounts\/(claude|codex)\/login(?:\/(status|code|cancel))?$/u.exec(url.pathname);
    if (browserLogin) {
      if (req.method !== 'POST') throw errorWith(405, '지원하지 않는 요청입니다.');
      if (!isDirectLocal) throw errorWith(403, '브라우저 로그인은 이 Mac의 Quorum에서 진행하세요.');
      const [, agent, action] = browserLogin;
      const input = await body(req, 4096);
      const profileId = typeof input.profileId === 'string' && input.profileId.trim() ? input.profileId.trim() : 'default';
      const extraEnv = accounts.envForProfile(agent, profileId);
      const owner = localAccess.device.id;
      if (!action || action === 'code') checkAgentIdle(agent, '로그인');
      const result = action
        ? continueBrowserLogin(agent, extraEnv, owner, action, input)
        : await startBrowserLogin(agent, extraEnv, { owner, cwd: emptyWorkspace, deviceAuth: agent === 'codex' && input.deviceAuth === true });
      if (result.status === 'done') accountsChanged(agent);
      return json(res, 200, { ok: true, agent, profileId, ...result });
    }

    const accountRoute = /^\/api\/accounts(?:\/([a-z]+)\/(profiles|activate)(?:\/([a-z0-9-]{1,40})\/(rename|delete))?)?$/u.exec(url.pathname);
    if (accountRoute) {
      const [, agent, kind, profileId, change] = accountRoute;
      if (!agent) {
        if (req.method !== 'GET') throw errorWith(405, '지원하지 않는 요청입니다.');
        return json(res, 200, accounts.list());
      }
      if (req.method !== 'POST') throw errorWith(405, '지원하지 않는 요청입니다.');
      if (!agentIds.includes(agent)) throw errorWith(404, '에이전트를 찾을 수 없습니다.');
      const input = await body(req);
      if (!accountSupport[agent]?.supported) throw errorWith(400, '이 CLI는 계정 전환을 지원하지 않습니다. ' + accountSupport[agent].reason);
      let result;
      if (kind === 'activate' && !profileId) {
        if (typeof input.profileId !== 'string') throw errorWith(400, '바꿀 계정을 선택하세요.');
        checkAgentIdle(agent, '바꿀');
        result = { profile: accounts.activate(agent, input.profileId) };
      } else if (kind === 'profiles' && !profileId) {
        if (input.dir !== undefined && input.dir !== null && typeof input.dir !== 'string') throw errorWith(400, '폴더 경로를 확인하세요.');
        result = { profile: accounts.add(agent, { name: input.name, dir: input.dir }) };
      } else if (kind === 'profiles' && change === 'rename') {
        result = { profile: accounts.rename(agent, profileId, input.name) };
      } else if (kind === 'profiles' && change === 'delete') {
        checkAgentIdle(agent, '삭제');
        result = { removed: accounts.remove(agent, profileId) };
      } else throw errorWith(404, '요청한 화면을 찾을 수 없습니다.');
      accountsChanged(kind === 'activate' ? agent : undefined);
      return json(res, kind === 'profiles' && !profileId ? 201 : 200, { ...result, accounts: accounts.list() });
    }

    if (req.method === 'GET' && url.pathname === '/api/reputation') {
      const verdicts = [];
      let humanOverrides = 0;
      for (const r of store.data.rooms || []) {
        if (r.demo || !Array.isArray(r.decisionChain)) continue;
        for (const rec of r.decisionChain) {
          if (rec?.type === 'human-decision') humanOverrides += 1;
          else if (rec) verdicts.push(rec);
        }
      }
      const totalDecisions = verdicts.length;
      const fastPathCount = verdicts.filter(v => v.fastPath).length;
      const reachedCount = verdicts.filter(v => v.status === 'reached').length;
      const deadlockCount = verdicts.filter(v => v.status === 'deadlock').length;
      return json(res, 200, {
        models: listReputation(store.data),
        telemetry: {
          totalDecisions,
          fastPathCount,
          fastPathRate: totalDecisions ? Math.round((fastPathCount / totalDecisions) * 100) : 0,
          reachedCount,
          deadlockCount,
          humanOverrides,
        },
      });
    }
    if (req.method === 'POST' && url.pathname === '/api/reputation/reset') {
      if ((store.data.rooms || []).some(r => collaboration.isActive(r.id))) {
        throw errorWith(409, '진행 중인 요청이 끝난 뒤 모델 평판을 초기화하세요.');
      }
      const { modelId } = await body(req);
      const models = resetReputation(store.data, typeof modelId === 'string' ? modelId : '');
      store.save();
      return json(res, 200, { models });
    }
    if (req.method === 'GET' && url.pathname === '/api/storage') {
      return json(res, 200, store.status());
    }
    if (req.method === 'GET' && url.pathname === '/api/diagnostics') {
      return json(res, 200, buildRuntimeDiagnostics({
        startedAt, appVersion, store, sessionPool, keepAwake, collaboration,
        streams, eventLoop: eventLoopMonitor, streamBudget, limitRecovery,
        hangWatchdog, automations,
      }));
    }
    if (req.method === 'GET' && url.pathname === '/api/metrics') {
      return json(res, 200, computeRunMetrics(store.data.rooms, { days: url.searchParams.get('days') ?? undefined }));
    }
    if (req.method === 'GET' && url.pathname === '/api/doctor') {
      const targetRoomId = url.searchParams.get('roomId') || '';
      const targetRoom = targetRoomId ? store.data.rooms.find(r => r.id === targetRoomId) : null;
      const ws = targetRoom && !targetRoom.demo ? targetRoom.workspace : '';
      return json(res, 200, await runEnvironmentDoctor({
        providers: { connections: () => checkConnections(false, false) },
        workspace: ws,
        dataDir,
      }));
    }
    if (req.method === 'GET' && url.pathname === '/api/preferences/notify') {
      return json(res, 200, notifier.getPreferences());
    }
    if (req.method === 'POST' && url.pathname === '/api/preferences/notify') {
      const { osNotify } = await body(req);
      if (typeof osNotify !== 'boolean') throw errorWith(400, '알림 설정 값을 확인하세요.');
      return json(res, 200, notifier.setPreferences({ osNotify }));
    }
    if (req.method === 'GET' && url.pathname === '/api/preferences/locale') {
      return json(res, 200, notifier.getLocale());
    }
    if (req.method === 'POST' && url.pathname === '/api/preferences/locale') {
      const { locale } = await body(req);
      return json(res, 200, notifier.setLocale(locale));
    }
    if (url.pathname === '/api/billing') {
      if (req.method === 'GET') return json(res, 200, billingStore.list());
      if (req.method === 'POST') {
        const input = await body(req);
        return json(res, 200, billingStore.set(input.agent, input.profileId, input));
      }
      throw errorWith(405, '지원하지 않는 요청입니다.');
    }
    if (req.method === 'POST' && url.pathname === '/api/storage/backup') {
      await body(req);
      store.createBackup();
      return json(res, 200, store.status());
    }
    if (req.method === 'GET' && url.pathname === '/api/storage/export') {
      const date = new Date().toISOString().replace(/[:.]/gu, '-');
      backupDownload(res, 'quorum-backup-' + date + '.json', store.exportBackup());
      return;
    }
    const backupFile = /^\/api\/storage\/backups\/([a-z0-9.-]+\.json)$/iu.exec(url.pathname);
    if (req.method === 'GET' && backupFile) {
      backupDownload(res, backupFile[1], store.downloadBackup(backupFile[1]));
      return;
    }

    if (url.pathname === '/api/runs/search') {
      if (req.method !== 'GET') throw errorWith(405, '지원하지 않는 요청입니다.');
      return json(res, 200, searchRuns(store.data.rooms, url.searchParams.get('q')));
    }

    if (url.pathname === '/api/search') {
      if (req.method !== 'GET') throw errorWith(405, '지원하지 않는 요청입니다.');
      const q = url.searchParams.get('q') || '';
      const query = searchQuery(q);
      const matchedRooms = query
        ? store.data.rooms.filter(item => (item.name || '').normalize('NFC').toLowerCase().includes(query)
          || (item.workspace || '').normalize('NFC').toLowerCase().includes(query)).map(roomSummary).slice(0, 12)
        : [];
      return json(res, 200, {
        rooms: matchedRooms,
        runs: searchRuns(store.data.rooms, q).results,
        messages: searchMessages(store.data.rooms, q).results,
      });
    }

    if (['/api/projects/transfer-preview', '/api/projects/transfer-plan'].includes(url.pathname)) {
      if (req.method !== 'POST') throw errorWith(405, 'POST 요청만 지원합니다.');
      if (!isDirectLocal) throw errorWith(403, '인수인계 가져오기는 이 Mac에서 진행하세요.');
      const input = await body(req, 1536 * 1024);
      const target = store.data.rooms.find(r => r.id === input.roomId && !r.demo);
      if (!target || !target.workspace || input.workspace !== target.workspace) throw errorWith(409, '대상 프로젝트를 다시 선택하세요.');
      await checkWorkspace(target);
      const preview = await previewTransfer(store.data, target, input, AbortSignal.timeout(30000));
      if (url.pathname.endsWith('/transfer-preview')) {
        const { digest, ...view } = preview;
        return json(res, 200, view);
      }
      if (collaboration.isActive(target.id)) throw errorWith(409, '세션이 작업 중입니다.');
      const plan = saveTransfer(store, target, preview, input);
      broadcast(target);
      return json(res, 201, { planId: plan.id, revision: plan.transfer.localRevision });
    }

    if (['/api/projects/board', '/api/projects/brief', '/api/projects/inspect', '/api/projects/recovery', '/api/projects/resume', '/api/projects/coordination', '/api/projects/readiness',
      '/api/projects/followup-preview', '/api/projects/followup-schedule', '/api/projects/followup-cancel'].includes(url.pathname)) {
      const read = url.pathname.endsWith('/board');
      if (req.method !== (read ? 'GET' : 'POST')) throw errorWith(405, '지원하지 않는 요청입니다.');
      if (!read && !isDirectLocal) throw errorWith(403, '프로젝트 변경과 파일 비교는 이 Mac에서 진행하세요.');
      const input = read ? { roomId: url.searchParams.get('roomId') } : await body(req);
      const target = store.data.rooms.find(r => r.id === input?.roomId && !r.demo);
      if (!target) throw errorWith(404, '프로젝트를 찾을 수 없습니다.');
      if (read) return json(res, 200, projectBoard(store.data, target));
      if (url.pathname.endsWith('/followup-preview')) return json(res, 200, followups.preview(target));
      if (url.pathname.endsWith('/followup-schedule')) return json(res, 201, followups.schedule(target, input));
      if (url.pathname.endsWith('/followup-cancel')) return json(res, 200, followups.cancel(target, input.id));
      if (url.pathname.endsWith('/coordination')) {
        if (collaboration.isActive(target.id)) throw errorWith(409, '진행 중인 세션은 변경할 수 없습니다.');
        saveCoordination(store, target, input);
        broadcast(target);
        return json(res, 200, projectBoard(store.data, target));
      }
      if (url.pathname.endsWith('/readiness')) {
        await checkWorkspace(target);
        if (!store.data.rooms.includes(target) || !target.workspace || input.workspace !== target.workspace) {
          throw errorWith(409, '대상 프로젝트를 다시 확인하세요.');
        }
        const checkVersion = () => {
          if (input.version !== undefined) checkCoordinationVersion(store.data, target, input.version);
        };
        checkVersion();
        const expected = writeConditions(store.data, target);
        if (!expected) throw errorWith(409, '선행 세션을 먼저 연결하세요.');
        await verifyInputs(store.data, target, expected, target.workspace, AbortSignal.timeout(30000));
        checkVersion();
        return json(res, 200, { count: expected.state.files, at: new Date().toISOString() });
      }
      if (url.pathname.endsWith('/recovery') || url.pathname.endsWith('/resume')) {
        if (typeof input.workflowId !== 'string' || !input.workflowId) throw errorWith(400, '계획을 선택하세요.');
        if (url.pathname.endsWith('/recovery')) {
          await checkConnections(input.refresh === true, false);
          if (!store.data.rooms.includes(target)) throw errorWith(409, '세션이 삭제되었습니다.');
          return json(res, 200, collaboration.previewRecovery(target, input.workflowId));
        }
        await checkWorkspace(target);
        const preview = collaboration.previewRecovery(target, input.workflowId);
        if (preview.workspace !== target.workspace) await checkWorktree(target, preview.workspace);
        if (!store.data.rooms.includes(target)) throw errorWith(409, '세션이 삭제되었습니다.');
        return json(res, 202, { runId: collaboration.resumeWorkflow(target, input) });
      }
      if (url.pathname.endsWith('/inspect')) {
        if (typeof input.comparisonKey !== 'string') throw errorWith(400, '먼저 프로젝트 현황을 열어 주세요.');
        await checkWorkspace(target);
        return json(res, 200, await inspectProject(store.data, target, AbortSignal.timeout(30000), input.comparisonKey));
      }
      return json(res, 200, saveProjectBrief(store, target, input));
    }

    if (url.pathname === '/api/projects/rename') {
      if (req.method !== 'POST') throw errorWith(405, 'POST 요청만 지원합니다.');
      const input = await body(req);
      const workspace = typeof input.workspace === 'string' ? input.workspace.trim() : '';
      if (!workspace) throw errorWith(400, '프로젝트 경로가 필요합니다.');
      const matched = store.data.rooms.filter(item => !item.demo && item.workspace === workspace);
      if (!matched.length) throw errorWith(404, '해당 프로젝트 폴더를 찾을 수 없습니다.');
      const name = typeof input.name === 'string' ? input.name.trim().slice(0, 48) : '';
      const prevProjects = store.data.projects ? structuredClone(store.data.projects) : undefined;
      const nextProjects = { ...(store.data.projects || {}) };
      const project = { ...nextProjects[workspace] };
      if (name) project.name = name;
      else delete project.name;
      if (Object.keys(project).length) nextProjects[workspace] = project;
      else delete nextProjects[workspace];
      if (Object.keys(nextProjects).length) store.data.projects = nextProjects;
      else delete store.data.projects;
      try { store.save(); }
      catch (error) {
        if (prevProjects === undefined) delete store.data.projects;
        else store.data.projects = prevProjects;
        throw error;
      }
      for (const item of matched) broadcast(item);
      return json(res, 200, { ok: true, workspace, name });
    }

    if (url.pathname === '/api/rooms') {
      if (req.method === 'GET') return json(res, 200, store.data.rooms.map(roomSummary));
      const input = await body(req);
      if (input.coordinator !== undefined && !agentIds.includes(input.coordinator)) throw errorWith(400, '진행자 에이전트를 확인하세요.');
      let enabledAgents;
      if (input.enabledAgents !== undefined) {
        if (!Array.isArray(input.enabledAgents) || !input.enabledAgents.some(id => agentIds.includes(id))
          || input.enabledAgents.some(id => !agentIds.includes(id))) {
          throw errorWith(400, '최소 한 명 이상의 참여자를 활성화하세요.');
        }
        enabledAgents = agentIds.filter(id => input.enabledAgents.includes(id));
      }
      const ghAccount = typeof input.ghAccount === 'string' ? input.ghAccount.trim() : '';
      let agentRoles;
      if (input.agentRoles !== undefined) {
        agentRoles = cleanAgentRoles(input.agentRoles);
        if (!agentRoles) throw errorWith(400, '참여자 역할 설정 형식을 확인하세요.');
      }
      const resolvedCoordinator = enabledAgents && !enabledAgents.includes(input.coordinator || 'codex')
        ? enabledAgents[0]
        : input.coordinator;
      const room = {
        id: randomUUID(), name: roomName(input.name), workspace: await workspacePath(input.workspace), demo: false,
        ...(resolvedCoordinator && { coordinator: resolvedCoordinator }),
        ...(enabledAgents && { enabledAgents }),
        ...(agentRoles && Object.keys(agentRoles).length && { agentRoles }),
        ...(ghAccount && { ghAccount }),
        notes: '', sessions: {}, tasks: [], messages: [], run: null, history: [],
      };
      store.data.rooms.unshift(room);
      try { store.save(); }
      catch (error) {
        store.data.rooms.shift();
        throw error;
      }
      broadcast(room);
      return json(res, 201, room);
    }

    const route = sessionPolicy.route({ path: url.pathname });
    if (!route) throw errorWith(404, '요청한 화면을 찾을 수 없습니다.');
    const [roomId, action, subAction, subLeaf] = route;
    const room = store.data.rooms.find(item => item.id === roomId);
    if (!room) throw errorWith(404, '이 채팅방을 찾을 수 없습니다.');
    if (action === 'attachments' && subAction && /\.(?:mp4|m4v|mov|webm)$/iu.test(subAction)) {
      if (req.method !== 'GET') throw errorWith(405, '지원하지 않는 요청입니다.');
      const lookup = () => openVideo(attachmentsRoot,room,subAction).catch(() => null);
      let clip = await lookup();
      if (!clip && await recoverMessageImage(attachmentsRoot,room,url.searchParams.get('runId'),subAction).catch(() => false)) {
        clip = await lookup();
      }
      if (!clip) throw errorWith(404, '첨부 영상을 찾을 수 없습니다.');
      if (rustHttp) return await rustHttp.attachment(res, clip.handle, room.id, subAction, clip.mime);
      streamVideo(clip.handle,req,res,clip.mime,clip.size);
      return;
    }
    const isAttachment = subAction && /\.(?:png|jpg|jpeg|webp|gif)$/iu.test(subAction);
    const attachmentFile = isAttachment ? subAction : undefined;
    if (attachmentFile) {
      if (req.method !== 'GET' || action !== 'attachments') throw errorWith(405, '지원하지 않는 요청입니다.');
      const ext = attachmentFile.split('.').at(-1).toLowerCase();
      const mime = imageMimeFromExt[ext];
      const openAttachment = () => open(join(attachmentsRoot, room.id, attachmentFile),
        constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK).catch(() => null);
      let file = await openAttachment();
      if (!file && mime && await recoverMessageImage(attachmentsRoot, room, url.searchParams.get('runId'), attachmentFile).catch(() => false)) {
        file = await openAttachment();
      }
      if (!file || !mime) {
        if (file) await file.close().catch(() => {});
        throw errorWith(404, '첨부 이미지를 찾을 수 없습니다.');
      }
      if (rustHttp) return await rustHttp.attachment(res, file, room.id, attachmentFile, mime);
      streamFileHandle(file, res, mime);
      return;
    }
    if (action === 'mail') {
      if (!isDirectLocal) throw errorWith(403, '세션 메시지는 이 Mac에서 사용하세요.');
      if (req.method === 'GET' && subAction) {
        const { name, handle, mime, size } = await mail.download(room, subAction);
        if (mime && url.searchParams.get('inline') === '1') {
          if (mime.startsWith('video/')) streamVideo(handle,req,res,mime,size);
          else streamFileHandle(handle,res,mime);
          return;
        }
        res.setHeader('Content-Disposition', "attachment; filename*=UTF-8''" + encodeURIComponent(name));
        streamFileHandle(handle, res, 'application/octet-stream');
        return;
      }
      if (req.method === 'GET' && url.searchParams.has('preview')) {
        const {handle,mime} = await mail.preview(room,url.searchParams.get('preview'),url.searchParams.get('tree'));
        streamFileHandle(handle,res,mime);
        return;
      }
      if (req.method === 'GET') return json(res, 200, url.searchParams.has('feed') ? mail.feed(room) : mail.view(room));
      if (req.method === 'POST' && !subAction) {
        const thread = await mail.action(room, await body(req));
        return json(res, 200, { id:thread.id, rev:thread.rev, state:thread.state });
      }
      throw errorWith(405, '지원하지 않는 요청입니다.');
    }
    if (req.method === 'GET' && !action) return json(res, 200, clientRoom(room));
    if (req.method === 'GET' && action === 'git-info') {
      return json(res, 200, await gitProjectInfo(room.workspace));
    }
    // 프로젝트 .mcp.json은 내용 해시마다 사용자가 승인한 뒤에만 턴에 붙습니다. 데모 방은 보지 않습니다.
    if (action === 'project-mcp') {
      const workspace = !room.demo && room.workspace && room.workspace !== emptyWorkspace ? room.workspace : '';
      if (req.method === 'GET') return json(res, 200, workspace ? await projectMcpApprovals.inspect(workspace) : { status: 'none' });
      if (req.method === 'POST') {
        const input = await body(req);
        if (!workspace) throw errorWith(409, '프로젝트 폴더가 있는 방에서만 승인할 수 있습니다.');
        if (!['approve', 'reject'].includes(input?.decision)) throw errorWith(400, '승인 또는 거절을 고르세요.');
        if (input.decision === 'approve') await requireStepUp(remoteDevice, 'projectMcp');
        return json(res, 200, await projectMcpApprovals.decide(workspace, String(input?.hash || ''), input.decision));
      }
    }
    if (req.method === 'GET' && action === 'files') {
      if (room.demo || !room.workspace) return json(res, 200, { files: [] });
      return json(res, 200, { files: await listProjectFiles(room.workspace, url.searchParams.get('q') || '') });
    }
    if (req.method === 'GET' && action === 'diff') {
      const pathParam = url.searchParams.get('path') || '';
      const wtParam = url.searchParams.get('worktree') || undefined;
      const targetDir = wtParam ? await checkWorktree(room, wtParam) : room.workspace;
      if (room.demo || !targetDir) return json(res, 200, { path: pathParam, kind: 'unavailable', content: '', truncated: false });
      return json(res, 200, await gitFileDiff(targetDir, pathParam));
    }
    if (req.method === 'GET' && action === 'worktree-merge') {
      if (room.demo || !room.workspace) throw errorWith(400, '실제 프로젝트 방에서만 작업 사본을 확인할 수 있습니다.');
      const wtParam = url.searchParams.get('worktree') || '';
      const targetDir = await checkWorktree(room, wtParam);
      if (!targetDir) throw errorWith(400, '작업 사본 경로를 지정하세요.');
      return json(res, 200, await worktreeMergeStatus(room.workspace, targetDir));
    }
    if (req.method === 'GET' && action === 'memory') {
      const builtIns = [...builtInConsensusCommands, ...builtInAutopilotCommands];
      if (room.demo || !room.workspace) {
        return json(res, 200, { files: [], skills: [], commands: builtIns, compactedMemory: room.compactedMemory || null });
      }
      const ctx = await loadProjectContext(room.workspace, '', { includeGlobalSkills: true });
      const customCmds = (ctx.commands || []).map(({ name, description, mode, agent, source }) => ({ name, description, mode, agent, source }));
      const customNames = new Set(customCmds.map(c => c.name));
      const commands = [...builtIns.filter(c => !customNames.has(c.name)), ...customCmds];
      return json(res, 200, { files: ctx.files, skills: ctx.skills, commands, compactedMemory: room.compactedMemory || null });
    }
    if (req.method === 'GET' && action === 'markdown-memory') {
      if (room.demo) throw errorWith(400, '데모 방에서는 마크다운 메모리를 읽을 수 없습니다.');
      if (!room.workspace) {
        updateRoomSessionMemory(room);
        return json(res, 200, {
          workspace: '',
          soul: { path: '.quorum/soul.md', content: '' },
          memory: { path: '세션 메모리 (방 저장)', content: room.sessionMemory?.summary || '' },
          sessionMemory: room.sessionMemory || null,
          autoSessionMemory: room.autoSessionMemory !== false,
        });
      }
      if (room.autoSessionMemory !== false) {
        updateRoomSessionMemory(room);
        await syncSessionMemoryToWorkspace(room.workspace, room).catch(() => {});
      }
      const docs = await readWorkspaceMarkdownDocs(room.workspace);
      return json(res, 200, { ...docs, sessionMemory: room.sessionMemory || null, autoSessionMemory: room.autoSessionMemory !== false });
    }
    if (req.method === 'POST' && action === 'markdown-memory') {
      if (room.demo || !room.workspace) throw errorWith(400, '프로젝트 폴더가 지정된 방에서만 문서를 저장할 수 있습니다.');
      if (collaboration.isActive(room.id)) throw errorWith(409, '진행 중인 요청이 끝난 뒤 문서를 저장하세요.');
      const { kind, content } = await body(req);
      const saved = await writeWorkspaceMarkdownDoc(room.workspace, kind, content);
      room.messages.push({ id: randomUUID(), author: 'system', text: `${saved.path} 문서를 업데이트했습니다.`, at: new Date().toISOString() });
      store.save();
      broadcast(room);
      return json(res, 200, { ...saved, room: clientRoom(room) });
    }
    if (req.method === 'GET' && action === 'external-sessions') {
      if (room.demo) return json(res, 200, { sessions: [] });
      const sessions = await listExternalSessions({ workspace: room.workspace || '' });
      return json(res, 200, { sessions });
    }
    if (req.method === 'POST' && action === 'adopt-session') {
      if (room.demo) throw errorWith(400, '데모 방에는 외부 세션을 가져올 수 없습니다.');
      if (collaboration.isActive(room.id)) throw errorWith(409, '진행 중인 요청이 끝난 뒤 외부 세션을 가져오세요.');
      const { provider, filePath, importMessages = true } = await body(req);
      const transcript = await readExternalSessionTranscript({ provider, filePath });
      const profile = accounts?.runtime?.(provider)?.profileId;
      setSharedSession(room, provider, profile, transcript.sessionId);
      if (importMessages && transcript.summaryText) {
        const who = provider === 'claude' ? 'Claude Code' : 'Codex';
        room.messages.push({
          id: randomUUID(),
          author: 'system',
          text: `[외부 ${who} 세션 연결됨 (${transcript.sessionId.slice(0, 8)})]\n${transcript.summaryText}`,
          at: new Date().toISOString(),
        });
      }
      store.save();
      broadcast(room);
      return json(res, 200, {
        ok: true,
        provider,
        sessionId: transcript.sessionId,
        importedCount: transcript.messages.length,
        room: clientRoom(room),
      });
    }
    if (req.method === 'GET' && action === 'automations') {
      return json(res, 200, { automations: Array.isArray(room.automations) ? room.automations : [] });
    }
    if (req.method === 'POST' && action === 'automations' && !subAction) {
      const input = await body(req);
      const entry = addRoomAutomation(room, input);
      store.save();
      broadcast(room);
      return json(res, 201, { ok: true, automation: entry, automations: room.automations, room: clientRoom(room) });
    }
    if (req.method === 'POST' && action === 'automations' && subAction && subLeaf === 'trigger') {
      if (!automations) throw errorWith(503, '자동화 스케줄러가 준비되지 않았습니다.');
      const auto = await automations.triggerNow(room, subAction);
      return json(res, 200, { ok: true, automation: auto, room: clientRoom(room) });
    }
    if (req.method === 'POST' && action === 'automations' && subAction === 'toggle' && !subLeaf) {
      const { id, enabled } = await body(req);
      const auto = toggleRoomAutomation(room, id, enabled);
      store.save();
      broadcast(room);
      return json(res, 200, { ok: true, automation: auto, automations: room.automations, room: clientRoom(room) });
    }
    if (req.method === 'POST' && action === 'automations' && subAction === 'delete' && !subLeaf) {
      const { id } = await body(req);
      if (typeof id !== 'string' || !id.trim()) throw errorWith(400, '삭제할 자동화 id를 입력하세요.');
      const list = Array.isArray(room.automations) ? room.automations : [];
      const idx = list.findIndex(item => item.id === id.trim());
      if (idx < 0) throw errorWith(404, '자동화 항목을 찾지 못했습니다.');
      list.splice(idx, 1);
      store.save();
      broadcast(room);
      return json(res, 200, { ok: true, deletedId: id.trim(), automations: list, room: clientRoom(room) });
    }
    if (req.method === 'GET' && action === 'decisions') {
      const records = Array.isArray(room.decisionChain) ? room.decisionChain : [];
      const currentFingerprint = !room.demo && room.workspace
        ? await workspaceFingerprint(room.workspace)
        : { isGit: false, head: '', diffHash: '' };
      return json(res, 200, {
        records,
        verification: verifyDecisionChain(records),
        currentFingerprint,
      });
    }
    if (req.method === 'GET' && action === 'git-workflow') {
      if (room.demo || !room.workspace) {
        return json(res, 200, {
          isGit: false, branch: '', defaultBranch: '', hasChanges: false, files: [],
          skippedSensitive: 0, hasRemote: false, aheadCount: 0, ghAvailable: false,
          draft: { message: '', title: '', body: '' },
        });
      }
      const status = await getGitWorkflowStatus(room.workspace);
      const draft = status.isGit ? await generateCommitDraft(room.workspace) : { message: '', title: '', body: '' };
      return json(res, 200, { ...status, draft });
    }
    if (req.method === 'GET' && action === 'tree') {
      if (room.demo || !room.workspace) return json(res, 200, { dir: '', entries: [] });
      return json(res, 200, await getProjectTree(room.workspace, { dir: url.searchParams.get('dir') || '' }));
    }
    if (req.method === 'GET' && action === 'file') {
      if (room.demo || !room.workspace) throw errorWith(400, '프로젝트 폴더가 있는 방에서 파일을 열 수 있습니다.');
      const start = Number(url.searchParams.get('start') || 1);
      const end = Number(url.searchParams.get('end') || start + 199);
      return json(res, 200, await readProjectFile(room.workspace, url.searchParams.get('path') || '', { startLine: start, endLine: end }));
    }
    if (req.method === 'GET' && action === 'symbols') {
      if (room.demo || !room.workspace) return json(res, 200, { query: '', matches: [] });
      return json(res, 200, await searchProjectSymbols(room.workspace, url.searchParams.get('q') || ''));
    }
    if (req.method === 'GET' && action === 'daemons' && !subAction) {
      return json(res, 200, { daemons: daemon ? daemon.listByRoom(room.id) : [] });
    }
    if (req.method === 'GET' && action === 'artifacts' && !subAction) {
      return json(res, 200, { artifacts: Array.isArray(room.artifacts) ? room.artifacts : [] });
    }
    if (req.method === 'GET' && action === 'events') {
      const stream = { res, roomId: room.id, ping: null };
      const cleanup = () => closeStream(stream);
      res.on('error', cleanup);
      res.on('close', cleanup);
      req.on('close', cleanup);
      const mediaType = httpExecutable ? 'application/x-quorum-events' : 'text/event-stream; charset=utf-8';
      res.writeHead(200, { 'content-type': mediaType, 'x-accel-buffering': 'no' });
      const writeInit = frame => streamBudget.write(res, frame);
      if (!writeInit(eventFrame('server-info', JSON.stringify({ version: appVersion, startedAt })))) return;
      const rawLastEventId = req.headers['last-event-id'] || url.searchParams.get('lastEventId') || '';
      const lastEventId = Number(rawLastEventId);
      const replay = Number.isInteger(lastEventId) && lastEventId > 0 && store.eventsSince
        ? store.eventsSince(room.id, lastEventId, 100)
        : { ok: false, events: [] };
      if (replay.ok) {
        for (const item of replay.events) {
          if (!writeInit(eventFrame(item.event, item.data, item.seq))) return;
        }
      } else {
        if (!writeInit(eventFrame('room', JSON.stringify(clientRoom(room))))) return;
      }
      if (!writeInit(eventFrame('storage', JSON.stringify(store.status())))) return;
      if (daemon) {
        const list = daemon.listByRoom(room.id);
        if (list.length && !writeInit(eventFrame('room-daemons', JSON.stringify({ daemons: list })))) return;
      }
      const liveBrowser = latestBrowserLive.get(room.id);
      if (liveBrowser && !writeInit(eventFrame('room-browser', JSON.stringify(liveBrowser)))) return;
      if (res.writableEnded || res.destroyed) return;
      streams.add(stream);
      if (!httpExecutable) stream.ping = setInterval(() => {
        sendStream(stream, eventFrame('ping', JSON.stringify({ at: Date.now() })));
      }, 20000);
      return;
    }

    if (req.method === 'POST' && action === 'attachments') {
      const { name, mimeType, dataBase64 } = await body(req, 9 * 1024 * 1024);
      const ext = imageTypes[mimeType];
      if (!ext || typeof dataBase64 !== 'string' || !dataBase64) throw errorWith(400, '지원하는 이미지 형식(PNG, JPEG, WebP, GIF)만 첨부할 수 있습니다.');
      const buffer = Buffer.from(dataBase64, 'base64');
      if (!validImageBuffer(buffer, mimeType)) throw errorWith(400, '유효하지 않거나 6MB를 초과하는 이미지입니다.');
      const dir = join(attachmentsRoot, room.id);
      await mkdir(dir, { recursive: true, mode: 0o700 });
      const fileName = `${randomUUID()}.${ext}`;
      await writeFile(join(dir, fileName), buffer, { mode: 0o600 });
      const cleanName = typeof name === 'string' && name.trim() ? name.replace(/[\u0000-\u001f\u007f/\\]/gu, '').trim().slice(0, 120) : fileName;
      return json(res, 201, {
        file: fileName,
        name: cleanName || fileName,
        mimeType,
        bytes: buffer.length,
        url: `/api/rooms/${encodeURIComponent(room.id)}/attachments/${fileName}`,
      });
    }

    if (req.method === 'POST' && action === 'message') {
      const input = await body(req);
      const denial = sessionPolicy.message(messageFacts(input, consensusPresetIds));
      if (denial) throw errorWith(400, messageErrors[denial]);
      const { text, mode = 'auto', preset, taskId, fromRoom, computerUse, worktree, attachments, planSelection } = input;
      if (computerUse === true && !room.computerUse) await requireStepUp(remoteDevice, 'computerUse');
      let resolvedAttachments;
      let attachmentDir;
      if (attachments !== undefined) {
        if (!Array.isArray(attachments) || attachments.length > 4) throw errorWith(400, '이미지는 최대 4개까지 첨부할 수 있습니다.');
        resolvedAttachments = [];
        attachmentDir = join(attachmentsRoot, room.id);
        for (const item of attachments) {
          if (!item || typeof item !== 'object' || !attachmentFilePattern.test(item.file || '') || !imageTypes[item.mimeType]) {
            throw errorWith(400, '첨부 이미지 정보를 확인하세요.');
          }
          const fullPath = join(attachmentDir, item.file);
          const info = await stat(fullPath).catch(() => null);
          if (!info?.isFile()) throw errorWith(400, '첨부 이미지를 찾지 못했습니다. 다시 올려 주세요.');
          resolvedAttachments.push({
            file: item.file,
            name: typeof item.name === 'string' ? item.name.slice(0, 120) : item.file,
            mimeType: item.mimeType,
            url: `/api/rooms/${encodeURIComponent(room.id)}/attachments/${item.file}`,
            path: fullPath,
          });
        }
      }
      await checkWorkspace(room);
      let effectiveText = text;
      let effectiveMode = mode;
      let effectivePreset = preset;
      const builtInSlash = !taskId ? matchConsensusSlash(text) : null;
      const autopilotSlash = !taskId && !builtInSlash ? matchAutopilotSlash(text) : null;
      if (builtInSlash) {
        effectiveMode = 'consensus';
        effectivePreset = builtInSlash.preset;
        effectiveText = builtInSlash.bodyText;
      } else if (autopilotSlash) {
        if (autopilotSlash.mode === 'heal-ci' && ['discuss', 'plan', 'consensus'].includes(mode)) {
          throw errorWith(400, 'CI 수리는 자동 또는 작업 모드에서 요청하세요.');
        }
        effectiveMode = autopilotSlash.mode;
        effectiveText = autopilotSlash.text;
      } else if (!room.demo && room.workspace && !taskId && typeof text === 'string' && text.trim().startsWith('/')) {
        const resolvedCmd = await resolveSlashCommand(room.workspace, text).catch(() => null);
        if (resolvedCmd?.expandedText) {
          effectiveText = resolvedCmd.expandedText.slice(0, 9000);
          if (mode === 'auto' && resolvedCmd.suggestedMode) effectiveMode = resolvedCmd.suggestedMode;
        }
      }
      if (effectiveMode === 'consensus' && computerUse === true) throw errorWith(400, '정족수 합의 검증에서는 컴퓨터 사용을 켤 수 없습니다.');
      const effectiveComputerUse = !room.demo && effectiveMode !== 'consensus'
        && (computerUse !== undefined ? computerUse === true : Boolean(room.computerUse));
      const auto = effectiveMode === 'auto';
      const mentions = typeof effectiveText === 'string' && !taskId ? recipients(effectiveText) : [];
      // 자동 방식은 진행자 LLM이 먼저 의도(이어가기 resume 포함)를 판단하도록 정규식 선점을 건너뜁니다.
      const entry = sessionPolicy.entry ? sessionPolicy.entry({
        mode: effectiveMode, task: Boolean(taskId), demo: Boolean(room.demo), mentions: mentions.length,
        teamReply: Boolean(room.run?.mode === 'team' && room.run.awaitingReply), computer: effectiveComputerUse,
      }) : auto && usesCoordinator(room, { taskId, mentioned: mentions }) ? 'coordinator'
        : !effectiveComputerUse && !taskId && (effectiveMode === 'discuss' || auto) ? 'continuation' : 'direct';
      if (entry === 'coordinator') {
        const runId = collaboration.start(room, { text: effectiveText, directMail: isDirectLocal && !taskId, mode: 'auto', requestedMode: 'auto', computerUse: effectiveComputerUse, attachments: resolvedAttachments, attachmentDir, planSelection });
        return json(res, 202, { runId, mode: 'auto', requestedMode: 'auto' });
      }
      // 명시적 논의 모드나 직접 지목 등 진행자 판단 턴을 거치지 않는 경로에서만 정규식 이어가기를 확인합니다.
      const followup = entry === 'continuation' ? resolveContinuation(room, effectiveText, sessionPolicy) : null;
      // 프로젝트 명령이 자동 모드를 작업 모드로 바꿔도 사용자가 직접 선택한 작업 권한을 부여하지 않습니다.
      const automaticRequest = auto || (mode === 'auto' && !autopilotSlash && ['work', 'team', 'plan'].includes(effectiveMode));
      const autoInfo = automaticRequest ? { requestedMode: 'auto', autoReason: 'continuation' } : {};
      // 한 명을 지목하거나 협업 질문에 답하면 진행자 판단을 거치지 않습니다.
      // 자동 모드에서는 이 경로도 계획 승인 없이 변경을 시작할 수 없습니다.
      function checkPendingPlan(nextMode) {
        if (automaticRequest && !taskId && !room.demo && (room.plan?.status === 'pending' || planSelection !== undefined) &&
            ['work', 'team', 'plan'].includes(nextMode)) {
          throw errorWith(409, '검토할 계획을 먼저 확인하세요. 실행할 작업을 선택하거나 계획을 닫은 뒤 다시 보내세요.');
        }
      }
      if (followup && (effectiveMode === 'discuss' || writeBlocked(effectiveText))) followup.mode = 'discuss';
      if (followup) {
        checkPendingPlan(followup.mode);
        if (followup.ambiguous) {
          const error = followup.taskIds.length ? '어떤 작업을 이어갈까요?' : '이어갈 작업 세션을 찾지 못했습니다.';
          return json(res, 409, { error, continuation: { taskIds: followup.taskIds, mode: followup.mode } });
        }
        const [target] = followup.taskIds;
        await checkWorktree(room, room.tasks.find(item => item.id === target)?.worktree);
        const runId = collaboration.start(room, { text: effectiveText, mode: followup.mode, taskId: target, fromRoom: true, attachments: resolvedAttachments, attachmentDir, ...autoInfo });
        return json(res, 202, { runId, mode: followup.mode, ...(auto && { requestedMode: 'auto' }) });
      }
      let actualMode = effectiveMode;
      if (auto) {
        const picked = resolveAutoMode(room, effectiveText, {
          mentioned: mentions, taskId, computerUse: effectiveComputerUse, enabled: enabledAgentsOf(room),
        });
        actualMode = ['work', 'team'].includes(picked.mode) && writeBlocked(effectiveText) ? 'discuss' : picked.mode;
        autoInfo.autoReason = picked.reason;
        if (picked.carry) autoInfo.carry = true;
      }
      const resumingTeam = actualMode === 'team' && room.run?.mode === 'team' && room.run.awaitingReply;
      const savedWorktree = taskId ? room.tasks.find(item => item.id === taskId)?.worktree : resumingTeam ? room.run.team?.worktree : undefined;
      const checkout = await checkWorktree(room, worktree === undefined ? savedWorktree : worktree);
      if (resumingTeam && worktree !== undefined && checkout !== (savedWorktree || room.workspace)) {
        throw errorWith(409, '원래 작업 사본에서 협업을 이어갑니다.');
      }
      checkPendingPlan(actualMode);
      const runId = collaboration.start(room, { text: effectiveText, directMail: isDirectLocal && !taskId, mode: actualMode, preset: effectivePreset, taskId, fromRoom, computerUse: effectiveComputerUse, worktree: checkout, attachments: resolvedAttachments, attachmentDir,
        pushRequested: isDirectLocal && autopilotSlash?.pushRequested === true, ...autoInfo });
      return json(res, 202, { runId, mode: actualMode, ...(effectivePreset && { preset: effectivePreset }), ...(auto && { requestedMode: 'auto' }) });
    }
    if (req.method === 'POST' && action === 'approve-plan') {
      const input = await body(req);
      await checkWorkspace(room);
      if (room.plan?.transfer) {
        if (!isDirectLocal) throw errorWith(403, '가져온 계획은 이 Mac에서 검토하고 실행하세요.');
        await checkTransferApproval(store.data, room, AbortSignal.timeout(30000));
      }
      return json(res, 202, { runId: collaboration.approvePlan(room, input) });
    }
    if (req.method === 'POST' && action === 'dismiss-plan') {
      const { planId } = await body(req);
      collaboration.dismissPlan(room, planId);
      return json(res, 200, clientRoom(room));
    }
    if (req.method === 'POST' && action === 'retry-task') {
      const { taskId } = await body(req);
      await checkWorkspace(room);
      await checkWorktree(room, room.tasks.find(item => item.id === taskId)?.worktree);
      return json(res, 202, { runId: collaboration.retryTask(room, taskId) });
    }
    if (req.method === 'POST' && action === 'resolve-task') {
      const { taskId } = await body(req);
      if (typeof taskId !== 'string' || !taskId) throw errorWith(400, '완료 처리할 작업을 선택하세요.');
      collaboration.resolveTask(room, taskId);
      return json(res, 200, clientRoom(room));
    }
    if (req.method === 'POST' && action === 'ack-failure') {
      collaboration.acknowledgeFailure(room);
      return json(res, 200, { room: clientRoom(room), summary: roomSummary(room) });
    }
    if (req.method === 'POST' && action === 'retry-message') {
      const { messageId } = await body(req);
      const target = collaboration.retryTarget(room, messageId);
      await checkWorkspace(room);
      await checkWorktree(room, target.run.worktree);
      return json(res, 202, { runId: collaboration.retryMessage(room, messageId, { attachmentDir: join(attachmentsRoot, room.id) }) });
    }
    if (req.method === 'POST' && action === 'mcp-permission') {
      const { id, allow, remember } = await body(req);
      if (typeof id !== 'string' || typeof allow !== 'boolean' || (remember !== undefined && typeof remember !== 'boolean')) {
        throw errorWith(400, 'MCP 승인 요청을 확인하세요.');
      }
      // 원격 기기가 명령 실행·화면 조작으로 이어지는 카드를 허용할 때는 Mac 화면의 허용이 필요합니다.
      const card = (room.run?.mcpPermissions || []).find(item => item?.id === id);
      if (allow && card) {
        if (card.kind === 'capability' && ['fullAccess', 'testShell', 'computerUse'].includes(card.capability)) await requireStepUp(remoteDevice, card.capability);
        else if (card.kind === 'computer') await requireStepUp(remoteDevice, 'computerUse');
        else if (card.kind === 'shell' || card.kind === 'daemon') await requireStepUp(remoteDevice, 'commandApproval');
      }
      collaboration.decideMcpPermission(room, id, allow, remember === true);
      return json(res, 200, { decided: true });
    }
    if (req.method === 'POST' && action === 'mcp-allowed') {
      const { agent, server, tool } = await body(req);
      if (!agentIds.includes(agent) || typeof server !== 'string' || !server || typeof tool !== 'string' || !tool) {
        throw errorWith(400, '해제할 도구를 확인하세요.');
      }
      collaboration.forgetMcpAllowed(room, { agent, server, tool });
      return json(res, 200, clientRoom(room));
    }
    if (req.method === 'POST' && action === 'settings') {
      if (room.demo) throw errorWith(400, '실제 채팅방에서 프로젝트 설정을 변경하세요.');
      const input = await body(req);
      const name = roomName(input.name);
      if (typeof input.notes !== 'string' || input.notes.length > 4000) throw errorWith(400, '프로젝트 규칙을 4,000자 이하로 입력하세요.');
      if (input.coordinator !== undefined && !agentIds.includes(input.coordinator)) throw errorWith(400, '진행자 에이전트를 확인하세요.');
      if (input.enabledAgents !== undefined) {
        if (!Array.isArray(input.enabledAgents) || !input.enabledAgents.some(id => agentIds.includes(id))
          || input.enabledAgents.some(id => !agentIds.includes(id))) {
          throw errorWith(400, '최소 한 명 이상의 참여자를 활성화하세요.');
        }
      }
      let preferredModels;
      if (input.preferredModels !== undefined) {
        if (!input.preferredModels || Array.isArray(input.preferredModels) || typeof input.preferredModels !== 'object') {
          throw errorWith(400, '모델 설정 형식을 확인하세요.');
        }
        preferredModels = {};
        for (const id of agentIds) {
          const val = input.preferredModels[id];
          if (val === undefined || val === '') continue;
          if (!modelInfo(val, 'selected')) throw errorWith(400, '유효하지 않은 모델 이름입니다.');
          preferredModels[id] = val;
        }
      }
      let preferredEfforts;
      if (input.preferredEfforts !== undefined) {
        if (!input.preferredEfforts || Array.isArray(input.preferredEfforts) || typeof input.preferredEfforts !== 'object') {
          throw errorWith(400, 'Effort 설정 형식을 확인하세요.');
        }
        preferredEfforts = {};
        for (const id of agentIds) {
          const val = input.preferredEfforts[id];
          if (val === undefined || val === '') continue;
          const clean = validEffort(id, val);
          if (!clean) throw errorWith(400, '유효하지 않은 Effort 설정입니다.');
          preferredEfforts[id] = clean;
        }
      }
      let agentRoles;
      if (input.agentRoles !== undefined) {
        agentRoles = cleanAgentRoles(input.agentRoles);
        if (!agentRoles) throw errorWith(400, '참여자 역할 설정 형식을 확인하세요.');
      }
      if (input.allowTestShell !== undefined && typeof input.allowTestShell !== 'boolean') {
        throw errorWith(400, '테스트 명령 허용 설정을 확인하세요.');
      }
      if (input.fullAccess !== undefined && typeof input.fullAccess !== 'boolean') {
        throw errorWith(400, '전체 권한 설정을 확인하세요.');
      }
      if (input.fullAccess === true && !room.fullAccess) await requireStepUp(remoteDevice, 'fullAccess');
      if (input.allowTestShell === true && !room.allowTestShell) await requireStepUp(remoteDevice, 'testShell');
      if (input.computerUse === true && !room.computerUse) await requireStepUp(remoteDevice, 'computerUse');
      let ghAccount;
      if (input.ghAccount !== undefined) {
        if (typeof input.ghAccount !== 'string') throw errorWith(400, '유효하지 않은 GitHub 계정 이름입니다.');
        const trimmedGh = input.ghAccount.trim();
        if (trimmedGh && !validGhAccount(trimmedGh)) throw errorWith(400, '유효하지 않은 GitHub 계정 이름입니다.');
        ghAccount = trimmedGh;
      }
      const verifyCommand = input.verifyCommand !== undefined ? validateVerifyCommand(input.verifyCommand) : undefined;
      if (verifyCommand && verifyCommand !== (room.verifyCommand || '')) await requireStepUp(remoteDevice, 'verifyCommand');
      if (input.autoReview !== undefined && typeof input.autoReview !== 'boolean') {
        throw errorWith(400, '자동 교차 리뷰 설정을 확인하세요.');
      }
      if (input.parallelWorktrees !== undefined && typeof input.parallelWorktrees !== 'boolean') {
        throw errorWith(400, '병렬 작업 사본 설정을 확인하세요.');
      }
      if (input.autoResumeOnLimit !== undefined && typeof input.autoResumeOnLimit !== 'boolean') {
        throw errorWith(400, '한도 해제 자동 재개 설정을 확인하세요.');
      }
      if (input.autoSessionMemory !== undefined && typeof input.autoSessionMemory !== 'boolean') {
        throw errorWith(400, '자동 세션 메모리 설정을 확인하세요.');
      }
      if (input.computerUse !== undefined && typeof input.computerUse !== 'boolean') {
        throw errorWith(400, '컴퓨터 사용 설정을 확인하세요.');
      }
      if (input.confirmNewSessions !== undefined && typeof input.confirmNewSessions !== 'boolean') {
        throw errorWith(400, '새 세션 확인 값을 확인하세요.');
      }
      // 폴더 없는 방에는 대화를 시작한 뒤에도 폴더를 한 번 붙일 수 있습니다(데모 제외, 실행 중 제외).
      // 이때는 에이전트가 새 세션으로 시작하므로 confirmNewSessions: true가 있어야 저장합니다.
      const changing = input.workspace !== undefined && input.workspace !== room.workspace;
      const attaching = changing && !canSetWorkspace(room) && canAttachWorkspace(room) && input.workspace !== '';
      if (changing && !canSetWorkspace(room) && !attaching) {
        throw errorWith(409, '새 채팅방에 다른 프로젝트 폴더를 지정하세요.');
      }
      if (attaching && collaboration.isActive(room.id)) throw errorWith(409, '진행 중인 요청이 끝난 뒤 폴더를 붙이세요.');
      if (attaching && input.confirmNewSessions !== true) {
        throw errorWith(409, '폴더를 붙이면 에이전트가 새 세션으로 시작합니다. 확인한 뒤 다시 저장하세요.');
      }
      const workspace = input.workspace !== undefined && (canSetWorkspace(room) || attaching) ? await workspacePath(input.workspace) : room.workspace;
      let relatedWorkspaces;
      if (input.relatedWorkspaces !== undefined) {
        const rawEntries = Array.isArray(input.relatedWorkspaces)
          ? input.relatedWorkspaces
          : typeof input.relatedWorkspaces === 'string'
            ? input.relatedWorkspaces.split('\n').map(s => s.trim()).filter(Boolean)
            : null;
        if (!rawEntries || rawEntries.length > 32) throw errorWith(400, '관련 프로젝트 목록은 32개 이하의 경로로 입력하세요.');
        if (rawEntries.length && !workspace) throw errorWith(400, '프로젝트 폴더를 먼저 지정하세요.');
        relatedWorkspaces = [];
        for (const entry of rawEntries) {
          if (typeof entry !== 'string') throw errorWith(400, '관련 프로젝트 경로를 확인하세요.');
          const valid = validateRelatedWorkspace(entry, workspace);
          if (!valid) throw errorWith(400, `허용할 수 없는 관련 프로젝트 경로입니다: ${entry}`);
          if (!relatedWorkspaces.includes(valid)) relatedWorkspaces.push(valid);
        }
      }
      if (input.allowSiblingRepos !== undefined && typeof input.allowSiblingRepos !== 'boolean') {
        throw errorWith(400, '인접 Git 저장소 허용 설정을 확인하세요.');
      }
      collaboration.saveSettings(room, {
        name,
        workspace,
        notes: input.notes.trim(),
        coordinator: input.coordinator,
        enabledAgents: input.enabledAgents,
        preferredModels,
        preferredEfforts,
        agentRoles,
        allowTestShell: input.allowTestShell,
        fullAccess: input.fullAccess,
        ...(relatedWorkspaces !== undefined && { relatedWorkspaces }),
        ...(input.allowSiblingRepos !== undefined && { allowSiblingRepos: input.allowSiblingRepos }),
        ...(ghAccount !== undefined && { ghAccount }),
        verifyCommand, outputFiles: input.outputFiles, smartRouting: input.smartRouting,
        autoReview: input.autoReview,
        parallelWorktrees: input.parallelWorktrees,
        autoResumeOnLimit: input.autoResumeOnLimit,
        autoSessionMemory: input.autoSessionMemory,
        computerUse: input.computerUse,
        confirmNewSessions: input.confirmNewSessions === true,
      });
      return json(res, 200, clientRoom(room));
    }
    if (req.method === 'POST' && action === 'restore-file') {
      if (room.demo || !room.workspace) throw errorWith(400, '실제 프로젝트 방에서만 파일을 되돌릴 수 있습니다.');
      if (collaboration.isActive(room.id)) throw errorWith(409, '진행 중인 요청이 끝난 뒤 파일을 되돌리세요.');
      const { path: filePath, worktree } = await body(req);
      const targetDir = worktree ? await checkWorktree(room, worktree) : room.workspace;
      await assertCheckoutIdle({ targetDir, activeRuns: collaboration.activeRuns(), operation: '파일 복원', ignoreRoomId: room.id });
      return json(res, 200, await gitRestoreFile(targetDir, filePath));
    }
    if (req.method === 'POST' && action === 'steer') {
      const { text } = await body(req);
      return json(res, 202, collaboration.steer(room, text));
    }
    if (req.method === 'POST' && action === 'restore-step') {
      if (!isDirectLocal) throw errorWith(403, '이 Mac에서만 단계 변경을 되돌릴 수 있습니다.');
      const {runId, taskId, confirm} = await body(req);
      if (!taskId || taskId !== room.run?.resumePoint?.taskId || confirm !== true) throw errorWith(409, '복구할 단계를 확인하세요.');
      await assertCheckoutIdle({targetDir:room.workspace, activeRuns:collaboration.activeRuns(), operation:'단계 복구'});
      await collaboration.restoreStep(room,runId);
      return json(res,200,clientRoom(room));
    }
    if (req.method === 'POST' && action === 'rollback') {
      if (room.demo || !room.workspace) throw errorWith(400, '실제 프로젝트 방에서만 체크포인트를 되돌릴 수 있습니다.');
      if (collaboration.isActive(room.id)) throw errorWith(409, '진행 중인 요청이 끝난 뒤 되돌리세요.');
      const { runId } = await body(req);
      const targetRun = [room.run, ...(room.history || []).toReversed()].find(item => item?.id === runId && item?.checkpoint);
      if (!targetRun?.checkpoint) throw errorWith(404, '해당 실행의 체크포인트를 찾지 못했습니다.');
      const targetDir = targetRun.worktree || room.workspace;
      await assertCheckoutIdle({ targetDir, activeRuns: collaboration.activeRuns(), operation: '체크포인트 롤백', ignoreRoomId: room.id });
      const out = await rollbackCheckpoint(targetDir, targetRun.checkpoint);
      collaboration.recordRollbackReputation(room, targetRun);
      room.messages.push({ id: randomUUID(), author: 'system', text: `체크포인트(${targetRun.checkpoint.id}) 시점으로 프로젝트를 되돌렸습니다.`, at: new Date().toISOString() });
      store.save();
      broadcast(room);
      return json(res, 200, { ...out, room: clientRoom(room) });
    }
    if (req.method === 'POST' && action === 'consensus-decide') {
      const { messageId, decision, favoredAgents, note } = await body(req);
      const out = collaboration.decideConsensus(room, { messageId, decision, favoredAgents, note });
      return json(res, 200, { ...out, room: clientRoom(room) });
    }
    if (req.method === 'POST' && action === 'worktree-merge') {
      if (room.demo || !room.workspace) throw errorWith(400, '실제 프로젝트 방에서만 작업 사본을 병합할 수 있습니다.');
      if (collaboration.isActive(room.id)) throw errorWith(409, '진행 중인 요청이 끝난 뒤 병합하세요.');
      const { worktree, cleanup } = await body(req);
      const targetDir = await checkWorktree(room, worktree);
      if (!targetDir) throw errorWith(400, '작업 사본 경로를 지정하세요.');
      await assertCheckoutIdle({ targetDir: room.workspace, activeRuns: collaboration.activeRuns(), operation: '작업 사본 병합', ignoreRoomId: room.id });
      const out = await mergeWorktree(room.workspace, targetDir);
      let cleaned = false;
      if (cleanup !== false && out.branch.startsWith('quorum/task-')) {
        await removeTaskWorktree(room.workspace, targetDir, out.branch);
        for (const t of room.tasks || []) {
          if (t.worktree === targetDir) releaseTaskWorktree(t);
        }
        cleaned = true;
      }
      room.messages.push({ id: randomUUID(), author: 'system', text: `작업 사본 브랜치(${out.branch})를 ${out.into}에 병합했습니다(${out.aheadCount}개 커밋).`, at: new Date().toISOString() });
      store.save();
      broadcast(room);
      return json(res, 200, { ...out, cleaned, room: clientRoom(room) });
    }
    if (req.method === 'POST' && action === 'worktree-remove') {
      if (room.demo || !room.workspace) throw errorWith(400, '실제 프로젝트 방에서만 작업 사본을 정리할 수 있습니다.');
      if (collaboration.isActive(room.id)) throw errorWith(409, '진행 중인 요청이 끝난 뒤 정리하세요.');
      const { worktree } = await body(req);
      const targetDir = await checkWorktree(room, worktree);
      if (!targetDir) throw errorWith(400, '작업 사본 경로를 지정하세요.');
      await assertCheckoutIdle({ targetDir, activeRuns: collaboration.activeRuns(), operation: '작업 사본 삭제', ignoreRoomId: room.id });
      const status = await worktreeMergeStatus(room.workspace, targetDir);
      const branchToDelete = status.worktreeBranch?.startsWith('quorum/task-') ? status.worktreeBranch : '';
      await removeTaskWorktree(room.workspace, targetDir, branchToDelete);
      for (const t of room.tasks || []) {
        if (t.worktree === targetDir) releaseTaskWorktree(t);
      }
      room.messages.push({ id: randomUUID(), author: 'system', text: `작업 사본(${status.worktreeBranch || targetDir})을 정리했습니다.`, at: new Date().toISOString() });
      store.save();
      broadcast(room);
      return json(res, 200, { removed: true, room: clientRoom(room) });
    }
    if (req.method === 'POST' && action === 'rules') {
      if (room.demo) throw errorWith(400, '실제 채팅방에서 프로젝트 규칙을 저장할 수 있습니다.');
      const { rule } = await body(req);
      const cleanRule = typeof rule === 'string' ? rule.replace(/\s+/gu, ' ').trim() : '';
      if (cleanRule.length < 3 || cleanRule.length > 300) throw errorWith(400, '규칙은 3자 이상 300자 이하로 입력하세요.');
      if (room.workspace) {
        const saved = await saveProjectRule(room.workspace, cleanRule);
        if (room.autoSessionMemory !== false) {
          try {
            appendSessionMemoryNote(room, { text: cleanRule, category: 'constraint', author: 'user' });
            await syncSessionMemoryToWorkspace(room.workspace, room).catch(() => {});
          } catch {}
        }
        room.messages.push({ id: randomUUID(), author: 'system', text: `프로젝트 규칙을 ${saved.path}에 저장했습니다: ${saved.rule}`, at: new Date().toISOString() });
        store.save();
        broadcast(room);
        return json(res, 200, { saved: true, ...saved, room: clientRoom(room) });
      }
      const prevNotes = typeof room.notes === 'string' ? room.notes.trim() : '';
      const nextNotes = (prevNotes ? `${prevNotes}\n- ${cleanRule}` : `- ${cleanRule}`).slice(0, 4000);
      room.notes = nextNotes;
      if (room.autoSessionMemory !== false) {
        try { appendSessionMemoryNote(room, { text: cleanRule, category: 'constraint', author: 'user' }); } catch {}
      }
      room.messages.push({ id: randomUUID(), author: 'system', text: `방 규칙 메모에 저장했습니다: ${cleanRule}`, at: new Date().toISOString() });
      store.save();
      broadcast(room);
      return json(res, 200, { saved: true, path: 'room.notes', rule: cleanRule, room: clientRoom(room) });
    }
    if (req.method === 'POST' && action === 'compact') {
      const input = await body(req).catch(() => ({}));
      const out = await collaboration.compactMemory(room, {
        useLlm: input?.useLlm !== false,
        saveToFile: input?.saveToFile === true,
      });
      return json(res, 200, { ...clientRoom(room), savedToFile: out.savedToFile });
    }
    if (req.method === 'POST' && action === 'memory') {
      if (room.demo || !room.workspace) throw errorWith(400, '실제 프로젝트 방에서만 메모리를 저장할 수 있습니다.');
      if (collaboration.isActive(room.id)) throw errorWith(409, '진행 중인 요청이 끝난 뒤 메모리를 저장하세요.');
      const input = await body(req).catch(() => ({}));
      const content = typeof input?.content === 'string' && input.content.trim()
        ? input.content.trim()
        : room.compactedMemory?.summary || '';
      const saved = await saveProjectMemory(room.workspace, content, { heading: input?.heading || room.name });
      room.messages.push({ id: randomUUID(), author: 'system', text: `요약 메모리를 ${saved.path}에 저장했습니다.`, at: new Date().toISOString() });
      store.save();
      broadcast(room);
      return json(res, 200, { saved: true, ...saved, room: clientRoom(room) });
    }
    if (req.method === 'POST' && action === 'git-commit') {
      if (room.demo || !room.workspace) throw errorWith(400, '실제 프로젝트 방에서만 Git 커밋을 실행할 수 있습니다.');
      if (collaboration.isActive(room.id)) throw errorWith(409, '진행 중인 요청이 끝난 뒤 커밋하세요.');
      await assertCheckoutIdle({ targetDir: room.workspace, activeRuns: collaboration.activeRuns(), operation: 'Git 커밋', ignoreRoomId: room.id });
      const { message, files } = await body(req);
      const out = await createSafeCommit(room.workspace, { message, files });
      room.messages.push({ id: randomUUID(), author: 'system', text: `Git 커밋 완료 (${out.sha} · ${out.branch}): ${out.message}`, at: new Date().toISOString() });
      store.save();
      broadcast(room);
      return json(res, 200, { ...out, room: clientRoom(room) });
    }
    if (req.method === 'POST' && action === 'git-pr') {
      if (room.demo || !room.workspace) throw errorWith(400, '실제 프로젝트 방에서만 PR을 생성할 수 있습니다.');
      if (collaboration.isActive(room.id)) throw errorWith(409, '진행 중인 요청이 끝난 뒤 PR을 생성하세요.');
      await assertCheckoutIdle({ targetDir: room.workspace, activeRuns: collaboration.activeRuns(), operation: 'GitHub PR 생성', ignoreRoomId: room.id });
      const { title, body: prBody, base, draft, push } = await body(req);
      const ghToken = room.ghAccount ? await resolveGhToken(room.ghAccount).catch(() => '') : '';
      const out = await createGitHubPr(room.workspace, { title, body: prBody, base, draft: draft === true, push: push !== false, ghToken });
      room.messages.push({ id: randomUUID(), author: 'system', text: `GitHub PR 생성됨 (${out.branch}): ${out.url}`, at: new Date().toISOString() });
      store.save();
      broadcast(room);
      return json(res, 200, { ...out, room: clientRoom(room) });
    }
    if (req.method === 'POST' && action === 'diagnostics') {
      if (room.demo || !room.workspace) throw errorWith(400, '실제 프로젝트 방에서만 진단을 실행할 수 있습니다.');
      return json(res, 200, await runProjectDiagnostics(room.workspace));
    }
    if (req.method === 'POST' && action === 'terminal') {
      if (room.demo || !room.workspace) throw errorWith(400, '실제 프로젝트 방에서만 터미널을 실행할 수 있습니다.');
      await checkWorkspace(room);
      const { command } = await body(req);
      const cmd = typeof command === 'string' ? command.trim() : '';
      if (!cmd || cmd.length > 1000) throw errorWith(400, '실행할 명령을 1자 이상 1,000자 이하로 입력하세요.');
      const verdict = classifyCommand(cmd);
      if (verdict.decision === 'block') {
        throw errorWith(403, verdict.reason || '보안 정책상 이 명령은 실행할 수 없습니다.');
      }
      await requireStepUp(remoteDevice, 'terminal');
      const ghToken = room.ghAccount ? await resolveGhToken(room.ghAccount).catch(() => '') : '';
      const started = Date.now();
      const shellBin = existsSync('/bin/zsh') ? '/bin/zsh' : existsSync('/bin/bash') ? '/bin/bash' : '/bin/sh';
      const shellArgs = shellBin.endsWith('/sh') ? ['-c', cmd] : ['-lc', cmd];
      const result = await new Promise((resolveRun, rejectRun) => {
        const proc = spawn(shellBin, shellArgs, {
          cwd: room.workspace,
          env: { ...process.env, NO_COLOR: '1', ...(ghToken && { GH_TOKEN: ghToken }) },
          stdio: ['ignore', 'pipe', 'pipe'],
        });
        let stdout = '';
        let stderr = '';
        let timedOut = false;
        const cap = 65536;
        proc.stdout.on('data', chunk => {
          if (stdout.length < cap) stdout = (stdout + chunk.toString('utf8')).slice(0, cap);
        });
        proc.stderr.on('data', chunk => {
          if (stderr.length < cap) stderr = (stderr + chunk.toString('utf8')).slice(0, cap);
        });
        const timer = setTimeout(() => {
          timedOut = true;
          try { proc.kill('SIGTERM'); } catch {}
        }, 30000);
        timer.unref?.();
        proc.once('error', err => {
          clearTimeout(timer);
          rejectRun(err);
        });
        proc.once('close', code => {
          clearTimeout(timer);
          resolveRun({
            ok: !timedOut && code === 0,
            command: cmd,
            exitCode: typeof code === 'number' ? code : (timedOut ? 124 : 1),
            stdout,
            stderr,
            timedOut,
            durationMs: Date.now() - started,
            cwd: room.workspace,
          });
        });
      });
      return json(res, 200, result);
    }
    if (req.method === 'POST' && action === 'daemons' && subAction === 'stop') {
      const { id } = await body(req);
      if (typeof id !== 'string' || !id.trim()) throw errorWith(400, '종료할 백그라운드 프로세스 id를 입력하세요.');
      if (!daemon) throw errorWith(503, '백그라운드 서버 서비스가 준비되지 않았습니다.');
      return json(res, 200, await daemon.stopByRoom(room.id, id.trim()));
    }
    if (req.method === 'POST' && action === 'artifacts' && subAction === 'delete') {
      const { id } = await body(req);
      if (typeof id !== 'string' || !id.trim()) throw errorWith(400, '삭제할 아티팩트 id를 입력하세요.');
      if (!removeArtifact(room, id.trim())) throw errorWith(404, '해당 아티팩트를 찾지 못했습니다.');
      store.save();
      broadcast(room);
      return json(res, 200, { deleted: id.trim(), room: clientRoom(room) });
    }
    if (req.method === 'POST' && action === 'delete') {
      await body(req);
      const deleted = collaboration.deleteRoom(room);
      await rm(join(attachmentsRoot, room.id), { recursive: true, force: true }).catch(() => {});
      broadcastRoomDeleted(room.id);
      return json(res, 200, deleted);
    }
    if (req.method === 'POST' && action === 'reset-session') {
      const { agent, taskId } = await body(req);
      if (taskId !== undefined && (typeof taskId !== 'string' || !taskId)) throw errorWith(400, '작업 세션을 확인하세요.');
      if (!taskId && agent !== 'all' && !agentIds.includes(agent)) throw errorWith(400, '초기화할 참여자나 작업 세션을 선택하세요.');
      return json(res, 200, clientRoom(collaboration.resetSession(room, { agent, taskId })));
    }
    if (req.method === 'POST' && action === 'stop') {
      return json(res, 200, { stopped: collaboration.stop(room) });
    }
    throw errorWith(405, '지원하지 않는 요청입니다.');
  } catch (error) {
    if (res.headersSent) return res.end();
    if (!error.status) console.error('Request:', error.code || error.name);
    json(res, error.status || 500, { error: error.status ? error.message : '요청을 처리하지 못했습니다.', ...(error.stepUp && { stepUp: error.stepUp }) });
  }
});

const rustHttp = httpExecutable
  ? await (await import('./lib/rust-http.js')).startRustHttp({
      executable: httpExecutable, attachmentsRoot, port, staticFiles, versionedIndexHtml, proxyHeaderNames,
      onLost() {
        console.error('Rust HTTP 서버 연결이 종료됐습니다.');
        process.exitCode = 1;
        shutdown();
      },
    })
  : null;
const httpPort = () => rustHttp?.port ?? server.address().port;

server.on('error', error => {
  rustHttp?.close();
  console.error(error.code === 'EADDRINUSE' ? '이 포트를 사용하는 앱이 있습니다.' : error.message);
  process.exitCode = 1;
});

const lockFile = join(dataDir, 'server.lock');
const listenArgs = rustHttp ? [rustHttp.socket] : [port, '127.0.0.1'];
server.listen(...listenArgs, async () => {
  try {
    await lock(lockFile);
    store = openRoomStore(dataDir, { onState: broadcastStorage });
    mcpRegistry = openMcpRegistry(dataDir);
    billingStore = openBillingStore(dataDir);
    notifier = createNotificationManager({
      dataDir,
      suppressOs: process.env.QUORUM_NO_OS_NOTIFY === '1' || process.env.PORT === '0',
    });
    // QUORUM_REMOTE_PROXY_CHECK_BASE: 시험에서 직접 입력 주소 확인 요청을 로컬 가짜 프록시로 보내거나('http://127.0.0.1:…') 끄는('off') 값입니다.
    const proxyCheckBase = process.env.QUORUM_REMOTE_PROXY_CHECK_BASE || '';
    remote = createRemoteAccess({
      dataDir, authPolicy: createAuthPolicy?.(),
      port: httpPort(),
      ...(proxyCheckBase && {
        proxyCheckImpl: proxyCheckBase === 'off' ? async () => {} : async url => {
          const target = new URL(url);
          return fetch(`${proxyCheckBase.replace(/\/$/u, '')}${target.pathname}`, { signal: AbortSignal.timeout(6000) });
        },
        ...(proxyCheckBase === 'off' && { proxyCheckMs: 10 }),
      }),
    });
    remote.restoreOnBoot().catch(err => console.error('Remote boot:', err?.message || err));
    accounts = openAccounts({ dataDir, appRoot: root, onWarning: message => console.error(message) });
    captures = createCaptureService({
      dataDir, endpoint: () => `http://127.0.0.1:${httpPort()}/api/capture`, blockedPorts: () => [httpPort()],
    });
    computer = createComputerUseService({
      dataDir, endpoint: () => `http://127.0.0.1:${httpPort()}/api/computer`, blockedPorts: () => [httpPort()],
    });
    browser = createBrowserService({
      dataDir, endpoint: () => `http://127.0.0.1:${httpPort()}/api/browser`, blockedPorts: () => [httpPort()],
    });
    shell = createShellService({
      endpoint: () => `http://127.0.0.1:${httpPort()}/api/shell`, blockedPorts: () => [httpPort()],
    });
    daemon = createDaemonService({
      endpoint: () => `http://127.0.0.1:${httpPort()}/api/daemon`,
      blockedPorts: () => [httpPort()],
      onUpdate: (roomId, daemons) => broadcastDaemons(roomId, daemons),
    });
    protocol = createTurnProtocolService({
      endpoint: () => `http://127.0.0.1:${httpPort()}/api/protocol`,
    });
    sessionPool = createProviderSessionPool();
    hangWatchdog = createHangWatchdog();
    keepAwake = createKeepAwake({
      platform: process.env.QUORUM_NO_KEEP_AWAKE === '1' || process.env.PORT === '0' ? 'disabled' : process.platform,
    });
    captures.prune().catch(() => {});
    mail = createSessionMail({ store, attachmentsRoot, root: join(dataDir, 'session-files'), publish: broadcast,
      checkWorkspace, checkWorktree, engine: () => collaboration, disabled: process.env.QUORUM_NO_AUTOMATIONS === '1' });
    collaboration = createCollaboration({
      mail, workflow,
      archiveImages: (room, run, workspace) => archiveMessageImages(attachmentsRoot, room, run, workspace),
      store, provider: (id, opts) => executeProvider(id, { ...opts, sessionPool }), emptyWorkspace, publish: broadcast, publishDelta: broadcastDelta, publishBrowser: broadcastBrowser,
      routingLinks: () => agentIds.flatMap(id => {
        const details = lastAgentSnapshots.get(true)?.get(id);
        const basic = lastAgentSnapshots.get(false)?.get(id);
        const snapshot = (details?.at ?? 0) > (basic?.at ?? 0) ? details : basic;
        if (!snapshot || Date.now() - snapshot.at > 300000) return [];
        const profile = details && Date.now() - details.at < 300000 ? details.item : null;
        return [{ ...snapshot.item, quota: profile?.quota, defaultModel: snapshot.item.defaultModel || profile?.defaultModel }];
      }),
      account: agent => accounts.runtime(agent), captures, computer, computerReady: nativeComputerReady, browser, shell, daemon, protocol, mcpRegistry, projectMcpApprovals, keepAwake, hangWatchdog,
      onNotify: ev => notifier.notify(ev),
    });
    followups = createFollowupQueue({
      sessionPolicy, store, collaboration, publish: broadcast, checkWorkspace,
      profiles: room => enabledAgentsOf(room).map(id => [id, accounts.runtime(id).profile]),
      disabled: process.env.QUORUM_NO_AUTOMATIONS === '1',
    });
    mail.recover();
    await followups.start();
    limitRecovery = createUsageLimitRecoveryWorker({
      store,
      collaboration,
      publish: broadcast,
      probeQuota: process.env.PORT === '0' ? null : () => checkConnections(true, true),
    });
    automations = createAutomationScheduler({
      store,
      isRoomBusy: roomId => collaboration.isActive(roomId),
      onTrigger(targetRoom, auto) {
        if (!targetRoom || targetRoom.demo) return;
        const promptText = `[자동화: ${auto.name}] ${auto.prompt}`;
        const builtIn = matchConsensusSlash(auto.prompt);
        if (builtIn) {
          collaboration.start(targetRoom, { text: builtIn.bodyText, mode: 'consensus', preset: builtIn.preset });
        } else {
          const mode = ['discuss', 'work', 'team', 'consensus'].includes(auto.mode) ? auto.mode : 'auto';
          collaboration.start(targetRoom, { text: promptText, mode });
        }
      },
    });
    if (process.env.QUORUM_NO_AUTOMATIONS !== '1' && process.env.PORT !== '0') {
      automations.start();
    }
    rustHttp?.ready();
    console.log('Quorum  http://127.0.0.1:' + httpPort());
  } catch (error) {
    await rustHttp?.close();
    await release(lockFile);
    console.error(error.message);
    server.close(() => { process.exitCode = 1; });
  }
});

async function shutdown() {
  if (shuttingDown) return;
  shuttingDown = true;
  const httpClosed = rustHttp?.close();
  followups?.close();
  remote?.shutdown();
  localAuth.close();
  stopAntigravityLogin();
  stopBrowserLogins();
  stopProviderInstall();
  const stopped = collaboration?.stopAll();
  const daemonsClosed = daemon?.closeAll();
  const browsersClosed = browser?.closeAll();
  for (const stream of [...streams]) {
    closeStream(stream);
    try { stream.res.end(); } catch {}
  }
  server.closeIdleConnections?.();
  const force = setTimeout(() => {
    server.closeAllConnections?.();
    release(lockFile).finally(() => process.exit(process.exitCode || 0));
  }, 5000);
  force.unref();
  server.close(async () => {
    await httpClosed;
    clearTimeout(force);
    await stopped;
    await daemonsClosed;
    await browsersClosed;
    automations?.stop();
    limitRecovery?.close();
    hangWatchdog?.close();
    keepAwake?.close();
    eventLoopMonitor?.close();
    sessionPool?.closeAll();
    store?.close?.();
    await release(lockFile);
    process.exit(process.exitCode || 0);
  });
}
process.once('SIGINT', shutdown);
process.once('SIGTERM', shutdown);
