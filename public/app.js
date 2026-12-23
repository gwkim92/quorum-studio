import { copyText, renderMarkdown } from './markdown.js';
import { api, authUrl, nativeBrowserAvailable, nativeBrowserRequest, refreshNativeSession, studioPage } from './api-client.js';
import { createLocalAuthGate } from './local-auth-ui.js';
import { createProjectMcpController } from './project-mcp-ui.js';
import { changeLabel, pathNode, renderDiff, runTasksSummaryText } from './diff.js';
import { highlightParts } from './markdown-text.js';
import { headMeta, opinionGroups, opinionPreview, opinionSummary, retryGroups, retrySummary, splitFailureText, withRetryGroups } from './feed-groups.js';
import { pageTitle } from './page-title.js';
import { needsUser, sessionStateKey, stateInfo } from './run-state.js';
import {
  executionHealth, activityParts, activityText, briefBlockedText, briefUrgent, composeStage, draftPlaceholder, draftRows, fitTail, liveStageText,
  resultBadge, runTasks, shortPath, taskCard, taskCount, taskRow, visibleTaskRows, isTaskRunning, workflowGroups, workflowProgress,
} from './layout-rules.js';
import { contextSummary, formatTokens, formatRemaining, maybeNotify, renderQuota } from './quota-ui.js';
import { createProjectListController, createStorageController } from './storage-ui.js';
import { createSearchController } from './search-ui.js';
import {
  attachmentErrorMessage, commandBodyStart, composerCommands, composerRequest, createComposerExtras, createPermissionMenu,
  directWorkDraft, inlinePlanSelection, isDocumentAttachment, runNote, sendControls, stopAccepts,
} from './composer-extras.js';
import { createCodeController } from './code-ui.js';
import { createQuorumController } from './quorum-ui.js';
import { createRemoteController } from './remote-ui.js';
import { createMcpController } from './mcp-ui.js';
import { createVoiceInput } from './voice-ui.js';
import { applyI18n, formatShortDate, getActiveLocale, localeKey, resolveLocale, setLocaleChoice, t } from './i18n.js';
import { createPreviewController } from './preview-ui.js';
import {
  earliestBillingAlert as pickEarliestBillingAlert,
  renderBillingBox as renderBillingCard,
} from './billing-ui.js';
import { createAccountController } from './account-ui.js';
import { formatCapabilitiesSummary } from './diagnostics-ui.js';
import { createCitationsController } from './citations-ui.js';
import { createDiffReviewController, isTestFilePath } from './diff-review-ui.js';
import { renderDiffRail, syncActiveDiffRailDot } from './diff-rail-ui.js';
import { createOrcaToolsController } from './orca-tools-ui.js';
import { createGhAccountController } from './gh-account-ui.js';
import { connectSessionMail } from './session-mail.js';
import { connectProjectBoard, projectCheckLabel } from './project-board.js';
import { connectPreflight } from './project-recovery.js';
import {
  createDrawers, createMessageKeys, createSettingsHub, createSidebarController, defaultSessionName, detectTestCommand,
  keepFocus, moveFocus, panelRoom, sessionName, watchPanelPlace,
} from './sidebar-ui.js';
import { createSoundController } from './sound-ui.js';
import { createGitQuickbarController, readGitInfo } from './git-quickbar-ui.js';
import { createTerminalDrawerController } from './terminal-drawer-ui.js';
import {
  elapsedLabel, quoteText, relativeAge as formatRelativeAge,
  runDate, runDateSeconds, runLabel, shortDate, snapInspectorWidth,
  taskStates, taskStateLabel, failureGuides, failureKind, isBlockedFailure,
} from './ui-format.js';
import {
  attachInlineTitleEdit, createStatusIcon, renderGenerationRail, renderReviewProgress,
} from './uistacks-ui.js';

const $ = id => document.getElementById(id);
// 이 Mac의 화면이 아직 연결되지 않았으면 공용 요청 함수가 401을 받는 순간 연결 창을 엽니다.
if (!studioPage) createLocalAuthGate();
// ⌘는 Apple 자판에만 있습니다. 다른 컴퓨터에서는 같은 일을 하는 Ctrl로 적습니다.
const commandKey = /^(?:Mac|iP)/u.test(navigator.platform) ? '⌘' : 'Ctrl+';
if (commandKey !== '⌘') {
  for (const item of document.querySelectorAll('kbd')) item.textContent = item.textContent.replace('⌘', commandKey);
  for (const item of document.querySelectorAll('[title*="⌘"]')) item.title = item.title.replace('⌘', commandKey);
}
// 좁은 화면 기준은 styles.css의 @media (max-width: 620px)와 같습니다.
const narrowScreen = matchMedia('(max-width: 620px)');
// 손가락으로 쓰는 화면에서는 입력창에 초점을 옮기면 자판이 올라와 화면을 가립니다.
const touchScreen = matchMedia('(pointer: coarse)');
const fieldSizing = CSS.supports('field-sizing', 'content');

// 입력란 높이: CSS field-sizing으로 1~8줄 사이에서 내용에 맞춥니다. 지원하지 않는 브라우저에서는 rows 속성으로 맞춥니다.
function fitDraft(textarea = $('draft')) {
  if (fieldSizing || !textarea) return;
  textarea.rows = 1;
  const style = getComputedStyle(textarea);
  textarea.rows = draftRows({ scrollHeight: textarea.scrollHeight, lineHeight: parseFloat(style.lineHeight), padding: parseFloat(style.paddingTop) + parseFloat(style.paddingBottom) });
}

// 메시지마다 붙는 동작 목록(popover)의 id 번호입니다.
let messageActionSeq = 0;

let ghAccountUi;
const populateGhSelect = (select, defaultLabel) => ghAccountUi?.populateGhSelect(select, defaultLabel);
const renderGhAccountControls = () => ghAccountUi?.renderGhAccountControls();
const loadGhAccounts = () => !studioPage && ghAccountUi?.loadGhAccounts();

// + 버튼 뒤에 모은 입력 도구 목록(멘션·이미지·컴퓨터 사용)이 열려 있으면 닫습니다.
// 4차(D)부터 모든 폭에서 + 버튼 뒤에 두므로, 입력 상자 폭에 따라 펼치고 접던 확인은 없앴습니다.
function closeComposerTools() {
  const tools = $('composer-tools');
  if (tools?.matches(':popover-open')) tools.hidePopover();
}
const people = {
  anti: { name: '안티', product: 'Antigravity', mark: '✦' },
  claude: { name: '클로', product: 'Claude Code', mark: '✳' },
  codex: { name: '코덱', product: 'Codex', mark: '✺' },
  user: { name: '나', mark: '나' },
};
const agentIds = ['anti', 'claude', 'codex'];
const modeNames = { auto: '자동', discuss: '논의', team: '협업', plan: '계획', work: '작업', consensus: '합의' };
// 자동 방식으로 보낸 실행은 실제로 고른 방식 앞에 '자동'을 붙여 보여 줍니다.
const runModeName = run => (run?.requestedMode === 'auto' && run.mode !== 'auto' && modeNames[run.mode] ? '자동 · ' + modeNames[run.mode] : modeNames[run?.mode]);
const activityPhases = {
  inspect: '화면 확인', consult: '의견 검토', propose: '초기 의견', coordinate: '진행자', assign: '업무 배정',
  'team-assign': '업무 배정', work: '하위 작업', review: '교차 리뷰', 'steer-followup': '개입 반영', summary: '결과 정리', conclude: '결론',
  'consensus-draft': '독립 분석', 'consensus-critique': '교차 반박', 'consensus-synthesize': '정족수 판정',
};
const finishedActivity = new Set(['done', 'failed', 'blocked', 'stopped']);
const retryable = new Set(['error', 'stopped', 'unverified', 'blocked']);
const clock = new Intl.DateTimeFormat('ko-KR', { hour: '2-digit', minute: '2-digit', hour12: false });
const dateLabel = new Intl.DateTimeFormat('ko-KR', { month: 'long', day: 'numeric', weekday: 'long' });
const quantity = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 1 });
const localRoom = 'hablyu:last-room';
const themeKey = 'hablyu:theme';
const nativeAccessHint = '작업이 끝난 뒤 편집이 허용된 로컬 프로젝트에서 변경하세요. 공유 중인 세션에서는 사용할 수 없습니다.';
const nativeFullHint = '허용된 로컬 편집 작업에서 Claude Code와 Codex가 프로젝트 밖의 파일, 네트워크와 셸을 사용할 수 있습니다. 자동 작업과 재시도에는 추가 제한이 있습니다. 실제 권한은 입력창의 권한 메뉴에 있는 실행 환경에서 확인하세요.';
const nativePermissionHints = {
  safe: '승인한 프로젝트에서만 편집합니다. 검토와 예약 실행은 읽기 전용입니다.',
  full: '프로젝트 밖의 파일, 네트워크와 셸까지 쓸 수 있습니다. 자동 작업과 재시도에는 추가 제한이 있습니다.',
};
// 읽기 전용으로 연결한 프로젝트의 폴더입니다. 쉬고 있는 세션(nativeResumeAvailable)만 편집할 수 있는지 알려 주므로,
// 실행 중에는 마지막으로 들은 값을 씁니다.
const readOnlyProjects = new Set();
const isReadOnlyProject = workspace => readOnlyProjects.has(workspace);
const readOnlyProject = () => Boolean(room) && isReadOnlyProject(room.workspace);
function noteProjectAccess() {
  if (!room.workspace || room.nativeResumeAvailable !== true) return;
  const readOnly = room.nativeEditable === false;
  if (readOnly === readOnlyProject()) return;
  readOnlyProjects[readOnly ? 'add' : 'delete'](room.workspace);
  renderRooms();
}
const nativeAccessLocked = () => Boolean(studioPage || (window.quorumNativeClassic && !room?.nativeEditable));
// 실행 중에도 켜 둔 권한은 끌 수 있습니다. 호스트가 남은 단계부터 적용합니다.
const canLowerAccess = key => Boolean(window.quorumNativeClassic && !studioPage && running() && room?.[key]);
const nativeBrowserHint = '이 Mac에서 /work로 직접 요청할 때마다 새 임시 프로필로 전용 Chrome 창을 엽니다. 에이전트가 이 창의 화면을 읽고 조작할 수 있습니다. 기존 Chrome 프로필은 사용하지 않습니다. Mac 창을 읽거나 입력하려면 작업마다 Mac에서 별도로 승인해야 합니다. 요청이 끝나면 창을 닫고 임시 프로필을 삭제합니다.';
let savingComputerUse = false;

function confirmNativeAccess(payload) {
  if (!window.quorumNativeClassic) return true;
  const full = payload.fullAccess && !room.fullAccess;
  const shell = payload.allowTestShell && !room.allowTestShell;
  const browser = payload.computerUse === true && !room.computerUse;
  if (!full && !shell && !browser) return true;
  if (nativeAccessLocked() || (payload.workspace !== undefined && payload.workspace !== room.workspace)) return false;
  if (browser && !nativeBrowserAvailable(room)) return false;
  const detail = [
    full && nativeFullHint,
    shell && !full && '에이전트가 이 프로젝트에서 빌드와 테스트를 실행하고 미리보기 서버를 열 수 있습니다. 프로젝트에 포함된 코드가 실행됩니다.',
    browser && nativeBrowserHint,
  ].filter(Boolean).join('\n\n');
  if (!window.confirm(detail + '\n\n‘' + room.name + '’ 세션에서 해제할 때까지 허용할까요?')) return false;
  payload.nativeConfirmAccess = room.id;
  payload.workspace = room.workspace;
  return true;
}
const notifyKey = 'hablyu:notify';
const sidebarKey = 'quorum:sidebar-collapsed';
const inspectorKey = 'quorum:inspector-open';
const inspectorWidthKey = 'quorum:inspector-width';
const collapsedProjectsKey = 'quorum:collapsed-projects';
const collapsedProjects = new Set((() => {
  try {
    const parsed = JSON.parse(localStorage.getItem(collapsedProjectsKey) || '[]');
    return Array.isArray(parsed) ? parsed : [];
  } catch { return []; }
})());
function saveCollapsedProjects() {
  try { localStorage.setItem(collapsedProjectsKey, JSON.stringify([...collapsedProjects])); } catch {}
}
// 프로젝트의 테스트 실행을 허용할지 물어 받은 답입니다(폴더 경로 → true·false). 그 프로젝트의 새 세션에 적용합니다.
const testAnswersKey = 'quorum:test-answers';
const testAnswers = new Map((() => {
  try { return Object.entries(JSON.parse(localStorage.getItem(testAnswersKey)) || {}); } catch { return []; }
})());
function saveTestAnswer(workspace, allowed) {
  testAnswers.set(workspace, allowed);
  try { localStorage.setItem(testAnswersKey, JSON.stringify(Object.fromEntries(testAnswers))); } catch {}
}
// 새 세션 창에서 사용자가 그 칸을 직접 바꿨는지입니다. 폴더를 다르게 적어(/var와 /private/var) 답을 찾지 못한 칸은 답이 아닙니다.
let testsChosen = false;
const projectKeyForRoom = value => (value?.demo ? '__demo__' : (value?.workspace || '__general__'));
const themeOrder = ['system', 'light', 'dark'];
const draftKey = id => 'hablyu:draft:' + id;
const pageParams = new URLSearchParams(location.search);
const staticPreview = pageParams.get('preview') === '1';

let rooms = [];
let room;
let gitInfo = null;
let gitRevision = 0;
let roomMemory = null;
let modelReputation = [];
let memoryRoomId = '';
let composerTaskId = '';
let studioTab = 'tasks';
let compacting = false;
let taskFilter = 'all';
let splitTaskId = '';
let selectedRunId = '';
let selectedDiffPath = '';
let sessionTaskId;
let sessionRunStatus;
let taskReturnFocus;
let links = [];
let checking = true;
let stream;
let switched = 0;
let sending = false;
let acceptedRun;
let planViewId;
let planSaving = false;
let inlinePlanId = '';
let inlinePlanEditing = false;
let inlinePlanDrafts = new Map();
let taskRetrying = false;
let composerError = '';
let knownServerVersion = '';
let lastStreamBeat = 0;
let lastRecoverAt = 0;
let notifyEnabled = (() => { try { return localStorage.getItem(notifyKey) === 'on'; } catch { return false; } })();
let nativeNotificationsOn = false;
let notifyRevision = 0;
const drafts = new Map();

function savedTheme() {
  try {
    const value = localStorage.getItem(themeKey);
    return themeOrder.includes(value) ? value : 'system';
  } catch { return 'system'; }
}

function applyTheme(mode = savedTheme()) {
  document.documentElement.dataset.theme = mode;
  for (const btn of document.querySelectorAll('#theme-switcher .theme-opt')) {
    const active = btn.dataset.themeChoice === mode;
    btn.classList.toggle('is-active', active);
    btn.setAttribute('aria-pressed', String(active));
  }
}

applyTheme();

try {
  if (localStorage.getItem(sidebarKey) === '1' && window.innerWidth > 620) {
    document.body.classList.add('sidebar-collapsed');
  }
} catch {}
// 작업 패널은 닫힌 채로 시작해(index.html) 화면이 뜰 때 잠깐 보였다 사라지지 않습니다.
try { document.body.classList.toggle('inspector-collapsed', localStorage.getItem(inspectorKey) !== '1'); } catch {}

function keepDraft(id, text) {
  drafts.set(id, text);
  try {
    if (text) localStorage.setItem(draftKey(id), text);
    else localStorage.removeItem(draftKey(id));
  } catch {}
}

function savedDraft(id) {
  if (drafts.has(id)) return drafts.get(id);
  try { return localStorage.getItem(draftKey(id)) || ''; } catch { return ''; }
}

function node(tag, klass, text) {
  const item = document.createElement(tag);
  if (klass) item.className = klass;
  if (text !== undefined) item.textContent = text;
  return item;
}

function svgIcon(kind) {
  const ns = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(ns, 'svg');
  const attrs = kind === 'ellipsis'
    ? [['viewBox', '0 0 16 16'], ['width', '16'], ['height', '16'], ['fill', 'currentColor'], ['aria-hidden', 'true'], ['focusable', 'false']]
    : [['viewBox', '0 0 16 16'], ['width', '16'], ['height', '16'], ['fill', 'none'], ['stroke', 'currentColor'], ['stroke-width', '1.5'], ['stroke-linecap', 'round'], ['stroke-linejoin', 'round'], ['aria-hidden', 'true'], ['focusable', 'false']];
  for (const [k, v] of attrs) svg.setAttribute(k, v);
  if (kind === 'ellipsis') {
    for (const cx of ['3.5', '8', '12.5']) {
      const c = document.createElementNS(ns, 'circle');
      c.setAttribute('cx', cx);
      c.setAttribute('cy', '8');
      c.setAttribute('r', '1.2');
      svg.append(c);
    }
    return svg;
  }
  if (kind === 'branch') {
    for (const [cx, cy] of [['5', '3.5'], ['11', '5.5'], ['5', '12.5']]) {
      const c = document.createElementNS(ns, 'circle');
      c.setAttribute('cx', cx);
      c.setAttribute('cy', cy);
      c.setAttribute('r', '1.5');
      svg.append(c);
    }
    for (const d of ['M5 5v6', 'M11 7v1a2.5 2.5 0 0 1-2.5 2.5H5']) {
      const p = document.createElementNS(ns, 'path');
      p.setAttribute('d', d);
      svg.append(p);
    }
    return svg;
  }
  const paths = {
    close: ['m4 4 8 8', 'M12 4l-8 8'],
  }[kind] || [];
  for (const d of paths) {
    const p = document.createElementNS(ns, 'path');
    p.setAttribute('d', d);
    svg.append(p);
  }
  return svg;
}

function openModal(dialog) {
  if (!dialog || dialog.open) return;
  if (dialog.getAttribute('role') === 'tabpanel') {
    settingsHub.show(dialog);
    return;
  }
  const opener = document.activeElement;
  dialog.showModal();
  if (!dialog.querySelector('[autofocus]')) dialog.focus({ preventScroll: true });
  dialog.addEventListener('close', () => returnFocus(opener), { once: true });
}

// 창을 닫으면 브라우저가 연 단추로 초점을 돌려줍니다. 그 단추가 이미 닫힌 목록 안에 있었으면 목록을 여는 단추로,
// 그것도 화면에 없으면 입력창으로 보냅니다. 초점이 문서 맨 앞으로 떨어지면 처음부터 다시 옮겨 와야 합니다.
function returnFocus(opener) {
  const held = document.activeElement;
  if (held !== document.body && held.checkVisibility({ checkVisibilityCSS: true })) return;
  if (opener?.getClientRects().length) return opener.focus();
  const list = opener?.closest('[popover]');
  const trigger = list && document.querySelector(`[popovertarget="${list.id}"]`);
  if (trigger?.getClientRects().length) trigger.focus();
  else if (!touchScreen.matches) focusDraft();
}
keepFocus(around => {
  const place = around.find(item => item.matches('dialog, [popover], [role="tabpanel"], #terminal-drawer:not([hidden])'));
  if (!place || place.id === 'terminal-drawer') return touchScreen.matches ? null : $(place ? 'terminal-input' : 'draft');
  // 닫힌 창과 목록의 초점은 브라우저와 returnFocus가 연 단추로 돌려줍니다.
  if (place.matches('dialog:not([open]), [popover]:not(:popover-open)')) return null;
  const pane = place.closest('.inspector') ? $('inspector').querySelector('[role="tabpanel"]:not([hidden])') : place;
  return [...pane.querySelectorAll('#task-draft, #split-task-draft')].find(field => !field.disabled && field.checkVisibility()) || pane;
});
const settingsHub = createSettingsHub($('app-settings'), openModal);
const drawers = createDrawers({
  $, returnFocus,
  onChange() {
    $('toggle-rooms').setAttribute('aria-expanded', String(drawers.current() === 'rooms'));
    syncInspectorToggle();
  },
});

function button(klass, text, action) {
  const item = node('button', klass, text);
  item.type = 'button';
  item.addEventListener('click', action);
  return item;
}

function avatar(id, small = false) {
  const icon = node('span', 'avatar ' + id + (small ? ' small' : ''), people[id].mark);
  icon.setAttribute('aria-hidden', 'true');
  return icon;
}

function statusText(element, value) {
  if (element && element.textContent !== value) element.textContent = value;
}

// 조각(글자, 실패 조각은 위험 색)을 ' · '로 이어 넣습니다. 같으면 다시 넣지 않습니다.
function renderStatusParts(element, parts, held = false) {
  const list = parts.filter(part => part.text);
  const key = JSON.stringify([list, held]);
  if (element.dataset.parts === key) return;
  element.dataset.parts = key;
  if (!list.length) {
    element.replaceChildren();
    return;
  }
  const pieces = list.flatMap((part, index) => {
    const piece = part.error ? node('span', 'status-failure', part.text) : document.createTextNode(part.text);
    return index ? [' · ', piece] : [piece];
  });
  // 글자 묶음을 한 span에 넣어 아이콘과 글자 사이 간격(gap)이 조각마다 생기지 않게 합니다.
  const text = node('span', 'status-line-text');
  text.append(...pieces);
  element.replaceChildren(...(held && list.length ? [createStatusIcon('blocked', 14), text] : [text]));
}

const route = (id = room?.id) => '/api/rooms/' + encodeURIComponent(id);
const projectMcpUi = createProjectMcpController({ api, container: $('room-project-mcp'), route });
const running = () => ['running', 'stopping'].includes(room?.run?.status);
const awaitingRun = () => acceptedRun?.roomId === room?.id && acceptedRun?.id !== room?.run?.id;
const byId = (items, id) => items.find(item => item.id === id);
const draftScope = (roomId, taskId) => taskId ? roomId + ':' + taskId : roomId;
const taskById = id => byId(room?.tasks || [], id);
const preflight = connectPreflight({
  $, node, button, api, route, openModal, getRoom: () => room,
  onGrant: renderFullAccessToggle,
  enabled: window.quorumNativeClassic && !studioPage && !staticPreview,
  busy: () => running() || awaitingRun() || sending || taskRetrying || messageRetrying,
  accepted(roomId, runId) {
    if (runId && room?.id === roomId && room.run?.id !== runId) {
      acceptedRun = { id: runId, roomId, at: new Date().toISOString() };
      renderComposer();
    }
  },
});
$('preflight-dialog').addEventListener('close', renderFullAccessToggle);
const lastTaskMessage = task => task.messages.findLast(item => !item.pending && item.author !== 'system' && item.text?.trim());
const senderName = item => people[item.author]?.name || '시스템';
const pathBase = p => String(p || '').split('/').filter(Boolean).at(-1) || p;

// 모델 정보가 없으면 빈 글자를 돌려줍니다(H1). 실제 방에서는 모델 기록 없음 같은 자리 표시 문구를 어디에도 두지 않습니다.
function modelText(model) {
  if (!model?.id) return room?.demo ? '모델 호출 없음' : '';
  const source = { default: 'CLI 기본 모델', selected: '선택 모델', reported: '응답 기록', recorded: '세션 기록' }[model.basis];
  return source ? model.id + ' · ' + source : model.id;
}

function roomModel(id) {
  if (!room || room.demo) return null;
  const pref = room.preferredModels?.[id];
  const recorded = room.models?.[id] || null;
  if (pref) {
    if (recorded?.id === pref) return recorded;
    const known = (byId(links, id)?.availableModels || []).find(m => m.id === pref);
    return { id: pref, basis: 'selected', ...(known?.label && known.label !== pref && { label: known.label }) };
  }
  return recorded;
}

function enabledAgentIds(targetRoom = room) {
  if (!targetRoom || targetRoom.demo) return agentIds;
  if (!Array.isArray(targetRoom.enabledAgents) || !targetRoom.enabledAgents.length) return agentIds;
  const active = targetRoom.enabledAgents.filter(id => agentIds.includes(id));
  return active.length ? active : agentIds;
}

async function saveRoomSettings(patch) {
  if (!room || room.demo || sending) return { ok: false, error: '지금은 설정을 변경할 수 없습니다.' };
  const id = room.id;
  if (!confirmNativeAccess(patch)) {
    renderMembers();
    return { ok: false, error: '권한을 변경하지 않았습니다.' };
  }
  try {
    composerError = '';
    const updated = await api(route(id) + '/settings', {
      name: room.name,
      notes: room.notes || '',
      coordinator: room.coordinator || 'codex',
      fullAccess: Boolean(room.fullAccess),
      ghAccount: room.ghAccount || '',
      ...patch,
    });
    if (room?.id === id) {
      room = updated;
      render();
    }
    return { ok: true, room: updated };
  } catch (error) {
    composerError = error.message;
    renderMembers();
    renderComposer();
    return { ok: false, error: error.message };
  }
}

const ROLE_PRESETS = ['구현 · 백엔드', 'UI · 프론트엔드', '아키텍처 · 독립 검토', '테스트 · QA', '리서치 · 분석'];

function agentRoleOf(id, targetRoom = room) {
  if (!targetRoom || targetRoom.demo) return '';
  const raw = targetRoom.agentRoles?.[id];
  return typeof raw === 'string' ? raw.trim() : '';
}

function isAgentQuotaLimited(id, targetRoom = room) {
  if (!targetRoom || targetRoom.demo) return false;
  if (targetRoom.limitedAgents?.[id]) return true;
  const link = targetRoom === room ? byId(links, id) : null;
  return Boolean(
    Array.isArray(link?.quota)
    && link.quota.some(q => !q.disabled && Number.isFinite(q.remaining) && q.remaining <= 0),
  );
}

function isAgentUnavailable(id) {
  const link = byId(links, id);
  return Boolean(link && (!link.installed || link.loggedIn === false));
}

function agentStatusKind(id, targetRoom = room) {
  const enabled = enabledAgentIds(targetRoom);
  if (!enabled.includes(id)) return 'disabled';
  if (isAgentUnavailable(id)) return 'unavailable';
  if (isAgentQuotaLimited(id, targetRoom)) return 'limit';
  if (isAgentRejoined(id, targetRoom)) return 'rejoined';
  return '';
}

function isAgentRejoined(id, targetRoom = room) {
  if (!targetRoom || targetRoom.demo || isAgentQuotaLimited(id, targetRoom)) return false;
  if (targetRoom.rejoinedAgents?.[id]) return true;
  const recovered = targetRoom.limitRecovery?.recoveredAgents;
  return Array.isArray(recovered) && recovered.includes(id);
}

async function saveAgentRole(id, roleValue) {
  if (!room || room.demo) return { ok: false, error: '이 세션에서는 역할을 바꿀 수 없습니다.' };
  const trimmed = String(roleValue || '').replace(/[\u0000-\u001f\u007f]+/gu, ' ').replace(/\s+/gu, ' ').trim();
  const nextRoles = { ...(room.agentRoles || {}) };
  if (trimmed) nextRoles[id] = trimmed;
  else delete nextRoles[id];
  const result = await saveRoomSettings({ agentRoles: nextRoles });
  if (result?.ok) {
    setMemberModelFeedback(id, trimmed ? '역할 저장됨' : '역할 초기화됨', false);
  } else {
    setMemberModelFeedback(id, result?.error || '역할을 저장하지 못했습니다.', true);
  }
  return result;
}

// 역할을 저장하면 목록이 다시 그려지므로, 닫힌 뒤 초점은 같은 에이전트의 새 단추로 돌립니다.
let roleOpener = () => null;
$('agent-role-popover').addEventListener('toggle', event => {
  if (event.newState === 'closed') returnFocus(roleOpener());
});

function openAgentRolePopover(id, anchor) {
  const pop = $('agent-role-popover');
  if (!pop || !room || room.demo) return;
  const person = people[id];
  const isRunning = running();
  const enabled = enabledAgentIds();
  const activeMember = enabled.includes(id);
  const unavailable = isAgentUnavailable(id);
  const limited = isAgentQuotaLimited(id);
  const rejoined = isAgentRejoined(id);
  const currentRole = agentRoleOf(id);
  const isCoord = (agentIds.includes(room.coordinator) ? room.coordinator : 'codex') === id;

  const head = node('div', 'agent-role-popover-head');
  const titleWrap = node('div', 'agent-role-popover-title');
  titleWrap.append(node('strong', '', person.name));
  const statusLabel = !activeMember ? stateWords.disabled : unavailable ? '미연결' : limited ? '한도 도달' : rejoined ? '복귀' : '참여 중';
  const statusClass = !activeMember ? 'is-disabled' : unavailable ? 'is-disabled' : limited ? 'is-limit' : rejoined ? 'is-rejoined' : 'is-active';
  titleWrap.append(node('span', 'agent-role-status ' + statusClass, statusLabel));
  const closeBtn = button('icon-button compact', '×', () => pop.hidePopover?.());
  closeBtn.setAttribute('aria-label', '닫기');
  head.append(titleWrap, closeBtn);

  const hintText = !activeMember
    ? '현재 세션에서 제외되었습니다. 다시 켜면 저장된 역할이 바로 적용됩니다.'
    : unavailable
      ? '현재 기기에서 미설치 또는 로그아웃 상태입니다. 필요하지 않다면 아래에서 참여를 끌 수 있습니다.'
      : limited
        ? '사용 한도가 회복될 때까지 다른 에이전트가 대신합니다. 회복되면 정한 역할로 돌아옵니다.'
        : rejoined
          ? '한도가 회복되어 다시 참여합니다. 아래 역할로 작업을 배정합니다.'
          : '세션 동안 유지되는 담당 역할입니다. @멘션으로 직접 지시한 요청만 예외로 처리됩니다.';
  const hint = node('p', 'field-hint agent-role-hint', hintText);

  const participationRow = node('label', 'agent-role-participation');
  const participationToggle = document.createElement('input');
  participationToggle.type = 'checkbox';
  participationToggle.checked = activeMember;
  participationToggle.disabled = isRunning || sending || (activeMember && enabled.length <= 1);
  participationToggle.addEventListener('change', async () => {
    const next = participationToggle.checked
      ? agentIds.filter(a => a === id || enabled.includes(a))
      : enabled.filter(a => a !== id);
    if (!next.length) {
      participationToggle.checked = true;
      return;
    }
    participationToggle.disabled = true;
    const res = await saveRoomSettings({ enabledAgents: next });
    if (res?.ok) {
      openAgentRolePopover(id, anchor);
    } else {
      feedback.textContent = res?.error || '참여 설정을 변경하지 못했습니다.';
      feedback.hidden = false;
      participationToggle.checked = activeMember;
      participationToggle.disabled = isRunning || sending || (activeMember && enabled.length <= 1);
    }
  });
  const participationLabel = node('span', '', activeMember ? '이 세션에 참여' : '이 세션에서 제외됨');
  participationRow.append(participationToggle, participationLabel);

  const form = node('form', 'agent-role-form');
  const input = document.createElement('input');
  input.type = 'text';
  input.className = 'agent-role-input';
  input.maxLength = 160;
  input.placeholder = '예: 구현 · 백엔드';
  input.value = currentRole;
  input.disabled = isRunning || sending;
  input.setAttribute('aria-label', person.name + ' 세션 역할');

  const presets = node('div', 'role-presets');
  for (const preset of ROLE_PRESETS) {
    const chip = button('role-preset-chip' + (currentRole === preset ? ' is-selected' : ''), preset, () => {
      input.value = preset;
      input.focus();
    });
    chip.disabled = isRunning || sending;
    presets.append(chip);
  }

  const feedback = node('p', 'agent-role-feedback');
  feedback.hidden = true;

  const actions = node('div', 'agent-role-actions');
  const saveBtn = node('button', 'primary', '저장');
  saveBtn.type = 'submit';
  saveBtn.disabled = isRunning || sending;
  const clearBtn = button('quiet-button', '초기화', async () => {
    clearBtn.disabled = saveBtn.disabled = true;
    const res = await saveAgentRole(id, '');
    if (res?.ok) {
      pop.hidePopover?.();
    } else {
      feedback.textContent = res?.error || '역할을 초기화하지 못했습니다.';
      feedback.hidden = false;
      clearBtn.disabled = saveBtn.disabled = isRunning || sending;
    }
  });
  clearBtn.disabled = isRunning || sending || !currentRole;
  const coordBtn = button('quiet-button', isCoord ? '현재 진행자' : '진행자로 지정', async () => {
    if (!activeMember || isCoord) return;
    coordBtn.disabled = true;
    const res = await saveRoomSettings({ coordinator: id });
    if (res?.ok) {
      pop.hidePopover?.();
    } else {
      feedback.textContent = res?.error || '진행자를 변경하지 못했습니다.';
      feedback.hidden = false;
      coordBtn.disabled = isRunning || sending;
    }
  });
  coordBtn.disabled = isRunning || sending || !activeMember || isCoord;
  const openTeamBtn = button('quiet-button', '모델 설정', () => {
    pop.hidePopover?.();
    memberOpen.add(id);
    openTeamTab();
    renderMembers();
  });
  actions.append(saveBtn, clearBtn, coordBtn, openTeamBtn);

  form.addEventListener('submit', async event => {
    event.preventDefault();
    saveBtn.disabled = clearBtn.disabled = true;
    const res = await saveAgentRole(id, input.value);
    if (res?.ok) {
      pop.hidePopover?.();
    } else {
      feedback.textContent = res?.error || '역할을 저장하지 못했습니다.';
      feedback.hidden = false;
      saveBtn.disabled = clearBtn.disabled = isRunning || sending;
    }
  });

  form.append(input, presets, feedback, actions);
  pop.replaceChildren(head, hint, participationRow, form);
  if (typeof pop.showPopover === 'function') {
    const list = anchor.closest('ul, #empty-roster');
    roleOpener = () => (anchor.isConnected ? anchor : list.querySelector(`.${id} button, button.${id}`));
    pop.classList.toggle('is-beside', Boolean(anchor.closest('.team-popover')));
    pop.showPopover({ source: anchor });
    input.focus();
  } else {
    memberOpen.add(id);
    setInspectorOpen(true);
    setStudioTab('team');
  }
}

function renderEmptyRoster() {
  const host = $('empty-roster');
  if (!host) return;
  const show = Boolean(room && !room.demo && $('empty-state') && !$('empty-state').hidden);
  host.hidden = !show;
  if (!show) return;
  const coord = agentIds.includes(room.coordinator) ? room.coordinator : 'codex';
  const rows = agentIds.map(id => {
    const state = agentStatusKind(id);
    const role = agentRoleOf(id);
    const rowBtn = node('button', 'empty-roster-row' + (state === 'disabled' || state === 'unavailable' ? ' is-muted' : ''));
    rowBtn.type = 'button';
    const left = node('span', 'empty-roster-name');
    const dot = node('span', 'room-model-dot');
    dot.setAttribute('aria-hidden', 'true');
    rowBtn.classList.add(id);
    left.append(dot, node('strong', '', people[id].name));
    if (coord === id) left.append(node('span', 'empty-roster-coord', '진행자'));
    if (state === 'limit') left.append(node('span', 'room-model-state is-limit', '한도'));
    else if (state === 'rejoined') left.append(node('span', 'room-model-state is-rejoined', '복귀'));
    else if (state === 'disabled') left.append(node('span', 'room-model-state is-disabled', stateWords.disabled));
    else if (state === 'unavailable') left.append(node('span', 'room-model-state is-disabled', '미연결'));
    const right = node('span', 'empty-roster-role' + (role ? '' : ' is-unset'), role || (state === 'disabled' ? '참여 안 함' : '역할 지정하기'));
    rowBtn.append(left, right);
    rowBtn.addEventListener('click', () => openAgentRolePopover(id, rowBtn));
    return rowBtn;
  });
  host.replaceChildren(...rows);
}

const stateWords = { limit: '한도 도달', rejoined: '복귀', disabled: '제외', unavailable: '미연결' };
function renderRoomModels() {
  const bar = $('telemetry-bar');
  const list = $('room-models');
  const teamCount = $('team-count');
  const show = Boolean(room && !room.demo);
  bar.hidden = !show;
  $('room-coordinator-wrap').hidden = !show;
  $('open-team-panel').hidden = !show;
  if (!show) {
    if (teamCount) teamCount.hidden = true;
    renderEmptyRoster();
    return;
  }

  const enabled = enabledAgentIds();
  const coord = agentIds.includes(room.coordinator) ? room.coordinator : 'codex';
  const coordSelect = $('room-coordinator-select');
  for (const opt of coordSelect.options) {
    opt.disabled = !enabled.includes(opt.value) && opt.value !== coord;
  }
  if (coordSelect.value !== coord) coordSelect.value = coord;
  coordSelect.disabled = running() || sending;

  const roles = agentIds.map(id => agentRoleOf(id));
  const roleCount = roles.filter(Boolean).length;
  // 셋이 모두 참여하면 '팀'만 두고, 빠진 에이전트가 있을 때만 수를 붙입니다.
  statusText($('open-team-label'), enabled.length === agentIds.length ? '팀' : `팀 ${enabled.length}/${agentIds.length}`);
  if (teamCount) {
    teamCount.hidden = !roleCount && enabled.length === agentIds.length;
    statusText(teamCount, roleCount ? String(roleCount) : `${enabled.length}/${agentIds.length}`);
  }

  const models = agentIds.map(id => roomModel(id) || byId(links, id)?.defaultModel);
  const efforts = agentIds.map(id => selectedEffort(id));
  const contexts = agentIds.map(id => room.contexts?.[id] || null);
  const statuses = agentIds.map(id => agentStatusKind(id));
  const signature = JSON.stringify([models, efforts, contexts, roles, statuses, coord]);
  renderEmptyRoster();
  if (list.dataset.signature === signature) return;
  list.dataset.signature = signature;
  list.replaceChildren(...agentIds.map((id, index) => {
    const state = statuses[index];
    const roleText = roles[index];
    const item = node('li', 'room-model ' + id + (state === 'disabled' || state === 'unavailable' ? ' is-disabled' : ''));
    const btn = node('button', 'room-model-btn');
    btn.type = 'button';
    const value = models[index];
    const effort = efforts[index];
    const ctx = contextSummary(contexts[index]);
    const dot = node('span', 'room-model-dot');
    dot.setAttribute('aria-hidden', 'true');
    const name = node('span', 'room-model-name');
    name.append(node('strong', '', people[id].name));
    if (coord === id) name.append(node('small', '', '진행자'));
    if (stateWords[state]) name.append(node('small', 'room-model-state is-' + (state === 'limit' ? 'limit' : 'disabled'), stateWords[state]));
    const detail = [roleText, value?.id, effort].filter(Boolean).join(' · ') || '기본 설정';
    btn.append(dot, name, node('span', 'room-model-id', detail));
    if (ctx) {
      // 퍼센트 칩은 컨텍스트 사용률입니다. 화면 읽기 프로그램은 '컨텍스트 사용'을 함께 읽고, 마우스를 올리면 토큰 수가 보입니다.
      const badge = node('span', 'room-model-ctx is-' + ctx.level);
      badge.append(node('span', 'sr-only', '컨텍스트 사용 '), ctx.percent !== null ? `${Math.round(ctx.percent)}%` : formatTokens(contexts[index].limit));
      badge.title = '컨텍스트 사용률 · ' + ctx.title;
      btn.append(badge);
    }
    btn.title = detail;
    btn.addEventListener('click', () => openAgentRolePopover(id, btn));
    item.append(btn);
    return item;
  }));
}

// 설치하지 않은 에이전트는 문제가 아닙니다. 쓰려고 설치했는데 로그인이 풀렸거나 실행되지 않을 때만 알립니다.
const engineBroken = link => Boolean(link?.installed && (link.loggedIn === false || link.connectionIssue));
const engineReady = link => Boolean(link?.installed && link.loggedIn === true && !link.connectionIssue);

function engineNotice() {
  const broken = agentIds.filter(id => engineBroken(byId(links, id)));
  if (broken.length > 1) return `에이전트 ${broken.length}개 확인 필요`;
  if (broken.length) return people[broken[0]].name + ' ' + connectionLabel(broken[0]);
  if (links.length && !checking && !agentIds.some(id => engineReady(byId(links, id)))) return '에이전트 연결 필요';
  const soon = earliestBillingAlert();
  return soon ? `${soon.agentName} ${t('billing.ddayBanner', { days: soon.daysLeft })}` : '';
}

function renderEngineStrip() {
  for (const pill of document.querySelectorAll('#engine-dots .engine-pill')) {
    const link = byId(links, pill.dataset.engine);
    pill.classList.toggle('is-ok', engineReady(link));
    pill.classList.toggle('is-warn', engineBroken(link));
  }
  const notice = engineNotice();
  const label = [notice || t('sidebar.engines'), ...agentIds.map(id => people[id].name + ' ' + connectionLabel(id))].join(' · ');
  $('sidebar-engines').classList.toggle('is-warn', Boolean(notice));
  $('sidebar-engines').setAttribute('aria-label', label);
  $('sidebar-engines').title = label;
  statusText($('sidebar-engines-text'), notice || t('sidebar.engines'));
  renderCreateCoordinatorHealth();
  if (!room) renderWelcomeAgents();
}

// 창이 좁으면(panel-over) 패널은 대화 위의 서랍이고, 넓으면 대화 옆에 놓여 마지막 상태를 기억합니다.
const panelOver = () => document.body.classList.contains('panel-over');
const inspectorOpen = () => (panelOver() ? drawers.current() === 'inspector' : !document.body.classList.contains('inspector-collapsed'));

function syncInspectorToggle() {
  const btn = $('toggle-inspector');
  const open = inspectorOpen();
  btn.setAttribute('aria-expanded', String(open));
  btn.classList.toggle('is-active', open);
  btn.title = open ? '작업 패널 닫기' : '작업 패널 열기';
}

function setInspectorOpen(open) {
  if (panelOver()) {
    if (open) drawers.open('inspector');
    else drawers.close();
    return;
  }
  document.body.classList.toggle('inspector-collapsed', !open);
  try { localStorage.setItem(inspectorKey, open ? '1' : '0'); } catch {}
  syncInspectorToggle();
}

function openTeamTab() {
  setInspectorOpen(true);
  setStudioTab('team');
}

function togglePanel(panel) {
  if (panel && drawers.current() !== panel) drawers.open(panel);
  else drawers.close();
}

const studioTabs = [...document.querySelectorAll('.studio-tab')];

function setStudioTab(tab) {
  studioTab = tab;
  const onTab = studioTabs.includes(document.activeElement);
  for (const btn of studioTabs) {
    const active = btn.dataset.studioTab === tab;
    btn.classList.toggle('is-active', active);
    btn.setAttribute('aria-selected', String(active));
    btn.tabIndex = active ? 0 : -1;
    if (active && onTab) btn.focus();
  }
  $('studio-pane-team').hidden = tab !== 'team';
  $('studio-pane-tasks').hidden = tab !== 'tasks';
  $('studio-pane-history').hidden = tab !== 'history';
  $('studio-pane-code').hidden = tab !== 'code';
  if ($('studio-pane-preview')) $('studio-pane-preview').hidden = tab !== 'preview';
  if (tab === 'team') ensureClaudeModels();
  codeUi?.sync(tab);
  previewUi?.sync(tab);
}

const relativeAge = iso => formatRelativeAge(iso, t);
let permissionMenu;
let stopShownAt = 0;

let sidebarUi;
const collectProjects = () => sidebarUi?.collectProjects() || [];
const openCreateSession = opts => sidebarUi?.openCreateSession(opts);
const renderRooms = () => sidebarUi?.renderRooms();
const updateRoomSummary = summary => {
  sidebarUi?.updateRoomSummary(summary);
  if (room && summary.id === room.id) renderRoomState();
};
// 설정을 저장한 세션의 줄을 고칩니다. 상태와 시각처럼 설정이 바꾸지 않는 것은 그대로 둡니다.
function relistRoom({ id, name, workspace, coordinator = 'codex', ghAccount = '' }) {
  updateRoomSummary({ ...byId(rooms, id), id, name, workspace, coordinator, ghAccount, projectName: customProjectName(workspace) });
}
// 이름을 바꾼 프로젝트의 이름입니다. 바꾸지 않았으면 빈 글자이고 폴더 이름으로 보입니다.
function customProjectName(workspace) {
  const project = workspace && collectProjects().find(item => item.workspace === workspace);
  return project?.hasCustomName ? project.name : '';
}

// 620px 이하의 사용자 말풍선은 ⋯ 버튼을 쉬는 상태에서 숨기고, 말풍선을 누르거나 키보드 초점이 가면 보입니다(5차 A).
// 누른 말풍선에 is-revealed를 붙이고, 그 메시지 밖을 누르면 뗍니다. 버튼은 늘 탭 순서·화면 읽기 프로그램에 남습니다.
function revealUserActions(article) {
  for (const other of document.querySelectorAll('.message.user.is-revealed')) if (other !== article) other.classList.remove('is-revealed');
  article.classList.add('is-revealed');
}
document.addEventListener('click', event => {
  for (const article of document.querySelectorAll('.message.user.is-revealed')) {
    if (!article.contains(event.target)) article.classList.remove('is-revealed');
  }
});

// A provider checklist is informational. Its state never increments Quorum's completion count.
function renderAgentPlan(anchor, plan) {
  let box = anchor.parentElement.querySelector(':scope > .agent-checklist');
  if (!plan?.length) {
    box?.remove();
    return;
  }
  if (!box) {
    box = node('details', 'agent-checklist');
    box.append(node('summary'), node('ol'));
    anchor.after(box);
  }
  const signature = JSON.stringify(plan);
  if (box.dataset.signature === signature) return;
  box.dataset.signature = signature;
  const done = plan.filter(item => item.status === 'done').length;
  const active = plan.find(item => item.status === 'running');
  const summary = box.querySelector('summary');
  statusText(summary, '에이전트 세부 계획 · ' + done + '/' + plan.length + (active ? ' · ' + active.title : ''));
  const labels = { done: '완료', running: '진행 중', pending: '대기' };
  box.querySelector('ol').replaceChildren(...plan.map(item => {
    const line = node('li');
    line.append(createStatusIcon(item.status), node('span', '', item.title), node('small', '', labels[item.status] || '대기'));
    if (item.status === 'running') line.setAttribute('aria-current', 'step');
    return line;
  }));
}

function messageNode(item, enableActions = false) {
  if (item.author === 'system' && item.threadId) {
    const card = node('article','mail-receipt');
    const head = node('header','mail-receipt-head');
    head.append(node('strong','',item.direction), node('span','',item.status),
      node('time','message-time',dayKey(item.at) ? clock.format(new Date(item.at)) : ''),
      button('secondary','대화 보기',() => sessionMail.open(item.threadId)));
    const text = node('div','mail-receipt-text');
    renderMarkdown(text,item.text);
    card.append(head,text);
    return card;
  }
  if (item.author === 'system') return node('p', 'system-message' + (item.error ? ' error' : ''), item.text);
  const person = people[item.author] || people.user;
  const article = node('article', 'message ' + item.author + (item.steering ? ' is-steering' : ''));
  if (item.id) article.dataset.msgId = item.id;
  if (item.runId) article.dataset.runId = item.runId;
  const content = node('div', 'message-content');
  const head = node('header', 'message-head');
  const time = node('time', 'message-time', dayKey(item.at) ? clock.format(new Date(item.at)) : '');
  article.setAttribute('aria-label', [person.name, time.textContent].filter(Boolean).join(' '));
  time.dateTime = item.at;
  head.append(node('span', 'message-author', person.name));
  // 머리 줄에 늘 보이는 것은 이름·진행자 표시·시각입니다(4차 A). 도구 이름과 모델 칩은 renderFeed가 headMeta로
  // 바뀌었을 때만 보이고, 그 밖에는 화면 읽기 프로그램용 글(sr-only)과 이름의 title로 남깁니다.
  // 시각은 이름·진행자(과제 결과는 '과제 n/3'과 상태 배지) 뒤에 두어, 도구 칩이 있든 없든 시각 자리가 흔들리지 않게 합니다.
  if (item.coordinator && person.product) head.append(node('span', 'message-role', '진행자'));
  // 과제 결과 메시지는 이름 뒤에 '과제 1/3'을 둡니다(renderFeed가 채웁니다). 진행 중 과제 카드와 같은 자리입니다.
  if (item.taskId) {
    const order = node('span', 'message-role message-task-order');
    order.hidden = true;
    head.append(order);
  }
  // 상태 배지(답변 작성 중, 완료 · 15초)는 모든 폭에서 이름 묶음 바로 뒤, 시각 앞입니다(과제 카드: 이름 · 과제 n/3 · 배지 · N초째).
  const activity = node('span', 'message-activity');
  activity.hidden = true;
  head.append(activity, time);
  if (person.product) {
    head.append(node('span', 'message-product', person.product));
    const model = node('span', 'message-model');
    model.hidden = !item.model?.id;
    head.append(model);
  }
  // 사용자 메시지는 '컴퓨터 사용 요청', 코덱이 컴퓨터 사용으로 답하거나 과제를 한 메시지는 '컴퓨터 사용'입니다.
  if (item.computerUse) head.append(node('span', 'message-route', item.author === 'user' ? '컴퓨터 사용 요청' : '컴퓨터 사용'));
  if (item.steering) head.append(node('span', 'steering-badge', '실시간 개입'));

  if (enableActions) {
    // 넓은 화면에서는 메시지에 마우스를 올리거나 초점이 가면 버튼이 그대로 보입니다.
    // 620px 이하에서는 같은 버튼 묶음이 메시지당 버튼 하나(⋯) 뒤의 아래쪽 목록(popover)이 됩니다.
    const actions = node('div', 'message-actions');
    const sheetName = item.author === 'user' ? '내 메시지' : person.name + ' 메시지';
    actions.id = 'message-actions-' + (++messageActionSeq);
    actions.popover = 'auto';
    actions.setAttribute('role', 'group');
    actions.setAttribute('aria-label', sheetName + ' 동작');
    const closeActions = () => { if (actions.matches(':popover-open')) actions.hidePopover(); };
    const copyBtn = button('msg-action-btn', '복사', async () => {
      const text = article.querySelector('.message-body')?.dataset.copy || item.text || '';
      if (!text || !(await copyText(text))) return;
      copyBtn.textContent = '복사됨 ✓';
      setTimeout(closeActions, 900);
      setTimeout(() => { copyBtn.textContent = '복사'; }, 1400);
    });
    const quoteBtn = button('msg-action-btn', '인용', () => {
      const text = (article.querySelector('.message-body')?.dataset.copy || item.text || '').trim();
      if (!text) return;
      const firstLine = text.split('\n').find(l => l.trim()) || text;
      const snippetLine = firstLine.length > 140 ? firstLine.slice(0, 140) + '…' : firstLine;
      const draft = $('draft');
      const prefix = `> ${people[item.author]?.name || '메시지'}: ${snippetLine}\n\n`;
      draft.value = prefix + draft.value;
      if (room) keepDraft(draftScope(room.id, composerTaskId), draft.value);
      fitDraft(draft);
      closeActions();
      draft.focus();
      draft.setSelectionRange(draft.value.length, draft.value.length);
    });
    actions.append(node('p', 'message-actions-title', sheetName), copyBtn, quoteBtn);
    if (agentIds.includes(item.author)) {
      actions.append(button('msg-action-btn', '@' + person.name, () => {
        closeActions();
        mention(item.author);
      }));
      actions.append(button('msg-action-btn', '규칙 기억', async () => {
        closeActions();
        if (!room || room.demo) return;
        const rawText = (article.querySelector('.message-body')?.dataset.copy || item.text || '').trim();
        const firstLine = rawText.split('\n').map(l => l.trim()).find(Boolean) || rawText;
        const seed = firstLine.replace(/^[-*#>\s]+/u, '').slice(0, 140);
        const rule = window.prompt('이 프로젝트(.quorum/rules.md)에 영구 기억할 규칙을 확인·편집하세요:', seed);
        if (!rule || !rule.trim()) return;
        try {
          const out = await api(route(room.id) + '/rules', { rule: rule.trim() });
          if (out.room) room = out.room;
          render();
          showAppToast({
            kind: 'done',
            title: '프로젝트 규칙 저장됨',
            body: `${out.path || '.quorum/rules.md'}: ${out.rule || rule.trim()}`,
          });
        } catch (err) {
          composerError = err.message;
          renderComposer();
        }
      }));
    }
    // 작업 카드의 '스플릿 보기'·'이어서 지시'는 가장 최근 작업 카드에만 늘 보이고(.is-latest-task),
    // 이전 카드에서는 이 동작 묶음(넓은 화면은 마우스 올림·초점, 좁은 화면은 ⋯ 목록)에서 누릅니다.
    if (item.taskId) {
      actions.append(
        button('msg-action-btn task-pair', '스플릿 보기', () => { closeActions(); openTaskSplit(item.taskId); }),
        button('msg-action-btn task-pair', '이어서 지시', () => { closeActions(); selectTarget(item.taskId, true); }),
      );
    }
    const menu = node('button', 'message-menu-trigger');
    menu.type = 'button';
    menu.setAttribute('popovertarget', actions.id);
    menu.setAttribute('aria-label', sheetName + ' 동작 열기');
    menu.append(svgIcon('ellipsis'));
    head.append(menu, actions);
  }

  const body = node('div', 'message-body');
  // 글자를 고르는 중이면(선택 영역이 있으면) 동작 버튼을 띄우지 않습니다.
  if (enableActions && item.author === 'user') body.addEventListener('click', () => { if (!String(getSelection?.() || '')) revealUserActions(article); });
  content.append(head, body);
  article.append(avatar(item.author), content);
  if (item.taskId) {
    const task = taskById(item.taskId);
    // 메시지 안 글자 버튼은 공용 조용한 버튼(.quiet-button)입니다(5차 공용 값). .message-task는 자리만 정합니다.
    const link = button('message-task task-pair quiet-button', '스플릿 보기', () => openTaskSplit(item.taskId));
    if (task) {
      // 작업 라벨은 모든 폭에서 머리 줄 바로 아래 왼쪽 한 자리입니다(4차 A).
      const label = node('p', 'message-task-label', task.title);
      label.title = task.title;
      head.after(label);
      link.setAttribute('aria-label', task.title + ' 작업 대화 보기');
    }
    content.append(link, button('message-task task-pair quiet-button', '이어서 지시', () => selectTarget(item.taskId, true)));
  }
  return article;
}

function assignedName(task) {
  return people[task.agent]?.name || '담당자 미지정';
}

function dayKey(at) {
  if (at == null || at === '') return '';
  const d = new Date(at);
  return Number.isFinite(d.getTime()) ? `${d.getFullYear()}-${d.getMonth()}-${d.getDate()}` : '';
}

// 실패 종류(entry.failure.kind)별 한 줄 원인과 다음 행동입니다. 기존 오류 본문은 그대로 두고 아래에 덧붙입니다.
// retry: 다시 시도 버튼이 보일 때의 안내, rest: 버튼이 없을 때의 안내입니다.
const failureNotes = {
  timeout: { label: '제한 시간 초과', retry: '다시 시도하면 같은 세션에서 이어서 진행합니다.', rest: '' },
  quota: { label: '사용 한도 도달', retry: '연결 · 사용량에서 한도가 풀리는 시각을 확인한 뒤 다시 시도하세요.', rest: '연결 · 사용량에서 한도가 풀리는 시각을 확인하세요.' },
  approval: { label: '승인 확인 필요', retry: '필요한 도구·앱 권한을 확인한 뒤 다시 시도하세요.', rest: '필요한 도구·앱 권한을 확인하세요.' },
  permission: { label: '실행 권한 필요', retry: '실행 환경에서 담당자의 권한을 확인하세요.' },
  external: { label: '외부 조건 확인', retry: '직전 보고에서 필요한 조치를 확인한 뒤 남은 단계를 이어가세요.' },
  project: { label: '프로젝트 점검 필요', retry: '실행 환경에서 필수 항목과 자동 재개 가능 여부를 확인하세요.' },
  blocked: { label: '작업 보류', retry: '보류된 조건을 해결한 뒤 다시 실행하세요.' },
  conflict: { label: '변경 충돌', retry: '작업 폴더에서 충돌을 정리한 뒤 다시 시도하세요.' },
  plan: { label: '계획 오류', retry: '계획을 다시 생성하거나 담당자를 지정해 요청을 구체화하세요.' },
  connection: { label: '연결 문제', retry: '연결 · 사용량에서 CLI 상태를 확인한 뒤 다시 시도하세요.', rest: '연결 · 사용량에서 CLI 상태를 확인하세요.' },
  session: {
    label: '세션 문제',
    retry: '팀 탭에서 이 참여자의 세션 초기화를 누른 뒤 다시 시도하세요.', rest: '팀 탭에서 이 참여자의 세션 초기화를 누른 뒤 메시지를 다시 보내세요.',
    taskRetry: '이 작업의 세션 초기화를 누른 뒤 다시 시도하세요.', taskRest: '이 작업의 세션 초기화를 누른 뒤 다시 지시하세요.',
  },
  empty: { label: '빈 응답', retry: '다시 시도하면 같은 요청을 다시 보냅니다.', rest: '' },
  stopped: { label: '중단됨', retry: '필요하면 같은 요청으로 다시 시도하세요.', rest: '' },
  input: { label: '첨부 확인 필요', retry: '', rest: '' },
  unknown: { label: '실행 실패', retry: '실행 기록에서 마지막 오류를 확인한 뒤 다시 시도하세요.', rest: '실행 기록에서 마지막 오류를 확인하세요.' },
};
let messageRetrying = false;

// 실행 중 권한 요청(quorum_request_permission)과 막힌 이유(task.blockedReason)를 사람이 읽는 말로 바꿉니다.
const capabilityLabels = { testShell: '테스트 명령 실행', fullAccess: '전체 권한', computerUse: '컴퓨터 사용', userAction: '직접 할 일' };
const capabilitySettings = { testShell: { allowTestShell: true }, fullAccess: { fullAccess: true }, computerUse: { computerUse: true } };
const blockedReasonText = { permission: '실행 권한 필요', external: '외부 조건 확인 필요', project: '프로젝트 점검 필요', tool: '도구 실행 실패', conflict: '다른 변경과 충돌', other: '추가 확인 필요' };
// 보류 상태는 작업 카드·대화 메시지·상태 보드 모두 '보류'로 부릅니다. need는 작업에 남은 필요한 권한(blockedNeed)입니다.
function blockedReasonLine(item, need = item.blockedNeed) {
  if (item.waitingFor) return item.waitingFor;
  const capability = item.blockedReason === 'permission' && need !== 'userAction' && capabilityLabels[need];
  return '보류 · ' + (capability ? capability + ' 권한 필요' : blockedReasonText[item.blockedReason] || '추가 확인 필요');
}
// 응답은 왔지만 작업이 보류된 메시지입니다. 실패 안내 대신 보류 이유와 복구 버튼을 보입니다.
const heldEntry = entry => Boolean(entry && !entry.pending && !entry.failure && entry.taskStatus === 'blocked' && blockedReasonText[entry.blockedReason]);
function canEnableRetry(task) {
  if (window.quorumNativeClassic && (task?.blockedNeed === 'computerUse' || task?.canRetryHost)) return false;
  return Boolean(task?.status === 'blocked' && (task.blockedReason === 'permission' || task.blockedReason === 'tool') && capabilitySettings[task.blockedNeed] && room && !room.demo && room.workspace);
}
// 필요한 설정이 이미 켜져 있으면(다른 작업에서 켠 경우) 버튼은 '다시 실행'만 말합니다.
const settingOn = task => Object.keys(capabilitySettings[task.blockedNeed] || {}).every(key => room?.[key] === true);
// filled가 false면 테두리 버튼입니다. 한 화면에 채움 버튼은 가장 최근 보류 하나에만 둡니다.
function enableRetryButton(task, klass, filled = true) {
  const label = capabilityLabels[task.blockedNeed];
  const enable = button('primary ' + klass + (filled ? '' : ' is-outline'), settingOn(task) ? '다시 실행' : label + ' 켜고 다시 실행', () => enableAndRetry(task));
  enable.disabled = Boolean(enablingTaskId) || running() || sending;
  return enable;
}
let enablingTaskId = '';
async function enableAndRetry(task) {
  const patch = capabilitySettings[task.blockedNeed];
  if (!patch || enablingTaskId || running() || sending) return;
  const id = room.id;
  enablingTaskId = task.id;
  render();
  try {
    const saved = await saveRoomSettings(patch);
    if (!saved.ok || room?.id !== id) return;
    await api(route(id) + '/retry-task', { taskId: task.id });
  } catch (error) {
    composerError = error.message;
    renderComposer();
  } finally {
    enablingTaskId = '';
    render();
  }
}

function canRetryEntry(entry, index, lastUserIndex, feedTaskId) {
  if (entry.pending || entry.failure?.retryable !== true || !agentIds.includes(entry.author) || index < lastUserIndex) return false;
  if (window.quorumNativeClassic && entry.runId && entry.runId !== room.run?.id) return false;
  const taskId = feedTaskId || entry.taskId;
  if (!taskId) return true;
  const task = taskById(taskId);
  return Boolean(task && retryable.has(task.status) && (room.demo || room.workspace));
}

// 실패 표시 아이콘(원 안 느낌표, 14px)입니다(5차 A). 실패 종류 글자는 --ink로 두어 대비를 지키고, 빨간색은 이 아이콘과
// 상자 배경이 맡습니다. 색을 구분하지 못해도 모양으로 실패를 읽고, 화면 읽기 프로그램은 앞의 '실패:' 글을 읽습니다.
const SVG_NS = 'http://www.w3.org/2000/svg';
function failureIcon() {
  const svg = document.createElementNS(SVG_NS, 'svg');
  const part = (tag, attrs) => {
    const el = document.createElementNS(SVG_NS, tag);
    for (const [key, value] of Object.entries(attrs)) el.setAttribute(key, value);
    svg.append(el);
  };
  for (const [key, value] of Object.entries({ class: 'message-failure-icon', viewBox: '0 0 16 16', fill: 'none', 'aria-hidden': 'true', focusable: 'false' })) svg.setAttribute(key, value);
  part('circle', { cx: '8', cy: '8', r: '6.25', stroke: 'currentColor', 'stroke-width': '1.5' });
  part('path', { d: 'M8 4.75v3.6', stroke: 'currentColor', 'stroke-width': '1.6', 'stroke-linecap': 'round' });
  part('circle', { cx: '8', cy: '11.1', r: '0.95', fill: 'currentColor' });
  return svg;
}

// 실패 안내 상자는 메시지마다 하나입니다. 오류·중단 문구(notice)를 본문 대신 상자 첫 줄에 두고,
// 사용자가 멈춘 응답(interrupted, 오류 아님)은 빨간색 대신 중립 색(.is-stopped)으로 보입니다.
// 보류된 작업의 메시지: '보류 이유' 한 줄과, 그 작업의 마지막 메시지이고 권한 때문이면 작업 카드와 같은 복구 버튼을 둡니다.
function renderHeld(item, entry, latest, feedTaskId, filled = true) {
  let box = item.querySelector('.message-held');
  if (!heldEntry(entry)) {
    if (box) box.hidden = true;
    return;
  }
  if (!box) {
    box = node('div', 'message-held');
    box.append(node('p', 'message-held-line'), node('div', 'message-held-actions'));
    item.querySelector('.message-body').after(box);
  }
  box.hidden = false;
  const task = taskById(entry.taskId || feedTaskId);
  statusText(box.querySelector('.message-held-line'), blockedReasonLine(entry, entry.blockedNeed || task?.blockedNeed));
  const actions = box.querySelector('.message-held-actions');
  const hostRetry = task?.canRetryHost === true && preflight.available();
  const show = latest && (hostRetry || canEnableRetry(task));
  // 다시 실행해 작업이 보류가 아니게 되면(canEnableRetry가 거짓) 이 메시지에는 이유 줄만 남고 복구 버튼은 사라집니다.
  const key = show ? [task.id, task.blockedNeed, hostRetry, enablingTaskId, running(), sending, settingOn(task), filled].join() : '';
  if (actions.dataset.key !== key) {
    actions.dataset.key = key;
    actions.replaceChildren();
    if (show) actions.append(hostRetry
      ? button('secondary message-environment', '호스트 실행 검토', () => preflight.open(task.id))
      : enableRetryButton(task, 'message-enable-retry', filled));
  }
  actions.hidden = !show;
}

function renderFailure(item, entry, retryOpen, feedTaskId, notice = '', guide) {
  const note = !entry.pending && !heldEntry(entry) && failureNotes[failureKind(entry)];
  let box = item.querySelector('.message-failure');
  if (!note) {
    if (box) box.hidden = true;
    return;
  }
  if (!box) {
    box = node('div', 'message-failure');
    const line = node('p', 'message-failure-line');
    line.append(failureIcon(), node('span', 'sr-only message-failure-sr', '실패: '), node('span', 'message-failure-kind'), node('span', 'message-failure-notice'), node('span', 'message-failure-text'));
    const error = node('p', 'form-error message-failure-error');
    error.setAttribute('role', 'alert');
    const retryButton = button('secondary message-retry', '다시 시도', () => {
      const taskId = feedTaskId || entry.taskId;
      if (taskId) retryActiveTask(taskId, error);
      else retryFailedMessage(entry.id, error);
    });
    const actions = node('div', 'message-failure-controls');
    actions.append(button('secondary message-environment', '실행 환경 확인',
      () => preflight.open(feedTaskId || entry.taskId)), retryButton);
    box.append(line, actions, error);
    item.querySelector('.message-body').after(box);
  }
  box.hidden = false;
  const blocked = isBlockedFailure(entry);
  box.classList.toggle('is-held', blocked);
  statusText(box.querySelector('.message-failure-sr'), blocked ? '보류 ' : '실패 ');
  box.classList.toggle('is-stopped', entry.interrupted === true && entry.error !== true);
  const noticeEl = box.querySelector('.message-failure-notice');
  const detail = guide?.cause ? guide.cause + ' (' + guide.code + ')' : notice;
  statusText(noticeEl, detail);
  noticeEl.title = detail !== notice ? notice : '';
  noticeEl.hidden = !detail;
  const inTask = Boolean(feedTaskId || entry.taskId);
  const action = guide?.action ?? (retryOpen ? (inTask && note.taskRetry) || note.retry : (inTask && note.taskRest) || note.rest);
  statusText(box.querySelector('.message-failure-kind'), guide?.label || note.label);
  const text = box.querySelector('.message-failure-text');
  statusText(text, action);
  text.hidden = !action;
  const retryButton = box.querySelector('.message-retry');
  retryButton.hidden = !retryOpen;
  retryButton.disabled = running() || sending || awaitingRun() || taskRetrying || messageRetrying;
  const hostTask = taskById(feedTaskId || entry.taskId)?.canRetryHost;
  const environment = box.querySelector('.message-environment');
  environment.hidden = !retryOpen || !preflight.available() || !(blocked || hostTask || guide?.cause);
  environment.disabled = retryButton.disabled;
  statusText(environment, hostTask ? '호스트 실행 검토' : '실행 환경 확인');
  box.querySelector('.message-failure-controls').hidden = !retryOpen;
}

// 답변 대기 중인 가장 최근 질문 메시지에서만 빠른 답변 후보를 보여 줍니다.
function activeQuestionId(feedTaskId) {
  if (feedTaskId || !room?.run?.awaitingReply || running()) return undefined;
  return room.messages.findLast(item => Array.isArray(item.questions) && item.questions.length)?.id;
}

function fillAnswer(question, answer) {
  if (!room || running() || sending) return;
  if (composerTaskId) selectTarget('');
  const input = $('draft');
  const prefix = question + ' → ';
  const line = prefix + answer;
  const lines = input.value ? input.value.split('\n') : [];
  let index = lines.findIndex(value => value.startsWith(prefix));
  if (index < 0) index = lines.length && !lines.at(-1).trim() ? lines.length - 1 : lines.length;
  lines[index] = line;
  input.value = lines.join('\n');
  keepDraft(draftScope(room.id, composerTaskId), input.value);
  fitDraft(input);
  clearContinuation();
  togglePanel(null);
  const end = lines.slice(0, index + 1).join('\n').length;
  input.focus();
  input.setSelectionRange(end, end);
}

async function retryFailedMessage(messageId, errorEl) {
  if (!room || messageRetrying || running() || sending || awaitingRun()) return;
  const roomId = room.id;
  messageRetrying = true;
  errorEl.textContent = '';
  render();
  try {
    const { runId } = await api(route(roomId) + '/retry-message', { messageId });
    if (room?.id === roomId && room.run?.id !== runId) acceptedRun = { id: runId, roomId, at: new Date().toISOString() };
  } catch (error) {
    errorEl.textContent = error.message;
  } finally {
    messageRetrying = false;
    if (room?.id === roomId) render();
  }
}

// 사용자가 직접 펼치거나 접은 참여자 의견 묶음입니다(실행 id → 펼침 여부). 이 화면 세션에서만 기억하고 저장하지 않습니다.
const opinionOpen = new Map();

function opinionGroupNode(runId) {
  const group = document.createElement('details');
  group.className = 'message-opinions';
  group.dataset.run = runId;
  const summary = node('summary', 'message-opinions-summary');
  const preview = node('span', 'message-opinions-preview');
  preview.hidden = true;
  summary.append(node('span', 'message-opinions-label'), preview);
  group.append(summary, node('div', 'message-opinions-list'));
  // 화면이 바꾼 상태(data-want)와 다를 때만 사용자가 직접 연 것으로 보고 기억합니다.
  group.addEventListener('toggle', () => {
    if (group.open === (group.dataset.want === 'open')) return;
    group.dataset.want = group.open ? 'open' : 'closed';
    opinionOpen.set(runId, group.open);
  });
  return group;
}

// 사용자가 펼친 '이전 시도' 묶음입니다(묶음 key → 펼침 여부). 기본은 접힘이고, 이 화면 세션에서만 기억하고 저장하지 않습니다.
const retriesOpen = new Map();

function retriesNode(key) {
  const group = document.createElement('details');
  group.className = 'message-retries';
  group.dataset.key = key;
  group.open = retriesOpen.get(key) === true;
  group.append(node('summary', 'message-retries-summary disclosure'), node('div', 'message-retries-list'));
  group.addEventListener('toggle', () => retriesOpen.set(key, group.open));
  return group;
}

function setOpinionOpen(group, open) {
  group.dataset.want = open ? 'open' : 'closed';
  if (group.open !== open) group.open = open;
}

// 메시지로 이동합니다. 접힌 참여자 의견 묶음 안에 있으면 먼저 펼칩니다(펼친 상태는 이 화면에서 유지합니다).
function revealMessage(container, id) {
  const item = id && container.querySelector('[data-id="' + CSS.escape(id) + '"]');
  if (!item) return false;
  const group = item.closest('.message-opinions');
  if (group && !group.open) {
    opinionOpen.set(group.dataset.run, true);
    setOpinionOpen(group, true);
  }
  const retries = item.closest('.message-retries');
  if (retries && !retries.open) {
    retriesOpen.set(retries.dataset.key, true);
    retries.open = true;
  }
  if (!item.hasAttribute('tabindex')) item.tabIndex = -1;
  item.focus({ preventScroll: true });
  item.scrollIntoView({ block: 'start', inline: 'nearest' });
  return true;
}

// 화면 맨 위에 걸친 최상위 요소와 그 위치입니다. 의견 묶음이 접힐 때 읽던 자리를 지키는 데 씁니다.
function feedAnchor(element, scroll) {
  const top = scroll.getBoundingClientRect().top;
  for (const child of element.children) {
    const rect = child.getBoundingClientRect();
    if (rect.height && rect.bottom > top) return { node: child, offset: rect.top - top };
  }
  return null;
}

// 첨부나 도구 기록이 뒤늦게 도착해도 기존 본문·초점·펼침 상태는 옮기지 않습니다.
const messageOrder = ['message-body', 'quorum-card', 'message-attachments', 'message-trace', 'message-reviewers', 'message-questions', 'message-task'];
function messagePart(item, tag, klass, needed) {
  const existing = item.querySelector('.' + klass);
  if (existing || !needed) return existing;
  const part = node(tag, klass);
  const content = item.querySelector('.message-content');
  const after = messageOrder.slice(messageOrder.indexOf(klass) + 1);
  content.insertBefore(part, content.querySelector('.' + after.join(', .')));
  return part;
}

// 전체 갱신과 실시간 갱신에서 본문·진행 배지·도구 기록을 같은 규칙으로 그립니다.
function renderMessageContent(item, entry, body) {
  const signal = room?.run?.progress?.[entry.author];
  const activity = entry.pending && running() && signal?.messageId === entry.id ? activityFor(entry.author, entry.taskId) : undefined;
  const activityBadge = item.querySelector('.message-activity');
  // 끝난 과제의 결과 메시지는 '과제 1/3'과 '완료 · 15초'를 남겨 상태 상자의 완료 줄과 이어지게 합니다(저장된 값으로만 셉니다).
  const result = !activity && !entry.pending && entry.taskId ? taskResultBadge(entry) : null;
  activityBadge.hidden = !activity && !result;
  statusText(activityBadge, activity?.label || result?.badge || '');
  activityBadge.classList.toggle('is-idle', Boolean(result));
  // 끝난 상태는 글자 말고 모양으로도 나눕니다(완료 체크, 실패 × 위험 색, 중단 네모). styles.css [data-state].
  if (result) activityBadge.dataset.state = result.state;
  else delete activityBadge.dataset.state;
  const taskOrder = item.querySelector('.message-task-order');
  if (taskOrder) {
    statusText(taskOrder, result?.order || '');
    taskOrder.hidden = !result?.order;
  }
  // 실패한 응답은 받은 내용만 본문에 두고, 오류·중단 문구는 실패 안내 상자 안에 한 번만 보입니다.
  const failure = !entry.pending && !heldEntry(entry) && failureNotes[failureKind(entry)] ? splitFailureText(entry) : null;
  const notice = failure?.notice || '';
  const text = notice ? failure.body : entry.text || (entry.pending && !activity ? '답변을 준비하고 있어요…' : '');
  body.hidden = !text;
  const imageRun = agentIds.includes(entry.author) && !entry.pending && entry.runId && text.includes('[') ? entry.runId : '';
  const imagePhase = imageRun && running() && room.run?.id === imageRun ? 'live' : 'saved';
  if (body.dataset.text !== text || body.dataset.imageRun !== imageRun || body.dataset.imagePhase !== imagePhase) {
    body.dataset.imagePhase = imagePhase;
    renderMarkdown(body, text, imageRun ? { roomId: room.id, runId: imageRun, open: composerExtras.openImageModal } : null);
    body.dataset.imageRun = imageRun;
    body.dataset.text = text;
  }
  body.dataset.copy = entry.text || '';
  if (entry.agentPlan) renderAgentPlan(body, entry.agentPlan);
  body.classList.toggle('error', Boolean(entry.error) && !notice && result?.state !== 'blocked' && result?.state !== 'unverified');
  body.classList.toggle('pending', Boolean(entry.pending));
  const traceListData = Array.isArray(entry.trace) ? entry.trace : [];
  const traceEl = messagePart(item, 'details', 'message-trace', traceListData.length);
  if (traceEl) {
    if (!traceEl.firstChild) traceEl.append(node('summary', 'message-trace-summary disclosure'), node('ul', 'trace-list'));
    const traceKey = JSON.stringify(traceListData);
    if (traceEl.dataset.list !== traceKey) {
      traceEl.dataset.list = traceKey;
      traceEl.hidden = !traceListData.length;
      const summary = traceEl.querySelector('.message-trace-summary');
      const listEl = traceEl.querySelector('.trace-list');
      if (summary) statusText(summary, `도구 실행 타임라인 · ${traceListData.length}단계`);
      if (listEl) {
        listEl.replaceChildren(...traceListData.map(ev => {
          const li = node('li', 'trace-item');
          const dot = node('span', 'trace-dot');
          dot.setAttribute('aria-hidden', 'true');
          const label = node('span', 'trace-label', ev.label || '');
          li.append(dot, label);
          if (ev.detail) {
            const detail = node('span', 'trace-detail', ev.detail);
            detail.title = ev.detail;
            li.append(detail);
          }
          return li;
        }));
      }
    }
  }
  return notice;
}

function renderOpinionPreview(previewEl, entries, unit) {
  const preview = opinionPreview(entries, unit, author => people[author]?.name);
  statusText(previewEl, preview);
  previewEl.hidden = !preview;
}

// room 이벤트는 새 객체를 주고, room-delta만 기존 메시지의 글·기록과 진행 상태를 바꿉니다.
// 화면별로 쓰는 중인 답변과 해당 의견 묶음만 기억합니다. 이전 방의 기록을 붙들지 않습니다.
const liveFeeds = new WeakMap();
function patchLiveFeed(element, scroll, taskId) {
  const feed = liveFeeds.get(room)?.get(element);
  if (!feed || feed.taskId !== taskId || !running()) return false;
  if (feed.pending.some(({ item, entry }) => !entry.pending || !element.contains(item))) return false;
  const tail = scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 80;
  for (const { item, entry, body } of feed.pending) renderMessageContent(item, entry, body);
  for (const { previewEl, unit } of feed.previews) renderOpinionPreview(previewEl, feed.entries, unit);
  if (tail) scroll.scrollTop = scroll.scrollHeight;
  return true;
}

// 방 전체를 다시 받아도 끝난 일반 메시지는 본문과 표시 조건이 같으면 DOM을 건드리지 않습니다.
// 본문은 긴 문자열을 복제하지 않고 비교합니다. 실행·권한·과제·Git 상태에 따라 달라지는 행은 매번 확인합니다.
const renderedMessages = new WeakMap();
function settledMessageKey(entry, latest, showMeta) {
  if (entry.author === 'system' || entry.pending || entry.taskId || entry.failure || heldEntry(entry)
      || entry.quorum || entry.questions?.length || entry.reviewedBy?.length || entry.attachments?.length || entry.agentPlan) return;
  const liveImages = entry.runId && room.run?.id === entry.runId && running();
  return JSON.stringify([latest, showMeta, entry.model, entry.error, entry.trace, liveImages]);
}

function renderFeed(element, entries, scroll, force = false, latestId, showDates = false, feedTaskId) {
  const tail = force || scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 80;
  const cached = new Map([...element.querySelectorAll(':scope > [data-id], :scope > .message-opinions > .message-opinions-list > [data-id], :scope > .message-retries > .message-retries-list > [data-id]')]
    .map(child => [child.dataset.id, child]));
  const cachedGroups = new Map([...element.querySelectorAll(':scope > .message-opinions')].map(group => [group.dataset.run, group]));
  const cachedRetries = new Map([...element.querySelectorAll(':scope > .message-retries')].map(group => [group.dataset.key, group]));
  // 펼친 의견 묶음이 있으면 바꾸기 전에 읽던 자리를 기억해 둡니다(묶음이 접혀도 화면이 튀지 않게).
  const anchor = !tail && element.querySelector(':scope > .message-opinions[open]') ? feedAnchor(element, scroll) : null;
  const keep = new Set();
  const keepDividers = new Set();
  const keepGroups = new Set();
  const items = [];
  const pending = [];
  const previews = [];
  const lastUserIndex = entries.findLastIndex(item => item.author === 'user');
  const questionTarget = activeQuestionId(feedTaskId);
  const answering = sending || running() || awaitingRun();
  // 그릴 순서를 정합니다. 공용 채팅은 같은 실행의 참여자 의견을 진행자 결론 앞의 묶음으로 모으고,
  // 하위 작업 대화(feedTaskId)는 접지 않습니다. 이미 제자리에 있는 요소는 옮기지 않습니다.
  const layout = feedTaskId
    ? { units: entries.map((_, index) => ({ kind: 'entry', index })) }
    : opinionGroups(entries, running() ? { activeRunId: room?.run?.id, activeLineageId: room?.run?.lineageId } : {});
  // 공용 채팅에서 이미 다시 시도한 실패는 '이전 시도 N건 실패' 한 줄로 접습니다(의견 묶음에 든 메시지는 그대로 둡니다).
  const retry = feedTaskId ? null : retryGroups(entries, { skip: layout.groupOf });
  const units = feedTaskId ? layout.units : withRetryGroups(layout.units, retry);
  // 도구 이름·모델 칩은 그 에이전트의 바로 앞 메시지와 달라졌을 때만 보입니다. 접는 묶음에 든 메시지는 묶음 밖의 앞 메시지로 세지 않습니다.
  const grouped = new Set([...(layout.groupOf?.keys() || []), ...(retry?.groupOf.keys() || [])]);
  const metaShown = headMeta(entries, { grouped });
  // 작업 카드의 스플릿 보기·이어서 지시는 가장 최근 작업 카드에만 늘 보입니다.
  const latestTaskIndex = feedTaskId ? -1 : entries.findLastIndex(entry => entry.taskId && entry.author !== 'system');
  // 복구 버튼이 있는 보류 메시지 중 가장 최근 것만 채움 버튼이고, 그 앞의 보류 메시지는 테두리 버튼입니다.
  const latestHeldId = entries.findLast(entry => agentIds.includes(entry.author) && heldEntry(entry) && canEnableRetry(taskById(entry.taskId || feedTaskId)))?.id;
  // 보류 메시지마다 전체 기록을 거슬러 올라가지 않고 과제별 마지막 응답을 한 번만 찾습니다.
  const { byEntry } = failureGuides(entries, room.run);
  const latestReplies = new Map();
  entries.forEach((entry, index) => {
    const taskId = entry.taskId || feedTaskId;
    if (taskId && agentIds.includes(entry.author)) latestReplies.set(taskId, index);
  });
  // 바로 위에 의견 묶음이 붙은 결론입니다. 묶음 줄에 이름이 나오므로 결론 아래 '의견을 보탠 참여자' 줄은 숨깁니다.
  const groupedConclusions = new Set(layout.units.filter(unit => unit.kind === 'group' && unit.conclusion >= 0).map(unit => unit.conclusion));
  for (const [entryIndex, entry] of entries.entries()) {
    keep.add(entry.id);
    let item = cached.get(entry.id);
    const previous = renderedMessages.get(item);
    // 같은 ID라도 다른 방·과제의 버튼과 링크를 물려받지 않습니다.
    const frame = JSON.stringify([room.id, feedTaskId, showDates, entry.author, entry.taskId, entry.at,
      entry.runId, entry.coordinator, entry.steering, entry.computerUse]);
    if (item && previous?.frame !== frame) {
      item.remove();
      item = null;
    }
    if (!item) {
      item = messageNode(entry, showDates);
      item.dataset.id = entry.id;
    }
    items[entryIndex] = item;
    const latest = entry.id === latestId;
    const showMeta = metaShown[entryIndex];
    const key = settledMessageKey(entry, latest, showMeta);
    if (key && previous?.frame === frame && previous.key === key && previous.text === entry.text) continue;
    renderedMessages.set(item, { frame, key, text: entry.text });
    const body = item.querySelector('.message-body');
    if (!body) continue;
    let label = item.querySelector('.message-latest');
    if (latest && !label) {
      label = node('span', 'message-latest', '마지막 메시지');
      item.querySelector('.message-head').append(label);
    } else if (!latest) label?.remove();
    item.classList.toggle('latest-message', latest);
    item.classList.toggle('is-latest-task', entryIndex === latestTaskIndex);
    const product = item.querySelector('.message-product');
    if (product) product.classList.toggle('sr-only', !showMeta);
    const model = item.querySelector('.message-model');
    if (model) {
      model.hidden = !entry.model?.id;
      // 칩에는 모델 이름만 둡니다. 출처(응답 기록·선택 모델 등)는 칩의 title과 이름의 title로 봅니다.
      if (!model.hidden) {
        statusText(model, entry.model.id);
        model.title = entry.model.label || modelText(entry.model);
      }
      model.classList.toggle('sr-only', !showMeta);
    }
    const author = item.querySelector('.message-author');
    if (author && people[entry.author]?.product) {
      author.title = [people[entry.author]?.product, entry.model?.id ? modelText(entry.model) : ''].filter(Boolean).join(' · ');
    }
    const notice = renderMessageContent(item, entry, body);
    if (entry.pending) pending.push({ item, entry, body });
    renderFailure(item, entry, canRetryEntry(entry, entryIndex, lastUserIndex, feedTaskId), feedTaskId, notice, byEntry.get(entry));
    const heldTask = entry.taskId || feedTaskId;
    renderHeld(item, entry, latestReplies.get(heldTask) === entryIndex, feedTaskId, entry.id === latestHeldId);
    const quorumEl = messagePart(item, 'section', 'quorum-card', !entry.pending && entry.quorum);
    if (quorumEl) {
      quorumUi.renderVerdictCard(quorumEl, entry, { room, gitInfo, isBusy: running() || sending });
    }
    const attachmentsEl = messagePart(item, 'div', 'message-attachments', entry.attachments?.length);
    if (attachmentsEl) {
      const attachList = Array.isArray(entry.attachments) ? entry.attachments : [];
      const attachKey = JSON.stringify(attachList);
      if (attachmentsEl.dataset.list !== attachKey) {
        attachmentsEl.dataset.list = attachKey;
        attachmentsEl.hidden = !attachList.length;
        attachmentsEl.replaceChildren(...composerExtras.messageAttachmentNodes(attachList));
      }
    }
    const names = Array.isArray(entry.reviewedBy) ? entry.reviewedBy.map(id => people[id]?.name).filter(Boolean) : [];
    const showReviewers = names.length > 0 && !groupedConclusions.has(entryIndex);
    const reviewers = messagePart(item, 'p', 'message-reviewers', showReviewers);
    if (reviewers) {
      reviewers.hidden = !showReviewers;
      statusText(reviewers, showReviewers ? '의견을 보탠 참여자 · ' + names.join(', ') : '');
    }
    const list = Array.isArray(entry.questions) ? entry.questions : [];
    const questions = messagePart(item, 'div', 'message-questions', list.length);
    if (!questions) continue;
    const choices = entry.id === questionTarget && Array.isArray(entry.questionOptions)
      ? list.map((_, index) => (Array.isArray(entry.questionOptions[index]) ? entry.questionOptions[index] : []).filter(option => typeof option === 'string' && option))
      : [];
    const questionKey = JSON.stringify([list, choices]);
    if (questions.dataset.list !== questionKey) {
      questions.dataset.list = questionKey;
      questions.hidden = !list.length;
      const focused = questions.contains(document.activeElement) ? document.activeElement.dataset.choice : '';
      const options = node('ol');
      options.append(...list.map((text, index) => {
        if (!choices[index]?.length) return node('li', '', text);
        const li = node('li', 'question-item');
        const group = node('div', 'question-options');
        group.setAttribute('role', 'group');
        group.setAttribute('aria-label', '빠른 답변 후보');
        group.append(...choices[index].map((option, choiceIndex) => {
          const pick = button('question-option', option, () => fillAnswer(text, option));
          pick.dataset.choice = index + ':' + choiceIndex;
          return pick;
        }));
        li.append(node('span', 'question-text', text), group);
        return li;
      }));
      if (list.length) {
        questions.replaceChildren(node('strong', '', '확인할 내용'), options);
        if (choices.some(item => item.length)) questions.append(node('p', 'question-hint', '후보를 누르면 입력창에 답이 채워집니다. 확인한 뒤 보내세요.'));
      } else questions.replaceChildren();
      if (focused) questions.querySelector('[data-choice="' + CSS.escape(focused) + '"]')?.focus();
    }
    for (const pick of questions.querySelectorAll('.question-option')) pick.disabled = answering;
  }

  const dividerPool = new Map();
  for (const divider of element.querySelectorAll('.feed-day-divider')) {
    if (!dividerPool.has(divider.dataset.day)) dividerPool.set(divider.dataset.day, []);
    dividerPool.get(divider.dataset.day).push(divider);
  }
  const place = (parent, child, previous) => {
    const expected = previous ? previous.nextSibling : parent.firstChild;
    if (expected !== child) parent.insertBefore(child, expected);
    return child;
  };
  let previousDay = '';
  const placeDivider = (parent, entry, previous) => {
    if (!showDates) return previous;
    const dk = dayKey(entry.at);
    if (!dk || dk === previousDay) return previous;
    previousDay = dk;
    let divider = dividerPool.get(dk)?.shift();
    if (!divider) {
      divider = node('div', 'day-divider feed-day-divider');
      divider.dataset.day = dk;
      divider.append(node('span', '', dateLabel.format(new Date(entry.at))));
    }
    keepDividers.add(divider);
    return place(parent, divider, previous);
  };
  const collapsing = [];
  let previous = null;
  const keepRetries = new Set();
  for (const [unitIndex, unit] of units.entries()) {
    if (unit.kind === 'entry') {
      previous = placeDivider(element, entries[unit.index], previous);
      previous = place(element, items[unit.index], previous);
      continue;
    }
    if (unit.kind === 'retries') {
      const group = cachedRetries.get(unit.key) || retriesNode(unit.key);
      keepRetries.add(group);
      previous = placeDivider(element, entries[unit.indexes[0]], previous);
      previous = place(element, group, previous);
      const list = group.querySelector('.message-retries-list');
      let inner = null;
      // 시도마다 붙는 같은 시스템 안내(다시 시도 알림 등)는 묶음 안에서 처음 한 번만 보입니다(S1).
      const seenNotes = new Set();
      unit.indexes.forEach((index, order) => {
        if (order) inner = placeDivider(list, entries[index], inner);
        inner = place(list, items[index], inner);
        if (entries[index].author !== 'system') return;
        items[index].classList.toggle('is-repeat', seenNotes.has(entries[index].text));
        seenNotes.add(entries[index].text);
      });
      statusText(group.querySelector('.message-retries-summary'), retrySummary(unit));
      group.classList.toggle('is-stopped', unit.stopped);
      continue;
    }
    const existing = cachedGroups.get(unit.runId);
    const group = existing || opinionGroupNode(unit.runId);
    keepGroups.add(group);
    previous = placeDivider(element, entries[unit.indexes[0]], previous);
    previous = place(element, group, previous);
    const list = group.querySelector('.message-opinions-list');
    let inner = null;
    unit.indexes.forEach((index, order) => {
      if (order) inner = placeDivider(list, entries[index], inner);
      inner = place(list, items[index], inner);
    });
    statusText(group.querySelector('.message-opinions-label'), opinionSummary(unit, author => people[author]?.name));
    const previewEl = group.querySelector('.message-opinions-preview');
    if (previewEl) {
      renderOpinionPreview(previewEl, entries, unit);
      if (unit.indexes.some(index => entries[index].pending)) previews.push({ previewEl, unit });
    }
    group.classList.toggle('has-failure', unit.failed > 0);
    const open = opinionOpen.get(unit.runId) ?? unit.defaultOpen;
    if (existing && existing.open && !open) {
      const next = units[unitIndex + 1];
      collapsing.push({ group, freshConclusion: Boolean(next?.kind === 'entry' && !cached.has(entries[next.index].id)) });
    }
    setOpinionOpen(group, open);
  }
  for (const [id, item] of cached) if (!keep.has(id)) item.remove();
  for (const [, group] of cachedGroups) if (!keepGroups.has(group)) group.remove();
  for (const [, group] of cachedRetries) if (!keepRetries.has(group)) group.remove();
  for (const divider of element.querySelectorAll('.feed-day-divider')) if (!keepDividers.has(divider)) divider.remove();
  if (running()) {
    if (!liveFeeds.has(room)) liveFeeds.set(room, new Map());
    liveFeeds.get(room).set(element, { taskId: feedTaskId, entries, pending, previews });
  }
  if (showDates) renderDirectWorkDraft();
  if (tail) {
    // 맨 아래를 따라가던 중 결론이 새로 도착하며 의견이 접히면, 접힌 줄과 결론의 시작이 보이는 곳에서 멈춥니다.
    const fresh = collapsing.find(item => item.freshConclusion);
    const bottom = scroll.scrollHeight - scroll.clientHeight;
    if (fresh) {
      const top = fresh.group.getBoundingClientRect().top - scroll.getBoundingClientRect().top + scroll.scrollTop - 12;
      scroll.scrollTop = Math.min(bottom, Math.max(0, top));
    } else scroll.scrollTop = scroll.scrollHeight;
  } else if (collapsing.length && anchor?.node.isConnected && anchor.node.getClientRects().length) {
    // 읽던 자리를 지킵니다. 읽던 의견 묶음이 접혔으면 접힌 줄이 화면 맨 위에 오게 합니다.
    const offset = collapsing.some(item => item.group === anchor.node) ? Math.max(0, anchor.offset) : anchor.offset;
    scroll.scrollTop += anchor.node.getBoundingClientRect().top - scroll.getBoundingClientRect().top - offset;
  }
}

// 세션 초기화는 모든 계정 프로필의 세션을 비우므로, 어느 프로필에든 세션이 있으면 버튼을 보입니다.
const hasSharedSession = (item, id) => Boolean(item?.sessions?.[id] || Object.keys(item?.accountSessions?.[id] || {}).length);
const hasTaskSession = task => Boolean(task?.session || Object.keys(task?.accountSessions || {}).length);

function connectionLabel(id) {
  const link = byId(links, id);
  if (!link) return checking ? '확인 중' : '확인 실패';
  if (link.connectionIssue) return '실행 실패';
  if (!link.installed) return '설치 필요';
  if (link.loggedIn === false) return '로그인 필요';
  if (link.loggedIn === true) return '연결됨';
  return checking ? '확인 중' : '응답 확인 필요';
}

function renderCreateCoordinatorHealth({ init = false } = {}) {
  const form = $('create-form');
  // 폴더를 고르면 그 프로젝트에서 이미 받은 답을 보입니다.
  const workspace = form.elements.workspace.value.trim();
  if (init || form.dataset.workspace !== workspace) {
    form.dataset.workspace = workspace;
    form.elements.allowTests.checked = testAnswers.get(workspace) === true;
    testsChosen = false;
  }
  if (init && links.length) {
    let checkedCount = 0;
    for (const id of agentIds) {
      const box = form.elements['enabled_' + id];
      const link = byId(links, id);
      const ok = !link || (link.installed && link.loggedIn !== false);
      if (box) {
        box.checked = ok;
        if (ok) checkedCount += 1;
      }
    }
    if (!checkedCount) {
      const fallback = form.elements.coordinator.value;
      const box = form.elements['enabled_' + fallback] || form.elements['enabled_codex'];
      if (box) box.checked = true;
    }
  }
  const checked = agentIds.filter(id => form.elements['enabled_' + id]?.checked !== false);
  const coordSelect = form.elements.coordinator;
  for (const opt of coordSelect.options) {
    opt.disabled = checked.length > 0 && !checked.includes(opt.value);
  }
  if (checked.length > 0 && !checked.includes(coordSelect.value)) {
    coordSelect.value = checked[0];
  }
  for (const id of agentIds) {
    const tag = form.querySelector(`[data-create-state="${id}"]`);
    if (!tag) continue;
    const link = byId(links, id);
    const label = !link ? '' : !link.installed ? '미설치' : link.loggedIn === false ? '로그인 필요' : link.connectionIssue ? '확인 필요' : '';
    tag.hidden = !label;
    statusText(tag, label);
  }
  const id = coordSelect.value;
  const link = byId(links, id);
  const needsSetup = link && (!link.installed || link.loggedIn !== true || link.connectionIssue);
  $('create-connection-action').hidden = !needsSetup;
  statusText($('create-connection-status'), needsSetup ? `${people[id].product} · ${connectionLabel(id)}` : '');
  // 접어 둔 설정도 지금 값은 보입니다.
  statusText($('create-options-summary'), [
    people[id].name + ' 진행',
    checked.length < agentIds.length && checked.length + '명 참여',
    form.elements.allowTests.checked && '테스트·빌드 실행 허용',
  ].filter(Boolean).join(' · '));
}

// 펼친 로스터 카드(에이전트 id)입니다. 이 화면에서만 기억하고 저장하지 않습니다.
const memberOpen = new Set();
const memberModelCustom = new Set();
const memberModelFeedback = {};
const memberFeedbackTimers = {};
let claudeModelsRequested = false;

const defaultModelCatalog = {
  codex: [
    { id: 'gpt-6.2-sol', label: 'GPT-6.2-Sol' },
    { id: 'gpt-6.2-astra', label: 'GPT-6.2-Astra' },
    { id: 'gpt-6.1-terra', label: 'GPT-6.1 Terra' },
    { id: 'gpt-6.1-sol', label: 'GPT-6.1-Sol' },
    { id: 'gpt-6-astra', label: 'GPT-6-Astra' },
    { id: 'gpt-6-sol', label: 'GPT-6-Sol' },
  ],
  claude: [
    { id: 'claude-opus-5-5', label: 'Opus 5.5' },
    { id: 'claude-sonnet-5-5', label: 'Sonnet 5.5' },
    { id: 'claude-fable-5-2', label: 'Fable 5.2' },
    { id: 'claude-haiku-5-5', label: 'Haiku 5.5' },
    { id: 'opus', label: 'opus (별칭)' },
    { id: 'sonnet', label: 'sonnet (별칭)' },
    { id: 'fable', label: 'fable (별칭)' },
    { id: 'haiku', label: 'haiku (별칭)' },
  ],
  anti: [
    { id: 'gemini-4-neon-high', label: 'Gemini 4 Neon (High)' },
    { id: 'gemini-4-neon-xhigh', label: 'Gemini 4 Neon (XHigh)' },
    { id: 'gemini-4-neon-medium', label: 'Gemini 4 Neon (Medium)' },
    { id: 'gemini-4-carbon-high', label: 'Gemini 4 Carbon (High)' },
    { id: 'gemini-4-hydrogen-high', label: 'Gemini 4 Hydrogen (High)' },
    { id: 'claude-opus-5-5-high', label: 'Claude Opus 5.5 (High)' },
    { id: 'claude-sonnet-5-5-high', label: 'Claude Sonnet 5.5 (High)' },
  ],
};

function ensureClaudeModels() {
  const claude = byId(links, 'claude');
  if (claudeModelsRequested || checking || !claude?.loggedIn || claude?.availableModels?.length) return;
  claudeModelsRequested = true;
  refreshConnections(false, true);
}

function agentModelOptions(id) {
  const link = byId(links, id);
  const live = Array.isArray(link?.availableModels) && link.availableModels.length ? link.availableModels : [];
  const base = live.length ? live : (defaultModelCatalog[id] || []);
  const extras = [];
  if (link?.defaultModel?.id) extras.push({ id: link.defaultModel.id, label: link.defaultModel.label || link.defaultModel.id });
  if (!room?.demo && room?.models?.[id]?.id) extras.push({ id: room.models[id].id, label: room.models[id].label || room.models[id].id });
  if (!room?.demo && room?.preferredModels?.[id]) extras.push({ id: room.preferredModels[id], label: room.preferredModels[id] });
  const seen = new Set();
  const options = [];
  for (const item of [...base, ...extras]) {
    if (!item?.id || seen.has(item.id)) continue;
    seen.add(item.id);
    options.push({ id: item.id, label: item.label || item.id });
  }
  return options;
}

function setMemberModelFeedback(id, text, isError = false) {
  if (memberFeedbackTimers[id]) {
    clearTimeout(memberFeedbackTimers[id]);
    delete memberFeedbackTimers[id];
  }
  if (!text) {
    delete memberModelFeedback[id];
    renderMembers();
    return;
  }
  memberModelFeedback[id] = { text, isError };
  renderMembers();
  if (!isError) {
    memberFeedbackTimers[id] = setTimeout(() => {
      delete memberFeedbackTimers[id];
      delete memberModelFeedback[id];
      renderMembers();
    }, 2400);
  }
}

const effortLabels = {
  low: 'Low · 빠름',
  medium: 'Medium · 균형',
  high: 'High · 깊게',
  xhigh: 'XHigh · 매우 깊게',
  max: 'Max · 최대',
  ultra: 'Ultra · 초고심도',
};

const defaultEffortLevels = {
  codex: ['low', 'medium', 'high', 'xhigh', 'max', 'ultra'],
  claude: ['low', 'medium', 'high', 'xhigh', 'max'],
  anti: ['low', 'medium', 'high', 'xhigh'],
};

function effortModel(id, preferred = room?.preferredModels?.[id]) {
  const link = byId(links, id);
  const activeId = preferred && preferred !== 'default' ? preferred : link?.defaultModel?.id || '';
  return (link?.availableModels || []).find(m => m.id === activeId || m.aliases?.includes(activeId));
}

function agentEffortOptions(id, preferred = room?.preferredModels?.[id]) {
  const model = effortModel(id, preferred);
  if (id !== 'anti' && !model && (!preferred || preferred === 'default')) return [];
  if (model?.supportsEffort === false) return [];
  if (Array.isArray(model?.efforts)) return model.efforts;
  return byId(links, id)?.capabilities?.effortLevels || defaultEffortLevels[id] || [];
}

function selectedEffort(id) {
  const value = !room?.demo && room?.preferredEfforts?.[id];
  return value && agentEffortOptions(id).includes(value) ? value : '';
}

async function applyMemberEffort(id, effortValue) {
  if (!room || room.demo) return;
  const trimmed = String(effortValue || '').trim().toLowerCase();
  if (trimmed && !agentEffortOptions(id).includes(trimmed)) return;
  const nextPreferred = { ...(room.preferredEfforts || {}) };
  nextPreferred[id] = trimmed;
  const result = await saveRoomSettings({ preferredEfforts: nextPreferred });
  if (result?.ok) {
    setMemberModelFeedback(id, trimmed ? `Effort: ${trimmed} 적용됨` : '기본 Effort로 변경됨', false);
  } else {
    setMemberModelFeedback(id, result?.error || 'Effort를 변경하지 못했습니다.', true);
  }
}

async function applyMemberModel(id, modelValue) {
  if (!room || room.demo) return;
  const trimmed = String(modelValue || '').trim();
  const nextPreferred = { ...(room.preferredModels || {}) };
  if (trimmed) nextPreferred[id] = trimmed;
  else nextPreferred[id] = '';
  const patch = { preferredModels: nextPreferred };
  const effort = room.preferredEfforts?.[id];
  if (effort && !agentEffortOptions(id, trimmed).includes(effort)) {
    patch.preferredEfforts = { ...room.preferredEfforts, [id]: '' };
  }
  const result = await saveRoomSettings(patch);
  if (result?.ok) {
    memberModelCustom.delete(id);
    setMemberModelFeedback(id, trimmed ? '적용됨' : '기본 모델로 변경됨', false);
  } else {
    setMemberModelFeedback(id, result?.error || '모델을 변경하지 못했습니다.', true);
  }
}

// 서버는 최근 12건을 그대로 두고 그 앞의 대화만 요약합니다.
const keptMessages = 12;

function contextRows({ files = [], skills = [], commands = [] }, { compactedMemory, messages = [] }) {
  const loaded = [files.map(file => file.path).join(', '), skills.length && `스킬 ${skills.length}개`, commands.length && `명령 ${commands.length}개`].filter(Boolean);
  const covered = compactedMemory?.coveredCount || 0;
  return [
    ...(loaded.length ? [['지침 · 스킬', loaded.join(' · ')]] : []),
    ...(covered || messages.length > keptMessages ? [['앞 대화 요약', covered ? `${covered}건 요약함` : '아직 없음']] : []),
  ];
}

function renderMembers() {
  const list = $('members');
  const isRunning = running();
  const states = agentIds.map(id => {
    const state = isRunning ? activityFor(id)?.label : '';
    return state || (room?.demo ? '데모' : connectionLabel(id));
  });
  const enabled = enabledAgentIds();
  const preferred = (!room?.demo && room?.preferredModels) || {};
  const preferredEfforts = (!room?.demo && room?.preferredEfforts) || {};
  const countBadge = document.querySelector('#studio-pane-team .members-section .count');
  if (countBadge) statusText(countBadge, room && !room.demo ? `${enabled.length}/${agentIds.length}` : String(agentIds.length));
  const models = agentIds.map(id => roomModel(id) || (!room?.demo && byId(links, id)?.defaultModel));
  const activeProfiles = agentIds.map(id => (!room?.demo && byId(links, id)?.profile?.name) || '');
  const contexts = agentIds.map(id => (!room?.demo ? room?.contexts?.[id] : null) || null);
  const sessions = agentIds.map(id => Boolean(!room?.demo && hasSharedSession(room, id)));
  const linkCatalogKey = agentIds.map(id => {
    const link = byId(links, id);
    return [link?.availableModels, link?.defaultModel, link?.defaultEffort, link?.capabilities?.effortLevels];
  });
  const customKey = [...memberModelCustom].sort();
  const feedbackKey = agentIds.map(id => memberModelFeedback[id] || null);
  const roleKey = agentIds.map(id => agentRoleOf(id));
  const quotaKey = agentIds.map(id => (isAgentQuotaLimited(id) ? 'limit' : isAgentRejoined(id) ? 'rejoined' : ''));
  const signature = JSON.stringify([states, models, activeProfiles, contexts, sessions, enabled, preferred, preferredEfforts, roleKey, quotaKey, linkCatalogKey, customKey, feedbackKey, isRunning, sending, Boolean(room?.demo)]);
  if (list.dataset.signature !== signature) {
    list.dataset.signature = signature;
    // 다시 그려도 펼친 카드와 초점, 쓰던 글은 그대로 둡니다. 초점이 있던 단추나 칸은 같은 카드에서 이름으로, 이름이 바뀌었으면 종류로 찾습니다.
    const held = list.contains(document.activeElement) ? document.activeElement : null;
    const nameOf = item => item.getAttribute('aria-label') || item.textContent;
    const twinOf = item => {
      const same = [...list.querySelectorAll('.member-card[data-agent="' + CSS.escape(item.closest('.member-card').dataset.agent) + '"] ' + item.tagName)];
      return same.find(other => nameOf(other) === nameOf(item)) || same.find(other => other.className === item.className);
    };
    list.replaceChildren(...agentIds.map((id, index) => {
      const person = people[id];
      const activeMember = enabled.includes(id);
      const limited = isAgentQuotaLimited(id);
      const rejoined = isAgentRejoined(id);
      const assignedRole = roleKey[index];
      const state = !activeMember ? stateWords.disabled : limited ? '한도 도달' : states[index];
      const effortVal = selectedEffort(id);
      const row = button('member', undefined, () => {
        if (activeMember) mention(id);
      });
      row.disabled = !activeMember;
      row.setAttribute('aria-label', ['@' + person.name + ' 멘션', assignedRole && '역할 ' + assignedRole, state, modelText(models[index]), effortVal && 'Effort ' + effortVal].filter(Boolean).join(', '));
      row.title = [person.product, assignedRole && '역할: ' + assignedRole, modelText(models[index]), effortVal && 'Effort ' + effortVal].filter(Boolean).join(' · ');
      // 접힌 줄은 이름·역할·모델 이름(및 Effort)을 한 줄로 보입니다.
      const info = node('span', 'member-info');
      info.append(node('span', 'member-name', person.name));
      if (assignedRole) info.append(node('span', 'member-role-tag', assignedRole));
      if (rejoined) info.append(node('span', 'member-rejoined-badge', '복귀'));
      const memberModel = models[index]?.id || modelText(models[index]);
      if (memberModel) info.append(node('span', 'member-model', memberModel));
      if (effortVal) info.append(node('span', 'member-effort-badge', effortVal));
      const inactive = activeMember && /실패|필요|중단/.test(state);
      const activeWork = activeMember && isRunning && !inactive && state !== '차례 대기' && state !== '응답 완료';
      const label = node('span', 'member-state' + (inactive ? ' inactive' : activeWork ? ' active' : ''));
      label.append(node('span', 'state-dot'), document.createTextNode(state === '하위 에이전트 작업 중' ? '하위 작업 중' : state));
      row.append(avatar(id, true), info, label);
      const li = node('li', 'member-card' + (activeMember ? '' : ' is-disabled'));
      li.dataset.agent = id;
      const headRow = node('div', 'member-head-row');
      headRow.append(row);
      if (!room?.demo) {
        const toggleLabel = node('label', 'member-toggle-label');
        toggleLabel.title = person.name + ' 참여 켜기/끄기';
        const toggleInput = document.createElement('input');
        toggleInput.type = 'checkbox';
        toggleInput.className = 'member-toggle';
        toggleInput.checked = activeMember;
        toggleInput.disabled = isRunning || sending || (activeMember && enabled.length <= 1);
        toggleInput.setAttribute('aria-label', person.name + ' 참여 활성화');
        toggleInput.addEventListener('change', () => {
          const next = toggleInput.checked
            ? agentIds.filter(a => a === id || enabled.includes(a))
            : enabled.filter(a => a !== id);
          if (next.length) saveRoomSettings({ enabledAgents: next });
        });
        toggleLabel.append(toggleInput);
        headRow.append(toggleLabel);
      }
      li.append(headRow);
      // 모델 선택·컨텍스트 막대·세션 초기화는 접어 두고, 카드 오른쪽 꺾쇠(summary)로 펼칩니다.
      const more = document.createElement('details');
      more.className = 'member-more';
      more.open = memberOpen.has(id);
      more.addEventListener('toggle', () => {
        if (more.open) {
          memberOpen.add(id);
          if (id === 'claude') ensureClaudeModels();
        } else {
          memberOpen.delete(id);
        }
      });
      const moreSummary = node('summary', 'member-more-summary disclosure');
      moreSummary.setAttribute('aria-label', person.name + ' 모델 · 컨텍스트 보기');
      moreSummary.title = person.name + ' 모델 · 컨텍스트';
      const moreBody = node('div', 'member-more-body');
      const profileNote = activeProfiles[index] && activeProfiles[index] !== '기본' ? '계정: ' + activeProfiles[index] : '';
      const effortNote = effortVal ? 'Effort: ' + effortVal : '';
      moreBody.append(node('p', 'member-detail', [person.product, profileNote, modelText(models[index]), effortNote].filter(Boolean).join(' · ')));
      more.append(moreSummary, moreBody);

      if (!room?.demo) {
        const link = byId(links, id);
        if (link?.accountSwitch?.supported && (link.profiles?.length || 0) >= 2) {
          const accRow = node('div', 'member-model-row');
          const accLabel = node('label', '', '계정');
          const accSelectId = 'member-account-select-' + id;
          accLabel.htmlFor = accSelectId;
          const accSelect = document.createElement('select');
          accSelect.id = accSelectId;
          accSelect.className = 'member-model-select';
          const accBusy = Boolean(accountState(id).busy);
          accSelect.disabled = isRunning || sending || accBusy;
          accSelect.setAttribute('aria-label', person.name + ' 계정 전환');
          if (isRunning) accSelect.title = '요청이 진행 중일 때는 계정을 바꿀 수 없습니다.';
          for (const profile of link.profiles) {
            const opt = document.createElement('option');
            opt.value = profile.id;
            const planLabel = formatPlanLabel(profile.plan);
            opt.textContent = planLabel ? `${profile.name} (${planLabel})` : profile.name;
            accSelect.append(opt);
          }
          accSelect.value = link.profile?.id || link.profiles.find(p => p.active)?.id || 'default';
          accSelect.addEventListener('change', () => {
            const selected = link.profiles.find(p => p.id === accSelect.value);
            if (!selected || selected.active) return;
            if (selected.loggedIn === false && !$('connection-dialog')?.open) showUsage();
            switchProfile(id, selected);
          });
          accRow.append(accLabel, accSelect);
          moreBody.append(accRow);
        }

        const modelRow = node('div', 'member-model-row');
        const modelLabel = node('label', '', '모델');
        const selectId = 'member-model-select-' + id;
        modelLabel.htmlFor = selectId;
        const modelSelect = document.createElement('select');
        modelSelect.id = selectId;
        modelSelect.className = 'member-model-select';
        modelSelect.disabled = isRunning || sending;
        modelSelect.setAttribute('aria-label', person.name + ' 우선 모델');
        if (isRunning) modelSelect.title = '요청이 진행 중일 때는 모델을 바꿀 수 없습니다.';

        const defaultOpt = document.createElement('option');
        defaultOpt.value = '';
        const cliDefault = byId(links, id)?.defaultModel?.id;
        defaultOpt.textContent = cliDefault ? `기본 모델 (${cliDefault})` : '기본 모델 (자동)';
        modelSelect.append(defaultOpt);

        for (const opt of agentModelOptions(id)) {
          const el = document.createElement('option');
          el.value = opt.id;
          el.textContent = opt.label && opt.label !== opt.id ? `${opt.label} (${opt.id})` : opt.id;
          modelSelect.append(el);
        }

        const customOpt = document.createElement('option');
        customOpt.value = '__custom__';
        customOpt.textContent = '직접 입력…';
        modelSelect.append(customOpt);

        const isCustom = memberModelCustom.has(id);
        modelSelect.value = isCustom ? '__custom__' : (preferred[id] || '');
        modelSelect.addEventListener('change', () => {
          if (modelSelect.value === '__custom__') {
            memberModelCustom.add(id);
            delete memberModelFeedback[id];
            renderMembers();
            list.querySelector('.member-card[data-agent="' + CSS.escape(id) + '"] .member-model-input')?.focus();
            return;
          }
          memberModelCustom.delete(id);
          applyMemberModel(id, modelSelect.value);
        });
        modelRow.append(modelLabel, modelSelect);
        moreBody.append(modelRow);

        const customForm = node('form', 'member-model-custom');
        customForm.hidden = !isCustom;
        const modelInput = document.createElement('input');
        modelInput.type = 'text';
        modelInput.className = 'member-model-input';
        modelInput.setAttribute('list', 'model-presets');
        modelInput.maxLength = 120;
        modelInput.placeholder = '모델 ID 직접 입력';
        modelInput.value = preferred[id] || '';
        modelInput.disabled = isRunning || sending;
        modelInput.setAttribute('aria-label', person.name + ' 모델 ID 직접 입력');
        const applyBtn = node('button', 'quiet-button member-reset', '적용');
        applyBtn.type = 'submit';
        applyBtn.disabled = isRunning || sending;
        const cancelBtn = button('quiet-button member-reset', '취소', () => {
          memberModelCustom.delete(id);
          renderMembers();
          list.querySelector('.member-card[data-agent="' + CSS.escape(id) + '"] .member-model-select')?.focus();
        });
        customForm.addEventListener('submit', event => {
          event.preventDefault();
          const val = modelInput.value.trim();
          if (!val) {
            setMemberModelFeedback(id, '모델 ID를 입력하세요.', true);
            modelInput.focus();
            return;
          }
          applyMemberModel(id, val);
        });
        customForm.append(modelInput, applyBtn, cancelBtn);
        moreBody.append(customForm);

        const effortRow = node('div', 'member-effort-row');
        const effortLabel = node('label', '', 'Effort');
        const effortSelectId = 'member-effort-select-' + id;
        effortLabel.htmlFor = effortSelectId;
        const effortSelect = document.createElement('select');
        effortSelect.id = effortSelectId;
        effortSelect.className = 'member-effort-select';
        const levels = agentEffortOptions(id);
        effortSelect.disabled = isRunning || sending || !levels.length;
        effortSelect.setAttribute('aria-label', person.name + ' 추론 강도(Effort)');
        if (isRunning) effortSelect.title = '요청이 진행 중일 때는 Effort를 바꿀 수 없습니다.';

        const activeLink = byId(links, id);
        const activeModelEntry = effortModel(id);
        const cliDefaultEffort = [activeLink?.defaultEffort, activeModelEntry?.defaultEffort].find(level => levels.includes(level));
        const defaultEffortOpt = document.createElement('option');
        defaultEffortOpt.value = '';
        defaultEffortOpt.textContent = cliDefaultEffort ? `기본 (${cliDefaultEffort})` : '기본 (자동)';
        effortSelect.append(defaultEffortOpt);

        for (const level of levels) {
          const el = document.createElement('option');
          el.value = level;
          el.textContent = effortLabels[level] || level;
          effortSelect.append(el);
        }

        effortSelect.value = effortVal;
        effortSelect.addEventListener('change', () => {
          applyMemberEffort(id, effortSelect.value);
        });
        effortRow.append(effortLabel, effortSelect);
        moreBody.append(effortRow);

        const roleForm = node('form', 'member-role-row');
        const roleLabel = node('label', '', '역할');
        const roleInputId = 'member-role-input-' + id;
        roleLabel.htmlFor = roleInputId;
        const roleInput = document.createElement('input');
        roleInput.id = roleInputId;
        roleInput.type = 'text';
        roleInput.className = 'member-role-input';
        roleInput.maxLength = 160;
        roleInput.placeholder = '예: 구현 · 백엔드 (비우면 자동 배정)';
        roleInput.value = assignedRole;
        roleInput.disabled = isRunning || sending;
        roleInput.setAttribute('aria-label', person.name + ' 세션 역할');
        if (isRunning) roleInput.title = '요청이 진행 중일 때는 역할을 바꿀 수 없습니다.';
        const roleSaveBtn = node('button', 'quiet-button member-reset', '저장');
        roleSaveBtn.type = 'submit';
        roleSaveBtn.disabled = isRunning || sending;
        const roleClearBtn = button('quiet-button member-reset', '해제', () => {
          saveAgentRole(id, '');
        });
        roleClearBtn.disabled = isRunning || sending || !assignedRole;
        roleForm.addEventListener('submit', event => {
          event.preventDefault();
          saveAgentRole(id, roleInput.value);
        });
        roleForm.append(roleLabel, roleInput, roleSaveBtn, roleClearBtn);
        moreBody.append(roleForm);

        const rolePresetBar = node('div', 'role-presets member-role-presets');
        for (const preset of ROLE_PRESETS) {
          const chip = button('role-preset-chip' + (assignedRole === preset ? ' is-selected' : ''), preset, () => {
            saveAgentRole(id, preset);
          });
          chip.disabled = isRunning || sending;
          rolePresetBar.append(chip);
        }
        moreBody.append(rolePresetBar);
        if (limited || !activeMember) {
          moreBody.append(node('p', 'member-role-note', limited
            ? '사용 한도가 회복될 때까지 다른 에이전트가 대신합니다. 회복되면 정한 역할로 돌아옵니다.'
            : '참여를 꺼도 역할은 남아 있고, 다시 켜면 그대로 적용됩니다.'));
        }

        const fb = memberModelFeedback[id];
        const fbEl = node('p', 'member-model-feedback' + (fb?.isError ? ' is-error' : fb ? ' is-ok' : ''), fb?.text || '');
        fbEl.hidden = !fb?.text;
        moreBody.append(fbEl);
      }

      const ctx = contextSummary(contexts[index]);
      if (ctx || sessions[index]) {
        const extras = node('div', 'member-extras');
        if (ctx) {
          const ctxWrap = node('div', 'member-context is-' + ctx.level);
          ctxWrap.title = ctx.title;
          ctxWrap.append(node('span', 'member-context-text', '컨텍스트 ' + ctx.text));
          if (ctx.percent !== null) {
            const meter = node('meter', 'context-meter');
            meter.min = 0;
            meter.max = 100;
            meter.low = 75;
            meter.high = 90;
            meter.optimum = 20;
            meter.value = ctx.percent;
            meter.setAttribute('aria-label', `${person.name} 컨텍스트 사용률`);
            ctxWrap.append(meter);
          }
          extras.append(ctxWrap);
        }
        if (sessions[index]) {
          const resetBtn = button('quiet-button member-reset', '세션 초기화', () => resetSession({ agent: id }));
          resetBtn.disabled = isRunning || sending;
          resetBtn.setAttribute('aria-label', person.name + ' CLI 세션 초기화');
          extras.append(resetBtn);
        }
        moreBody.append(extras);
      }
      li.append(more);
      return li;
    }));
    const twin = held && twinOf(held);
    if (twin?.type === 'text') twin.value = held.value;
    twin?.focus();
  }

  const shellWrap = $('team-shell-wrap');
  const shellInput = $('team-allow-shell');
  if (shellWrap && shellInput) {
    shellWrap.hidden = !room || room.demo || !room.workspace || !enabled.includes('claude');
    shellInput.checked = Boolean(room?.allowTestShell);
    const locked = nativeAccessLocked() && !canLowerAccess('allowTestShell');
    shellInput.disabled = sending || locked;
    if (window.quorumNativeClassic) shellInput.title = locked ? nativeAccessHint : '';
  }
  const fullWrap = $('team-full-access-wrap');
  const fullInput = $('team-full-access');
  if (fullWrap && fullInput) {
    fullWrap.hidden = !room || room.demo || !room.workspace;
    fullInput.checked = Boolean(room?.fullAccess);
    const locked = nativeAccessLocked() && !canLowerAccess('fullAccess');
    fullInput.disabled = sending || locked;
    if (window.quorumNativeClassic) fullInput.title = locked ? nativeAccessHint : '';
  }
  renderFullAccessToggle();
  renderGhAccountControls();

  // 규칙 본문은 4줄까지만 보이고 '더 보기'로 펼칩니다(실행 요청 글과 같은 방식).
  setRequestText($('studio-notes-preview'), $('studio-notes-toggle'),
    room?.demo ? '체험 세션의 규칙은 고칠 수 없습니다.' : room?.notes || '정한 규칙이 없습니다. 세션 설정에 적으면 모든 요청에 함께 전달합니다.');
  const inlineSettingsBtn = $('open-settings-inline');
  if (inlineSettingsBtn) inlineSettingsBtn.hidden = !room || room.demo;

  const summaryEl = $('studio-workspace-summary');
  const fieldsEl = $('studio-workspace-fields');
  if (summaryEl && fieldsEl) {
    summaryEl.hidden = !room;
    if (room) {
      const coordName = people[room.coordinator]?.name || '코덱';
      const rows = [
        ['진행자', coordName],
        ['프로젝트 폴더', room.demo ? '체험 세션' : room.workspace ? shortPath(room.workspace) : '연결 안 됨', room.workspace || ''],
        ...(gitInfo?.isGit && gitInfo.branch ? [['Git 브랜치', gitInfo.branch]] : []),
      ];
      if (!room.demo && roomMemory && memoryRoomId === room.id) rows.push(...contextRows(roomMemory, room));
      // 기록이 생긴 뒤에만 보여 줍니다. 빈 기록 창을 여는 단추는 두지 않습니다.
      const decisions = Array.isArray(room.decisionChain) ? room.decisionChain.length : 0;
      if (!room.demo && modelReputation.length) rows.push(['모델별 결과', `모델 ${modelReputation.length}개`]);
      if (!room.demo && decisions) rows.push(['결정 기록', `${decisions}건`]);
      fieldsEl.replaceChildren(...rows.map(([term, value, full]) => {
        const row = node('div');
        const dd = node('dd', '', value);
        if (full) dd.title = full;
        if (term === '앞 대화 요약' && !isRunning && !sending) {
          const summarize = room.messages?.length > keptMessages && button('quiet-button', compacting ? '요약하는 중…' : '지금 요약', () => compactCurrentRoom());
          if (summarize) summarize.title = `최근 ${keptMessages}건보다 앞선 대화를 진행자가 요약합니다`;
          const save = room.workspace && room.compactedMemory?.summary && button('quiet-button', '기억 파일에 저장', () => saveCompactedMemory());
          for (const control of [summarize, save].filter(Boolean)) {
            control.disabled = compacting;
            dd.append(' ', control);
          }
        }
        const open = { '모델별 결과': () => quorumUi.openReputationDialog(), '결정 기록': () => quorumUi.openDecisionLedger(room) }[term];
        if (open) dd.append(' ', Object.assign(button('quiet-button', '보기', open), { ariaLabel: term + ' 보기' }));
        row.append(node('dt', '', term), dd);
        return row;
      }));
    }
  }
}

// 상태 필터를 바꿔도 단계 번호와 완료 수는 항상 선택한 계획 전체를 기준으로 합니다.
let planScope = '';
let lastPlanId;
const planPicker = node('select', 'workflow-picker');
planPicker.setAttribute('aria-label', '작업 계획 선택');
$('task-filters').before(planPicker);
planPicker.addEventListener('change', () => {
  planScope = planPicker.value;
  taskFilter = 'all';
  renderTasks();
});

function syncPlanPicker(groups) {
  const latest = groups.has(room?.run?.workflowId) ? room.run.workflowId : undefined;
  if (latest !== lastPlanId || (planScope && !groups.has(planScope))) {
    planScope = groups.has(latest) ? latest : '';
    lastPlanId = latest;
    taskFilter = 'all';
  }
  planPicker.hidden = !groups.size;
  const choices = [...groups].map(([id, tasks], index) => {
    const title = (tasks[0].request || tasks[0].title).replace(/\s+/gu, ' ').slice(0, 65);
    const count = tasks.filter(task => task.status === 'done').length;
    return [id, (id === latest ? '이번 계획' : '계획 ' + (index + 1)) + ' · ' + count + '/' + tasks.length + ' · ' + title];
  }).reverse();
  const sig = JSON.stringify(choices);
  if (planPicker.dataset.signature !== sig) {
    planPicker.dataset.signature = sig;
    planPicker.replaceChildren(new Option('세션 전체 작업', ''), ...choices.map(([id, label]) => new Option(label, id)));
  }
  planPicker.value = planScope;
  planPicker.title = planPicker.selectedOptions[0]?.textContent || '';
}

function showCurrentPlan() {
  if (!room?.run?.workflowId) return;
  planScope = room.run.workflowId;
  taskFilter = 'all';
  splitTaskId = '';
  setStudioTab('tasks');
  setInspectorOpen(true);
  renderSplitTask();
  renderTasks();
  $('studio-pane-tasks').scrollTop = 0;
  planPicker.focus({ preventScroll: true });
}

const planDetail = node('section', 'workflow-detail');
const planFocus = button('workflow-focus', '', () => openTaskSplit(planFocus.dataset.taskId));
const planNote = node('p', 'workflow-note');
const planResume = button('primary workflow-resume', '남은 단계 이어서 실행', () => {
  if (planResume.dataset.workflowId !== planScope) return;
  retryActiveTask(planResume.dataset.taskId, planError);
});
const planError = node('p', 'form-error');
planError.setAttribute('role', 'alert');
planDetail.append(planFocus, planNote, planResume, planError);
$('execution-progress').append(planDetail);

function renderPlanDetail(plan) {
  const step = plan?.focus;
  planDetail.hidden = !step;
  if (!step) return;
  const { task, number } = step;
  const label = plan.current ? '현재' : step.attention ? '확인' : step.state === 'ready' ? '재개 가능' : '대기';
  const text = label + ' · ' + number + '단계 ' + task.title;
  statusText(planFocus, text + ' ›');
  planFocus.title = text + ' 대화 보기';
  if (planFocus.dataset.taskId !== task.id) planError.textContent = '';
  planFocus.dataset.taskId = task.id;
  const notes = [];
  if (plan.executing.length > 1) notes.push('병렬 실행 ' + plan.executing.length + '개');
  if (plan.issues.length && (plan.current || plan.issues.length > 1)) notes.push('확인 필요 ' + plan.issues.length + '개');
  if (plan.waiting) notes.push('선행 단계 대기 ' + plan.waiting + '개');
  if (step.attention && task.status === 'blocked') notes.push(blockedReasonLine(task));
  planNote.hidden = !notes.length;
  statusText(planNote, notes.join(' · '));
  planResume.dataset.workflowId = task.workflowId;
  planResume.dataset.taskId = task.id;
  planResume.hidden = plan.steps.some(item => item.task.pendingIntegration && item.task.worktree) || running() || !retryable.has(task.status) || !room.demo && !room.workspace || canEnableRetry(task);
  planResume.disabled = taskRetrying || sending || awaitingRun() || Boolean(enablingTaskId);
}

const handoffPanel = node('details', 'workflow-handoff');
handoffPanel.append(node('summary', '', '인수인계 기록'), node('ul'));
$('execution-progress').after(handoffPanel);
function renderHandoff(scope) {
  const item = room?.autoSessionMemory !== false && scope && room?.handoffs?.find(h => h.workflowId === scope);
  handoffPanel.hidden = !item;
  if (!item) return;
  const sig = JSON.stringify(item);
  if (handoffPanel.dataset.signature === sig) return;
  handoffPanel.dataset.signature = sig;
  handoffPanel.open = false;
  const lines = [
    runDateSeconds(item.at),
    item.completed.length && '완료 · ' + item.completed.join(', '),
    item.blocked.length && '확인 필요 · ' + item.blocked.join(', '),
    item.remaining.length && '남은 단계 · ' + item.remaining.join(', '),
    item.check && '검증 명령 · ' + projectCheckLabel(item.check),
  ].filter(Boolean);
  handoffPanel.querySelector('ul').replaceChildren(...lines.map(text => node('li', '', text)));
}

const workflowInfo = node('div', 'workflow-info');
handoffPanel.after(workflowInfo);

function renderWorkflowInfo(scope) {
  const run = scope ? [room?.run, ...(room?.history || []).slice().reverse()].find(r => r?.workflowId === scope) : room?.run;
  const journal = room?.autoSessionMemory === false ? [] : room?.projectJournal || [];
  const recovery = run && run.id === room?.run?.id && !running() ? run.resumePoint : null;
  const signature = JSON.stringify([room?.id, run?.id, run?.routing, run?.quality, journal, recovery]);
  if (workflowInfo.dataset.signature === signature) return;
  workflowInfo.dataset.signature = signature;
  const sections = [];
  function section(label, rows, expand = false) {
    if (!rows.length) return;
    const details = node('details', 'workflow-handoff');
    details.open = expand;
    const list = node('ul');
    list.append(...rows.map(text => node('li', '', text)));
    details.append(node('summary', '', label), list);
    sections.push(details);
    return details;
  }
  if (recovery) {
    const files = recovery.files || [];
    const panel = section(recovery.restoredAt ? '단계 복구 완료' : '중단된 작업 이어가기', [
      '완료한 단계 ' + recovery.completed.length + '개 유지 · ' + recovery.title,
      ...(recovery.interrupted ? ['앱이 종료되어 작업이 멈췄습니다. 현재 파일을 확인한 뒤 남은 단계부터 이어가세요.'] : []),
      ...files,
    ], true);
    if (files.length && !recovery.restoredAt) {
      const roomId = room.id;
      const error = node('p', 'form-error');
      const restore = button('secondary', '이 단계의 변경만 되돌리기', async () => {
        if (!window.confirm('다음 파일을 단계 시작 시점으로 되돌릴까요? 새로 만든 파일은 삭제됩니다.\n\n' + files.join('\n'))) return;
        restore.disabled = true;
        try {
          const data = await api(route(roomId) + '/restore-step', {runId:run.id, taskId:recovery.taskId, confirm:true});
          if (room?.id !== roomId) return;
          room = data;
          render();
        } catch (e) { error.textContent = e.message; }
        finally { restore.disabled = false; }
      });
      panel.append(restore,error);
    }
  }
  if (run?.quality) section(run.quality.ok ? '결과물 확인 완료' : '결과물 확인 필요',
    run.quality.files.map(f => f.path + ' · ' + (f.error || quantity.format(f.bytes) + ' bytes · SHA-256 ' + f.sha256.slice(0,12))), !run.quality.ok);
  if (run?.routing) section('에이전트 배정 근거', Object.entries(run.routing).flatMap(([phase, rows]) =>
    rows.map(r => [phase === 'verify' ? '검증' : '구현', people[r.agent]?.name, r.score + '점',
      r.count ? '성공 ' + r.successes + '/' + r.count : '이력 없음', r.ms != null && '중앙값 ' + elapsedLabel(r.ms),
      r.tokens != null && quantity.format(r.tokens) + ' 토큰', r.remaining != null && '잔여 ' + formatRemaining(r.remaining, quantity)].filter(Boolean).join(' · '))));
  const labels = {decision:'결정', failure:'문제', result:'결과'};
  section('프로젝트 장기 기록 · ' + journal.length, journal.map(row =>
    [runDateSeconds(row.at), labels[row.kind], row.title, row.detail, row.count > 1 && row.count + '회'].filter(Boolean).join(' · ')));
  workflowInfo.hidden = !sections.length;
  workflowInfo.replaceChildren(...sections);
}

function renderTasks() {
  const all = room?.tasks || [];
  $('task-count').textContent = String(all.length);
  const groups = workflowGroups(all);
  syncPlanPicker(groups);
  const tasks = groups.get(planScope) || all;
  const plan = planScope ? workflowProgress(tasks) : null;
  renderHandoff(planScope);
  renderWorkflowInfo(planScope);
  const steps = new Map(plan?.steps.map(step => [step.task.id, step]));
  const byStep = new Map(plan?.steps.map(step => [step.task.stepId, step]));
  const isHeldTask = task => plan ? steps.get(task.id)?.attention : task.status === 'blocked';
  const isActiveTask = task => task.status !== 'done' && !isHeldTask(task);
  const activeCount = tasks.filter(isActiveTask).length;
  const heldCount = tasks.filter(isHeldTask).length;
  const doneCount = tasks.filter(task => task.status === 'done').length;
  if (taskFilter === 'held' && !heldCount) taskFilter = 'all';
  const filterCounts = { all: tasks.length, active: activeCount, held: heldCount, done: doneCount };
  const filterLabels = { all: '전체', active: plan ? '진행·대기' : '진행·확인', held: plan ? '확인' : '보류', done: '완료' };
  const filtered = tasks.filter(task => {
    if (taskFilter === 'held') return isHeldTask(task);
    if (taskFilter === 'active') return isActiveTask(task);
    if (taskFilter === 'done') return task.status === 'done';
    return true;
  });
  $('tasks-empty').hidden = filtered.length > 0;
  statusText($('tasks-empty'), tasks.length && !filtered.length ? '선택한 필터에 맞는 작업이 없습니다.' : '작업을 시작하면 담당자와 진행 상태를 여기에 표시합니다.');

  const workflowId = planScope || room?.run?.workflowId;
  const showRun = !room?.run?.workflowId && running() && (!['discuss', 'auto'].includes(room.run.mode) || room.run.taskIds?.length);
  $('execution-progress').hidden = !plan && !showRun;
  $('execution-progress').classList.toggle('has-issue', Boolean(plan?.issues.length));
  renderPlanDetail(plan);
  if (plan || showRun) {
    const ids = plan ? tasks.map(task => task.id) : room.run.taskIds || [];
    const processed = plan ? plan.done : tasks.filter(task => ids.includes(task.id) && !['queued', 'running'].includes(task.status)).length;
    $('execution-stage').textContent = plan ? (plan.done === plan.total ? '계획 완료' : plan.current ? '계획 진행 중' : plan.issues.length ? '계획 확인 필요' : '계획 대기') : room.run.stage;
    $('execution-count').textContent = ids.length ? processed + '/' + ids.length + (plan ? '단계 완료' : '개') : '';
    const bar = $('execution-bar');
    bar.hidden = !ids.length;
    if (ids.length) {
      bar.max = ids.length;
      bar.value = processed;
    }
  }

  $('task-filters').hidden = !filterCounts.all;
  for (const pill of document.querySelectorAll('#task-filters .filter-pill')) {
    const key = pill.dataset.taskFilter;
    pill.classList.toggle('is-active', key === taskFilter);
    pill.setAttribute('aria-pressed', String(key === taskFilter));
    // 보류 필터는 보류 작업이 있을 때만 보입니다.
    if (key === 'held') pill.hidden = !heldCount;
    const n = filterCounts[key] ?? 0;
    const chipSig = `${filterLabels[key]}:${n}`;
    if (pill.dataset.chipSig !== chipSig) {
      pill.dataset.chipSig = chipSig;
      pill.replaceChildren(
        node('span', 'us-chip-label', filterLabels[key] || pill.textContent),
        node('span', 'us-chip-count', String(n)),
      );
    }
  }

  const list = $('tasks');
  const older = filtered.filter(task => !workflowId || task.workflowId !== workflowId).map(task => ({ task, last: lastTaskMessage(task) }))
    .sort((a, b) => (b.last?.at || b.task.createdAt || '').localeCompare(a.last?.at || a.task.createdAt || ''));
  const current = workflowId ? filtered.filter(task => task.workflowId === workflowId).map(task => ({ task, last: lastTaskMessage(task) })) : [];
  const recent = [...current, ...older];
  const signature = JSON.stringify([planScope, workflowId, plan?.steps.map(step => [step.task.id, step.state]), taskFilter, splitTaskId, enablingTaskId, running(), sending, room.allowTestShell, room.fullAccess, room.computerUse, recent.map(({ task, last }) => [task.id, task.status, task.blockedReason, task.blockedNeed, task.waitingFor, task.model, last?.id, last?.text])]);
  if (list.dataset.signature === signature) return;
  list.dataset.signature = signature;
  const focused = list.contains(document.activeElement) && document.activeElement.dataset.taskId
    ? { id: document.activeElement.dataset.taskId, role: document.activeElement.classList.contains('task-followup') ? 'task-followup' : 'task-card' } : null;
  // 좁은 화면의 작업대 서랍에서도 채움 복구 버튼은 가장 최근 보류 작업 하나에만 둡니다(넓은 화면은 CSS가 모두 테두리로 둡니다).
  const latestHeldTaskId = recent.find(({ task }) => task.status === 'blocked' && canEnableRetry(task))?.task.id;
  // 제목이 같은 작업이 여럿이면 분 단위 시각이 겹칠 수 있어 초까지 적어 서로 구분합니다.
  const titleCount = new Map();
  for (const { task } of recent) titleCount.set(task.title, (titleCount.get(task.title) || 0) + 1);
  list.replaceChildren(...recent.map(({ task, last }) => {
    const row = button('task-card', undefined, () => openTaskSplit(task.id));
    row.dataset.taskId = task.id;
    const step = steps.get(task.id);
    const waiting = step?.state === 'waiting';
    const needsReview = step ? step.attention : retryable.has(task.status);
    const mark = node('span', 'task-mark' + (needsReview ? ' needs-review' : ''));
    mark.setAttribute('aria-hidden', 'true');
    mark.append(createStatusIcon(step?.state || task.status, 14));
    // 작업 카드(T1): 제목, [담당 · 상태 · 모델 · 마지막 시각] 한 줄, 마지막 메시지 한 줄입니다. 카드 전체를 누르면 스플릿 보기가 열립니다.
    const info = node('span', 'task-info');
    // 메타는 [담당 · 상태 · 모델] 줄과 시각 줄입니다. 좁은 작업대에서 가운데가 말줄임으로 잘리지 않게 시각을 다음 줄로 내립니다.
    const metaText = step
      ? [assignedName(task), waiting ? '선행 단계 대기' : step.state === 'ready' ? '재개 가능' : taskStates[task.status],
        task.phase === 'verify' && '검증', task.recoveries > 0 && '자동 재연결 ' + task.recoveries + '회', task.attempts > 1 && task.attempts + '회 실행', modelText(task.model)].filter(Boolean).join(' · ')
      : [assignedName(task), taskStates[task.status], modelText(task.model)].filter(Boolean).join(' · ');
    const at = last?.at || task.createdAt;
    const when = step && !last ? '' : titleCount.get(task.title) > 1 ? runDateSeconds(at) : runDate(at);
    const meta = node('span', 'task-meta');
    meta.append(node('span', 'task-meta-text', metaText));
    if (when) meta.append(node('span', 'task-time', when));
    meta.title = [metaText, when].filter(Boolean).join(' · ');
    const title = node('span', 'task-title');
    if (step) title.append(node('span', 'workflow-number', step.number + '. '));
    title.append(task.title);
    info.append(title, meta);
    const blocked = task.status === 'blocked' && !waiting && step?.state !== 'ready';
    if (blocked) info.append(node('span', 'task-reason', blockedReasonLine(task)));
    if (last) {
      const who = senderName(last);
      const preview = node('span', 'task-preview', (who === assignedName(task) ? '' : who + ': ') + last.text.replace(/\s+/gu, ' ').slice(0, 160));
      preview.title = who + ' · ' + runDate(last.at);
      info.append(preview);
    }
    row.append(mark, info);
    // 확인이 필요한 줄(!: 실패·중단됨·확인 필요)은 넓은 화면에서도 이어서 지시를 늘 보입니다(5C2).
    const li = node('li', 'task-item' + (needsReview ? ' needs-review' : '') + (blocked ? ' is-blocked' : '') + (splitTaskId === task.id ? ' is-selected' : ''));
    if (step) {
      li.classList.add('workflow-item');
      if (step.state === 'running') row.setAttribute('aria-current', 'step');
    }
    const followup = button('quiet-button task-followup', '이어서 지시', () => selectTarget(task.id, true));
    followup.dataset.taskId = task.id;
    followup.setAttribute('aria-label', task.title + ' 이어서 지시');
    // 모든 작업은 본문을 전체 폭으로 두고 버튼 줄을 본문 아래에 둡니다. 보류 작업은 그 줄 앞에 복구 버튼(권한 때문일 때,
    // 사용자가 누를 때만 방 설정이 바뀜)을 둡니다.
    const actions = node('div', 'task-actions');
    if (blocked && canEnableRetry(task)) actions.append(enableRetryButton(task, 'task-enable-retry', task.id === latestHeldTaskId));
    if (waiting) {
      for (const id of step.pending) {
        const dep = byStep.get(id);
        if (!dep) {
          actions.append(node('span', 'task-reason', '선행 단계를 찾을 수 없습니다.'));
          continue;
        }
        const link = button('workflow-deps', '↳ ' + dep.number + '단계 ' + dep.task.title, () => openTaskSplit(dep.task.id));
        link.title = '선행 단계 보기 · ' + dep.task.title;
        actions.append(link);
      }
    } else actions.append(followup);
    li.append(row, actions);
    return li;
  }));
  if (focused) list.querySelector('.' + focused.role + '[data-task-id="' + CSS.escape(focused.id) + '"]')?.focus({ preventScroll: true });
}

function approvalTraceHistory(request, task) {
  const runId = room?.run?.id;
  const entries = [...(room?.entries || []), ...(task?.messages || [])];
  for (let i = entries.length - 1; i >= 0; i -= 1) {
    const e = entries[i];
    if (!e || !Array.isArray(e.trace) || !e.trace.length) continue;
    if (runId && e.runId && e.runId !== runId) continue;
    if (request.agent && e.author !== request.agent) continue;
    if (request.taskId && e.taskId && e.taskId !== request.taskId) continue;
    return e.trace.slice(-4);
  }
  return [];
}

function renderMcpPermissions(container, taskId) {
  const area = $(container);
  const requests = running() ? (room.run.mcpPermissions || []).filter(request => !taskId || request.taskId === taskId) : [];
  area.hidden = requests.length === 0;
  const signature = requests.map(request => {
    const task = taskById(request.taskId);
    return `${request.id}:${approvalTraceHistory(request, task).length}`;
  }).join();
  if (area.dataset.signature === signature) return;
  area.dataset.signature = signature;
  const roomId = room?.id;
  area.replaceChildren(...requests.map(request => {
    const card = node('div', 'mcp-permission');
    const info = node('div', 'us-approval-body');
    const agent = people[request.agent]?.name || '참여자';
    const task = taskById(request.taskId);
    const titleRow = node('div', 'mcp-permission-title-row');
    const capability = request.kind === 'capability' ? request.capability : '';
    if (capability) card.classList.add('is-capability');
    titleRow.append(createStatusIcon('approval', 14), node('span', 'mcp-badge', capability === 'userAction' ? '확인 필요' : '승인 필요'));
    if (capability === 'userAction') {
      titleRow.append(node('strong', '', agent + '의 확인 요청'));
      info.append(titleRow, node('p', 'mcp-permission-why', request.why || ''));
      info.append(node('p', 'field-hint', '직접 마친 뒤 ‘완료하고 계속’을 누르면 이어서 작업합니다.'));
    } else if (capability) {
      titleRow.append(node('strong', '', agent + '의 권한 요청'), node('span', 'mcp-capability-name', capabilityLabels[capability] || capability));
      info.append(titleRow, node('p', 'mcp-permission-why', request.why || ''));
      info.append(node('p', 'field-hint', '허용하면 같은 작업을 새 권한으로 이어서 실행합니다.'));
    } else if (request.kind === 'computer') {
      titleRow.append(node('strong', '', agent + '의 앱 사용 요청'));
      info.append(titleRow, node('code', 'mcp-tool-name', request.tool));
    } else if (commandKinds[request.kind]) {
      // 명령은 잘라 보이지 않습니다. 계속 허용하면 이 문자열과 똑같은 명령만 다시 묻지 않습니다.
      titleRow.append(node('strong', '', agent + '의 ' + commandKinds[request.kind] + ' 요청'));
      info.append(titleRow, node('code', 'mcp-tool-name mcp-command', request.tool));
      // 실행 폴더가 작업 폴더가 아니면(또는 확인하지 못했으면) 그 사실과 폴더를 함께 보여 줍니다.
      if (request.onceReason === 'cwd-other' || request.onceReason === 'cwd-unknown') {
        info.append(node('p', 'mcp-permission-why', request.onceReason === 'cwd-other'
          ? '실행 폴더(프로젝트 폴더 아님): ' + (request.runDir || '')
          : '실행 폴더를 확인하지 못했습니다' + (request.runDir ? ': ' + request.runDir : '.')));
      }
      const onceHints = {
        'local-command': '이 명령은 이번만 허용할 수 있습니다.',
        'cwd-other': '프로젝트 폴더가 아닌 곳에서 실행하는 명령이라 이번만 허용할 수 있습니다.',
        'cwd-unknown': '실행 폴더를 확인하지 못해 이번만 허용할 수 있습니다.',
        outside: '프로젝트 폴더 밖을 가리키는 경로가 있어 이번만 허용할 수 있습니다.',
      };
      info.append(node('p', 'field-hint', request.rememberable === true
        ? '계속 허용하면 이 방에서 위 명령과 똑같은 명령만 다시 묻지 않습니다. 다른 명령은 그때마다 묻습니다.'
        : request.commandUnknown === true
          ? '실행할 명령을 확인하지 못해 이번만 허용할 수 있습니다.'
          : onceHints[request.onceReason] || '여러 명령을 이은 명령이라 이번만 허용할 수 있습니다.'));
    } else {
      titleRow.append(node('strong', '', agent + '의 MCP 실행 요청'));
      info.append(titleRow, node('code', 'mcp-tool-name', request.server + ' / ' + request.tool));
    }
    if (!taskId && task) {
      const asked = node('p', 'field-hint mcp-permission-task');
      asked.append(node('span', 'mcp-permission-task-label', '시킨 일: '), node('span', '', task.title));
      info.append(asked);
    }
    const traceHistory = approvalTraceHistory(request, task);
    if (traceHistory.length) {
      const historyBox = document.createElement('details');
      historyBox.className = 'us-approval-history';
      const summary = node('summary', 'us-approval-history-summary', `이전 실행 단계 ${traceHistory.length}건`);
      const timeline = node('ul', 'us-timeline-list trace-list');
      timeline.replaceChildren(...traceHistory.map(ev => {
        const li = node('li', 'trace-item us-timeline-item');
        const dot = node('span', 'trace-dot');
        dot.setAttribute('aria-hidden', 'true');
        li.append(dot, node('span', 'trace-label', ev.label || '단계'));
        if (ev.detail) {
          const detail = node('span', 'trace-detail', ev.detail);
          detail.title = ev.detail;
          li.append(detail);
        }
        return li;
      }));
      historyBox.append(summary, timeline);
      info.append(historyBox);
    }
    const error = node('p', 'form-error');
    error.setAttribute('role', 'alert');
    info.append(error);
    const actions = node('div', 'mcp-permission-actions');
    async function decide(allow, remember = false) {
      for (const control of actions.children) control.disabled = true;
      error.textContent = '';
      try {
        await api(route(roomId) + '/mcp-permission', remember ? { id: request.id, allow, remember } : { id: request.id, allow });
        if (room?.id === roomId && stream?.readyState !== EventSource.OPEN) {
          const latest = await api(route(roomId));
          if (room?.id === roomId) {
            room = latest;
            render();
          }
        }
      } catch (failure) {
        error.textContent = failure.message;
        for (const control of actions.children) control.disabled = false;
      }
    }
    if (capability === 'userAction') {
      actions.append(button('secondary', '건너뛰기', () => decide(false)), button('primary', '완료하고 계속', () => decide(true)));
      card.append(info, actions);
      return card;
    }
    if (capability) {
      const remember = button('secondary', '이 방에서 계속 허용', () => decide(true, true));
      remember.title = '이 방 설정에서 ' + (capabilityLabels[capability] || capability) + '을(를) 켭니다. 방 설정에서 다시 끌 수 있습니다.';
      actions.append(button('secondary', '거절', () => decide(false)), remember, button('primary', '이번 실행만 허용', () => decide(true)));
      card.append(info, actions);
      return card;
    }
    actions.append(button('secondary', '거절', () => decide(false)));
    // 서버가 도구를 확실히 구분한 요청에만 계속 허용을 보입니다. 컴퓨터 사용과 이름 없는 도구는 이번만 허용합니다.
    if (request.rememberable === true && request.kind !== 'computer') {
      const remember = button('secondary', '이 방에서 계속 허용', () => decide(true, true));
      remember.title = commandKinds[request.kind]
        ? '앱을 다시 시작할 때까지 이 방에서 ' + agent + '의 똑같은 명령을 묻지 않습니다.'
        : '앱을 다시 시작할 때까지 이 방에서 ' + agent + '의 같은 도구 실행을 묻지 않습니다.';
      actions.append(remember);
    }
    actions.append(button('primary', '이번만 허용', () => decide(true)));
    card.append(info, actions);
    return card;
  }));
}

// 명령 실행·백그라운드 서버 요청의 카드 제목입니다.
const commandKinds = { shell: '명령 실행', daemon: '백그라운드 서버 실행' };

// 계속 허용 목록의 표시 이름입니다. 명령은 키 앞의 구분자(run:, bg:)를 떼고 명령 전체를 보입니다.
function allowedToolLabel(item) {
  const command = /^(?:run|bg):(.+)$/su.exec(String(item.tool || ''))?.[1];
  return item.server + ' / ' + (command || item.tool);
}

function renderMcpAllowed() {
  const section = $('mcp-allowed-section');
  const list = $('mcp-allowed-list');
  const allowed = Array.isArray(room?.mcpAllowed) ? room.mcpAllowed : [];
  section.hidden = !allowed.length;
  statusText($('mcp-allowed-count'), String(allowed.length));
  const roomId = room?.id;
  const signature = JSON.stringify([roomId, allowed]);
  if (list.dataset.signature === signature) return;
  const focused = list.contains(document.activeElement) ? document.activeElement.dataset.key : '';
  list.dataset.signature = signature;
  $('mcp-allowed-error').textContent = '';
  list.replaceChildren(...allowed.map(item => {
    const li = node('li', 'mcp-allowed-item');
    const info = node('div', 'mcp-allowed-info');
    const agent = people[item.agent]?.name || '참여자';
    info.append(node('span', 'mcp-allowed-agent', agent), node('code', 'mcp-tool-name', allowedToolLabel(item)));
    const key = JSON.stringify([item.agent, item.server, item.tool]);
    const release = button('member-reset', '허용 해제', async () => {
      release.disabled = true;
      $('mcp-allowed-error').textContent = '';
      try {
        const updated = await api(route(roomId) + '/mcp-allowed', { agent: item.agent, server: item.server, tool: item.tool });
        if (room?.id === roomId) {
          room = updated;
          render();
        }
      } catch (failure) {
        $('mcp-allowed-error').textContent = failure.message;
        release.disabled = false;
      }
    });
    release.dataset.key = key;
    release.setAttribute('aria-label', `${agent}의 ${allowedToolLabel(item)} 계속 허용 해제`);
    li.append(info, release);
    return li;
  }));
  // 해제한 항목 대신 남은 항목으로, 목록이 비면 로스터의 첫 참여자로 초점을 옮깁니다.
  if (focused) (list.querySelector('[data-key="' + CSS.escape(focused) + '"]') || list.querySelector('button')
    || $('members').querySelector('button:not(:disabled)'))?.focus();
}

function renderComputerOption(id, eligible, active) {
  const input = $(id);
  const label = $(id + '-label');
  const available = links.some(item => item.installed);
  const savedOn = Boolean(room && !room.demo && room.computerUse);
  if (window.quorumNativeClassic) {
    const main = id === 'computer-use' && !composerTaskId;
    const canSet = main && eligible && nativeBrowserAvailable(room);
    const inUse = main && active;
    label.hidden = !canSet && !inUse;
    label.classList.toggle('active', inUse);
    label.title = nativeBrowserHint;
    input.setAttribute('aria-description', nativeBrowserHint);
    input.hidden = inUse;
    input.checked = canSet && savedOn;
    input.disabled = !canSet || inUse || savingComputerUse || sending || running() || awaitingRun();
    statusText($(id + '-text'), inUse ? '전용 Chrome 사용 중' : '컴퓨터 사용');
    return input.checked && !input.disabled;
  }
  const needsApproval = active && room.run.mcpPermissions?.some(request => request.kind === 'computer');
  label.hidden = !eligible && !active;
  label.classList.toggle('active', active);
  label.title = available ? '에이전트 전용 Chrome 창(독립 가상 마우스 · 사용자 커서 비간섭)' : checking ? '연결 상태를 확인하는 중입니다.' : '설치된 에이전트 CLI를 확인하세요.';
  input.hidden = active;
  input.checked = Boolean(eligible && savedOn);
  input.disabled = !eligible || (!available && !checking) || active || sending || running();
  statusText($(id + '-text'), needsApproval ? '앱 승인 대기' : active ? '컴퓨터 사용 중' : savedOn ? '컴퓨터 사용 켜짐' : '컴퓨터 사용');
  return !active && input.checked;
}

function activityFor(id, taskId) {
  const run = room.run;
  if (!run) return undefined;
  const permission = run.mcpPermissions?.find(item => item.agent === id && (taskId === undefined || item.taskId === taskId));
  if (permission) {
    const label = permission.kind === 'computer' ? '앱 승인 대기'
      : permission.kind === 'capability' ? (permission.capability === 'userAction' ? '사용자 확인 대기' : '권한 승인 대기') : '도구 승인 대기';
    return { label };
  }
  const activity = run.progress?.[id];
  if (activity && (taskId === undefined || activity.taskId === taskId)) return activity;
  if (taskId === undefined && run.agents?.[id]) return { label: run.agents[id] };
}

function setActivityAge(element, activity) {
  const queued = activity?.kind === 'queued';
  const timestamp = queued ? activity.since : activity?.updatedAt;
  element.hidden = !timestamp || finishedActivity.has(activity.kind);
  element.dataset.timestamp = element.hidden ? '' : timestamp;
  element.dataset.age = queued ? 'queued' : 'signal';
}

function renderProgressTimes() {
  const now = Date.now();
  for (const element of document.querySelectorAll('[data-age][data-timestamp]:not([hidden])')) {
    const timestamp = Date.parse(element.dataset.timestamp);
    if (!Number.isFinite(timestamp)) {
      statusText(element, '');
      continue;
    }
    const elapsed = elapsedLabel(now - timestamp);
    // run: 요청 전체(상태 상자 머리줄), task: 이 과제를 시작한 뒤(카드), signal: 담당자의 마지막 활동 뒤(상태 상자 줄),
    // signal-head: 620px 이하에서 머리줄로 올린 가장 최근 활동 시각.
    const labels = { run: '전체 ' + elapsed, queued: elapsed + '째', task: elapsed + '째', signal: '마지막 활동 ' + elapsed + ' 전', 'signal-head': '활동 ' + elapsed + ' 전' };
    statusText(element, labels[element.dataset.age]);
  }
}

// 지금 하는 일(활동 + 대상)을 한 칸에 넣습니다. 대상(파일 이름·명령)은 textContent로만 넣고 전체는 title로 봅니다.
// 순서는 layout-rules.js activityText와 같습니다: '파일 수정 중 page.tsx' 또는 'page.tsx 수정 후 생각 중'.
// 폭이 모자라면 대상(파일 이름·명령)만 말줄임하고 활동 낱말('수정 후 생각 중')은 늘 다 보입니다(.has-target).
// 활동 낱말이 지금 상태를 말하므로, 잘려서 '수정 …'처럼 다른 뜻으로 읽히지 않게 합니다.
function appendActivity(element, parts) {
  if (!parts) return;
  if (!parts.target) {
    element.append(parts.label);
    return;
  }
  element.classList.add('has-target');
  const target = node('span', 'run-live-target', parts.target.text);
  if (parts.target.title !== parts.target.text) target.title = parts.target.title;
  if (parts.after) element.append(target, node('span', 'run-live-words', ' ' + parts.after + ' ' + parts.label));
  else element.append(node('span', 'run-live-words', parts.label + ' '), target);
}

// 이번 실행에서 과제를 맡은 담당자의 턴 메시지(하위 세션)와 공용 대화의 결과 메시지입니다.
const taskTurn = (task, run) => task.messages?.findLast(item => item.author === task.agent && item.runId === run.id);
const taskResult = (task, run) => room.messages.find(item => item.taskId === task.id && item.runId === run.id && !item.pending);

// 끝난 과제의 걸린 시간(담당 턴 시작 → 결과 메시지)입니다. 모르면 빈 글자입니다.
function taskDuration(task, run) {
  const started = Date.parse(taskTurn(task, run)?.at);
  const ended = Date.parse(taskResult(task, run)?.at);
  return Number.isFinite(started) && Number.isFinite(ended) ? elapsedLabel(ended - started) : '';
}

// 공용 대화의 과제 결과 메시지에 붙일 차례와 상태·걸린 시간입니다. 실행 기록(room.run·room.history)에서 찾고,
// 찾지 못하면(예전 기록) 차례 없이 상태만 씁니다.
function taskResultBadge(entry) {
  const run = room?.run?.id === entry.runId ? room.run : (room?.history || []).find(item => item.id === entry.runId);
  const task = taskById(entry.taskId);
  const runResult = run?.taskResults?.find(item => item.id === entry.taskId);
  const list = run ? runTasks(run, room.tasks) : [];
  const index = list.findIndex(item => item.id === entry.taskId);
  const started = Date.parse(task && run ? taskTurn(task, run)?.at : '');
  const ended = Date.parse(entry.at);
  const duration = Number.isFinite(started) && Number.isFinite(ended) && ended >= started ? elapsedLabel(ended - started) : '';
  return resultBadge({ entry, task, taskStatus: entry.taskStatus || runResult?.status, order: index + 1, total: list.length, duration });
}

// 과제 담당자의 진행 상태입니다. 승인 대기면 그 안내를 지금 하는 일로 씁니다.
function taskProgress(task) {
  const activity = activityFor(task.agent, task.id);
  if (activity && !activity.kind) return { label: activity.label, kind: 'approval', taskId: task.id };
  return activity;
}

// 긴 계획은 실제 단계 수만큼 표시합니다. 클릭하면 같은 계획의 전체 목록을 엽니다.
function renderWorkflowRail(host, plan) {
  const sig = JSON.stringify(plan.steps.map(({ task, state }) => [task.id, task.title, state]));
  if (host.dataset.signature === sig) return;
  host.dataset.signature = sig;
  const view = host.querySelector('.workflow-rail') || button('workflow-rail', '', showCurrentPlan);
  const track = node('span', 'workflow-track');
  track.setAttribute('aria-hidden', 'true');
  for (const { task, number, state } of plan.steps) {
    const segment = node('span', 'workflow-segment is-' + state);
    const label = state === 'waiting' ? '선행 단계 대기' : state === 'ready' ? '재개 가능' : taskStates[state];
    segment.title = number + '단계 · ' + task.title + ' · ' + label;
    track.append(segment);
  }
  const label = plan.issues.length ? '확인 필요 ' + plan.issues.length + '개 · 계획 보기' : '계획 보기';
  view.replaceChildren(track, node('span', 'workflow-link', label + ' ›'));
  view.setAttribute('aria-label', plan.done + '/' + plan.total + '단계 완료 · ' + label);
  if (view.parentNode !== host) host.replaceChildren(view);
}

function renderLiveProgress() {
  const panel = $('room-progress');
  const list = $('run-live-agents');
  const railHost = $('run-live-rail');
  const run = running() ? room.run : undefined;
  const accepted = awaitingRun();
  // 검토 결과는 종료 뒤에도 남기되 다음 요청을 보내는 동안 이전 실행 수치를 보이지 않습니다.
  renderReviewProgress($('review-progress'), sending || accepted ? undefined : room?.run);
  panel.hidden = !room || (!run && !sending && !accepted);
  if (panel.hidden) {
    if (railHost) railHost.hidden = true;
    return;
  }
  const monitor = $('run-health');
  const healthSignals = executionHealth(run);
  monitor.hidden = !healthSignals.length;
  const signatureHealth = JSON.stringify(healthSignals);
  if (monitor.dataset.signature !== signatureHealth) {
    monitor.dataset.signature = signatureHealth;
    monitor.replaceChildren(...healthSignals.map(({ agent, state, label, at, hint }) => {
      const chip = node('span', 'run-health-chip');
      chip.dataset.state = state;
      chip.title = hint;
      chip.append(node('strong', '', people[agent]?.name || agent), node('span', '', label));
      if (at && ['approval', 'stalled', 'delayed'].includes(state)) {
        const age = node('span', 'run-health-age');
        age.dataset.age = state === 'approval' ? 'queued' : 'signal';
        age.dataset.timestamp = at;
        chip.append(age);
      }
      return chip;
    }));
  }
  const duration = $('run-live-elapsed');
  duration.dataset.age = 'run';
  duration.dataset.timestamp = run?.startedAt || (accepted ? acceptedRun.at : '');
  // 순차 계획에서는 현재 단계만 펼치고 전체 단계 수와 완료 수는 진행 막대에 표시합니다.
  const tasks = run ? runTasks(run, room.tasks) : [];
  const plan = run?.workflowId && tasks.length ? workflowProgress(tasks) : null;
  if (railHost) {
    railHost.hidden = false;
    if (plan) renderWorkflowRail(railHost, plan);
    else renderGenerationRail(railHost, { run, tasks, active: Boolean(run || sending || accepted) });
  }
  const count = $('run-live-count');
  const stage = plan?.current && run.status === 'running' && run.stage?.startsWith('단계 진행 중')
    ? plan.current.number + '단계 진행 중' : liveStageText(run?.stage);
  statusText($('run-live-stage'), stage || (accepted ? '요청 접수 · 실행 상태 확인 중' : '요청 보내는 중'));
  statusText(count, plan ? plan.done + '/' + plan.total + '단계 완료' : taskCount(tasks));
  count.hidden = !count.textContent;
  const nextIndex = tasks.findIndex(task => task.status === 'queued');
  const visibleTasks = plan ? plan.executing.map(step => step.task) : tasks;
  const taskRows = visibleTasks.map((task, index) => {
    const progress = taskProgress(task);
    return { id: task.agent, task, progress, row: taskRow({ task, order: index + 1, next: index === nextIndex, progress, duration: plan ? '' : taskDuration(task, run) }) };
  });
  const shown = visibleTaskRows(taskRows.map(item => item.row.state));
  // 과제와 상관없는 활동(진행자 판단·결과 정리·논의 답변)은 참여자 줄로 둡니다. 과제가 있으면 끝났거나 대기 중인 참여자 줄은 뺍니다.
  const taskIds = new Set(tasks.map(task => task.id));
  const agentRows = run ? agentIds.flatMap(id => {
    const activity = activityFor(id);
    if (!activity) return [];
    if (tasks.length && (taskIds.has(run.progress?.[id]?.taskId) || finishedActivity.has(activity.kind) || activity.kind === 'queued')) return [];
    return [{ id, activity }];
  }) : [];
  const rows = [...shown.indexes.map(index => taskRows[index]), ...agentRows];
  // 620px 이하: 보이는 줄 가운데 가장 최근 활동 시각을 머리줄 '· 활동 0초 전'으로 보입니다.
  const signals = rows.map(item => item.task ? item.row.signal && item.progress?.updatedAt
    : !finishedActivity.has(item.activity.kind) && item.activity.kind !== 'queued' && item.activity.updatedAt).filter(Boolean);
  const latest = signals.reduce((last, at) => Date.parse(at) > Date.parse(last || 0) ? at : last, '');
  const signal = $('run-live-signal');
  signal.hidden = !narrowScreen.matches || !latest;
  signal.dataset.age = 'signal-head';
  signal.dataset.timestamp = signal.hidden ? '' : latest;
  const signature = JSON.stringify([rows.map(item => [item.id, item.task?.id, item.row, item.progress?.updatedAt, item.activity]), shown.hidden, narrowScreen.matches]);
  if (list.dataset.signature !== signature) {
    list.dataset.signature = signature;
    const items = rows.map(item => item.task ? taskLiveRow(item) : agentLiveRow(item.id, item.activity));
    if (shown.hidden) items.push(node('li', 'run-live-agent run-live-more', '외 ' + shown.hidden + '개는 작업 탭에서 확인할 수 있습니다'));
    list.replaceChildren(...items);
  }
  renderProgressTimes();
}

// 마지막 활동 시각('마지막 활동 3초 전')은 넓은 화면에서 줄 오른쪽 칸입니다. 620px 이하에서는 줄에 두지 않고
// 머리줄 오른쪽 '전체 23초 · 활동 0초 전'으로 올려, 줄 전체 폭을 지금 하는 일에 줍니다(renderLiveProgress).
function placeAge(row, age) {
  if (!narrowScreen.matches) row.append(age);
}

function agentLiveRow(id, activity) {
  const row = node('li', 'run-live-agent' + (finishedActivity.has(activity.kind) || activity.kind === 'queued' ? '' : ' is-running'));
  const status = node('span', 'run-live-activity');
  const doing = node('span', 'run-live-doing');
  const phase = activityPhases[activity.phase];
  if (phase) doing.append(node('span', 'run-live-phase', phase + ' · '));
  const parts = activityParts(activity) || { label: activity.label, target: null, after: '' };
  appendActivity(doing, parts);
  status.append(doing);
  const age = node('span', 'run-live-age');
  setActivityAge(age, activity);
  row.title = people[id].name + ' · ' + (phase ? phase + ' · ' : '') + activityText(parts) + (parts.target ? '\n' + parts.target.title : '');
  row.append(node('span', 'run-live-agent-name', people[id].name), status);
  placeAge(row, age);
  return row;
}

function taskLiveRow({ id, task, progress, row: data }) {
  const row = node('li', 'run-live-agent is-task is-' + data.state);
  const status = node('span', 'run-live-activity');
  const title = node('span', 'run-live-title', data.title);
  const doing = node('span', 'run-live-doing');
  if (data.activity) appendActivity(doing, data.activity);
  else doing.append(data.status);
  status.append(title, node('span', 'run-live-phase', ' · '), doing);
  const age = node('span', 'run-live-age');
  if (data.signal) setActivityAge(age, progress);
  else age.hidden = true;
  const now = data.activity ? activityText(data.activity) : data.status;
  row.title = [people[id].name, data.title, now].filter(Boolean).join(' · ') + (data.activity?.target ? '\n' + data.activity.target.title : '');
  row.dataset.taskId = task.id;
  row.append(node('span', 'run-live-agent-name', people[id].name), status);
  placeAge(row, age);
  return row;
}

// 대화의 진행 중 과제 카드입니다. 진행자가 과제를 나누면 과제마다 대화 맨 아래에 카드가 생기고,
// 과제가 끝나 결과 메시지가 올라오면 카드는 사라지고 그 자리에 결과 메시지가 옵니다(같은 내용을 두 번 보이지 않습니다).
// 실행이 끝났는데 시작하지 못한 과제는 '시작 전 중단' 카드로 남습니다. 모두 room 데이터에서 다시 그리므로 새로고침해도 같습니다.
function liveTaskNode(task) {
  const article = node('article', 'message live-task ' + task.agent);
  article.dataset.taskId = task.id;
  const content = node('div', 'message-content');
  const head = node('div', 'message-head');
  head.append(
    node('strong', 'message-author', assignedName(task)),
    node('span', 'message-role live-task-order'),
    node('span', 'message-activity live-task-state'),
    node('span', 'message-time live-task-age'),
  );
  // 코덱이 컴퓨터 사용으로 하는 과제는 결과 메시지와 같은 자리에 '컴퓨터 사용'을 둡니다(과제를 만들 때 정해져 바뀌지 않습니다).
  if (task.computerUse) head.append(node('span', 'message-route', '컴퓨터 사용'));
  const label = node('p', 'message-task-label', task.title);
  label.title = task.title;
  const box = node('div', 'live-task-box');
  const trace = node('ul', 'trace-list live-task-trace');
  trace.setAttribute('aria-label', '최근 활동');
  // 쓰는 중인 글: '지금까지 쓴 글' 머리말 뒤에 글의 끝부분(지금 쓰는 곳)을 넓은 화면 1줄, 620px 이하 2줄에 맞춰 보입니다.
  const preview = node('p', 'live-task-preview');
  preview.append(node('span', 'live-task-writing'), ' ', node('span', 'live-task-preview-text'));
  box.append(trace, preview);
  const link = button('message-task quiet-button', '스플릿 보기', () => openTaskSplit(task.id));
  link.setAttribute('aria-label', task.title + ' 작업 대화 보기');
  content.append(head, label, box, link);
  article.append(avatar(task.agent), content);
  return article;
}

function renderLiveTasks(follow = false) {
  const area = $('live-tasks');
  const scroll = $('scroll');
  const before = area.offsetHeight + ($('workflow-recovery')?.offsetHeight || 0);
  const run = room?.run;
  const live = running();
  const tasks = run ? runTasks(run, room.tasks) : [];
  const nextIndex = live ? tasks.findIndex(task => task.status === 'queued') : -1;
  const cards = tasks.map((task, index) => {
    // 대기 단계는 계획에서 확인합니다. 재시도 때 건너뛴 완료 단계도 새 메시지처럼 반복하지 않습니다.
    if (run.workflowId && task.status !== 'running') return null;
    const entry = taskTurn(task, run);
    const card = taskCard({
      task, order: index + 1, total: tasks.length, next: index === nextIndex, live, progress: live ? taskProgress(task) : undefined,
      entry, resulted: Boolean(taskResult(task, run)),
    });
    return card && { task, card, entry };
  }).filter(Boolean);
  const paused = !live && run?.workflowId && tasks.some(task => task.status !== 'done');
  let recovery = $('workflow-recovery');
  if (paused && !recovery) {
    recovery = button('workflow-recovery', '', showCurrentPlan);
    recovery.id = 'workflow-recovery';
    area.after(recovery);
  }
  if (recovery) {
    recovery.hidden = !paused;
    if (paused) {
      const plan = workflowProgress(tasks);
      const reason = plan.focus ? plan.focus.number + '단계 · ' + plan.focus.task.title : '남은 단계 확인';
      statusText(recovery, '계획 멈춤 · ' + plan.done + '/' + plan.total + ' 완료 · ' + reason + '  ›');
    }
  }
  const cached = new Map([...area.children].map(child => [child.dataset.taskId, child]));
  // 미리보기 폭을 재려면 칸이 화면에 있어야 하므로 먼저 보입니다.
  area.hidden = !cards.length;
  let previous = null;
  for (const { task, card, entry } of cards) {
    const item = cached.get(task.id) || liveTaskNode(task);
    cached.delete(task.id);
    const expected = previous ? previous.nextSibling : area.firstChild;
    if (expected !== item) area.insertBefore(item, expected);
    previous = item;
    renderAgentPlan(item.querySelector('.live-task-box'), task.agentPlan);
    const signature = JSON.stringify([card, entry?.at]);
    if (item.dataset.signature === signature) continue;
    item.dataset.signature = signature;
    item.classList.toggle('is-active', card.active);
    // 620px 이하에서 대기 카드는 머리 줄 한 줄(담당 · 과제 n/3 · 대기 · 차례)만 보입니다(제목은 화면 읽기 프로그램용으로 남깁니다).
    item.classList.toggle('is-queued', card.state === 'queued');
    const order = item.querySelector('.live-task-order');
    statusText(order, card.order ? (run.workflowId ? '단계 ' : '과제 ') + card.order : '');
    order.hidden = !card.order;
    const state = item.querySelector('.live-task-state');
    statusText(state, card.badge);
    state.classList.toggle('is-idle', !card.active);
    // 대기는 속 빈 원, 완료는 체크, 실패는 × 위험 색, 중단은 네모입니다(진행 중은 기존 점).
    if (card.active) delete state.dataset.state;
    else state.dataset.state = card.state;
    const age = item.querySelector('.live-task-age');
    // 카드의 시간은 이 과제를 시작한 뒤 흐른 시간('7초째')입니다. 상태 상자 머리줄의 '경과'(요청 전체)와 이름을 나눕니다.
    age.hidden = !card.active || !entry?.at;
    age.dataset.age = 'task';
    age.dataset.timestamp = age.hidden ? '' : entry.at;
    const trace = item.querySelector('.live-task-trace');
    trace.hidden = !card.trace.length;
    trace.replaceChildren(...card.trace.map(line => {
      const li = node('li', 'trace-item');
      const dot = node('span', 'trace-dot');
      dot.setAttribute('aria-hidden', 'true');
      li.append(dot, node('span', 'trace-label', line.label));
      if (line.target) {
        const detail = node('span', 'trace-detail', line.target.text);
        detail.title = line.target.title;
        li.append(detail);
      }
      const at = Date.parse(line.at);
      if (Number.isFinite(at)) li.title = clock.format(new Date(at));
      return li;
    }));
    const preview = item.querySelector('.live-task-preview');
    // 머리말은 상태가 아니라 이름입니다(상태 낱말은 카드에 배지 하나뿐).
    statusText(preview.querySelector('.live-task-writing'), card.active ? '지금까지 쓴 글' : '멈추기 전까지 쓴 글');
    preview.dataset.text = card.preview;
    preview.hidden = !card.preview;
    item.querySelector('.live-task-box').hidden = trace.hidden && preview.hidden;
    item.querySelector('.message-task').hidden = !card.openable;
  }
  for (const [, item] of cached) item.remove();
  fitPreviews();
  renderProgressTimes();
  // 맨 아래를 따라가던 중이면 카드 높이가 바뀐 만큼 다시 맨 아래로 갑니다. 위로 올려 읽던 중이면 그대로 둡니다
  // (카드는 대화 맨 아래에만 있으므로 읽던 자리 위쪽 내용은 바뀌지 않습니다).
  if (follow && area.offsetHeight + (recovery?.offsetHeight || 0) !== before) scroll.scrollTop = scroll.scrollHeight;
}

setInterval(renderProgressTimes, 1000);

// 미리보기를 칸 폭에 맞춥니다: 넓은 화면 1줄, 620px 이하 2줄. 넘치면 앞을 단어 경계에서 자르고 '…'를 붙입니다(layout-rules.js fitTail).
// 줄 수는 꼬리표와 글 조각의 줄 상자 위치(getClientRects)로 셉니다. 같은 글·같은 폭이면 다시 재지 않습니다.
function fitPreview(preview) {
  const text = preview.dataset.text || '';
  const span = preview.querySelector('.live-task-preview-text');
  const tag = preview.querySelector('.live-task-writing');
  const lines = narrowScreen.matches ? 2 : 1;
  const width = preview.clientWidth;
  const key = width + ':' + lines + ':' + text;
  if (preview.hidden || !width || preview.dataset.fitted === key) return;
  const lineCount = () => new Set([...tag.getClientRects(), ...span.getClientRects()].map(rect => Math.round(rect.bottom))).size;
  const shown = fitTail(text, candidate => {
    span.textContent = candidate;
    return lineCount() <= lines;
  });
  span.textContent = shown;
  preview.title = shown === text ? '' : text;
  preview.dataset.fitted = key;
}

function fitPreviews() {
  for (const preview of document.querySelectorAll('#live-tasks .live-task-preview')) fitPreview(preview);
}

new ResizeObserver(fitPreviews).observe($('live-tasks'));

function renderSplitTask(force = false, live = false) {
  const task = splitTaskId ? taskById(splitTaskId) : null;
  const showSplit = Boolean(task);
  $('tasks-list-view').hidden = showSplit;
  $('split-task-view').hidden = !showSplit;
  if (!task) return;
  renderMcpPermissions('split-task-mcp-permissions', task.id);
  statusText($('split-task-title'), task.title);
  statusText($('split-task-meta'), assignedName(task) + ' · ' + (taskStates[task.status] || task.status) +
    (task.attempts > 1 ? ' · ' + task.attempts + '회 실행' : '') + (room.demo ? ' · 데모' : ''));
  statusText($('split-task-model'), modelText(task.model));
  $('split-task-model').hidden = !modelText(task.model);
  const taskCtx = contextSummary(task.context);
  const ctxEl = $('split-task-context');
  ctxEl.hidden = !taskCtx;
  if (taskCtx) {
    ctxEl.className = 'field-hint session-context is-' + taskCtx.level;
    statusText(ctxEl, '컨텍스트 · ' + taskCtx.text);
    ctxEl.title = taskCtx.title;
  }
  $('split-reset-session').hidden = Boolean(room.demo || !hasTaskSession(task));
  $('split-reset-session').disabled = running() || sending || taskRetrying;
  $('split-task-recovery').hidden = !retryable.has(task.status);
  $('split-retry-task').hidden = !room.demo && !room.workspace;
  $('split-retry-task').disabled = taskRetrying || sending || running() || Boolean(task.pendingIntegration);
  $('split-retry-task').textContent = task.workflowId ? '남은 단계 이어서 실행' : '다시 시도';
  $('split-resolve-task').hidden = Boolean(room.demo || task.commandGate || (task.workflowId && task.phase === 'verify') || task.pendingIntegration);
  $('split-resolve-task').disabled = taskRetrying || sending || running();
  renderTaskReadOnly('split-task', task);
  const thisTaskRunning = isTaskRunning(room.run, task);
  renderComputerOption('split-task-computer-use', !room.demo,
    Boolean(thisTaskRunning && room.run.computerUse));
  $('split-task-send').disabled = sending || running() || awaitingRun();
  $('split-task-stop').hidden = !thisTaskRunning;
  $('split-task-stop').disabled = room.run?.status === 'stopping';
  const activity = thisTaskRunning ? activityFor(task.agent, task.id) : undefined;
  statusText($('split-task-status'), running()
    ? thisTaskRunning ? activity?.label || room.run.stage : '이 방의 실행이 끝나면 보낼 수 있습니다.'
    : awaitingRun() && acceptedRun.taskId === task.id ? '요청 접수 · 실행 상태 확인 중'
    : sending ? '요청 보내는 중' : '');
  setActivityAge($('split-task-age'), activity);
  const pane = $('split-task-messages');
  if (live && patchLiveFeed(pane, pane, task.id)) return;
  const last = lastTaskMessage(task);
  renderFeed(pane, task.messages, pane, force, last?.id, false, task.id);
  if (!task.messages.length) {
    const empty = node('p', 'field-hint', '이 작업에는 아직 대화가 없습니다.');
    empty.dataset.id = 'empty-split-task';
    pane.append(empty);
  }
}

function renderTask(force = false, live = false) {
  renderSplitTask(force, live);
  if (!$('task-dialog').open && !force) return;
  const task = taskById(sessionTaskId);
  if (!task) return;
  renderMcpPermissions('task-mcp-permissions', task.id);
  $('task-dialog-title').textContent = task.title;
  $('task-dialog-meta').textContent = assignedName(task) + ' · ' + taskStateLabel(task.status, sessionRunStatus) +
    (task.computerUse ? ' · 컴퓨터 사용' : '') +
    (task.attempts > 1 ? ' · ' + task.attempts + '회 실행' : '') + (room.demo ? ' · 데모' : '');
  statusText($('task-dialog-model'), modelText(task.model));
  $('task-dialog-model').hidden = !modelText(task.model);
  const taskCtx = contextSummary(task.context);
  const ctxEl = $('task-dialog-context');
  ctxEl.hidden = !taskCtx;
  if (taskCtx) {
    ctxEl.className = 'field-hint session-context is-' + taskCtx.level;
    statusText(ctxEl, '컨텍스트 · ' + taskCtx.text);
    ctxEl.title = taskCtx.title;
  }
  $('reset-task-session').hidden = Boolean(room.demo || !hasTaskSession(task));
  $('reset-task-session').disabled = running() || sending || taskRetrying;
  $('task-dialog-meta').title = task.worktree || room.workspace;
  const hasTaskWt = Boolean(task.worktree && !room.demo && room.workspace && task.worktree !== room.workspace);
  $('task-worktree-bar').hidden = !hasTaskWt;
  if (hasTaskWt) {
    statusText($('task-worktree-status'), `작업 사본: ${shortPath(task.worktree)}`);
    $('task-worktree-merge').disabled = running() || sending || taskRetrying;
    $('task-worktree-remove').disabled = running() || sending || taskRetrying;
  }
  statusText($('task-draft-label'), assignedName(task) + '에게 이어서 지시');
  $('task-recovery').hidden = !retryable.has(task.status);
  $('retry-task').hidden = !room.demo && !room.workspace;
  $('retry-task').disabled = taskRetrying || sending || running() || Boolean(task.pendingIntegration);
  $('retry-task').textContent = task.workflowId ? '남은 단계 이어서 실행' : '다시 시도';
  $('resolve-task').hidden = Boolean(room.demo || task.commandGate || (task.workflowId && task.phase === 'verify') || task.pendingIntegration);
  $('resolve-task').disabled = taskRetrying || sending || running();
  renderTaskReadOnly('task', task);
  const thisTaskRunning = isTaskRunning(room.run, task);
  const computer = renderComputerOption('task-computer-use', !room.demo,
    Boolean(thisTaskRunning && room.run.computerUse));
  $('task-send').disabled = sending || running() || awaitingRun();
  $('task-stop').hidden = !thisTaskRunning;
  $('task-stop').disabled = room.run?.status === 'stopping';
  const activity = thisTaskRunning ? activityFor(task.agent, task.id) : undefined;
  statusText($('task-send-status'), running()
    ? thisTaskRunning ? activity?.label || room.run.stage : '이 방의 실행이 끝나면 보낼 수 있습니다.'
    : awaitingRun() && acceptedRun.taskId === task.id ? '요청 접수 · 실행 상태 확인 중'
    : sending ? '요청 보내는 중'
    : computer ? '전용 브라우저 켜짐 — 끌 때까지 에이전트 전용 Chrome 창(독립 마우스)을 사용합니다.' : '');
  setActivityAge($('task-live-age'), activity);
  renderProgressTimes();
  const pane = $('task-messages');
  if (live && patchLiveFeed(pane, pane, task.id)) return;
  const last = lastTaskMessage(task);
  $('task-latest-bar').hidden = !last;
  if (last) statusText($('task-latest-summary'), senderName(last) + ' · ' + runDate(last.at));
  renderFeed(pane, task.messages, pane, force, last?.id, false, task.id);
  if (!task.messages.length) {
    const empty = node('p', 'field-hint', '이 작업에는 아직 대화가 없습니다.');
    empty.dataset.id = 'empty-task';
    pane.append(empty);
  }
}

// 같은 과제의 초안이 세 입력창에 공유되므로 읽기 전용 선택도 같은 범위에 유지합니다.
const readOnlyTasks = new Map();
const taskReadOnlyKey = id => 'quorum:task-readonly:' + draftScope(room.id, id);
function readOnlyTask(id) {
  if (!room || !id) return false;
  const key = taskReadOnlyKey(id);
  if (!readOnlyTasks.has(key)) {
    try { readOnlyTasks.set(key, localStorage.getItem(key) === '1'); } catch {}
  }
  return readOnlyTasks.get(key) === true;
}
function renderTaskReadOnly(prefix, task) {
  $(prefix + '-readonly-label').hidden = !task || (!room.demo && !room.workspace);
  $(prefix + '-readonly').checked = readOnlyTask(task?.id);
}

function renderTargets(task) {
  const select = $('target-task');
  const tasks = room?.tasks || [];
  const signature = JSON.stringify(tasks.map(({ id, title }) => [id, title]));
  if (select.dataset.signature !== signature) {
    select.dataset.signature = signature;
    const shared = node('option', '', '이 세션');
    shared.value = '';
    const existing = node('optgroup');
    existing.label = '기존 작업';
    existing.append(...tasks.toReversed().map(item => {
      const option = node('option', '', people[item.agent].name + ' · ' + item.title);
      option.value = item.id;
      return option;
    }));
    select.replaceChildren(shared, existing);
  }
  select.value = task?.id || '';
  $('composer-target').hidden = !tasks.length;
  $('open-target-task').hidden = !task;
  $('clear-target-task').hidden = !task;
  $('mentions').hidden = Boolean(task);
  renderTaskReadOnly('target', task);
  $('draft').placeholder = !room ? '첫 요청을 먼저 적어도 됩니다' : running() && !room.demo
    ? '실행 중인 작업에 추가 지시를 입력하세요'
    : draftPlaceholder({ agentName: task ? assignedName(task) : '', narrow: narrowScreen.matches });
}

function renderWorktrees(modeValue, task) {
  const picker = $('worktree-picker');
  const select = $('worktree-select');
  const worktrees = gitInfo?.worktrees || [];
  const eligible = Boolean(room && !room.demo && !task && modeValue === 'team' && worktrees.length > 1);
  picker.hidden = !eligible;
  if (!eligible) {
    select.value = '';
    return;
  }
  const sig = JSON.stringify(worktrees.map(w => [w.path, w.branch]));
  if (select.dataset.signature !== sig) {
    select.dataset.signature = sig;
    const def = node('option', '', '기본 프로젝트 (' + (gitInfo.branch || pathBase(room.workspace)) + ')');
    def.value = '';
    const extras = worktrees.filter(w => !w.main).map(w => {
      const label = (w.branch ? w.branch + ' · ' : '') + pathBase(w.path);
      const opt = node('option', '', label);
      opt.value = w.path;
      return opt;
    });
    select.replaceChildren(def, ...extras);
  }
}

const folderHint = '파일을 수정하거나 테스트하려면 프로젝트 폴더를 지정하세요.';
const roomCommands = () => memoryRoomId === room?.id ? roomMemory?.commands || [] : [];

function currentWorkDraft() {
  if (studioPage || !room?.directWorkDraft || memoryRoomId !== room.id || $('computer-use').checked
    || !enabledAgentIds().some(id => byId(links, id) && !isAgentUnavailable(id) && !isAgentQuotaLimited(id))) return;
  return directWorkDraft(room, {
    busy: sending || running() || awaitingRun() || savingComputerUse || composerExtras.isUploading(),
    taskId: composerTaskId, commands: roomCommands(),
  });
}

function renderDirectWorkDraft() {
  const feed = $('messages');
  const existing = feed.querySelector('.message-work-draft');
  const target = currentWorkDraft();
  if (!target) return existing?.remove();
  const { roomId, runId, messageId, inline } = target;
  const article = feed.querySelector('.message[data-msg-id="' + CSS.escape(messageId) + '"]');
  const parent = article?.querySelector(inline ? '.message-content' : '.message-actions');
  if (existing && existing.parentElement === parent && existing.dataset.roomId === roomId && existing.dataset.runId === runId) return;
  existing?.remove();
  if (!parent) return;
  const action = button('message-work-draft ' + (inline ? 'quiet-button message-task' : 'msg-action-btn'), '작업 요청 편집', () => {
    const current = currentWorkDraft();
    if (current?.roomId !== roomId || current.runId !== runId || current.messageId !== messageId) return;
    if (parent.matches(':popover-open')) parent.hidePopover();
    const draft = $('draft');
    if (draft.value || composerExtras.getOutgoingAttachments().length || citationsUi.getCitations(roomId).length) {
      composerError = '작성 중인 내용이 있습니다. 입력창과 첨부, 인용을 비운 뒤 다시 시도하세요.';
      renderComposer();
    } else {
      draft.value = current.value;
      draft.dispatchEvent(new Event('input'));
      draft.setSelectionRange(draft.value.length, draft.value.length);
    }
    draft.focus();
  });
  action.dataset.roomId = roomId;
  action.dataset.runId = runId;
  action.title = '이전에 보낸 요청을 입력창에서 확인하고 수정합니다.';
  parent.append(action);
}

function prefillCommand(name) {
  if (!room || running() || sending || awaitingRun()) return;
  if (composerTaskId) selectTarget('');
  const draft = $('draft');
  const start = commandBodyStart(draft.value, composerCommands(room, roomCommands()));
  draft.value = '/' + name + ' ' + draft.value.slice(start);
  draft.focus();
  draft.setSelectionRange(draft.value.length, draft.value.length);
  draft.dispatchEvent(new Event('input'));
}

function renderRequestTools(task) {
  const needsWorkspace = Boolean(room && !room.demo && !room.workspace);
  const waitingForTeamAnswer = room?.run?.mode === 'team' && room.run.awaitingReply;
  const readOnly = readOnlyTask(task?.id);
  const request = composerRequest($('draft').value, { room, taskId: task?.id, commands: roomCommands(), readOnly });
  renderWorktrees(request.mode, task);
  const computerActive = Boolean(running() && room.run.computerUse);
  const browserWork = window.quorumNativeClassic && !task && nativeBrowserRequest(room, { mode: request.mode, text: request.text });
  const allowComputer = request.allowComputer && (!window.quorumNativeClassic || (!task && ['auto', 'work'].includes(request.mode)));
  const computer = renderComputerOption('computer-use', Boolean(room && !room.demo && allowComputer), computerActive);
  const hint = needsWorkspace ? folderHint
    : readOnly ? '읽기 전용 · + 메뉴에서 변경'
    : computer && window.quorumNativeClassic ? (browserWork ? '작업에 전용 Chrome 창을 사용합니다.' : '전용 Chrome을 사용하려면 /work 뒤에 요청을 입력하세요.')
    : request.hint || (waitingForTeamAnswer && !task ? '질문에 답하면 원래 협업 작업을 이어갑니다.'
      : computer ? '전용 브라우저를 사용합니다.'
      : task ? '이 작업에 이어서 지시합니다.'
      : !room?.run ? t('composer.shortcuts') : '');
  statusText($('composer-hint'), hint);
  $('set-folder').hidden = !needsWorkspace;
}

// 스크립트가 굴리는 화면도 '동작 줄이기'를 따릅니다. styles.css의 규칙은 이 움직임까지 멈추지 못합니다.
const glide = () => (matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth');

// 사용자가 세션을 고르면 바로 이어 쓰게 합니다. 터치 화면에서는 자판이 대화를 가리므로 두지 않습니다.
function startWriting() {
  if (!touchScreen.matches && !document.querySelector('dialog[open]')) focusDraft();
}

function focusDraft() {
  const input = $('draft');
  input.focus();
  input.setSelectionRange(input.value.length, input.value.length);
}

function renderSendControls(uploading) {
  const state = sendControls({
    hasRoom: Boolean(room), demo: room?.demo, running: running(), stopping: room?.run?.status === 'stopping',
    sending, waiting: awaitingRun(), uploading, saving: savingComputerUse, text: $('draft').value.trim(),
  });
  const send = $('send');
  const stop = $('stop');
  // 누른 단추가 꺼지거나 사라지면 초점도 사라져 이어서 친 글을 잃습니다. 그때는 입력란으로 옮깁니다.
  const pressed = document.activeElement;
  const leaving = pressed === send ? state.sendDisabled : pressed === stop && (state.stopHidden || state.stopDisabled);
  send.disabled = state.sendDisabled;
  send.title = state.sendLabel;
  send.setAttribute('aria-label', state.sendLabel);
  if (stop.hidden && !state.stopHidden) stopShownAt = performance.now();
  stop.hidden = state.stopHidden;
  stop.disabled = state.stopDisabled;
  if (leaving) startWriting();
}

function renderComposer() {
  const task = taskById(composerTaskId);
  renderTargets(task);
  composerExtras.renderAttachmentsStrip();
  fitDraft();
  const activeAgents = enabledAgentIds();
  for (const chip of $('mentions').querySelectorAll('.mention-chip[data-agent]')) {
    const enabled = activeAgents.includes(chip.dataset.agent);
    chip.disabled = !enabled;
    chip.classList.toggle('is-disabled', !enabled);
  }
  const attachBtn = $('attach-image-btn');
  const uploadingAttachment = composerExtras.isUploading();
  if (attachBtn) {
    attachBtn.hidden = Boolean(task || room?.demo);
    attachBtn.disabled = !room || room.demo || Boolean(task) || running() || sending || uploadingAttachment;
    statusText(attachBtn, uploadingAttachment ? '업로드 중…' : '이미지·문서 첨부');
  }
  const busy = !room || sending || running() || awaitingRun();
  $('show-commands').disabled = busy;
  renderSendControls(uploadingAttachment);
  renderRequestTools(task);
  renderDirectWorkDraft();
  renderFullAccessToggle();
  syncTerminalToggle();
  citationsUi?.renderChips?.();
  const stage = room?.run?.stage;
  const pendingApproval = Boolean(running() && room?.run?.mcpPermissions?.length);
  const status = uploadingAttachment && !busy ? { text: '파일 업로드 중…' }
    : composeStage({ run: room?.run, entries: room?.messages, busy: running() || awaitingRun() || sending, tasks: room?.run ? runTasks(room.run, room.tasks) : [] });
  $('compose-status').classList.toggle('error', Boolean(composerError || status.error));
  // 과제 요약('과제 2개 완료 · 1개 실패')은 실패 조각만 위험 색이고, 앞의 점도 위험 색입니다.
  $('compose-status').classList.toggle('has-failure', !composerError && Boolean(status.failed));
  // 보류가 있으면 앞의 점 대신 작업 패널·대화와 같은 호박색 느낌표 아이콘을 둡니다(실패가 함께 있으면 실패 색이 먼저입니다).
  const heldMark = !composerError && !status.failed && Boolean(status.held);
  $('compose-status').classList.toggle('has-held', heldMark);
  renderStatusParts($('compose-status'), composerError ? [{ text: composerError }] : status.parts || [{ text: status.text }], heldMark);
  renderLiveProgress();
  // 단계만 비교하면 단계가 같은 방으로 옮겼을 때 이전 방 이름이 남으므로, 지금 방 기준으로 매번 계산해 달라졌을 때만 바꿉니다.
  const title = pageTitle({ name: room?.name, running: running(), approval: pendingApproval, stage });
  if (document.title !== title) document.title = title;
}

// 프로젝트 폴더를 찾지 못하면 어떤 요청도 실행되지 않습니다. 쓰고 나서 거절하지 않도록 대화 위에서 먼저 알립니다.
function syncProjectBanner() {
  $('project-banner').hidden = !room?.workspace || byId(rooms, room.id)?.projectStatus !== 'missing';
}

function syncPlanBanner() {
  const plan = room?.plan;
  const pending = plan?.status === 'pending';
  const banner = $('plan-banner');
  if (!banner) return;
  if (!pending) {
    banner.hidden = true;
    return;
  }
  const inline = $('inline-plan');
  const scroll = $('scroll');
  let inlineVisible = false;
  if (inline && !inline.hidden && scroll) {
    const sRect = scroll.getBoundingClientRect();
    const iRect = inline.getBoundingClientRect();
    inlineVisible = iRect.height > 0 && iRect.top < sRect.bottom - 32 && iRect.bottom > sRect.top + 32;
  }
  banner.hidden = inlineVisible;
  if (!inlineVisible) {
    $('plan-banner-detail').textContent = '하위 작업 ' + plan.tasks.length + '개가 대화 아래에서 실행 대기 중입니다.';
  }
}

function splitPlanWaves(items) {
  const list = Array.isArray(items) ? items : [];
  if (list.length <= 1) return list.length ? [list] : [];
  const present = new Set(list.map(item => item.agent));
  const completed = new Set();
  const remaining = [...list];
  const waves = [];
  while (remaining.length) {
    const ready = remaining.filter(item => {
      const deps = Array.isArray(item.dependsOn) ? item.dependsOn.filter(dep => present.has(dep) && dep !== item.agent) : [];
      return deps.every(dep => completed.has(dep));
    });
    const wave = ready.length ? ready : [remaining[0]];
    waves.push(wave);
    for (const item of wave) {
      completed.add(item.agent);
      const idx = remaining.indexOf(item);
      if (idx >= 0) remaining.splice(idx, 1);
    }
  }
  return waves;
}

function inlinePlanExecutionMeta(plan) {
  const byId = new Map();
  const tasks = Array.isArray(plan?.tasks) ? plan.tasks : [];
  const checked = tasks.filter(t => inlinePlanDrafts.get(t.id)?.checked !== false);
  if (tasks.some(task => task.stepId)) {
    const titles = new Map(tasks.map(task => [task.stepId, task.title]));
    const selected = new Set(checked.map(task => task.stepId));
    const missing = checked.some(task => (task.dependsOn || []).some(id => !selected.has(id)));
    for (const task of checked) {
      const deps = (task.dependsOn || []).map(id => titles.get(id) || id);
      const parallel = Boolean(room?.parallelWorktrees && !room.demo && room.workspace && task.phase !== 'verify' && !task.computerUse);
      byId.set(task.id, { label: deps.length ? '선행 작업 · ' + deps.join(', ') : parallel ? '병렬 가능' : '순차' });
    }
    return {
      byId, missing,
      hint: missing ? '선택한 작업의 선행 단계도 함께 선택하세요.' : '선행 단계가 완료되면 후속 단계를 실행합니다.',
    };
  }
  const impl = checked.filter(t => t.phase !== 'verify');
  const ver = checked.filter(t => t.phase === 'verify');
  const implAgents = new Set(impl.map(t => t.agent));
  const verAgents = new Set(ver.map(t => t.agent));
  let parallelAny = false;

  for (const wave of splitPlanWaves(impl)) {
    const isParallel = wave.length > 1 && Boolean(room?.parallelWorktrees && !room.demo && room.workspace && !wave.some(t => t.computerUse));
    if (isParallel) parallelAny = true;
    for (const task of wave) {
      const deps = Array.isArray(task.dependsOn) ? task.dependsOn.filter(d => implAgents.has(d) && d !== task.agent) : [];
      if (isParallel) {
        byId.set(task.id, { label: deps.length ? '후속 병렬' : '병렬', parallel: true });
      } else if (deps.length) {
        byId.set(task.id, { label: '후속 · ' + deps.map(a => people[a]?.name || a).join('·') + ' 뒤', parallel: false });
      } else if (checked.length > 1) {
        byId.set(task.id, { label: '순차', parallel: false });
      }
    }
  }

  for (const wave of splitPlanWaves(ver)) {
    const hasNonComputer = wave.some(t => !t.computerUse);
    const isParallel = wave.length > 1 && hasNonComputer;
    if (isParallel) parallelAny = true;
    for (const task of wave) {
      const deps = Array.isArray(task.dependsOn) ? task.dependsOn.filter(d => verAgents.has(d) && d !== task.agent) : [];
      if (isParallel) {
        byId.set(task.id, { label: deps.length ? '후속 병렬' : '병렬', parallel: true });
      } else if (deps.length) {
        byId.set(task.id, { label: '후속 · ' + deps.map(a => people[a]?.name || a).join('·') + ' 뒤', parallel: false });
      } else if (checked.length > 1) {
        byId.set(task.id, { label: '순차', parallel: false });
      }
    }
  }

  const hint = parallelAny
    ? '독립 과제는 병렬로 동시에 진행하고, 후속 과제는 선행 완료 뒤 이어집니다.'
    : (room?.demo ? '실행할 항목을 선택하고 바로 실행해 보세요.' : '아래 하위 작업을 확인하고 실행할 항목을 고르세요.');
  return { byId, hint };
}

function refreshInlinePlanExecBadges(plan = room?.plan) {
  if (!plan || plan.status !== 'pending') return;
  const { byId, hint, missing } = inlinePlanExecutionMeta(plan);
  const hintEl = $('inline-plan-hint');
  if (hintEl) hintEl.textContent = hint;
  if (missing) $('inline-approve-plan').disabled = true;
  const list = $('inline-plan-tasks');
  if (!list) return;
  for (const item of list.children) {
    const execEl = item.querySelector('.inline-plan-exec');
    if (!execEl) continue;
    const checked = inlinePlanDrafts.get(item.dataset.planTask)?.checked !== false;
    const info = checked ? byId.get(item.dataset.planTask) : null;
    execEl.hidden = !info;
    execEl.textContent = info?.label || '';
    execEl.classList.toggle('is-parallel', Boolean(info?.parallel));
  }
}

function syncInlinePlanControls() {
  const editBtn = $('inline-edit-plan');
  const dismissBtn = $('inline-dismiss-plan');
  const approveBtn = $('inline-approve-plan');
  if (!editBtn || !dismissBtn || !approveBtn) return;
  const selected = [...inlinePlanDrafts.values()].filter(d => d.checked).length;
  editBtn.textContent = inlinePlanEditing ? '편집 닫기' : '지시 편집';
  editBtn.disabled = planSaving || running();
  dismissBtn.disabled = planSaving || running();
  approveBtn.disabled = planSaving || running() || selected === 0;
  approveBtn.textContent = selected ? '작업 ' + selected + '개 실행' : '선택한 작업 실행';
  refreshInlinePlanExecBadges();
}

function rebuildInlinePlanTasks(plan) {
  const list = $('inline-plan-tasks');
  if (!list || !plan) return;
  const countEl = $('inline-plan-count');
  if (countEl) countEl.textContent = (plan.transfer ? '가져온 계획 · 지시 확인 필요 · ' : '') + '하위 작업 ' + plan.tasks.length + '개';
  list.replaceChildren(...(plan.tasks || []).map((task, idx) => {
    const item = node('li', 'inline-plan-item');
    item.dataset.planTask = task.id;
    const draft = inlinePlanDrafts.get(task.id) || { checked: true, instruction: task.instruction || '' };
    inlinePlanDrafts.set(task.id, draft);
    item.classList.toggle('is-unchecked', !draft.checked);

    const row = node('div', 'inline-plan-row');
    const pick = node('label', 'inline-plan-pick');
    const checkbox = node('input');
    checkbox.type = 'checkbox';
    checkbox.checked = draft.checked;
    const number = String(idx + 1);
    const prefix = number + '. ';
    const title = task.title?.startsWith(prefix) ? task.title.slice(prefix.length).trimStart() : task.title;
    pick.append(checkbox, node('span', 'inline-plan-num', number), node('strong', 'inline-plan-task-title', title || task.title));

    const meta = node('div', 'inline-plan-meta');
    const agentCls = task.agent === 'anti' || task.agent === 'claude' || task.agent === 'codex' ? ' is-' + task.agent : '';
    meta.append(node('span', 'inline-plan-agent' + agentCls, people[task.agent]?.name || task.agent));
    if (task.phase === 'implement') meta.append(node('span', 'inline-plan-tag', '구현'));
    else if (task.phase === 'verify') meta.append(node('span', 'inline-plan-tag', '검증'));
    if (task.computerUse) meta.append(node('span', 'inline-plan-tag', '컴퓨터 사용'));
    const execBadge = node('span', 'inline-plan-exec', '');
    execBadge.hidden = true;
    // Step dependencies contain full titles and need the width of the task.
    const hasDependencies = task.stepId && task.dependsOn?.length;
    if (!hasDependencies) meta.append(execBadge);
    row.append(pick, meta);

    let bodyNode;
    let textarea = null;
    if (inlinePlanEditing) {
      textarea = node('textarea', 'plan-instruction inline-plan-textarea');
      textarea.rows = 3;
      textarea.maxLength = 2000;
      textarea.value = draft.instruction;
      textarea.disabled = !draft.checked;
      textarea.setAttribute('aria-label', task.title + ' 작업 지시');
      textarea.addEventListener('input', () => {
        draft.instruction = textarea.value;
      });
      bodyNode = textarea;
    } else {
      bodyNode = node('p', 'inline-plan-instruction', draft.instruction);
    }

    checkbox.addEventListener('change', () => {
      draft.checked = checkbox.checked;
      item.classList.toggle('is-unchecked', !draft.checked);
      if (textarea) textarea.disabled = !draft.checked;
      syncInlinePlanControls();
    });

    item.append(row, bodyNode);
    if (hasDependencies) item.append(execBadge);
    return item;
  }));
  refreshInlinePlanExecBadges(plan);
}

function ensureInlinePlanDrafts(plan) {
  if (plan?.status !== 'pending') {
    inlinePlanId = '';
    inlinePlanEditing = false;
    inlinePlanDrafts.clear();
    if ($('inline-plan-tasks')) $('inline-plan-tasks').replaceChildren();
    if ($('inline-plan-error')) $('inline-plan-error').textContent = '';
    return;
  }
  if (plan.id !== inlinePlanId) {
    inlinePlanId = plan.id;
    inlinePlanEditing = false;
    inlinePlanDrafts = new Map((plan.tasks || []).map(task => [task.id, { checked: true, instruction: task.instruction || '' }]));
    if ($('inline-plan-error')) $('inline-plan-error').textContent = '';
    rebuildInlinePlanTasks(plan);
  }
}

function renderPlan(follow = false) {
  const plan = room?.plan;
  const pending = plan?.status === 'pending';
  const inline = $('inline-plan');
  const scroll = $('scroll');
  const before = inline ? inline.offsetHeight : 0;
  ensureInlinePlanDrafts(pending ? plan : null);
  if (inline) inline.hidden = !pending;
  if (pending) syncInlinePlanControls();
  if (follow && scroll && inline && inline.offsetHeight !== before) scroll.scrollTop = scroll.scrollHeight;
  syncPlanBanner();
  if (!$('plan-dialog').open) return;
  const stale = plan?.id !== planViewId || !pending;
  if (stale && !planSaving) {
    $('plan-error').textContent = '다른 창에서 이 계획을 처리했습니다. 현재 계획을 다시 확인하세요.';
  }
  const selected = $('plan-tasks').querySelectorAll('input:checked').length;
  $('dismiss-plan').disabled = stale || planSaving || running();
  $('approve-plan').disabled = stale || planSaving || running() || selected === 0;
  $('approve-plan').textContent = selected ? '작업 ' + selected + '개 실행' : '선택한 작업 실행';
}

const briefOpenKey = id => 'quorum:brief-open:' + id;
// 펼친 보드 묶음 순서(4차 B): 시킨 일 → 막힌 것 → 다음 할 일 → 끝난 것. 시킨 일은 renderBrief가 맨 앞에 둡니다.
const briefGroups = [['blocked', '막힌 것'], ['next', '다음 할 일'], ['done', '끝난 것']];

function briefOf(value) {
  if (!value || typeof value !== 'object' || Array.isArray(value)) return null;
  const line = item => (typeof item === 'string' ? item.trim() : '');
  const list = items => (Array.isArray(items) ? items.map(line).filter(Boolean).slice(0, 5) : []);
  const brief = { goal: line(value.goal), done: list(value.done), next: list(value.next), blocked: list(value.blocked), updatedAt: value.updatedAt };
  return brief.goal || brief.done.length || brief.next.length || brief.blocked.length ? brief : null;
}

function briefOpen(id) {
  try { return localStorage.getItem(briefOpenKey(id)) === '1'; } catch { return false; }
}

// 대화에 실패 안내가 보이는 참여자 메시지의 이름과 안내 문장입니다. 메시지 쪽(renderFailure)과 같은 규칙으로 안내를 고릅니다.
function briefFailures() {
  return (room?.messages || []).filter(entry => agentIds.includes(entry.author) && !entry.pending && !heldEntry(entry) && !isBlockedFailure(entry) && (entry.error || entry.failure)).map(entry => ({
    name: people[entry.author].name,
    notice: (failureNotes[failureKind(entry)] ? splitFailureText(entry).notice : '') || (entry.error ? entry.text || '' : ''),
  }));
}

// 펼친 보드가 넘쳐 아래에 더 읽을 것이 남았을 때만 아래 끝 흐림 띠(::after)를 보입니다. 끝까지 내리면 지웁니다.
function syncBriefFade() {
  const body = $('room-brief-body');
  body.classList.toggle('has-more', body.scrollHeight - body.clientHeight - body.scrollTop > 2);
}
$('room-brief-body').addEventListener('scroll', syncBriefFade, { passive: true });
new ResizeObserver(syncBriefFade).observe($('room-brief-body'));

function labeled(klass, label, text) {
  const item = node('span', klass);
  item.append(node('span', 'room-brief-label', label), node('span', 'room-brief-text', text));
  return item;
}

// 실행 중 승인·확인 카드가 떠 있으면 접힌 보드는 지난 실행의 막힌 것 대신 지금 요청과 '아래 카드에서 답해 주세요'를 보입니다.
function waitingBrief() {
  const pending = running() ? room.run.mcpPermissions || [] : [];
  if (!pending.length) return null;
  const goal = String(room.run.request || '').replace(/^(?:\s*@\S+)+\s*/u, '').replace(/\s+/gu, ' ').trim();
  const confirm = pending.every(item => item.kind === 'capability' && item.capability === 'userAction');
  return { goal, urgent: { label: confirm ? '확인 필요' : '승인 필요', text: '아래 카드에서 답해 주세요.', kind: 'is-waiting' } };
}

// 실행이 보류로 끝났으면 접힌 줄은 보드에 남은 이전 목표('시킨 일') 대신 급한 항목 하나로 '보류 · [보류된 작업 제목] · [이유]'를
// 보여 줍니다. 좁은 화면은 급한 항목만 보이므로 작업 이름을 그 안에 넣어야 어떤 일이 막혔는지 읽힙니다. 이유는 서버가 남긴
// '보류 · 클로: …'에서 앞의 '보류 · 이름: '을 뺀 것입니다.
function heldBrief(brief) {
  const line = String(brief?.blocked?.[0] || '');
  if (running() || !line.startsWith('보류 · ')) return null;
  const all = (room.tasks || []).filter(task => task.status === 'blocked' && task.blockedReason);
  const ids = room.run?.taskIds || [];
  const inRun = all.filter(task => ids.includes(task.id));
  const held = inRun.length ? inRun : all;
  if (!held.length) return null;
  const title = held[0].title + (held.length > 1 ? ` 외 ${held.length - 1}개` : '');
  const cause = line.slice('보류 · '.length).replace(/^[^\s:·][^:·]{0,19}: /u, '');
  return { goal: '', hideGoal: true, urgent: { label: '보류', text: title + ' · ' + cause, kind: 'is-held' } };
}

function renderBrief() {
  const stored = briefOf(room?.brief);
  // The host can reuse an unchanged brief from a previous run. Only add
  // details derived from the current terminal run, never from its lineage.
  const current = room?.run?.error && failureGuides((room.messages || []).filter(m => m.runId === room.run.id), room.run).current;
  const evidence = current?.cause ? { label: current.label, text: current.cause,
    kind: room.run.status === 'blocked' ? 'is-held' : 'is-blocked' } : null;
  const waiting = waitingBrief() || (evidence ? { urgent: evidence, hideGoal: true } : heldBrief(stored));
  const brief = waiting ? { goal: '', done: [], next: [], blocked: [], ...(stored || {}), ...(waiting.goal && { goal: waiting.goal }) } : stored;
  if (evidence) {
    brief.blocked = [evidence.text, ...brief.blocked];
    brief.next = [current.action, ...brief.next];
  }
  // 접힌 줄에는 원인이나 보류된 작업을 먼저 표시합니다. 목표와 원문은 펼친 보드에 남습니다.
  const collapsedGoal = waiting?.hideGoal ? '' : brief?.goal;
  const section = $('room-brief');
  section.hidden = !brief;
  if (!brief) return;
  const open = briefOpen(room.id);
  const toggle = $('room-brief-toggle');
  toggle.setAttribute('aria-expanded', String(open));
  section.classList.toggle('is-open', open);
  const goal = $('room-brief-goal');
  goal.hidden = !collapsedGoal || open;
  goal.replaceChildren(...(collapsedGoal ? labeled('room-brief-pair', '시킨 일', collapsedGoal).childNodes : []));
  const urgent = waiting?.urgent || briefUrgent(brief);
  const urgentNode = $('room-brief-urgent');
  urgentNode.hidden = !urgent || open;
  urgentNode.className = 'room-brief-urgent' + (urgent ? ' ' + urgent.kind : '');
  // 막힌 것이 대화의 실패 안내와 같은 문장이면 접힌 줄에는 '코덱 응답 실패'처럼 줄여 적고(4차 B), 원문은 title과 펼친 보드에서 봅니다.
  const blocked = !evidence && urgent?.kind === 'is-blocked' ? briefBlockedText(urgent.text, briefFailures()) : null;
  urgentNode.title = blocked?.short ? urgent.text : '';
  urgentNode.replaceChildren(...(urgent ? labeled('room-brief-pair', urgent.label, blocked?.short ? blocked.text : urgent.text).childNodes : []));
  // 좁은 화면에서 접힌 보드는 급한 항목이 있으면 그것만 보이고 시킨 일은 화면 읽기 프로그램용으로만 남깁니다(CSS).
  section.classList.toggle('has-urgent', Boolean(urgent && !open && collapsedGoal));
  // 펼친 동안 접힌 줄은 같은 높이로 '방 상태 · 마지막 갱신'만 보이고, 내용은 아래 목록에 한 번만 보입니다.
  const updatedAt = Number.isFinite(Date.parse(brief.updatedAt)) ? ' · 마지막 갱신 ' + shortDate.format(new Date(brief.updatedAt)) : '';
  const status = $('room-brief-status');
  status.hidden = !open;
  statusText(status, open ? '방 상태' + updatedAt : '');
  const body = $('room-brief-body');
  body.hidden = !open;
  if (!open) return body.replaceChildren();
  // 펼친 보드는 접힌 줄과 같은 높이를 유지하고, 시킨 일 전체 문장은 겹쳐 열리는 목록의 첫 묶음에 둡니다.
  const goalGroup = brief.goal ? [node('section', 'room-brief-group is-goal')] : [];
  goalGroup[0]?.append(node('h3', 'room-brief-heading', '시킨 일'), node('p', 'room-brief-goal-text', brief.goal));
  const groups = goalGroup.concat(briefGroups.filter(([key]) => brief[key].length).map(([key, label]) => {
    const group = node('section', 'room-brief-group is-' + key);
    const list = node('ul', 'room-brief-list');
    list.append(...brief[key].map(item => node('li', '', item)));
    group.append(node('h3', 'room-brief-heading', label), list);
    return group;
  }));
  const grid = node('div', 'room-brief-groups');
  grid.append(...groups);
  body.replaceChildren(grid);
  syncBriefFade();
}

function setBriefOpen(open) {
  if (!room) return;
  try {
    if (open) localStorage.setItem(briefOpenKey(room.id), '1');
    else localStorage.removeItem(briefOpenKey(room.id));
  } catch {}
  renderBrief();
}

$('room-brief-toggle').addEventListener('click', () => {
  if (room) setBriefOpen(!briefOpen(room.id));
});
// 펼친 보드는 대화 위에 겹쳐 열리므로 Esc로도 닫고, 초점은 펼침 버튼으로 돌려 둡니다.
$('room-brief').addEventListener('keydown', event => {
  if (event.key !== 'Escape' || !room || !briefOpen(room.id)) return;
  event.preventDefault();
  setBriefOpen(false);
  $('room-brief-toggle').focus();
});

function showPlan() {
  const plan = room?.plan;
  if (plan?.status !== 'pending') return;
  planViewId = plan.id;
  $('plan-workspace').textContent = room.demo ? '협업 예시 · 데모' : room.workspace;
  $('plan-hint').textContent = plan.transfer
    ? '인수인계에서 만든 초안입니다. 각 지시와 담당자를 확인하세요. 실행하면 현재 프로젝트 파일을 수정할 수 있습니다.'
    : room.demo
    ? '실행할 항목을 선택하고 필요한 지시를 다듬어 보세요.'
    : '선택한 작업은 승인한 지시로 프로젝트 파일을 수정할 수 있습니다.';
  $('plan-error').textContent = '';
  $('plan-tasks').replaceChildren(...plan.tasks.map(task => {
    const item = node('li', 'plan-item');
    item.dataset.planTask = task.id;
    const pick = node('label', 'plan-pick');
    const checkbox = node('input');
    checkbox.type = 'checkbox';
    checkbox.checked = true;
    pick.append(checkbox, node('strong', 'plan-task-title', task.title),
      node('span', 'plan-agent', assignedName(task) + (task.computerUse ? ' · 컴퓨터 사용' : '')));
    const instruction = node('textarea', 'plan-instruction');
    instruction.rows = 2;
    instruction.maxLength = 2000;
    instruction.value = task.instruction;
    instruction.setAttribute('aria-label', task.title + ' 작업 지시');
    checkbox.addEventListener('change', () => {
      instruction.disabled = !checkbox.checked;
      renderPlan();
    });
    item.append(pick, instruction);
    return item;
  }));
  openModal($('plan-dialog'));
  renderPlan();
}

async function loadFileDiff(run, filePath, targetViewer, listEl) {
  selectedDiffPath = filePath;
  for (const btn of listEl.querySelectorAll('.change-file-btn')) {
    btn.classList.toggle('is-active', btn.dataset.path === filePath);
  }
  targetViewer.hidden = false;
  targetViewer.replaceChildren(node('p', 'diff-empty field-hint', 'Diff를 불러오는 중…'));
  const params = new URLSearchParams({ path: filePath });
  if (run.worktree) params.set('worktree', run.worktree);
  const canRestore = Boolean(room && !room.demo && room.workspace && !running() && !sending);
  const onRestore = canRestore ? async () => {
    if (!window.confirm(`'${filePath}' 파일을 Git HEAD 상태로 되돌릴까요? 수정한 내용이 사라집니다.`)) return;
    await api(route() + '/restore-file', { path: filePath, worktree: run.worktree || undefined });
    await loadFileDiff(run, filePath, targetViewer, listEl);
    fetchGitInfo(room.id);
  } : undefined;
  const onExpand = targetViewer.id === 'studio-diff-viewer' ? () => {
    showRun(run);
    loadFileDiff(run, filePath, $('run-diff-viewer'), $('changes-list'));
  } : undefined;
  try {
    const result = await api(route() + '/diff?' + params);
    const comments = diffReviewUi?.getComments?.(room?.id, filePath) || [];
    const canComment = Boolean(room && !room.demo && room.workspace);
    renderDiff(targetViewer, result, {
      onRestore,
      onExpand,
      comments,
      ...(canComment && {
        onAddComment: comment => {
          diffReviewUi?.addComment(room.id, comment);
          loadFileDiff(run, filePath, targetViewer, listEl);
        },
        onRemoveComment: commentId => {
          diffReviewUi?.removeComment(room.id, commentId);
          loadFileDiff(run, filePath, targetViewer, listEl);
        },
      }),
    });
  } catch {
    renderDiff(targetViewer, { path: filePath, kind: 'unavailable', content: '', truncated: false });
  }
  revealDiff(targetViewer, listEl);
}

// 파일을 고르면 Diff가 보이도록 감싼 스크롤 영역(패널 탭 칸, 실행 기록 창 본문)을 내립니다(C).
// Diff 아래 끝이 보일 만큼만 내리되 '달라진 파일' 제목은 위쪽에 남깁니다. 그러면 Diff 본문이 스크롤 영역의
// 절반도 안 보일 때는 방금 고른 파일 줄까지만 남기고 더 내립니다.
function revealDiff(viewer, listEl) {
  const scroller = viewer.closest('.studio-pane, .run-content');
  if (!scroller || viewer.hidden) return;
  const area = scroller.getBoundingClientRect();
  const needed = viewer.getBoundingClientRect().bottom - area.bottom + 8;
  const body = (viewer.querySelector('.diff-lines') || viewer).getBoundingClientRect();
  const anchors = [listEl.closest('.changes-section'), listEl.querySelector('.change-file-btn.is-active')].filter(Boolean);
  let delta = 0;
  for (const anchor of anchors) {
    delta = Math.min(anchor.getBoundingClientRect().top - area.top - 8, needed);
    const shown = Math.min(body.bottom - delta, area.bottom) - Math.max(body.top - delta, area.top);
    if (shown >= area.height / 2) break;
  }
  if (delta > 0) scroller.scrollTop += delta;
  syncScrollFade(scroller);
}

// 스크롤 영역 아래에 내용이 더 있으면 아래 끝을 24px 흐립니다(C). 흐림 띠 모양은 styles.css의 has-more-below 규칙이 맡습니다.
function syncScrollFade(scroller) {
  const fadeHost = scroller.closest('dialog') || scroller;
  fadeHost.classList.toggle('has-more-below', scroller.scrollTop + scroller.clientHeight < scroller.scrollHeight - 1);
}

function watchScrollFade(scroller) {
  const update = () => syncScrollFade(scroller);
  scroller.addEventListener('scroll', update, { passive: true });
  const observer = new ResizeObserver(update);
  observer.observe(scroller);
  for (const child of scroller.children) observer.observe(child);
}

// 좁은 패널에서 경로가 글자 중간이 아니라 / 뒤에서 줄바꿈되게 합니다.
function pathCode(path) {
  // 폴더는 앞쪽을 줄이고 이름·확장자는 늘 보이며, 두 줄 이내입니다(D1). 규칙은 Diff 머리의 경로와 같습니다(diff.js).
  return pathNode(path);
}

// 실행 상세의 하위 작업 목록은 '하위 작업 N개 · 완료 N · 확인 필요 N' 한 줄로 접어 두고 펼쳐 봅니다(C).
// 다시 그려도 펼친 상태는 그대로 둡니다(목록 자리 id와 실행 id로 기억합니다).
const runTasksOpen = new Set();

function runTasksSummary(run) {
  return runTasksSummaryText((run.taskIds || []).map(id => {
    const task = byId(room.tasks || [], id);
    return task ? taskStates[task.status] || task.status : '기록 없음';
  }));
}

function renderRunDetailBlock(run, { tasksEl, changesSection, detailEl, listEl, viewerEl, isModal }) {
  renderReviewProgress($(isModal ? 'run-review' : 'studio-run-review'), run);
  const rows = (run.taskIds || []).map(id => {
    const task = byId(room.tasks || [], id);
    if (!task) return node('p', 'field-hint', '작업 세션 기록을 찾을 수 없습니다.');
    const pastStatus = byId(run.taskResults || [], id)?.status;
    const row = button('run-task-link', undefined, event => {
      if (isModal) showTask(id, event.currentTarget, pastStatus);
      else openTaskSplit(id);
    });
    row.dataset.taskId = id;
    if (pastStatus) row.dataset.pastStatus = pastStatus;
    row.append(node('span', '', task.title), node('small', '', assignedName(task) + ' · ' + taskStateLabel(task.status, pastStatus)));
    return row;
  });
  if (rows.length) {
    const key = tasksEl.id + ':' + run.id;
    const more = node('details', 'run-tasks-more');
    more.open = runTasksOpen.has(key);
    more.addEventListener('toggle', () => {
      if (more.open) runTasksOpen.add(key);
      else runTasksOpen.delete(key);
    });
    const list = node('div', 'run-tasks-list');
    list.append(...rows);
    const summary = node('summary', 'run-tasks-summary disclosure');
    summary.append(node('span', 'run-tasks-summary-text', runTasksSummary(run)));
    more.append(summary, list);
    tasksEl.replaceChildren(more);
  } else {
    tasksEl.replaceChildren();
  }

  const changes = run.changes;
  changesSection.hidden = !['work', 'team'].includes(run.mode);
  const details = {
    'not-git': '이 폴더에는 Git 저장소가 없어 파일 변화를 비교하지 못했습니다.',
    'head-changed': '실행 중 기준 커밋이 바뀌어 작업 트리를 비교하지 못했습니다.',
    'too-many': '변경된 파일이 많아 이번 비교 한도를 넘었습니다. 프로젝트에서 Git 상태를 확인하세요.',
    'unavailable': 'Git 상태를 읽지 못했습니다. 프로젝트에서 Git 상태를 확인하세요.',
  };
  let detail = room.demo ? '데모는 실제 프로젝트를 수정하지 않습니다.' : changes?.kind === 'git'
    ? `실행 전후 Git 상태를 비교했습니다. 기존 변경 파일 ${changes.preexisting}개.`
    : details[changes?.kind] || '실행 전후 파일 상태 기록이 없습니다.';
  if (changes?.kind === 'git' && changes.metadataOnly) detail += ' 일부 파일은 크기·시각 비교.';
  if (changes?.kind === 'git' && !changes.files.length) detail += ' 이번에 달라진 파일이 없습니다.';
  if (run.worktree) detail += ' 작업 사본 · ' + run.worktree;
  detailEl.textContent = detail;
  viewerEl.hidden = true;
  viewerEl.replaceChildren();
  let actionsBar = changesSection.querySelector('.checkpoint-actions');
  if (!actionsBar) {
    actionsBar = node('div', 'checkpoint-actions');
    listEl.before(actionsBar);
  }
  const showCheckpoint = Boolean(run.checkpoint && !room.demo && room.workspace);
  const showMerge = Boolean(run.worktree && !room.demo && room.workspace && run.worktree !== room.workspace);
  actionsBar.hidden = !showCheckpoint && !showMerge;
  const actionButtons = [];
  if (showCheckpoint) {
    const rbBtn = button('secondary', '체크포인트 되돌리기', async () => {
      if (!window.confirm('이 작업 실행 전의 Git 체크포인트 상태로 되돌릴까요? 이후 수정 사항이 사라집니다.')) return;
      rbBtn.disabled = true;
      try {
        const endpoint = route(room.id);
        let res;
        try {
          res = await api(endpoint + '/rollback', { runId: run.id });
        } catch (error) {
          if (error.code !== 'UNDO_GIT_CHANGED' || run.worktree || studioPage) throw error;
          const git = await api(endpoint + '/git-info');
          if (!git.head || git.hasChanges || !git.branch || ['main', 'master', 'HEAD'].includes(git.branch)) throw error;
          if (!window.confirm(git.branch + ' 브랜치의 마지막 로컬 커밋 ' + git.head.slice(0, 12) +
            '도 되돌릴까요? 이 실행에서 기록한 파일만 담은 커밋 한 개에 한해 이전 커밋으로 이동하고 파일을 복원합니다.')) return;
          res = await api(endpoint + '/rollback', { runId: run.id, confirmedHead: git.head });
        }
        if (res.room) room = res.room;
        await fetchGitInfo(room.id);
        render();
      } catch (error) {
        statusText(detailEl, error.message);
      } finally {
        rbBtn.disabled = false;
      }
    });
    rbBtn.disabled = running() || sending;
    actionButtons.push(rbBtn);
  }
  if (showMerge) {
    const mergeStatus = node('span', 'merge-status-note', '');
    const mergeBtn = button('secondary', '작업 사본 병합', async () => {
      mergeBtn.disabled = true;
      try {
        const status = await api(`${route()}/worktree-merge?worktree=${encodeURIComponent(run.worktree)}`);
        if (!status.canMerge) {
          const reason = status.dirtyMain ? '메인 폴더에 미커밋 변경이 있습니다.'
            : status.dirtyWorktree ? '작업 사본에 커밋하지 않은 변경이 있습니다.'
            : status.conflicts?.length ? `충돌 발생: ${status.conflicts.join(', ')}`
            : '병합할 새 커밋이 없습니다.';
          statusText(mergeStatus, reason);
          mergeBtn.disabled = false;
          return;
        }
        if (!window.confirm(`${status.worktreeBranch} 브랜치(${status.aheadCount}개 커밋)를 ${status.mainBranch}에 병합할까요?`)) {
          mergeBtn.disabled = false;
          return;
        }
        const out = await api(route() + '/worktree-merge', { worktree: run.worktree });
        if (out.room) room = out.room;
        await fetchGitInfo(room.id);
        render();
      } catch (error) {
        statusText(mergeStatus, error.message);
      } finally {
        mergeBtn.disabled = false;
      }
    });
    mergeBtn.disabled = running() || sending;
    actionButtons.push(mergeBtn, mergeStatus);
  }
  const rawFiles = changes?.files || [];
  const hasTests = rawFiles.some(f => isTestFilePath(f.path));
  const hideTests = Boolean(hasTests && diffReviewUi?.isHidingTests?.());
  if (hasTests) {
    actionsBar.hidden = false;
    const toggleTestBtn = button('quiet-button' + (hideTests ? ' is-active' : ''), hideTests ? '테스트 파일 보이기' : '테스트 파일 숨기기', () => {
      diffReviewUi?.toggleHideTests?.();
      renderRunDetailBlock(run, { tasksEl, changesSection, detailEl, listEl, viewerEl, isModal });
    });
    actionButtons.push(toggleTestBtn);
  }
  actionsBar.replaceChildren(...actionButtons);
  const files = hideTests ? rawFiles.filter(f => !isTestFilePath(f.path)) : rawFiles;
  listEl.replaceChildren(...files.map(file => {
    const li = node('li');
    const label = changeLabel(file);
    const badgeClass = label === '새 파일' ? 'change-badge is-add'
      : label === '삭제' ? 'change-badge is-del'
      : label === '변경 해소' ? 'change-badge is-cleared'
      : 'change-badge is-mod';
    // 표시 이름 길이에 맞춰 경로 첫 줄 오른쪽에 자리를 비웁니다(styles.css의 is-label-* 규칙).
    li.className = 'is-label-' + label.length;
    if (!room.demo && room.workspace && file.after) {
      const btn = button('change-file-btn', undefined, () => loadFileDiff(run, file.path, viewerEl, listEl));
      btn.dataset.path = file.path;
      btn.title = file.path + ' · ' + label;
      btn.append(pathCode(file.path), node('span', badgeClass, label));
      li.append(btn);
    } else {
      li.append(pathCode(file.path), node('span', badgeClass, label));
    }
    return li;
  }));
}

function syncRequestToggle(textEl, toggleEl) {
  const collapsed = textEl.classList.contains('is-clamped');
  toggleEl.hidden = collapsed && textEl.scrollHeight <= textEl.clientHeight + 1 && textEl.scrollWidth <= textEl.clientWidth + 1;
}

function setRequestText(textEl, toggleEl, value) {
  if (textEl.textContent !== value) {
    textEl.textContent = value;
    textEl.classList.add('is-clamped');
    toggleEl.textContent = '더 보기';
    toggleEl.setAttribute('aria-expanded', 'false');
  }
  syncRequestToggle(textEl, toggleEl);
}

watchScrollFade($('studio-pane-history'));
watchScrollFade(document.querySelector('#run-dialog .run-content'));

for (const [textId, toggleId] of [['studio-run-request', 'studio-run-request-toggle'], ['run-request', 'run-request-toggle'], ['studio-notes-preview', 'studio-notes-toggle']]) {
  const textEl = $(textId);
  const toggleEl = $(toggleId);
  toggleEl.addEventListener('click', () => {
    const expanded = !textEl.classList.toggle('is-clamped');
    toggleEl.textContent = expanded ? '접기' : '더 보기';
    toggleEl.setAttribute('aria-expanded', String(expanded));
    syncRequestToggle(textEl, toggleEl);
  });
  new ResizeObserver(() => syncRequestToggle(textEl, toggleEl)).observe(textEl);
}

function renderStudioRunDetail() {
  const detail = $('studio-run-detail');
  const section = $('history-section');
  const run = selectedRunId ? byId(room?.history || [], selectedRunId) : null;
  detail.hidden = !run;
  if (section) section.hidden = Boolean(run);
  if (!run) return;
  const duration = Date.parse(run.endedAt) - Date.parse(run.startedAt);
  const elapsed = duration >= 0 ? '소요 ' + elapsedLabel(duration) : '';
  statusText($('studio-run-meta'), [runModeName(run), runLabel(run), runDate(run.startedAt), elapsed].filter(Boolean).join(' · '));
  setRequestText($('studio-run-request'), $('studio-run-request-toggle'), run.request || '');
  renderRunDetailBlock(run, {
    tasksEl: $('studio-run-tasks'),
    changesSection: $('studio-run-changes'),
    detailEl: $('studio-changes-detail'),
    listEl: $('studio-changes-list'),
    viewerEl: $('studio-diff-viewer'),
    isModal: false,
  });
}

function renderHistory() {
  const history = (room?.history || []).slice(-24);
  const countEl = $('history-count');
  countEl.hidden = !history.length;
  countEl.textContent = String(history.length);
  $('history-empty').hidden = history.length > 0;
  if (selectedRunId && !byId(history, selectedRunId)) selectedRunId = '';
  const list = $('history');
  const signature = JSON.stringify([selectedRunId, history.map(run => run.id)]);
  if (signature !== list.dataset.signature) {
    list.dataset.signature = signature;
    list.replaceChildren(...history.toReversed().map(run => {
      const item = node('li');
      const row = button('history-card' + (selectedRunId === run.id ? ' is-selected' : ''), undefined, () => {
        selectedRunId = run.id;
        renderHistory();
        $('studio-pane-history').scrollTop = 0;
      });
      const line = node('span', 'history-main');
      line.append(node('strong', 'history-request', run.request || modeNames[run.mode]),
        node('span', 'history-status', runLabel(run)));
      const changes = run.changes?.kind === 'git' ? '변경 ' + run.changes.files.length + '개' : '';
      row.append(line, node('span', 'history-meta', [runDate(run.startedAt), changes].filter(Boolean).join(' · ')));
      item.append(row);
      return item;
    }));
  }
  renderStudioRunDetail();
  renderRoomDiffRail();
}

function renderRoomDiffRail() {
  renderDiffRail({
    container: $('chat-diff-rail'),
    room,
    gitInfo,
    selectedRunId,
    node,
    runDate,
    changeLabel,
    onSelectEntry: entry => {
      if (!entry) return;
      if (entry.hasDiff && entry.run) {
        selectedRunId = entry.run.id;
        setInspectorOpen(true);
        setStudioTab('history');
        renderHistory();
      }
      const targetMsg = entry.msgId
        ? $('messages')?.querySelector(`[data-msg-id="${CSS.escape(entry.msgId)}"]`)
        : entry.runId
          ? $('messages')?.querySelector(`[data-run-id="${CSS.escape(entry.runId)}"]`)
          : null;
      targetMsg?.scrollIntoView({ behavior: glide(), block: 'center' });
    },
    onSelectRun: targetRun => {
      if (!targetRun) return;
      selectedRunId = targetRun.id;
      setInspectorOpen(true);
      setStudioTab('history');
      renderHistory();
      const targetMsg = $('messages')?.querySelector(`[data-run-id="${CSS.escape(targetRun.id)}"]`);
      targetMsg?.scrollIntoView({ behavior: glide(), block: 'center' });
    },
    onSelectFile: (targetRun, filePath) => {
      if (!targetRun) return;
      selectedRunId = targetRun.id;
      setInspectorOpen(true);
      setStudioTab('history');
      renderHistory();
      if (filePath) {
        loadFileDiff(targetRun, filePath, $('studio-diff-viewer'), $('studio-changes-list'));
      }
    },
    onOpenWorkingTree: () => {
      setInspectorOpen(true);
      setStudioTab('code');
    },
  });
}

function renderRunTaskStates() {
  const run = selectedRunId ? byId(room?.history || [], selectedRunId) : null;
  const summary = $('run-tasks').querySelector('.run-tasks-summary-text');
  if (run && summary) statusText(summary, runTasksSummary(run));
  for (const row of $('run-tasks').querySelectorAll('.run-task-link')) {
    if (!row.dataset.taskId) continue;
    const task = byId(room.tasks || [], row.dataset.taskId);
    row.disabled = !task;
    statusText(row.lastElementChild, task
      ? assignedName(task) + ' · ' + taskStateLabel(task.status, row.dataset.pastStatus)
      : '작업 세션 기록을 찾을 수 없습니다.');
  }
}

function showRun(run) {
  selectedRunId = run.id;
  const duration = Date.parse(run.endedAt) - Date.parse(run.startedAt);
  const elapsed = duration >= 0 ? '소요 ' + elapsedLabel(duration) : '';
  $('run-dialog-meta').textContent = [runModeName(run), runLabel(run), runDate(run.startedAt), elapsed].filter(Boolean).join(' · ');
  setRequestText($('run-request'), $('run-request-toggle'), run.request || '');
  renderRunDetailBlock(run, {
    tasksEl: $('run-tasks'),
    changesSection: $('run-changes'),
    detailEl: $('changes-detail'),
    listEl: $('changes-list'),
    viewerEl: $('run-diff-viewer'),
    isModal: true,
  });
  openModal($('run-dialog'));
}

function roomFeedEntries() {
  const receipts = sessionMail.feed();
  const entries = receipts.length ? room.messages.slice() : room.messages;
  for (const item of receipts) {
    const after = entries.findLastIndex(m => m.at <= item.at);
    entries.splice(after + 1,0,item);
  }
  if (!running() || room.run.taskIds?.length !== 1) return entries;
  const task = taskById(room.run.taskIds[0]);
  const reply = task?.messages.at(-1);
  const request = task?.messages.at(-2);
  if (!reply?.pending || request?.author !== 'user') return entries;
  // 공용 대화에도 같은 답변을 보내는 호스트라면 그 메시지만 갱신합니다.
  if (entries.findLast(item => item.id === reply.id) || !entries.findLast(item => item.id === request.id)) return entries;
  // 대화에 함께 보이는 과제 답변도 원본에 도착하는 실시간 변경을 읽습니다.
  return [...entries, {
    ...reply, taskId: task.id,
    get text() { return reply.text; },
    get trace() { return reply.trace; },
  }];
}

function renderFullAccessToggle() {
  permissionMenu?.sync();
}

function syncTerminalToggle() {
  const btn = $('toggle-terminal');
  const usable = Boolean(room && !room.demo && room.workspace);
  const busy = usable && terminalUi.isRunning();
  btn.hidden = !usable;
  btn.setAttribute('aria-expanded', String(usable && terminalUi.isOpen()));
  btn.classList.toggle('is-running', busy);
  // 점으로 보이는 실행 표시를 화면 읽기 프로그램에도 알립니다.
  for (const item of [btn, $('header-more-trigger')]) item.setAttribute('aria-description', busy ? '터미널에서 명령을 실행하는 중입니다' : '');
}

// 상단 바의 상태는 사이드바에 있는 같은 세션 줄과 같은 그림, 같은 말입니다. 끝난 세션에는 두지 않습니다.
function renderRoomState() {
  const slot = $('room-state');
  const key = room.demo ? 'idle' : sessionStateKey({ ...byId(rooms, room.id), ...room });
  const info = stateInfo(key);
  const count = info.tone === 'live' ? taskCount(runTasks(room.run, room.tasks)) : '';
  slot.hidden = info.tone !== 'live' && key !== 'queued' && !needsUser(key);
  const signature = key + count;
  if (slot.dataset.state === signature) return;
  slot.dataset.state = signature;
  slot.dataset.tone = info.tone;
  slot.replaceChildren(createStatusIcon(info.icon), node('span', 'state-word', [info.word, count].filter(Boolean).join(' · ')));
}

// 세션이 하나도 없을 때의 첫 화면입니다. 지운 세션의 대화·패널·권한은 .no-session이 한꺼번에 가립니다.
function renderWelcome() {
  document.body.classList.add('no-session');
  $('room-title').textContent = 'Quorum';
  $('empty-state').hidden = true;
  $('welcome').hidden = false;
  for (const id of ['mail-direction', 'demo-tag', 'git-branch-pill', 'room-state', 'open-settings']) $(id).hidden = true;
  if (!$('draft').value) $('draft').value = savedDraft('new');
  renderWelcomeAgents();
  renderComposer();
}

function renderWelcomeAgents() {
  $('welcome-agents').replaceChildren(...agentIds.map(id => {
    const link = byId(links, id);
    const row = node('li', 'empty-roster-row ' + id);
    const name = node('span', 'empty-roster-name');
    name.append(node('span', 'room-model-dot'), node('strong', '', people[id].name), node('small', '', people[id].product));
    row.append(name, node('span', 'empty-roster-role', connectionLabel(id)));
    if (link && !engineReady(link)) row.append(button('quiet-button', '연결하기', showUsage));
    return row;
  }));
}

function render(force = false) {
  if (!room) return renderWelcome();
  document.body.classList.remove('no-session');
  $('welcome').hidden = true;
  noteProjectAccess();
  const scroll = $('scroll');
  const follow = force || scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 80;
  $('room-title').textContent = room.name;
  renderRoomState();
  sessionMail.sync();
  roomTitleEdit?.sync?.();
  $('demo-tag').hidden = !room.demo;
  preflight.sync()?.then(renderFullAccessToggle);
  renderGhAccountControls();
  $('open-settings').hidden = room.demo;
  // 기록은 생긴 뒤에만 메뉴에 둡니다.
  $('open-decisions').hidden = !room.messages.some(entry => entry.quorum);
  $('open-reputation').hidden = !modelReputation.length;
  gitQuickbarUi?.sync?.();
  diffReviewUi?.renderReviewBar?.(room.id);
  terminalUi.sync();
  syncTerminalToggle();
  $('open-project-access').hidden = !readOnlyProject();
  const detail = room.demo ? '실제 에이전트 호출 없이 협업을 체험해 보세요.' : room.workspace || '프로젝트 폴더가 지정되지 않았습니다.';
  $('workspace-detail').textContent = room.workspace && !room.demo ? shortPath(room.workspace) : detail;
  $('workspace-detail').title = room.workspace || '';
  $('workspace-detail').classList.toggle('is-path', Boolean(room.workspace && !room.demo));
  const entries = roomFeedEntries();
  $('empty-state').hidden = entries.length > 0;
  $('day-divider').hidden = true;
  renderRoomModels();
  renderMembers();
  renderTasks();
  renderHistory();
  renderBrief();
  renderMcpPermissions('room-mcp-permissions');
  renderMcpAllowed();
  renderComposer();
  codeUi?.sync(studioTab);
  if (room && memoryRoomId !== room.id) fetchRoomMemory(room.id);
  renderFeed($('messages'), entries, scroll, follow, undefined, true);
  renderRoomDiffRail();
  syncActiveDiffRailDot($('chat-diff-rail'), scroll, $('messages'));
  renderLiveTasks(follow);
  renderPlan(follow);
  if ($('run-dialog').open) renderRunTaskStates();
  renderTask();
  updateJumpLatest();
}

function updateJumpLatest() {
  const btn = $('chat-jump-latest');
  const scroll = $('scroll');
  if (!btn || !scroll) return;
  const distFromBottom = scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight;
  btn.hidden = distFromBottom <= 220;
}

// 메시지 배열은 전체 상태를 받을 때 교체됩니다. 스트리밍 중인 ID만 첫 조회 후 기억합니다.
const streamingMessages = new WeakMap();
function deltaMessage(channel, id) {
  const cached = streamingMessages.get(channel);
  if (cached?.has(id)) return cached.get(id);
  const msg = byId(channel, id);
  if (msg?.pending) {
    if (!cached) streamingMessages.set(channel, new Map());
    streamingMessages.get(channel).set(id, msg);
  }
  return msg;
}

function applyRoomDelta(delta) {
  if (!room || !room.run || !delta) return;
  if (delta.agent && delta.progress) {
    (room.run.progress ??= {})[delta.agent] = delta.progress;
  }
  if (delta.agent && delta.agentLabel) {
    (room.run.agents ??= {})[delta.agent] = delta.agentLabel;
  }
  if (delta.type === 'context' && delta.context) {
    const task = delta.taskId ? taskById(delta.taskId) : null;
    if (task) task.context = delta.context;
    else (room.contexts ??= {})[delta.agent] = delta.context;
    (room.run.contexts ??= {})[delta.agent] = delta.context;
    const channel = task ? task.messages : room.messages;
    const msg = deltaMessage(channel, delta.messageId);
    if (msg) msg.context = delta.context;
    renderRoomModels();
    renderMembers();
    renderTask(false, true);
    return;
  }
  if (delta.messageId && (delta.type === 'stream' || (delta.type === 'trace' && delta.trace))) {
    const task = delta.taskId ? taskById(delta.taskId) : null;
    const channel = task ? task.messages : room.messages;
    const msg = deltaMessage(channel, delta.messageId);
    if (msg) {
      if (!msg.pending) liveFeeds.delete(room);
      if (delta.type === 'stream') msg.text = delta.text;
      else msg.trace = Array.isArray(delta.trace) ? delta.trace : [...(msg.trace || []), delta.trace];
    }
    scheduleLiveRender();
    return;
  }
  if (delta.type === 'stall') {
    showAppToast({
      kind: 'partial',
      title: '에이전트 응답 지연',
      body: `${people[delta.agent]?.name || delta.agent} 응답이 오래 지연되고 있습니다. 필요하면 중단 후 다시 시도하세요.`,
    });
    scheduleLiveRender();
    return;
  }
  if (delta.type === 'activity') scheduleLiveRender();
}

// 연속된 글·도구 기록은 200ms 단위로 묶습니다. 사용자 입력을 기다리거나 실행 상태가
// 전환되면 예약된 부분 갱신을 앞당겨 최신 방 전체를 한 번만 그립니다.
function promptRoomRender(previous, next) {
  const before = previous?.run;
  const after = next.run;
  return after?.status !== 'running' || before?.status !== after.status || before.id !== after.id
    || Boolean(before.awaitingReply) !== Boolean(after.awaitingReply)
    || (before.mcpPermissions?.length || 0) !== (after.mcpPermissions?.length || 0)
    || after.mcpPermissions?.some((request, i) => request.id !== before.mcpPermissions[i].id)
    || previous.name !== next.name || previous.workspace !== next.workspace;
}

let liveRenderTimer = 0;
let liveRenderAt = -Infinity;
let liveRenderFull = false;
let liveRenderImmediate = false;
// 예약된 화면 갱신(scheduleLiveRender, 늦어도 200ms)이 끝난 다음 프레임에 fn을 부릅니다.
function afterLiveRender(fn) {
  setTimeout(() => requestAnimationFrame(() => fn()), 220);
}

function scheduleLiveRender(full = false, immediate = false) {
  liveRenderFull ||= full;
  if (liveRenderTimer) {
    if (!immediate || liveRenderImmediate) return;
    clearTimeout(liveRenderTimer);
  }
  liveRenderImmediate = immediate;
  liveRenderTimer = setTimeout(() => {
    liveRenderTimer = 0;
    liveRenderImmediate = false;
    liveRenderAt = performance.now();
    const whole = liveRenderFull;
    liveRenderFull = false;
    if (!room) return;
    if (whole) {
      render();
      return;
    }
    const scroll = $('scroll');
    const follow = scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 80;
    const feed = $('messages');
    if (!patchLiveFeed(feed, scroll)) renderFeed(feed, roomFeedEntries(), scroll, false, undefined, true);
    renderLiveTasks(follow);
    renderLiveProgress();
    renderMembers();
    renderTask(false, true);
  }, immediate ? 0 : Math.max(0, 200 - (performance.now() - liveRenderAt)));
}

function handleServerVersion(nextVersion, { autoReloadIfClean = false } = {}) {
  if (!nextVersion) return false;
  if (!knownServerVersion) {
    knownServerVersion = nextVersion;
    return false;
  }
  if (knownServerVersion === nextVersion) return false;
  const hasUnsentDraft = Boolean($('draft')?.value?.trim());
  if (autoReloadIfClean && !hasUnsentDraft) {
    location.reload();
    return true;
  }
  const banner = $('update-banner');
  if (banner) banner.hidden = false;
  return true;
}

async function recoverLiveConnection() {
  if (staticPreview || !room) return;
  const now = Date.now();
  if (now - lastRecoverAt < 1500) return;
  lastRecoverAt = now;
  const targetId = room.id;
  try {
    const ver = await api('/api/version').catch(() => null);
    if (ver?.version && handleServerVersion(ver.version, { autoReloadIfClean: true })) return;
    const [nextRooms, latestRoom] = await Promise.all([
      api('/api/rooms').catch(() => null),
      api(route(targetId)).catch(() => null),
    ]);
    if (Array.isArray(nextRooms)) {
      rooms = nextRooms;
      renderRooms();
    }
    if (latestRoom && room?.id === targetId) {
      room = latestRoom;
      if (composerError === '채팅 연결을 복구하는 중입니다…') composerError = '';
      render();
    }
    if (room?.id === targetId && (!stream || stream.readyState !== EventSource.OPEN || Date.now() - lastStreamBeat > 35000)) {
      stream?.close();
      connectRoom(targetId);
    }
  } catch {}
}

let toastTimer = null;
let toastView = null;
// 알림은 상태 줄과 대화 사이의 한 줄로 끼어들어 대화를 아래로 밀어냅니다(대화 내용을 덮지 않습니다).
// 줄이 생기고 없어질 때 대화의 아래쪽(마지막 메시지와 그 버튼)이 제자리에 남도록 스크롤 위치를 같은 만큼 옮깁니다.
// 높이 차이를 더하지 않고 '맨 아래에서 떨어진 거리'를 지킵니다. 맨 아래에 있을 때는 브라우저가 이미 scrollTop을 줄여 주므로
// 차이를 더하면 두 번 옮겨집니다.
function keepChatBottom(change) {
  const scroll = $('scroll');
  const fromBottom = scroll ? scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight : 0;
  change();
  if (scroll) scroll.scrollTop = scroll.scrollHeight - scroll.clientHeight - fromBottom;
}
function hideAppToast() {
  if (toastTimer) {
    clearTimeout(toastTimer);
    toastTimer = null;
  }
  toastView = null;
  const el = $('app-toast');
  if (el && !el.hidden) keepChatBottom(() => { el.hidden = true; });
}
function showAppToast({ kind = 'done', title = '', body = '', persistent = false, onView = null } = {}) {
  const el = $('app-toast');
  if (!el || !title) return;
  if (toastTimer) {
    clearTimeout(toastTimer);
    toastTimer = null;
  }
  el.classList.remove('is-approval', 'is-error', 'is-partial');
  // 상태 아이콘(경고·오류·완료)을 맨 앞에 둡니다. 색은 알림 왼쪽 띠와 같습니다.
  let icon = el.querySelector('.app-toast-icon');
  if (!icon) {
    icon = node('span', 'app-toast-icon');
    icon.setAttribute('aria-hidden', 'true');
    el.prepend(icon);
  }
  icon.replaceChildren(createStatusIcon(kind === 'error' ? 'failed' : kind === 'done' ? 'done' : 'approval', 16));
  if (kind === 'approval' || kind === 'question') el.classList.add('is-approval');
  else if (kind === 'error') el.classList.add('is-error');
  else if (kind === 'partial') el.classList.add('is-partial');
  statusText($('app-toast-title'), title);
  statusText($('app-toast-text'), body);
  toastView = onView;
  $('app-toast-view').hidden = !onView;
  if (el.hidden) keepChatBottom(() => { el.hidden = false; });
  if (!persistent) {
    toastTimer = setTimeout(() => hideAppToast(), 7500);
  }
}
$('app-toast-close')?.addEventListener('click', hideAppToast);
$('app-toast-view')?.addEventListener('click', () => {
  const view = toastView;
  hideAppToast();
  view?.();
});
// 보류로 끝난 실행의 가장 최근 보류 메시지입니다(알림의 '보기'가 이 메시지로 갑니다).
const latestHeldMessage = () => (room?.messages || []).findLast(entry => agentIds.includes(entry.author) && heldEntry(entry) && (!room?.run?.id || entry.runId === room.run.id));
// 메시지가 대화 스크롤 안에서 절반 이상 보이는지입니다.
function messageOnScreen(id) {
  const scroll = $('scroll');
  const item = id && scroll?.querySelector('#messages [data-id="' + CSS.escape(id) + '"]');
  if (!item) return false;
  const view = scroll.getBoundingClientRect();
  const box = item.getBoundingClientRect();
  const visible = Math.min(view.bottom, box.bottom) - Math.max(view.top, box.top);
  return visible > 0 && visible >= Math.min(box.height, view.height) / 2;
}
document.addEventListener('visibilitychange', () => {
  if (document.visibilityState === 'visible' && $('app-toast')?.classList.contains('is-approval') && room?.run?.mcpPermissions?.length) hideAppToast();
});

function connectRoom(id) {
  const connection = new EventSource(authUrl(route(id) + '/events'));
  stream = connection;
  lastStreamBeat = Date.now();
  connection.addEventListener('server-info', event => {
    if (stream !== connection) return;
    lastStreamBeat = Date.now();
    readRooms(connection);
    try {
      const info = JSON.parse(event.data);
      handleServerVersion(info?.version);
    } catch {}
  });
  connection.addEventListener('ping', () => {
    if (stream === connection) lastStreamBeat = Date.now();
  });
  connection.addEventListener('room', event => {
    if (stream !== connection) return;
    lastStreamBeat = Date.now();
    if (composerError === '채팅 연결을 복구하는 중입니다…') composerError = '';
    const nextRoom = JSON.parse(event.data);
    const prevStatus = room?.run?.status;
    const prevAwait = Boolean(room?.run?.awaitingReply);
    const prevPerms = room?.run?.mcpPermissions?.length || 0;
    const live = status => ['running', 'stopping'].includes(status);
    const ended = live(prevStatus) && !live(nextRoom.run?.status);
    maybeNotify(room, nextRoom, notifyEnabled, {
      onToast: toast => {
        // 보고 있는 방의 승인 카드는 입력창 바로 위에 뜨므로 같은 내용의 화면 알림은 띄우지 않습니다(입력창 버튼을 가리지 않게).
        // 창이 가려져 있으면 데스크톱 알림이 대신 알리고, 돌아왔을 때 카드가 남아 있으면 화면 알림을 거둡니다.
        if (toast.kind === 'approval' && document.visibilityState === 'visible') return;
        // 보류로 끝난 실행: 그 보류 메시지가 지금 화면에 보이면 같은 내용의 화면 알림은 띄우지 않습니다(승인 알림과 같은 원칙).
        // 띄울 때는 그 메시지로 가는 '보기' 하나를 둡니다.
        // 이 알림은 새 방 상태를 그리기 전에 오므로, 보류 메시지가 화면에 보이는지는 대화를 다시 그린 뒤에 봅니다.
        if (!toast.held) return showAppToast(toast);
        afterLiveRender(() => {
          const held = latestHeldMessage();
          if (held && document.visibilityState === 'visible' && messageOnScreen(held.id)) return;
          showAppToast(held ? { ...toast, onView: () => revealMessage($('messages'), held.id) } : toast);
        });
      },
    });
    if (ended && ['done', 'partial', 'blocked', 'error'].includes(nextRoom.run?.status)) {
      soundUi?.playCompletion?.();
    } else if ((!prevAwait && nextRoom.run?.awaitingReply) || ((nextRoom.run?.mcpPermissions?.length || 0) > prevPerms)) {
      soundUi?.playAttention?.();
    }
    const immediate = promptRoomRender(room, nextRoom);
    room = nextRoom;
    if (acceptedRun?.id === room.run?.id) acceptedRun = undefined;
    scheduleLiveRender(true, immediate);
    if (ended && nextRoom.run?.status === 'done' && !nextRoom.demo && nextRoom.workspace) {
      previewUi?.reloadIfInteractive();
    }
    if (ended) {
      fetchReputation();
      fetchGitInfo(room.id);
    }
  });
  connection.addEventListener('room-delta', event => {
    if (stream === connection) {
      lastStreamBeat = Date.now();
      applyRoomDelta(JSON.parse(event.data));
    }
  });
  connection.addEventListener('room-daemons', event => {
    if (stream === connection) {
      const daemons = JSON.parse(event.data).daemons || [];
      codeUi.applyDaemons(daemons);
      terminalUi.applyJobs(daemons);
      previewUi?.handleDaemonsUpdate(daemons, { autoOpenOnNewPort: running() });
    }
  });
  connection.addEventListener('room-browser', event => {
    if (stream === connection) {
      previewUi?.handleAgentBrowserEvent(JSON.parse(event.data));
    }
  });
  connection.addEventListener('room-summary', event => {
    if (stream === connection) {
      updateRoomSummary(JSON.parse(event.data));
      sessionMail.sync();
    }
  });
  connection.addEventListener('room-deleted', event => {
    if (stream !== connection) return;
    const { id: deletedId } = JSON.parse(event.data);
    rooms = rooms.filter(item => item.id !== deletedId);
    renderRooms();
    if (room?.id === deletedId) openNextRoom();
  });
  connection.addEventListener('storage', event => {
    if (stream === connection) storageUi.setStorageState(JSON.parse(event.data));
  });
  connection.onerror = () => {
    if (stream !== connection) return;
    if (window.quorumNativeClassic && connection.readyState === EventSource.CLOSED) {
      refreshNativeSession().then(async ok => {
        if (stream !== connection) return;
        if (ok && room?.id === id) {
          const current = await api('/api/rooms');
          if (stream !== connection || room?.id !== id) return;
          rooms = current;
          renderRooms();
          if (byId(rooms, id)) connectRoom(id);
          else await openNextRoom();
        } else {
          composerError = '브라우저 연결이 해제됐습니다. 새로고침한 뒤 다시 연결하세요.';
          renderComposer();
        }
      }).catch(() => {});
    }
    composerError = '채팅 연결을 복구하는 중입니다…';
    renderComposer();
  };
}

// 서버는 연결한 뒤에 바뀐 세션만 알려 줍니다. 연결하는 사이에 바뀐 것(새 세션의 첫 실행 등)은 목록을 다시 읽어 맞춥니다.
async function readRooms(connection) {
  const next = await api('/api/rooms').catch(() => null);
  if (stream !== connection || !Array.isArray(next)) return;
  // 기다리는 동안 연결이 더 새 소식을 알려 준 줄은 그대로 둡니다.
  const newer = (shown, row) => (shown?.updatedAt > row.updatedAt ? shown : row);
  rooms = next.map(row => newer(byId(rooms, row.id), row));
  renderRooms();
}

async function fetchReputation() {
  try {
    const data = await api('/api/reputation');
    modelReputation = Array.isArray(data?.models) ? data.models : [];
    renderMembers();
  } catch {}
}

async function fetchGitInfo(id) {
  projectMcpUi.refresh(room?.id === id ? room : null);
  if (!room || room.id !== id || room.demo || !room.workspace) {
    gitInfo = null;
    render();
    return;
  }
  const revision = ++gitRevision;
  const info = await readGitInfo(() => api(route(id) + '/git-info'), gitInfo);
  if (room?.id !== id || revision !== gitRevision) return;
  gitInfo = info;
  render();
}

// 프로젝트를 옮기거나 빼고 세션을 복원하면 여러 세션이 한꺼번에 바뀝니다.
async function reloadSessions() {
  const next = await api('/api/rooms').catch(() => null);
  if (!Array.isArray(next)) return;
  rooms = next;
  renderRooms();
  if (room && !byId(rooms, room.id)) await openNextRoom();
  else if (room && byId(rooms, room.id).workspace !== room.workspace) await selectRoom(room.id);
  else renderComposer();
}

// 열려 있던 세션이 없어지면 다음 세션을, 남은 세션이 없으면 첫 화면을 엽니다.
function openNextRoom() {
  return rooms[0] ? selectRoom(rooms[0].id) : leaveRoom();
}

function closeRoomDialogs() {
  for (const dialog of ['task-dialog', 'plan-dialog', 'run-dialog', 'settings-dialog']) if ($(dialog).open) $(dialog).close();
}

function leaveRoom() {
  switched += 1;
  stream?.close();
  stream = undefined;
  room = null;
  gitInfo = null;
  composerTaskId = '';
  composerError = '';
  composerExtras.resetRoom();
  $('draft').value = '';
  previewUi.onRoomChanged();
  hideAppToast();
  closeRoomDialogs();
  togglePanel(null);
  render();
}

async function selectRoom(id, { runId, atRequest = false, searchRevision, messageId } = {}) {
  const transition = ++switched;
  const starting = !room;
  const fromSearch = searchRevision !== undefined;
  const current = () => transition === switched && (!fromSearch || searchUi.isCurrent(searchRevision));
  try {
    const selected = await api(route(id));
    if (!current()) return false;
    const run = runId && byId(selected.history || [], runId);
    const missingRun = '이 실행 기록을 찾을 수 없습니다.';
    const message = messageId || (atRequest && selected.messages.find(item => item.runId === runId && item.author === 'user')?.id);
    // 실행 기록 결과(runId)에서만 기록이 없을 때 멈춥니다. 세션·메시지 결과는 세션을 엽니다.
    if (fromSearch && runId && !run && !message) {
      searchUi.setRunSearchStatus(missingRun, true);
      return false;
    }

    const switchingRoom = room?.id !== id;
    if (switchingRoom) {
      if (room) keepDraft(draftScope(room.id, composerTaskId), $('draft').value);
      stream?.close();
      stream = undefined;
      try { localStorage.setItem(localRoom, id); } catch {}
      composerTaskId = '';
      planScope = '';
      lastPlanId = undefined;
      taskFilter = 'all';
      splitTaskId = '';
      selectedRunId = '';
      selectedDiffPath = '';
      composerExtras.resetRoom();
      gitInfo = null;
      $('worktree-select').dataset.signature = '';
      $('computer-use').checked = Boolean(!selected.demo && selected.computerUse);
      clearContinuation();
      $('draft').value = savedDraft(id);
      togglePanel(null);
      closeRoomDialogs();
    }
    room = selected;
    if (!selected.demo) {
      const key = projectKeyForRoom(selected);
      if (collapsedProjects.delete(key)) saveCollapsedProjects();
    }
    if (acceptedRun?.roomId === id) acceptedRun = undefined;
    composerError = runId && !run ? missingRun : '';
    renderRooms();
    render(switchingRoom);
    if (switchingRoom) previewUi?.onRoomChanged(selected);
    if (switchingRoom && !staticPreview) {
      connectRoom(id);
      fetchGitInfo(id);
    }
    if (fromSearch) searchUi.closeIfOpen();
    // 찾은 메시지가 접힌 의견 안이면 펼친 뒤 이동합니다.
    if (message) revealMessage($('messages'), message);
    else if (run) showRun(run);
    else if (!starting) startWriting();
    return true;
  } catch (error) {
    if (!current()) return false;
    if (fromSearch) {
      searchUi.setRunSearchStatus(error.status === 404 ? '삭제된 세션입니다. 다른 결과를 고르세요.' : '세션을 열지 못했습니다. 다시 고르세요.', true);
    } else {
      composerError = error.message;
      renderComposer();
    }
    return false;
  }
}

function mention(id) {
  if (composerTaskId) selectTarget('');
  const token = '@' + people[id].name;
  const input = $('draft');
  if (!input.value.split(/\s+/).includes(token)) {
    input.value = input.value.trimEnd() + (input.value.trim() ? ' ' : '') + token + ' ';
    if (room) keepDraft(room.id, input.value);
  }
  togglePanel(null);
  closeComposerTools();
  fitDraft(input);
  input.focus();
  input.setSelectionRange(input.value.length, input.value.length);
}

function selectTarget(id, focus = false) {
  if (!room || (id && !taskById(id))) return;
  if (composerTaskId !== id) {
    composerExtras.hideMentionPopover();
    const input = $('draft');
    keepDraft(draftScope(room.id, composerTaskId), input.value);
    composerTaskId = id;
    $('computer-use').checked = Boolean(room && !room.demo && room.computerUse);
    clearContinuation();
    input.value = savedDraft(draftScope(room.id, id));
    composerError = '';
    renderComposer();
  }
  if (focus) {
    togglePanel(null);
    $('draft').focus();
  }
}

function openTaskSplit(id) {
  const task = taskById(id);
  if (!task) return;
  splitTaskId = id;
  $('split-task-draft').value = savedDraft(draftScope(room.id, id));
  fitDraft($('split-task-draft'));
  $('split-task-computer-use').checked = Boolean(room && !room.demo && room.computerUse);
  $('split-task-error').textContent = '';
  setStudioTab('tasks');
  setInspectorOpen(true);
  renderTasks();
  renderSplitTask(true);
  if (!touchScreen.matches) $($('split-task-draft').disabled ? 'split-task-back' : 'split-task-draft').focus();
}

function showTask(id, trigger, pastStatus) {
  if (!taskById(id)) return;
  sessionTaskId = id;
  sessionRunStatus = pastStatus;
  taskReturnFocus = trigger;
  $('task-draft').value = savedDraft(draftScope(room.id, id));
  fitDraft($('task-draft'));
  $('task-computer-use').checked = Boolean(room && !room.demo && room.computerUse);
  $('task-error').textContent = '';
  openModal($('task-dialog'));
  renderTask(true);
}

$('task-dialog').addEventListener('close', () => {
  if ($('task-dialog').open) return;
  const card = $('tasks').querySelector('.task-card[data-task-id="' + CSS.escape(sessionTaskId || '') + '"]');
  const target = taskReturnFocus?.isConnected ? taskReturnFocus : card;
  if (document.querySelector('dialog[open]')) return;
  if (target?.getClientRects().length) target.focus();
  else $('draft').focus();
});

$('task-jump-latest').onclick = () => {
  const item = $('task-messages').querySelector('.latest-message');
  if (item) revealMessage($('task-messages'), item.dataset.id);
};

function clearContinuation() {
  $('continuation-choice').hidden = true;
  $('continuation-choices').replaceChildren();
}

function askContinuation(error, text) {
  const panel = $('continuation-choice');
  const list = $('continuation-choices');
  const { taskIds, mode } = error.continuation;
  const input = $('draft');
  const tasks = taskIds.map(taskById).filter(Boolean);
  $('continuation-question').textContent = error.message;
  list.replaceChildren(...tasks.map(task => {
    const choice = button('secondary continuation-task', undefined, () => {
      if (input.value.trim() !== text || composerTaskId || sending || running()) return;
      input.focus();
      sendMessage({ textarea: input, mode, taskId: task.id });
    });
    choice.append(node('span', 'continuation-agent', assignedName(task)), node('span', '', task.title));
    return choice;
  }));
  panel.hidden = false;
  panel.focus({ preventScroll: true });
}

// 이름을 짓지 않은 세션은 처음 보낸 요청에서 이름을 얻습니다. 이름을 못 바꿔도 요청은 보냅니다.
async function nameFromRequest(id, request) {
  if (room.name !== defaultSessionName || room.messages.some(entry => entry.author === 'user')) return;
  const name = sessionName(request);
  if (name === defaultSessionName) return;
  const updated = await api(route(id) + '/settings', { name, notes: room.notes || '', coordinator: room.coordinator || 'codex' }).catch(() => null);
  if (updated && room?.id === id) room = updated;
}

async function sendMessage({ textarea, mode, preset, taskId }) {
  if (!room || sending || running() || awaitingRun() || savingComputerUse) return;
  const roomId = room.id;
  const inRoom = textarea === $('draft');
  const inSplit = textarea === $('split-task-draft');
  const sourceTask = inRoom ? composerTaskId : taskId;
  // A continuation choice can supply a target after the room draft was
  // composed. Only the source determines which draft owns the attachments.
  const roomDraft = inRoom && !sourceTask;
  if (roomDraft && composerExtras.isUploading()) return;
  const scope = draftScope(roomId, sourceTask);
  const computerId = inRoom ? 'computer-use' : inSplit ? 'split-task-computer-use' : 'task-computer-use';
  // 작업 대화에서 보낸 글의 오류만 그 창에 적고, 나머지는 입력창에 적습니다.
  const errorId = inRoom || !taskId ? null : inSplit ? 'split-task-error' : 'task-error';
  const computerOption = $(computerId);
  const content = textarea.value.trim();
  const stagedCitations = inRoom && !taskId ? (citationsUi?.getCitations(roomId) || []) : [];
  const request = composerRequest(content, { room, taskId, citations: stagedCitations, override: mode, commands: roomCommands(), readOnly: readOnlyTask(taskId) });
  if (request.error) {
    if (errorId) $(errorId).textContent = request.error;
    else {
      composerError = request.error;
      renderComposer();
    }
    return;
  }
  mode = request.mode;
  const worktreeOption = inRoom && !taskId && mode === 'team' && !$('worktree-picker').hidden
    ? $('worktree-select').value || undefined : undefined;
  const staged = roomDraft ? composerExtras.getOutgoingAttachments() : [];
  const outgoingAttachments = staged.length ? staged : undefined;
  if (!content && !outgoingAttachments?.length && !stagedCitations.length) return;
  const outgoingText = request.text || (staged.some(isDocumentAttachment) ? '첨부 파일을 확인해 주세요.' : '첨부 이미지를 확인해 주세요.');
  const computerUse = request.allowComputer && computerOption.checked && !computerOption.disabled
    && (!window.quorumNativeClassic || (inRoom && !sourceTask && nativeBrowserRequest(room, {
      mode, text: outgoingText, taskId, preset, worktree: worktreeOption,
    })));
  if (inRoom) {
    clearContinuation();
    composerExtras.hideMentionPopover();
    voiceUi?.stop();
  }
  composerError = '';
  $('task-error').textContent = '';
  $('split-task-error').textContent = '';
  sending = true;
  renderComposer();
  renderTask();
  try {
    await nameFromRequest(roomId, content);
    const { runId } = await api(route(roomId) + '/message', {
      text: outgoingText,
      mode,
      ...(inRoom && !taskId && mode === 'auto' && {
        planSelection: inlinePlanSelection(room?.plan, inlinePlanId, inlinePlanDrafts),
      }),
      ...(preset && { preset }),
      taskId,
      computerUse,
      worktree: worktreeOption,
      attachments: outgoingAttachments,
      fromRoom: taskId && inRoom ? true : undefined,
    });
    if (outgoingAttachments) composerExtras.clearAttachments(roomId);
    if (stagedCitations.length) citationsUi?.clearCitations(roomId);
    if (savedDraft(scope).trim() === content) keepDraft(scope, '');
    if (room?.id === roomId) {
      if (composerTaskId === (sourceTask || '') && $('draft').value.trim() === content) $('draft').value = '';
      if ($('task-dialog').open && sessionTaskId === taskId && $('task-draft').value.trim() === content) $('task-draft').value = '';
      if (splitTaskId === taskId && $('split-task-draft').value.trim() === content) $('split-task-draft').value = '';
      if (room.run?.id !== runId) {
        acceptedRun = { id: runId, roomId, taskId, at: new Date().toISOString() };
        renderComposer();
        renderTask();
        const before = room;
        const latest = await api(route(roomId)).catch(() => null);
        if (latest?.run?.id === runId && room === before) {
          room = latest;
          acceptedRun = undefined;
        }
      }
      render(room?.id === roomId);
    }
  } catch (error) {
    if (room?.id === roomId) {
      if (!errorId && (!inRoom || composerTaskId === (sourceTask || '') && textarea.value.trim() === content)) {
        if (error.continuation) askContinuation(error, content);
        else composerError = outgoingAttachments ? attachmentErrorMessage(error) : error.message;
      }
      if (errorId && (inSplit ? splitTaskId === taskId : sessionTaskId === taskId)) $(errorId).textContent = error.message;
    }
  } finally {
    sending = false;
    renderComposer();
    renderTask();
  }
}

async function stopMessage() {
  if (!running()) return;
  try {
    await api(route() + '/stop', {});
  } catch (error) {
    composerError = error.message;
    renderComposer();
  }
}

// 원격 기기로 지침과 메모를 보낼 때마다 Mac에 허용을 묻는 창이 뜹니다. 아무도 누르지 않은 것을 묻지 않도록 거기서는 읽지 않습니다.
async function fetchRoomMemory(id) {
  if (studioPage) return;
  try {
    const data = await api(route(id) + '/memory');
    if (room?.id === id) {
      roomMemory = data;
      memoryRoomId = id;
      renderDirectWorkDraft();
      renderMembers();
    }
  } catch {}
}

async function compactCurrentRoom() {
  if (!room || room.demo || running() || sending || compacting) return;
  const id = room.id;
  compacting = true;
  renderMembers();
  try {
    const updated = await api(route(id) + '/compact', { useLlm: true });
    if (room?.id === id) {
      room = updated;
      render();
    }
  } catch (error) {
    composerError = error.message;
    renderComposer();
  } finally {
    compacting = false;
    renderMembers();
  }
}

async function saveCompactedMemory() {
  if (!room || room.demo || !room.workspace || !room.compactedMemory?.summary || running() || sending || compacting) return;
  const id = room.id;
  compacting = true;
  renderMembers();
  try {
    const res = await api(route(id) + '/memory', { content: room.compactedMemory.summary, heading: room.name });
    if (room?.id === id) {
      if (res.room) room = res.room;
      fetchRoomMemory(id);
      render();
    }
  } catch (error) {
    composerError = error.message;
    renderComposer();
  } finally {
    compacting = false;
    renderMembers();
  }
}

async function sendSteer() {
  if (!running() || !room || room.demo || sending) return;
  const roomId = room.id;
  const scope = draftScope(roomId, composerTaskId);
  const content = $('draft').value.trim();
  if (!content) return;
  const note = runNote(content, citationsUi?.getCitations(roomId));
  composerError = note.error || '';
  sending = !note.error;
  renderComposer();
  if (note.error) return;
  try {
    await api(route(roomId) + '/steer', note);
    citationsUi?.clearCitations(roomId);
    if (savedDraft(scope).trim() === content) keepDraft(scope, '');
    if (room?.id === roomId && $('draft').value.trim() === content) $('draft').value = '';
    fitDraft();
  } catch (error) {
    composerError = error.message;
  } finally {
    sending = false;
    renderComposer();
  }
}

// 계정 프로필(연결 · 사용량 창)입니다. 다시 그려도 열린 양식과 입력 중인 값을 잃지 않게 에이전트별로 여기에 둡니다.
const accountUi = {};
const accountState = id => (accountUi[id] ??= { mode: '', name: '', dir: '', rename: '', message: '', error: '', busy: false, open: false });
let accountFocus = '';
let billingState = { entries: {}, portals: {} };
let billingEditAgent = '';
let billingSaving = false;
const loginLive = {};

const {
  focusKey, withObject, variableSubject, profileStatus, stopLoginPolling, resumeLoginPolling,
  clearAntigravityDraft, renderAntigravityLogin,
  startOneClickLogin, accountAction, switchProfile, accountForm, textField, renderLoginLiveBox,
} = createAccountController({
  $,
  people,
  getLinks: () => links,
  accountState,
  loginLive,
  isChecking: () => checking,
  setAccountFocus: next => { accountFocus = next; },
  renderEngineStrip,
  refreshConnections,
  renderConnections,
  showAppToast,
  byId,
  node,
  button,
  api,
  t,
});

const earliestBillingAlert = () => pickEarliestBillingAlert({ agentIds, links, people, billingState, byId });

async function refreshBilling() {
  if (staticPreview || studioPage) return;
  try {
    const res = await api('/api/billing');
    if (res && typeof res === 'object') {
      const next = { entries: res.entries || {}, portals: res.portals || {} };
      if (JSON.stringify(billingState) === JSON.stringify(next)) return;
      billingState = next;
      renderEngineStrip();
      if ($('connection-dialog')?.open) renderConnections();
    }
  } catch {}
}

const planLabels = {
  pro: 'Pro',
  prolite: 'Pro Lite',
  plus: 'Plus',
  team: 'Team',
  business: 'Business',
  max: 'Max',
  max_5x: 'Max 5x',
  max_20x: 'Max 20x',
};
const formatPlanLabel = plan => {
  const raw = String(plan || '').trim();
  if (!raw) return '';
  return planLabels[raw] || raw.replace(/_/g, ' ');
};

function loginHelp(id, profile) {
  const person = people[id];
  const profileId = profile?.id || 'default';
  const box = node('div', 'account-login');
  const local = !remoteUi.isRemoteClient();
  const terminal = node('details', 'connection-details');
  terminal.append(node('summary', 'disclosure', t('account.terminalLogin')));
  if (!local) box.append(node('p', 'field-hint', t('account.localLogin')));
  terminal.append(node('code', '', profile.loginCommand));
  const actions = node('div', 'account-actions');
  const browserLogin = button('secondary account-browser-login', t('account.browserLogin'), () => startOneClickLogin(id, profile));
  const pending = loginLive[`${id}:${profileId}`]?.status === 'pending';
  browserLogin.disabled = pending;
  const copy = button('quiet-button', '명령 복사', async () => {
    const ok = await copyText(profile.loginCommand);
    statusText(copy, ok ? '복사함' : '복사 못 함');
    setTimeout(() => statusText(copy, '명령 복사'), 1600);
  });
  copy.setAttribute('aria-label', `${person.name} ${profile.name} 계정 로그인 명령 복사`);
  const recheck = button('quiet-button', '상태 다시 확인', () => refreshConnections(true, true, { agent: id }));
  recheck.setAttribute('aria-label', `${person.name} 계정 로그인 상태 다시 확인`);
  recheck.disabled = checking;
  if (local) {
    actions.append(browserLogin);
    if (id === 'codex') {
      const deviceLogin = button('secondary', t('account.deviceLogin'), () => startOneClickLogin(id, profile, true));
      deviceLogin.disabled = pending;
      actions.append(deviceLogin);
    }
  }
  actions.append(recheck);
  box.append(actions);
  terminal.append(copy);
  box.append(terminal);
  const liveBox = renderLoginLiveBox(id, profileId);
  if (liveBox) box.append(liveBox);
  return box;
}

function providerLoginBox(id, link) {
  if (id === 'anti') return renderAntigravityLogin(!remoteUi.isRemoteClient());
  const active = link.profiles?.find(profile => profile.active);
  return loginHelp(id, active || {
    id: 'default', name: t('account.defaultProfile'), loginCommand: id === 'claude' ? 'claude auth login' : 'codex login',
  });
}

function renderAccount(id, link) {
  const person = people[id];
  const ui = accountState(id);
  const box = node('section', 'account-box');
  box.setAttribute('aria-label', person.name + ' 계정');
  const head = node('div', 'account-head');
  head.append(node('span', 'account-label', '계정'));
  if (link?.accountSwitch && !link.accountSwitch.supported) {
    head.append(node('strong', 'account-current', '기본'));
    box.append(head, node('p', 'field-hint account-unsupported', '이 CLI는 계정 전환을 지원하지 않습니다. ' + link.accountSwitch.reason));
    return box;
  }
  const profiles = link?.profiles || [];
  const current = profiles.find(profile => profile.active);
  head.append(node('strong', 'account-current', current?.name || '기본'));
  const currentPlan = formatPlanLabel(current?.plan || link?.account?.plan);
  if (currentPlan) head.append(node('span', 'account-plan', currentPlan));
  const email = link?.loggedIn ? link.account?.email : '';
  if (email) head.append(node('span', 'account-email', email));
  box.append(head);
  const overrides = link?.accountSwitch?.overrides || [];
  if (overrides.length) {
    box.append(node('p', 'field-hint account-override', `환경 변수 ${variableSubject(overrides)} 설정돼 있어 계정을 바꿔도 같은 로그인을 씁니다.`));
  }
  if (!profiles.length) return box;

  if (profiles.length >= 2) {
    const quick = node('div', 'account-quick-switch');
    quick.setAttribute('role', 'group');
    quick.setAttribute('aria-label', person.name + ' 빠른 계정 전환');
    for (const profile of profiles) {
      const planLabel = formatPlanLabel(profile.plan);
      const pillLabel = planLabel ? `${profile.name} · ${planLabel}` : profile.name;
      const pill = button('account-pill' + (profile.active ? ' is-active' : ''), pillLabel, () => {
        if (!profile.active) switchProfile(id, profile);
      });
      pill.setAttribute('aria-pressed', String(Boolean(profile.active)));
      pill.setAttribute('aria-label', profile.active ? `${profile.name} (사용 중)` : `${withObject(person.name)} ${profile.name} 계정으로 바로 바꾸기`);
      pill.disabled = ui.busy || Boolean(profile.active);
      quick.append(pill);
    }
    box.append(quick);
  }

  const manage = node('details', 'account-manage');
  manage.open = ui.open || Boolean(ui.mode || ui.message || ui.error);
  manage.addEventListener('toggle', () => { ui.open = manage.open; });
  const summary = focusKey(node('summary', 'disclosure', `계정 추가·관리 (${profiles.length})`), 'manage-' + id);
  manage.append(summary);

  const list = node('ul', 'account-list');
  list.setAttribute('aria-label', person.name + ' 계정 목록');
  for (const profile of profiles) {
    const item = node('li', 'account-item' + (profile.active ? ' is-active' : ''));
    const line = node('div', 'account-line');
    if (ui.mode === 'rename:' + profile.id) {
      item.append(accountForm(id, {
        label: `${person.name} ${profile.name} 계정 이름 바꾸기`,
        submitText: '이름 저장',
        fields: [textField('새 이름', {
          key: 'rename-' + id, value: ui.rename, maxLength: 32, required: true, onInput: value => { ui.rename = value; },
        })],
        onSubmit: () => accountAction(id, '/profiles/' + encodeURIComponent(profile.id) + '/rename', { name: ui.rename }, () => {
          ui.mode = '';
          ui.message = `계정 이름을 ‘${ui.rename.trim()}’(으)로 바꿨습니다.`;
          accountFocus = 'message-' + id;
        }),
      }));
    } else {
      const name = node('span', 'account-name', profile.name);
      const profilePlan = formatPlanLabel(profile.plan);
      const [tone, text] = profileStatus(profile, link);
      line.append(name);
      if (profilePlan) line.append(node('span', 'account-plan', profilePlan));
      line.append(node('span', 'account-status is-' + tone, text));
      if (profile.active) line.append(node('span', 'account-using', '사용 중'));
      item.append(line);
      const actions = node('div', 'account-actions');
      if (!profile.active) {
        const use = focusKey(button('quiet-button', '이 계정 쓰기', () => switchProfile(id, profile)), 'use-' + id + '-' + profile.id);
        use.setAttribute('aria-label', `${withObject(person.name)} ${profile.name} 계정으로 바꾸기`);
        use.disabled = ui.busy;
        actions.append(use);
      }
      if (!profile.default) {
        const rename = button('quiet-button', '이름 바꾸기', () => {
          ui.mode = 'rename:' + profile.id;
          ui.rename = profile.name;
          ui.error = '';
          ui.message = '';
          accountFocus = 'rename-' + id;
          renderConnections();
        });
        rename.setAttribute('aria-label', `${person.name} ${profile.name} 계정 이름 바꾸기`);
        rename.disabled = ui.busy;
        actions.append(rename);
        if (!profile.active) {
          const remove = button('quiet-button account-delete', '삭제', () => {
            ui.mode = 'delete:' + profile.id;
            ui.error = '';
            ui.message = '';
            accountFocus = 'confirm-' + id + '-' + profile.id;
            renderConnections();
          });
          remove.setAttribute('aria-label', `${person.name} ${profile.name} 계정 삭제`);
          remove.disabled = ui.busy;
          actions.append(remove);
        }
      }
      if (actions.children.length) item.append(actions);
      if (!profile.default) {
        item.append(node('p', 'field-hint account-path', (profile.managed ? '앱이 만든 설정 폴더: ' : '지정한 설정 폴더: ') + profile.dir));
      }
      const needsLogin = profile.loggedIn === false || (!profile.default && profile.loggedIn === null && !checking);
      if (needsLogin && !profile.active && link.installed !== false) item.append(loginHelp(id, profile));
    }
    if (ui.mode === 'login:' + profile.id) {
      const confirm = node('div', 'account-confirm');
      confirm.setAttribute('role', 'group');
      confirm.setAttribute('aria-label', `${profile.name} 계정 로그인 안내`);
      confirm.append(node('p', '', `‘${profile.name}’ 계정은 아직 로그인하지 않았습니다. 위 명령으로 먼저 로그인하세요. 지금 바꾸면 로그인할 때까지 ${person.name}의 요청이 실패합니다.`));
      const actions = node('div', 'account-actions');
      actions.append(
        focusKey(button('secondary', '취소', () => { ui.mode = ''; accountFocus = 'use-' + id + '-' + profile.id; renderConnections(); }), 'confirm-' + id + '-' + profile.id),
        button('secondary', '그래도 바꾸기', () => switchProfile(id, profile, true)),
      );
      confirm.append(actions);
      item.append(confirm);
    }
    if (ui.mode === 'delete:' + profile.id) {
      const confirm = node('div', 'account-confirm');
      confirm.setAttribute('role', 'group');
      confirm.setAttribute('aria-label', `${profile.name} 계정 삭제 확인`);
      confirm.append(node('p', '', `‘${profile.name}’ 계정을 목록에서 뺍니다. 설정 폴더와 그 안의 로그인 정보는 지우지 않습니다.`));
      const actions = node('div', 'account-actions');
      const remove = button('secondary stop', '목록에서 빼기', () => accountAction(id, '/profiles/' + encodeURIComponent(profile.id) + '/delete', {}, result => {
        ui.mode = '';
        ui.message = `‘${profile.name}’ 계정을 목록에서 뺐습니다. 설정 폴더는 그대로 있습니다: ${result.removed?.dir || profile.dir}`;
        accountFocus = 'message-' + id;
      }));
      remove.disabled = ui.busy;
      actions.append(
        focusKey(button('secondary', '취소', () => { ui.mode = ''; accountFocus = 'manage-' + id; renderConnections(); }), 'confirm-' + id + '-' + profile.id),
        remove,
      );
      confirm.append(actions);
      item.append(confirm);
    }
    list.append(item);
  }
  manage.append(list);

  if (ui.mode === 'add') {
    manage.append(accountForm(id, {
      label: person.name + ' 계정 추가',
      submitText: '계정 추가',
      fields: [
        textField('계정 이름', { key: 'add-name-' + id, value: ui.name, maxLength: 32, required: true, placeholder: '예: 회사', onInput: value => { ui.name = value; } }),
        textField('설정 폴더', { key: 'add-dir-' + id, value: ui.dir, maxLength: 1024, optional: true, placeholder: '비워 두면 앱이 새 폴더를 만듭니다', onInput: value => { ui.dir = value; } }),
        node('p', 'field-hint', '이미 로그인해 둔 설정 폴더가 있으면 전체 경로를 입력하세요. 홈 폴더 안의 폴더만 쓸 수 있습니다.'),
        node('p', 'field-hint', '앱이 만드는 새 폴더는 비어 있어 기본 계정의 개인 설정·MCP 서버·플러그인이 따라오지 않습니다.'),
      ],
      onSubmit: () => {
        const name = ui.name.trim();
        accountAction(id, '/profiles', { name: ui.name, ...(ui.dir.trim() && { dir: ui.dir.trim() }) }, () => {
          ui.mode = '';
          ui.name = '';
          ui.dir = '';
          ui.message = `‘${name}’ 계정을 추가했습니다. 목록의 명령으로 터미널에서 로그인한 뒤 계정을 바꾸세요.`;
          accountFocus = 'message-' + id;
        });
      },
    }));
  } else {
    const add = focusKey(button('quiet-button account-add', '계정 추가', () => {
      ui.mode = 'add';
      ui.error = '';
      ui.message = '';
      accountFocus = 'add-name-' + id;
      renderConnections();
    }), 'add-' + id);
    add.setAttribute('aria-label', person.name + ' 계정 추가');
    add.disabled = ui.busy;
    manage.append(add);
  }
  const message = focusKey(node('p', 'account-message', ui.message), 'message-' + id);
  message.setAttribute('role', 'status');
  message.tabIndex = -1;
  const error = focusKey(node('p', 'form-error', ui.error), 'error-' + id);
  error.setAttribute('role', 'alert');
  error.tabIndex = -1;
  manage.append(message, error);
  box.append(manage);
  return box;
}

function renderBillingBox(id, link) {
  return renderBillingCard({
    id,
    link,
    billingState,
    editing: billingEditAgent === id,
    saving: billingSaving,
    t,
    node,
    button,
    api,
    onToggleEdit: next => { billingEditAgent = billingEditAgent === next ? '' : next; },
    onStateChange: next => { billingState = next; },
    onSavingChange: next => { billingSaving = next; },
    onRender: ({ refreshStrip } = {}) => {
      if (refreshStrip) renderEngineStrip();
      renderConnections();
    },
  });
}

async function installAgentCli(id) {
  const ui = accountState(id);
  if (ui.installing) return;
  ui.installing = true;
  ui.installError = '';
  renderConnections();
  try {
    await api('/api/accounts/' + id + '/install', {});
    await refreshConnections(true, true, { agent: id });
  } catch (error) {
    ui.installError = error.message;
  } finally {
    ui.installing = false;
    renderConnections();
  }
}

function renderConnections() {
  const list = $('connection-list');
  const focused = list.contains(document.activeElement) ? document.activeElement.dataset.focusKey : '';
  const expanded = new Set([...list.querySelectorAll('details[open]')].map(item => item.dataset.agent));
  list.replaceChildren(...agentIds.map(id => {
    const person = people[id];
    const link = byId(links, id);
    const li = node('li', 'connection-row');
    const bar = node('div', 'connection-lead');
    const name = node('strong', 'member-name', person.name + ' · ' + person.product);
    // 연결 상태는 오른쪽 패널 팀 탭과 같은 표기(6px 점 + 굵은 글자)입니다. '필요'·'실패'는 주황(inactive)입니다(5차 보정 B).
    const stateText = connectionLabel(id);
    const state = node('span', 'member-state connection-state' + (/실패|필요/.test(stateText) ? ' inactive' : ''));
    state.append(node('span', 'state-dot'), document.createTextNode(stateText));
    bar.append(avatar(id, true), name, state);
    li.append(bar, renderAccount(id, link), renderQuota(link, person, { checking, node, quantity, shortDate }));
    if (link?.loggedIn) {
      const account = link.account;
      if (account) {
        const fields = node('dl', 'connection-fields');
        const creditDisplay = account.creditsUnlimited
          ? t('info.unlimited')
          : account.creditsBalance
            ? `$${Number(account.creditsBalance).toLocaleString(getActiveLocale() === 'en' ? 'en-US' : 'ko-KR', { maximumFractionDigits: 2 })}` + (account.resetCreditsCount ? ` · ${t('info.resetCredits', { count: account.resetCreditsCount })}` : '')
            : '';
        let loginExpDisplay = '';
        if (account.loginExpiresAt) {
          const days = Math.ceil((Date.parse(account.loginExpiresAt) - Date.now()) / 86400000);
          loginExpDisplay = `${formatShortDate(account.loginExpiresAt)}` + (Number.isFinite(days) ? ` (D${days >= 0 ? '-' + days : '+' + Math.abs(days)})` : '');
        }
        const details = [
          ['연결 방식', account.method],
          ['계정', account.identityUnavailable ? 'CLI에서 계정 식별 정보를 제공하지 않습니다.' : ''],
          ['워크스페이스', account.workspace],
          ['플랜', formatPlanLabel(account.plan)],
          [t('info.credits'), creditDisplay],
          [t('info.loginExpires'), loginExpDisplay],
          ['이 세션의 모델', roomModel(id) ? modelText(roomModel(id)) : ''],
          ['CLI 기본 모델', link.defaultModel?.id],
          ['쓸 수 있는 기능', link.capabilities ? formatCapabilitiesSummary(link.capabilities) : ''],
        ];
        for (const [label, value] of details) {
          if (!value) continue;
          const field = node('div');
          field.append(node('dt', '', label), node('dd', '', value));
          fields.append(field);
        }
        if (fields.children.length) {
          const detailsEl = node('details', 'connection-details');
          detailsEl.dataset.agent = id;
          detailsEl.open = expanded.has(id);
          detailsEl.append(node('summary', 'disclosure', '계정·모델 정보'), fields);
          li.append(detailsEl);
        }
      } else if ($('connection-dialog').open && !checking) {
        li.append(node('p', 'field-hint connection-missing', '계정 정보를 확인하지 못했습니다. 연결을 다시 확인하세요.'));
      }
    }
    if (link?.connectionIssue) {
      const issues = { 'codex-start': 'account.codexStartFailed', 'cli-path': 'account.cliPathFailed', 'cli-start': 'account.cliStartFailed' };
      const issue = node('p', 'account-login-live is-error', t(issues[link.connectionIssue]));
      issue.setAttribute('role', 'status');
      li.append(issue);
    }
    if (link?.installed && !link.loggedIn && !link.connectionIssue) {
      li.append(providerLoginBox(id, link));
    } else if (link?.loggedIn && !remoteUi.isRemoteClient()) {
      const reconnect = node('details', 'connection-details');
      reconnect.dataset.agent = `${id}:reconnect`;
      reconnect.open = expanded.has(reconnect.dataset.agent);
      reconnect.append(node('summary', 'disclosure', t('account.reconnect')));
      if (reconnect.open) reconnect.append(providerLoginBox(id, link));
      reconnect.addEventListener('toggle', () => {
        if (reconnect.open && reconnect.children.length === 1) reconnect.append(providerLoginBox(id, link));
      });
      li.append(reconnect);
    }
    if (link && (!link.installed || link.connectionIssue === 'cli-start')) {
      const hrefs = { claude: 'https://code.claude.com/docs/en/setup', codex: 'https://learn.chatgpt.com/docs/cli', anti: 'https://antigravity.google/docs/cli/acp' };
      const ui = accountState(id);
      const actions = node('div', 'account-actions');
      if (link.installAvailable && !remoteUi.isRemoteClient()) {
        const install = button('secondary', t(ui.installing ? 'account.installingCli' : 'account.installCli'), () => installAgentCli(id));
        install.disabled = ui.installing;
        actions.append(install);
      }
      const help = node('a', 'connection-link', person.product + ' 설치 안내');
      help.href = hrefs[id];
      help.target = '_blank';
      help.rel = 'noreferrer';
      actions.append(help);
      li.append(actions);
      if (ui.installError || ui.installing) {
        const note = node('p', 'account-login-live' + (ui.installError ? ' is-error' : ''), ui.installError || t('account.installingCli'));
        note.setAttribute('role', ui.installError ? 'alert' : 'status');
        li.append(note);
      }
    }
    li.append(renderBillingBox(id, link));
    return li;
  }));
  const target = accountFocus || focused;
  accountFocus = '';
  if (target) list.querySelector(`[data-focus-key="${CSS.escape(target)}"]`)?.focus();
}

let connectionRequest = 0;
async function refreshConnections(refresh = false, details = false, { agent = '' } = {}) {
  const request = ++connectionRequest;
  checking = true;
  $('refresh-connections').disabled = true;
  statusText($('connection-status'), '계정 사용량을 불러오는 중입니다…');
  try {
    const params = new URLSearchParams();
    if (refresh) params.set('refresh', 'yes');
    if (details) params.set('details', 'yes');
    if (agent) params.set('agent', agent);
    const result = await api('/api/connections?' + params);
    if (request === connectionRequest) {
      links = result;
      statusText($('connection-status'), '');
    }
  } catch {
    if (request === connectionRequest) statusText($('connection-status'), '계정 사용량을 불러오지 못했습니다. 새로고침을 눌러 다시 확인하세요.');
  } finally {
    if (request === connectionRequest) {
      checking = false;
      $('refresh-connections').disabled = false;
      renderEngineStrip();
      renderConnections();
      mcpUi.renderAgentState();
      renderRoomModels();
      renderMembers();
      renderComposer();
      renderTask();
    }
  }
}

// 설치한 Mac 앱에서만 폴더 선택 창을 열 수 있습니다. 다른 곳에서는 폴더 경로를 적습니다.
const canChooseFolder = Boolean(window.quorumNativeClassic && !studioPage && navigator.platform.startsWith('Mac'));
const storageUi = createStorageController({
  $, node, button, openModal, togglePanel, statusText, api, runDate, quantity, pathBase,
  getRooms: () => rooms,
  onSessions: reloadSessions,
  openSession(id) {
    $('app-settings').close();
    selectRoom(id);
  },
});
const projectsUi = createProjectListController({
  $, node, button, openModal, togglePanel, statusText, api, pathBase,
  canChoose: canChooseFolder,
  getRooms: () => rooms,
  // 폴더가 없어지거나 돌아오거나, 프로젝트를 옮기거나 빼면 그 세션들도 달라집니다.
  onProjects(projects) {
    const paths = new Map(projects.map(project => [project.path, project.status]));
    if (rooms.some(item => item.workspace && !item.demo && (paths.get(item.workspace) || 'gone') !== (item.projectStatus || 'ready'))) return reloadSessions();
  },
});
const remoteUi = createRemoteController({
  studioPage,
  getRoom: () => room,
  $, node, button, openModal, togglePanel, statusText, api, runDate, copyText,
});
const mcpUi = createMcpController({
  getRoom: () => room,
  connectionLabel, $, node, button, openModal, togglePanel, statusText, api,
});
const sessionMail = connectSessionMail({ $, node, button, onFeed: () => render(), openImage: (...args) => composerExtras.openImageModal(...args), openModal, api, authUrl, selectRoom, getRooms: () => rooms, getRoom: () => room, sendHint: touchScreen.matches ? '' : commandKey + 'Enter로 보내기' });
const projectBoard = connectProjectBoard({ $, node, button, openModal, api, selectRoom, getRooms: () => rooms, getRoom: () => room });
const settingKeywords = {
  'settings-tab-connections': 'usage accounts connections 계정 할당량 로그인',
  'open-mcp': 'mcp server 서버 도구',
  'open-remote': 'remote qr tailscale phone 폰 휴대폰',
  'open-projects': 'project folder 폴더 위치 연결 제거',
  'open-storage': 'storage backup 데이터 저장 작업 사본 용량 세션 복원',
  'settings-tab-display': 'theme dark light language 테마 다크 라이트 언어',
  'settings-tab-notify': 'sound notification 알림음 소리',
  'open-run-metrics': 'metrics stats 토큰 시간',
};

// 설정 창의 항목은 이름과 여는 방법을 그 목록에서 그대로 가져옵니다.
const settingCommands = () => [...document.querySelectorAll('#app-settings .settings-nav-item:not([hidden])')]
  .map(tab => ({ label: tab.firstElementChild.textContent, hint: '설정', keywords: settingKeywords[tab.id], run: () => tab.click() }));

// 바로 바꾸는 명령에는 바꾼 뒤의 상태를 적습니다. changes가 있으면 검색 창이 저절로 고르지 않습니다.
function switchCommands() {
  const dark = matchMedia('(prefers-color-scheme: dark)').matches ? savedTheme() !== 'light' : savedTheme() === 'dark';
  const korean = resolveLocale() === 'ko';
  return [
    { label: dark ? '밝은 테마로 바꾸기' : '어두운 테마로 바꾸기', keywords: 'theme dark light 다크 라이트', run: () => chooseTheme(dark ? 'light' : 'dark') },
    { label: korean ? 'English로 바꾸기' : '한국어로 바꾸기', keywords: 'language locale 언어 영어 korean', run: () => selectLocaleChoice(korean ? 'en' : 'ko') },
    { label: soundUi.isEnabled() ? '알림음 끄기' : '알림음 켜기', keywords: 'sound mute 소리', run: () => { soundUi.toggle(); renderNotifySwitches(); } },
  ].map(command => ({ ...command, changes: true }));
}

function sessionCommands() {
  if (!room || room.demo) return [];
  const reviews = running() || sending || awaitingRun() ? [] : [
    { label: '변경 내용 검토', hint: '/review', keywords: 'diff pr consensus 리뷰 코드', run: () => prefillCommand('review') },
    { label: '설계 검토', hint: '/arch', keywords: 'architecture design adr 아키텍처', run: () => prefillCommand('arch') },
    { label: '기획서 검토', hint: '/redteam', keywords: 'redteam spec 허점 실패', run: () => prefillCommand('redteam') },
  ];
  return [
    { label: '세션 설정', keywords: 'settings verify rules 규칙 권한 테스트 폴더', run: () => openSettingsModal() },
    { label: '터미널', keys: commandKey + 'J', keywords: 'terminal shell cmd 셸 명령', run: () => terminalUi.toggle() },
    ...reviews,
    { label: '예약 실행', keywords: 'automation schedule cron 자동화 매일', run: () => orcaToolsUi.openWorkspaceHub('automations') },
    { label: '지침 · 기억 파일', keywords: 'soul memory markdown 메모리', run: () => orcaToolsUi.openWorkspaceHub('memory') },
    ...($('open-decisions').hidden ? [] : [{ label: '결정 기록', keywords: 'decisions ledger adr', run: () => quorumUi.openDecisionLedger(room) }]),
    { label: '외부 CLI 세션 가져오기', keywords: 'adopt import claude codex', run: () => orcaToolsUi.openAdoptSessionDialog() },
  ];
}

const searchUi = createSearchController({
  $, node, button, statusText, api, selectRoom, people, runDate, highlightParts,
  getRooms: () => rooms,
  getRoom: () => room,
  getQuickActions: () => [
    { label: '새 세션', keywords: 'new session create 만들기 시작', run: () => $('open-create').click() },
    ...sessionCommands(),
    { label: '프로젝트 현황', keywords: 'project board 목표 인수인계', run: projectBoard.open },
    ...($('open-session-mail').hidden ? [] : [{ label: '세션 메시지', keywords: 'mail 답장 회신 전달', run: sessionMail.open }]),
    ...settingCommands(),
    ...($('open-reputation').hidden ? [] : [{ label: '모델별 결과', keywords: 'reputation 평판', run: () => quorumUi.openReputationDialog() }]),
    { label: '연결 점검', keywords: 'doctor diagnostics 환경 진단', run: () => { showUsage(); orcaToolsUi.runDoctor(); } },
    ...switchCommands(),
  ],
});
const soundUi = createSoundController();
const roomTitleEdit = attachInlineTitleEdit({
  titleEl: $('room-title'),
  canEdit: () => Boolean(room && !room.demo && !sending && !running()),
  getCurrentName: () => room?.name || '',
  onSave: async nextName => {
    const res = await saveRoomSettings({ name: nextName });
    if (res?.ok && res.room) {
      relistRoom(res.room);
      showAppToast({ kind: 'done', title: '세션 이름을 바꿨습니다', body: res.room.name });
    }
  },
});
ghAccountUi = createGhAccountController({
  $, api,
  getRoom: () => room,
  isSending: () => sending,
  isStaticPreview: () => staticPreview,
  saveRoomSettings,
  endpoint: '/api/gh/accounts',
});
const chooseProject = canChooseFolder ? () => api('/api/projects/choose', { action: 'choose' }) : null;
sidebarUi = createSidebarController({
  $, node, button, openModal, t, pathBase, relativeAge, agentIds, collapsedProjects, saveCollapsedProjects, projectKeyForRoom,
  chooseProject,
  remote: studioPage,
  newRequest: () => savedDraft('new'),
  isReadOnlyProject,
  openProjects: studioPage ? null : () => projectsUi.show(),
  onList: syncProjectBanner,
  getRooms: () => rooms,
  getRoom: () => room,
  selectRoom,
  renderCreateCoordinatorHealth,
});
const orcaToolsUi = createOrcaToolsController({
  $, node, button, api, route, openModal,
  getRoom: () => room,
  showAppToast,
  onReloadRoom(nextRoom) {
    if (nextRoom && room?.id === nextRoom.id) {
      room = nextRoom;
      render();
    }
  },
});
$('open-adopt-session')?.addEventListener('click', () => {
  $('settings-dialog')?.close();
  orcaToolsUi.openAdoptSessionDialog();
});
$('open-markdown-memory')?.addEventListener('click', () => {
  $('settings-dialog')?.close();
  orcaToolsUi.openWorkspaceHub('memory');
});
$('open-room-automations')?.addEventListener('click', () => {
  $('settings-dialog')?.close();
  orcaToolsUi.openWorkspaceHub('automations');
});
const citationsUi = createCitationsController({
  $, node, button, copyText, statusText,
  getRoomId: () => room?.id || '',
  onChipChange({ focusDraft }) {
    renderComposer();
    if (focusDraft) $('draft')?.focus();
  },
});
const diffReviewUi = createDiffReviewController({
  $, node, button,
  getRoomId: () => room?.id || '',
  onApplyPrompt(prompt) {
    if ($('run-dialog')?.open) $('run-dialog').close();
    const draft = $('draft');
    if (!draft) return;
    if (composerTaskId) selectTarget('');
    draft.value = draft.value ? `${draft.value.trimEnd()}\n\n${prompt}` : prompt;
    fitDraft(draft);
    if (room) keepDraft(draftScope(room.id, composerTaskId), draft.value);
    diffReviewUi.clearRoom(room?.id);
    draft.focus();
  },
});
function openGitForm(fieldId) {
  setInspectorOpen(true);
  setStudioTab('code');
  codeUi.openGit(fieldId);
}
const gitQuickbarUi = createGitQuickbarController({
  $, node, button, svgIcon, api, route,
  getRoom: () => room,
  getGitInfo: () => gitInfo,
  onCommit: () => openGitForm('code-git-msg'),
  onOpenChanges: () => { setInspectorOpen(true); setStudioTab('history'); },
  onPullRequest: () => openGitForm('code-git-pr-title'),
  onStartReview: () => prefillCommand('review'),
  onRefresh: () => fetchGitInfo(room.id),
});
const terminalUi = createTerminalDrawerController({
  $, node, button, api, route,
  getRoom: () => room,
  isReadOnly: readOnlyProject,
  getTestCommand: async target => target.verifyCommand || findTestCommand(target.id),
  canType: () => !touchScreen.matches,
  onAttachOutput({ command, exitCode, output }) {
    citationsUi.addCitation({ kind: 'terminal', command, exitCode, text: output });
    renderComposer();
    $('draft')?.focus();
  },
  onToggleState: () => {
    syncTerminalToggle();
    renderComposer();
  },
  // 터미널에서 커밋하거나 파일을 고쳤을 수 있습니다.
  onFinished: id => { if (room?.id === id) fetchGitInfo(id); },
});
const composerExtras = createComposerExtras({
  $, node, button, svgIcon, statusText, openModal, api, route, keepDraft, draftScope,
  closeComposerTools, renderComposer, showAppToast, people, enabledAgentIds,
  getRoom: () => room,
  getComposerTaskId: () => composerTaskId,
  getCommands: roomCommands,
  isTaskReadOnly: readOnlyTask,
  isRunning: running,
  isSending: () => sending,
  setComposerError: err => { composerError = err; },
  onPinLocation({ xPct, yPct, title }) {
    const draft = $('draft');
    if (!draft) return;
    if (composerTaskId) selectTarget('');
    const place = `화면 위치 x=${xPct}%, y=${yPct}% · ${title}`;
    draft.value = (draft.value.trim() ? draft.value.trimEnd() + '\n\n' : '') + quoteText(place) + '\n\n';
    fitDraft(draft);
    if (room) keepDraft(draftScope(room.id, composerTaskId), draft.value);
    draft.focus();
    draft.setSelectionRange(draft.value.length, draft.value.length);
    showAppToast({ kind: 'done', title: '화면 좌표 입력됨', body: place });
  },
});
const voiceUi = createVoiceInput({
  $,
  draftEl: $('draft'),
  triggerBtn: $('voice-input-btn'),
  liveBarEl: $('voice-live-bar'),
  liveTextEl: $('voice-live-text'),
  stopBtn: $('voice-stop-btn'),
  onDraftChange() {
    fitDraft($('draft'));
    if (room) keepDraft(draftScope(room.id, composerTaskId), $('draft').value);
  },
  onError(msg) {
    composerError = msg;
    renderComposer();
  },
  closeComposerTools,
});
const codeUi = createCodeController({
  $, node, button, statusText, api, route,
  canType: () => !touchScreen.matches,
  agentName: agent => people[agent]?.name || agent,
  getRoom: () => room,
  isRunning: running,
  isSending: () => sending,
  onPrefillDraft(text) {
    const draft = $('draft');
    if (!draft) return;
    if (composerTaskId) selectTarget('');
    draft.value = draft.value.trim() ? draft.value.trimEnd() + '\n\n' + text : text;
    fitDraft(draft);
    drawers.close();
    draft.focus();
    if (running()) renderComposer();
  },
  onGitChanged: () => { if (room) fetchGitInfo(room.id); },
});
codeUi.bind();
const previewUi = createPreviewController({
  $, node, button, statusText, api, route,
  getRoom: () => room,
  t,
  onAutoOpen(mode) {
    if (mode === 'live' || mode === 'interactive') previewUi?.setMode(mode);
    setStudioTab('preview');
    // 사용자가 누르지 않았는데 패널이 쓰던 글을 덮거나 초점을 가져가면 안 됩니다. 옆에 놓일 때만 엽니다.
    if (!panelOver()) setInspectorOpen(true);
  },
});

// 창이 좁으면 화면 규칙이 너비를 줄여 보일 뿐, 저장한 너비는 그대로 둡니다. 끌 때만 지금 창에 맞춥니다.
const panelSpace = () => panelRoom(window.innerWidth, !document.body.classList.contains('sidebar-collapsed'));
const dragWidth = px => snapInspectorWidth(px, panelSpace());

// 화면 읽기 프로그램에는 저장한 너비가 아니라 지금 보이는 너비와 이 창에서 정할 수 있는 범위를 말합니다.
function tellInspectorWidth() {
  const width = Math.round($('inspector').getBoundingClientRect().width);
  if (!width) return;
  for (const [name, value] of [['min', Math.min(dragWidth(0), width)], ['now', width], ['max', Math.max(Math.min(dragWidth(Infinity), panelSpace()), width)]]) {
    $('inspector-resizer').setAttribute('aria-value' + name, String(value));
  }
}

function applyInspectorWidth(px, persist = true) {
  if (!px) {
    delete document.body.dataset.inspectorW;
    if (persist) try { localStorage.removeItem(inspectorWidthKey); } catch {}
    return;
  }
  const snapped = snapInspectorWidth(px);
  document.body.dataset.inspectorW = String(snapped);
  if (persist) try { localStorage.setItem(inspectorWidthKey, String(snapped)); } catch {}
}

try {
  const savedWidth = Number(localStorage.getItem(inspectorWidthKey) || 0);
  if (savedWidth >= 320 && savedWidth <= 860) applyInspectorWidth(savedWidth, false);
} catch {}

const inspectorResizer = $('inspector-resizer');
if (inspectorResizer) {
  const inspectorSizes = new ResizeObserver(tellInspectorWidth);
  for (const part of [$('inspector'), $('main')]) inspectorSizes.observe(part);
  let dragging = false;
  inspectorResizer.addEventListener('pointerdown', event => {
    if (event.button !== 0) return;
    dragging = true;
    document.body.classList.add('is-resizing-inspector');
    inspectorResizer.setPointerCapture?.(event.pointerId);
    event.preventDefault();
  });
  inspectorResizer.addEventListener('pointermove', event => {
    if (!dragging) return;
    applyInspectorWidth(dragWidth(window.innerWidth - event.clientX), false);
  });
  const finishDrag = event => {
    if (!dragging) return;
    dragging = false;
    document.body.classList.remove('is-resizing-inspector');
    try { inspectorResizer.releasePointerCapture?.(event.pointerId); } catch {}
    const cur = Number(document.body.dataset.inspectorW || 0);
    if (cur) applyInspectorWidth(cur, true);
  };
  inspectorResizer.addEventListener('pointerup', finishDrag);
  inspectorResizer.addEventListener('pointercancel', finishDrag);
  inspectorResizer.addEventListener('dblclick', () => applyInspectorWidth(0, true));
  inspectorResizer.addEventListener('keydown', event => {
    const cur = Math.round($('inspector').getBoundingClientRect().width);
    if (event.key === 'ArrowLeft') {
      event.preventDefault();
      applyInspectorWidth(dragWidth(cur + 24), true);
    } else if (event.key === 'ArrowRight') {
      event.preventDefault();
      applyInspectorWidth(dragWidth(cur - 24), true);
    } else if (event.key === 'Home' || event.key === 'Enter') {
      event.preventDefault();
      applyInspectorWidth(0, true);
    }
  });
}
const quorumUi = createQuorumController({
  $, node, button, statusText, api, route, copyText, people,
  getRoom: () => room,
  setRoom: next => { room = next; },
  onRoomUpdated({ refreshMemory } = {}) {
    if (refreshMemory && room) fetchRoomMemory(room.id);
    render();
  },
  onReputationUpdated(models) {
    modelReputation = Array.isArray(models) ? models : [];
    renderMembers();
  },
  onPrefillWork(text) {
    if (composerTaskId) selectTarget('');
    // 첫 줄은 화면이 쓴 요청이고 그 아래는 에이전트가 쓴 항목입니다. 쓰던 글은 그 뒤에 남깁니다.
    const [request, ...items] = text.split('\n');
    $('draft').value = ['/work ' + request, quoteText(items.join('\n')), $('draft').value.trim()].filter(Boolean).join('\n\n');
    fitDraft($('draft'));
    renderComposer();
    $('draft').focus();
    statusText($('compose-status'), '합의 항목을 입력창에 채웠습니다 · Enter로 바로 실행');
  },
  // 입력창을 거치지 않으므로 쓰던 글과 첨부는 그대로 남습니다.
  onRerunConsensus({ preset, text }) {
    sendMessage({ textarea: { value: text }, mode: 'consensus', preset });
  },
  onComposerError(msg) {
    composerError = msg;
    renderComposer();
  },
});

$('mentions').replaceChildren(...agentIds.map(id => {
  const item = button('mention-chip', undefined, () => mention(id));
  item.dataset.agent = id;
  const mark = node('span', 'tiny-mark ' + id, people[id].mark);
  mark.setAttribute('aria-hidden', 'true');
  item.append(mark, document.createTextNode('@' + people[id].name));
  return item;
}));

function setSidebarOpen(open) {
  document.body.classList.toggle('sidebar-collapsed', !open);
  try { localStorage.setItem(sidebarKey, open ? '0' : '1'); } catch {}
  $(open ? 'collapse-sidebar' : 'toggle-rooms').focus();
}

$('collapse-sidebar').onclick = () => (drawers.current() ? drawers.close() : setSidebarOpen(false));
$('toggle-rooms').onclick = () => (narrowScreen.matches ? togglePanel('rooms') : setSidebarOpen(true));
$('toggle-terminal').onclick = () => terminalUi.toggle();
$('toggle-inspector').onclick = () => setInspectorOpen(!inspectorOpen());
$('close-inspector').onclick = () => {
  setInspectorOpen(false);
  returnFocus($('toggle-inspector'));
};
$('close-panels').onclick = () => drawers.close();
watchPanelPlace(over => {
  // 열어 둔 패널은 창을 넓혀 옆에 놓일 때에도 열어 둡니다. 좁아져서 숨을 때는 안에 있던 초점을 여는 단추로 옮깁니다.
  if (!over && drawers.current() === 'inspector') setInspectorOpen(true);
  if (over && $('inspector').contains(document.activeElement)) $('toggle-inspector').focus();
  drawers.close();
  syncInspectorToggle();
});
syncInspectorToggle();

for (const tabBtn of studioTabs) {
  tabBtn.addEventListener('click', () => setStudioTab(tabBtn.dataset.studioTab));
  tabBtn.addEventListener('keydown', event => moveFocus(event, studioTabs));
}
for (const filterBtn of document.querySelectorAll('#task-filters .filter-pill')) {
  filterBtn.addEventListener('click', () => {
    taskFilter = filterBtn.dataset.taskFilter;
    renderTasks();
  });
}
$('split-task-back').onclick = () => {
  const row = `[data-task-id="${CSS.escape(splitTaskId)}"]`;
  splitTaskId = '';
  renderTasks();
  renderSplitTask();
  returnFocus($('tasks').querySelector(row));
};
$('split-task-view').addEventListener('keydown', event => {
  if (event.key !== 'Escape' || event.isComposing) return;
  event.stopPropagation();
  $('split-task-back').click();
});
// 기록을 열면 초점을 '목록' 단추로, 돌아오면 보던 줄로 옮깁니다. 가장 오래된 실행이 맨 아래이므로 끝에서부터 셉니다.
$('history').addEventListener('click', () => { if (selectedRunId) $('studio-run-back').focus(); });
$('studio-run-back').onclick = () => {
  const fromEnd = (room.history || []).slice(-24).findIndex(run => run.id === selectedRunId) + 1;
  selectedRunId = '';
  renderHistory();
  returnFocus([...$('history').querySelectorAll('.history-card')].at(-fromEnd));
};
$('split-task-popout').onclick = event => showTask(splitTaskId, event.currentTarget);
$('split-reset-session').onclick = () => resetSession({ taskId: splitTaskId });
$('studio-run-popout').onclick = () => {
  const run = selectedRunId ? byId(room?.history || [], selectedRunId) : null;
  if (run) showRun(run);
};

for (const chip of document.querySelectorAll('[data-verify-preset]')) {
  chip.addEventListener('click', () => {
    const input = $('settings-verify-command');
    if (!input || input.disabled) return;
    input.value = chip.dataset.verifyPreset || '';
    input.focus();
  });
}

let railScrollRaf = 0;
$('scroll')?.addEventListener('scroll', () => {
  updateJumpLatest();
  syncPlanBanner();
  if (railScrollRaf) return;
  railScrollRaf = requestAnimationFrame(() => {
    railScrollRaf = 0;
    syncActiveDiffRailDot($('chat-diff-rail'), $('scroll'), $('messages'));
  });
}, { passive: true });
$('skip-to-draft').onclick = () => {
  drawers.close();
  focusDraft();
};
createMessageKeys({
  list: $('messages'), scroll: $('scroll'),
  leave() { if (!document.querySelector(':popover-open')) focusDraft(); },
});
$('chat-jump-latest')?.addEventListener('click', () => {
  const scroll = $('scroll');
  if (scroll) scroll.scrollTo({ top: scroll.scrollHeight, behavior: glide() });
});

$('open-team-tab').onclick = () => {
  $('team-popover').hidePopover();
  openTeamTab();
};
$('open-panel-mobile').onclick = () => togglePanel('inspector');

$('room-coordinator-select').onchange = async event => {
  if (!room || room.demo) return;
  const id = room.id;
  const coordinator = event.currentTarget.value;
  try {
    const updated = await api(route(id) + '/settings', { name: room.name, notes: room.notes || '', coordinator });
    if (room?.id === id) {
      room = updated;
      render();
    }
  } catch (error) {
    composerError = error.message;
    renderComposer();
  }
};

document.addEventListener('keydown', event => {
  if ((event.metaKey || event.ctrlKey) && !event.altKey && !event.shiftKey &&
      event.key.toLowerCase() === 'k' && !event.isComposing && event.keyCode !== 229 &&
      !document.querySelector('dialog[open]')) {
    event.preventDefault();
    searchUi.showRunSearch();
    return;
  }
  if ((event.metaKey || event.ctrlKey) && !event.altKey && !event.shiftKey &&
      event.key.toLowerCase() === 'j' && !event.isComposing && event.keyCode !== 229 &&
      !document.querySelector('dialog[open]')) {
    event.preventDefault();
    terminalUi.toggle();
    return;
  }
  if (event.key === 'Escape' && !document.querySelector('dialog[open], :popover-open')) drawers.close();
});

document.querySelectorAll('[data-close]').forEach(control => control.addEventListener('click', () => $(control.dataset.close).close()));
$('open-create').onclick = () => {
  if (!room || room.demo) return openCreateSession();
  openCreateSession({
    workspace: room.workspace || '',
    coordinator: room.coordinator,
    ghAccount: room.ghAccount || '',
    projectName: collectProjects().find(p => p.workspace && p.workspace === room.workspace)?.name || '',
  });
};
$('welcome-open').onclick = async event => {
  const opener = event.currentTarget;
  opener.disabled = true;
  try {
    const { workspace } = chooseProject ? await chooseProject() : {};
    if (workspace || !chooseProject) openCreateSession({ workspace });
  } catch (error) {
    composerError = error.message;
    renderComposer();
  } finally {
    opener.disabled = false;
  }
};
function showUsage() {
  openModal($('connection-dialog'));
  refreshConnections(true, true);
  refreshBilling();
  renderConnections();
  resumeLoginPolling();
}
for (const id of ['settings-tab-connections', 'sidebar-engines', 'open-usage']) $(id).onclick = showUsage;
$('open-app-settings').onclick = () => $('app-settings').querySelector('[role="tab"][aria-selected="true"]').click();
if ($('open-decisions')) $('open-decisions').onclick = () => quorumUi.openDecisionLedger(room);
if ($('open-reputation')) $('open-reputation').onclick = () => quorumUi.openReputationDialog();
$('refresh-connections').onclick = () => refreshConnections(true, true);
$('open-plan').onclick = () => {
  const inline = $('inline-plan');
  if (inline && !inline.hidden) {
    inline.scrollIntoView({ behavior: glide(), block: 'end' });
    $('inline-approve-plan')?.focus({ preventScroll: true });
    return;
  }
  showPlan();
};

// 대화를 시작했지만 폴더가 없는 방입니다. 폴더를 한 번 붙일 수 있고, 붙이면 에이전트가 새 세션으로 시작합니다.
const attachableRoom = () => Boolean(room && !room.demo && !room.workspace && (room.messages.length || room.tasks.length || room.plan));

function showAttachConfirm(show) {
  $('settings-attach-confirm').hidden = !show;
  document.querySelector('#settings-form .settings-actions').hidden = show;
  for (const field of $('settings-form').elements) {
    if (field.closest('#settings-attach-confirm') || field.matches('.settings-actions button')) continue;
    if (show) {
      field.dataset.lockedByConfirm = field.disabled ? '' : 'yes';
      field.disabled = true;
    } else if (field.dataset.lockedByConfirm === 'yes') {
      field.disabled = false;
      delete field.dataset.lockedByConfirm;
    }
  }
}

let settingsRevision = 0;
function openSettingsModal() {
  if (!room || room.demo) return;
  const revision = ++settingsRevision;
  const form = $('settings-form');
  const fields = form.elements;
  showAttachConfirm(false);
  const editable = room.messages.length === 0 && room.tasks.length === 0 && !room.plan;
  const attachable = attachableRoom();
  const busy = running() || sending;
  fields.name.value = room.name;
  fields.workspace.value = room.workspace;
  fields.workspace.disabled = !editable && (!attachable || busy);
  fields.coordinator.value = agentIds.includes(room.coordinator) ? room.coordinator : 'codex';
  fields.notes.value = room.notes || '';
  if (fields.ghAccount) {
    populateGhSelect(fields.ghAccount, '기본 계정 (시스템 설정)');
    fields.ghAccount.value = room.ghAccount || '';
    fields.ghAccount.disabled = !room.workspace || sending;
  }
  loadGhAccounts();
  if (window.quorumNativeClassic) {
    for (const control of [fields.allowTestShell, fields.fullAccess]) {
      if (!control) continue;
      control.disabled = busy || nativeAccessLocked();
      control.title = nativeAccessLocked() ? nativeAccessHint : '';
    }
  }
  if (fields.allowTestShell) fields.allowTestShell.checked = Boolean(room.allowTestShell);
  if (fields.fullAccess) fields.fullAccess.checked = Boolean(room.fullAccess);
  if (fields.outputFiles) fields.outputFiles.value = (room.outputFiles || []).join('\n');
  if (fields.smartRouting) fields.smartRouting.checked = room.smartRouting !== false;
  if (fields.verifyCommand) fields.verifyCommand.value = room.verifyCommand || '';
  if (fields.autoReview) fields.autoReview.checked = Boolean(room.autoReview);
  if (fields.parallelWorktrees) fields.parallelWorktrees.checked = Boolean(room.parallelWorktrees);
  const canLinkRelated = Boolean(room.workspace && !room.demo && !busy);
  if (fields.allowSiblingRepos) {
    fields.allowSiblingRepos.checked = Boolean(room.allowSiblingRepos);
    fields.allowSiblingRepos.disabled = !canLinkRelated;
  }
  if (fields.relatedWorkspaces) {
    fields.relatedWorkspaces.value = (room.relatedWorkspaces || []).join('\n');
    fields.relatedWorkspaces.disabled = !canLinkRelated;
  }
  const siblingRow = $('settings-sibling-repo-chips');
  if (siblingRow) {
    const syncSiblingChips = () => {
      const selected = new Set(String(fields.relatedWorkspaces?.value || '').split(/\r?\n/).map(s => s.trim()).filter(Boolean));
      for (const btn of siblingRow.querySelectorAll('button[data-sibling-path]')) {
        btn.setAttribute('aria-pressed', String(selected.has(btn.dataset.siblingPath)));
      }
    };
    const siblingChip = item => {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'verify-preset-chip';
      btn.dataset.siblingPath = item.path;
      btn.textContent = item.name || item.path;
      btn.title = item.path;
      btn.disabled = !canLinkRelated;
      btn.onclick = () => {
        if (!fields.relatedWorkspaces) return;
        const lines = fields.relatedWorkspaces.value.split(/\r?\n/).map(s => s.trim()).filter(Boolean);
        const idx = lines.indexOf(item.path);
        if (idx >= 0) lines.splice(idx, 1);
        else lines.push(item.path);
        fields.relatedWorkspaces.value = lines.join('\n');
        syncSiblingChips();
      };
      return btn;
    };
    const showSiblings = detected => {
      const buttons = Array.isArray(detected) ? detected.map(siblingChip) : [];
      siblingRow.replaceChildren(...buttons);
      siblingRow.hidden = buttons.length === 0;
      syncSiblingChips();
    };
    if (fields.relatedWorkspaces) fields.relatedWorkspaces.oninput = syncSiblingChips;
    showSiblings(room.detectedSiblingRepos);
    if (room.siblingDiscoveryDeferred && canLinkRelated && !studioPage && !staticPreview) {
      const { id, workspace } = room;
      const current = () => revision === settingsRevision && $('settings-dialog').open
        && room?.id === id && room.workspace === workspace && fields.workspace.value === workspace;
      api(route(id) + '/sibling-repos').then(info => {
        if (current() && info.workspace === workspace) showSiblings(info.detectedSiblingRepos);
      }).catch(() => {
        if (!current()) return;
        siblingRow.textContent = '관련 프로젝트를 불러오지 못했어요. 폴더 경로를 직접 입력할 수 있어요.';
        siblingRow.hidden = false;
      });
    }
  }
  if (fields.autoResumeOnLimit) {
    fields.autoResumeOnLimit.checked = Boolean(room.autoResumeOnLimit);
    if (window.quorumNativeClassic) fields.autoResumeOnLimit.disabled = busy || !room.nativeResumeAvailable;
  }
  if (fields.autoSessionMemory) fields.autoSessionMemory.checked = room.autoSessionMemory !== false;
  $('settings-path-hint').textContent = editable ? '첫 요청 전에 프로젝트 경로를 바꿀 수 있습니다.'
    : attachable ? busy ? '진행 중인 요청이 끝나면 폴더를 붙일 수 있습니다.'
      : '폴더를 붙이면 작업과 협업을 요청할 수 있습니다. 저장하기 전에 세션 변경을 확인합니다.'
    : '다른 프로젝트를 연결하려면 새 세션을 만드세요.';
  $('settings-error').textContent = '';
  $('delete-room').disabled = running() || sending;
  openModal($('settings-dialog'));
}
$('open-settings').onclick = openSettingsModal;
$('open-settings-inline').onclick = openSettingsModal;
$('set-folder').onclick = () => {
  openSettingsModal();
  const field = $('settings-form').elements.workspace;
  if ($('settings-dialog').open && !field.disabled) field.focus();
};

$('delete-room').onclick = async () => {
  if (!room || room.demo || running() || sending) return;
  const undo = storageUi.canRestore() ? ' 삭제한 세션은 설정의 백업에서 복원할 수 있습니다.' : '';
  if (!window.confirm(`'${room.name}' 세션과 대화 기록을 삭제할까요? 프로젝트 폴더의 파일은 삭제되지 않습니다.${undo}`)) return;
  const id = room.id;
  $('delete-room').disabled = true;
  $('settings-error').textContent = '';
  try {
    await api(route(id) + '/delete', {});
    rooms = rooms.filter(item => item.id !== id);
    $('settings-dialog').close();
    renderRooms();
    await openNextRoom();
  } catch (error) {
    $('settings-error').textContent = error.message;
  } finally {
    $('delete-room').disabled = false;
  }
};

if (window.quorumNativeClassic) statusText($('settings-full-access-hint'), nativeFullHint);

let settingsPayload;

// A typed path is resolved by the installed host before the room is changed.
// Existing projects do not need another grant or another native dialog.
async function resolveSessionFolder(payload) {
  if (studioPage || !window.quorumNativeClassic || !navigator.platform.startsWith('Mac') || typeof payload.workspace !== 'string') return;
  const workspace = payload.workspace.trim();
  if (rooms.some(item => item.workspace === workspace && !item.demo)) {
    payload.workspace = workspace;
    return;
  }
  const resolved = await api('/api/projects/choose', { action: 'register', workspace });
  if (resolved.cancelled) throw Error('폴더 연결을 취소했습니다.');
  payload.workspace = resolved.workspace;
}

async function saveSettingsForm(payload, submit) {
  const id = room.id;
  const attaching = Boolean(payload.confirmNewSessions);
  if (!confirmNativeAccess(payload)) {
    $('settings-error').textContent = '권한을 변경하지 않았습니다.';
    return;
  }
  submit.disabled = true;
  $('settings-error').textContent = '';
  try {
    await resolveSessionFolder(payload);
    const updated = await api(route(id) + '/settings', payload);
    if (room?.id === id) {
      room = updated;
      relistRoom(updated);
      showAttachConfirm(false);
      $('settings-dialog').close();
      render();
      if (attaching) fetchGitInfo(id);
    }
  } catch (error) {
    if (attaching) {
      showAttachConfirm(false);
      $('settings-form').elements.workspace.focus();
    }
    $('settings-error').textContent = error.message;
  } finally {
    submit.disabled = false;
  }
}

$('settings-form').onsubmit = event => {
  event.preventDefault();
  const form = event.currentTarget;
  const payload = Object.fromEntries(new FormData(form));
  if (form.elements.allowTestShell) payload.allowTestShell = Boolean(form.elements.allowTestShell.checked);
  if (form.elements.fullAccess) payload.fullAccess = Boolean(form.elements.fullAccess.checked);
  if (form.elements.smartRouting) payload.smartRouting = form.elements.smartRouting.checked;
  if (form.elements.autoReview) payload.autoReview = Boolean(form.elements.autoReview.checked);
  if (form.elements.parallelWorktrees) payload.parallelWorktrees = Boolean(form.elements.parallelWorktrees.checked);
  if (form.elements.allowSiblingRepos && !form.elements.allowSiblingRepos.disabled) {
    payload.allowSiblingRepos = Boolean(form.elements.allowSiblingRepos.checked);
  }
  if (form.elements.relatedWorkspaces && !form.elements.relatedWorkspaces.disabled) {
    payload.relatedWorkspaces = String(form.elements.relatedWorkspaces.value || '')
      .split(/\r?\n/)
      .map(s => s.trim())
      .filter(Boolean);
  }
  if (form.elements.autoResumeOnLimit && !form.elements.autoResumeOnLimit.disabled) payload.autoResumeOnLimit = Boolean(form.elements.autoResumeOnLimit.checked);
  if (form.elements.autoSessionMemory) payload.autoSessionMemory = Boolean(form.elements.autoSessionMemory.checked);
  // 대화가 있는 방에 폴더를 처음 붙일 때는 저장하기 전에 새 세션으로 시작한다는 점을 확인받습니다.
  if (attachableRoom() && typeof payload.workspace === 'string' && payload.workspace.trim()) {
    settingsPayload = { ...payload, confirmNewSessions: true };
    $('settings-error').textContent = '';
    showAttachConfirm(true);
    $('settings-attach-save').focus();
    return;
  }
  saveSettingsForm(payload, form.querySelector('[type=submit]'));
};
$('settings-attach-back').onclick = () => {
  settingsPayload = undefined;
  showAttachConfirm(false);
  $('settings-form').elements.workspace.focus();
};
$('settings-attach-save').onclick = event => {
  if (!settingsPayload) return;
  const payload = settingsPayload;
  settingsPayload = undefined;
  saveSettingsForm(payload, event.currentTarget);
};
$('settings-dialog').addEventListener('close', () => {
  settingsPayload = undefined;
  showAttachConfirm(false);
});

async function savePlan(action, tasks, options = {}) {
  const planId = options.planId ?? room?.plan?.id;
  const errorEl = options.errorEl || ($('plan-dialog')?.open ? $('plan-error') : $('inline-plan-error'));
  if (planSaving || running() || !planId || room?.plan?.id !== planId || room.plan.status !== 'pending') return;
  const id = room.id;
  planSaving = true;
  if (errorEl) errorEl.textContent = '';
  renderPlan();
  try {
    const updated = await api(route(id) + '/' + action, { planId, tasks });
    if (room.id !== id) return;
    if (action === 'dismiss-plan') room = updated;
    inlinePlanEditing = false;
    if ($('plan-dialog').open) $('plan-dialog').close();
    $('draft').focus();
    render();
  } catch (error) {
    if (errorEl) errorEl.textContent = error.message;
  } finally {
    planSaving = false;
    renderPlan();
  }
}

$('inline-edit-plan')?.addEventListener('click', () => {
  if (planSaving || running() || room?.plan?.status !== 'pending') return;
  inlinePlanEditing = !inlinePlanEditing;
  if ($('inline-plan-error')) $('inline-plan-error').textContent = '';
  rebuildInlinePlanTasks(room.plan);
  syncInlinePlanControls();
  if (inlinePlanEditing) {
    const firstField = $('inline-plan-tasks')?.querySelector('textarea:not(:disabled)') || $('inline-plan-tasks')?.querySelector('textarea');
    firstField?.focus();
  }
});

$('inline-dismiss-plan')?.addEventListener('click', () => {
  savePlan('dismiss-plan', undefined, { planId: room?.plan?.id, errorEl: $('inline-plan-error') });
});

$('inline-approve-plan')?.addEventListener('click', () => {
  const plan = room?.plan;
  if (!plan || plan.status !== 'pending') return;
  const selected = (plan.tasks || []).filter(task => inlinePlanDrafts.get(task.id)?.checked);
  if (!selected.length) return;
  const emptyTask = selected.find(task => !(inlinePlanDrafts.get(task.id)?.instruction || '').trim());
  if (emptyTask) {
    if (!inlinePlanEditing) {
      inlinePlanEditing = true;
      rebuildInlinePlanTasks(plan);
      syncInlinePlanControls();
    }
    if ($('inline-plan-error')) $('inline-plan-error').textContent = '선택한 작업의 지시를 입력하세요.';
    const field = $('inline-plan-tasks')?.querySelector(`[data-plan-task="${emptyTask.id}"] textarea`);
    field?.focus();
    return;
  }
  const payload = selected.map(task => ({
    id: task.id,
    instruction: inlinePlanDrafts.get(task.id)?.instruction ?? task.instruction,
  }));
  savePlan('approve-plan', payload, { planId: plan.id, errorEl: $('inline-plan-error') });
});

$('dismiss-plan').onclick = () => savePlan('dismiss-plan', undefined, { planId: planViewId, errorEl: $('plan-error') });
$('plan-form').onsubmit = event => {
  event.preventDefault();
  const selected = [...$('plan-tasks').children].filter(item => item.querySelector('input').checked);
  const firstEmpty = selected.find(item => !item.querySelector('textarea').value.trim());
  if (firstEmpty) {
    $('plan-error').textContent = '선택한 작업의 지시를 입력하세요.';
    firstEmpty.querySelector('textarea').focus();
    return;
  }
  savePlan('approve-plan', selected.map(item => ({ id: item.dataset.planTask, instruction: item.querySelector('textarea').value })), { planId: planViewId, errorEl: $('plan-error') });
};

async function retryActiveTask(taskId, errorEl) {
  if (taskRetrying || sending || running() || awaitingRun() || !taskId) return;
  const roomId = room.id;
  taskRetrying = true;
  planResume.disabled = true;
  errorEl.textContent = '';
  renderTask();
  try {
    await api(route(roomId) + '/retry-task', { taskId });
  } catch (error) {
    if (room?.id === roomId && (errorEl !== planError || planResume.dataset.taskId === taskId)) errorEl.textContent = error.message;
  } finally {
    taskRetrying = false;
    renderTasks();
    renderTask();
  }
}

async function resolveActiveTask(taskId, errorEl) {
  if (taskRetrying || sending || running() || !taskId) return;
  const id = room.id;
  taskRetrying = true;
  errorEl.textContent = '';
  renderTask();
  try {
    const updated = await api(route(id) + '/resolve-task', { taskId });
    if (room.id !== id) return;
    room = updated;
    render();
  } catch (error) {
    errorEl.textContent = error.message;
  } finally {
    taskRetrying = false;
    renderTask();
  }
}

$('retry-task').onclick = () => retryActiveTask(sessionTaskId, $('task-error'));
$('split-retry-task').onclick = () => retryActiveTask(splitTaskId, $('split-task-error'));
$('resolve-task').onclick = () => resolveActiveTask(sessionTaskId, $('task-error'));
$('split-resolve-task').onclick = () => resolveActiveTask(splitTaskId, $('split-task-error'));

$('create-form').elements.workspace.addEventListener('input', event => {
  const val = event.currentTarget.value.trim();
  const match = collectProjects().find(p => p.workspace === val);
  $('create-title').textContent = match ? `새 세션 · ${match.name}` : val ? `새 세션 · ${pathBase(val)}` : '새 세션';
  sidebarUi.markCreateProject(val);
  renderCreateCoordinatorHealth();
});
$('create-form').elements.request.addEventListener('input', event => keepDraft('new', event.currentTarget.value));
$('create-form').elements.allowTests.addEventListener('change', () => {
  testsChosen = true;
  renderCreateCoordinatorHealth();
});
$('create-form').elements.coordinator.addEventListener('change', () => renderCreateCoordinatorHealth());
$('create-participants')?.addEventListener('change', event => {
  const target = event.target;
  if (!(target instanceof HTMLInputElement) || !target.dataset.createEnabled) return;
  const form = $('create-form');
  const checked = agentIds.filter(id => form.elements['enabled_' + id]?.checked);
  if (!checked.length) {
    target.checked = true;
  }
  renderCreateCoordinatorHealth();
});
$('create-open-connections').onclick = showUsage;

// 폼에서 서버가 받는 값만 뽑습니다. 고르지 않은 것이 있으면 무엇을 하면 되는지 말합니다.
function newSessionPayload(form) {
  const { request, allowTests, ...payload } = Object.fromEntries(new FormData(form));
  if (!payload.workspace.trim() && !$('create-project-picks').querySelector('.is-active')) {
    form.elements.workspace.focus();
    throw Error('프로젝트 폴더를 고르세요. 폴더 없이 질문만 하려면 폴더 없음을 누르세요.');
  }
  payload.name = payload.name.trim() || sessionName(request);
  payload.enabledAgents = agentIds.filter(id => form.elements['enabled_' + id].checked);
  if (!payload.enabledAgents.length) throw Error('참여할 에이전트를 하나 이상 켜세요.');
  if (!payload.enabledAgents.includes(payload.coordinator)) payload.coordinator = payload.enabledAgents[0];
  const agentRoles = {};
  for (const id of agentIds) {
    const role = payload['role_' + id].trim();
    if (role) agentRoles[id] = role;
    delete payload['role_' + id];
    delete payload['enabled_' + id];
  }
  if (Object.keys(agentRoles).length) payload.agentRoles = agentRoles;
  return payload;
}

function listNewSession(created) {
  updateRoomSummary({
    id: created.id, name: created.name, workspace: created.workspace, demo: false,
    coordinator: created.coordinator || 'codex', pendingPlan: false,
    updatedAt: new Date().toISOString(),
    ghAccount: created.ghAccount || '',
    projectName: customProjectName(created.workspace),
  });
  if (created.workspace && collapsedProjects.delete(created.workspace)) saveCollapsedProjects();
}

// 이 세션의 프로젝트에서 찾은 테스트 명령입니다. 없으면 빈 글자입니다.
const findTestCommand = id => detectTestCommand({
  list: async () => (await api(route(id) + '/tree?dir=')).entries.map(entry => entry.name),
  read: async name => (await api(route(id) + '/file?path=' + encodeURIComponent(name) + '&start=1&end=400')).lines.map(line => line.text).join('\n'),
});

// 테스트를 실행할 수 없으면 결과를 확인하지 못한 채 끝납니다. 찾은 명령을 보여 주고 프로젝트마다 한 번 묻습니다.
// 돌려주는 값: true 허용, false 허용하지 않음, undefined 답하지 않고 닫음
async function askTests(created) {
  if (studioPage || !created.workspace || created.nativeEditable === false) return false;
  if (testAnswers.has(created.workspace)) return testAnswers.get(created.workspace);
  const command = await findTestCommand(created.id);
  if (!command) return false;
  $('create-test-command').textContent = command;
  $('create-form').hidden = true;
  $('create-tests').hidden = false;
  // 방금 누른 Enter가 이어져도 허용되지 않도록 초점은 단추가 아니라 질문에 둡니다.
  $('create-tests').focus({ preventScroll: true });
  const answer = await new Promise(resolve => {
    $('create-tests-allow').onclick = () => resolve(true);
    $('create-tests-skip').onclick = () => resolve(false);
    $('create-dialog').addEventListener('close', () => resolve(undefined), { once: true });
  });
  if (answer !== undefined) saveTestAnswer(created.workspace, answer);
  return answer;
}

async function allowTests(created) {
  await api(route(created.id) + '/settings', {
    name: created.name, notes: '', coordinator: created.coordinator,
    allowTestShell: true, nativeConfirmAccess: created.id, workspace: created.workspace,
  });
}

// 첫 요청은 입력창에 옮긴 뒤 입력창과 같은 길로 보냅니다. 보내지 못해도 글은 그 입력창에 남습니다.
async function startSession(created, request, { send, problem }) {
  await selectRoom(created.id);
  if (room?.id !== created.id) return;
  $('draft').value = request;
  keepDraft(draftScope(created.id), request);
  keepDraft('new', '');
  if (request && send) await sendMessage({ textarea: $('draft') });
  else {
    composerError = problem;
    renderComposer();
  }
  startWriting();
}

$('create-form').onsubmit = async event => {
  event.preventDefault();
  const form = event.currentTarget;
  const submit = form.querySelector('[type=submit]');
  if (submit.disabled) return;
  submit.disabled = true;
  $('create-error').textContent = '';
  try {
    const payload = newSessionPayload(form);
    const request = form.elements.request.value.trim();
    await resolveSessionFolder(payload).catch(error => {
      form.elements.workspace.focus();
      throw error;
    });
    const created = await api('/api/rooms', payload);
    listNewSession(created);
    if (created.workspace && testsChosen) saveTestAnswer(created.workspace, form.elements.allowTests.checked);
    const allowed = await askTests(created);
    let problem = '';
    if (allowed) await allowTests(created).catch(error => { problem = '테스트·빌드 실행을 허용하지 못했습니다. ' + error.message; });
    $('create-dialog').close();
    await startSession(created, request, { send: allowed !== undefined && !problem, problem });
  } catch (error) {
    $('create-error').textContent = error.message;
  } finally {
    submit.disabled = false;
  }
};

$('project-rename-form').onsubmit = async event => {
  event.preventDefault();
  const form = event.currentTarget;
  const submit = form.querySelector('[type=submit]');
  submit.disabled = true;
  $('project-rename-error').textContent = '';
  try {
    const payload = Object.fromEntries(new FormData(form));
    await api('/api/projects/rename', payload);
    const nextRooms = await api('/api/rooms');
    if (Array.isArray(nextRooms)) rooms = nextRooms;
    renderRooms();
    $('project-rename-dialog').close();
  } catch (error) {
    $('project-rename-error').textContent = error.message;
  } finally {
    submit.disabled = false;
  }
};

async function toggleRoomComputerUse(checked) {
  if (!window.quorumNativeClassic) return saveRoomSettings({ computerUse: Boolean(checked) });
  if (savingComputerUse || !nativeBrowserAvailable(room) || composerTaskId || running() || awaitingRun()) {
    renderComposer();
    return;
  }
  savingComputerUse = true;
  renderComposer();
  try {
    await saveRoomSettings({ computerUse: Boolean(checked) });
  } finally {
    savingComputerUse = false;
    renderComposer();
  }
}
$('computer-use').onchange = event => toggleRoomComputerUse(event.currentTarget.checked);
$('task-computer-use').onchange = event => toggleRoomComputerUse(event.currentTarget.checked);
$('split-task-computer-use').onchange = event => toggleRoomComputerUse(event.currentTarget.checked);
for (const prefix of ['target', 'task', 'split-task']) {
  $(prefix + '-readonly').onchange = event => {
    const id = prefix === 'target' ? composerTaskId : prefix === 'task' ? sessionTaskId : splitTaskId;
    if (!room || !id) return;
    const key = taskReadOnlyKey(id);
    const checked = event.currentTarget.checked;
    readOnlyTasks.set(key, checked);
    try {
      if (checked) localStorage.setItem(key, '1');
      else localStorage.removeItem(key);
    } catch {}
    renderComposer();
    renderTask();
  };
}
$('target-task').onchange = event => selectTarget(event.currentTarget.value);
$('open-target-task').onclick = () => openTaskSplit(composerTaskId);
$('clear-target-task').onclick = () => selectTarget('', true);
$('stop').onclick = () => { if (stopAccepts(stopShownAt, performance.now())) stopMessage(); };
$('task-stop').onclick = stopMessage;
$('split-task-stop').onclick = stopMessage;

$('composer').onsubmit = event => {
  event.preventDefault();
  if (!room) {
    openCreateSession();
    return;
  }
  if (running() && !room?.demo && $('draft').value.trim()) {
    sendSteer();
    return;
  }
  sendMessage({ textarea: $('draft'), taskId: composerTaskId || undefined });
};
$('task-form').onsubmit = event => {
  event.preventDefault();
  sendMessage({ textarea: $('task-draft'), taskId: sessionTaskId });
};
$('split-task-form').onsubmit = event => {
  event.preventDefault();
  sendMessage({ textarea: $('split-task-draft'), taskId: splitTaskId });
};

async function resetSession({ agent, taskId }) {
  if (!room || room.demo || running() || sending) return;
  const label = taskId ? '이 작업의 CLI 세션을' : agent === 'all' ? '모든 에이전트의 CLI 세션을' : `${people[agent].name}의 CLI 세션을`;
  if (!window.confirm(`${label} 초기화할까요? 다음 요청부터 새 CLI 세션으로 시작합니다.`)) return;
  const roomId = room.id;
  try {
    const updated = await api(route(roomId) + '/reset-session', taskId ? { taskId } : { agent });
    if (room?.id === roomId) {
      room = updated;
      render();
    }
  } catch (error) {
    if (room?.id === roomId) {
      if (taskId && $('task-dialog').open) $('task-error').textContent = error.message;
      else if (taskId && splitTaskId === taskId) $('split-task-error').textContent = error.message;
      else {
        composerError = error.message;
        renderComposer();
      }
    }
  }
}

function renderNotifySwitches() {
  const desktop = typeof Notification === 'function' ? Notification.permission : 'unsupported';
  const active = nativeNotificationsOn || (notifyEnabled && desktop !== 'default' && desktop !== 'denied');
  $('toggle-notify').setAttribute('aria-checked', String(active));
  $('toggle-sound').setAttribute('aria-checked', String(soundUi.isEnabled()));
  statusText($('notify-hint'), desktop === 'denied' && !active
    ? '브라우저가 이 화면의 알림을 막고 있습니다. 브라우저 설정에서 알림을 허용한 뒤 다시 켜세요.'
    : '실행이 끝나거나 승인·답변이 필요할 때 데스크톱 알림을 보냅니다.');
}

function selectLocaleChoice(choice, { syncServer = true } = {}) {
  const clean = setLocaleChoice(choice);
  applyI18n();
  renderRooms();
  renderEngineStrip();
  if ($('connection-dialog')?.open) renderConnections();
  if (room) render();
  if (syncServer && !staticPreview && !studioPage) {
    api('/api/preferences/locale', { locale: clean }).catch(() => {});
  }
}

for (const btn of document.querySelectorAll('#locale-switcher .locale-opt')) {
  btn.addEventListener('click', () => selectLocaleChoice(btn.dataset.localeChoice));
}
$('connection-dialog')?.addEventListener('close', () => {
  stopLoginPolling();
  clearAntigravityDraft();
  billingEditAgent = '';
});
applyI18n();

function chooseTheme(mode) {
  try { localStorage.setItem(themeKey, mode); } catch {}
  applyTheme(mode);
}

for (const btn of document.querySelectorAll('#theme-switcher .theme-opt')) {
  btn.addEventListener('click', () => chooseTheme(btn.dataset.themeChoice));
}

function showNotificationChoice(result, revision) {
  if (!window.quorumNativeClassic || notifyRevision !== revision) return;
  nativeNotificationsOn = Boolean(result.supported && result.osNotify && result.nativeNotifyConsent);
  renderNotifySwitches();
}

// Only an explicit click can opt a native installation into macOS alerts.
// Loading a previously saved browser or server preference is not consent.
function saveNotificationChoice() {
  if (staticPreview || studioPage) return;
  const revision = ++notifyRevision;
  api('/api/preferences/notify', { osNotify: notifyEnabled }, {
    nativeNotifyConsent: notifyEnabled,
    nativeNotifyLocale: getActiveLocale(),
  }).then(result => showNotificationChoice(result, revision)).catch(() => {});
}

$('toggle-notify').onclick = async () => {
  const hasDesktop = typeof Notification === 'function';
  // Native consent must remain revocable if browser permissions change.
  if (nativeNotificationsOn || !hasDesktop) {
    notifyEnabled = !nativeNotificationsOn && !notifyEnabled;
    try { localStorage.setItem(notifyKey, notifyEnabled ? 'on' : 'off'); } catch {}
    renderNotifySwitches();
    saveNotificationChoice();
    return;
  }
  if (Notification.permission === 'denied') {
    renderNotifySwitches();
    return;
  }
  const active = notifyEnabled && Notification.permission === 'granted';
  if (active) {
    notifyEnabled = false;
    try { localStorage.setItem(notifyKey, 'off'); } catch {}
    renderNotifySwitches();
    saveNotificationChoice();
    return;
  }
  const permission = Notification.permission === 'granted' ? 'granted' : await Notification.requestPermission();
  notifyEnabled = permission === 'granted';
  try { localStorage.setItem(notifyKey, notifyEnabled ? 'on' : 'off'); } catch {}
  renderNotifySwitches();
  saveNotificationChoice();
};

$('toggle-sound').onclick = () => {
  soundUi.toggle();
  renderNotifySwitches();
};

$('reset-task-session').onclick = () => resetSession({ taskId: sessionTaskId });
$('task-worktree-merge')?.addEventListener('click', async () => {
  const task = taskById(sessionTaskId);
  if (!room || !task?.worktree || running() || sending) return;
  const mergeBtn = $('task-worktree-merge');
  const removeBtn = $('task-worktree-remove');
  const statusEl = $('task-worktree-status');
  mergeBtn.disabled = true;
  removeBtn.disabled = true;
  try {
    const status = await api(`${route()}/worktree-merge?worktree=${encodeURIComponent(task.worktree)}`);
    if (!status.canMerge) {
      const reason = status.dirtyMain ? '메인 폴더에 미커밋 변경이 있습니다.'
        : status.dirtyWorktree ? '작업 사본에 커밋하지 않은 변경이 있습니다.'
        : status.conflicts?.length ? `충돌 발생: ${status.conflicts.join(', ')}`
        : '병합할 새 커밋이 없습니다.';
      statusText(statusEl, reason);
      return;
    }
    if (!window.confirm(`${status.worktreeBranch} 브랜치(${status.aheadCount}개 커밋)를 ${status.mainBranch}에 병합하고 작업 사본을 정리할까요?`)) {
      return;
    }
    const out = await api(route() + '/worktree-merge', { worktree: task.worktree, cleanup: true });
    if (out.room) room = out.room;
    await fetchGitInfo(room.id);
    render();
  } catch (error) {
    statusText(statusEl, error.message);
  } finally {
    mergeBtn.disabled = running() || sending;
    removeBtn.disabled = running() || sending;
  }
});
$('task-worktree-remove')?.addEventListener('click', async () => {
  const task = taskById(sessionTaskId);
  if (!room || !task?.worktree || running() || sending) return;
  if (!window.confirm('병합하지 않은 작업 사본 폴더를 삭제하고 정리할까요?')) return;
  const mergeBtn = $('task-worktree-merge');
  const removeBtn = $('task-worktree-remove');
  const statusEl = $('task-worktree-status');
  mergeBtn.disabled = true;
  removeBtn.disabled = true;
  try {
    const out = await api(route() + '/worktree-remove', { worktree: task.worktree });
    if (out.room) room = out.room;
    await fetchGitInfo(room.id);
    render();
  } catch (error) {
    statusText(statusEl, error.message);
  } finally {
    mergeBtn.disabled = running() || sending;
    removeBtn.disabled = running() || sending;
  }
});

$('team-allow-shell')?.addEventListener('change', event => {
  saveRoomSettings({ allowTestShell: Boolean(event.currentTarget.checked) });
});
$('team-full-access')?.addEventListener('change', event => {
  saveRoomSettings({ fullAccess: Boolean(event.currentTarget.checked) });
});
$('team-gh-account')?.addEventListener('change', event => {
  saveRoomSettings({ ghAccount: event.currentTarget.value });
});
permissionMenu = createPermissionMenu({
  $, node, menu: $('permission-menu'), trigger: $('composer-full-access'), save: saveRoomSettings,
  getState: () => ({
    room, sending, running: running(), locked: nativeAccessLocked(), readOnly: readOnlyProject(), remote: studioPage, host: preflight.alwaysHost(),
    hints: window.quorumNativeClassic && nativePermissionHints,
  }),
});

$('draft').addEventListener('paste', event => {
  composerExtras.handleDraftPaste(event);
});

for (const [textareaId, formId] of [['draft', 'composer'], ['task-draft', 'task-form'], ['split-task-draft', 'split-task-form'], ['create-request', 'create-form']]) {
  $(textareaId).addEventListener('keydown', event => {
    if (textareaId === 'draft' && composerExtras.handleDraftKeydown(event)) return;
    if (event.key === 'Enter' && !event.shiftKey && !event.isComposing && event.keyCode !== 229) {
      event.preventDefault();
      $(formId).requestSubmit();
    }
  });
}

$('draft').addEventListener('input', () => {
  fitDraft();
  clearContinuation();
  keepDraft(draftScope(room?.id || 'new', composerTaskId), $('draft').value);
  composerExtras.refreshMentionPopover();
  if (running() || composerError) {
    composerError = '';
    renderComposer();
  } else renderRequestTools(taskById(composerTaskId));
});
$('task-draft').addEventListener('input', () => {
  fitDraft($('task-draft'));
  if (!room || !taskById(sessionTaskId)) return;
  const value = $('task-draft').value;
  keepDraft(draftScope(room.id, sessionTaskId), value);
  if (composerTaskId === sessionTaskId) $('draft').value = value;
  if (splitTaskId === sessionTaskId) $('split-task-draft').value = value;
});
$('split-task-draft').addEventListener('input', () => {
  // 스플릿 보기 입력칸(5C)도 본문 입력 상자와 같은 방식(field-sizing, 모르면 rows)으로 내용만큼 늘어납니다. 상한 6줄은 styles.css가 정합니다.
  fitDraft($('split-task-draft'));
  if (!room || !taskById(splitTaskId)) return;
  const value = $('split-task-draft').value;
  keepDraft(draftScope(room.id, splitTaskId), value);
  if (composerTaskId === splitTaskId) $('draft').value = value;
  if (sessionTaskId === splitTaskId) $('task-draft').value = value;
});

// 화면 폭이 620px 경계를 넘으면 입력란 안내 문구를 다시 고르고, 좁은 화면용 목록(입력 도구·메시지 동작·더 보기)이 열려 있으면 닫습니다.
narrowScreen.addEventListener('change', () => {
  for (const open of document.querySelectorAll(':popover-open')) open.hidePopover();
  drawers.close();
  renderComposer();
});
// 목록은 고르면 닫히므로, 설명은 목록을 연 ⋯ 단추에 붙여 열고 초점도 그 단추로 돌려줍니다.
$('open-project-access').onclick = () => {
  const trigger = $('header-more-trigger');
  $('header-more').hidePopover();
  trigger.focus();
  $('project-access').showPopover({ source: trigger });
};
// '더 보기' 목록에서 항목을 누르면 목록을 닫고 그 동작(창 열기 등)을 이어갑니다.
$('header-more').addEventListener('click', event => {
  if (event.target.closest('button') && $('header-more').matches(':popover-open')) $('header-more').hidePopover();
});
$('header-more').addEventListener('keydown', event => moveFocus(event, [...$('header-more').querySelectorAll('button')].filter(item => item.getClientRects().length)));

renderNotifySwitches();
refreshConnections();
refreshBilling();
fetchReputation();
// 프로젝트 목록과 작업 사본은 같은 버전의 호스트가 함께 줍니다. 모르는 호스트에 물으면 오류만 남습니다.
if (!studioPage) storageUi.refreshStorage().then(() => storageUi.canRestore() && projectsUi.start());
$('open-projects-banner').hidden = studioPage;
$('open-projects-banner').onclick = () => projectsUi.show();
if (!staticPreview) remoteUi.refreshRemote();
if (!staticPreview && !studioPage) {
  mcpUi.refreshMcp();
  loadGhAccounts();
  if (window.quorumNativeClassic) {
    const revision = notifyRevision;
    api('/api/preferences/notify').then(result => showNotificationChoice(result, revision)).catch(() => {});
  }
  api('/api/preferences/locale').then(res => {
    let hasLocal = false;
    try { hasLocal = Boolean(localStorage.getItem(localeKey)); } catch {}
    if (!hasLocal && res?.locale) selectLocaleChoice(res.locale, { syncServer: false });
  }).catch(() => {});
}

$('apply-app-update')?.addEventListener('click', () => location.reload());
document.addEventListener('visibilitychange', () => {
  if (document.visibilityState === 'visible') recoverLiveConnection();
});
window.addEventListener('pageshow', event => {
  if (event.persisted) recoverLiveConnection();
});
window.addEventListener('online', () => recoverLiveConnection());
try {
  rooms = await api('/api/rooms');
  renderRooms();
  let persisted;
  try { persisted = localStorage.getItem(localRoom); } catch {}
  const linkedId = pageParams.get('room');
  const linkedRoom = linkedId && byId(rooms, linkedId);
  const selected = linkedRoom || byId(rooms, persisted) || rooms[0];
  if (selected) await selectRoom(selected.id, { runId: linkedRoom ? pageParams.get('run') : undefined });
  else render();
  if (linkedId && !linkedRoom) {
    composerError = '링크의 세션을 찾을 수 없습니다.';
    renderComposer();
  }
} catch (error) {
  checking = false;
  composerError = '세션을 불러오지 못했습니다. 페이지를 새로고침하세요. (' + error.message + ')';
  renderComposer();
}
