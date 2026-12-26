import { copyText, renderMarkdown, watchWide } from './markdown.js';
import { api as sendRequest, authUrl, awayText, confirmNativeSession, nativeBrowserAvailable, nativeBrowserRequest, refreshNativeSession, studioPage, watchConnection } from './api-client.js';
import { createLocalAuthGate } from './local-auth-ui.js';
import { createProjectMcpController } from './project-mcp-ui.js';
import { createProjectCliController } from './project-cli-ui.js';
import { fillSilenceLimit, keepSilenceChoice } from './silence-setting.js';
import { changeLabel, pathNode, runTasksSummaryText } from './diff.js';
import { highlightParts } from './markdown-text.js';
import { cardPlaces, headMeta, opinionGroups, opinionPreview, opinionSummary, retryGroups, retrySummary, withRetryGroups } from './feed-groups.js';
import { pageTitle, replyNews, sessionNotice, waitingCount } from './page-title.js';
import {
  answerRest, busyAfter, currentActivity, deliveryText, doneText, draftPlaceholder, draftRows, followAfter, followReply, isTaskRunning, noteDelivery, offlineAfter, resultBadge, panelWidths, runStrip, runTasks, shortPath, slowAfter, stateLine, stepWaits,
  workflowGroups, workflowProgress,
} from './layout-rules.js';
import { contextSummary, formatTokens, formatRemaining, renderQuota } from './quota-ui.js';
import { createProjectListController, createStorageController } from './storage-ui.js';
import { commandKeys, createSearchController, pressedCommand } from './search-ui.js';
import {
  attachmentErrorMessage, commandBodyStart, composerCommands, composerRequest, createComposerExtras, createPermissionMenu,
  directWorkDraft, filesOnlyText, inlinePlanSelection, isDocumentAttachment, runNote, sendControls, stopAccepts,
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
import { createAccountController, createLateCheck, updateRows } from './account-ui.js';
import { formatCapabilitiesSummary, recordFault } from './diagnostics-ui.js';
import { createChangesView, joinPairs, openFiles, runFiles } from './changes-ui.js';
import { createCitationsController } from './citations-ui.js';
import {
  branchBlock, byName, changeTotal, checkNote, commitChoices, commitCounts, commitFacts, commitLead, commitLine, commitOpener, commitParts, commitRows, commitText, createDiffReviewController, createFilePicker,
  finishedTitles, nameKey, needsCheck, orderFiles, otherName, requestLine, runName, undoChoices, wholeRunChoice, withinLimit,
} from './diff-review-ui.js';
import { askedFor, createRequests } from './requests-ui.js';
import { createOrcaToolsController } from './orca-tools-ui.js';
import { createGhAccountController } from './gh-account-ui.js';
import { connectSessionMail } from './session-mail.js';
import { connectProjectBoard, projectCheckLabel } from './project-board.js';
import { connectPreflight } from './project-recovery.js';
import {
  createDrawers, createMessageKeys, createSettingsHub, createSidebarController, defaultSessionName, detectTestCommand,
  createFolderField, folderName, keepFocus, moveFocus, panelRoom, roomsDrawer, sessionName, watchEntry, watchKeyboard, watchPanelPlace,
} from './sidebar-ui.js';
import { createSoundController } from './sound-ui.js';
import { pressGuard, redrawn, startedTime } from './press-guard.js';
import { createGitQuickbarController, readGitInfo } from './git-quickbar-ui.js';
import { createTerminalDrawerController } from './terminal-drawer-ui.js';
import {
  countedStates, dayTime, draftAnswer, elapsedLabel, quoteText, relativeAge as formatRelativeAge,
  runDate, runDateSeconds, shortDate, snapInspectorWidth,
  taskStateKey, taskStates, taskStateLabel, reportedCause, permissionLabel, unquoted, withGa,
} from './ui-format.js';
import { RUN_ACTIONS, discardWarning, isOpen, isUnread, mostUrgent, needsLook, needsUser, openStateKey, pastStateKey, renamed, runStageText, runStateKey, sessionStateKey, stateInfo, waitsForAnswer } from './run-state.js';
import { changedCount, commitsNext, createRunCards, goingOnLabel, heldReply, isUnreadableYet, legacyActions, legacyCause, permissionAction, reachable, replyTrouble, runCard, savedActions } from './run-card.js';
import {
  attachInlineTitleEdit, createStateMark, createStatusIcon, renderReviewProgress, reviewCount,
} from './uistacks-ui.js';

const $ = id => document.getElementById(id);
// 누르는 동안 화면이 바뀌어도 한 손짓은 한 가지 일만 합니다. 다른 처리보다 먼저 보도록 맨 앞에서 겁니다.
const guard = pressGuard();
guard.watch();
// 대화를 새로 그렸을 때 부릅니다. 세션의 줄이나 카드의 버튼을 천천히 두 번 누른 손가락이 그 자리에 새로 온 버튼으로 실행을 시작하지 않게 합니다.
const restChat = () => { for (const id of ['scroll', 'room-project-mcp', 'room-project-cli']) guard.rest($(id), redrawn); };
// 이 Mac의 화면이 아직 연결되지 않았으면 공용 요청 함수가 401을 받는 순간 연결 창을 엽니다.
if (!studioPage) createLocalAuthGate();
// 좁은 화면 기준은 styles.css의 @media (max-width: 620px)와 같습니다.
const narrowScreen = matchMedia('(max-width: 620px)');
// 손가락으로 쓰는 화면에서는 입력창에 초점을 옮기면 자판이 올라와 화면을 가립니다.
const touchScreen = matchMedia('(pointer: coarse)');
// ⌘는 Apple 자판에만 있습니다. 다른 컴퓨터에서는 같은 일을 하는 Ctrl로 적습니다.
const apple = /^(?:Mac|iP)/u.test(navigator.platform);
const commandKey = apple ? '⌘' : 'Ctrl+';
const keyLabels = Object.fromEntries(Object.entries(commandKeys(apple)).map(([name, { label }]) => [name, label]));
// 단추의 도움말에 적는 단축키입니다. 자판이 없는 손가락 화면에는 적지 않습니다.
const keyTitle = (text, keys) => (keys && !touchScreen.matches ? `${text} (${keys})` : '');
for (const item of document.querySelectorAll('kbd')) {
  item.hidden = touchScreen.matches;
  item.textContent = item.textContent.replace('⌘', commandKey);
}
$('open-run-search').title = keyTitle('검색', commandKey + 'K');
$('open-create').title = keyTitle('새 세션', keyLabels.create);
const fieldSizing = CSS.supports('field-sizing', 'content');

// 입력란 높이: CSS field-sizing으로 1~8줄 사이에서 내용에 맞춥니다. 지원하지 않는 브라우저에서는 rows 속성으로 맞춥니다.
function fitDraft(textarea = $('draft')) {
  if (textarea === $('draft')) showFolderLine();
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
const finishedActivity = new Set(['done', 'failed', 'blocked', 'stopped']);
const retryable = new Set(['error', 'stopped', 'unverified', 'blocked']);
const clock = new Intl.DateTimeFormat('ko-KR', { hour: '2-digit', minute: '2-digit', hour12: false });
const dateLabel = new Intl.DateTimeFormat('ko-KR', { month: 'long', day: 'numeric', weekday: 'long' });
const quantity = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 1 });
const localRoom = 'hablyu:last-room';
const themeKey = 'hablyu:theme';
const nativeAccessHint = '작업이 끝난 뒤 편집이 허용된 로컬 프로젝트에서 변경하세요. 공유 중인 세션에서는 사용할 수 없습니다.';
const nativeFullHint = '허용된 로컬 편집 작업에서 Claude Code와 Codex가 프로젝트 밖의 파일, 네트워크와 셸을 사용할 수 있습니다. 파일을 지우거나 옮기는 명령은 위치가 확실하지 않으면 실행 전에 묻습니다. 자동 작업과 재시도에는 추가 제한이 있습니다. 실제 권한은 입력창의 권한 메뉴에 있는 실행 환경에서 확인하세요.';
const nativePermissionHints = {
  safe: '승인한 프로젝트에서만 편집합니다. 검토와 예약 실행은 읽기 전용입니다.',
  full: '프로젝트 밖의 파일, 네트워크와 셸까지 쓸 수 있습니다. 파일을 지우거나 옮기는 명령은 위치가 확실하지 않으면 실행 전에 묻습니다. 자동 작업과 재시도에는 추가 제한이 있습니다.',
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
  if (nativeAccessLocked() || payload.folder !== undefined || (payload.workspace !== undefined && payload.workspace !== room.workspace)) return false;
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
// 변경 보기는 다른 탭보다 넓어야 읽을 수 있으므로 끌어 정한 폭을 따로 기억합니다.
const changesWidthKey = 'quorum:changes-width';
let panelWidthKey = inspectorWidthKey;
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
// 지난번에 그린 프로젝트의 차례입니다. 등록한 목록이 오기 전에 먼저 써서 화면을 열 때 줄이 자리를 바꾸지 않게 합니다.
// 원격 기기의 예전 차례는 최근 소식 순이었으므로 이어 쓰지 않습니다.
const projectOrderKey = studioPage ? 'quorum:project-order:2' : 'quorum:project-order';
const projectOrder = (() => {
  try {
    const kept = JSON.parse(localStorage.getItem(projectOrderKey) || '[]');
    return Array.isArray(kept) ? kept.filter(key => typeof key === 'string') : [];
  } catch { return []; }
})();
function saveProjectOrder(keys) {
  try { localStorage.setItem(projectOrderKey, JSON.stringify(keys)); } catch {}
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
// 호스트에 등록한 프로젝트입니다(/api/projects/list). 짝지은 기기와 예전 호스트에서는 비어 있고, 그때는 세션에 적힌 폴더만 씁니다.
let projects = [];
let roomsRead = false;
let room;
// 누른 뒤 아직 대화가 오지 않은 세션입니다(아래 ‘기다리는 동안’). 그동안 room은 앞 세션 그대로입니다.
let opening = null;
let followTimer = 0;
const hostLink = watchConnection({ offlineAfter, changed: showConnection, revive: revived });
// 닿지 않거나 화면을 처음 여는 데 실패해 호스트의 상태를 모릅니다. 마지막으로 안 것을 지금의 상태로 보이지 않습니다.
const hostUnknown = () => hostLink.offline() || Boolean(opening?.start);
// 글은 미리 쓸 수 있지만 보낼 수는 없습니다.
const writeAhead = () => hostLink.offline() || Boolean(opening?.error);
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
// 실행 기록 탭에서 실행 하나가 아니라 커밋하지 않은 변경 전체를 보고 있는지입니다.
let uncommittedShown = false;
// 변경 보기가 지금 보이는 실행의 id입니다. 커밋 안 한 파일을 보고 있으면 'all', 보고 있지 않으면 빈 글자입니다.
let readingChanges = '';
let changesOpener;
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
// 이어서 진행한 작업입니다. 실행이 곧바로 실패해도 누르고 있던 손이 다시 시작하지 않게, 답이 온 뒤에도 잠깐 버튼을 꺼 둡니다.
const startedTasks = new Set();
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
  // 브라우저의 위쪽 띠입니다. 테마를 골랐으면 기기가 어느 쪽이든 그 테마의 바탕색을 씁니다.
  for (const tag of document.querySelectorAll('meta[name="theme-color"]')) {
    const scheme = mode === 'system' ? (tag.media.includes('dark') ? 'dark' : 'light') : mode;
    tag.content = { light: '#ffffff', dark: '#111113' }[scheme];
  }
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
    check: ['m3 8.5 3.2 3.2L13 5'],
    pencil: ['M10.5 3.5l2 2L6 12l-2.7.7L4 10z', 'M9 5l2 2'],
    warning: ['M8 2.5 14 13H2z', 'M8 6.5v3', 'M8 11.25h.01'],
  }[kind] || [];
  for (const d of paths) {
    const p = document.createElementNS(ns, 'path');
    p.setAttribute('d', d);
    svg.append(p);
  }
  return svg;
}

// 키보드가 창을 줄이면 dialog는 제목부터 단추까지 함께 구르고(styles.css), 굴린 자리는 맨 위로 돌아갑니다. 쓰던 칸을 다시 보이는 곳에 둡니다.
const keepField = new ResizeObserver(() => {
  const field = document.activeElement;
  if (touchScreen.matches && field?.matches('dialog :is(input, textarea)')) field.scrollIntoView({ block: 'nearest' });
});

function openModal(dialog) {
  if (!dialog || dialog.open) return;
  if (dialog.getAttribute('role') === 'tabpanel') {
    settingsHub.show(dialog);
    return;
  }
  const opener = document.activeElement;
  dialog.showModal();
  keepField.observe(dialog);
  if (!dialog.querySelector('[autofocus]')) dialog.focus({ preventScroll: true });
  dialog.addEventListener('close', () => returnFocus(opener), { once: true });
}

// 창을 닫으면 브라우저가 연 단추로 초점을 돌려줍니다. 그 단추가 이미 닫힌 목록 안에 있었으면 목록을 여는 단추로,
// 그것도 화면에 없으면 입력창으로 보냅니다. 초점이 문서 맨 앞으로 떨어지면 처음부터 다시 옮겨 와야 합니다.
function returnFocus(opener) {
  const held = document.activeElement;
  if (held !== document.body && held.checkVisibility({ checkVisibilityCSS: true })) return;
  if (opener?.checkVisibility({ checkVisibilityCSS: true })) return opener.focus();
  // 결과 카드는 상태가 바뀌면 새로 그립니다. 같은 카드의 같은 버튼으로 돌아갑니다.
  const card = opener?.closest('.run-card');
  if (card) {
    held.blur();
    runCards.focus(card.dataset.runId, opener.dataset.action);
    if (document.activeElement !== document.body) return;
  }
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

// 조각(글자, 실패 조각은 위험 색)을 ' · '로 이어 넣습니다. 같으면 다시 넣지 않습니다. state가 있으면 앞에 그 상태의 그림을, go가 있으면 뒤에 누르면 하는 일을 둡니다.
function renderStatusParts(element, parts, state = '', go = '') {
  const list = parts.filter(part => part.text);
  const key = JSON.stringify([list, state, go]);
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
  element.replaceChildren(...(state ? [createStatusIcon(state, 14), text] : [text]), ...(go ? [node('span', 'status-line-go', go)] : []));
}

// 상태 그림과 말을 한자리에 그립니다. 달라지지 않았으면 그대로 두어 움직이는 그림이 처음으로 돌아가지 않게 합니다.
function showState(slot, key, options = {}) {
  const shown = JSON.stringify([key, options]);
  if (slot.dataset.shown === shown) return;
  slot.dataset.shown = shown;
  slot.replaceChildren(createStateMark(key, options));
}

const route = (id = room?.id) => '/api/rooms/' + encodeURIComponent(id);
const projectMcpUi = createProjectMcpController({ api, container: $('room-project-mcp'), route });
const projectCliUi = createProjectCliController({
  api, route, container: $('room-project-cli'),
  settled() { preflight.refresh(); $('open-preflight').focus(); },
});
const running = () => ['running', 'stopping'].includes(room?.run?.status);
// 열린 세션의 상태입니다. 상단 바·상태 줄이 사이드바와 같은 기준으로 같은 말을 씁니다. 결과를 보내지 않는 호스트에서는 목록의 표시(attention)도 봅니다.
function currentStateKey() {
  if (!room) return 'idle';
  const listed = room.run?.outcome ? null : byId(rooms, room.id);
  return sessionStateKey({ ...room, attention: listed?.attention, held: listed?.held });
}
const awaitingRun = () => acceptedRun?.roomId === room?.id && acceptedRun?.id !== room?.run?.id;
// 실행을 받았지만 아직 화면에 오지 않은 동안 ‘연결 중’으로 보입니다.
function noteAccepted(roomId, runId) {
  if (runId && room?.id === roomId && room.run?.id !== runId) acceptedRun = { id: runId, roomId, at: new Date().toISOString() };
}
const byId = (items, id) => items.find(item => item.id === id);
const draftScope = (roomId, taskId) => taskId ? roomId + ':' + taskId : roomId;
// 지금 입력란에 쓰는 글의 자리입니다. 여는 동안 쓴 글은 여는 세션의 것입니다.
const draftPlace = () => draftScope(opening?.id || room?.id || 'new', composerTaskId);
const taskById = id => byId(room?.tasks || [], id);
const preflight = connectPreflight({
  $, node, button, api, route, openModal, getRoom: () => room,
  onGrant: renderFullAccessToggle,
  onSettings: () => projectCliUi.open(room),
  enabled: window.quorumNativeClassic && !studioPage && !staticPreview,
  busy: () => running() || awaitingRun() || sending || taskRetrying || entryRetrying,
  accepted(roomId, runId) {
    noteAccepted(roomId, runId);
    renderComposer();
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

// 답에 담긴 세션 내용은 요청할 때의 것입니다. 기다리는 동안 열린 연결이 더 새 내용을 보냈으면 낡은 것이므로 화면에 쓰지 않습니다.
const askedWith = new WeakMap();
async function api(...args) {
  const shown = room;
  const reply = await sendRequest(...args);
  for (const content of [reply, reply?.room]) if (content && typeof content === 'object') askedWith.set(content, shown);
  return reply;
}
// 요청한 세션이 아직 열려 있으면 true입니다. 답의 세션 내용을 화면에 쓰는 곳은 모두 이 함수를 거칩니다.
function takeRoom(next) {
  if (!next || next.id !== room?.id) return false;
  if (askedWith.get(next) === room || stream?.readyState !== EventSource.OPEN) room = next;
  return true;
}
// 답으로 받은 내용 끝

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
    if (takeRoom(updated)) render();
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
  return Boolean(link && !link.late && (!link.installed || link.loggedIn === false));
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
// 답이 늦은 에이전트(late)는 로그아웃도 실패도 아닙니다. 호스트가 마지막으로 확인한 상태를 함께 보냅니다.
const engineBroken = link => Boolean(link?.installed && !link.late && (link.loggedIn === false || link.connectionIssue));
const engineReady = link => Boolean(link?.installed && link.loggedIn === true && (link.late || !link.connectionIssue));
const lateUnknown = link => Boolean(link?.installed && link.late && link.loggedIn !== true);

function engineNotice() {
  if (hostUnknown()) return '';
  const broken = agentIds.filter(id => engineBroken(byId(links, id)));
  if (broken.length > 1) return `에이전트 ${broken.length}개 확인 필요`;
  if (broken.length) return people[broken[0]].name + ' ' + connectionLabel(broken[0]);
  if (links.length && !checking && !links.some(link => link.late || engineReady(link))) return '에이전트 연결 필요';
  const soon = earliestBillingAlert();
  return soon ? `${soon.agentName} ${t('billing.ddayBanner', { days: soon.daysLeft })}` : '';
}

function renderEngineStrip() {
  for (const pill of document.querySelectorAll('#engine-dots .engine-pill')) {
    const link = byId(links, pill.dataset.engine);
    pill.classList.toggle('is-ok', !hostUnknown() && engineReady(link));
    pill.classList.toggle('is-warn', !hostUnknown() && engineBroken(link));
    pill.classList.toggle('is-late', !hostUnknown() && lateUnknown(link));
  }
  const notice = engineNotice();
  const label = [notice || t('sidebar.engines'), ...agentIds.map(id => people[id].name + ' ' + connectionLabel(id))].join(' · ');
  $('sidebar-engines').classList.toggle('is-warn', Boolean(notice));
  $('sidebar-engines').setAttribute('aria-label', label);
  $('sidebar-engines').title = label;
  // 늦어서 모르는 에이전트가 있으면 점만으로 끊긴 듯 보이지 않게 글로도 알립니다. 자리가 좁아 상태만 적습니다.
  const late = !notice && !hostUnknown() && links.find(lateUnknown);
  statusText($('sidebar-engines-text'), notice || (late ? connectionLabel(late.id) : t('sidebar.engines')));
  renderCreateCoordinatorHealth();
  if (!room) renderWelcomeAgents();
}

// 창이 좁으면(panel-over) 패널은 대화 위의 서랍이고, 넓으면 대화 옆에 놓여 마지막 상태를 기억합니다.
const panelOver = () => document.body.classList.contains('panel-over');
const inspectorOpen = () => (panelOver() ? drawers.current() === 'inspector' : !document.body.classList.contains('inspector-collapsed'));

let panelAt = '';

function syncInspectorToggle() {
  const btn = $('toggle-inspector');
  const open = inspectorOpen();
  btn.setAttribute('aria-expanded', String(open));
  btn.classList.toggle('is-active', open);
  btn.title = open ? '작업 패널 닫기' : '작업 패널 열기';
  syncChangesPanel();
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
  syncChangesPanel();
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
function updateRoomSummary(summary) {
  sidebarUi?.updateRoomSummary(withSeen(summary));
  settleAttention();
  if (summary?.id === room?.id) markSeen();
}
// 설정을 저장한 세션의 줄을 고칩니다. 상태와 시각처럼 설정이 바꾸지 않는 것은 그대로 둡니다.
function relistRoom({ id, name, workspace, coordinator = 'codex', ghAccount = '' }) {
  updateRoomSummary({ ...byId(rooms, id), id, name, workspace, coordinator, ghAccount, projectName: customProjectName(workspace) });
}
// 이름을 바꾼 프로젝트의 이름입니다. 바꾸지 않았으면 빈 글자이고 폴더 이름으로 보입니다.
function customProjectName(workspace) {
  const project = workspace && collectProjects().find(item => item.workspace === workspace);
  return project?.hasCustomName ? project.name : '';
}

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

// 커밋 기록은 첫 줄(커밋 번호 · 메시지)만 보이고, 브랜치와 파일은 누르면 펼쳐집니다. 예전 기록은 한 줄이라 그대로 둡니다.
function systemNode({ text, error }) {
  const [, first, rest] = /^(커밋 [0-9a-f]+ · .*)\n([\s\S]+)$/u.exec(text) || [];
  if (!first) return node('p', 'system-message' + (error ? ' error' : ''), text);
  const box = node('details', 'system-message commit-entry');
  box.append(node('summary', 'disclosure', first), node('p', 'commit-entry-rest', rest));
  // 대화의 마지막 줄이면 펼친 내용이 입력창 뒤로 내려갑니다.
  box.addEventListener('toggle', () => { if (box.open) box.scrollIntoView({ block: 'nearest', behavior: glide() }); });
  return box;
}

// shownTask는 이미 열려 있는 작업 대화입니다. 그 안에서는 같은 대화를 여는 버튼과 작업 제목을 두지 않습니다.
function messageNode(item, enableActions = false, shownTask) {
  const fromTask = item.taskId && item.taskId !== shownTask;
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
  if (item.author === 'system') return systemNode(item);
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
  // 시각은 이름·진행자(작업의 답은 '작업 n/3'과 상태) 뒤에 두어, 도구 칩이 있든 없든 시각 자리가 흔들리지 않게 합니다.
  if (item.coordinator && person.product) head.append(node('span', 'message-role', '진행자'));
  if (item.taskId) {
    const order = node('span', 'message-role message-task-order');
    order.hidden = true;
    head.append(order);
  }
  // 쓰는 중인 답과 작업의 답에는 상태(진행 중, 완료 · 15초)를 이름 묶음 바로 뒤, 시각 앞에 둡니다.
  const activity = node('span', 'message-activity');
  activity.hidden = true;
  head.append(activity, time);
  if (person.product) {
    head.append(node('span', 'message-product', person.product));
    const model = node('span', 'message-model');
    model.hidden = !item.model?.id;
    head.append(model);
  }
  // 사용자 메시지는 '컴퓨터 사용 요청', 코덱이 컴퓨터 사용으로 답하거나 작업한 메시지는 '컴퓨터 사용'입니다.
  if (item.computerUse) head.append(node('span', 'message-route', item.author === 'user' ? '컴퓨터 사용 요청' : '컴퓨터 사용'));
  if (item.steering) time.before(node('span', 'message-delivery'));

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
      const prefix = quoteText(`${people[item.author]?.name || '메시지'}: ${snippetLine}`) + '\n\n';
      draft.value = prefix + draft.value;
      if (room) keepDraft(draftScope(room.id, composerTaskId), draft.value);
      fitDraft(draft);
      closeActions();
      draft.focus();
      draft.setSelectionRange(draft.value.length, draft.value.length);
    });
    // 작업의 답에는 어느 화면에서나 ⋯ 하나를 두고, 그 작업으로 가는 두 동작을 목록의 맨 앞에 둡니다.
    const taskActions = fromTask ? [
      button('msg-action-btn', '작업 대화 열기', () => { closeActions(); openTaskSplit(item.taskId); }),
      button('msg-action-btn task-continue', '이어서 지시', () => { closeActions(); selectTarget(item.taskId, true); }),
    ] : [];
    article.classList.toggle('is-task', Boolean(fromTask));
    actions.append(node('p', 'message-actions-title', sheetName), ...taskActions, copyBtn, quoteBtn);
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
          if (takeRoom(out.room)) render();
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
    const menu = node('button', 'message-menu-trigger');
    menu.type = 'button';
    menu.setAttribute('popovertarget', actions.id);
    menu.setAttribute('aria-label', sheetName + ' 동작 열기');
    menu.append(svgIcon('ellipsis'));
    head.append(menu, actions);
  }

  const body = node('div', 'message-body');
  content.append(head, body);
  article.append(avatar(item.author), content);
  if (fromTask) {
    const task = taskById(item.taskId);
    if (task) {
      // 작업 라벨은 모든 폭에서 머리 줄 바로 아래 왼쪽 한 자리입니다(4차 A).
      const label = node('p', 'message-task-label', task.title);
      label.title = task.title;
      head.after(label);
    }
  }
  return article;
}

function assignedName(task) {
  return people[task.agent]?.name || '에이전트 미정';
}

function dayKey(at) {
  if (at == null || at === '') return '';
  const d = new Date(at);
  return Number.isFinite(d.getTime()) ? `${d.getFullYear()}-${d.getMonth()}-${d.getDate()}` : '';
}

// 막힌 작업에 켜야 할 설정과, 막힌 이유(task.blockedReason)를 사람이 읽는 말로 바꾼 것입니다.
const capabilitySettings = { testShell: { allowTestShell: true }, fullAccess: { fullAccess: true }, computerUse: { computerUse: true } };
const blockedReasonText = { permission: '실행 권한 필요', external: '외부 조건 확인 필요', project: '프로젝트 점검 필요', tool: '도구 실행 실패', conflict: '다른 변경과 충돌', other: '추가 확인 필요' };
// 보류 상태는 작업 카드·대화 메시지·상태 보드 모두 '보류'로 부릅니다. need는 작업에 남은 필요한 권한(blockedNeed)입니다.
function blockedReasonLine(item, need = item.blockedNeed) {
  if (item.waitingFor) return item.waitingFor;
  const permission = item.blockedReason === 'permission' && permissionLabel(need);
  return '보류 · ' + (permission ? permission + ' 필요' : blockedReasonText[item.blockedReason] || '추가 확인 필요');
}
// 필요한 권한이 이미 켜져 있는데도 막혔으면 이 Mac에서 직접 실행하는 길(project-recovery.js)만 남습니다.
function needsPermission(task) {
  if (window.quorumNativeClassic && (task?.blockedNeed === 'computerUse' || (task?.canRetryHost && settingOn(task)))) return false;
  return Boolean(task?.status === 'blocked' && (task.blockedReason === 'permission' || task.blockedReason === 'tool') && capabilitySettings[task.blockedNeed] && room && !room.demo && room.workspace);
}
// 원격 접속에서는 권한을 바꿀 수 없습니다. 다른 기기와 공유하는 세션은 이 Mac에서도 원격 접속을 끌 때까지 켤 수 없습니다.
const permissionsShared = () => room?.nativePreflightAvailable === false;
const canEnableRetry = task => !studioPage && !permissionsShared() && needsPermission(task);
const settingOn = task => Object.keys(capabilitySettings[task.blockedNeed] || {}).every(key => room?.[key] === true);
// 필요한 설정이 이미 켜져 있으면(다른 작업에서 켠 경우) 버튼은 '이어서 진행'만 말합니다.
const enableLabel = task => (settingOn(task) ? RUN_ACTIONS.resume.label : permissionAction(task.blockedNeed));
// filled가 false면 테두리 버튼입니다. 한 화면에 채움 버튼은 가장 최근 보류 하나에만 둡니다.
function enableRetryButton(task, klass, filled = true) {
  const enable = button('primary ' + klass + (filled ? '' : ' is-outline'), enableLabel(task), () => enableAndRetry(task).catch(showComposerError));
  enable.disabled = Boolean(enablingTaskId) || running() || sending;
  return enable;
}
let enablingTaskId = '';
// 권한은 사용자가 이 버튼을 누를 때만 켭니다. 켜지 못했으면 이어서 진행하지 않습니다.
async function enableAndRetry(task) {
  const patch = capabilitySettings[task?.blockedNeed];
  if (!patch || enablingTaskId || running() || sending) return;
  const id = room.id;
  enablingTaskId = task.id;
  render();
  try {
    const saved = await saveRoomSettings(patch);
    if (!saved.ok) throw Error(saved.error);
    if (room?.id === id) await api(route(id) + '/retry-task', { taskId: task.id });
  } finally {
    enablingTaskId = '';
    render();
  }
}

function showComposerError(error) {
  composerError = error.message;
  renderComposer();
}

// 앱의 호스트는 자기가 시작한 실행만 이어가고, 그 실행이 끝나면 늘 결과(outcome)를 보냅니다. 결과가 없으면 다른 호스트나 파일에서 가져온 기록입니다.
const broughtIn = run => Boolean(window.quorumNativeClassic && !run?.outcome && !['running', 'stopping'].includes(run?.status));
function canRetryEntry(entry, index, lastUserIndex, feedTaskId) {
  if (entry.pending || entry.failure?.retryable !== true || !agentIds.includes(entry.author) || index < lastUserIndex) return false;
  if (broughtIn(room.run) || window.quorumNativeClassic && entry.runId && entry.runId !== room.run.id) return false;
  const taskId = feedTaskId || entry.taskId;
  if (!taskId) return true;
  const task = taskById(taskId);
  return Boolean(task && retryable.has(task.status) && (room.demo || room.workspace));
}

// ---------------------------------------------------------------------------------------------
// 실행 결과 카드(run-card.js): 끝난 실행의 마지막 답변 뒤에 하나씩 둡니다.

// 끝난 실행을 오래된 것부터 돌려줍니다. openRun은 뒤에 질문만 오갔어도 아직 할 일이 남은 실행입니다.
function endedRuns() {
  const runs = new Map((room?.history || []).map(run => [run.id, run]));
  if (room?.run?.id) runs.set(room.run.id, room.run);
  if (room?.openRun?.id) runs.set(room.openRun.id, { ...runs.get(room.openRun.id), ...room.openRun });
  if (running()) runs.delete(room.run.id);
  return [...runs.values()];
}
const endedRun = id => endedRuns().find(run => run.id === id);
const latestRunId = () => (room?.run || room?.history?.at(-1))?.id;
const tasksOf = run => (run.taskIds || []).map(taskById).filter(Boolean);

function retryableEntry(run) {
  const entries = room.messages;
  const lastUserIndex = entries.findLastIndex(entry => entry.author === 'user');
  return entries.findLast((entry, index) => entry.runId === run.id && canRetryEntry(entry, index, lastUserIndex));
}

// 결과(outcome)가 없는 실행에만 씁니다. 화면이 가진 기록으로 지금 할 수 있는 일을 봅니다.
function legacyAbilities(run) {
  const held = broughtIn(run) ? [] : tasksOf(run);
  const local = !room.demo && Boolean(room.workspace);
  return {
    enable: held.find(canEnableRetry)?.blockedNeed,
    retry: Boolean(retryableEntry(run)), undo: local && Boolean(run.checkpoint), commit: local && Boolean(gitInfo?.isGit),
  };
}

// 결과의 목록은 50개에서 끊깁니다. 실행 기록의 목록과 합쳐 이 실행이 바꾼 파일을 모두 돌려줍니다. 이름을 바꾼 파일은 옛 이름도 넣습니다.
const runPaths = run => [...new Set([...(run.changes?.files || []), ...(run.outcome?.files?.list || [])].flatMap(file => [file.path, file.renamedFrom].filter(Boolean)))];
// 다른 폴더(작업 사본)에서 한 실행입니다. 커밋은 프로젝트 폴더의 파일을 기록합니다.
const isElsewhere = run => Boolean(run.worktree) && run.worktree !== room.workspace;
const listsAll = info => (info.files?.length || 0) >= (info.changedCount || 0) && (info.leftOut?.length || 0) >= (info.skippedSensitive || 0);

// 이 실행이 바꾼 파일 가운데 프로젝트 폴더에서 아직 커밋하지 않은 것의 수입니다. 이름을 바꾼 파일은 옛 이름이 남아 있어도 하나로 셉니다.
// 상태를 모르거나 Git이 없거나, 어느 한쪽의 목록이 잘려 몇 개인지 알 수 없으면 undefined입니다.
function uncommitted(run) {
  if (isElsewhere(run) || !gitInfo?.isGit) return undefined;
  const { files = [], leftOut = [] } = gitInfo;
  const dirty = new Set([...files, ...leftOut.filter(file => !file.hidden)].map(file => nameKey(file.path)));
  const mine = new Map([...(run.changes?.files || []), ...(run.outcome?.files?.list || [])].map(file => [file.path, file.renamedFrom]));
  for (const from of [...mine.values()]) mine.delete(from);
  const left = [...mine].filter(names => names.some(name => name && dirty.has(nameKey(name)))).length;
  const unlisted = mine.size < (run.outcome?.files?.count || 0) || !mine.size && files.length > 0;
  return unlisted || files.length < gitInfo.changedCount && left < mine.size ? undefined : left;
}
// 카드가 말하는 커밋 전의 수입니다. 남은 파일이 실행이 끝난 뒤 다시 바뀌었으면 이 실행의 변경을 이미 커밋했는지 알 수 없으므로 비워 둡니다.
function knownUncommitted(run) {
  const left = uncommitted(run);
  return left && ownFiles(run, null, gitInfo).some(file => file.open && file.later) ? undefined : left;
}
// 커밋할 수 있는지입니다. 모르면 할 수 있는 것으로 봅니다.
const hasUncommitted = run => !isElsewhere(run) && (!gitInfo || Boolean(gitInfo.isGit) && uncommitted(run) !== 0);

// 따로 보관한 결과의 기록입니다. 보관하거나 버린 실행은 마지막 실행이어도 지금 하는 일이 아닙니다.
const savedCopy = run => room.savedTrees?.find(row => row.runId === run.id);

// 까닭을 알 수 없는 실패에서는 마지막으로 실패한 답변이 말한 까닭이 유일한 단서입니다. 카드가 그 답변을 대신하므로 카드에 넘깁니다.
function toldReason(run) {
  if ((run.outcome ? run.outcome.cause : legacyCause(run)) !== 'unknown') return '';
  const reply = room.messages.findLast(entry => entry.runId === run.id && (entry.failure || heldReply(entry)));
  const title = (reply && replyTrouble(reply)?.title) || '';
  return !title || /[.!?…]$/u.test(title) ? title : title + '.';
}

// 꺼져 있어 실행을 멈춘 권한의 버튼 이름입니다. 결과를 보내는 호스트는 이어가기만 알려 주는데, 켜기 전에는 이어가도 같은 자리에서 멈춥니다.
// 같은 까닭(permission_full)으로 멈춰도 켤 권한이 없는 작업이 있어 작업에 적힌 권한을 봅니다.
function lockedPermission(run) {
  const task = run.outcome?.cause === 'permission_full' && tasksOf(run).find(needsPermission);
  return task && !settingOn(task) && (studioPage || !permissionsShared()) ? permissionAction(task.blockedNeed) : '';
}

// 답을 받지 못하고 보류된 실행에 남은 질문입니다. 그 뒤에 누가 무엇이든 말했으면 남은 질문이 아닙니다.
// 답을 기다리는 중(awaitingReply)인 실행은 카드 대신 대화의 질문 상자가 답을 받습니다.
function openQuestions(run) {
  const last = room.messages.findLast(entry => entry.author !== 'system');
  return (last?.runId === run.id && last.author !== 'user' && last.questions) || [];
}

function runCardOptions(run) {
  const current = !run.copy && (run.id === latestRunId() || run.id === room.openRun?.id);
  const shared = {
    limited: room.messages.findLast(entry => entry.runId === run.id && entry.failure?.kind === 'quota')?.author,
    busy: running() || sending || awaitingRun() || Boolean(enablingTaskId), committable: hasUncommitted(run), uncommitted: knownUncommitted(run), saved: savedCopy(run), remote: studioPage,
    reported: (!run.outcome && reportedCause(room.messages, run)) || toldReason(run),
    reading: !readingChanges ? '' : readingChanges === run.id ? 'this' : 'other',
  };
  if (!current) return shared;
  // 실패한 에이전트에게는 다시 맡기지 않습니다. 멈추거나 보류된 담당자는 실패한 것이 아니어서, 함께 하던 에이전트가 세션에서 빠졌으면 직접 이어갑니다.
  const paused = ['stopped', 'interrupted', 'blocked'].includes(run.outcome?.state);
  const failed = !paused && (room.messages.findLast(entry => entry.runId === run.id && entry.failure)?.author || run.coordinator);
  return {
    ...shared, current, dropped: isDropped(run), asked: openQuestions(run), ...unsettled(run),
    agents: enabledAgentIds().filter(id => id !== failed && !isAgentUnavailable(id) && !isAgentQuotaLimited(id)),
    ...(run.outcome ? { enable: lockedPermission(run) } : { actions: legacyActions(run, legacyAbilities(run)) }),
  };
}

// 확인하지 못한 결과(unverified)는 완료(done)로 오지만, 오류 코드가 남아 있으면 호스트는 끝나지 않은 실행으로 봅니다.
const endedWell = run => run.status === 'done' && !(run.outcome?.state === 'unverified' && run.outcome.code);
// 끝나지 않은 마지막 실행을 정리할 때까지 이어지는 것입니다. 앱의 호스트는 그때까지 예약 실행을 미루고, 한도로 멈춘 실행은 한도가 풀리면 스스로 이어갑니다.
// 질문 뒤에 남아 있는 실행(openRun)은 목록에서 빼는 일만 할 수 있습니다. 예약과 이어가기는 마지막 실행만 봅니다.
// 검토는 통과했고 테스트 결과만 없는 실행(quiet)은 처음부터 목록에 넣지 않습니다.
const isDropped = run => run.outcome?.quiet === true || [room.acknowledgedFailureRunId, room.acknowledgedOpenRunId].includes(run.id);
function unsettled(run) {
  const canSettle = Boolean(window.quorumNativeClassic);
  if (isDropped(run)) return {};
  if (run.id !== room.run?.id || endedWell(run)) return { canSettle };
  return {
    canSettle, autoResume: run.outcome?.resumes === true,
    heldJobs: canSettle && Boolean(room.automations?.some(job => job.enabled)),
  };
}

// 대화에 둘 카드입니다(실행 id → 카드). 같은 요청을 이어서 한 실행은 마지막 것만 남깁니다.
function runCardModels() {
  const runs = endedRuns();
  const last = new Map([...runs, ...(running() ? [room.run] : [])].map(run => [run.lineageId || run.id, run.id]));
  const models = new Map();
  for (const run of runs) {
    if (last.get(run.lineageId || run.id) !== run.id) continue;
    draw('실행 결과', () => {
      const model = runCard(run, runCardOptions(run));
      if (model) models.set(run.id, model);
    });
  }
  return models;
}

const runCards = createRunCards({ node, button, act: runCardAct });

// 화면 안에서 여는 동작입니다. 나머지는 서버가 처리합니다.
const cardViews = {
  view_changes: (run, { path }) => {
    guard.restSpot($('messages'));
    return readingChanges === run.id && !path ? closeInspector() : showRunChanges(run, path);
  },
  log: run => { openRunRecord(run, { info: true }); changesUi.focusTitle(); },
  environment: run => preflight.open(tasksOf(run).find(task => retryable.has(task.status))?.id),
  login: () => showUsage(),
  undo: run => openUndo(run),
  redo: run => redoRun(run),
  commit: run => openCommit(run),
  settle: run => settleRun(run),
  enable_retry: run => enableAndRetry(tasksOf(run).find(canEnableRetry)),
};
// 결과를 보내지 않는 호스트에서는 예전 요청으로 같은 일을 합니다.
const legacyCardActions = {
  allow_tests_retry: cardViews.enable_retry,
  fix_findings: () => draftRequest('검토에서 찾은 문제를 고친 뒤 다시 검토해 주세요.'),
  retry_review: run => retryRun(run), resume: run => retryRun(run),
};
const staleRunText = '그사이 상태가 바뀌었습니다. 지금 상태를 다시 불러왔습니다.';

async function runCardAct(action, runId, options) {
  const run = endedRun(runId);
  if (!run) throw Error(staleRunText);
  const view = cardViews[action.id] || (!run.outcome && legacyCardActions[action.id]);
  return view ? view(run, options) : requestRunAction(action, run, options);
}

async function acknowledgeRun(roomId, body) {
  const reply = await api(route(roomId) + '/ack-failure', body);
  takeRoom(reply.room);
  if (reply.summary) updateRoomSummary(reply.summary);
  render();
  restChat();
  return reply;
}

// 결과를 정리했다고 적습니다. 보는 것과 달리 다음 일이 달라지므로 결과 카드의 버튼을 누를 때만 보냅니다.
// 잘못 눌렀으면 알림에서 바로 되돌립니다. 되돌리지 못하는 호스트에서는 계속하는 방법을 대신 적습니다.
async function settleRun(run) {
  const { autoResume, heldJobs } = unsettled(run);
  const resumesJobs = heldJobs && !run.worktree;
  const roomId = room.id;
  const { canUndo } = await acknowledgeRun(roomId, { runId: run.id });
  const button = !canUndo && !resumesJobs && goingOnLabel(runCardModels().get(run.id));
  showAppToast({
    title: autoResume ? '자동으로 이어가지 않습니다' : resumesJobs ? '예약 실행을 계속합니다' : '확인 필요에서 뺐습니다',
    body: resumesJobs ? '예약 실행은 다음 예정 시각에 시작합니다.' : canUndo ? '' : button ? `계속하려면 결과에서 ‘${button}’ 버튼을 누르세요.` : '계속하려면 요청을 다시 보내세요.',
    action: canUndo ? {
      label: autoResume ? '자동으로 이어가기' : resumesJobs ? '다시 미루기' : '다시 넣기',
      run: () => acknowledgeRun(roomId, { runId: run.id, undo: true })
        .catch(error => showAppToast({ kind: 'error', title: '되돌리지 못했습니다', body: error.message })),
    } : null,
  });
}

// 멈춘 실행이 무엇을 할지 정하기 전이었다면 다시 시작한 뒤 기다리는 계획을 시작할 수 있습니다. 지금 고른 작업만 시작하도록 함께 알립니다.
function planTasksNow() {
  const planSelection = inlinePlanSelection(room?.plan, inlinePlanId, inlinePlanDrafts);
  return planSelection && { planSelection };
}
const restartActions = ['resume', 'switch_agent', 'allow_tests_retry'];

async function requestRunAction({ id }, run, { agent } = {}) {
  const { path } = RUN_ACTIONS[id];
  const roomId = room.id;
  try {
    const reply = await api(route(roomId) + '/' + path,
      path === 'run-action' ? { runId: run.id, action: id, ...(agent && { agent }), ...(restartActions.includes(id) && planTasksNow()) }
        : { runId: run.id, confirmed: true });
    if (reply.runId !== run.id) noteAccepted(roomId, reply.runId);
    takeRoom(reply.room);
  } catch (error) {
    // 거절당했으면 카드가 아는 상태가 낡은 것입니다. 다시 읽은 결과로 카드를 바꿉니다.
    if (error.status) takeRoom(await api(route(roomId)).catch(() => null));
    throw error.code === 'STALE_RUN' ? Error(staleRunText) : error;
  } finally {
    render();
    restChat();
  }
}

async function retryRun(run) {
  const entry = retryableEntry(run);
  if (!entry) throw Error('이어서 진행할 작업을 찾지 못했습니다. 요청을 다시 보내세요.');
  return retryEntry(entry);
}

// 요청을 입력창에 채워 두고 사용자가 보내게 합니다. 쓰던 글은 지우지 않습니다.
function draftRequest(text) {
  if (composerTaskId) selectTarget('');
  const draft = $('draft');
  draft.value = draft.value.trim() ? draft.value.trimEnd() + '\n' + text : text;
  draft.dispatchEvent(new Event('input'));
  draft.focus();
  draft.setSelectionRange(draft.value.length, draft.value.length);
}

function openRunRecord(run, { info = false } = {}) {
  selectedRunId = run.id;
  uncommittedShown = false;
  setInspectorOpen(true);
  setStudioTab('history');
  renderHistory();
  if (info) changesUi.showInfo();
}

// 결과 카드에서 연 변경 보기입니다. 제목이 초점을 받고, 파일을 골라 열었으면 그 파일이 받습니다.
function showRunChanges(run, path) {
  changesOpener = document.activeElement;
  openRunRecord(run);
  if (path) changesUi.go(path, { focus: true });
  else changesUi.focusTitle();
}

// ---------------------------------------------------------------------------------------------
// 되돌리기와 커밋

const stampsOf = ({ files = [], leftOut = [] }) => new Map([...files, ...leftOut].map(file => [file.path, file.stamp ?? null]));
const pickFiles = createFilePicker({ node, button, openModal, pause: guard.restWindow, commandKey, canType: () => !touchScreen.matches });
const macWait = 'Mac에서 허용을 기다리는 중입니다';
// 짝지은 기기에서는 이 기록도 Mac이 허용해야 옵니다. 창이 열리기까지 무엇을 기다리는지 말합니다.
async function undoRecord(run, roomId = room.id) {
  const record = api(route(roomId) + '/rollback?' + new URLSearchParams({ runId: run.id }));
  if (!studioPage) return record;
  const about = '이 실행이 바꾼 파일의 목록을 보내도 되는지 Mac이 묻고 있습니다.';
  // 휴대폰에서는 변경 보기가 대화의 알림을 가립니다.
  const covered = Boolean(readingChanges);
  if (covered) changesUi.say(macWait + '. ' + about);
  else showAppToast({ state: 'idle', title: macWait, body: about, stay: true });
  return record.finally(() => (covered ? changesUi.say('') : hideAppToast()));
}
const stillIn = roomId => room?.id === roomId;
// 답을 기다리는 사이 다른 세션을 눌렀으면(아직 읽는 중이어도) 창을 띄우지 않습니다. 그 창에서 한 일은 지금 보이는 세션의 일로 읽힙니다.
function stayed() {
  const at = switched;
  return () => at === switched;
}
const lostIn = title => error => showAppToast({ kind: 'error', title, body: error.message });

// 창을 닫으면 브라우저가 초점을 창을 연 버튼으로 돌려줍니다. 창에서 한 일로 화면을 새로 그려 그 버튼이 사라졌으면
// 변경 보기에서 열었을 때(opener)는 그 제목이, 대화에서 열었을 때는 그 실행의 카드가 받습니다.
function backTo(run, action, opener) {
  return () => (opener ? changesUi.keepFocus() : run && runCards.focus(run.id, action));
}

// 되돌릴 파일을 고르게 합니다. only는 그 파일 하나만 물을 때의 경로입니다. 파일별 기록(run.undo)이 없는 호스트에서는 바뀔 파일을 보이고 실행 전체를 되돌립니다.
async function openUndo(run, opener, only) {
  const roomId = room.id;
  const here = stayed();
  const closed = backTo(run, 'undo', opener);
  if (!run.undo) return pickFiles({ ...wholeRunChoice(run.changes?.files || []), act: () => rollbackRun(run), closed });
  const record = await undoRecord(run, roomId);
  if (!here()) return;
  keepRecord(run, record);
  const choice = undoChoices(record, { committed: commitsOf(run, record), only });
  if (!choice.groups.some(group => group.files.length)) throw Error('되돌릴 파일이 남아 있지 않습니다.');
  pickFiles({ ...choice, ...(studioPage && { busy: macWait + '…' }), act: ({ files }) => restoreRunFiles(run, files, { roomId }), closed, lost: lostIn('되돌리지 못했습니다') });
}

// 되돌린 파일을 실행 결과로 다시 바꿉니다. 이름을 바꾼 파일은 두 이름을 함께 바꾸고, 한쪽이 다시 바뀌었으면 둘 다 그대로 둡니다.
async function redoRun(run) {
  const roomId = room.id;
  const undone = (await undoRecord(run, roomId)).files.filter(file => file.undone);
  const kept = new Set(undone.filter(file => file.changedSince).map(file => file.path));
  const files = undone.filter(file => ![file.path, file.renamedFrom, file.renamedTo].some(path => kept.has(path))).map(file => file.path);
  if (!files.length) throw Error('되돌린 뒤 다시 바뀐 파일이라 되돌리기를 취소할 수 없습니다.');
  return restoreRunFiles(run, files, { redo: true, roomId });
}

// 고른 파일을 실행 전으로 되돌립니다. redo면 되돌렸던 파일을 실행 결과로 다시 바꿉니다.
async function restoreRunFiles(run, files, { redo = false, roomId = room.id } = {}) {
  const reply = await api(route(roomId) + '/rollback', { runId: run.id, files, ...(redo && { redo }) });
  takeRoom(reply.room);
  if (stillIn(roomId)) {
    render();
    await fetchGitInfo(roomId);
  }
  // 앱이 쓴 내용은 새로 볼 것이 아닙니다. 지난 상태와 견주면 내용이 같아도 다시 바뀐 파일이 됩니다.
  for (const path of files) drawnFiles.get(roomId)?.delete(nameKey(path));
  recount();
}

// 실행의 기록 없이도 아는, 에이전트가 바꿨다는 기록이 없는 파일의 이름입니다. 예전 호스트는 이름 없이 몇 개인지(undo.maybeMine)만 알려 줍니다.
const unclaimed = run => (run.changes?.files || []).filter(file => file.maybeMine);
const unnamed = run => Math.max(0, (run.undo?.maybeMine || 0) - unclaimed(run).length);

// 실행이 바꾼 파일마다 커밋할 때 알아야 할 것입니다: 직접 고쳤을 수 있는지(maybeMine), 실행이 끝난 뒤 다시 바뀌었는지(later), 실행 전부터 바뀌어 있었는지(earlier), 지금 커밋하지 않은 채 남아 있는지(open).
// 되돌리기 기록(record)이 있으면 내용을 견준 결과를 씁니다. 없거나 지난 기록이면(짝지은 기기, 예전 호스트) 그 뒤의 실행이 같은 파일을 바꿨는지와 파일을 저장한 시각으로 짐작합니다.
// 짐작이 틀려도 골라 두지 않을 뿐이고, 사용자가 확인하고 고를 수 있습니다.
function ownFiles(run, record, status) {
  const known = byName(record?.files || []);
  const marked = byName(unclaimed(run));
  const earlier = new Set(run.changes?.earlier);
  const ended = Date.parse(run.endedAt);
  const saved = byName([...(status?.files || []), ...(status?.leftOut || [])]);
  const left = byName(run.changes?.files || []);
  const runs = room?.history || [];
  const next = runs.slice(runs.findIndex(({ id }) => id === run.id) + 1);
  const touched = new Set((runs.some(({ id }) => id === run.id) ? next : []).filter(item => !isElsewhere(item)).flatMap(runPaths));
  const secrets = (record?.unrecorded || []).filter(file => file.hidden).map(({ path }) => ({ path, hidden: true }));
  return [...secrets, ...runFiles(run, record?.files).filter(file => !file.undone).flatMap(file => file.paths).map(path => {
    const facts = known.get(path);
    const now = saved.get(path);
    const guess = () => touched.has(path) || now?.modified > ended + 1000 || movedOn(left.get(path)?.after, now?.after);
    // 터미널에서 실행 전으로 돌려놓은 파일(asBefore)에도 이 실행의 결과는 없습니다.
    const changed = Boolean(facts?.changedSince || facts?.asBefore);
    const later = changed || ((!facts || record.old) && guess());
    return { path, open: Boolean(now), later: Boolean(later), maybeMine: facts ? Boolean(facts.maybeMine) : Boolean(marked.get(path)), mixed: Boolean(facts?.mixed), earlier: earlier.has(path), changed, commits: facts?.commits };
  })];
}

// 커밋하지 않은 파일(status)마다 그것을 마지막으로 바꾼 이 세션의 실행을 찾습니다: [{ run, keys }].
function lastRuns(status) {
  const open = new Set([...(status?.files || []), ...(status?.leftOut || [])].map(file => nameKey(file.path)));
  const found = [];
  for (const run of (room?.history || []).toReversed()) {
    if (!open.size) break;
    if (isElsewhere(run)) continue;
    const recorded = run.undo && undoRecords.get(run.id)?.found?.files.filter(file => !file.undone).map(file => file.path) || [];
    const keys = new Set([...runPaths(run), ...recorded].map(nameKey).filter(key => open.delete(key)));
    if (keys.size) found.push({ run, keys });
  }
  return found;
}

// 되돌리기 기록 없이, 실행이 남긴 것(was)과 지금(now)의 Git 상태만 견줍니다. 실행이 지우지 않은 파일이 없거나, 지운 파일이 있거나, 새로 만든 파일이 이미 커밋돼 있으면 그 뒤에 바뀐 것입니다.
// 스테이징만 한 것은 파일을 바꾸지 않습니다.
function movedOn(was, now) {
  if (!was || !now) return false;
  const [before, after] = [was, now].map(code => ({ gone: code.includes('D') && !code.startsWith('U'), made: code === '??' || code.includes('A') }));
  return before.gone !== after.gone || before.made && !after.made;
}

// 실행 없이 볼 때의 own입니다. 어느 화면에서 커밋 창을 열어도 같은 파일을 골라 두도록 마지막으로 바꾼 실행의 기록으로 봅니다.
// 실행한 적이 없는 세션에는 견줄 기록이 없으므로 undefined입니다. 실행이 있는데 남은 것이 없으면(모두 커밋했거나 질문만 한 세션) 어느 파일도 이 세션의 것이 아닙니다.
function claimsOf(status, runs = lastRuns(status), recordFor = recordOf) {
  if (!room?.history?.length) return undefined;
  return runs.flatMap(({ run, keys }) => ownFiles(run, recordFor(run), status).filter(file => keys.has(nameKey(file.path))));
}

// 변경 보기에서 본 파일마다 그 내용이 어느 상태(stamp)의 파일이었고 어느 이름과 짝지어 있었는지(other) 적어 둡니다. 커밋 창은 지금 상태와 견주어, 보지 못한 내용이 든 파일을 골라 두지 않습니다.
// whole은 마지막 커밋 뒤의 변경을 모두 보이는 화면에서 보았다는 뜻입니다. 실행의 화면을 나중에 보았어도 파일이 그대로면 남습니다.
// 그 파일을 새 실행이 다시 바꾸면 지난 기록은 이 일과 상관이 없습니다. 그때는 지금 화면에 보이는 것만 견줍니다.
const drawnFiles = new Map();
const newestRuns = () => new Map(lastRuns(gitInfo).flatMap(({ run, keys }) => [...keys].map(key => [key, run.id])));
// stamps는 읽기 시작할 때의 상태(stampsNow)입니다. 읽는 사이에 바뀌었으면 지금 상태와 달라 보지 못한 것으로 남습니다. 커밋할 것이 없던 파일('')은 견줄 것이 없습니다.
function keepDrawn({ paths, check, same }, stamps, unseen = '') {
  // 실행의 화면은 이름만 바꾼 파일의 내용을 읽지 않으므로, 그 뒤에 바뀌었어도 보이지 못합니다. 읽은 파일은 호스트가 실행의 결과 그대로라고 한 것만 옵니다.
  if (!stamps || check && same && changesRun()) return;
  const kept = drawnFiles.get(room.id) || new Map();
  drawnFiles.set(room.id, kept);
  const runs = newestRuns();
  let differs = Boolean(check);
  paths.forEach((path, at) => {
    const key = nameKey(path);
    const last = kept.get(key);
    const [stamp, other] = [stamps[at], stamps[paths.length + at]];
    const moved = Boolean(last) && (last.stamp !== stamp || last.other !== other);
    const whole = !changesRun() || Boolean(last?.whole) && !moved;
    if (!stamp) kept.delete(key);
    else kept.set(key, { stamp, other, unseen, whole, runId: runs.get(key) || '' });
    differs ||= moved;
  });
  if (differs) recount();
}
// 커밋했거나 되돌려 변경이 없어진 파일의 기록은 지웁니다. 나중에 다시 바뀌면 새 일입니다.
function forgetDrawn() {
  if (!gitInfo?.isGit || !listsAll(gitInfo)) return;
  const kept = drawnFiles.get(room.id);
  const open = new Set([...gitInfo.files || [], ...gitInfo.leftOut || []].map(file => nameKey(file.path)));
  for (const key of kept?.keys() || []) if (!open.has(key)) kept.delete(key);
}
// 화면을 그릴 때 아는 파일마다의 상태와, 그 뒤에 같은 차례로 Git이 짝지은 다른 이름입니다. 바뀐 것이 없는 파일은 '', 상태를 알려 주지 않는 호스트에서는 undefined입니다.
function stampsNow() {
  if (!gitInfo?.stamped || !listsAll(gitInfo)) return () => undefined;
  const now = byName([...gitInfo.files, ...gitInfo.leftOut || []]);
  return paths => [...paths.map(path => now.get(path)?.stamp ?? ''), ...paths.map(path => otherName(now.get(path)))];
}
// 보이는 자리에서 다시 읽는 중인 파일(reading)은 곧 새 내용을 보이므로 수를 셀 때는 뺍니다. 커밋 창을 열 때는 그 파일도 견줍니다.
function drawnStamps({ reading = true } = {}) {
  const kept = drawnFiles.get(room?.id) || new Map();
  const runs = newestRuns();
  const visible = new Set(readingChanges ? changesUi.paths().map(nameKey) : []);
  const busy = new Set(reading ? [] : changesUi.paths({ reading: true }).map(nameKey));
  return { get(path) {
    const key = nameKey(path);
    const entry = kept.get(key);
    return entry && !busy.has(key) && (visible.has(key) || entry.runId === (runs.get(key) || '')) ? entry : undefined;
  } };
}
// 파일을 읽을 때마다 부르므로 한 번에 모아 다시 셉니다.
let recounting = false;
function recount() {
  if (recounting) return;
  recounting = true;
  queueMicrotask(() => {
    recounting = false;
    if (room) renderHistory();
  });
}

// 커밋하지 못하고 바뀐 내용을 보러 간 사이의 커밋 메시지입니다. 그 세션의 커밋 창을 다시 열면 그대로 있습니다.
const commitDrafts = new Map();

// 실행이 바꾼 파일을 미리 골라 커밋합니다. 바꾼 파일이 없는 실행(커밋만 요청한 답변)이나 실행 없이 부르면 커밋하지 않은 변경을 모두 봅니다.
// 창은 늘 방금 읽은 상태로 엽니다. 고른 파일의 상태(stamp)를 함께 보내, 창을 연 뒤에 바뀐 파일이 있으면 호스트가 커밋하지 않습니다.
async function openCommit(run, opener) {
  if (running() || sending) throw Error('실행 중입니다. 끝나면 커밋할 수 있습니다.');
  const roomId = room.id;
  const here = stayed();
  const closed = backTo(run, 'commit', opener);
  const mine = run && runPaths(run).length ? run : null;
  // 짝지은 기기에서는 이 기록을 읽는 것도 Mac이 묻습니다. 직접 고쳤을 수 있는 파일이 어느 것인지 모를 때만 읽습니다.
  const reads = item => item.undo && (!studioPage || unnamed(item) > 0 && !freshRecord(item));
  const read = async item => {
    if (!reads(item)) return;
    const record = await undoRecord(item, roomId).catch(error => {
      if (unnamed(item)) throw error;
    });
    if (record && here()) keepRecord(item, record);
  };
  const [found] = await Promise.all([api(route(roomId) + '/git-workflow'), mine && read(mine)]);
  if (!here()) return;
  if (!found.files?.length && !found.leftOut?.length) {
    await fetchGitInfo(roomId);
    throw Error('커밋할 변경이 없습니다.');
  }
  const last = mine ? [] : lastRuns(found);
  // Mac은 한 번에 하나씩만 묻습니다.
  if (studioPage) for (const item of last) await read(item.run);
  else await Promise.all(last.map(item => read(item.run)));
  if (!here()) return;
  const scope = {
    ...(mine ? { own: ownFiles(mine, heldRecord(mine), found), tasks: finishedTitles(room, mine), request: mine.request, again: commitsOf(mine).length > 0 } : { claims: claimsOf(found, last, heldRecord) }),
    earlier: (mine ? [mine] : last.map(({ run: item }) => item)).some(({ changes }) => !changes?.earlier && Number(changes?.preexisting) > 0),
  };
  const stamps = stampsOf(found);
  // 창이 말하고 있는 상태입니다. 거절되면 새로 읽은 상태로 바꾸고, 다시 누르면 그것으로 보냅니다.
  let told = found;
  const choice = commitChoices(found, { ...scope, message: commitDrafts.get(roomId), ...(found.stamped && { shown: drawnStamps() }) });
  // 보던 목록이 낡았으면 창 뒤의 화면도 새로 읽습니다.
  const shown = gitInfo?.stamped ? stampsOf(gitInfo) : stamps;
  if (shown.size !== stamps.size || [...stamps].some(([path, stamp]) => shown.get(path) !== stamp)) fetchGitInfo(roomId);
  pickFiles({ ...choice, ...(studioPage && { busy: macWait + '…' }), closed, lost: lostIn('커밋하지 못했습니다'), async act({ files, message }) {
    let reply;
    const before = told;
    try {
      reply = await api(route(roomId) + '/git-commit', {
        message, files, ...(before.stamped && { stamps: files.map(path => stampsOf(before).get(path) ?? null) }), ...(before.checksBranch && { branch: before.branch }),
      });
    } catch (error) {
      // 선택한 브랜치가 없어졌을 때는 Git이 이름을 대지 못한 것(GIT)으로 옵니다.
      if (!['STALE_RUN', 'BRANCH_CHANGED', 'GIT'].includes(error.code)) throw error;
      told = await api(route(roomId) + '/git-workflow').catch(() => null) || before;
      throw staleCommit(error, before, told, roomId, run);
    }
    commitDrafts.delete(roomId);
    takeRoom(reply.room);
    if (!stillIn(roomId)) return;
    await fetchGitInfo(roomId);
    if (studioTab === 'code') codeUi.refreshGitWorkflow();
  } });
}

// 창을 연 뒤에 파일이나 브랜치가 바뀌어 호스트가 커밋하지 않았습니다. 고른 파일만이 아니라 창에 적힌 파일을 모두 견주어, 바뀐 것을 그 줄에 적게 합니다.
function staleCommit(error, was, is, roomId, run) {
  const [before, now] = [stampsOf(was), stampsOf(is)];
  const changed = [...before].filter(([path, stamp]) => now.has(path) && now.get(path) !== stamp).map(([path]) => path);
  const gone = [...before.keys()].filter(path => !now.has(path));
  const moved = is.branch !== was.branch;
  const blocked = branchBlock(is.branch);
  if (!changed.length && !gone.length && !moved) return error;
  if (stillIn(roomId)) fetchGitInfo(roomId);
  const texts = [
    moved && (blocked ? '창을 연 뒤에 브랜치 선택이 풀렸습니다.' : `창을 연 뒤에 브랜치가 바뀌었습니다. 전에는 ${was.branch}, 지금은 ${is.branch}입니다.`),
    changed.length ? `창을 연 뒤에 파일 ${changed.length}개가 다시 바뀌어 선택에서 뺐습니다.` : gone.length > 0 && `창을 연 뒤에 파일 ${gone.length}개는 커밋할 변경이 없어져 선택에서 뺐습니다.`,
    moved && !blocked && '지금 브랜치에 커밋하려면 다시 누르세요.',
  ];
  return Object.assign(Error(texts.filter(Boolean).join(' ')), {
    changed, gone, facts: commitFacts(is), ...(moved && { lead: commitLead(is.branch), blocked, verb: count => commitText(count, blocked ? '' : is.branch) }), ...(changed.length && { look: { label: '바뀐 내용 보기', act(message) {
      if (message) commitDrafts.set(roomId, message);
      if (stillIn(roomId)) showUncommitted(changed[0], run || (readingChanges ? shownRun() : null));
    } } }),
  });
}

// 실행과 상관없이 여는 커밋 창입니다(상단 바의 Git 메뉴, 코드 탭). 어디에서 열어도 같은 파일을 골라 둡니다.
const commitAll = () => openCommit(null).catch(error => showAppToast({ kind: 'error', title: '커밋 창을 열지 못했습니다', body: error.message }));

// 답변에 붙는 한 줄입니다. 실행 카드가 같은 까닭을 말하면 두지 않고, 그러고 남는 글도 없으면 답변 자리를 비웁니다.
function renderReplyNote(item, entry, { trouble, covered, retryOpen }) {
  let note = item.querySelector('.reply-note');
  const shown = Boolean(trouble && !covered);
  item.hidden = Boolean(trouble && covered && !trouble.body && !entry.trace?.length && !entry.attachments?.length);
  if (!shown) return note?.remove();
  const key = JSON.stringify([trouble.state, trouble.title, retryOpen]);
  if (note?.dataset.key === key) return;
  const next = node('div', 'reply-note');
  next.dataset.key = key;
  // 한도는 상태와 까닭이 같은 말이라 그림과 까닭만 보입니다.
  next.append(createStateMark(trouble.state, { quiet: trouble.state === 'limited' }), node('span', 'reply-note-text', trouble.title));
  if (retryOpen) {
    const error = node('p', 'form-error');
    error.setAttribute('role', 'alert');
    next.append(button('quiet-button', '다시 시도', () => retryEntry(entry).catch(reason => { error.textContent = reason.message; })), error);
  }
  if (note) note.replaceWith(next);
  else item.querySelector('.message-body').after(next);
}

// 카드가 대신 말하는 답변인지 봅니다. 실행의 마지막 실패이거나 카드와 까닭이 같으면 되풀이하지 않습니다.
function coveredByCard(card, trouble, last) {
  return Boolean(trouble && card && card.state !== 'done' && (last || card.title === trouble.title));
}

// 답변 대기 중인 가장 최근 질문 메시지에서만 빠른 답변 후보를 보여 줍니다.
function activeQuestionId(feedTaskId) {
  if (feedTaskId || !room?.run?.awaitingReply || running()) return undefined;
  return room.messages.findLast(item => Array.isArray(item.questions) && item.questions.length)?.id;
}

// 확인할 내용입니다. 답을 기다리는 동안(open)에만 고를 답을 두고, 답한 뒤에는 질문만 글로 남깁니다.
// 결과 카드가 같은 질문을 보이면(told) 되풀이하지 않습니다.
function renderQuestions(questions, entry, open, told) {
  const list = Array.isArray(entry.questions) && !told ? entry.questions : [];
  const choices = list.map((_, index) => {
    const offered = open && Array.isArray(entry.questionOptions) ? entry.questionOptions[index] : [];
    return (Array.isArray(offered) ? offered : []).map((text, at) => ({ text, at })).filter(({ text }) => typeof text === 'string' && text);
  });
  // 질문이 하나면 누르는 것으로 답을 보냅니다. 여럿이면 답을 입력창에 모아 한 번에 보냅니다.
  const direct = open && list.length === 1 && takesNumbers();
  const key = JSON.stringify([list, choices, open, direct]);
  if (questions.dataset.list !== key) {
    questions.dataset.list = key;
    questions.hidden = !list.length;
    questions.classList.toggle('is-open', open && list.length > 0);
    const focused = questions.contains(document.activeElement) ? document.activeElement.dataset.choice : '';
    const options = node('ol');
    options.append(...list.map((text, index) => {
      const row = node('li');
      row.append(node('span', 'question-text', text));
      if (choices[index].length) row.append(answerChoices(entry, index, choices[index], direct));
      return row;
    }));
    questions.replaceChildren(node('strong', '', '확인할 내용'), options);
    if (choices.some(item => item.length)) {
      questions.append(node('p', 'question-hint', direct
        ? '답을 누르면 바로 보냅니다. 고쳐서 보내려면 연필을 누르세요.' : '후보를 누르면 입력창에 답이 채워집니다. 확인한 뒤 보내세요.'));
    }
    if (focused) questions.querySelector('[data-choice="' + CSS.escape(focused) + '"]')?.focus();
  }
  const answering = sending || running() || awaitingRun();
  for (const choice of questions.querySelectorAll('button')) choice.disabled = answering;
}

function answerChoices(entry, question, options, direct) {
  const fill = answer => fillAnswer(entry.questions[question], answer, options.map(({ text }) => text));
  const group = node('div', 'question-options');
  group.setAttribute('role', 'group');
  group.setAttribute('aria-label', '빠른 답변 후보');
  group.append(...options.map(({ text, at }) => {
    const pick = button('question-option', text, event => {
      if (!direct) return fill(text);
      // 키보드로 골랐으면 단추가 사라진 뒤에도 이어서 쓸 수 있게 입력창으로 옮깁니다.
      if (!event.detail) $('draft').focus();
      return sendByNumber({ answer: { messageId: entry.id, choices: [{ question, option: at }] } }, () => fill(text));
    });
    pick.dataset.choice = question + ':' + at;
    if (!direct) return pick;
    const edit = button('question-edit', undefined, () => fill(text));
    edit.title = '고쳐서 보내기';
    edit.setAttribute('aria-label', `‘${text}’ 고쳐서 보내기`);
    edit.append(svgIcon('pencil'));
    const choice = node('span', 'question-choice');
    choice.append(pick, edit);
    return choice;
  }));
  return group;
}

// 단추로 보내는 답과 지시는 메시지의 번호만 댑니다. 내용은 호스트가 자기 기록에서 찾아 쓰므로, 에이전트가 쓴 글이 사용자의 말로 나가지 않습니다.
// 번호를 모르는 호스트는 빈 요청으로 보고 거절합니다(400). 그때부터는 글을 입력창에 채워 사용자가 확인하고 보내게 합니다.
let numbersRefused = false;
const takesNumbers = () => !numbersRefused && Boolean(room?.run?.outcome);
async function sendByNumber(content, fill) {
  if (!room || sending || running() || awaitingRun()) return;
  const roomId = room.id;
  let refused = false;
  sending = true;
  composerError = '';
  render();
  try {
    const { runId } = await api(route(roomId) + '/message', content);
    noteAccepted(roomId, runId);
  } catch (error) {
    refused = error.status === 400;
    numbersRefused ||= refused;
    if (!refused && room?.id === roomId) composerError = error.message;
  } finally {
    sending = false;
    render();
  }
  if (refused && room?.id === roomId) fill();
}

// 실행 중에 보낸 추가 지시가 어디까지 갔는지와, 아무도 받지 못했으면 다시 보낼 수 있는지입니다.
function deliveryOf(note) {
  const delivery = noteDelivery(note, room);
  const missed = delivery.state === 'missed';
  return {
    text: ['추가 지시', deliveryText(delivery, id => people[id]?.name)].filter(Boolean).join(' · '), missed,
    again: missed && note.runId === room.run?.id && !sending && !running() && !awaitingRun(),
  };
}

function renderDelivery(item, note, { text, missed, again }) {
  const slot = item.querySelector('.message-delivery');
  slot.classList.toggle('is-missed', missed);
  slot.replaceChildren(node('span', '', text));
  if (again) slot.append(button('quiet-button', '다시 보내기', () => sendByNumber({ resend: { messageId: note.id } }, () => draftRequest(note.text))));
}

function fillAnswer(question, answer, options) {
  if (!room || running() || sending) return;
  if (composerTaskId) selectTarget('');
  const input = $('draft');
  const { text, end } = draftAnswer(input.value, question, answer, options);
  input.value = text;
  keepDraft(draftScope(room.id, composerTaskId), text);
  fitDraft(input);
  clearContinuation();
  togglePanel(null);
  input.focus();
  input.setSelectionRange(end, end);
}

// 멈춘 답변부터 이어서 진행합니다. 끝낸 단계는 다시 하지 않습니다.
let entryRetrying = false;
async function retryEntry(entry) {
  if (!room || entryRetrying || running() || sending || awaitingRun()) return;
  const roomId = room.id;
  entryRetrying = true;
  try {
    const { runId } = entry.taskId ? await api(route(roomId) + '/retry-task', { taskId: entry.taskId })
      : await api(route(roomId) + '/retry-message', { messageId: entry.id, ...planTasksNow() });
    noteAccepted(roomId, runId);
  } finally {
    entryRetrying = false;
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

// 메시지로 이동합니다. 접힌 참여자 의견 묶음 안에 있으면 먼저 펼칩니다(펼친 상태는 이 화면에서 유지합니다). focus가 false면 초점은 그대로 둡니다.
function revealMessage(container, id, focus = true) {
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
  if (focus) item.focus({ preventScroll: true });
  item.scrollIntoView({ block: 'start', inline: 'nearest' });
  return item;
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
// 쓰는 중인 답의 상태입니다. 무엇을 하는 중인지는 입력창 위 표시줄이 말하므로 여기에는 같은 상태 말만 둡니다.
function liveReplyState(entry) {
  if (!entry.pending || !running()) return null;
  const asking = room.run.mcpPermissions?.some(item => item.agent === entry.author && (!item.taskId || item.taskId === entry.taskId));
  if (asking) return { key: 'approval' };
  return { key: runStateKey(room.run), text: isUnreadableYet(entry) ? '답을 쓰는 중' : undefined };
}

function renderMessageContent(item, entry, body) {
  const badge = item.querySelector('.message-activity');
  const live = liveReplyState(entry);
  // 작업의 답에는 몇 번째 작업인지와, 끝났으면 상태와 걸린 시간을 남깁니다.
  const result = entry.taskId ? taskResultBadge(entry) : null;
  const state = live || (result && !entry.pending ? { key: result.state, text: result.badge } : null);
  badge.hidden = !state;
  if (state) showState(badge, state.key, { text: state.text });
  item.classList.toggle('is-live', Boolean(live));
  const taskOrder = item.querySelector('.message-task-order');
  if (taskOrder) {
    statusText(taskOrder, result?.order || '');
    taskOrder.hidden = !result?.order;
  }
  // 실패한 응답은 받은 내용만 본문에 두고, 까닭은 실행 카드(또는 답변 아래 한 줄)에 한 번만 적습니다.
  const trouble = replyTrouble(entry, entry.failure && endedRun(entry.runId));
  const text = trouble ? trouble.body : isUnreadableYet(entry) ? '' : entry.text || '';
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
  const agentPlan = entry.agentPlan || (entry.pending && taskById(entry.taskId)?.agentPlan);
  if (agentPlan) renderAgentPlan(body, agentPlan);
  body.classList.toggle('error', Boolean(entry.error) && !trouble);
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
      if (summary) statusText(summary, `한 일 ${traceListData.length}개`);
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
  return trouble;
}

function renderOpinionPreview(previewEl, entries, unit) {
  const preview = opinionPreview(entries, unit, author => people[author]?.name);
  statusText(previewEl, preview);
  previewEl.hidden = !preview;
}

// room 이벤트는 새 객체를 주고, room-delta만 기존 메시지의 글·기록과 진행 상태를 바꿉니다.
// 화면별로 쓰는 중인 답변과 해당 의견 묶음만 기억합니다. 이전 방의 기록을 붙들지 않습니다.
const liveFeeds = new WeakMap();
// 대화의 끝을 보고 있으면 새 글을 따라갑니다. 검색이나 요청 목록에서 연 메시지(foundMessage)는 끝이 가까워도 그 자리에 두고, 사용자가 굴리거나 다른 곳을 고르면 다시 따라갑니다.
// 읽지 않은 결과를 연 자리(unread)는 초점이 입력창에 있으므로 굴릴 때까지 지킵니다.
let foundMessage;
function followsEnd(scroll) {
  if (foundMessage && (foundMessage.unread || foundMessage.item === document.activeElement) && foundMessage.top === scroll.scrollTop) return false;
  return nearEnd(scroll);
}
const nearEnd = scroll => scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 80;
// 읽지 않은 결과의 요청이 길어 답이 한 줄도 보이지 않으면 답부터 보입니다. 어느 요청인지는 요청 막대가 말합니다.
// 끝까지 보이는 자리는 지킬 것이 없으므로 이어서 온 글을 따라갑니다.
function holdMessage(id, unread = false) {
  const scroll = $('scroll');
  let item = revealMessage($('messages'), id, !unread);
  if (item && unread) {
    let next = item.nextElementSibling;
    if (next?.matches('.day-divider')) next = next.nextElementSibling;
    if (next && !onScreen(next, 48)) {
      item = next;
      item.tabIndex = -1;
      item.scrollIntoView({ block: 'start', inline: 'nearest' });
    }
  }
  foundMessage = item && !(unread && nearEnd(scroll)) ? { item, unread, top: scroll.scrollTop } : undefined;
}
function patchLiveFeed(element, scroll, taskId) {
  const feed = liveFeeds.get(room)?.get(element);
  if (!feed || feed.taskId !== taskId || !running()) return false;
  if (feed.pending.some(({ item, entry }) => !entry.pending || !element.contains(item))) return false;
  const tail = followsEnd(scroll);
  for (const { item, entry, body } of feed.pending) renderMessageContent(item, entry, body);
  for (const { previewEl, unit } of feed.previews) renderOpinionPreview(previewEl, feed.entries, unit);
  if (tail) scroll.scrollTop = scroll.scrollHeight;
  return true;
}

// 방 전체를 다시 받아도 끝난 일반 메시지는 본문과 표시 조건이 같으면 DOM을 건드리지 않습니다.
// 본문은 긴 문자열을 복제하지 않고 비교합니다. 실행·권한·작업·Git 상태에 따라 달라지는 행은 매번 확인합니다.
const renderedMessages = new WeakMap();
function settledMessageKey(entry, latest, showMeta, delivery) {
  if (entry.author === 'system' || entry.pending || entry.taskId || entry.failure || heldReply(entry)
      || entry.quorum || entry.questions?.length || entry.reviewedBy?.length || entry.attachments?.length || entry.agentPlan) return;
  const liveImages = entry.runId && room.run?.id === entry.runId && running();
  return JSON.stringify([latest, showMeta, entry.model, entry.error, entry.trace, liveImages, delivery]);
}

function renderFeed(element, entries, scroll, force = false, latestId, showDates = false, feedTaskId, cards = new Map()) {
  const tail = force || followsEnd(scroll);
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
  // 작업 대화(feedTaskId)는 접지 않습니다. 이미 제자리에 있는 요소는 옮기지 않습니다.
  const layout = feedTaskId
    ? { units: entries.map((_, index) => ({ kind: 'entry', index })) }
    : opinionGroups(entries, running() ? { activeRunId: room?.run?.id, activeLineageId: room?.run?.lineageId } : {});
  // 공용 채팅에서 이미 다시 시도한 실패는 '이전 시도 N건 실패' 한 줄로 접습니다(의견 묶음에 든 메시지는 그대로 둡니다).
  const retry = feedTaskId ? null : retryGroups(entries, { skip: layout.groupOf });
  const units = feedTaskId ? layout.units : withRetryGroups(layout.units, retry);
  // 도구 이름·모델 칩은 그 에이전트의 바로 앞 메시지와 달라졌을 때만 보입니다. 접는 묶음에 든 메시지는 묶음 밖의 앞 메시지로 세지 않습니다.
  const grouped = new Set([...(layout.groupOf?.keys() || []), ...(retry?.groupOf.keys() || [])]);
  const metaShown = headMeta(entries, { grouped });
  // 실행마다 마지막 실패의 자리입니다. 그 까닭은 실행 카드가 말합니다.
  const lastTrouble = new Map();
  entries.forEach((entry, index) => { if (entry.failure || heldReply(entry)) lastTrouble.set(entry.runId, index); });
  // 바로 위에 의견 묶음이 붙은 결론입니다. 묶음 줄에 이름이 나오므로 결론 아래 '의견을 보탠 에이전트' 줄은 숨깁니다.
  const groupedConclusions = new Set(layout.units.filter(unit => unit.kind === 'group' && unit.conclusion >= 0).map(unit => unit.conclusion));
  const fillMessage = (entry, entryIndex) => {
    keep.add(entry.id);
    let item = cached.get(entry.id);
    const previous = renderedMessages.get(item);
    // 같은 ID라도 다른 세션·작업의 버튼과 링크를 물려받지 않습니다.
    const frame = JSON.stringify([room.id, feedTaskId, showDates, entry.author, entry.taskId, entry.at,
      entry.runId, entry.coordinator, entry.steering, entry.computerUse]);
    if (item && previous?.frame !== frame) {
      item.remove();
      item = null;
    }
    if (!item) {
      item = messageNode(entry, showDates, feedTaskId);
      item.dataset.id = entry.id;
    }
    items[entryIndex] = item;
    const latest = entry.id === latestId;
    const showMeta = metaShown[entryIndex];
    const delivery = entry.steering ? deliveryOf(entry) : null;
    const key = settledMessageKey(entry, latest, showMeta, delivery);
    if (key && previous?.frame === frame && previous.key === key && previous.text === entry.text) return;
    renderedMessages.set(item, { frame, key, text: entry.text });
    const body = item.querySelector('.message-body');
    if (!body) return;
    if (delivery) renderDelivery(item, entry, delivery);
    let label = item.querySelector('.message-latest');
    if (latest && !label) {
      label = node('span', 'message-latest', '마지막 메시지');
      item.querySelector('.message-head').append(label);
    } else if (!latest) label?.remove();
    item.classList.toggle('latest-message', latest);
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
    const trouble = renderMessageContent(item, entry, body);
    if (entry.pending) pending.push({ item, entry, body });
    renderReplyNote(item, entry, {
      trouble, covered: coveredByCard(cards.get(entry.runId), trouble, lastTrouble.get(entry.runId) === entryIndex),
      retryOpen: !feedTaskId && !answering && canRetryEntry(entry, entryIndex, lastUserIndex),
    });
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
      statusText(reviewers, showReviewers ? '의견을 보탠 에이전트 · ' + names.join(', ') : '');
    }
    const questions = messagePart(item, 'div', 'message-questions', entry.questions?.length);
    if (questions) renderQuestions(questions, entry, entry.id === questionTarget, cards.get(entry.runId)?.ask === entry.questions);
  };
  entries.forEach((entry, index) => draw('대화', () => fillMessage(entry, index)));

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
  const places = cardPlaces(entries, units, [...cards.keys()]);
  const keepCards = new Set();
  const placeCards = unitIndex => {
    for (const runId of places.get(unitIndex) || []) {
      const card = runCards.render(cards.get(runId));
      keepCards.add(card);
      previous = place(element, card, previous);
    }
  };
  const placeUnit = (unit, unitIndex) => {
    if (unit.kind === 'entry') {
      previous = placeDivider(element, entries[unit.index], previous);
      previous = place(element, items[unit.index], previous);
      return;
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
      return;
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
  };
  units.forEach((unit, unitIndex) => {
    placeUnit(unit, unitIndex);
    placeCards(unitIndex);
  });
  for (const card of element.querySelectorAll(':scope > .run-card')) {
    if (!keepCards.has(card)) card.remove();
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
  if (hostUnknown()) return '확인할 수 없음';
  const link = byId(links, id);
  if (!link) return checking ? '확인 중' : '확인 실패';
  if (link.late) return link.loggedIn === true ? '연결됨' : checking ? '확인 중' : t(lateCheck.gaveUp() ? 'account.lateUnchecked' : 'account.late');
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
      const ok = !link || link.late || (link.installed && link.loggedIn !== false);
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
    const label = !link || link.late ? '' : !link.installed ? '미설치' : link.loggedIn === false ? '로그인 필요' : link.connectionIssue ? '확인 필요' : '';
    tag.hidden = !label;
    statusText(tag, label);
  }
  const id = coordSelect.value;
  const link = byId(links, id);
  const needsSetup = link && !link.late && (!link.installed || link.loggedIn !== true || link.connectionIssue);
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
    { id: 'claude-opus-5-6', label: 'Opus 5.6' },
    { id: 'claude-sonnet-5-6', label: 'Sonnet 5.6' },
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
  const watched = isRunning && !hostUnknown();
  const states = agentIds.map(id => {
    const state = watched ? activityFor(id)?.label : '';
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
    return [link?.availableModels, link?.defaultModel, link?.defaultEffort, link?.capabilities?.effortLevels, link?.update];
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
      const activeWork = activeMember && watched && !inactive && state !== '차례 대기' && state !== '응답 완료';
      const label = node('span', 'member-state' + (inactive ? ' inactive' : activeWork ? ' active' : ''));
      label.append(node('span', 'state-dot'), document.createTextNode(state));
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
        const update = renderModelUpdate(id, byId(links, id), showUsage);
        if (update) moreBody.append(update);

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
    const title = unquoted(tasks[0].request || tasks[0].title).replace(/\s+/gu, ' ').slice(0, 65);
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

// 지금 실행의 작업 목록을 엽니다. 계획으로 나눈 실행이면 그 계획만 골라 보입니다.
function showRunTasks() {
  planScope = room?.run?.workflowId || '';
  taskFilter = 'all';
  splitTaskId = '';
  setStudioTab('tasks');
  setInspectorOpen(true);
  renderSplitTask();
  renderTasks();
  $('studio-pane-tasks').scrollTop = 0;
  (planScope ? planPicker : $('tasks').querySelector('button'))?.focus({ preventScroll: true });
}

const planDetail = node('section', 'workflow-detail');
const planFocus = button('workflow-focus', '', () => openTaskSplit(planFocus.dataset.taskId));
const planNote = node('p', 'workflow-note');
const planResume = button('secondary workflow-resume', '남은 작업 이어서 진행', () => {
  if (planResume.dataset.workflowId !== planScope) return;
  retryActiveTask(planResume.dataset.taskId, planError);
});
const planError = node('p', 'form-error');
planError.setAttribute('role', 'alert');
planDetail.append(planFocus, planNote, planResume, planError);
$('execution-progress').append(planDetail);

// 계획 상자의 상태입니다. 작업이 모두 끝나도 검토에서 멈출 수 있어, 지금 실행의 계획이면 작업이 아니라 실행의 상태를 적습니다.
function planStateKey(plan) {
  if (!plan || room.run?.workflowId === planScope) return runStateKey(room.run);
  if (plan.done === plan.total) return 'done';
  return mostUrgent(plan.issues.map(({ task }) => taskStateKey(task.status))) || (plan.issues.length ? 'stopped' : 'queued');
}

function renderPlanDetail(plan) {
  const step = plan?.focus;
  planDetail.hidden = !step;
  if (!step) return;
  const { task, number } = step;
  const word = stepWaits[step.state] || taskStates[task.status];
  // 바로 위 상자 머리에 적은 상태와 같으면 되풀이하지 않습니다.
  const text = [word !== stateInfo(planStateKey(plan)).word && word, '작업 ' + number, task.title].filter(Boolean).join(' · ');
  statusText(planFocus, text + ' ›');
  planFocus.title = text + ' 대화 보기';
  if (planFocus.dataset.taskId !== task.id) planError.textContent = '';
  planFocus.dataset.taskId = task.id;
  const notes = [];
  if (plan.executing.length > 1) notes.push('병렬 실행 ' + plan.executing.length + '개');
  if (plan.issues.length && (plan.current || plan.issues.length > 1)) notes.push('확인 필요 ' + plan.issues.length + '개');
  if (plan.waiting) notes.push('앞 작업을 기다리는 작업 ' + plan.waiting + '개');
  if (step.attention && task.status === 'blocked') notes.push(blockedReasonLine(task));
  planNote.hidden = !notes.length;
  statusText(planNote, notes.join(' · '));
  planResume.dataset.workflowId = task.workflowId;
  planResume.dataset.taskId = task.id;
  planResume.hidden = plan.steps.some(item => item.task.pendingIntegration && item.task.worktree) || running() || !retryable.has(task.status) || !room.demo && !room.workspace || canEnableRetry(task);
  planResume.disabled = taskRetrying || startedTasks.has(task.id) || sending || awaitingRun() || Boolean(enablingTaskId);
}

const handoffPanel = node('details', 'workflow-handoff');
handoffPanel.append(node('summary', '', '인수인계 기록'), node('ul'));
const runReview = node('div', 'review-progress');
$('execution-progress').after(runReview, handoffPanel);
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
    item.remaining.length && '남은 작업 · ' + item.remaining.join(', '),
    item.check && '테스트 · ' + projectCheckLabel(item.check),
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
    const panel = section(recovery.restoredAt ? '작업의 변경을 되돌렸습니다' : '중단된 작업 이어가기', [
      '끝낸 작업 ' + recovery.completed.length + '개는 그대로 둡니다 · ' + recovery.title,
      ...(recovery.interrupted ? ['앱이 종료되어 작업이 멈췄습니다. 지금 파일을 확인한 뒤 남은 작업부터 이어서 진행하세요.'] : []),
      ...files,
    ], true);
    if (files.length && !recovery.restoredAt) {
      const roomId = room.id;
      const error = node('p', 'form-error');
      const restore = button('secondary', '이 작업의 변경만 되돌리기', async () => {
        if (!window.confirm('다음 파일을 이 작업을 시작하기 전 내용으로 되돌릴까요? 새로 만든 파일은 삭제됩니다.\n\n' + files.join('\n'))) return;
        restore.disabled = true;
        try {
          const data = await api(route(roomId) + '/restore-step', {runId:run.id, taskId:recovery.taskId, confirm:true});
          if (takeRoom(data)) render();
        } catch (e) { error.textContent = e.message; }
        finally { restore.disabled = false; }
      });
      panel.append(restore,error);
    }
  }
  if (run?.quality) section(run.quality.ok ? '결과물 확인 완료' : '결과물 확인 필요',
    run.quality.files.map(f => f.path + ' · ' + (f.error || quantity.format(f.bytes) + ' bytes · SHA-256 ' + f.sha256.slice(0,12))), !run.quality.ok);
  if (run?.routing) section('에이전트 배정 근거', Object.entries(run.routing).flatMap(([phase, rows]) =>
    rows.map(r => [phase === 'verify' ? '검토' : '구현', people[r.agent]?.name, r.score + '점',
      r.count ? '성공 ' + r.successes + '/' + r.count : '이력 없음', r.ms != null && '중앙값 ' + elapsedLabel(r.ms),
      r.tokens != null && quantity.format(r.tokens) + ' 토큰', r.remaining != null && '잔여 ' + formatRemaining(r.remaining, quantity)].filter(Boolean).join(' · '))));
  const labels = {decision:'결정', failure:'문제', result:'결과'};
  section('프로젝트 장기 기록 · ' + journal.length, journal.map(row =>
    [runDateSeconds(row.at), labels[row.kind], row.title, renamed(row.detail), row.count > 1 && row.count + '회'].filter(Boolean).join(' · ')));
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
  statusText($('tasks-empty'), tasks.length && !filtered.length ? '선택한 필터에 맞는 작업이 없습니다.' : '작업을 시작하면 맡은 에이전트와 진행 상태를 여기에 표시합니다.');

  const workflowId = planScope || room?.run?.workflowId;
  const showRun = !room?.run?.workflowId && running() && (!['discuss', 'auto'].includes(room.run.mode) || room.run.taskIds?.length);
  $('execution-progress').hidden = !plan && !showRun;
  renderPlanDetail(plan);
  // 검토 요구사항 수는 진행 중에만 여기에 두고, 끝난 뒤에는 실행 기록의 상세가 보입니다.
  renderReviewProgress(runReview, running() && (!plan || room.run.workflowId === planScope) ? room.run : null);
  if (plan || showRun) {
    const ids = plan ? tasks.map(task => task.id) : room.run.taskIds || [];
    const done = plan ? plan.done : tasks.filter(task => ids.includes(task.id) && task.status === 'done').length;
    const state = planStateKey(plan);
    showState($('execution-stage'), state, state === 'running' ? { text: runStageText(room.run) } : {});
    $('execution-count').textContent = ids.length ? doneText(done, ids.length) : '';
    const bar = $('execution-bar');
    bar.hidden = !ids.length;
    if (ids.length) {
      bar.max = ids.length;
      bar.value = done;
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
    const mark = node('span', 'task-mark');
    mark.setAttribute('aria-hidden', 'true');
    mark.append(createStatusIcon(taskStateKey(step?.state || task.status), 14));
    // 작업 카드(T1): 제목, [담당 · 상태 · 모델 · 마지막 시각] 한 줄, 마지막 메시지 한 줄입니다. 카드 전체를 누르면 작업 대화가 열립니다.
    const info = node('span', 'task-info');
    // 메타는 [담당 · 상태 · 모델] 줄과 시각 줄입니다. 좁은 작업대에서 가운데가 말줄임으로 잘리지 않게 시각을 다음 줄로 내립니다.
    const metaText = step
      ? [assignedName(task), stepWaits[step.state] || taskStates[task.status],
        task.phase === 'verify' && '검토', task.recoveries > 0 && '자동 재연결 ' + task.recoveries + '회', task.attempts > 1 && task.attempts + '회 실행', modelText(task.model)].filter(Boolean).join(' · ')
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
          actions.append(node('span', 'task-reason', '먼저 끝나야 할 작업을 찾지 못했습니다.'));
          continue;
        }
        const link = button('workflow-deps', '↳ 작업 ' + dep.number + ' · ' + dep.task.title, () => openTaskSplit(dep.task.id));
        link.title = '먼저 끝나야 할 작업 보기 · ' + dep.task.title;
        actions.append(link);
      }
    } else actions.append(followup);
    li.append(row, actions);
    return li;
  }));
  if (focused) list.querySelector('.' + focused.role + '[data-task-id="' + CSS.escape(focused.id) + '"]')?.focus({ preventScroll: true });
}

// 요청한 에이전트가 이번 실행에서 마지막으로 한 일입니다. 무엇을 하다가 묻는지 보여 줍니다.
// 단계 이름만 있으면 대화에 보이는 것과 같아 판단에 도움이 되지 않으므로 비워 둡니다.
function approvalTraceHistory(request, task) {
  const entry = [...room.messages, ...(task?.messages || [])].findLast(item => item.trace?.length && item.author === request.agent
    && (!item.runId || item.runId === room.run.id) && (!request.taskId || !item.taskId || item.taskId === request.taskId));
  return entry?.trace.some(step => step.detail) ? entry.trace.slice(-4) : [];
}

const commandKinds = { shell: '명령 실행', daemon: '백그라운드 서버 실행' };
const onceHints = {
  'local-command': '이 명령은 이번만 허용할 수 있습니다.',
  'cwd-other': '프로젝트 폴더가 아닌 곳에서 실행하는 명령이라 이번만 허용할 수 있습니다.',
  'cwd-unknown': '실행 폴더를 확인하지 못해 이번만 허용할 수 있습니다.',
  outside: '프로젝트 폴더 밖을 가리키는 경로가 있어 이번만 허용할 수 있습니다.',
  // 전체 권한을 켠 세션에서도 묻는 까닭입니다. 계속 허용할 수 없습니다.
  'removal-unclear': '파일을 지우거나 옮기는 명령인데 대상 위치가 확실하지 않아 전체 권한에서도 매번 묻습니다.',
  'removal-outside': '프로젝트 밖의 파일을 지우거나 옮기는 명령이라 전체 권한에서도 매번 묻습니다.',
  'removal-whole': '프로젝트 전체나 Git 기록을 지우거나 옮길 수 있는 명령이라 전체 권한에서도 매번 묻습니다.',
};

function requestTitle(request, agent) {
  const { kind, capability } = request;
  if (capability === 'userAction') return '직접 하실 일이 있습니다';
  if (accessOf(request)?.some(takesInput)) return `${withGa(agent)} 실행 중인 프로그램에 입력하려고 합니다`;
  const asked = capability ? permissionLabel(capability) || '추가 권한' : kind === 'computer' ? '앱 사용' : commandKinds[kind] || '도구 실행';
  return `${withGa(agent)} ${asked}을 요청했습니다`;
}

// 무엇을 어디까지 허용하는지 적습니다. 명령은 잘라 보이지 않습니다.
function requestDetails(request) {
  const line = (text, className = 'field-hint') => node('p', className, text);
  const until = dayTime(request.expiresAt);
  return [
    ...(request.again ? [line('지난번에 답을 받지 못한 요청을 다시 묻습니다.')] : []),
    ...requestScope(request, line),
    ...(until ? [line(until + '까지 답이 없으면 실행을 멈춥니다.')] : []),
  ];
}

// ‘이번 실행만 허용’을 누르면 검토가 실행할 수 있는 검사입니다. 허용하는 것을 모두 보이려고 명령마다 한 줄씩 둡니다.
function requestChecks({ checks }, line) {
  if (!Array.isArray(checks)) return [];
  const once = '‘이번 실행만 허용’을 누르면 검토에서는 ';
  const { length } = checks;
  return [line(once + (length ? `아래 검사${length > 1 ? ` ${length}개` : ''}만 실행합니다.` : '테스트를 실행하지 않습니다.')), ...checks.map(command => node('code', 'mcp-tool-name mcp-command', command))];
}

// 명령에만 여는 접근과 입력을 받는 프로그램입니다. 명령을 쓴 에이전트가 흉내 낼 수 없게, 서버가 따로 보낸 값을 명령 밖에 적습니다.
// 모르는 종류나 읽지 못한 항목도 빼지 않고 알립니다. 빼면 무엇을 여는지 모른 채 허용하게 됩니다.
// tool은 접근과 명령을 한 글로 적은 것입니다. 나누어 보내지 않는 호스트와 예전 요청에서는(null) 그대로 보입니다.
function accessOf({ access, command }) {
  if (typeof command !== 'string' || !command || access == null) return null;
  const entries = Array.isArray(access) ? access : [null];
  return entries.length ? entries : null;
}
const placeWords = { read: '읽기', write: '쓰기' };
const hasText = entry => typeof entry?.text === 'string' && entry.text.trim() !== '';
const takesInput = entry => entry?.kind === 'input' && hasText(entry);
function accessItem(entry) {
  const place = hasText(entry) ? [node('code', '', entry.text)] : [];
  const item = node('dd');
  if (takesInput(entry)) item.append(...place);
  else if (entry?.kind === 'network') item.append('네트워크 사용', ...place);
  else if (place.length && Object.hasOwn(placeWords, entry.kind)) item.append(node('span', '', placeWords[entry.kind]), ...place);
  else item.append(createStateMark('approval', { text: '표시할 수 없는 접근이 있습니다. 확실하지 않으면 거절하세요.' }), ...place);
  return item;
}
function accessList(entries) {
  const list = node('dl', 'mcp-access');
  for (const [label, items] of [['이 명령에만 허용', entries.filter(entry => !takesInput(entry))], ['입력을 받는 프로그램', entries.filter(takesInput)]]) {
    if (!items.length) continue;
    const title = node('dt', '', label);
    if (items.length > 1) title.append(node('span', 'mcp-access-count', ` · ${items.length}개`));
    list.append(title, ...items.map(accessItem));
  }
  return list;
}

function requestScope(request, line) {
  if (request.capability) {
    const why = line(request.why || '', 'mcp-permission-why');
    return [why, ...(request.capability === 'userAction' ? [line('마친 뒤 ‘완료하고 계속’을 누르면 이어서 진행합니다.')] : requestChecks(request, line))];
  }
  if (request.kind === 'computer') return [node('code', 'mcp-tool-name', request.tool)];
  if (!commandKinds[request.kind]) return [node('code', 'mcp-tool-name', request.server + ' / ' + request.tool)];
  const opens = accessOf(request);
  const parts = [...(opens ? [accessList(opens)] : []), node('code', 'mcp-tool-name mcp-command', opens ? request.command : request.tool)];
  if (request.onceReason === 'cwd-other' || (/^removal-/u.test(request.onceReason) && request.runDir)) parts.push(line('실행 폴더(프로젝트 폴더 아님): ' + (request.runDir || ''), 'mcp-permission-why'));
  if (request.onceReason === 'cwd-unknown') parts.push(line('실행 폴더를 확인하지 못했습니다' + (request.runDir ? ': ' + request.runDir : '.'), 'mcp-permission-why'));
  return [...parts, line(request.rememberable === true ? '‘계속 허용’은 똑같은 명령에만 적용됩니다.'
    : request.commandUnknown === true ? '실행할 명령을 확인하지 못해 이번만 허용할 수 있습니다.'
      : request.onceReason === 'local-command' && opens?.some(takesInput) ? '이 입력은 이번만 허용할 수 있습니다.'
        : onceHints[request.onceReason] || '여러 명령을 이은 명령이라 이번만 허용할 수 있습니다.')];
}

// 마지막 선택이 기본 동작입니다. 서버가 도구를 확실히 구분한 요청에만 계속 허용을 보이고, 앱 사용과 이름 없는 도구는 이번만 허용합니다.
function requestChoices(request, agent) {
  const { capability } = request;
  if (capability === 'userAction') return [{ label: '건너뛰기' }, { label: '완료하고 계속', allow: true }];
  const lasting = capability ? `세션 설정에서 ${permissionLabel(capability) || '이 권한'}을 켭니다. 같은 곳에서 다시 끌 수 있습니다.`
    : `앱을 다시 시작할 때까지 이 세션에서 ${agent}의 ${commandKinds[request.kind] ? '똑같은 명령' : '같은 도구 실행'}을 묻지 않습니다.`;
  const rememberable = capability || (request.rememberable === true && request.kind !== 'computer');
  return [
    { label: '거절' },
    ...(rememberable ? [{ label: '이 세션에서 계속 허용', allow: true, remember: true, title: lasting }] : []),
    { label: capability ? '이번 실행만 허용' : '이번만 허용', allow: true },
  ];
}

function requestHistory(history) {
  const box = node('details', 'mcp-permission-history');
  const list = node('ul', 'trace-list');
  list.append(...history.map(step => {
    const item = node('li', 'trace-item');
    item.append(node('span', 'trace-label', step.label || '단계'));
    if (step.detail) item.append(node('span', 'trace-detail', step.detail));
    return item;
  }));
  box.append(node('summary', 'disclosure', `직전에 한 일 ${history.length}개`), list);
  return box;
}

// 어느 작업의 요청인지는 아래 표시줄이나 작업 패널이 말하므로, 요청이 여럿일 때만(named) 카드에 적습니다.
function requestCard(request, named, area) {
  const roomId = room.id;
  const agent = people[request.agent]?.name || '에이전트';
  const task = taskById(request.taskId);
  const history = approvalTraceHistory(request, task);
  const card = node('div', 'mcp-permission');
  const info = node('div', 'mcp-permission-info');
  const title = node('p', 'mcp-permission-title');
  title.append(createStateMark('approval', { size: 16, quiet: true }), node('strong', '', requestTitle(request, agent)));
  const error = node('p', 'form-error');
  error.setAttribute('role', 'alert');
  info.append(title, ...requestDetails(request));
  if (task && named) info.append(node('p', 'field-hint', '작업: ' + task.title));
  if (history.length) info.append(requestHistory(history));
  info.append(error);

  const actions = node('div', 'mcp-permission-actions');
  // 보내는 동안 꺼 버리면(disabled) 초점이 사라져, 실패했을 때 누르던 자리로 돌아올 수 없습니다.
  async function decide({ allow = false, remember = false }) {
    if (actions.firstElementChild.getAttribute('aria-disabled') === 'true') return restOfAnswers.again(area);
    for (const control of actions.children) control.setAttribute('aria-disabled', 'true');
    error.textContent = '';
    try {
      await api(route(roomId) + '/mcp-permission', { id: request.id, allow, ...(remember && { remember }) });
      if (room?.id === roomId && stream?.readyState !== EventSource.OPEN && takeRoom(await api(route(roomId)))) render();
    } catch (failure) {
      error.textContent = failure.message;
      for (const control of actions.children) control.removeAttribute('aria-disabled');
    }
  }
  const choices = requestChoices(request, agent);
  actions.append(...choices.map(choice => {
    const item = button(choice === choices.at(-1) ? 'primary' : 'secondary', choice.label, () => decide(choice));
    if (choice.title) item.title = choice.title;
    return item;
  }));
  if (restOfAnswers.left(area)) {
    for (const control of actions.children) control.setAttribute('aria-disabled', 'true');
    // 앞 카드를 누른 자리에서 이어진 누름은 press-guard.js가 버려 버튼까지 오지 않으므로, 누르기 시작할 때 봅니다.
    actions.addEventListener('pointerdown', () => restOfAnswers.again(area));
    (function wake() {
      const left = restOfAnswers.left(area);
      if (left) setTimeout(wake, left);
      else for (const control of actions.children) control.removeAttribute('aria-disabled');
    })();
  }
  card.append(info, actions);
  return card;
}

const restOfAnswers = answerRest();

// 실행이 멈춰 답을 기다리는 요청입니다. 입력창 바로 위에 답할 때까지 남습니다.
function renderMcpPermissions(container, taskId) {
  const area = $(container);
  const requests = running() ? (room.run.mcpPermissions || []).filter(request => !taskId || request.taskId === taskId) : [];
  area.hidden = requests.length === 0;
  const signature = JSON.stringify(requests.map(request => [request.id, request.checks, request.access, request.command, approvalTraceHistory(request, taskById(request.taskId)).length]));
  if (area.dataset.signature === signature) return;
  area.dataset.signature = signature;
  restOfAnswers.ask(area, requests);
  area.replaceChildren(...requests.map(request => requestCard(request, !taskId && requests.length > 1, area)));
}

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
    const agent = people[item.agent]?.name || '에이전트';
    info.append(node('span', 'mcp-allowed-agent', agent), node('code', 'mcp-tool-name', allowedToolLabel(item)));
    const key = JSON.stringify([item.agent, item.server, item.tool]);
    const release = button('member-reset', '허용 해제', async () => {
      release.disabled = true;
      $('mcp-allowed-error').textContent = '';
      try {
        const updated = await api(route(roomId) + '/mcp-allowed', { agent: item.agent, server: item.server, tool: item.tool });
        if (takeRoom(updated)) render();
      } catch (failure) {
        $('mcp-allowed-error').textContent = failure.message;
        release.disabled = false;
      }
    });
    release.dataset.key = key;
    release.dataset.press = 'rest';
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
  if (activity && (taskId === undefined || activity.taskId === taskId)) return currentActivity(activity, liveReply(id));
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
    // 방금 한 일에는 시각을 붙이지 않습니다. 글을 쓰는 동안 숫자가 0초와 1초 사이를 오갑니다.
    const fresh = ['ago', 'signal'].includes(element.dataset.age) && now - timestamp < 5000;
    if (!Number.isFinite(timestamp) || fresh) {
      statusText(element, '');
      continue;
    }
    const elapsed = elapsedLabel(now - timestamp);
    const { until } = element.dataset;
    const ending = until ? ` ${until}까지 없으면 이 작업을 멈춥니다.` : '';
    // run: 작업이 여럿인 요청 전체, since: 요청 하나, queued: 기다린 시간, signal·ago: 마지막 활동 뒤, delayed·stalled: 응답이 끊긴 뒤
    const labels = {
      run: '전체 ' + elapsed, since: elapsed, queued: elapsed + '째', signal: '마지막 활동 ' + elapsed + ' 전', ago: elapsed + ' 전',
      delayed: elapsed + '째 응답이 없습니다.' + ending, stalled: elapsed + '째 응답이 없습니다.' + (ending || ' 중단해도 끝난 작업은 남습니다.'),
    };
    statusText(element, labels[element.dataset.age]);
  }
}

// 이번 실행에서 작업을 맡은 에이전트가 작업 대화에 쓴 마지막 글과, 공용 대화로 보낸 결과입니다.
const taskTurn = (task, run) => task.messages?.findLast(item => item.author === task.agent && item.runId === run.id);
const taskResult = (task, run) => room.messages.findLast(item => item.taskId === task.id && item.runId === run.id && !item.pending);

// 작업에 걸린 시간입니다. 작업의 시각은 다시 실행하면 새 실행의 것이 되므로 이 실행의 작업일 때만 씁니다.
// 작업의 시각을 남기지 않는 호스트는 맡긴 때와 결과의 시각으로 셉니다. 모르면 빈 글자입니다.
function taskDuration(task, run, resultAt) {
  if (!task || !run) return '';
  const own = task.runId === run.id && task.startedAt && task.endedAt;
  const elapsed = own ? Date.parse(task.endedAt) - Date.parse(task.startedAt) : Date.parse(resultAt) - Date.parse(taskTurn(task, run)?.at);
  return elapsed >= 1000 ? elapsedLabel(elapsed) : '';
}

// 작업의 답에 붙일 차례와 상태·걸린 시간입니다. 실행 기록에서 찾지 못하면(예전 기록) 차례 없이 상태만 씁니다.
function taskResultBadge(entry) {
  const run = room?.run?.id === entry.runId ? room.run : (room?.history || []).find(item => item.id === entry.runId);
  const task = taskById(entry.taskId);
  const runResult = run?.taskResults?.find(item => item.id === entry.taskId);
  const list = run ? runTasks(run, room.tasks) : [];
  const index = list.findIndex(item => item.id === entry.taskId);
  return resultBadge({ entry, task, taskStatus: entry.taskStatus || runResult?.status, order: index + 1, total: list.length, duration: taskDuration(task, run, entry.at) });
}

// 지금 실행이 하는 일을 입력창 위 표시줄 하나로 보입니다. 사이드바의 그림과 대화의 답 말고 다른 진행 중 표시는 두지 않습니다.
function renderRunStrip() {
  const strip = $('room-progress');
  const run = running() ? room.run : undefined;
  const accepted = awaitingRun();
  strip.hidden = !room || (!run && !sending && !accepted);
  if (strip.hidden) {
    followedReplies.clear();
    return;
  }
  const tasks = run ? runTasks(run, room.tasks) : [];
  const model = runStrip({ run, tasks, agents: agentIds, workspace: room.workspace, accepted, reply: liveReply });
  // 하는 일을 적은 글이 이미 말하는 상태는 그림만 보입니다.
  showState($('run-live-state'), model.state, { size: 16, quiet: ['running', 'queued', 'silent'].includes(model.state) });
  const count = $('run-live-count');
  statusText(count, model.count);
  count.hidden = !model.count;
  const title = $('run-live-stage');
  statusText(title, model.title);
  title.title = model.title;
  const time = $('run-live-elapsed');
  time.dataset.age = model.count ? 'run' : 'since';
  time.dataset.timestamp = run?.startedAt || (accepted ? acceptedRun.at : '');
  renderDoings($('run-live-agents'), model);
  renderRunRail($('run-live-rail'), tasks);
  renderProgressTimes();
}

// 에이전트가 지금 쓰고 있는 답입니다. 글이 언제 늘었는지는 호스트가 알려 주지 않아 화면이 답마다 기억합니다.
const followedReplies = new Map();
function liveReply(agent) {
  const activity = room.run.progress?.[agent];
  const entry = activity?.messageId && (taskById(activity.taskId)?.messages || room.messages).findLast(item => item.id === activity.messageId);
  if (!entry?.pending) return undefined;
  const key = room.run.id + ' ' + entry.id;
  const followed = followReply(followedReplies.get(key), entry, activity);
  followedReplies.set(key, followed);
  return { trace: entry.trace || [], writing: Boolean(followed.at) || isUnreadableYet(entry), at: followed.at };
}

function noteRow(name, text) {
  const row = node('li', 'run-doing', name ? undefined : text);
  if (name) row.append(node('span', 'run-doing-name', `‘${name}’`), node('span', '', text));
  return row;
}

// 여럿이 일하면 자리가 모자라므로, 마지막 활동이 언제였는지(aged)는 하나가 일하거나 응답이 끊겼을 때만 적습니다.
function doingRow({ agent, text, file, tone, health }, aged) {
  const row = node('li', 'run-doing');
  if (tone) row.dataset.tone = tone;
  row.append(node('span', 'run-doing-agent', people[agent]?.name || agent));
  if (text) row.append(node('span', '', text));
  if (file) row.append(pathNode(file, 'run-doing-file'));
  if (aged) {
    const age = node('span', 'run-doing-age');
    age.dataset.age = health || 'ago';
    row.append(age);
  }
  return row;
}

function renderDoings(list, { waitsFor, note, doings }) {
  const signature = JSON.stringify([waitsFor, note, doings.map(({ at, until, ...doing }) => doing)]);
  if (list.dataset.signature !== signature) {
    list.dataset.signature = signature;
    list.replaceChildren(...(note ? [noteRow(waitsFor, note)] : doings.map(doing => doingRow(doing, doing.tone || doings.length === 1))));
  }
  // 시각은 글이 늘 때마다 바뀌므로 줄을 다시 만들지 않고 고칩니다.
  for (const [index, { at, until }] of doings.entries()) {
    const age = list.children[index].querySelector('.run-doing-age');
    if (age) Object.assign(age.dataset, { timestamp: at || '', until: until ? dayTime(until) : '' });
  }
}

// 작업이 둘 이상이면 작업마다 한 칸인 막대를 두고, 누르면 작업 패널을 엽니다.
function renderRunRail(host, tasks) {
  host.hidden = tasks.length < 2;
  if (host.hidden) return;
  const { steps, done, total, issues } = workflowProgress(tasks);
  const signature = JSON.stringify(steps.map(({ task, state }) => [task.id, task.title, state]));
  if (host.dataset.signature === signature) return;
  host.dataset.signature = signature;
  const track = node('span', 'workflow-track');
  track.setAttribute('aria-hidden', 'true');
  for (const { task, number, state } of steps) {
    const segment = node('span', 'workflow-segment is-' + state);
    segment.title = number + '번째 작업 · ' + task.title + ' · ' + (stepWaits[state] || taskStates[state]);
    track.append(segment);
  }
  const label = tasks[0].workflowId ? '계획 보기' : '작업 보기';
  const view = host.querySelector('.workflow-rail') || button('workflow-rail', '', showRunTasks);
  view.replaceChildren(track, node('span', 'workflow-link', label + ' ›'));
  view.setAttribute('aria-label', '작업 ' + total + '개 중 ' + done + '개 완료' + (issues.length ? ', 확인 필요 ' + issues.length + '개' : '') + ' · ' + label);
  if (view.parentNode !== host) host.replaceChildren(view);
}

// 한도가 풀리는 때가 지나면 결과 카드의 말과 버튼, 목록의 상태가 달라집니다. 서버는 그때 아무것도 보내지 않으므로 화면이 시각을 봅니다.
let limitsSeenAt = Date.now();
function limitJustOver() {
  const since = limitsSeenAt;
  limitsSeenAt = Date.now();
  return [room?.run?.outcome, room?.openRun?.outcome, ...rooms].some(item => {
    const at = Date.parse(item?.resetAt);
    return at > since && at <= limitsSeenAt;
  });
}
function redrawLimits() {
  if (!limitJustOver()) return;
  renderRooms();
  if (room) render();
}
setInterval(() => {
  renderProgressTimes();
  offerNotifications();
  redrawLimits();
}, 1000);

// 작업 대화 아래의 이어가기 줄입니다. 권한이 없어 멈춘 작업은 그대로 다시 실행해도 또 막히므로 권한을 허용하는 버튼으로 바꿉니다.
function renderTaskRecovery(prefix, task) {
  const busy = taskRetrying || sending || running() || Boolean(enablingTaskId);
  const retry = $(prefix + 'retry-task');
  const resolve = $(prefix + 'resolve-task');
  $(prefix + 'task-recovery').hidden = !retryable.has(task.status);
  retry.hidden = !room.demo && !room.workspace;
  retry.disabled = busy || startedTasks.has(task.id) || Boolean(task.pendingIntegration);
  retry.textContent = canEnableRetry(task) ? enableLabel(task) : task.workflowId ? '남은 작업 이어서 진행' : '다시 시도';
  resolve.hidden = Boolean(room.demo || task.commandGate || (task.workflowId && task.phase === 'verify') || task.pendingIntegration);
  resolve.disabled = busy;
}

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
  renderTaskRecovery('split-', task);
  renderTaskReadOnly('split-task', task);
  const thisTaskRunning = isTaskRunning(room.run, task);
  renderComputerOption('split-task-computer-use', !room.demo,
    Boolean(thisTaskRunning && room.run.computerUse));
  $('split-task-send').disabled = sending || running() || awaitingRun();
  $('split-task-stop').hidden = !thisTaskRunning;
  $('split-task-stop').disabled = room.run?.status === 'stopping';
  const activity = thisTaskRunning ? activityFor(task.agent, task.id) : undefined;
  statusText($('split-task-status'), running()
    ? thisTaskRunning ? activity?.label || runStageText(room.run) : '이 세션의 실행이 끝나면 보낼 수 있습니다.'
    : awaitingRun() && acceptedRun.taskId === task.id ? '실행을 시작하는 중'
    : sending ? '요청을 보내는 중' : '');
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
    $('task-worktree-remove').hidden = studioPage;
  }
  statusText($('task-draft-label'), assignedName(task) + '에게 이어서 지시');
  renderTaskRecovery('', task);
  renderTaskReadOnly('task', task);
  const thisTaskRunning = isTaskRunning(room.run, task);
  const computer = renderComputerOption('task-computer-use', !room.demo,
    Boolean(thisTaskRunning && room.run.computerUse));
  $('task-send').disabled = sending || running() || awaitingRun();
  $('task-stop').hidden = !thisTaskRunning;
  $('task-stop').disabled = room.run?.status === 'stopping';
  const activity = thisTaskRunning ? activityFor(task.agent, task.id) : undefined;
  statusText($('task-send-status'), running()
    ? thisTaskRunning ? activity?.label || runStageText(room.run) : '이 세션의 실행이 끝나면 보낼 수 있습니다.'
    : awaitingRun() && acceptedRun.taskId === task.id ? '실행을 시작하는 중'
    : sending ? '요청을 보내는 중'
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

// 같은 작업의 초안이 세 입력창에 공유되므로 읽기 전용 선택도 같은 범위에 유지합니다.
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
  // 좁은 화면의 + 목록에도 같은 선택이 있습니다.
  const inMenu = $('target-task-menu');
  const tasks = room?.tasks || [];
  const signature = JSON.stringify(tasks.map(({ id, title }) => [id, title]));
  if (select.dataset.signature !== signature) {
    select.dataset.signature = signature;
    for (const list of [select, inMenu]) {
      const shared = node('option', '', '이 세션');
      shared.value = '';
      const existing = node('optgroup');
      existing.label = '기존 작업';
      existing.append(...tasks.toReversed().map(item => {
        const option = node('option', '', people[item.agent].name + ' · ' + item.title);
        option.value = item.id;
        return option;
      }));
      list.replaceChildren(shared, existing);
    }
  }
  select.value = inMenu.value = task?.id || '';
  $('composer-target').hidden = $('target-task-row').hidden = !tasks.length;
  $('open-target-task').hidden = !task;
  $('clear-target-task').hidden = !task;
  $('composer-target-line').hidden = !task;
  statusText($('composer-target-name'), task ? '받는 곳 · ' + task.title : '');
  $('mentions').hidden = Boolean(task);
  renderTaskReadOnly('target', task);
  $('draft').placeholder = writeAhead() ? '미리 써 두세요. 연결되면 보낼 수 있습니다.' : !room && !opening ? '첫 요청을 먼저 적어도 됩니다' : !opening && running() && !room.demo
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
// 프로젝트 폴더를 쓸 수 없으면 어떤 요청도 실행되지 않습니다. 읽는 데는 문제가 없으므로 쓰려 할 때 입력창 위에서만 알립니다.
function folderProblem() {
  const item = room && byId(rooms, room.id);
  if (!item?.workspace || item.projectStatus !== 'missing') return '';
  const { reason, text } = item.projectProblem || {};
  return text && reason !== 'moved' ? text : '프로젝트 폴더를 찾을 수 없어 요청을 보낼 수 없습니다.';
}
// 세션을 고르면 화면이 입력창에 초점을 둡니다. 읽으려고 연 것일 수 있으므로, 스스로 들어왔거나 쓰던 것이 있을 때만 그 줄을 보입니다.
// 감춘 동안에는 자리만 남기고, 입력창의 설명으로도 읽히지 않게 연결을 뗍니다.
const draftEntry = watchEntry($('draft'), $('composer-hint').parentElement, showFolderLine);
function showFolderLine() {
  const written = () => $('draft').value || !$('composer-attachments').hidden || citationsUi.getCitations(room.id).length;
  const quiet = Boolean(folderProblem()) && (writeAhead() || !(draftEntry.inside() || composerError || written()));
  const { classList } = $('composer-hint').parentElement;
  if (classList.contains('is-quiet') === quiet) return;
  classList.toggle('is-quiet', quiet);
  for (const id of ['draft', 'target-task', 'computer-use']) {
    if (quiet) $(id).removeAttribute('aria-describedby');
    else $(id).setAttribute('aria-describedby', 'composer-hint');
  }
}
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
  const lost = folderProblem();
  const hint = needsWorkspace ? folderHint
    : lost ? (composerError === lost ? '' : lost)
    : readOnly ? '읽기 전용 · + 메뉴에서 변경'
    : computer && window.quorumNativeClassic ? (browserWork ? '작업에 전용 Chrome 창을 사용합니다.' : '전용 Chrome을 사용하려면 /work 뒤에 요청을 입력하세요.')
    : request.hint || (waitingForTeamAnswer && !task ? '질문에 답하면 원래 협업 작업을 이어갑니다.'
      : computer ? '전용 브라우저를 사용합니다.'
      : task ? '이 작업에 이어서 지시합니다.'
      : !room?.run ? t('composer.shortcuts') : '');
  statusText($('composer-hint'), hint);
  $('composer-hint').parentElement.classList.toggle('is-away', writeAhead());
  $('composer-hint').parentElement.classList.toggle('is-lost', Boolean(lost));
  $('set-folder').hidden = lost ? studioPage : !needsWorkspace;
  statusText($('set-folder'), lost ? '폴더 연결' : '폴더 지정');
  showFolderLine();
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
    opening: Boolean(opening?.shown), hasRoom: Boolean(room), demo: room?.demo, running: running(), stopping: room?.run?.status === 'stopping',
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
  statusText($('stop-label'), state.stopLabel);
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
  const busy = !room || Boolean(opening) || sending || running() || awaitingRun();
  $('show-commands').disabled = busy;
  renderSendControls(uploadingAttachment);
  renderRequestTools(task);
  renderDirectWorkDraft();
  renderFullAccessToggle();
  syncTerminalToggle();
  citationsUi?.renderChips?.();
  renderStatusLine({ busy, uploading: uploadingAttachment });
  renderRunStrip();
  renderAttention();
}

// 입력창 위 상태 줄입니다. 오류와 업로드만 적습니다. 실행의 상태는 진행 중에는 그 위 표시줄이, 끝난 뒤에는 결과 카드가 말합니다.
function renderStatusLine({ busy, uploading }) {
  const line = $('compose-status');
  // 입력창을 채웠다는 안내처럼 다른 곳에서 적은 말은 요청을 보내거나 세션을 옮기면 지웁니다.
  const scope = busy ? 'busy' : room.id;
  if (line.dataset.scope !== scope) delete line.dataset.parts;
  line.dataset.scope = scope;
  line.classList.toggle('error', Boolean(composerError));
  renderStatusParts(line, [{ text: composerError || (uploading && !busy ? '파일 업로드 중…' : '') }]);
  syncStateJump({ quiet: busy || uploading || Boolean(composerError) });
}

// 지금 상태를 말하는 자리입니다. 답을 기다리는 질문이거나, 끝나지 않은 실행(openRun)이나 마지막 실행의 결과 카드입니다.
function statePlace() {
  const feed = $('messages');
  const question = feed.querySelector('.message-questions.is-open');
  if (question) return { element: question, key: 'reply', go: '질문 보기' };
  const card = [room.openRun?.id, latestRunId()].map(id => id && feed.querySelector(`.run-card[data-run-id="${CSS.escape(id)}"]`)).find(Boolean);
  return card ? { element: card, key: card.dataset.state, go: '결과 보기' } : null;
}

// 그 자리가 보이지 않을 때만 입력창 위에 단추로 상태를 적습니다. 카드의 첫 줄(64px)만 보여도 같은 말이 한 화면에 두 번 나옵니다.
function syncStateJump({ quiet = running() || sending || awaitingRun() || composerExtras.isUploading() || Boolean(composerError) } = {}) {
  const jump = $('show-result');
  const place = room && !quiet ? statePlace() : null;
  jump.hidden = !place || onScreen(place.element, 64);
  if (!jump.hidden) renderStatusParts(jump, stateLine(place.key, tasksBehind(place.key)), place.key, place.go);
}
function showStatePlace() {
  const element = room && statePlace()?.element;
  if (!element) return;
  element.tabIndex = -1;
  element.focus({ preventScroll: true });
  element.scrollIntoView({ behavior: glide(), block: 'center' });
}

// 그 상태인 실행이 나눈 작업입니다. 질문만 오간 뒤에는 마지막 실행이 아니라 끝나지 않은 실행(openRun)의 것입니다.
function tasksBehind(key) {
  const run = [room?.run, room?.openRun && endedRun(room.openRun.id)].find(item => item && openStateKey(item) === key);
  return run ? runTasks(run, room.tasks) : [];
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
    $('plan-banner-detail').textContent = '작업 ' + plan.tasks.length + '개가 대화 아래에서 확인을 기다립니다.';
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
      byId.set(task.id, { label: deps.length ? '앞 작업 · ' + deps.join(', ') : parallel ? '병렬 가능' : '순차' });
    }
    return {
      byId, missing,
      hint: missing ? '선택한 작업이 기다리는 앞 작업도 함께 선택하세요.' : '앞 작업이 끝나면 다음 작업을 시작합니다.',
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
    ? '서로 기다리지 않는 작업은 함께 진행하고, 나머지는 앞 작업이 끝난 뒤 이어집니다.'
    : (room?.demo ? '실행할 항목을 선택하고 바로 실행해 보세요.' : '아래 작업을 확인하고 실행할 항목을 고르세요.');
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
  if (countEl) countEl.textContent = (plan.transfer ? '가져온 계획 · 지시 확인 필요 · ' : '') + '작업 ' + plan.tasks.length + '개';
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
    else if (task.phase === 'verify') meta.append(node('span', 'inline-plan-tag', '검토'));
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

// 요청 막대, 요청 목록, 작업 탭의 세션 요약
const requests = createRequests({ $, node, getRoom: () => room, stateOf: recordStateKey, isDropped, go: id => holdMessage(id) });

function showPlan() {
  const plan = room?.plan;
  if (plan?.status !== 'pending') return;
  planViewId = plan.id;
  $('plan-workspace').textContent = room.demo ? '협업 예시 · 데모' : room.workspace;
  $('plan-hint').textContent = plan.transfer
    ? '인수인계에서 만든 초안입니다. 각 지시와 맡은 에이전트를 확인하세요. 실행하면 현재 프로젝트 파일을 수정할 수 있습니다.'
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

// 이 실행이 바꾸기 전 내용이 남아 있지 않으면 그렇다고 말합니다. 그 밖의 실패는 불러오지 못한 것입니다.
// 이름을 바꾼 파일은 옛 이름(from)의 내용과 견줍니다. 실행의 기록에 한쪽만 있으면(joined) 마지막 커밋과 견줍니다.
async function fileDiff(run, { path, from, joined }) {
  const params = new URLSearchParams({ path, ...(from && { from }) });
  if (run && !joined) params.set('runId', run.id);
  if (run?.worktree) params.set('worktree', run.worktree);
  try {
    return await api(route() + '/diff?' + params);
  } catch (error) {
    if (error.code !== 'UNDO_NO_RECORD') throw error;
    return { path, kind: 'missing' };
  }
}

// 파일 머리의 메뉴에서 할 수 있는 일입니다. 되돌리기는 보이는 내용과 같은 기록이 있을 때만 내고, 바로 되돌리지 않고 창에서 묻습니다.
function fileActions(run, file, result) {
  const { path, from, label, paths, same, joined } = file;
  const copy = run?.worktree && run.worktree !== room.workspace;
  // 내용이 같은 이름 바꾸기는 읽을 것이 없어 기록(result)도 없습니다. 되돌리기 창이 보는 기록으로 가릅니다.
  const facts = result || byName(run && heldRecord(run)?.files || []).get(path);
  const recorded = result ? result.runId : run?.undo && same && !joined;
  const restorable = recorded && !facts?.changedSince && !facts?.asBefore && !running() && !sending;
  const undone = result ? result.undone : file.undone;
  return [
    !copy && label !== '삭제' && result?.kind !== 'denied' && !file.hidden && { label: '코드에서 열기', act: () => openInCode(path) },
    restorable && (undone
      ? { label: from ? '이름 바꾸기 되돌리기 취소' : '이 파일 되돌리기 취소', apart: true, act: () => restoreRunFiles(run, paths, { redo: true }) }
      : { label: from ? '이름 바꾸기 되돌리기…' : '이 파일만 되돌리기…', apart: true, danger: true, act: opener => openUndo(run, opener, path) }),
  ].filter(Boolean);
}

function openInCode(path) {
  changesUi.collapse();
  setStudioTab('code');
  return codeUi.loadFile(path);
}

// 실행이 바꾼 것이 하나도 남지 않았으면 제목 아래 한 줄이 말합니다. 파일마다 되풀이하지 않습니다.
const workGone = record => Boolean(record?.files.some(file => file.asBefore)) && record.files.every(file => file.asBefore || file.undone);
const goneText = '이 실행이 바꾼 내용이 지금 파일에 없습니다. 파일이 이미 실행 전 내용입니다.';
function diffNote(run, result) {
  if (result.runId && result.changedSince) return `${result.undone ? '되돌린' : '실행이 끝난'} 뒤 다시 바뀐 파일이라 여기서 되돌릴 수 없습니다.`;
  if (result.asBefore) return workGone(run && heldRecord(run)) ? '' : goneText;
  if (run && !result.runId && result.kind !== 'missing') return '마지막 커밋과 비교한 내용입니다. 이 실행 전에 바꾼 내용도 함께 보일 수 있습니다.';
  return '';
}

// 스크롤 영역 아래에 내용이 더 있으면 아래 끝을 24px 흐립니다(C). 흐림 띠 모양은 styles.css의 has-more-below 규칙이 맡습니다.
function syncScrollFade(scroller) {
  scroller.classList.toggle('has-more-below', scroller.scrollTop + scroller.clientHeight < scroller.scrollHeight - 1);
}

function watchScrollFade(scroller) {
  const update = () => syncScrollFade(scroller);
  scroller.addEventListener('scroll', update, { passive: true });
  const observer = new ResizeObserver(update);
  observer.observe(scroller);
  for (const child of scroller.children) observer.observe(child);
}

// 실행 상세의 작업 목록은 '작업 N개 · 끝남 N · 확인 필요 N' 한 줄로 접어 두고 펼쳐 봅니다(C).
// 다시 그려도 펼친 상태는 그대로 둡니다(실행 id로 기억합니다).
const runTasksOpen = new Set();

function runTasksSummary(run) {
  return runTasksSummaryText((run.taskIds || []).map(id => {
    const task = byId(room.tasks || [], id);
    return task ? countedStates[task.status] || task.status : '기록 없음';
  }));
}

// 실행 전체를 되돌립니다(파일별 기록이 없는 호스트). 그 뒤 커밋이 하나 생겼으면 사용자가 확인한 경우에만 그 커밋까지 물립니다.
async function rollbackRun(run) {
  const endpoint = route(room.id);
  let reply;
  try {
    reply = await api(endpoint + '/rollback', { runId: run.id });
  } catch (error) {
    if (error.code !== 'UNDO_GIT_CHANGED' || run.worktree || studioPage) throw error;
    const git = await api(endpoint + '/git-info');
    if (!git.head || git.hasChanges || !git.branch || ['main', 'master', 'HEAD'].includes(git.branch)) throw error;
    if (!window.confirm(git.branch + ' 브랜치의 마지막 로컬 커밋 ' + git.head.slice(0, 12) +
      '도 되돌릴까요? 이 실행에서 기록한 파일만 담은 커밋 한 개에 한해 이전 커밋으로 이동하고 파일을 복원합니다.')) return;
    reply = await api(endpoint + '/rollback', { runId: run.id, confirmedHead: git.head });
  }
  takeRoom(reply.room);
  await fetchGitInfo(room.id);
  render();
}

function renderRunTasks(run, tasksEl) {
  const rows = (run.taskIds || []).map(id => {
    const task = byId(room.tasks || [], id);
    if (!task) return node('p', 'field-hint', '작업 기록을 찾을 수 없습니다.');
    const pastStatus = byId(run.taskResults || [], id)?.status;
    const row = button('run-task-link', undefined, () => {
      changesUi.collapse();
      openTaskSplit(id);
    });
    row.append(node('span', '', task.title), node('small', '', assignedName(task) + ' · ' + taskStateLabel(task.status, pastStatus)));
    return row;
  });
  if (!rows.length) return tasksEl.replaceChildren();
  const key = run.id;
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
}

// 실행이 바꾼 파일이 목록에 없을 때 그 까닭입니다. 의견만 나눈 실행에는 적을 것이 없습니다.
function noChangesText(run) {
  if (room.demo) return '데모는 실제 프로젝트를 수정하지 않습니다.';
  if (!['work', 'team'].includes(run.mode)) return '';
  if (run.error === 'RESTORED' || run.outcome?.state === 'reverted') return '이 실행이 바꾼 파일을 되돌렸습니다.';
  return {
    git: '이 실행은 파일을 바꾸지 않았습니다.',
    'not-git': '이 폴더에는 Git 저장소가 없어 바뀐 파일을 비교하지 못했습니다.',
    'head-changed': '실행하는 동안 새 커밋이 생겨 바뀐 파일을 비교하지 못했습니다.',
    'too-many': '바뀐 파일이 너무 많아 비교하지 못했습니다. 프로젝트의 Git에서 확인하세요.',
    unavailable: 'Git 상태를 읽지 못했습니다. 프로젝트의 Git에서 확인하세요.',
  }[run.changes?.kind] || '이 실행이 바꾼 파일의 기록이 없습니다.';
}

// 병합해도 되는지 묻고, 요청에 더 보낼 것을 돌려줍니다. 새 숨김 파일은 사용자가 이름을 보고 동의해야 커밋합니다.
function agreeToMerge(status, question) {
  const paths = (status.undecided || []).map(file => file.path);
  const shown = paths.slice(0, 30).join('\n') + (paths.length > 30 ? `\n외 ${paths.length - 30}개` : '');
  const asked = paths.length ? `\n\n로그인 정보나 개인 설정이 들어 있을 수 있는 파일도 함께 커밋합니다.\n${shown}` : '';
  const agreed = window.confirm(`${status.worktreeBranch} 브랜치(${status.aheadCount}개 커밋)를 ${status.mainBranch}에 ${question}${asked}`);
  return agreed && (paths.length ? { commitFiles: paths } : {});
}

async function mergeRunCopy(run) {
  const status = await api(`${route()}/worktree-merge?worktree=${encodeURIComponent(run.worktree)}`);
  if (!status.canMerge) {
    throw Error(status.dirtyMain ? '프로젝트에 커밋하지 않은 변경이 있습니다. 커밋한 뒤 다시 시도하세요.'
      : status.dirtyWorktree ? '작업 사본에 커밋하지 않은 변경이 있습니다. 커밋한 뒤 다시 시도하세요.'
        : status.conflicts?.length ? `같은 곳을 다르게 고친 파일이 있습니다: ${status.conflicts.join(', ')}`
          : '작업 사본에 합칠 새 커밋이 없습니다.');
  }
  const agreed = agreeToMerge(status, '병합할까요?');
  if (!agreed) return;
  const reply = await api(route() + '/worktree-merge', { worktree: run.worktree, ...agreed });
  takeRoom(reply.room);
  await fetchGitInfo(room.id);
  render();
}

async function actOnSavedCopy(action, run) {
  if (!RUN_ACTIONS[action.id].confirm || window.confirm(discardWarning)) await requestRunAction(action, run);
}

// ---------------------------------------------------------------------------------------------
// 변경 보기: 고른 실행이 바꾼 파일과, 누가 바꿨든 아직 커밋하지 않은 파일을 같은 화면으로 봅니다.

const shownRun = () => (selectedRunId ? byId(room?.history || [], selectedRunId) : null) || null;
const showsUncommitted = () => uncommittedShown && Boolean(gitInfo?.isGit);
// 지금 보이는 파일이 실행의 것이면 그 실행이고, 커밋 안 한 파일이면 null입니다.
const changesRun = () => (showsUncommitted() ? null : shownRun());

const changesUi = createChangesView({
  $, node, button, icon: svgIcon, openModal,
  on: {
    load: file => fileDiff(changesRun(), file),
    drawn: keepDrawn,
    behind: recount,
    asks: () => studioPage,
    // 패널에서 이 화면이 앞에 있고, 다른 창이 덮지 않았을 때입니다.
    front: () => Boolean(readingChanges) && !document.hidden && ![...document.querySelectorAll('dialog[open]')].some(item => !item.contains($('studio-run-detail'))),
    note: result => diffNote(changesRun(), result),
    fileActions: (file, result) => fileActions(changesRun(), file, result),
    act: (id, opener) => changeActs(id, changesRun(), opener),
    scope: id => showScope(id === 'all'),
    whole: path => showUncommitted(path, changesRun()),
    comments: path => diffReviewUi.getComments(room.id, path),
    addComment: (path, comment) => diffReviewUi.addComment(room.id, { ...comment, path }),
    removeComment: (path, id) => diffReviewUi.removeComment(room.id, id),
  },
});

// 화면을 덮던 창이 닫히거나 브라우저 탭으로 돌아오면, 그동안 그린 것이 이제 보이는지 다시 봅니다. dialog의 close는 위로 번지지 않습니다.
for (const type of ['close', 'visibilitychange']) document.addEventListener(type, () => changesUi.look(), true);

function showScope(all) {
  uncommittedShown = all;
  renderHistory();
}

function changeActs(id, run, opener) {
  if (id === 'all') return showScope(true);
  if (id === 'commit') return openCommit(run, opener);
  if (id === 'undo') return openUndo(run, opener);
  if (id === 'redo') return redoRun(run);
  return id === 'merge' ? mergeRunCopy(run) : actOnSavedCopy({ id }, run);
}

// 실행의 되돌리기 기록입니다. 파일의 목록이 끊기지 않고, 실행이 끝난 뒤 다시 바뀐 파일을 내용으로 가려냅니다.
// 되돌리거나 Git 상태가 바뀌면 다시 읽고, 읽는 동안에는 지난 기록을 씁니다. 짝지은 기기에서는 읽을 때마다 Mac이 물으므로 스스로 읽지 않습니다.
const undoRecords = new Map();
// 읽은 Git 상태가 달라졌는지를 수 하나로 견줍니다. 큰 목록을 화면을 그릴 때마다 글로 바꾸지 않습니다.
const gitMarks = new WeakMap();
let lastGit = { text: '', mark: 0 };
function gitMark() {
  if (!gitInfo) return 0;
  if (!gitMarks.has(gitInfo)) {
    const text = JSON.stringify([gitInfo.head, gitInfo.diffHash, gitInfo.changedCount, gitInfo.files, gitInfo.leftOut]);
    if (text !== lastGit.text) lastGit = { text, mark: lastGit.mark + 1 };
    gitMarks.set(gitInfo, lastGit.mark);
  }
  return gitMarks.get(gitInfo);
}
const recordKey = run => JSON.stringify([run.undo, gitMark()]);
const freshRecord = run => undoRecords.get(run.id)?.key === recordKey(run) && Boolean(undoRecords.get(run.id).found);
const keepRecord = (run, found) => {
  undoRecords.set(run.id, { key: recordKey(run), found });
  // 짝지은 기기는 이 기록을 읽기 전에는 몇 개가 확인이 필요한지 짐작만 합니다.
  if (studioPage) recount();
};
// 이미 읽은 기록입니다. 짝지은 기기에서는 다시 읽지 않으므로 그 뒤에 바뀐 파일이 있을 수 있습니다(old).
// 그사이 되돌리거나 되돌리기를 취소했으면 어느 파일이 남았는지가 다르므로 지난 기록을 쓰지 않습니다.
// 호스트가 오래된 실행의 기록을 버렸으면(run.undo가 없음) 전에 읽은 것도 그 뒤에 바뀐 파일을 모릅니다. 화면을 새로 연 것처럼 시각과 상태로 짐작합니다.
function heldRecord(run) {
  const found = run.undo && undoRecords.get(run.id)?.found;
  if (!found || !studioPage || freshRecord(run)) return found || null;
  return found.files.filter(file => file.undone).length === (run.undo?.undone || 0) ? { ...found, old: true } : null;
}
function recordOf(run) {
  if (!run.undo || studioPage) return heldRecord(run);
  const { id } = room;
  const key = recordKey(run);
  const kept = undoRecords.get(run.id);
  if (kept?.key === key) return kept.found;
  const record = { key, found: kept?.found || null, loading: true };
  undoRecords.set(run.id, record);
  undoRecord(run, id).then(found => { record.found = found; }, () => {}).then(() => {
    record.loading = false;
    if (stillIn(id)) renderHistory();
  });
  return record.found;
}

// 이 실행의 내용을 담은 커밋(짧은 sha)입니다. 기록이 있으면 지금 브랜치에 남아 있고 이 실행의 파일을 담은 것만 셉니다. 터미널에서 커밋을 버렸을 수 있습니다.
function commitsOf(run, record = heldRecord(run)) {
  const all = (run.outcome?.commits || []).map(({ sha }) => sha).filter(Boolean);
  const held = !record?.old && record?.files.some(file => file.commits) && new Set(record.files.flatMap(file => file.commits || []));
  return (held ? all.filter(sha => held.has(sha)) : all).map(sha => sha.slice(0, 7));
}

// 보이는 파일이 지금 커밋할 수 있는 것인지 셉니다. 커밋 창과 같은 규칙(commitRows)을 쓰므로 버튼의 수와 창이 골라 둔 수가 같습니다.
// 코드 탭과 브랜치 메뉴는 저마다 읽은 Git 상태(status)를 넘겨 같은 수를 받습니다.
function standingOf(run, status = gitInfo) {
  const isGit = Boolean(status?.isGit);
  const record = run && recordOf(run);
  const last = run || !isGit ? [] : lastRuns(status);
  const waits = item => !recordOf(item) && Boolean(undoRecords.get(item.id)?.loading);
  const pending = (run ? [{ run }] : last).some(item => waits(item.run));
  const own = run && ownFiles(run, record, status);
  // 목록이 잘렸으면 몇 개가 남았는지 모릅니다. 그때는 세지 않습니다.
  const known = isGit && listsAll(status) && !pending;
  const rows = isGit && !(run && isElsewhere(run)) ? commitRows(status, { ...(run ? { own } : { claims: claimsOf(status, last) }), ...(status.stamped && { shown: drawnStamps({ reading: false }) }) }) : [];
  const counts = commitCounts(rows);
  // 예전 호스트에 짝지은 기기는 어느 파일인지 모르고 몇 개인지만 압니다.
  const guessed = run ? (record ? 0 : unnamed(run)) : last.filter(item => !recordOf(item.run)).reduce((sum, { run: item, keys }) => sum + Math.min(unnamed(item), keys.size), 0);
  const unsure = Math.min(guessed, counts.ready);
  return {
    record, pending, known, own, rows, later: rows.filter(row => row.own && row.why === 'later').length, earlier: rows.filter(row => row.own && row.earlier && !row.why).map(({ path }) => path),
    counts: { ...counts, ready: counts.ready - unsure, check: counts.check + unsure, left: counts.ready + counts.check + counts.secret + counts.blocked },
  };
}
// 실행과 상관없이 커밋하지 않은 변경을 세는 곳(코드 탭, 브랜치 메뉴)이 함께 쓰는 수와 한 줄입니다.
function openChanges(status) {
  const { counts, known } = standingOf(null, status);
  const total = changeTotal(status);
  return { total, some: total > counts.secret + counts.blocked, line: known ? commitLine({ total, ...counts }) : '' };
}

const commitAction = primary => ({ id: 'commit', label: commitOpener, short: '커밋…', primary });

// 머리 줄의 버튼과, 원격 접속이라 뺀 일의 안내입니다. 실행하는 동안에는 둘 다 없습니다.
// 이 실행이 끝난 뒤 다시 바뀐 파일이 있으면 커밋은 여기 보이지 않는 내용까지 담습니다. 그때는 지금 내용을 보이는 화면으로 보냅니다.
function changeActions(run, standing) {
  const { counts, later, pending, known, record } = standing;
  if (room.demo || !room.workspace || running() || sending) return { actions: [] };
  const some = known ? counts.ready || counts.check : !pending && (run ? runPaths(run).length && hasUncommitted(run) : changeTotal(gitInfo));
  const primary = commitsNext(run || room.run);
  const commit = some ? [commitAction(primary)] : [];
  if (!run) return { actions: commit };
  const undoable = run.undo ? run.undo.files > 0 && !record?.files.every(file => file.undone || file.asBefore) : run.checkpoint;
  const { list, macText } = reachable([undoable && { id: 'undo' }, run.undo?.undone && { id: 'redo' }, ...savedActions(savedCopy(run))].filter(Boolean), run, studioPage);
  const undoLabel = commitsOf(run, record).length ? '파일 내용 되돌리기' : RUN_ACTIONS.undo.label;
  return {
    macText,
    actions: [
      ...list.map(({ id }) => ({ id, label: id === 'undo' ? undoLabel : RUN_ACTIONS[id].label, ...(id === 'undo' && { danger: true }) })),
      ...(!run.copy && isElsewhere(run) ? [{ id: 'merge', label: '작업 사본 병합' }] : []),
      ...(later ? [{ id: 'all', label: '커밋 안 한 파일 보기', primary }] : commit),
    ],
  };
}

// 제목 아래 한 줄(line, 글이거나 누를 수 있는 조각들)과, 커밋 버튼이 없어진 자리에 적는 말(state)입니다. done이면 이 실행의 내용을 커밋한 것입니다.
function changesSummary(run, { counts, later, pending, known, record }, { total, secret, groups }) {
  if (running() || sending) return { line: '실행 중입니다. 끝나면 커밋할 수 있습니다.' };
  if (!gitInfo?.isGit || run && isElsewhere(run)) return {};
  if (pending) return { line: '커밋할 파일을 확인하는 중입니다.' };
  if (!known) return {};
  if (later && run) return { line: `파일 ${later}개가 이 실행이 끝난 뒤 다시 바뀌었습니다. 지금 내용은 ‘커밋 안 한 파일’에서 확인하고 커밋하세요.` };
  const { committed = 0, changed = 0, undone = 0 } = groups;
  const parts = commitParts({ total, ready: counts.ready, check: counts.check, secret: Math.max(counts.secret, secret), blocked: counts.blocked, committed, changed, undone });
  const line = parts.length ? { total, parts } : '';
  if (!run || counts.ready || counts.check) return { line };
  if (changed === total) return { state: '커밋할 변경 없음', line: workGone(record) ? goneText : '지금 파일이 이 실행의 결과와 다릅니다.' };
  if (!committed) return { line, ...((changed || groups[''] > 0) && { state: '커밋할 변경 없음' }) };
  const commits = commitsOf(run);
  if (changed) return { state: '커밋할 변경 없음', line };
  return { state: commits.length > 1 ? `커밋 ${commits.length}개` : ['커밋함', ...commits].join(' '), done: true, line: committed === total ? '' : line };
}

// 호스트가 실행마다 이름을 적어 두는 파일 수입니다. 이보다 많으면 나머지는 수만 압니다.
const listedMax = 250;

// 파일마다 커밋할 수 있는지(group)와 그 까닭(check)을 붙입니다. 바뀐 것이 없는 실행의 파일은 커밋한 것이거나, 지금 내용이 실행의 결과와 다른 것입니다.
function markFiles(files, run, { rows, own, known, record }) {
  const row = byName(rows.flatMap(item => item.paths.map(path => ({ path, item }))));
  const facts = byName(own || []);
  const stamps = stampsNow();
  const settled = known && run && !isElsewhere(run);
  const after = file => {
    const halves = file.paths.map(path => facts.get(path)).filter(Boolean);
    if (halves.some(half => half.commits?.length)) return 'committed';
    if (halves.some(half => half.changed)) return 'changed';
    return record && !record.old || commitsOf(run).length ? 'committed' : '';
  };
  return files.map(file => {
    if (file.undone) return { ...file, group: 'undone' };
    const { why } = row.get(file.path)?.item || row.get(file.from)?.item || {};
    const group = why === undefined ? (settled ? after(file) : '') : needsCheck(why) ? 'check' : why || 'ready';
    return { ...file, group, check: checkNote(why, runName(run)), stamps: stamps(file.paths) };
  });
}

// 목록에 없는 파일도 수에는 넣습니다. 결과 카드와 상단 바가 말하는 수와 어긋나지 않습니다. 비밀 파일이라고는 그렇게 알려 준 만큼만 말합니다.
// 한 화면에는 커밋 창이 한 번에 담는 만큼만 이어 붙입니다. 넘치면 커밋할 수 있는 파일을 먼저 보입니다.
function filesOf(run, standing) {
  const { record, rows } = standing;
  const plain = room.demo || !room.workspace ? [] : run ? joinPairs(runFiles(run, record?.files), rows) : openFiles(rows);
  const all = orderFiles(markFiles(plain, run, standing));
  const undone = all.filter(file => file.undone).length;
  const listed = all.length - undone;
  // 예전 실행의 결과는 이름을 바꾼 파일을 두 개로 셌습니다.
  const paired = new Set((run?.outcome?.files?.list || []).filter(file => file.renamedFrom).map(file => file.path));
  const twice = run ? all.filter(file => file.from && !file.undone && !paired.has(file.path)).length : 0;
  const missing = !all.length ? 0 : run ? Math.max(0, changedCount(run.outcome?.files) - listed - twice) : Math.max(0, changeTotal(gitInfo) - listed);
  const told = (record?.unrecorded || []).filter(file => file.hidden).length;
  const secret = run ? Math.min(missing, record || listed >= listedMax ? told : missing) : 0;
  const pending = file => ['ready', 'check'].includes(file.group);
  const files = withinLimit([...all.filter(pending), ...all.filter(file => !pending(file))]);
  const groups = {};
  for (const { group = '' } of all) groups[group] = (groups[group] || 0) + 1;
  return { files: files.length < all.length ? orderFiles(files) : all, missing: missing + all.length - files.length, secret, groups, total: all.length + missing };
}

// 제목은 이 실행이 끝낸 일이고, 끝낸 작업이 없으면 시킨 말의 첫 줄입니다. 파일의 수는 그 아래 둘째 줄에 적습니다.
function changesHeading(run, total) {
  const count = total ? `파일 ${total}개` : run ? '바뀐 파일 없음' : '변경 없음';
  if (!run) return { title: '커밋 안 한 파일', count };
  const [first, ...rest] = finishedTitles(room, run);
  const title = first || requestLine(run.request) || '이 실행이 바꾼 파일';
  return { title: rest.length ? `${title} 외 ${rest.length}개` : title, count };
}

function changesModel(run) {
  const standing = standingOf(run);
  const found = filesOf(run, standing);
  const { files, missing, secret, total } = found;
  const { actions, macText } = changeActions(run, standing);
  const chosen = shownRun();
  const copy = run && isElsewhere(run) ? '작업 사본 · ' + run.worktree : '';
  const { undone = 0 } = run?.undo || {};
  const summary = files.length ? changesSummary(run, standing, found) : {};
  const { added, removed } = run?.outcome?.files || {};
  const warned = files.length && !standing.later && !running() ? standing.earlier : [];
  const notes = files.length ? [
    secret && !summary.line?.parts?.some(({ key }) => key === 'secret') && `비밀 정보가 들어 있을 수 있는 파일 ${secret}개는 목록에 없습니다.`,
    missing > secret && `그 밖의 파일 ${missing - secret}개는 목록에 없습니다.`,
    studioPage && '파일 내용은 하나씩 열 수 있습니다. 열 때마다 Mac에서 허용해야 합니다.',
    studioPage && undone && !found.groups.undone && `되돌린 파일 ${undone}개는 목록에 없습니다.`,
  ] : [run ? noChangesText(run) : '커밋하지 않은 변경이 없습니다.'];
  return {
    key: room.id + ':' + (run?.id || ''),
    ...changesHeading(run, total),
    // 여기 보이는 내용보다 커밋에 더 많이 담깁니다. 어느 파일인지 말하고, 합친 내용을 보이는 화면의 그 파일로 보냅니다.
    warning: warned.length && run ? { text: `${warned[0].split('/').at(-1)}${warned.length > 1 ? ` 외 ${warned.length - 1}개` : ''}에 이 실행 전부터 있던 변경이 있습니다. 커밋하면 함께 들어갑니다.`, label: '합친 내용 보기', path: warned[0] } : null,
    state: summary.state || '', done: Boolean(summary.done), line: summary.line || '', review: run && files.length ? reviewCount(run.reviewProgress) : '', actions, info: Boolean(run),
    files, note: [...notes, copy, macText].filter(Boolean).join(' '),
    // 목록이 잘렸으면 보이는 파일의 합은 전체의 합이 아닙니다. 실행의 결과가 센 합을 씁니다.
    ...(Number.isFinite(added) && Number.isFinite(removed) && { totals: { added, removed } }), partial: missing > secret,
    scopes: chosen && gitInfo?.isGit && (changeTotal(gitInfo) || !run) ? [
      { id: 'run', label: `이 실행 ${run ? total : filesOf(chosen, standingOf(chosen)).total}`, pressed: Boolean(run) },
      { id: 'all', label: `커밋 안 한 파일 ${changeTotal(gitInfo)}`, pressed: !run },
    ] : [],
    undoing: undone,
    revision: JSON.stringify([run?.undo, gitMark(), diffReviewUi.getComments(room.id).length]),
  };
}

// 변경 보기가 보이는 동안에는 패널을 넓히고, 같은 버튼이 둘이 되지 않게 결과 카드의 버튼을 줄입니다.
function syncChangesPanel() {
  // 패널이나 변경 보기가 막 나타났으면, 그것을 연 손짓의 나머지가 새 버튼을 누르지 않게 합니다.
  const at = !inspectorOpen() ? '' : studioTab === 'history' && !$('studio-run-detail').hidden ? 'changes' : 'panel';
  if (at && at !== panelAt && panelAt !== 'changes') guard.rest($('inspector'));
  panelAt = at;
  const shown = Boolean(room) && inspectorOpen() && studioTab === 'history' && !$('studio-run-detail').hidden && changesUi.hasFiles();
  if (document.body.classList.contains('reads-changes') !== shown) {
    document.body.classList.toggle('reads-changes', shown);
    usePanelWidth(shown ? changesWidthKey : inspectorWidthKey);
  }
  const reading = !shown ? '' : changesRun()?.id || 'all';
  if (reading === readingChanges) return;
  readingChanges = reading;
  if (reading) changesUi.look();
  if (!room) return;
  for (const model of runCardModels().values()) runCards.render(model);
  markChangesKey();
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

for (const [textId, toggleId] of [['studio-run-request', 'studio-run-request-toggle'], ['studio-notes-preview', 'studio-notes-toggle']]) {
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

// 실행 기록의 머리 줄입니다. 상태는 카드·사이드바와 같은 그림과 말로 적습니다.
function renderRunMeta(element, run) {
  const duration = Date.parse(run.endedAt) - Date.parse(run.startedAt);
  const facts = [runModeName(run), runDate(run.startedAt), duration >= 0 ? '소요 ' + elapsedLabel(duration) : ''];
  element.replaceChildren(createStateMark(recordStateKey(run), { size: 14 }), node('span', '', facts.filter(Boolean).join(' · ')));
}

// 실행 기록 한 줄의 상태입니다. 답이나 계획 확인을 기다리는 것은 마지막 실행뿐입니다.
function recordStateKey(run) {
  const latest = run.id === room.run?.id;
  return latest ? openStateKey(run, { plan: Boolean(room.pendingPlan || room.plan?.status === 'pending') }) : pastStateKey({ ...run, awaitingReply: false });
}

// run은 보고 있던 실행입니다. 있으면 그 화면으로 돌아갈 범위 버튼을 남깁니다.
function showUncommitted(path, run) {
  changesOpener = document.activeElement;
  selectedRunId = run?.id || '';
  uncommittedShown = true;
  setInspectorOpen(true);
  setStudioTab('history');
  renderHistory();
  if (path) changesUi.go(path, { focus: true });
  else changesUi.focusTitle();
}

// 실행 전부터 있던 변경처럼, 파일을 읽는 데는 필요 없지만 목록이 어떻게 나왔는지 알려 주는 말입니다.
function runChangesText(run) {
  const { changes } = run;
  const commits = commitsOf(run);
  return [
    commits.length > 0 && `커밋${commits.length > 1 ? ` ${commits.length}개` : ''}: ${commits.join(', ')}.`,
    Number(changes?.preexisting) > 0 && `실행 전부터 커밋하지 않은 파일이 ${changes.preexisting}개 있었습니다.`,
    changes?.metadataOnly && '일부 파일은 크기와 시각만 비교했습니다.',
  ].filter(Boolean).join(' ');
}

function renderStudioRunDetail() {
  const run = shownRun();
  const opened = Boolean(run) || showsUncommitted();
  if (!opened) changesUi.collapse();
  $('studio-run-detail').hidden = !opened;
  $('history-section').hidden = opened;
  if (opened) {
    if (run) {
      renderRunMeta($('studio-run-meta'), run);
      statusText($('studio-run-changes'), runChangesText(run));
      setRequestText($('studio-run-request'), $('studio-run-request-toggle'), run.request || '');
      renderReviewProgress($('studio-run-review'), run);
      renderRunTasks(run, $('studio-run-tasks'));
    }
    const model = changesModel(changesRun());
    // 방금 되돌린 파일은 기록을 읽은 뒤에야 다시 나타납니다. 그 잠깐 사이에 읽던 파일을 치우지 않습니다.
    if (!undoRecords.get(changesRun()?.id)?.loading || !changesUi.shows(model.key)) changesUi.render(model);
  }
  syncChangesPanel();
}

function renderHistory() {
  const history = (room?.history || []).slice(-24);
  const countEl = $('history-count');
  countEl.hidden = !history.length;
  countEl.textContent = String(history.length);
  $('history-empty').hidden = history.length > 0;
  if (selectedRunId && !byId(history, selectedRunId)) selectedRunId = '';
  const list = $('history');
  const uncommitted = changeTotal(gitInfo);
  const signature = JSON.stringify([selectedRunId, uncommitted, history.map(run => [run.id, recordStateKey(run)])]);
  if (signature !== list.dataset.signature) {
    list.dataset.signature = signature;
    const rows = history.toReversed().map(run => {
      const item = node('li');
      const row = button('history-card' + (selectedRunId === run.id ? ' is-selected' : ''), undefined, () => openRunRecord(run));
      const line = node('span', 'history-main');
      const status = node('span', 'history-status');
      status.append(createStateMark(recordStateKey(run), { size: 13 }));
      line.append(node('strong', 'history-request', unquoted(run.request) || modeNames[run.mode]), status);
      const changes = run.changes?.kind === 'git' ? '변경 ' + run.changes.files.length + '개' : '';
      row.append(line, node('span', 'history-meta', [runDate(run.startedAt), changes].filter(Boolean).join(' · ')));
      item.append(row);
      return item;
    });
    if (uncommitted) {
      const row = button('history-card', undefined, () => showUncommitted());
      row.append(node('strong', 'history-request', '커밋하지 않은 변경'), node('span', 'history-meta', `파일 ${uncommitted}개`));
      const item = node('li');
      item.append(row);
      rows.unshift(item);
    }
    list.replaceChildren(...rows);
  }
  renderStudioRunDetail();
}

function roomFeedEntries() {
  const receipts = sessionMail.feed();
  const entries = receipts.length ? room.messages.slice() : room.messages;
  for (const item of receipts) {
    const after = entries.findLastIndex(m => m.at <= item.at);
    entries.splice(after + 1,0,item);
  }
  const replies = taskReplies(entries);
  return replies.length ? [...entries, ...replies] : entries;
}
// 작업의 답을 작업 대화에만 쌓는 호스트에서도 공용 대화에 작업마다 답이 하나 보이게 합니다: 쓰는 중인 답과, 결과를 남기지 못하고 멈춘 답입니다.
// 있던 작업에 이어서 지시한 실행은 그 지시가 공용 대화에 있을 때만 여기에 둡니다.
function taskReplies(entries) {
  const run = room.run;
  if (!run?.taskIds?.length) return [];
  const live = running();
  const created = new Set(runTasks(run, room.tasks));
  const shown = id => entries.findLast(item => item.id === id);
  return run.taskIds.flatMap(id => {
    const task = taskById(id);
    const reply = task && taskTurn(task, run);
    if (!reply || (live ? !reply.pending : !reply.text) || shown(reply.id) || taskResult(task, run)) return [];
    const asked = task.messages.findLast(item => item.author === 'user');
    if (!created.has(task) && !(asked && shown(asked.id))) return [];
    // 원본에 도착하는 실시간 변경을 그대로 읽습니다.
    return [{ ...reply, taskId: id, get text() { return reply.text; }, get trace() { return reply.trace; } }];
  });
}
function renderFullAccessToggle() {
  permissionMenu?.sync();
  syncPermissionRow();
}
// 입력창이 한 줄이면 권한 단추가 없으므로 + 단추의 표시와 그 목록의 줄이 지금 권한을 알립니다. 넓은 권한은 색과 점으로 함께 알립니다.
function syncPermissionRow() {
  const from = $('composer-full-access'), plus = $('composer-tools-trigger');
  $('permission-row').hidden = from.hidden;
  $('permission-row-state').textContent = $('composer-full-access-label').textContent;
  for (const mark of ['is-on', 'needs-check']) plus.classList.toggle(mark, !from.hidden && from.classList.contains(mark));
  plus.setAttribute('aria-description', from.hidden ? '' : from.getAttribute('aria-label') || '');
}
$('permission-row').onclick = () => {
  const plus = $('composer-tools-trigger');
  closeComposerTools();
  // 고르거나 닫은 뒤 초점이 돌아올 자리입니다.
  plus.focus();
  $('permission-menu').showPopover({ source: plus });
};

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

// 세션이 하나도 없을 때의 첫 화면입니다. 지운 세션의 대화·패널·권한은 .no-session이 한꺼번에 가립니다.
function renderWelcome() {
  document.body.classList.add('no-session');
  $('room-title').textContent = 'Quorum';
  $('empty-state').hidden = true;
  $('welcome').hidden = false;
  for (const id of ['mail-direction', 'demo-tag', 'git-branch-pill', 'open-settings']) $(id).hidden = true;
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
    if (link && !link.late && !engineReady(link)) row.append(button('quiet-button', '연결하기', showUsage));
    return row;
  }));
}

// 화면을 부분마다 따로 그립니다. 한 부분이 실패해도 입력창과 중단 버튼을 포함한 나머지는 그려집니다.
function draw(part, paint) {
  try { paint(); } catch (error) { reportFault(part, error); }
}
// 같은 오류는 한 번만 조용히 알립니다. 기록은 백업·진단 창에 남습니다.
function reportFault(part, error, { quiet = false } = {}) {
  console.error(error);
  if (!recordFault(part || '동작', error) || quiet || toastWaiting) return;
  showAppToast({
    kind: 'error', action: { label: '새로고침', run: () => location.reload() },
    ...(part ? { title: '화면 일부를 표시하지 못했습니다', body: `‘${part}’ 부분입니다. 나머지는 계속 쓸 수 있습니다.` }
      : { title: '화면에서 오류가 났습니다', body: '방금 한 동작이 끝나지 않았을 수 있습니다. 새로고침한 뒤 다시 시도하세요.' }),
  });
}
window.addEventListener('error', event => { if (event.error) reportFault('', event.error); });
window.addEventListener('unhandledrejection', ({ reason }) => {
  // 요청이 실패한 것은 화면 오류가 아니므로 기록만 합니다.
  const broken = [TypeError, ReferenceError, RangeError].some(kind => reason instanceof kind) && reason.code !== 'OFFLINE' && !/fetch|network|load failed/iu.test(reason.message);
  reportFault('', reason, { quiet: !broken });
});
// 화면 오류 끝

function render(force = false) {
  if (opening) return;
  if (!room) return renderWelcome();
  document.body.classList.remove('no-session');
  $('welcome').hidden = true;
  noteProjectAccess();
  const scroll = $('scroll');
  const follow = force || followsEnd(scroll);
  $('room-title').textContent = room.name;
  draw('세션 메시지', sessionMail.sync);
  roomTitleEdit?.sync?.();
  $('demo-tag').hidden = !room.demo;
  draw('연결 점검', preflight.sync);
  draw('GitHub 계정', renderGhAccountControls);
  $('open-settings').hidden = room.demo;
  // 기록은 생긴 뒤에만 메뉴에 둡니다.
  $('open-decisions').hidden = !room.messages.some(entry => entry.quorum);
  $('open-reputation').hidden = !modelReputation.length;
  draw('Git', () => gitQuickbarUi?.sync?.());
  draw('변경 검토', () => diffReviewUi?.renderReviewBar?.(room.id));
  draw('터미널', () => { terminalUi?.sync?.(); syncTerminalToggle(); });
  $('open-project-access').hidden = !readOnlyProject();
  const detail = room.demo ? '실제 에이전트 호출 없이 협업을 체험해 보세요.' : room.workspace || '프로젝트 폴더가 지정되지 않았습니다.';
  $('workspace-detail').textContent = room.workspace && !room.demo ? shortPath(room.workspace) : detail;
  $('workspace-detail').title = room.workspace || '';
  $('workspace-detail').classList.toggle('is-path', Boolean(room.workspace && !room.demo));
  const entries = roomFeedEntries();
  $('empty-state').hidden = entries.length > 0;
  $('day-divider').hidden = true;
  draw('모델', renderRoomModels);
  draw('팀', renderMembers);
  draw('작업', renderTasks);
  draw('실행 기록', renderHistory);
  draw('승인 요청', () => renderMcpPermissions('room-mcp-permissions'));
  draw('허용한 도구', renderMcpAllowed);
  draw('입력창', renderComposer);
  draw('코드', () => codeUi?.sync(studioTab));
  ensureRoomMemory();
  draw('대화', () => renderFeed($('messages'), entries, scroll, follow, undefined, true, undefined, runCardModels()));
  markChangesKey();
  draw('계획', () => renderPlan(follow));
  draw('작업 대화', renderTask);
  syncStateJump();
  // 막대에 적을 요청은 대화가 놓인 자리를 보고 고릅니다.
  draw('요청', requests.render);
  updateJumpLatest();
}

// 키보드가 올라와 대화가 짧아져도, 끝을 보고 있었으면 마지막 줄을 계속 보여 줍니다. 마우스로 창을 줄일 때는 보던 곳을 옮기지 않습니다.
let chatHeight = 0;
new ResizeObserver(([{ target }]) => {
  const lost = chatHeight - target.clientHeight;
  chatHeight = target.clientHeight;
  if (lost > 0 && touchScreen.matches && target.scrollHeight - target.scrollTop - chatHeight - lost < 80) target.scrollTop = target.scrollHeight;
}).observe($('scroll'));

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
  if (['activity', 'stall'].includes(delta.type)) scheduleLiveRender();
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
    if (!room || opening) return;
    if (whole) {
      render();
      return;
    }
    const scroll = $('scroll');
    const feed = $('messages');
    draw('대화', () => {
      if (!patchLiveFeed(feed, scroll)) renderFeed(feed, roomFeedEntries(), scroll, false, undefined, true, undefined, runCardModels());
    });
    draw('진행 표시', renderRunStrip);
    draw('팀', renderMembers);
    draw('작업 대화', () => renderTask(false, true));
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

// 호스트는 연결마다 15초에 한 번 신호를 보냅니다. 그보다 오래 조용한 연결은 끊긴 것이므로 새로 잇습니다.
const streamQuiet = 16_000;
async function recoverLiveConnection({ rejoin = true } = {}) {
  if (staticPreview || (!room && !opening)) return;
  const now = Date.now();
  if (now - lastRecoverAt < 1500) return;
  lastRecoverAt = now;
  const targetId = room?.id;
  try {
    const ver = await api('/api/version').catch(() => null);
    if (ver?.version && handleServerVersion(ver.version, { autoReloadIfClean: true })) return;
    const [nextRooms, latestRoom] = await Promise.all([
      api('/api/rooms').catch(() => null),
      targetId && api(route(targetId)).catch(() => null),
    ]);
    if (Array.isArray(nextRooms)) {
      replaceRooms(nextRooms);
      if (room && !opening && !byId(rooms, room.id)) return await openNextRoom();
    }
    const previous = room;
    if (takeRoom(latestRoom)) {
      render();
      tellOpenRoom(previous);
    }
    reopenLost();
    if (rejoin && targetId && room?.id === targetId && (!stream || stream.readyState !== EventSource.OPEN || Date.now() - lastStreamBeat > streamQuiet)) {
      stream?.close();
      connectRoom(targetId);
    }
  } catch {}
}

// 연결이 끊긴 동안 바뀐 세션은 한꺼번에 옵니다. 가장 급한 소식 하나만 알리고 나머지는 사이드바와 제목의 수로 남깁니다.
function replaceRooms(next) {
  roomsRead = true;
  const news = next.filter(item => item.id !== room?.id).map(item => sessionNotice(byId(rooms, item.id), item)).filter(Boolean);
  rooms = next.map(withSeen);
  renderRooms();
  settleAttention();
  const urgent = mostUrgent(news.map(notice => notice.key));
  if (news.length) tellOtherRoom(news.find(notice => notice.key === urgent) || news[0]);
}

// ---------------------------------------------------------------------------------------------
// 알림: 화면 알림 한 줄, 소리 한 번, 데스크톱 알림, 탭 제목과 앱 아이콘의 수

let toastTimer = 0;
// 알림이 스스로 닫힐 때까지 보여 줄 남은 시간(ms)입니다.
let toastLeft = 0;
let toastAction = null;
// 다른 세션의 알림이면 그 세션의 id입니다. 그 세션을 열면 닫습니다.
let toastRoom = '';
// 사용자를 기다리는 다른 세션의 알림이면 그 세션의 id입니다. 열거나 해결될 때까지 닫지 않습니다.
let toastWaiting = '';
// 목록이나 패널이 대화를 덮은 동안에는 알림이 보이지 않으므로 시간을 세지 않습니다. 닫으면 남은 시간만큼 보입니다.
const toastTick = 500;
function countToast() {
  toastTimer = setTimeout(() => {
    if (!drawers.current()) toastLeft -= toastTick;
    if (toastLeft > 0) countToast();
    else hideAppToast();
  }, toastTick);
}
function hideAppToast() {
  clearTimeout(toastTimer);
  toastAction = null;
  toastRoom = toastWaiting = '';
  $('app-toast').hidden = true;
}
// state는 세션의 상태(run-state.js)이고, 그 밖의 안내는 kind로 그림을 고릅니다. 기다리는 세션의 알림과 답이 필요한 안내(stay)는 스스로 닫히지 않습니다.
function showAppToast({ kind = 'done', state = kind === 'error' ? 'failed' : 'done', title = '', body = '', action = null, from = '', waiting = '', stay = Boolean(waiting) } = {}) {
  const el = $('app-toast');
  clearTimeout(toastTimer);
  const icon = createStatusIcon(state, 16);
  icon.classList.add('app-toast-icon');
  el.querySelector('.app-toast-icon')?.remove();
  if (state !== 'idle') el.prepend(icon);
  statusText($('app-toast-title'), title);
  statusText($('app-toast-text'), body);
  toastAction = action;
  toastRoom = from;
  toastWaiting = waiting;
  const act = $('app-toast-view');
  act.hidden = !action;
  if (action) statusText(act, action.label);
  el.hidden = false;
  toastLeft = 7500;
  if (!stay) countToast();
}
$('app-toast-close').addEventListener('click', hideAppToast);
$('app-toast-view').addEventListener('click', () => {
  const action = toastAction;
  hideAppToast();
  action?.run();
});

// 화면 읽기 프로그램에 한 번 읽어 줄 말입니다. 같은 말이 이어져도 다시 읽도록 새 요소로 바꿉니다.
const speak = text => { if (text) $('announcer').replaceChildren(node('span', '', text)); };

// 소식 하나에 소리는 한 번입니다. Mac이 직접 알림을 보내도록 켜 두었으면 소리와 데스크톱 알림을 그쪽에 맡깁니다.
function ring(notice) {
  if (nativeNotificationsOn) return;
  if (needsUser(notice.key)) soundUi.playAttention();
  else soundUi.playCompletion();
  if (!document.hidden || !notifyEnabled || typeof Notification !== 'function' || Notification.permission !== 'granted') return;
  try {
    const alert = new Notification(notice.title, { body: notice.body, tag: 'quorum-' + notice.id, silent: true });
    alert.onclick = () => { window.focus(); alert.close(); openNotice(notice.id); };
  } catch {}
}

function showNotice(notice, action) {
  const waits = needsUser(notice.key);
  // 기다리는 세션의 알림을 덜 급한 소식이 덮지 않게 합니다.
  if (toastWaiting && !waits) return;
  const from = notice.id === room?.id ? '' : notice.id;
  showAppToast({ state: notice.key, title: notice.title, body: notice.body, action, from, waiting: waits ? from : '' });
}

function tellOtherRoom(notice) {
  ring(notice);
  showNotice(notice, { label: '열기', run: () => openNotice(notice.id) });
}

// 열린 세션은 결과가 이미 보이면 화면 알림을 겹쳐 띄우지 않고, 화면 읽기 프로그램에만 말합니다. previous는 바뀌기 전 모습입니다.
function tellOpenRoom(previous) {
  const notice = sessionNotice(previous, room);
  const replied = replyNews(previous, room);
  if (notice) ring(notice);
  // 승인 요청은 입력창 바로 위의 카드가 늘 보여 주고 읽어 줍니다.
  const ending = notice?.key === 'approval' ? null : notice;
  if (!ending && !replied) return;
  const { id } = room;
  afterLiveRender(() => {
    if (room?.id !== id || (opening && !ending)) return;
    const away = Boolean(ending) && (Boolean(opening) || !latestOnScreen());
    if (away) showNotice(ending, { label: '결과 보기', run: () => openNotice(id) });
    const silent = away || !ending || (replied && ending.key === 'answered');
    speak([replied, silent ? '' : ending.body].filter(Boolean).join(' '));
  });
}

// 알림에서 연 다른 세션도 읽지 않은 결과면 그 요청부터 보입니다.
async function openNotice(id) {
  if (id === room?.id && !opening) return showLatest();
  if (!await selectRoom(id)) return;
  if (foundMessage?.unread) foundMessage.item.focus({ preventScroll: true });
  else showLatest();
}

// 대화의 항목이 절반 이상 보이는지입니다. least(px)를 주면 그만큼만 보여도 됩니다.
function onScreen(item, least = Infinity) {
  const box = item?.getBoundingClientRect();
  if (!box) return false;
  const view = $('scroll').getBoundingClientRect();
  const visible = Math.min(view.bottom, box.bottom) - Math.max(view.top, box.top);
  return visible > 0 && visible >= Math.min(least, box.height / 2, view.height / 2);
}
// 마지막 항목은 결과 카드나 답입니다.
const latestOnScreen = () => onScreen($('messages').lastElementChild);
function showLatest() {
  const item = $('messages').lastElementChild;
  if (!item) return;
  item.tabIndex = -1;
  item.focus({ preventScroll: true });
  $('scroll').scrollTop = $('scroll').scrollHeight;
}

let badgeCount = 0;
// 탭 제목과 설치한 앱의 아이콘에 볼 일이 있는 세션의 수를 적습니다. 그 세션을 열었으면 그 세션의 알림은 할 일을 마쳤습니다.
function renderAttention() {
  if (toastRoom && toastRoom === room?.id) hideAppToast();
  const waiting = waitingCount(rooms);
  const title = pageTitle(opening ? { name: byId(rooms, opening.id)?.name, waiting }
    : { name: room?.name, state: currentStateKey(), stage: running() ? runStageText(room.run) : '', waiting });
  if (document.title !== title) document.title = title;
  if (waiting === badgeCount) return;
  badgeCount = waiting;
  const shown = waiting ? navigator.setAppBadge?.(waiting) : navigator.clearAppBadge?.();
  shown?.catch(() => {});
}
// 목록이 바뀌면 수를 고치고, 이미 보았거나 해결된 세션의 알림을 거둡니다.
function settleAttention() {
  renderAttention();
  if (!toastWaiting) return;
  const row = byId(rooms, toastWaiting);
  if (row?.seen === true || row?.settled === true || !needsUser(sessionStateKey(row))) hideAppToast();
}

// 이 화면에서 본 결과입니다(세션 id → 그 실행이 끝난 시각). 호스트의 소식이 늦어도 바로 읽은 것으로 그립니다.
// 본 것을 적어 두지 않는 호스트(seen 없음)의 결과는 정리할 방법도 없으므로, 예전처럼 본 뒤에는 이 화면의 수에서 뺍니다.
const seenHere = new Map();
const withSeen = row => (seenHere.has(row.id) && seenHere.get(row.id) === row.updatedAt
  ? { ...row, [typeof row.seen === 'boolean' ? 'seen' : 'settled']: true } : row);
// 화면을 연 뒤 아직 아무것도 누르지 않았으면 읽은 것이 아닙니다. 앱을 켜면 마지막 세션이 저절로 열립니다.
const untouched = () => navigator.userActivation?.hasBeenActive === false;
// 보고 있는 세션의 결과를 본 것으로 적습니다. 새 결과 표시만 사라지고, 해결하지 않은 일은 목록에 남습니다. 결과를 정리하는 일(settleRun)과 다릅니다.
function markSeen() {
  const row = byId(rooms, room?.id);
  if (!row || opening || row.demo || row.seen === true || staticPreview || running() || untouched() || !document.hasFocus()) return;
  if (row.seen === undefined && (!needsLook(row) || waitsForAnswer(sessionStateKey(row)))) return;
  seenHere.set(row.id, row.updatedAt);
  rooms = rooms.map(withSeen);
  renderRooms();
  settleAttention();
  if (typeof row.seen === 'boolean' && room.run?.id) api(route() + '/seen', { runId: room.run.id }).catch(() => {});
}
window.addEventListener('focus', markSeen);
const touches = ['pointerdown', 'pointerup', 'keydown'];
function firstTouch() {
  if (untouched()) return;
  for (const type of touches) window.removeEventListener(type, firstTouch, true);
  markSeen();
}
for (const type of touches) window.addEventListener(type, firstTouch, true);

// 새 결과를 표시하기 시작한 때입니다. 한 번만 적습니다. 이것이 없으면 업데이트한 날 지난 세션이 모두 새것으로 보입니다.
const unreadSince = (() => {
  const now = new Date().toISOString();
  try {
    const kept = localStorage.getItem('quorum:unread-since');
    if (Date.parse(kept)) return kept;
    localStorage.setItem('quorum:unread-since', now);
  } catch {}
  return now;
})();
// 목록을 닫아 둔 화면에서는 여는 단추가 해결하지 않은 세션의 수를 말합니다.
function renderMenuCount({ count, fresh }) {
  const badge = $('toggle-rooms-count');
  badge.hidden = !count;
  badge.classList.toggle('is-new', fresh > 0);
  if (badge.textContent !== String(count)) badge.textContent = count;
  $('toggle-rooms').setAttribute('aria-label', '사이드바 열기' + (count ? `, 확인 필요 ${count}개` : ''));
}

const notifyOfferKey = 'quorum:notify-offered';
const longRunMs = 120_000;
let notifyOffered = (() => { try { return localStorage.getItem(notifyOfferKey) === '1'; } catch { return true; } })();
const desktopPermission = () => (typeof Notification === 'function' ? Notification.permission : window.quorumNativeClassic ? 'default' : 'denied');
// 실행이 2분을 넘기면 데스크톱 알림을 한 번만 권합니다. 켜는 일은 알림 스위치를 누른 것과 같은 확인을 거칩니다.
function offerNotifications() {
  if (notifyOffered || !running() || document.hidden || !$('app-toast').hidden || staticPreview || studioPage) return;
  if (!(Date.now() - Date.parse(room.run.startedAt) >= longRunMs) || nativeNotificationsOn || notifyEnabled || desktopPermission() === 'denied') return;
  notifyOffered = true;
  try { localStorage.setItem(notifyOfferKey, '1'); } catch {}
  showAppToast({
    state: 'idle', stay: true, title: '실행이 2분을 넘었습니다', body: '알림을 켜면 끝나거나 확인이 필요할 때 데스크톱으로 알려 드립니다.',
    action: { label: '알림 켜기', async run() {
      await $('toggle-notify').onclick();
      showAppToast(notifyEnabled
        ? { title: '데스크톱 알림을 켰습니다', body: '언제든 다시 끌 수 있습니다.' }
        : { kind: 'error', title: '알림을 켜지 못했습니다', body: '브라우저 설정에서 이 화면의 알림을 허용한 뒤 다시 켜세요.' });
    } },
  });
}

// 서버는 같은 프로젝트의 다른 세션이 바뀔 때도 열린 세션의 전체 내용을 다시 보냅니다. 내용이 같으면 다시 그리지 않습니다.
let streamed = { data: '', room: null };
// 소식을 주는 연결만 끊겼으면 다시 이어질 때까지 대화와 목록을 read(ms)마다 읽습니다. 요청에는 답하고 있으므로 화면에는 적지 않습니다.
// 브라우저는 끊긴 연결만 스스로 다시 잇습니다. 오류로 답한 연결은 first에서 longest까지 두 배씩 늘려 가며 다시 잇습니다.
const streamRetry = { read: 5000, first: 1000, longest: 8000 };
let streamWait = streamRetry.first;
let streamTimer = 0;
let streamReads = 0;
function endStreamReads() {
  clearInterval(streamReads);
  streamReads = 0;
}
async function rejoinRoom(connection, id) {
  const allowed = !window.quorumNativeClassic || await refreshNativeSession().catch(() => true);
  if (stream !== connection) return;
  if (allowed) return connectRoom(id);
  endStreamReads();
  composerError = '브라우저 연결이 해제됐습니다. 새로고침한 뒤 다시 연결하세요.';
  renderComposer();
}
function connectRoom(id) {
  clearTimeout(streamTimer);
  const connection = new EventSource(authUrl(route(id) + '/events'));
  stream = connection;
  lastStreamBeat = Date.now();
  const beat = () => {
    lastStreamBeat = Date.now();
    hostLink.beat();
  };
  hostLink.open();
  connection.onopen = () => {
    if (stream !== connection) return;
    streamWait = streamRetry.first;
    endStreamReads();
    runCards.online();
  };
  connection.addEventListener('server-info', event => {
    if (stream !== connection) return;
    beat();
    readRooms(connection);
    reopenLost();
    try {
      const info = JSON.parse(event.data);
      handleServerVersion(info?.version);
    } catch {}
  });
  connection.addEventListener('ping', () => {
    if (stream === connection) beat();
  });
  connection.addEventListener('room', event => {
    if (stream !== connection) return;
    beat();
    if (event.data === streamed.data && streamed.room === room) return;
    const previous = room;
    const wasRunning = running();
    room = JSON.parse(event.data);
    streamed = { data: event.data, room };
    if (acceptedRun?.id === room.run?.id) acceptedRun = undefined;
    scheduleLiveRender(true, promptRoomRender(previous, room));
    tellOpenRoom(previous);
    markSeen();
    if (!wasRunning || running()) return;
    fetchReputation();
    if (room.demo || !room.workspace) return;
    if (room.run?.status === 'done') previewUi?.reloadIfInteractive();
    fetchGitInfo(room.id);
  });
  connection.addEventListener('room-delta', event => {
    if (stream === connection) {
      beat();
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
    if (stream !== connection) return;
    const summary = JSON.parse(event.data);
    const notice = summary.id === room?.id ? null : sessionNotice(byId(rooms, summary.id), summary);
    updateRoomSummary(summary);
    sessionMail.sync();
    if (notice) tellOtherRoom(notice);
  });
  connection.addEventListener('room-deleted', event => {
    if (stream !== connection) return;
    const { id: deletedId } = JSON.parse(event.data);
    replaceRooms(rooms.filter(item => item.id !== deletedId));
    if (opening?.id === deletedId) openingGone(deletedId);
    else if (!opening && room?.id === deletedId) openNextRoom();
  });
  connection.addEventListener('storage', event => {
    if (stream === connection) storageUi.setStorageState(JSON.parse(event.data));
  });
  connection.onerror = () => {
    if (stream !== connection) return;
    hostLink.lost();
    streamReads ||= setInterval(() => { if (!hostLink.offline() && !document.hidden) recoverLiveConnection({ rejoin: false }); }, streamRetry.read);
    if (connection.readyState !== EventSource.CLOSED) return;
    hostLink.rest();
    streamTimer = setTimeout(() => rejoinRoom(connection, id), streamWait);
    streamWait = Math.min(streamWait * 2, streamRetry.longest);
  };
}

// 서버는 연결한 뒤에 바뀐 세션만 알려 줍니다. 연결하는 사이에 바뀐 것(새 세션의 첫 실행 등)은 목록을 다시 읽어 맞춥니다.
async function readRooms(connection) {
  const next = await api('/api/rooms').catch(() => null);
  if (stream !== connection || !Array.isArray(next)) return;
  // 기다리는 동안 연결이 더 새 소식을 알려 준 줄은 그대로 둡니다.
  const newer = (shown, row) => (shown?.updatedAt > row.updatedAt ? shown : row);
  replaceRooms(next.map(row => newer(byId(rooms, row.id), row)));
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
  if (window.quorumNativeClassic) projectCliUi.refresh(room?.id === id ? room : null);
  if (!room || room.id !== id || room.demo || !room.workspace) {
    gitInfo = null;
    render();
    return;
  }
  gitRevision += 1;
  const info = await readGit(id);
  if (!info) return;
  gitInfo = info;
  forgetDrawn();
  render();
}
// 그사이 다른 세션을 열었거나 다시 읽기 시작했으면 빈 값입니다.
async function readGit(id) {
  const revision = gitRevision;
  const info = await readGitInfo(() => api(route(id) + '/git-info'), gitInfo);
  if (room?.id !== id || revision !== gitRevision) return null;
  // 이 답의 목록은 40개에서 끊깁니다. 무엇이 남았는지 세려면 모두 있어야 합니다.
  if (info?.isGit && !info.unread && !listsAll(info)) {
    const all = await api(route(id) + '/git-workflow').catch(() => null);
    if (room?.id !== id || revision !== gitRevision) return null;
    if (all?.files && all.changedCount === info.changedCount) Object.assign(info, { files: all.files, leftOut: all.leftOut || info.leftOut });
  }
  return info;
}

// 터미널이나 다른 앱에서 커밋하고 돌아왔을 수 있습니다. 화면이 보이거나 초점을 받으면 다시 읽되 5초에 한 번까지만 하고, 그대로면 아무것도 다시 그리지 않습니다.
const gitPause = 5000;
let gitReadAt = -gitPause, gitTimer = 0;
async function rereadGit() {
  if (document.visibilityState !== 'visible' || gitTimer || !room || room.demo || !room.workspace) return;
  const wait = gitReadAt + gitPause - performance.now();
  if (wait > 0) {
    gitTimer = setTimeout(() => { gitTimer = 0; rereadGit(); }, wait);
    return;
  }
  gitReadAt = performance.now();
  const info = await readGit(room.id);
  if (!info || info.unread || JSON.stringify(info) === JSON.stringify(gitInfo)) return;
  gitInfo = info;
  forgetDrawn();
  render();
}

// 목록을 읽었지만 세션이 하나도 없는 화면(renderWelcome)입니다. 처음 목록을 읽는 동안은 아닙니다.
const onWelcome = () => !room && document.body.classList.contains('no-session');

// 폴더가 없어지거나 돌아온 것은 호스트가 프로젝트 목록을 줄 때 알아냅니다. 그보다 먼저 읽은 세션에는 아직 적혀 있지 않습니다.
function foldersChanged() {
  const paths = new Map(projects.map(project => [project.path, project.status]));
  return rooms.some(item => item.workspace && !item.demo && (paths.get(item.workspace) || 'gone') !== (item.projectStatus || 'ready'));
}

// 프로젝트를 옮기거나 빼고 세션을 복원하면 여러 세션이 한꺼번에 바뀝니다.
async function reloadSessions() {
  const next = await api('/api/rooms').catch(() => null);
  if (!Array.isArray(next)) return;
  replaceRooms(next);
  if (opening) return;
  if (room ? !byId(rooms, room.id) : onWelcome() && rooms.length > 0) await openNextRoom();
  else if (room && byId(rooms, room.id).workspace !== room.workspace) await selectRoom(room.id);
  else renderComposer();
}

// 열려 있던 세션이 없어지면 다음 세션을, 남은 세션이 없으면 첫 화면을 엽니다.
function openNextRoom() {
  return rooms[0] ? selectRoom(rooms[0].id) : leaveRoom();
}

function closeRoomDialogs() {
  for (const dialog of ['task-dialog', 'plan-dialog', 'run-dialog', 'settings-dialog']) if ($(dialog).open) $(dialog).close();
  for (const dialog of document.querySelectorAll('.file-picker')) dialog.close();
}

function leaveRoom() {
  switched += 1;
  clearTimeout(followTimer);
  endOpening();
  stream?.close();
  stream = undefined;
  hostLink.rest();
  endStreamReads();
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

async function selectRoom(id, { runId, atRequest = false, searchRevision, messageId, again = false } = {}) {
  const transition = ++switched;
  const starting = !room;
  const fromSearch = searchRevision !== undefined;
  const current = () => transition === switched && (!fromSearch || searchUi.isCurrent(searchRevision));
  // 검색은 찾은 것이 있을 때만 엽니다. 그 밖에는 답을 기다리지 않고 누른 세션으로 옮깁니다.
  clearTimeout(followTimer);
  // 여는 중인 세션을 또 누르면 하던 요청을 그대로 기다립니다. 새로 물으면 처음부터 다시 기다리게 됩니다.
  // 실행이나 메시지를 찾아 여는 것은 그 요청 뒤에 생긴 것일 수 있어 새로 묻습니다.
  const waiting = !fromSearch && !again && !runId && !messageId && opening?.id === id && opening.answer;
  const answer = waiting || api(route(id)).finally(() => { if (opening?.answer === answer) opening.answer = undefined; });
  if (!fromSearch && (opening || id !== room?.id)) {
    const follow = () => {
      showOpening(id, { write: !starting && !runId && !messageId && !again, chosen: !again, waiting });
      if (opening) opening.answer = answer;
      searchUi.roomChanged();
    };
    if (opening) follow();
    else followTimer = setTimeout(follow, followAfter);
  }
  // 여는 중에 검색에서 고른 것을 열지 못하면 열던 세션을 이어서 엽니다.
  const stay = () => {
    if (fromSearch && transition === switched && opening && !opening.error) selectRoom(opening.id, { again: true });
    return false;
  };
  try {
    const selected = await answer;
    if (!current()) return stay();
    const run = runId && byId(selected.history || [], runId);
    const missingRun = '이 실행 기록을 찾을 수 없습니다.';
    const message = messageId || (atRequest && selected.messages.find(item => item.runId === runId && item.author === 'user')?.id);
    // 실행 기록 결과(runId)에서만 기록이 없을 때 멈춥니다. 세션·메시지 결과는 세션을 엽니다.
    if (fromSearch && runId && !run && !message) {
      searchUi.setRunSearchStatus(missingRun, true);
      return stay();
    }

    clearTimeout(followTimer);
    const switchingRoom = room?.id !== id;
    const wrote = opening?.id === id && opening.wrote;
    if (switchingRoom && opening?.id !== id) draftEntry.leave();
    if (opening && !switchingRoom) backToRoom();
    if (switchingRoom) {
      // 여는 동안에는 입력란이 이미 여는 세션의 것이고, 앞 세션의 글은 누를 때 보관했습니다.
      if (room && !opening) keepDraft(draftScope(room.id, composerTaskId), $('draft').value);
      endOpening();
      stream?.close();
      stream = undefined;
      try { localStorage.setItem(localRoom, id); } catch {}
      composerTaskId = '';
      planScope = '';
      lastPlanId = undefined;
      taskFilter = 'all';
      splitTaskId = '';
      selectedRunId = '';
      uncommittedShown = false;
      composerExtras.resetRoom();
      gitInfo = null;
      $('worktree-select').dataset.signature = '';
      $('computer-use').checked = Boolean(!selected.demo && selected.computerUse);
      clearContinuation();
      // 여는 동안 쓰던 글이면 그대로 둡니다. 다시 넣으면 커서가 끝으로 갑니다.
      if ($('draft').value !== savedDraft(id)) $('draft').value = savedDraft(id);
      togglePanel(null);
      closeRoomDialogs();
    }
    if (switchingRoom) room = selected;
    else takeRoom(selected);
    if (!selected.demo) {
      const key = projectKeyForRoom(selected);
      if (collapsedProjects.delete(key)) saveCollapsedProjects();
    }
    if (acceptedRun?.roomId === id) acceptedRun = undefined;
    composerError = runId && !run ? missingRun : '';
    renderRooms();
    if (switchingRoom) foundMessage = undefined;
    render(switchingRoom);
    // 읽지 않은 결과는 그 요청부터 보입니다. 질문과 답과 카드가 한 화면에 들어오면 더 굴릴 것이 없어 끝이 보입니다.
    const asked = switchingRoom && !message && !run && isUnread(byId(rooms, id) || room, unreadSince) && askedFor(room);
    if (asked) holdMessage(asked.id, true);
    if (switchingRoom) restChat();
    markSeen();
    if (switchingRoom) previewUi?.onRoomChanged(selected);
    if (switchingRoom && !staticPreview) {
      connectRoom(id);
      fetchGitInfo(id);
    }
    if (fromSearch) searchUi.closeIfOpen();
    else if (switchingRoom) searchUi.roomChanged();
    // 찾은 메시지가 접힌 의견 안이면 펼친 뒤 이동합니다.
    if (message) holdMessage(message);
    else if (run) {
      openRunRecord(run, { info: true });
      changesUi.focusTitle();
    }
    else if (!starting && (!wrote || document.activeElement === document.body)) startWriting();
    else if (wrote) guard.again($('draft'));
    return true;
  } catch (error) {
    if (!current()) return stay();
    if (fromSearch) {
      searchUi.setRunSearchStatus(error.status === 404 ? '삭제된 세션입니다. 다른 결과를 고르세요.' : '세션을 열지 못했습니다. 다시 고르세요.', true);
      return stay();
    }
    clearTimeout(followTimer);
    if (!opening && id !== room?.id) showOpening(id);
    if (opening && error.status === 404) await openingGone(id);
    else if (opening) failOpening(error);
    // 보던 세션을 말없이 다시 읽은 것이면 보던 내용이 그대로 있으므로 적지 않습니다.
    else if (runId || messageId) {
      composerError = error.message;
      renderComposer();
    }
    return false;
  }
}

// ---------------------------------------------------------------------------------------------
// 기다리는 동안: 누른 세션을 여는 동안, 열지 못했을 때, Quorum에 닿지 않을 때

// opening은 { id, taskId: 앞 세션에서 쓰던 받는 곳, at: 물은 때, shown: 앞 대화를 가렸는지, slow: 오래 걸리는 중, error, start: 화면을 처음 여는 데 실패함, answer: 기다리는 답 }입니다.
const openingName = () => byId(rooms, opening.id)?.name || 'Quorum';
// 줄과 이름, 입력란이 먼저 따라가고 앞 대화는 busyAfter까지 그대로 둡니다.
function showOpening(id, { write = false, chosen = false, waiting = false } = {}) {
  if (id && id === room?.id) return backToRoom();
  if (!waiting) beginOpening(id);
  // 여는 화면이 이미 나와 있으면 고른 목록을 더 두지 않습니다.
  if (chosen && opening.shown) leaveDrawer();
  // 답을 기다리지 않고 바로 이어 쓰게 합니다. 서랍 뒤의 입력란에는 서랍이 닫힌 뒤에 둡니다.
  if (write && !drawers.current()) {
    opening.wrote = true;
    startWriting();
  }
}
function beginOpening(id) {
  if (!opening && room) keepDraft(draftPlace(), $('draft').value);
  if (opening?.id !== id) {
    const { taskId = composerTaskId, shown = false } = opening || {};
    clearTimeout(opening?.timer);
    opening = { id, taskId, shown, timer: setTimeout(coverRoom, room ? busyAfter - followAfter : busyAfter) };
    composerTaskId = '';
    composerError = '';
    $('draft').value = savedDraft(id || 'new');
    draftEntry.leave();
    fitDraft();
    closeRoomDialogs();
  }
  opening.at = performance.now();
  opening.error = undefined;
  opening.start = opening.slow = false;
  $('room-title').textContent = openingName();
  if (roomsRead) renderRooms();
  renderAttention();
  if (opening.shown) {
    renderOpening();
    renderComposer();
    watchSlow();
  }
}
function leaveDrawer() {
  if (!drawers.current()) return;
  togglePanel(null);
  opening.wrote = true;
  startWriting();
}
function coverRoom() {
  opening.shown = true;
  leaveDrawer();
  renderOpening();
  renderComposer();
  if (!opening.error) watchSlow();
}
function watchSlow() {
  clearTimeout(opening.timer);
  opening.timer = setTimeout(() => {
    opening.slow = true;
    renderOpening();
    speak(slowText);
  }, slowAfter - (performance.now() - opening.at));
}
function endOpening() {
  if (!opening) return;
  clearTimeout(opening.timer);
  const { shown } = opening;
  opening = null;
  if (shown) renderOpening();
}
// 열던 세션을 그만두고 앞 세션을 다시 보입니다.
function backToRoom() {
  const { taskId } = opening;
  endOpening();
  composerTaskId = taskById(taskId) ? taskId : '';
  $('draft').value = savedDraft(draftPlace());
  renderRooms();
  render();
  restChat();
  markSeen();
}
// 다시 누른 것이 곧바로 또 실패해도 누른 것이 보이도록, 불러오는 중을 잠깐은 보입니다.
const retryShown = 500;
function failOpening(error, { start = false } = {}) {
  const failed = opening;
  const show = () => {
    if (opening !== failed) return;
    Object.assign(failed, { error, start });
    clearTimeout(failed.timer);
    coverRoom();
    if (start) renderAgentStates();
    // 다시 누른 단추는 불러오는 동안 사라졌습니다. 자판으로 누른 사람이 이어서 누를 수 있게 합니다.
    if (failed.tried && document.activeElement === document.body) $('opening-retry').focus();
  };
  if (failed.shown && failed.tried) setTimeout(show, Math.max(0, retryShown - (performance.now() - failed.at)));
  else show();
  failed.tried = true;
}
// 고른 세션이 그사이 지워졌습니다. 보던 세션이 있으면 그 세션으로, 없으면 다음 세션으로 갑니다.
async function openingGone(id) {
  switched += 1; // 늦게 온 답이 지워진 세션을 열지 않습니다.
  replaceRooms(rooms.filter(item => item.id !== id));
  if (!room || !byId(rooms, room.id)) return await openNextRoom();
  backToRoom();
  composerError = '고른 세션은 삭제되어 열 수 없습니다.';
  renderComposer();
}
// 연결이 끊겨 열지 못한 세션을 다시 엽니다.
function reopenLost() {
  if (opening?.error?.code === 'OFFLINE' && !opening.start) selectRoom(opening.id, { again: true });
}

// 화면을 여는 동안 쓴 글의 세션이 목록에 없으면 새 세션의 글에 붙입니다. 그대로 두면 다시 볼 수 없습니다.
function keepEarlyText(before) {
  const { id } = opening;
  const text = $('draft').value;
  if (!id || !text || text === before || byId(rooms, id)) return;
  keepDraft('new', [savedDraft('new'), text].filter(Boolean).join('\n\n'));
  keepDraft(id, '');
  $('draft').value = savedDraft('new');
}

const slowText = '평소보다 오래 걸립니다.';
function failReason({ code, message }, start) {
  // 호스트가 문장 없이 보낸 코드는 적지 않습니다.
  if (code !== 'OFFLINE' && /[가-힣]/u.test(message)) return message;
  if (start) return 'Quorum이 실행 중인지 확인한 뒤 다시 불러오세요.';
  if (code !== 'OFFLINE') return '';
  return hostLink.offline() ? '연결되면 자동으로 다시 불러옵니다.' : $('connection-lost').textContent;
}
function renderOpening() {
  const { shown = false, slow, error, start } = opening || {};
  document.body.classList.toggle('is-opening', shown);
  $('opening').classList.toggle('is-failed', Boolean(error));
  if (shown && !error) $('messages').setAttribute('aria-busy', 'true');
  else $('messages').removeAttribute('aria-busy');
  statusText($('opening-text'), !shown ? '' : !error ? '대화를 불러오는 중입니다.' : start ? 'Quorum을 불러오지 못했습니다.' : '대화를 불러오지 못했습니다.');
  statusText($('opening-reason'), error ? failReason(error, start) : slow ? slowText : '');
  $('opening-retry').hidden = !error;
  $('rooms-failed').hidden = !start || roomsRead;
  // 처음부터 열지 못했으면 가운데의 말이 연결까지 말합니다.
  $('connection-banner').hidden = !hostLink.offline() || Boolean(start);
  $('connection-kept').hidden = shown;
}
$('opening-spinner').append(createStatusIcon('running', 16));
$('opening-retry').onclick = async () => {
  if (!opening.start) return selectRoom(opening.id, { again: true });
  Object.assign(opening, { error: undefined, slow: false, at: performance.now() });
  coverRoom();
  if (await hostLink.retry()) location.reload();
  else failOpening(Object.assign(Error(), { code: 'OFFLINE' }), { start: true });
};

// 여는 동안 화면에 남은 것은 앞 세션의 것입니다. 이름이 바뀐 뒤에 누른 것이 앞 세션에서 실행되지 않게 합니다.
window.addEventListener('click', event => {
  if (!opening || !event.target.closest?.('.workspace-head, #plan-banner, #room-brief, .conversation-stage, .composer-area, #inspector, #terminal-drawer')
    || event.target.closest('#toggle-rooms, #opening, #draft')) return;
  event.preventDefault();
  event.stopImmediatePropagation();
}, true);

const unsent = '보내지 못했습니다. 연결되면 다시 보내세요.';
function showConnection(offline) {
  if (staticPreview) return;
  if (offline && opening && !opening.error) {
    // 답을 기다리던 요청은 멈춘 호스트가 나중에 답할 수 있으므로 버립니다. 연결되면 다시 묻습니다.
    if (roomsRead) switched += 1;
    failOpening(Object.assign(Error(), { code: 'OFFLINE' }), { start: !roomsRead });
  } else renderOpening();
  if (!offline) {
    reopenLost();
    // 끊긴 동안 하지 못했다는 말은 연결되면 맞지 않습니다.
    if ([unsent, awayText].includes(composerError)) composerError = '';
    codeUi.reread();
    for (const line of document.querySelectorAll('[role="status"], [role="alert"], .form-error')) if (line.textContent === awayText) line.textContent = '';
  }
  speak(offline ? $('connection-lost').textContent : '다시 연결했습니다.');
  renderAgentStates();
  renderComposer();
}
// 호스트가 다시 답합니다. 그사이 바뀐 목록과 대화를 읽습니다.
function revived(wasOffline) {
  if (opening?.start) return void setTimeout(reopenPage, 1000);
  lastRecoverAt = 0;
  recoverLiveConnection();
  if (wasOffline) refreshConnections();
}
// 처음부터 열지 못한 화면은 대부분을 읽지 못했으므로 통째로 다시 엽니다. 거듭 실패해도 10초에 한 번만 스스로 엽니다.
function reopenPage() {
  if (!opening?.start || !opening.error) return;
  const key = 'quorum:reopened';
  try {
    if (Date.now() - Number(sessionStorage.getItem(key)) < 10_000) return;
    sessionStorage.setItem(key, String(Date.now()));
  } catch { return; }
  location.reload();
}
if (studioPage) $('connection-lost').textContent = 'Mac의 Quorum과 연결이 끊겼습니다.';
$('connection-retry').onclick = async event => {
  const press = event.currentTarget;
  if (press.getAttribute('aria-disabled')) return;
  press.setAttribute('aria-disabled', 'true');
  press.textContent = '연결 중…';
  await Promise.all([hostLink.retry(), new Promise(done => setTimeout(done, retryShown))]);
  press.removeAttribute('aria-disabled');
  press.textContent = '다시 연결';
};
// 기다리는 동안 끝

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
  takeRoom(updated);
}

// 폴더가 그사이 돌아왔는지 호스트에 다시 묻습니다. 돌아왔으면 보내고, 아니면 쓴 글을 그대로 두고 이어서 할 일로 초점을 옮깁니다.
async function sendOnceFolderIsBack(request) {
  const { id } = room;
  await reloadSessions();
  if (room?.id !== id) return;
  const lost = folderProblem(), inRoom = request.textarea === $('draft');
  if (!lost) return sendMessage(request);
  if (request.taskId && !inRoom) {
    $(request.textarea === $('split-task-draft') ? 'split-task-error' : 'task-error').textContent = lost;
    return;
  }
  // 입력창에서 보낸 글이면 까닭은 그 위 줄에 이미 있습니다. 연결 단추가 없는 원격 기기에서는 상태 글로 다시 알립니다.
  composerError = inRoom && !studioPage ? '' : lost;
  renderComposer();
  $('set-folder').focus();
}

async function sendMessage({ textarea, mode, preset, taskId }) {
  if (!room || sending || running() || awaitingRun() || savingComputerUse) return;
  if (folderProblem() && !writeAhead()) return sendOnceFolderIsBack({ textarea, mode, preset, taskId });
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
  const outgoingText = request.text || filesOnlyText[staged.some(isDocumentAttachment) ? 'document' : 'image'];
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
      // 짝지은 기기에서 고른 작업을 알리지 않고 보낸 글은 기다리는 계획을 시작하지 못합니다. 모양이 다르면 글까지 거절됩니다(web/remote_policy.rs).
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
      if (!opening && composerTaskId === (sourceTask || '') && $('draft').value.trim() === content) $('draft').value = '';
      if ($('task-dialog').open && sessionTaskId === taskId && $('task-draft').value.trim() === content) $('task-draft').value = '';
      if (splitTaskId === taskId && $('split-task-draft').value.trim() === content) $('split-task-draft').value = '';
      if (room.run?.id !== runId) {
        acceptedRun = { id: runId, roomId, taskId, at: new Date().toISOString() };
        renderComposer();
        renderTask();
        const latest = await api(route(roomId)).catch(() => null);
        if (latest?.run?.id === runId) takeRoom(latest);
        if (room.run?.id === runId) acceptedRun = undefined;
      }
      render(room?.id === roomId);
    }
  } catch (error) {
    if (room?.id === roomId && !opening) {
      if (!errorId && (!inRoom || composerTaskId === (sourceTask || '') && textarea.value.trim() === content)) {
        if (error.continuation) askContinuation(error, content);
        else composerError = error.unsent ? unsent : outgoingAttachments ? attachmentErrorMessage(error) : error.message;
      }
      if (errorId && (inSplit ? splitTaskId === taskId : sessionTaskId === taskId)) $(errorId).textContent = error.message;
    }
  } finally {
    sending = false;
    renderComposer();
    renderTask();
  }
}

// 중단을 알리고 답을 기다리는 세션입니다. 그사이 다시 눌러도 또 보내지 않습니다.
const stopsSent = new Set();
async function stopMessage() {
  const path = route() + '/stop';
  if (!running() || stopsSent.has(path)) return;
  stopsSent.add(path);
  try {
    await api(path, {});
  } catch (error) {
    composerError = error.message;
    renderComposer();
  } finally {
    stopsSent.delete(path);
  }
}

const memoryRetryMs = 30_000;
// 세션 id → 지침을 다시 물어도 되는 시각입니다. 읽지 못했을 때 화면을 그릴 때마다 묻지 않게 합니다.
const memoryAskAfter = new Map();
function ensureRoomMemory() {
  if (memoryRoomId !== room.id && Date.now() >= (memoryAskAfter.get(room.id) ?? 0)) fetchRoomMemory(room.id);
}
// 원격 기기에서 읽으면 그때마다 Mac에 허용을 묻는 창이 뜹니다. 아무도 누르지 않은 것을 묻지 않도록 거기서는 읽지 않습니다.
async function fetchRoomMemory(id) {
  if (studioPage) return;
  memoryAskAfter.set(id, Infinity);
  try {
    const data = await api(route(id) + '/memory');
    memoryAskAfter.delete(id);
    if (room?.id === id) {
      roomMemory = data;
      memoryRoomId = id;
      renderDirectWorkDraft();
      renderMembers();
    }
  } catch {
    memoryAskAfter.set(id, Date.now() + memoryRetryMs);
  }
}

async function compactCurrentRoom() {
  if (!room || room.demo || running() || sending || compacting) return;
  const id = room.id;
  compacting = true;
  renderMembers();
  try {
    if (takeRoom(await api(route(id) + '/compact', { useLlm: true }))) render();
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
      takeRoom(res.room);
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
    if (room?.id === roomId && !opening && $('draft').value.trim() === content) $('draft').value = '';
    fitDraft();
  } catch (error) {
    composerError = error.unsent ? unsent : error.message;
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
  focusKey, withObject, variableSubject, profileStatus, wasOpen, reconnectBox, stopLoginPolling, resumeLoginPolling,
  clearAntigravityDraft, renderAntigravityLogin,
  startOneClickLogin, accountAction, switchProfile, accountForm, textField, renderLoginLiveBox,
  renderCliUpdate, renderModelUpdate,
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
  terminal.dataset.agent = `${id}:${profileId}:terminal`;
  terminal.open = wasOpen(terminal.dataset.agent);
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

// 하던 로그인은 상태를 다시 확인하는 동안에도 접히지 않습니다.
const loginPending = (id, profile) => loginLive[`${id}:${profile?.id || 'default'}`]?.status === 'pending';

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
      if (!profile.active && link.installed !== false) {
        if (profile.loggedIn === false) item.append(loginHelp(id, profile));
        else if (!profile.default && profile.loggedIn === null) item.append(reconnectBox(`${id}:${profile.id}:reconnect`, () => loginHelp(id, profile), loginPending(id, profile)));
      }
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

// 확인이 늦어진 줄에 적는 말입니다. 다시 묻기를 그만두었으면 새로고침을 권합니다.
function lateNote(link) {
  const known = link.loggedIn === true;
  if (lateCheck.gaveUp()) return t(known ? 'account.lateStoppedKnown' : 'account.lateStopped');
  return t(known ? 'account.lateKnown' : 'account.lateUnknown');
}

// 새로고침은 목록 맨 위에 있어 아래쪽 줄에서는 보이지 않습니다. 그 줄에서 바로 다시 확인합니다.
function checkAgain(id, person) {
  const box = node('div', 'account-actions connection-late-actions');
  const again = button('secondary', t('account.lateAgain'), async () => {
    again.disabled = true;
    statusText(again, '확인 중…');
    await refreshConnections(true, true, { agent: id });
    // 누른 버튼은 사라집니다. 초점이 화면 밖으로 떨어지지 않게 같은 줄에 둡니다.
    if (document.activeElement && document.activeElement !== document.body) return;
    $('connection-list').children[agentIds.indexOf(id)]?.querySelector('summary, button:not(:disabled)')?.focus({ preventScroll: true });
  });
  again.setAttribute('aria-label', `${person.name} 연결 ${t('account.lateAgain')}`);
  box.append(again);
  return box;
}

// quiet면 달라진 조각만 바꿉니다. 화면이 스스로 다시 물은 답은 보고 있거나 쓰고 있는 것을 건드리지 않습니다.
function renderConnections(quiet = false) {
  const list = $('connection-list');
  const focused = list.contains(document.activeElement) ? document.activeElement.dataset.focusKey : '';
  const expanded = new Set([...list.querySelectorAll('details[open]')].map(item => item.dataset.agent));
  const rows = agentIds.map(id => {
    const person = people[id];
    const link = byId(links, id);
    const issue = !link?.late && link?.connectionIssue;
    const li = node('li', 'connection-row');
    const bar = node('div', 'connection-lead');
    const name = node('strong', 'member-name', person.name + ' · ' + person.product);
    // 연결 상태는 오른쪽 패널 팀 탭과 같은 표기(6px 점 + 굵은 글자)입니다. '필요'·'실패'는 주황(inactive)입니다(5차 보정 B).
    const stateText = connectionLabel(id);
    const state = node('span', 'member-state connection-state' + (/실패|필요/.test(stateText) ? ' inactive' : ''));
    state.append(node('span', 'state-dot'), document.createTextNode(stateText));
    bar.append(avatar(id, true), name, state);
    li.append(bar);
    if (link?.late && !checking) {
      const text = lateNote(link);
      const note = node('p', 'field-hint connection-late', text);
      note.dataset.late = id;
      // 말이 바뀌었을 때만 읽어 줍니다.
      if (list.querySelector(`[data-late="${id}"]`)?.textContent !== text) note.setAttribute('role', 'status');
      li.append(note);
      if (lateCheck.gaveUp()) li.append(checkAgain(id, person));
    }
    const update = renderCliUpdate(id, link, remoteUi.isRemoteClient());
    if (update) li.append(update);
    li.append(renderAccount(id, link), renderQuota(link, person, { checking, node, quantity, shortDate }));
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
      } else if ($('connection-dialog').open && !checking && !link.late) {
        li.append(node('p', 'field-hint connection-missing', '계정 정보를 확인하지 못했습니다. 연결을 다시 확인하세요.'));
      }
    }
    if (issue) {
      const issues = { 'codex-start': 'account.codexStartFailed', 'cli-path': 'account.cliPathFailed', 'cli-start': 'account.cliStartFailed' };
      const failure = node('p', 'account-login-live is-error', t(issues[issue]));
      failure.setAttribute('role', 'status');
      li.append(failure);
    }
    // 로그인이 풀린 것을 알 때만 로그인을 앞에 둡니다. 모르면 연결된 에이전트처럼 접어 둡니다.
    if (link?.installed && link.loggedIn === false && !issue) {
      li.append(providerLoginBox(id, link));
    } else if ((link?.loggedIn || (link?.installed && !issue)) && !remoteUi.isRemoteClient()) {
      const pending = !link.loggedIn && loginPending(id, link.profiles?.find(profile => profile.active));
      li.append(reconnectBox(`${id}:reconnect`, () => providerLoginBox(id, link), pending));
    }
    if (link && (!link.installed || issue === 'cli-start')) {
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
  });
  if (quiet) return updateRows(list, rows);
  list.replaceChildren(...rows);
  const target = accountFocus || focused;
  accountFocus = '';
  if (target) list.querySelector(`[data-focus-key="${CSS.escape(target)}"]`)?.focus();
}

function renderAgentStates(quiet = false) {
  renderEngineStrip();
  renderConnections(quiet);
  mcpUi.renderAgentState();
  renderRoomModels();
  renderMembers();
}

// 늦어진 확인을 화면이 스스로 다시 묻습니다. refresh를 보내지 않아 호스트는 늦은 줄만 다시 확인합니다.
const lateCheck = createLateCheck({
  getLinks: () => links,
  isAway: () => document.hidden || hostUnknown(),
  read: details => api('/api/connections' + (details ? '?details=yes' : '')),
  show(next) {
    const same = !next || JSON.stringify(next) === JSON.stringify(links);
    if (next) links = next;
    if (!same) {
      renderAgentStates(true);
      renderComposer();
      renderTask();
    } else if (lateCheck.gaveUp()) renderAgentStates(true);
  },
});

let connectionRequest = 0;
async function refreshConnections(refresh = false, details = false, { agent = '' } = {}) {
  const request = ++connectionRequest;
  lateCheck.stop();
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
      lateCheck.start(details);
      renderAgentStates();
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
  isOwn: path => projectsUi.isOwn(path),
  onSessions: reloadSessions,
  openSession(id) {
    $('app-settings').close();
    selectRoom(id);
  },
});
const projectsUi = createProjectListController({
  $, node, button, openModal, togglePanel, statusText, api, pathBase, relativeAge,
  canChoose: canChooseFolder,
  getRooms: () => rooms,
  // 폴더가 없어지거나 돌아오거나, 프로젝트를 옮기거나 빼면 그 세션들도 달라집니다.
  // 첫 화면에는 연결(stream)이 없어 세션이 돌아온 것을 알 길이 이것뿐입니다.
  onProjects(list) {
    projects = list;
    if (roomsRead) renderRooms();
    if (onWelcome() || foldersChanged()) return reloadSessions();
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

// 결과의 변경을 여닫는 버튼입니다. 대화에 결과가 여럿이면 마지막 것입니다.
const changesButton = () => [...$('messages').querySelectorAll('.run-card [data-action="view_changes"]')].at(-1);
// 단축키는 그 키가 누르는 버튼에만 적습니다.
function markChangesKey() {
  const last = changesButton();
  for (const item of $('messages').querySelectorAll('.run-card [data-action="view_changes"]')) item.title = item === last ? keyTitle('변경 보기', keyLabels.changes) : '';
}
// 변경 보기가 열려 있으면 커밋은 결과 카드가 아니라 그 위쪽에 있습니다. 실행이 바꾸지 않은 변경은 상단 Git 메뉴처럼 모두 담는 창을 엽니다.
function commitCommand() {
  const button = [...document.querySelectorAll('#changes-actions [data-action="commit"], #messages .run-card [data-action="commit"]')].findLast(item => item.checkVisibility());
  if (button) return () => button.click();
  return room.workspace && !running() && !sending && changeTotal(gitInfo) ? commitAll : null;
}
// 목록에 놓인 순서로 지금 세션의 다음입니다. 끝까지 갔으면 처음부터 봅니다. 접은 프로젝트의 세션도 셉니다.
function nextOpenSession() {
  const ids = [...document.querySelectorAll('#rooms .room-link[data-room-id]')].map(link => link.dataset.roomId);
  const at = ids.indexOf((opening || room)?.id);
  return [...ids.slice(at + 1), ...ids.slice(0, Math.max(at, 0))].find(id => { const item = byId(rooms, id); return item && isOpen(item); });
}
const keyCommands = {
  create: () => $('open-create').click(),
  next: () => { const id = nextOpenSession(); if (id) selectRoom(id); },
  changes: () => changesButton()?.click(),
};

// 검색 창을 열면 보이는 명령입니다. 지금 할 수 있는 것만 두고, 화면에 단추가 있으면 그 단추를 눌러 같은 것을 묻고 엽니다.
function frequentCommands() {
  const id = room?.id, here = room && !opening && !room.demo, changes = here && changesButton(), commit = here && commitCommand(), stop = $('stop');
  return [
    { label: '새 세션', keys: keyLabels.create, keywords: 'new session create 만들기 시작', run: keyCommands.create },
    nextOpenSession() && { label: '다음 확인할 세션', keys: keyLabels.next, keywords: 'next open 확인 필요', run: keyCommands.next },
    changes && !changes.hasAttribute('aria-expanded') && { label: '변경 보기', keys: keyLabels.changes, keywords: 'diff files 바뀐 파일', run: keyCommands.changes },
    commit && { label: '커밋', keywords: 'git commit', run: commit },
    // 묻지 않고 바로 멈추므로 Enter 한 번으로 고르지 않습니다.
    // 창이 열린 사이 다른 세션으로 바뀌었으면 이름을 적은 세션이 아니므로 멈추지 않습니다.
    here && !stop.hidden && !stop.disabled && { label: '실행 중단', keywords: 'stop cancel 멈추기', target: room.name, changes: true, run: () => { if (room?.id === id && !opening) stop.click(); } },
    !$('toggle-terminal').hidden && { label: '터미널', keys: commandKey + 'J', keywords: 'terminal shell cmd 셸 명령', run: () => terminalUi.toggle() },
    { label: '설정', keywords: 'settings preferences', run: () => $('open-app-settings').click() },
  ].filter(Boolean);
}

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
  if (!room || opening || room.demo) return [];
  const reviews = running() || sending || awaitingRun() ? [] : [
    { label: '변경 내용 검토', hint: '/review', keywords: 'diff pr consensus 리뷰 코드', run: () => prefillCommand('review') },
    { label: '설계 검토', hint: '/arch', keywords: 'architecture design adr 아키텍처', run: () => prefillCommand('arch') },
    { label: '기획서 검토', hint: '/redteam', keywords: 'redteam spec 허점', run: () => prefillCommand('redteam') },
  ];
  return [
    { label: '세션 설정', keywords: 'settings verify rules 규칙 권한 테스트 폴더', run: () => openSettingsModal() },
    ...reviews,
    { label: '예약 실행', keywords: 'automation schedule cron 자동화 매일', run: () => orcaToolsUi.openWorkspaceHub('automations') },
    { label: '지침 · 기억 파일', keywords: 'soul memory markdown 메모리', run: () => orcaToolsUi.openWorkspaceHub('memory') },
    ...($('open-decisions').hidden ? [] : [{ label: '결정 기록', keywords: 'decisions ledger adr', run: () => quorumUi.openDecisionLedger(room) }]),
    { label: '외부 CLI 세션 가져오기', keywords: 'adopt import claude codex', run: () => orcaToolsUi.openAdoptSessionDialog() },
  ];
}

// 나머지 명령입니다. 빈 검색 창에는 늘어놓지 않고, 이름을 치면 찾습니다.
const otherCommands = () => [
  ...sessionCommands(),
  { label: '프로젝트 현황', keywords: 'project board 목표 인수인계', run: projectBoard.open },
  ...($('open-session-mail').hidden ? [] : [{ label: '세션 메시지', keywords: 'mail 답장 회신 전달', run: sessionMail.open }]),
  ...settingCommands(),
  ...($('open-reputation').hidden ? [] : [{ label: '모델별 결과', keywords: 'reputation 평판', run: () => quorumUi.openReputationDialog() }]),
  { label: '연결 점검', keywords: 'doctor diagnostics 환경 진단', run: () => { showUsage(); orcaToolsUi.runDoctor(); } },
  ...switchCommands(),
].map(command => ({ ...command, typed: true }));

// 커밋은 이 컴퓨터의 호스트만 찾습니다. 짝지은 기기에는 새 정보를 보내지 않습니다.
const findsCommits = Boolean(window.quorumNativeClassic) && !studioPage;
if (!findsCommits) $('run-search-query').placeholder = '세션, 대화, 파일, 명령 찾기';
const searchUi = createSearchController({
  $, node, button, statusText, api, selectRoom, people, runDate, highlightParts, returnFocus, findsCommits, rest: guard.rest,
  getRooms: () => rooms,
  getRoom: () => room,
  getQuickActions: () => [...frequentCommands(), ...otherCommands()],
});
const soundUi = createSoundController();
const roomTitleEdit = attachInlineTitleEdit({
  titleEl: $('room-title'),
  canEdit: () => Boolean(room && !opening && !room.demo && !sending && !running()),
  getCurrentName: () => room?.name || '',
  onSave: async nextName => {
    const res = await saveRoomSettings({ name: nextName });
    if (res?.ok && res.room) {
      relistRoom(res.room);
      showAppToast({ title: '세션 이름을 바꿨습니다', body: res.room.name });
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
// 새 폴더가 생길 자리입니다. 호스트가 이름을 다듬고, 같은 이름이 있으면 번호를 붙입니다. 아직 아무것도 만들지 않습니다.
const planFolder = canChooseFolder ? name => api('/api/projects/choose', { action: 'name', name }) : null;
sidebarUi = createSidebarController({
  $, node, button, openModal, t, pathBase, relativeAge, agentIds, collapsedProjects, saveCollapsedProjects, projectKeyForRoom,
  chooseProject,
  planFolder,
  remote: studioPage,
  newRequest: () => savedDraft('new'),
  isReadOnlyProject,
  openProjects: studioPage ? null : workspace => projectsUi.show(workspace),
  // 폴더가 없어지거나 돌아온 것은 세션 목록에 적혀 옵니다.
  onList: () => { if (room) renderRequestTools(taskById(composerTaskId)); },
  onWaiting: renderMenuCount,
  unreadSince, projectOrder, saveProjectOrder,
  // 세션을 읽기 전에는 모든 프로젝트가 비어 보이므로 아직 그리지 않습니다.
  getProjects: () => (roomsRead ? projects : []),
  getRooms: () => rooms,
  getRoom: () => opening || room,
  // 서랍으로 열린 목록은 이미 보던 세션을 골라도 닫힙니다.
  selectRoom(id) {
    if (id === room?.id && drawers.current()) {
      togglePanel(null);
      restChat();
    }
    return selectRoom(id);
  },
  renderCreateCoordinatorHealth,
});
const orcaToolsUi = createOrcaToolsController({
  $, node, button, api, route, openModal,
  getRoom: () => room,
  showAppToast,
  onReloadRoom(nextRoom) {
    if (takeRoom(nextRoom)) render();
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
  onCleared: () => { if (room) renderHistory(); },
  onApplyPrompt(prompt) {
    changesUi.collapse();
    drawers.close();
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
function openPullRequestForm() {
  setInspectorOpen(true);
  setStudioTab('code');
  codeUi.openGit();
}
const gitQuickbarUi = createGitQuickbarController({
  $, node, button, svgIcon, api, route,
  getRoom: () => room,
  getGitInfo: () => gitInfo,
  onCommit: commitAll,
  countChanges: openChanges,
  onOpenChanges: () => showUncommitted(),
  onPullRequest: openPullRequestForm,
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
  getRoom: () => (opening ? null : room),
  isOpening: () => Boolean(opening),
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
    if (room || opening) keepDraft(draftPlace(), $('draft').value);
  },
  onError(msg) {
    composerError = msg;
    renderComposer();
  },
  closeComposerTools,
});
const codeUi = createCodeController({
  $, node, button, statusText, api, route,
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
  onCommit: commitAll,
  countChanges: openChanges,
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
    if (persist) try { localStorage.removeItem(panelWidthKey); } catch {}
    return;
  }
  const snapped = snapInspectorWidth(px);
  document.body.dataset.inspectorW = String(snapped);
  if (persist) try { localStorage.setItem(panelWidthKey, String(snapped)); } catch {}
}

// 끌어 정한 폭이 없으면 styles.css의 기본 폭을 씁니다. 변경 보기의 기본 폭이 더 넓습니다.
function usePanelWidth(key) {
  panelWidthKey = key;
  let saved = 0;
  try { saved = Number(localStorage.getItem(key)); } catch {}
  applyInspectorWidth(saved >= 320 && saved <= panelWidths.panelMax ? saved : 0, false);
}
usePanelWidth(panelWidthKey);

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
  setRoom: takeRoom,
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
const listDrawer = matchMedia(roomsDrawer);
$('toggle-rooms').onclick = () => (listDrawer.matches ? togglePanel('rooms') : setSidebarOpen(true));
// 눕히거나 세워 목록이 제자리로 돌아가면 그 서랍을 닫습니다. 돌린 뒤에도 서랍이면 연 채로 둡니다. 작업 패널은 아래 watchPanelPlace가 맡습니다.
listDrawer.addEventListener('change', () => {
  if (drawers.current() === 'rooms') drawers.close();
});
watchKeyboard();
watchWide(document.querySelector('.settings-nav'));
$('toggle-terminal').onclick = () => terminalUi.toggle();
$('toggle-inspector').onclick = () => setInspectorOpen(!inspectorOpen());
// 변경 보기를 닫으면 그것을 연 버튼으로 돌아갑니다. 서랍은 스스로 돌려줍니다.
function closeInspector() {
  const opener = (readingChanges && changesOpener) || $('toggle-inspector');
  setInspectorOpen(false);
  returnFocus(opener);
}
$('close-inspector').onclick = closeInspector;
$('close-panels').onclick = () => drawers.close();
watchPanelPlace(over => {
  // 열어 둔 패널은 창을 넓혀 옆에 놓일 때에도 열어 둡니다. 좁아져서 숨을 때는 안에 있던 초점을 여는 단추로 옮깁니다.
  const drawn = drawers.current() === 'inspector';
  if (!over && drawn) setInspectorOpen(true);
  if (over && $('inspector').contains(document.activeElement)) $('toggle-inspector').focus();
  if (drawn) drawers.close();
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
// 기록을 열면 초점을 제목으로, 돌아오면 보던 줄로 옮깁니다. 가장 오래된 실행이 맨 아래이므로 끝에서부터 셉니다.
$('history').addEventListener('click', () => { if (!$('studio-run-detail').hidden) changesUi.focusTitle(); });
$('studio-run-back').onclick = () => {
  const fromEnd = (room.history || []).slice(-24).findIndex(run => run.id === selectedRunId) + 1;
  selectedRunId = '';
  uncommittedShown = false;
  renderHistory();
  returnFocus([...$('history').querySelectorAll('.history-card')].at(-fromEnd));
};
$('split-task-popout').onclick = event => showTask(splitTaskId, event.currentTarget);
$('split-reset-session').onclick = () => resetSession({ taskId: splitTaskId });

for (const chip of document.querySelectorAll('[data-verify-preset]')) {
  chip.addEventListener('click', () => {
    const input = $('settings-verify-command');
    if (!input || input.disabled) return;
    input.value = chip.dataset.verifyPreset || '';
    input.focus();
  });
}

let scrollFrame = 0;
$('scroll')?.addEventListener('scroll', () => {
  updateJumpLatest();
  syncPlanBanner();
  if (scrollFrame) return;
  scrollFrame = requestAnimationFrame(() => {
    scrollFrame = 0;
    syncStateJump();
    requests.sync();
  });
}, { passive: true });
// 창의 크기나 입력창의 높이가 바뀌면 굴리지 않아도 카드가 가려지거나 드러납니다.
new ResizeObserver(() => requestAnimationFrame(() => {
  syncStateJump();
  requests.sync();
})).observe($('scroll'));
$('show-result').onclick = showStatePlace;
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
    if (takeRoom(updated)) render();
  } catch (error) {
    composerError = error.message;
    renderComposer();
  }
};

function pageKey(event) {
  if (event.isComposing || event.keyCode === 229 || document.querySelector('dialog[open]')) return;
  const plain = (event.metaKey || event.ctrlKey) && !event.altKey && !event.shiftKey ? event.key.toLowerCase() : '';
  if (plain === 'k') {
    event.preventDefault();
    return searchUi.showRunSearch();
  }
  if (plain === 'j') {
    event.preventDefault();
    if (!opening) terminalUi.toggle();
    return;
  }
  // 터미널에서는 그 안의 프로그램이 쓰는 키입니다.
  const held = document.activeElement, inTerminal = held.closest('#terminal-drawer');
  const command = !inTerminal && pressedCommand(event, apple);
  if (command) {
    event.preventDefault();
    return keyCommands[command]();
  }
  if (event.key !== 'Escape' || event.defaultPrevented || document.querySelector(':popover-open')) return;
  if (drawers.current()) return drawers.close();
  // 다른 칸에 쓰던 글이 있으면 그 칸에 남습니다.
  if (room && !inTerminal && !held.value) startWriting();
}
document.addEventListener('keydown', pageKey);

document.querySelectorAll('[data-close]').forEach(control => control.addEventListener('click', () => $(control.dataset.close).close()));
$('open-create').onclick = () => {
  if (!room || room.demo) return openCreateSession();
  // 연결한 프로젝트가 없으면 폴더 없는 세션에서 열어도 새 폴더부터 권합니다.
  const none = canChooseFolder && !collectProjects().some(group => group.workspace);
  openCreateSession({
    workspace: room.workspace || (none ? undefined : ''),
    coordinator: room.coordinator,
    ghAccount: room.ghAccount || '',
    projectName: collectProjects().find(p => p.workspace && p.workspace === room.workspace)?.name || '',
  });
};
// 새 폴더를 만들 수 있는 곳에서는 첫 화면이 두 길을 다 보입니다. 폴더가 없는 사람도 바로 시작할 수 있습니다.
if (planFolder) {
  $('welcome-title').textContent = '새로 시작하거나 있는 폴더를 여세요';
  $('welcome-text').textContent = '만들고 싶은 것을 적으면 에이전트가 새 폴더에서 작업하고 결과를 확인합니다. 이미 있는 프로젝트는 폴더를 열어 이어서 하세요.';
  $('welcome-new').hidden = false;
  $('welcome-open').className = 'secondary';
}
$('welcome-new').onclick = () => openCreateSession({ making: true });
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
  for (const id of agentIds) accountState(id).updated = '';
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

// 폴더 없이 시작한 세션에는 새 폴더도 붙일 수 있습니다. 이름은 세션의 이름에서 따옵니다.
let settingsPathNote = '';
const settingsFolder = planFolder && createFolderField({
  path: $('settings-form').elements.workspace, name: $('settings-form').elements.folder, hint: $('settings-path-hint'), node,
  request: () => room?.name || '',
  plan: planFolder,
  report: text => { $('settings-error').textContent = text; },
  when: '저장하면',
});
function setSettingsFolder(making) {
  settingsFolder?.set(making);
  if (!making) $('settings-path-hint').textContent = settingsPathNote;
  // 폴더는 저장할 때 생깁니다. 고른 뒤에는 지금 만드는 단추로 보이지 않게, 같은 자리에 돌아가는 길을 둡니다.
  $('settings-new-folder').textContent = making ? '있는 폴더 연결' : '새 폴더 만들기';
}
$('settings-new-folder').onclick = () => setSettingsFolder(!settingsFolder.on());
const settingsPathField = () => $('settings-form').elements[settingsFolder?.on() ? 'folder' : 'workspace'];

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
  if (fields.verifyLimit) {
    // 예전 호스트에는 이 설정이 없습니다.
    $('settings-verify-limit-field').hidden = fields.verifyLimit.disabled = !room.verifyLimit;
    fields.verifyLimit.value = room.verifyLimit || '';
  }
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
  fillSilenceLimit($('settings-silence-field'), room);
  if (fields.autoResumeOnLimit) {
    fields.autoResumeOnLimit.checked = Boolean(room.autoResumeOnLimit);
    if (window.quorumNativeClassic) fields.autoResumeOnLimit.disabled = busy || !room.nativeResumeAvailable;
  }
  if (fields.autoSessionMemory) fields.autoSessionMemory.checked = room.autoSessionMemory !== false;
  $('settings-new-folder-row').hidden = !settingsFolder || Boolean(room.workspace) || fields.workspace.disabled;
  settingsPathNote = editable ? '첫 요청 전에 프로젝트 경로를 바꿀 수 있습니다.'
    : attachable ? busy ? '진행 중인 요청이 끝나면 폴더를 붙일 수 있습니다.'
      : '폴더를 붙이면 작업과 협업을 요청할 수 있습니다. 저장하기 전에 세션 변경을 확인합니다.'
    : '다른 프로젝트를 연결하려면 새 세션을 만드세요.';
  setSettingsFolder(false);
  $('settings-error').textContent = '';
  $('delete-room').disabled = running() || sending;
  openModal($('settings-dialog'));
}
$('open-settings').onclick = openSettingsModal;
$('open-settings-inline').onclick = openSettingsModal;
$('set-folder').onclick = () => {
  if (folderProblem()) return projectsUi.show(room.workspace);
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
// A new folder has only a name here. The host makes it once the owner agrees,
// and its path comes back so that a second attempt does not make another one.
async function resolveSessionFolder(payload) {
  if (payload.folder !== undefined) {
    const made = await api('/api/projects/choose', { action: 'create', name: payload.folder });
    if (made.cancelled) throw Error('새 폴더를 만들지 않았습니다.');
    delete payload.folder;
    payload.workspace = made.workspace;
    projectsUi.start();
    return made.workspace;
  }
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
  let made;
  try {
    made = await resolveSessionFolder(payload);
    const updated = await api(route(id) + '/settings', payload);
    if (takeRoom(updated)) {
      relistRoom(updated);
      showAttachConfirm(false);
      $('settings-dialog').close();
      render();
      if (attaching) fetchGitInfo(id);
    }
  } catch (error) {
    if (attaching) showAttachConfirm(false);
    if (made) {
      setSettingsFolder(false);
      $('settings-form').elements.workspace.value = made;
    }
    if (attaching) settingsPathField().focus();
    $('settings-error').textContent = error.message;
  } finally {
    submit.disabled = false;
  }
}

$('settings-form').onsubmit = event => {
  event.preventDefault();
  const form = event.currentTarget;
  const payload = Object.fromEntries(new FormData(form));
  if (payload.folder !== undefined) payload.folder = folderName(payload.folder, room.name);
  if (payload.verifyLimit) payload.verifyLimit = Number(payload.verifyLimit);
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
  keepSilenceChoice(payload, room);
  if (form.elements.autoResumeOnLimit && !form.elements.autoResumeOnLimit.disabled) payload.autoResumeOnLimit = Boolean(form.elements.autoResumeOnLimit.checked);
  if (form.elements.autoSessionMemory) payload.autoSessionMemory = Boolean(form.elements.autoSessionMemory.checked);
  // 대화가 있는 방에 폴더를 처음 붙일 때는 저장하기 전에 새 세션으로 시작한다는 점을 확인받습니다.
  if (attachableRoom() && (payload.folder !== undefined || (typeof payload.workspace === 'string' && payload.workspace.trim()))) {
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
  settingsPathField().focus();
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
    if (action === 'dismiss-plan') takeRoom(updated);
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
  if (taskRetrying || startedTasks.has(taskId) || sending || running() || awaitingRun() || !taskId) return;
  const roomId = room.id;
  taskRetrying = true;
  startedTasks.add(taskId);
  planResume.disabled = true;
  errorEl.textContent = '';
  renderTask();
  try {
    const task = taskById(taskId);
    if (canEnableRetry(task)) await enableAndRetry(task);
    else await api(route(roomId) + '/retry-task', { taskId });
  } catch (error) {
    if (room?.id === roomId && (errorEl !== planError || planResume.dataset.taskId === taskId)) errorEl.textContent = error.message;
  } finally {
    taskRetrying = false;
    renderTasks();
    renderTask();
    setTimeout(() => {
      startedTasks.delete(taskId);
      if (!room) return;
      renderTasks();
      renderTask();
    }, startedTime);
  }
}

async function resolveActiveTask(taskId, errorEl) {
  if (taskRetrying || sending || running() || !taskId) return;
  const id = room.id;
  taskRetrying = true;
  errorEl.textContent = '';
  renderTask();
  try {
    if (takeRoom(await api(route(id) + '/resolve-task', { taskId }))) render();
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
    throw Error(`프로젝트 폴더를 고르${canChooseFolder ? '거나 ‘새 폴더 만들기’를 누르' : ''}세요. 질문만 하려면 ‘폴더 없이 질문만’을 누르세요.`);
  }
  if (payload.folder !== undefined) payload.folder = folderName(payload.folder, request);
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
  // 낮은 창에서는 창 전체가 구르므로, 눌렀던 단추의 자리가 아니라 질문부터 보입니다.
  $('create-dialog').scrollTop = 0;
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
  let made;
  try {
    const payload = newSessionPayload(form);
    const request = form.elements.request.value.trim();
    made = await resolveSessionFolder(payload).catch(error => {
      form.elements[payload.folder === undefined ? 'workspace' : 'folder'].focus();
      throw error;
    });
    const created = await api('/api/rooms', payload);
    made = undefined;
    listNewSession(created);
    if (created.workspace && testsChosen) saveTestAnswer(created.workspace, form.elements.allowTests.checked);
    const allowed = await askTests(created);
    let problem = '';
    if (allowed) await allowTests(created).catch(error => { problem = '테스트·빌드 실행을 허용하지 못했습니다. ' + error.message; });
    $('create-dialog').close();
    await startSession(created, request, { send: allowed !== undefined && !problem, problem });
  } catch (error) {
    if (made) sidebarUi.useCreatedFolder(made);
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
    if (Array.isArray(nextRooms)) replaceRooms(nextRooms);
    projectsUi.start();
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
$('target-task-menu').onchange = event => {
  closeComposerTools();
  selectTarget(event.currentTarget.value, true);
};
$('open-target-task').onclick = () => openTaskSplit(composerTaskId);
$('clear-target-task').onclick = $('clear-target-line').onclick = () => selectTarget('', true);
$('stop').onclick = () => { if (stopAccepts(stopShownAt, performance.now())) stopMessage(); };
$('task-stop').onclick = stopMessage;
$('split-task-stop').onclick = stopMessage;

$('composer').onsubmit = event => {
  event.preventDefault();
  if (opening) return;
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
    if (takeRoom(updated)) render();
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
    // 짝지은 기기에서는 병합만 할 수 있습니다. 작업 사본을 지우는 일까지 요청하면 병합도 거절됩니다.
    const agreed = agreeToMerge(status, studioPage ? '병합할까요?' : '병합하고 작업 사본을 정리할까요?');
    if (!agreed) {
      return;
    }
    const out = await api(route() + '/worktree-merge', { worktree: task.worktree, cleanup: studioPage ? undefined : true, ...agreed });
    takeRoom(out.room);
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
    takeRoom(out.room);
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
$('gh-account-choice').onchange = event => {
  closeComposerTools();
  saveRoomSettings({ ghAccount: event.currentTarget.value });
};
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
      // 누르고 있는 Enter는 한 번 누른 것입니다.
      if (!event.repeat) $(formId).requestSubmit();
    }
  });
}

$('draft').addEventListener('input', () => {
  fitDraft();
  clearContinuation();
  keepDraft(draftPlace(), $('draft').value);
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
  showFolderLine();
});
$('split-task-draft').addEventListener('input', () => {
  // 스플릿 보기 입력칸(5C)도 본문 입력 상자와 같은 방식(field-sizing, 모르면 rows)으로 내용만큼 늘어납니다. 상한 6줄은 styles.css가 정합니다.
  fitDraft($('split-task-draft'));
  if (!room || !taskById(splitTaskId)) return;
  const value = $('split-task-draft').value;
  keepDraft(draftScope(room.id, splitTaskId), value);
  if (composerTaskId === splitTaskId) $('draft').value = value;
  if (sessionTaskId === splitTaskId) $('task-draft').value = value;
  showFolderLine();
});

// 화면 폭이 620px 경계를 넘으면 입력란 안내 문구를 다시 고르고, 좁은 화면용 목록(입력 도구·메시지 동작·더 보기)이 열려 있으면 닫습니다.
// 서랍은 닫지 않습니다. 휴대폰을 돌려도 보던 세션 목록과 변경 보기가 그대로 있습니다.
narrowScreen.addEventListener('change', () => {
  for (const open of document.querySelectorAll(':popover-open')) open.hidePopover();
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
if (!studioPage) storageUi.refreshStorage();
// 프로젝트 목록은 앱의 호스트만 줍니다. 모르는 호스트에 물으면 오류만 남습니다.
// 세션과 함께 물어, 세션이 없는 프로젝트가 뒤늦게 끼어들며 줄을 밀지 않게 합니다. 폴더를 확인하느라 늦으면 기다리지 않습니다.
const projectsRead = window.quorumNativeClassic && !studioPage ? projectsUi.start() : Promise.resolve();
const projectsWaitMs = 500;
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
  if (document.visibilityState !== 'visible') return;
  redrawLimits();
  rereadGit();
  hostLink.wake();
  lateCheck.wake();
  recoverLiveConnection();
});
window.addEventListener('focus', rereadGit);
window.addEventListener('pageshow', event => {
  if (event.persisted) recoverLiveConnection();
});
window.addEventListener('online', () => recoverLiveConnection());
// 어느 세션을 열지 목록보다 먼저 압니다. 늦게 열리는 화면에서도 그동안 쓴 글이 그 세션에 남습니다.
const linkedId = pageParams.get('room');
const persisted = (() => { try { return localStorage.getItem(localRoom); } catch { return ''; } })();
showOpening(linkedId || persisted || '');
const draftBefore = $('draft').value;
try {
  rooms = await api('/api/rooms');
  if (!await confirmNativeSession()) location.reload();
  await Promise.race([projectsRead, new Promise(done => setTimeout(done, projectsWaitMs))]);
  roomsRead = true;
  keepEarlyText(draftBefore);
  renderRooms();
  const linkedRoom = linkedId && byId(rooms, linkedId);
  const selected = linkedRoom || byId(rooms, persisted) || rooms[0];
  if (selected) await selectRoom(selected.id, { runId: linkedRoom ? pageParams.get('run') : undefined });
  else {
    endOpening();
    render();
  }
  if (projects.length && foldersChanged()) await reloadSessions();
  if (linkedId && !linkedRoom && !opening) {
    composerError = '링크의 세션을 찾을 수 없습니다.';
    renderComposer();
  }
} catch (error) {
  checking = false;
  if (!opening) throw error;
  failOpening(error, { start: true });
}
