import { copyText, renderMarkdown } from './markdown.js';
import { changeLabel, pathNode, renderDiff, runTasksSummaryText } from './diff.js';
import { highlightParts } from './markdown-text.js';
import { headMeta, opinionGroups, opinionSummary, retryGroups, retrySummary, splitFailureText, withRetryGroups } from './feed-groups.js';
import { pageTitle } from './page-title.js';
import {
  activityParts, activityText, briefBlockedText, briefUrgent, composeStage, draftPlaceholder, draftRows, fitTail, liveStageText,
  resultBadge, runTasks, shortPath, taskCard, taskCount, taskRow, visibleTaskRows,
} from './layout-rules.js';
import { contextSummary, formatTokens, maybeNotify, renderQuota } from './quota-ui.js';
import { createStorageController } from './storage-ui.js';
import { createSearchController } from './search-ui.js';
import { createComposerExtras } from './composer-extras.js';
import { createCodeController } from './code-ui.js';
import { createQuorumController } from './quorum-ui.js';
import { createRemoteController } from './remote-ui.js';
import { createMcpController } from './mcp-ui.js';
import { createVoiceInput } from './voice-ui.js';
import { applyI18n, formatShortDate, getActiveLocale, localeKey, resolveLocale, savedLocale, setLocaleChoice, t } from './i18n.js';
import { createPreviewController } from './preview-ui.js';

const $ = id => document.getElementById(id);
// 좁은 화면 기준은 styles.css의 @media (max-width: 620px)와 같습니다.
const narrowScreen = matchMedia('(max-width: 620px)');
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
let ghAccountsState = { available: false, accounts: [] };

function ghOptionEntries() {
  const saved = typeof room?.ghAccount === 'string' ? room.ghAccount.trim() : '';
  const list = [...ghAccountsState.accounts];
  if (saved && !list.some(item => item.account === saved)) {
    list.push({ account: saved, host: 'github.com', active: false, missing: true });
  }
  return list;
}

function populateGhSelect(select, defaultLabel) {
  if (!select) return;
  const current = typeof room?.ghAccount === 'string' ? room.ghAccount : '';
  const nodes = [];
  const def = document.createElement('option');
  def.value = '';
  def.textContent = defaultLabel;
  nodes.push(def);
  for (const item of ghOptionEntries()) {
    const opt = document.createElement('option');
    opt.value = item.account;
    opt.textContent = item.active ? `${item.account} (시스템 기본)` : item.missing ? `${item.account} (저장됨)` : item.account;
    nodes.push(opt);
  }
  select.replaceChildren(...nodes);
  select.value = current;
}

function renderGhAccountMenu() {
  const menu = $('gh-account-menu');
  if (!menu) return;
  const current = typeof room?.ghAccount === 'string' ? room.ghAccount : '';
  const disabled = !room || room.demo || !room.workspace || sending;
  const title = document.createElement('p');
  title.className = 'gh-account-menu-title';
  title.setAttribute('aria-hidden', 'true');
  title.textContent = 'GitHub (gh) 계정';
  const items = [
    { account: '', name: '기본 계정 (시스템 설정)', hint: '터미널에 활성화된 기본 gh 계정을 사용합니다.' },
    ...ghOptionEntries().map(entry => ({
      account: entry.account,
      name: entry.account,
      hint: entry.active ? `${entry.host} · 현재 시스템 기본 계정` : entry.missing ? '이 방에 지정된 계정 (현재 gh 로그인 목록 미확인)' : `${entry.host} · 이 방의 명령에만 주입`,
    })),
  ];
  const children = [title];
  for (const entry of items) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'gh-account-menu-item';
    btn.setAttribute('role', 'menuitemradio');
    btn.setAttribute('aria-checked', String(current === entry.account));
    btn.dataset.ghAccount = entry.account;
    btn.disabled = disabled;
    const nameEl = document.createElement('span');
    nameEl.className = 'gh-account-menu-name';
    nameEl.textContent = entry.name;
    const hintEl = document.createElement('span');
    hintEl.className = 'gh-account-menu-hint';
    hintEl.textContent = entry.hint;
    btn.append(nameEl, hintEl);
    btn.addEventListener('click', () => {
      if (btn.disabled) return;
      $('gh-account-menu')?.hidePopover();
      $('composer-gh-account')?.focus();
      if (entry.account !== (room?.ghAccount || '')) {
        saveRoomSettings({ ghAccount: entry.account });
      }
    });
    children.push(btn);
  }
  menu.replaceChildren(...children);
}

function renderGhAccountControls() {
  const entries = ghOptionEntries();
  const hasWorkspace = Boolean(room && !room.demo && room.workspace);
  const canChoose = hasWorkspace && entries.length > 0;
  const current = hasWorkspace && typeof room?.ghAccount === 'string' ? room.ghAccount : '';

  const teamWrap = $('team-gh-account-wrap');
  const teamSelect = $('team-gh-account');
  if (teamWrap && teamSelect) {
    teamWrap.hidden = !canChoose;
    populateGhSelect(teamSelect, '기본 계정');
    teamSelect.disabled = !canChoose || sending;
  }

  const btn = $('composer-gh-account');
  const label = $('composer-gh-account-label');
  if (btn) {
    btn.hidden = !canChoose;
    btn.disabled = !canChoose || sending;
    btn.classList.toggle('is-custom', Boolean(current));
    btn.setAttribute('aria-label', 'GitHub (gh) 계정: ' + (current || '기본 계정'));
    if (label) label.textContent = current || 'gh 기본';
  }
  renderGhAccountMenu();
  populateGhSelect($('settings-gh-account'), '기본 계정 (시스템 설정)');
  populateGhSelect($('create-gh-account'), '기본 계정 (시스템 설정)');
}

async function loadGhAccounts() {
  if (staticPreview) return;
  try {
    const res = await api('/api/gh/accounts');
    if (res && typeof res === 'object') {
      ghAccountsState = {
        available: Boolean(res.available),
        accounts: Array.isArray(res.accounts) ? res.accounts : [],
      };
      renderGhAccountControls();
    }
  } catch {}
}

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
const taskStates = { queued: '대기 중', running: '진행 중', done: '완료', error: '실패', blocked: '보류 · 확인 필요', stopped: '중단됨', unverified: '확인 필요' };
const modeNames = { auto: '자동', discuss: '논의', team: '협업 작업', plan: '계획 검토', work: '작업', consensus: '정족수 합의' };
// 자동 방식으로 보낸 실행은 실제로 고른 방식 앞에 '자동'을 붙여 보여 줍니다.
const runModeName = run => (run?.requestedMode === 'auto' && run.mode !== 'auto' && modeNames[run.mode] ? '자동 · ' + modeNames[run.mode] : modeNames[run?.mode]);
const activityPhases = {
  inspect: '화면 확인', consult: '의견 검토', propose: '초기 의견', coordinate: '진행자', assign: '업무 배정',
  'team-assign': '업무 배정', work: '하위 작업', review: '교차 리뷰', 'steer-followup': '개입 반영', summary: '결과 정리', conclude: '결론',
  'consensus-draft': '독립 분석', 'consensus-critique': '교차 반박', 'consensus-synthesize': '정족수 판정',
};
const quorumPresetHints = {
  general: '정족수 합의 모드: 3개 AI가 독립 분석 → 교차 반박 → 찬성·반대 투표로 판정합니다.',
  review: '코드 · Diff 리뷰 정족수: 현재 Git 변경분과 코드를 보안/버그 관점으로 교차 판정합니다.',
  architecture: '아키텍처 설계 검증: 확장성·장애·운영 관점 반박 후 결정안(ADR)을 도출합니다.',
  redteam: '기획서 레드팀 모드: 모호함과 실패 시나리오를 집중 공격해 리스크를 검증합니다.',
};
const quorumStarters = {
  review: '현재 변경된 Git Diff를 리뷰하고 머지 가능 여부를 판정해 주세요.',
  architecture: '제안하는 아키텍처의 확장성, 장애 포인트, 더 단순한 대안을 검증해 주세요: ',
  redteam: '아래 기획/스펙의 모호함과 실패 시나리오를 레드팀 관점으로 공격해 주세요: ',
  general: '다음 주제에 대해 3-AI 정족수 합의 판정을 내려 주세요: ',
};
const finishedActivity = new Set(['done', 'failed', 'blocked', 'stopped']);
const retryable = new Set(['error', 'stopped', 'unverified', 'blocked']);
const attentionLabels = { approval: '승인 필요', reply: '답변 대기', failed: '실패' };
const clock = new Intl.DateTimeFormat('ko-KR', { hour: '2-digit', minute: '2-digit', hour12: false });
const dateLabel = new Intl.DateTimeFormat('ko-KR', { month: 'long', day: 'numeric', weekday: 'long' });
const shortDate = new Intl.DateTimeFormat('ko-KR', { month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit', hour12: false });
const quantity = new Intl.NumberFormat('ko-KR', { maximumFractionDigits: 1 });
const localRoom = 'hablyu:last-room';
const themeKey = 'hablyu:theme';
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
const projectKeyForRoom = value => (value?.demo ? '__demo__' : (value?.workspace || '__general__'));
const themeOrder = ['system', 'light', 'dark'];
const draftKey = id => 'hablyu:draft:' + id;
const pageParams = new URLSearchParams(location.search);
const staticPreview = pageParams.get('preview') === '1';

let rooms = [];
let room;
let gitInfo = null;
let roomMemory = null;
let modelReputation = [];
let memoryRoomId = '';
let composerTaskId = '';
let studioTab = 'tasks';
let compacting = false;
let activeConsensusPreset = '';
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
let taskRetrying = false;
let composerError = '';
let noticedTeamQuestion;
let knownServerVersion = '';
let lastStreamBeat = 0;
let lastRecoverAt = 0;
let notifyEnabled = (() => { try { return localStorage.getItem(notifyKey) === 'on'; } catch { return false; } })();
const drafts = new Map();

function savedTheme() {
  try {
    const value = localStorage.getItem(themeKey);
    return themeOrder.includes(value) ? value : 'system';
  } catch { return 'system'; }
}

function applyTheme(mode = savedTheme()) {
  document.documentElement.dataset.theme = mode;
  function selectLocaleChoice(choice, { syncServer = true } = {}) {
  const clean = setLocaleChoice(choice);
  applyI18n();
  renderRooms();
  renderEngineStrip();
  if ($('connection-dialog')?.open) renderConnections();
  if (room) render();
  if (syncServer && !staticPreview) {
    api('/api/preferences/locale', { locale: clean }).catch(() => {});
  }
}

for (const btn of document.querySelectorAll('#locale-switcher .locale-opt')) {
  btn.addEventListener('click', () => selectLocaleChoice(btn.dataset.localeChoice));
}
$('connection-dialog')?.addEventListener('close', () => {
  stopLoginPolling();
  billingEditAgent = '';
});
applyI18n();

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
try {
  if (localStorage.getItem(inspectorKey) !== '1') {
    document.body.classList.add('inspector-collapsed');
  }
} catch {
  document.body.classList.add('inspector-collapsed');
}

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
  dialog.showModal();
  if (!dialog.querySelector('[autofocus]')) dialog.focus({ preventScroll: true });
}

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
function renderStatusParts(element, parts) {
  const list = parts.filter(part => part.text);
  const key = JSON.stringify(list);
  if (element.dataset.parts === key) return;
  element.dataset.parts = key;
  element.replaceChildren(...list.flatMap((part, index) => {
    const piece = part.error ? node('span', 'status-failure', part.text) : document.createTextNode(part.text);
    return index ? [' · ', piece] : [piece];
  }));
}

async function api(path, data) {
  const response = await fetch(path, data === undefined ? undefined : {
    method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(data),
  });
  const result = await response.json();
  if (response.status === 401 && result?.authRequired) {
    location.reload();
    throw Object.assign(Error(result.error || '원격 기기 인증이 필요합니다.'), { status: 401 });
  }
  if (!response.ok) throw Object.assign(Error(result.error), { status: response.status, continuation: result.continuation });
  return result;
}

const route = (id = room?.id) => '/api/rooms/' + encodeURIComponent(id);
const running = () => ['running', 'stopping'].includes(room?.run?.status);
const awaitingRun = () => acceptedRun?.roomId === room?.id && acceptedRun?.id !== room?.run?.id;
const byId = (items, id) => items.find(item => item.id === id);
const draftScope = (roomId, taskId) => taskId ? roomId + ':' + taskId : roomId;
const taskById = id => byId(room?.tasks || [], id);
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
    renderComposer();
    return { ok: false, error: error.message };
  }
}

function renderRoomModels() {
  const bar = $('telemetry-bar');
  const list = $('room-models');
  const show = Boolean(room && !room.demo);
  bar.hidden = !show;
  $('room-coordinator-wrap').hidden = !show;
  if (!show) return;

  const coord = agentIds.includes(room.coordinator) ? room.coordinator : 'codex';
  const coordSelect = $('room-coordinator-select');
  if (coordSelect.value !== coord) coordSelect.value = coord;
  coordSelect.disabled = running() || sending;

  const models = agentIds.map(id => roomModel(id) || byId(links, id)?.defaultModel);
  const efforts = agentIds.map(id => room.preferredEfforts?.[id] || '');
  const contexts = agentIds.map(id => room.contexts?.[id] || null);
  const signature = JSON.stringify([models, efforts, contexts]);
  if (list.dataset.signature === signature) return;
  list.dataset.signature = signature;
  list.replaceChildren(...agentIds.map((id, index) => {
    const item = node('li', 'room-model ' + id);
    const value = models[index];
    const effort = efforts[index];
    const ctx = contextSummary(contexts[index]);
    const dot = node('span', 'room-model-dot');
    dot.setAttribute('aria-hidden', 'true');
    item.append(dot, node('strong', '', people[id].name));
    if (value?.id) item.append(node('span', 'room-model-id', value.id));
    if (effort) item.append(node('small', 'room-model-effort', effort));
    else if (value?.id && value.basis === 'default') item.append(node('small', '', '기본'));
    if (ctx) {
      // 퍼센트 칩은 컨텍스트 사용률입니다. 화면 읽기 프로그램은 '컨텍스트 사용'을 함께 읽고, 마우스를 올리면 토큰 수가 보입니다.
      const badge = node('span', 'room-model-ctx is-' + ctx.level);
      badge.append(node('span', 'sr-only', '컨텍스트 사용 '), ctx.percent !== null ? `${Math.round(ctx.percent)}%` : formatTokens(contexts[index].limit));
      badge.title = '컨텍스트 사용률 · ' + ctx.title;
      item.append(badge);
    }
    item.title = [people[id].name, modelText(value), effort && 'Effort ' + effort, ctx && '컨텍스트 ' + ctx.title].filter(Boolean).join(' · ');
    return item;
  }));
}

// 620px 이하(4차 B): 에이전트 줄(에이전트별 모델·사용률, 진행자 선택)을 상단 바에서 빼서 ⋯ 목록 맨 앞에 둡니다.
// 넓은 화면에서는 상단 바 둘째 줄(원래 자리)로 되돌립니다. 같은 요소를 옮기므로 id·이벤트·선택 값이 그대로 유지됩니다.
function placeTelemetry() {
  const bar = $('telemetry-bar');
  if (narrowScreen.matches) {
    if (bar.parentElement !== $('header-more')) $('header-more').prepend(bar);
  } else if (bar.parentElement === $('header-more')) {
    document.querySelector('.workspace-head').append(bar);
  }
}
placeTelemetry();
narrowScreen.addEventListener('change', placeTelemetry);

function renderEngineStrip() {
  for (const pill of document.querySelectorAll('#engine-dots .engine-pill')) {
    const id = pill.dataset.engine;
    const link = byId(links, id);
    pill.classList.toggle('is-ok', Boolean(link?.installed && link.loggedIn === true));
    pill.classList.toggle('is-warn', Boolean(link && (!link.installed || link.loggedIn === false)));
    pill.title = `${people[id].product} · ${connectionLabel(id)}`;
  }
  const enginesBtn = $('sidebar-engines');
  if (enginesBtn) {
    const soon = earliestBillingAlert();
    enginesBtn.classList.toggle('is-billing-soon', Boolean(soon));
    enginesBtn.title = soon
      ? `${t('sidebar.enginesAria')} · ${soon.agentName} ${t('billing.ddayBanner', { days: soon.daysLeft })}`
      : t('sidebar.enginesAria');
  }
}

function syncInspectorToggle() {
  const btn = $('toggle-inspector');
  if (!btn) return;
  const open = window.innerWidth > 880
    ? !document.body.classList.contains('inspector-collapsed')
    : document.body.classList.contains('show-inspector');
  btn.setAttribute('aria-expanded', String(open));
  btn.classList.toggle('is-active', open);
  btn.title = open ? '작업대 패널 닫기' : '작업대 패널 열기';
}

function setInspectorOpen(open) {
  if (window.innerWidth > 880) {
    document.body.classList.toggle('inspector-collapsed', !open);
    try { localStorage.setItem(inspectorKey, open ? '1' : '0'); } catch {}
    syncInspectorToggle();
    return;
  }
  const showing = document.body.classList.contains('show-inspector');
  if (Boolean(open) !== showing) togglePanel(open ? 'inspector' : null);
}

function togglePanel(panel) {
  const show = panel && !document.body.classList.contains('show-' + panel);
  document.body.classList.toggle('show-rooms', show && panel === 'rooms');
  document.body.classList.toggle('show-inspector', show && panel === 'inspector');
  $('toggle-rooms').setAttribute('aria-expanded', String(Boolean(show && panel === 'rooms')));
  $('close-panels').hidden = !show;
  syncInspectorToggle();
}

function setStudioTab(tab) {
  studioTab = tab;
  for (const btn of document.querySelectorAll('.studio-tab')) {
    const active = btn.dataset.studioTab === tab;
    btn.classList.toggle('is-active', active);
    btn.setAttribute('aria-selected', String(active));
  }
  $('studio-pane-team').hidden = tab !== 'team';
  $('studio-pane-tasks').hidden = tab !== 'tasks';
  $('studio-pane-history').hidden = tab !== 'history';
  $('studio-pane-code').hidden = tab !== 'code';
  if ($('studio-pane-preview')) $('studio-pane-preview').hidden = tab !== 'preview';
  document.body.classList.toggle('inspector-preview-wide', tab === 'preview');
  if (tab === 'team') ensureClaudeModels();
  codeUi?.sync(tab);
  previewUi?.sync(tab);
}

function sidebarSvg(paths, className) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('viewBox', '0 0 16 16');
  svg.setAttribute('width', '14');
  svg.setAttribute('height', '14');
  svg.setAttribute('fill', 'none');
  svg.setAttribute('stroke', 'currentColor');
  svg.setAttribute('stroke-width', '1.5');
  svg.setAttribute('stroke-linecap', 'round');
  svg.setAttribute('stroke-linejoin', 'round');
  svg.setAttribute('aria-hidden', 'true');
  if (className) svg.setAttribute('class', className);
  for (const d of paths) {
    const p = document.createElementNS('http://www.w3.org/2000/svg', 'path');
    p.setAttribute('d', d);
    svg.append(p);
  }
  return svg;
}

function relativeAge(iso) {
  if (!iso) return '';
  const ts = Date.parse(iso);
  if (!Number.isFinite(ts)) return '';
  const mins = Math.floor(Math.max(0, Date.now() - ts) / 60000);
  if (mins < 2) return t('time.justNow');
  if (mins < 60) return t('time.minsAgo', { n: mins });
  const hours = Math.floor(mins / 60);
  if (hours < 24) return t('time.hoursAgo', { n: hours });
  const days = Math.floor(hours / 24);
  if (days === 1) return t('time.yesterday');
  if (days < 7) return t('time.daysAgo', { n: days });
  const d = new Date(ts);
  return `${d.getMonth() + 1}/${d.getDate()}`;
}

function sessionDotClass(value) {
  if (['running', 'stopping'].includes(value.status)) return 'is-running';
  if (value.attention === 'approval') return 'is-approval';
  if (value.attention === 'reply') return 'is-reply';
  if (value.attention === 'failed') return 'is-failed';
  if (value.pendingPlan) return 'is-plan';
  return 'is-idle';
}

function renderSessionLink(value, isDemo = false) {
  const link = button('room-link', undefined, () => selectRoom(value.id));
  link.dataset.roomId = value.id;
  const dot = node('span', 'session-dot ' + sessionDotClass(value));
  dot.setAttribute('aria-hidden', 'true');
  const title = node('span', 'room-name', value.name);
  link.append(dot, title);
  const attention = attentionLabels[value.attention];
  if (['running', 'stopping'].includes(value.status)) {
    link.append(node('span', 'room-activity', '진행 중'));
    if (value.attention === 'approval') link.append(node('span', 'room-attention is-approval', attention));
  } else if (attention) {
    link.append(node('span', 'room-attention is-' + value.attention, attention));
  } else if (value.pendingPlan) {
    link.append(node('span', 'room-activity', '계획 대기'));
  } else if (isDemo) {
    link.append(node('span', 'room-demo', '데모'));
  } else {
    const age = relativeAge(value.updatedAt);
    if (age) link.append(node('span', 'session-time', age));
  }
  if (room?.id === value.id) link.setAttribute('aria-current', 'page');
  return link;
}

function collectProjects() {
  const byKey = new Map();
  for (let i = 0; i < rooms.length; i += 1) {
    const item = rooms[i];
    if (item.demo) continue;
    const key = projectKeyForRoom(item);
    let group = byKey.get(key);
    if (!group) {
      group = {
        key,
        workspace: item.workspace || '',
        rawName: '',
        sessions: [],
        order: i,
      };
      byKey.set(key, group);
    }
    if (item.projectName) group.rawName = item.projectName;
    group.sessions.push({ item, index: i });
  }
  const rankSession = entry => {
    const running = ['running', 'stopping'].includes(entry.item.status) ? 1 : 0;
    const ts = Date.parse(entry.item.updatedAt || '') || 0;
    return { running, ts };
  };
  const groups = [...byKey.values()].map(group => {
    group.sessions.sort((a, b) => {
      const ra = rankSession(a);
      const rb = rankSession(b);
      if (ra.running !== rb.running) return rb.running - ra.running;
      if (ra.ts !== rb.ts) return rb.ts - ra.ts;
      return a.index - b.index;
    });
    const sessions = group.sessions.map(e => e.item);
    const latest = rankSession(group.sessions[0]);
    const name = group.workspace ? (group.rawName || pathBase(group.workspace)) : t('sidebar.generalGroup');
    const hasRunning = sessions.some(s => ['running', 'stopping'].includes(s.status));
    const urgent = sessions.find(s => s.attention === 'approval')?.attention
      || sessions.find(s => s.attention === 'reply')?.attention
      || sessions.find(s => s.attention === 'failed')?.attention
      || '';
    const sample = sessions[0];
    return {
      key: group.key,
      workspace: group.workspace,
      name,
      hasCustomName: Boolean(group.rawName),
      sessions,
      hasRunning,
      urgent,
      coordinator: sample?.coordinator || 'codex',
      ghAccount: sample?.ghAccount || '',
      score: latest,
      order: group.order,
    };
  });
  groups.sort((a, b) => {
    const aGeneral = a.key === '__general__' ? 1 : 0;
    const bGeneral = b.key === '__general__' ? 1 : 0;
    if (aGeneral !== bGeneral) return aGeneral - bGeneral;
    if (a.score.running !== b.score.running) return b.score.running - a.score.running;
    if (a.score.ts !== b.score.ts) return b.score.ts - a.score.ts;
    return a.order - b.order;
  });
  return groups;
}

function openProjectRename(group) {
  if (!group?.workspace) return;
  const form = $('project-rename-form');
  form.elements.workspace.value = group.workspace;
  form.elements.name.value = group.hasCustomName ? group.name : '';
  form.elements.name.placeholder = `기본값: ${pathBase(group.workspace)}`;
  $('project-rename-path').textContent = group.workspace;
  $('project-rename-error').textContent = '';
  openModal($('project-rename-dialog'));
  form.elements.name.focus();
}

function renderCreateProjectPicks(selectedWorkspace) {
  const box = $('create-project-picks');
  if (!box) return;
  const projects = collectProjects().filter(g => g.workspace);
  if (!projects.length) {
    box.hidden = true;
    box.replaceChildren();
    return;
  }
  box.hidden = false;
  const form = $('create-form');
  const setSelection = (workspace, projectName = '', coordinator = '', ghAccount = '') => {
    form.elements.workspace.value = workspace;
    if (coordinator) form.elements.coordinator.value = coordinator;
    if (form.elements.ghAccount && ghAccount !== undefined) form.elements.ghAccount.value = ghAccount;
    $('create-title').textContent = projectName ? `새 세션 · ${projectName}` : '새 세션';
    for (const chip of box.querySelectorAll('.project-pick-chip')) {
      chip.classList.toggle('is-active', chip.dataset.workspace === workspace);
    }
  };
  const chips = projects.map(p => {
    const chip = button('project-pick-chip' + (selectedWorkspace === p.workspace ? ' is-active' : ''), p.name, () => {
      setSelection(p.workspace, p.name, p.coordinator, p.ghAccount);
    });
    chip.dataset.workspace = p.workspace;
    chip.title = p.workspace;
    return chip;
  });
  const noneChip = button('project-pick-chip' + (!selectedWorkspace ? ' is-active' : ''), '폴더 없음', () => {
    setSelection('', '', '', '');
  });
  noneChip.dataset.workspace = '';
  box.replaceChildren(...chips, noneChip);
}

function openCreateSession({ workspace = '', coordinator = '', ghAccount = '', projectName = '' } = {}) {
  const form = $('create-form');
  form.reset();
  form.elements.workspace.value = workspace || '';
  if (coordinator && agentIds.includes(coordinator)) form.elements.coordinator.value = coordinator;
  if (form.elements.ghAccount) form.elements.ghAccount.value = ghAccount || '';
  const resolvedName = projectName || (workspace ? (collectProjects().find(p => p.workspace === workspace)?.name || pathBase(workspace)) : '');
  $('create-title').textContent = resolvedName ? `새 세션 · ${resolvedName}` : '새 세션';
  $('create-error').textContent = '';
  renderCreateProjectPicks(workspace || '');
  openModal($('create-dialog'));
  form.elements.name.focus();
}

function renderRooms() {
  const list = $('rooms');
  const previousFocus = list.contains(document.activeElement) && document.activeElement.dataset.roomId;
  const groups = collectProjects();
  const demoRooms = rooms.filter(item => item.demo);
  const children = groups.map(group => {
    const collapsed = collapsedProjects.has(group.key);
    const hasActive = group.sessions.some(item => item.id === room?.id);
    const section = node('section', 'project-group' + (collapsed ? ' is-collapsed' : '') + (hasActive ? ' has-active' : ''));
    section.dataset.projectKey = group.key;

    const head = node('div', 'project-header');
    const toggle = button('project-toggle', undefined, () => {
      if (collapsedProjects.has(group.key)) collapsedProjects.delete(group.key);
      else collapsedProjects.add(group.key);
      saveCollapsedProjects();
      renderRooms();
    });
    toggle.setAttribute('aria-expanded', String(!collapsed));
    toggle.title = group.workspace ? `${group.name} (${group.workspace})` : group.name;
    const chevron = sidebarSvg(['M6 4.5 9.5 8 6 11.5'], 'project-chevron');
    const folderIcon = group.workspace
      ? sidebarSvg(['M2.25 4.25A1.25 1.25 0 0 1 3.5 3h2.6l1.3 1.5h5.1a1.25 1.25 0 0 1 1.25 1.25v6A1.25 1.25 0 0 1 12.5 13h-9a1.25 1.25 0 0 1-1.25-1.25z'], 'project-folder-icon')
      : sidebarSvg(['M3 4.25h10a1 1 0 0 1 1 1v5.5a1 1 0 0 1-1 1H6.5L3.5 13.75v-2H3a1 1 0 0 1-1-1v-5.5a1 1 0 0 1 1-1Z'], 'project-folder-icon');
    const label = node('span', 'project-name', group.name);
    toggle.append(chevron, folderIcon, label);
    if (collapsed && (group.hasRunning || group.urgent)) {
      const stateDot = node('span', 'session-dot ' + (group.hasRunning ? 'is-running' : 'is-' + group.urgent));
      stateDot.setAttribute('aria-hidden', 'true');
      toggle.append(stateDot);
    }

    const actions = node('div', 'project-actions');
    if (group.workspace) {
      const renameBtn = button('project-action-btn', undefined, () => openProjectRename(group));
      renameBtn.append(sidebarSvg(['M10.75 2.75 13.25 5.25 6 12.5H3.5V10z']));
      renameBtn.setAttribute('aria-label', `${group.name} 프로젝트 이름 변경`);
      renameBtn.title = '프로젝트 이름 변경';
      actions.append(renameBtn);
    }
    const addBtn = button('project-action-btn', undefined, () => openCreateSession({
      workspace: group.workspace,
      coordinator: group.coordinator,
      ghAccount: group.ghAccount,
      projectName: group.workspace ? group.name : '',
    }));
    addBtn.append(sidebarSvg(['M8 3.25v9.5M3.25 8h9.5']));
    addBtn.setAttribute('aria-label', `${group.name}에 새 세션 추가`);
    addBtn.title = '새 세션 추가';
    actions.append(addBtn);

    head.append(toggle, actions);
    section.append(head);

    const sessionsBox = node('div', 'project-sessions');
    sessionsBox.hidden = collapsed;
    sessionsBox.replaceChildren(...group.sessions.map(item => renderSessionLink(item, false)));
    section.append(sessionsBox);
    return section;
  });

  if (demoRooms.length) {
    const divider = node('div', 'rooms-divider');
    divider.setAttribute('role', 'separator');
    children.push(divider);
    for (const demoRoom of demoRooms) children.push(renderSessionLink(demoRoom, true));
  }

  list.replaceChildren(...children);
  if (previousFocus) list.querySelector('[data-room-id="' + CSS.escape(previousFocus) + '"]')?.focus();
  const wsList = $('recent-workspaces');
  if (wsList) {
    const uniquePaths = [...new Set(rooms.filter(r => !r.demo && r.workspace).map(r => r.workspace))];
    wsList.replaceChildren(...uniquePaths.map(p => {
      const opt = document.createElement('option');
      opt.value = p;
      return opt;
    }));
  }
}

function updateRoomSummary(summary) {
  const index = rooms.findIndex(item => item.id === summary.id);
  if (index === -1) rooms.unshift(summary);
  else if (JSON.stringify(rooms[index]) === JSON.stringify(summary)) return;
  else rooms[index] = summary;
  renderRooms();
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

function messageNode(item, enableActions = false) {
  if (item.author === 'system') return node('p', 'system-message' + (item.error ? ' error' : ''), item.text);
  const person = people[item.author] || people.user;
  const article = node('article', 'message ' + item.author + (item.steering ? ' is-steering' : ''));
  const content = node('div', 'message-content');
  const head = node('header', 'message-head');
  const time = node('time', 'message-time', clock.format(new Date(item.at)));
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
  const quorumCard = node('section', 'quorum-card');
  const attachments = node('div', 'message-attachments');
  const trace = document.createElement('details');
  trace.className = 'message-trace';
  const traceSummary = node('summary', 'message-trace-summary disclosure');
  const traceList = node('ul', 'trace-list');
  trace.append(traceSummary, traceList);
  const reviewers = node('p', 'message-reviewers');
  const questions = node('div', 'message-questions');
  quorumCard.hidden = attachments.hidden = trace.hidden = reviewers.hidden = questions.hidden = true;
  content.append(head, quorumCard, body, attachments, trace, reviewers, questions);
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

function dayKey(at) {
  const d = new Date(at);
  return Number.isFinite(d.getTime()) ? `${d.getFullYear()}-${d.getMonth()}-${d.getDate()}` : '';
}

// 실패 종류(entry.failure.kind)별 한 줄 원인과 다음 행동입니다. 기존 오류 본문은 그대로 두고 아래에 덧붙입니다.
// retry: 다시 시도 버튼이 보일 때의 안내, rest: 버튼이 없을 때의 안내입니다.
const failureNotes = {
  timeout: { label: '제한 시간 초과', retry: '다시 시도하면 같은 세션에서 이어서 진행합니다.', rest: '' },
  approval: { label: '승인 받지 못함', retry: '필요한 도구·앱 권한을 확인한 뒤 다시 시도하세요.', rest: '필요한 도구·앱 권한을 확인하세요.' },
  connection: { label: '연결 문제', retry: '연결 · 사용량에서 CLI 상태를 확인한 뒤 다시 시도하세요.', rest: '연결 · 사용량에서 CLI 상태를 확인하세요.' },
  session: {
    label: '세션 문제',
    retry: '팀 탭에서 이 참여자의 세션 초기화를 누른 뒤 다시 시도하세요.', rest: '팀 탭에서 이 참여자의 세션 초기화를 누른 뒤 메시지를 다시 보내세요.',
    taskRetry: '이 작업의 세션 초기화를 누른 뒤 다시 시도하세요.', taskRest: '이 작업의 세션 초기화를 누른 뒤 다시 지시하세요.',
  },
  empty: { label: '빈 응답', retry: '다시 시도하면 같은 요청을 다시 보냅니다.', rest: '' },
  stopped: { label: '중단됨', retry: '필요하면 같은 요청으로 다시 시도하세요.', rest: '' },
  unknown: { label: '원인 미확인', retry: '위 내용을 확인한 뒤 다시 시도하세요.', rest: '위 내용을 확인하세요.' },
};
let messageRetrying = false;

function canRetryEntry(entry, index, lastUserIndex, feedTaskId) {
  if (entry.pending || entry.failure?.retryable !== true || !agentIds.includes(entry.author) || index < lastUserIndex) return false;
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
function renderFailure(item, entry, retryOpen, feedTaskId, notice = '') {
  const note = !entry.pending && failureNotes[entry.failure?.kind];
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
    box.append(line, retryButton, error);
    item.querySelector('.message-body').after(box);
  }
  box.hidden = false;
  box.classList.toggle('is-stopped', entry.interrupted === true && entry.error !== true);
  const noticeEl = box.querySelector('.message-failure-notice');
  statusText(noticeEl, notice);
  noticeEl.hidden = !notice;
  const inTask = Boolean(feedTaskId || entry.taskId);
  const action = retryOpen ? (inTask && note.taskRetry) || note.retry : (inTask && note.taskRest) || note.rest;
  statusText(box.querySelector('.message-failure-kind'), note.label);
  const text = box.querySelector('.message-failure-text');
  statusText(text, action);
  text.hidden = !action;
  const retryButton = box.querySelector('.message-retry');
  retryButton.hidden = !retryOpen;
  retryButton.disabled = running() || sending || awaitingRun() || taskRetrying || messageRetrying;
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
  summary.append(node('span', 'message-opinions-label'));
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
  item.tabIndex = -1;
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
  const lastUserIndex = entries.findLastIndex(item => item.author === 'user');
  const questionTarget = activeQuestionId(feedTaskId);
  const answering = sending || running() || awaitingRun();
  // 그릴 순서를 정합니다. 공용 채팅은 같은 실행의 참여자 의견을 진행자 결론 앞의 묶음으로 모으고,
  // 하위 작업 대화(feedTaskId)는 접지 않습니다. 이미 제자리에 있는 요소는 옮기지 않습니다.
  const layout = feedTaskId
    ? { units: entries.map((_, index) => ({ kind: 'entry', index })) }
    : opinionGroups(entries, { activeRunId: running() ? room?.run?.id : undefined });
  // 공용 채팅에서 이미 다시 시도한 실패는 '이전 시도 N건 실패' 한 줄로 접습니다(의견 묶음에 든 메시지는 그대로 둡니다).
  const retry = feedTaskId ? null : retryGroups(entries, { skip: layout.groupOf });
  const units = feedTaskId ? layout.units : withRetryGroups(layout.units, retry);
  // 도구 이름·모델 칩은 그 에이전트의 바로 앞 메시지와 달라졌을 때만 보입니다. 접는 묶음에 든 메시지는 묶음 밖의 앞 메시지로 세지 않습니다.
  const grouped = new Set([...(layout.groupOf?.keys() || []), ...(retry?.groupOf.keys() || [])]);
  const metaShown = headMeta(entries, { grouped });
  // 작업 카드의 스플릿 보기·이어서 지시는 가장 최근 작업 카드에만 늘 보입니다.
  const latestTaskIndex = feedTaskId ? -1 : entries.findLastIndex(entry => entry.taskId && entry.author !== 'system');
  // 바로 위에 의견 묶음이 붙은 결론입니다. 묶음 줄에 이름이 나오므로 결론 아래 '의견을 보탠 참여자' 줄은 숨깁니다.
  const groupedConclusions = new Set(layout.units.filter(unit => unit.kind === 'group' && unit.conclusion >= 0).map(unit => unit.conclusion));
  for (const [entryIndex, entry] of entries.entries()) {
    keep.add(entry.id);
    let item = cached.get(entry.id);
    if (!item) {
      item = messageNode(entry, showDates);
      item.dataset.id = entry.id;
    }
    items[entryIndex] = item;
    const body = item.querySelector('.message-body');
    if (!body) continue;
    const latest = entry.id === latestId;
    let label = item.querySelector('.message-latest');
    if (latest && !label) {
      label = node('span', 'message-latest', '마지막 메시지');
      item.querySelector('.message-head').append(label);
    } else if (!latest) label?.remove();
    item.classList.toggle('latest-message', latest);
    item.classList.toggle('is-latest-task', entryIndex === latestTaskIndex);
    const showMeta = metaShown[entryIndex];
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
    const failure = !entry.pending && failureNotes[entry.failure?.kind] ? splitFailureText(entry) : null;
    const notice = failure?.notice || '';
    const text = notice ? failure.body : entry.text || (entry.pending && !activity ? '답변을 준비하고 있어요…' : '');
    body.hidden = !text;
    if (body.dataset.text !== text) {
      renderMarkdown(body, text);
      body.dataset.text = text;
    }
    body.dataset.copy = entry.text || '';
    body.classList.toggle('error', Boolean(entry.error) && !notice && result?.state !== 'blocked' && result?.state !== 'unverified');
    body.classList.toggle('pending', Boolean(entry.pending));
    renderFailure(item, entry, canRetryEntry(entry, entryIndex, lastUserIndex, feedTaskId), feedTaskId, notice);
    const quorumEl = item.querySelector('.quorum-card');
    if (quorumEl) {
      quorumUi.renderVerdictCard(quorumEl, entry, { room, gitInfo, isBusy: running() || sending });
    }
    const attachmentsEl = item.querySelector('.message-attachments');
    if (attachmentsEl) {
      const attachList = Array.isArray(entry.attachments) ? entry.attachments : [];
      const attachKey = JSON.stringify(attachList);
      if (attachmentsEl.dataset.list !== attachKey) {
        attachmentsEl.dataset.list = attachKey;
        attachmentsEl.hidden = !attachList.length;
        const peerImages = attachList.map(att => ({
          url: att.url || (route() + '/attachments/' + encodeURIComponent(att.file)),
          name: att.name || '첨부 이미지',
        }));
        const nodes = attachList.map(att => {
          const url = att.url || (route() + '/attachments/' + encodeURIComponent(att.file));
          const btn = button('message-attachment-btn', undefined, () => composerExtras.openImageModal(url, att.name, { peerImages }));
          btn.title = att.name || '첨부 이미지';
          btn.setAttribute('aria-label', (att.name || '첨부 이미지') + ' 크게 보기');
          const img = document.createElement('img');
          img.className = 'message-attachment-img';
          img.src = url;
          img.alt = att.name || '첨부 이미지';
          img.loading = 'lazy';
          btn.append(img);
          return btn;
        });
        if (peerImages.length >= 2) {
          nodes.push(button('quiet-button message-compare-btn', '전후 비교', () => composerExtras.openImageModal(peerImages.at(-1).url, peerImages.at(-1).name, { peerImages, compare: true })));
        }
        attachmentsEl.replaceChildren(...nodes);
      }
    }
    const traceEl = item.querySelector('.message-trace');
    if (traceEl) {
      const traceListData = Array.isArray(entry.trace) ? entry.trace : [];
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
    const reviewers = item.querySelector('.message-reviewers');
    const names = Array.isArray(entry.reviewedBy) ? entry.reviewedBy.map(id => people[id]?.name).filter(Boolean) : [];
    const showReviewers = names.length > 0 && !groupedConclusions.has(entryIndex);
    reviewers.hidden = !showReviewers;
    statusText(reviewers, showReviewers ? '의견을 보탠 참여자 · ' + names.join(', ') : '');
    const questions = item.querySelector('.message-questions');
    const list = Array.isArray(entry.questions) ? entry.questions : [];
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
  if (!link.installed) return '설치 필요';
  if (link.loggedIn === false) return '로그인 필요';
  if (link.loggedIn === true) return '연결됨';
  return checking ? '확인 중' : '응답 확인 필요';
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

function agentEffortOptions(id) {
  const link = byId(links, id);
  const activeId = room?.preferredModels?.[id] || roomModel(id)?.id || link?.defaultModel?.id || '';
  const modelEntry = (link?.availableModels || []).find(m => m.id === activeId);
  const base = Array.isArray(modelEntry?.efforts) && modelEntry.efforts.length
    ? modelEntry.efforts
    : (defaultEffortLevels[id] || []);
  const current = (!room?.demo && room?.preferredEfforts?.[id]) || '';
  return current && !base.includes(current) ? [...base, current] : base;
}

async function applyMemberEffort(id, effortValue) {
  if (!room || room.demo) return;
  const trimmed = String(effortValue || '').trim().toLowerCase();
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
  const result = await saveRoomSettings({ preferredModels: nextPreferred });
  if (result?.ok) {
    memberModelCustom.delete(id);
    setMemberModelFeedback(id, trimmed ? '적용됨' : '기본 모델로 변경됨', false);
  } else {
    setMemberModelFeedback(id, result?.error || '모델을 변경하지 못했습니다.', true);
  }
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
  const linkCatalogKey = agentIds.map(id => (byId(links, id)?.availableModels?.length || 0) + ':' + (byId(links, id)?.defaultEffort || ''));
  const customKey = [...memberModelCustom].sort();
  const feedbackKey = agentIds.map(id => memberModelFeedback[id] || null);
  const signature = JSON.stringify([states, models, activeProfiles, contexts, sessions, enabled, preferred, preferredEfforts, linkCatalogKey, customKey, feedbackKey, isRunning, sending, Boolean(room?.demo)]);
  if (list.dataset.signature !== signature) {
    list.dataset.signature = signature;
    // 다시 그려도 펼친 카드와 초점(펼침 줄·모델 선택·직접 입력·Effort)은 그대로 둡니다.
    const activeEl = list.contains(document.activeElement) ? document.activeElement : null;
    const focusedAgent = activeEl?.closest('.member-more') ? activeEl.closest('.member-card')?.dataset.agent : '';
    const focusedRole = activeEl?.classList.contains('member-model-select')
      ? 'select'
      : activeEl?.classList.contains('member-effort-select')
        ? 'effort'
        : activeEl?.classList.contains('member-model-input')
          ? 'input'
          : activeEl?.classList.contains('member-more-summary')
            ? 'summary'
            : '';
    list.replaceChildren(...agentIds.map((id, index) => {
      const person = people[id];
      const activeMember = enabled.includes(id);
      const state = activeMember ? states[index] : '비활성';
      const effortVal = preferredEfforts[id] || '';
      const row = button('member', undefined, () => {
        if (activeMember) mention(id);
      });
      row.disabled = !activeMember;
      row.setAttribute('aria-label', ['@' + person.name + ' 멘션', state, modelText(models[index]), effortVal && 'Effort ' + effortVal].filter(Boolean).join(', '));
      row.title = [person.product, modelText(models[index]), effortVal && 'Effort ' + effortVal].filter(Boolean).join(' · ');
      // 접힌 줄은 이름과 모델 이름(및 Effort)만 한 줄로 보입니다.
      const info = node('span', 'member-info');
      info.append(node('span', 'member-name', person.name));
      const memberModel = models[index]?.id || modelText(models[index]);
      if (memberModel) info.append(node('span', 'member-model', memberModel));
      if (effortVal) info.append(node('span', 'member-effort-badge', effortVal));
      const inactive = !activeMember || /실패|필요|중단/.test(state);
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
        modelInput.maxLength = 80;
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
        effortSelect.disabled = isRunning || sending;
        effortSelect.setAttribute('aria-label', person.name + ' 추론 강도(Effort)');
        if (isRunning) effortSelect.title = '요청이 진행 중일 때는 Effort를 바꿀 수 없습니다.';

        const activeLink = byId(links, id);
        const activeModelEntry = (activeLink?.availableModels || []).find(m => m.id === (models[index]?.id || ''));
        const cliDefaultEffort = activeLink?.defaultEffort || activeModelEntry?.defaultEffort || '';
        const defaultEffortOpt = document.createElement('option');
        defaultEffortOpt.value = '';
        defaultEffortOpt.textContent = cliDefaultEffort ? `기본 (${cliDefaultEffort})` : '기본 (자동)';
        effortSelect.append(defaultEffortOpt);

        for (const level of agentEffortOptions(id)) {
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
          resetBtn.setAttribute('aria-label', person.name + ' 공용 CLI 세션 초기화');
          extras.append(resetBtn);
        }
        moreBody.append(extras);
      }
      li.append(more);
      return li;
    }));
    if (focusedAgent && focusedRole) {
      const selector = focusedRole === 'select'
        ? '.member-model-select'
        : focusedRole === 'effort'
          ? '.member-effort-select'
          : focusedRole === 'input'
            ? '.member-model-input'
            : '.member-more-summary';
      list.querySelector('.member-card[data-agent="' + CSS.escape(focusedAgent) + '"] ' + selector)?.focus();
    }
  }

  const shellWrap = $('team-shell-wrap');
  const shellInput = $('team-allow-shell');
  if (shellWrap && shellInput) {
    shellWrap.hidden = !room || room.demo || !room.workspace || !enabled.includes('claude');
    shellInput.checked = Boolean(room?.allowTestShell);
    shellInput.disabled = sending;
  }
  const fullWrap = $('team-full-access-wrap');
  const fullInput = $('team-full-access');
  if (fullWrap && fullInput) {
    fullWrap.hidden = !room || room.demo || !room.workspace;
    fullInput.checked = Boolean(room?.fullAccess);
    fullInput.disabled = sending;
  }
  renderFullAccessToggle();
  renderGhAccountControls();

  // 규칙 본문은 4줄까지만 보이고 '더 보기'로 펼칩니다(실행 요청 글과 같은 방식).
  setRequestText($('studio-notes-preview'), $('studio-notes-toggle'),
    room?.demo ? '데모 방에서는 규칙 편집을 지원하지 않습니다.' : room?.notes || '프로젝트 규칙이 아직 없습니다.');
  const inlineSettingsBtn = $('open-settings-inline');
  if (inlineSettingsBtn) inlineSettingsBtn.hidden = !room || room.demo;

  const summaryEl = $('studio-workspace-summary');
  const fieldsEl = $('studio-workspace-fields');
  if (summaryEl && fieldsEl) {
    summaryEl.hidden = !room;
    if (room) {
      const coordName = people[room.coordinator]?.name || '코덱';
      const rows = [
        ['기본 진행자', coordName],
        ['방 유형', room.demo ? '체험 데모' : room.workspace ? shortPath(room.workspace) : '폴더 미지정', room.workspace || ''],
        ...(gitInfo?.isGit && gitInfo.branch ? [['Git 브랜치', gitInfo.branch]] : []),
        ['활성 참여자', enabled.map(id => people[id].name).join(' · ')],
      ];
      if (!room.demo && roomMemory && memoryRoomId === room.id) {
        const memParts = [];
        if (roomMemory.files?.length) memParts.push(`지침 ${roomMemory.files.map(f => f.path).join(', ')}`);
        if (roomMemory.skills?.length) memParts.push(`스킬 ${roomMemory.skills.length}개`);
        if (roomMemory.commands?.length) memParts.push(`명령 ${roomMemory.commands.length}개`);
        if (room.compactedMemory?.coveredCount) {
          memParts.push(`${room.compactedMemory.mode === 'llm' ? 'AI 압축' : '압축됨'}(${room.compactedMemory.coveredCount}건)`);
        }
        if (memParts.length || room.messages?.length >= 12) {
          rows.push(['메모리 · 스킬', memParts.join(' · ') || '일반 대화 유지']);
        }
      }
      if (!room.demo) {
        const repShort = modelReputation.length
          ? modelReputation.slice(0, 3).map(m => `${m.modelId} ×${Number(m.weight ?? 1).toFixed(2)}`).join(' · ')
          : '기록 없음';
        const repFull = modelReputation.length
          ? modelReputation.map(m => `${m.modelId}: ×${Number(m.weight ?? 1).toFixed(2)} (점수 ${m.score ?? 0}, 검증 ${m.events?.verifyPass || 0}/${m.events?.verifyFail || 0})`).join('\n')
          : '';
        rows.push(['모델 평판', repShort, repFull]);
        const chainLen = Array.isArray(room.decisionChain) ? room.decisionChain.length : 0;
        rows.push(['의사결정 원장', `${chainLen}건`]);
      }
      fieldsEl.replaceChildren(...rows.map(([term, value, full]) => {
        const row = node('div');
        const dd = node('dd', '', value);
        if (full) dd.title = full;
        if (term === '메모리 · 스킬' && !room.demo && !isRunning && !sending) {
          if (room.messages?.length >= 12) {
            const cBtn = button('quiet-button', compacting ? '압축 중…' : '지금 압축', () => compactCurrentRoom());
            cBtn.disabled = compacting;
            dd.append(' ', cBtn);
          }
          if (room.workspace && room.compactedMemory?.summary) {
            const sBtn = button('quiet-button', '메모리 저장', () => saveCompactedMemory());
            sBtn.disabled = compacting;
            dd.append(' ', sBtn);
          }
        }
        if (term === '모델 평판' && !room.demo) {
          dd.append(' ', button('quiet-button', '상세 · 초기화', () => quorumUi.openReputationDialog()));
        }
        if (term === '의사결정 원장' && !room.demo) {
          dd.append(' ', button('quiet-button', '원장 보기', () => quorumUi.openDecisionLedger(room)));
        }
        row.append(node('dt', '', term), dd);
        return row;
      }));
    }
  }
}

function renderTasks() {
  const tasks = room?.tasks || [];
  $('task-count').textContent = String(tasks.length);
  const filtered = tasks.filter(task => {
    if (taskFilter === 'active') return ['queued', 'running', 'error', 'blocked', 'stopped', 'unverified'].includes(task.status);
    if (taskFilter === 'done') return task.status === 'done';
    return true;
  });
  $('tasks-empty').hidden = filtered.length > 0;
  statusText($('tasks-empty'), tasks.length && !filtered.length ? '선택한 필터에 맞는 작업이 없습니다.' : '작업을 시작하면 담당자와 진행 상태를 여기에 표시합니다.');

  const active = running() && (!['discuss', 'auto'].includes(room.run.mode) || room.run.taskIds?.length);
  $('execution-progress').hidden = !active;
  if (active) {
    const ids = room.run.taskIds || [];
    const processed = tasks.filter(task => ids.includes(task.id) && !['queued', 'running'].includes(task.status)).length;
    $('execution-stage').textContent = room.run.stage;
    $('execution-count').textContent = ids.length ? processed + '/' + ids.length + '개' : '';
    const bar = $('execution-bar');
    bar.hidden = !ids.length;
    if (ids.length) {
      bar.max = ids.length;
      bar.value = processed;
    }
  }

  for (const pill of document.querySelectorAll('#task-filters .filter-pill')) {
    pill.classList.toggle('is-active', pill.dataset.taskFilter === taskFilter);
  }

  const list = $('tasks');
  const recent = filtered.map(task => ({ task, last: lastTaskMessage(task) }))
    .sort((a, b) => (b.last?.at || b.task.createdAt || '').localeCompare(a.last?.at || a.task.createdAt || ''));
  const signature = JSON.stringify([taskFilter, splitTaskId, recent.map(({ task, last }) => [task.id, task.status, task.model, last?.id, last?.text])]);
  if (list.dataset.signature === signature) return;
  list.dataset.signature = signature;
  const focused = list.contains(document.activeElement) && document.activeElement.dataset.taskId
    ? { id: document.activeElement.dataset.taskId, role: document.activeElement.classList.contains('task-followup') ? 'task-followup' : 'task-card' } : null;
  list.replaceChildren(...recent.map(({ task, last }) => {
    const row = button('task-card', undefined, () => openTaskSplit(task.id));
    row.dataset.taskId = task.id;
    const mark = node('span', 'task-mark' + (retryable.has(task.status) ? ' needs-review' : ''), task.status === 'done' ? '✓' : retryable.has(task.status) ? '!' : '↳');
    mark.setAttribute('aria-hidden', 'true');
    // 작업 카드(T1): 제목, [담당 · 상태 · 모델 · 마지막 시각] 한 줄, 마지막 메시지 한 줄입니다. 카드 전체를 누르면 스플릿 보기가 열립니다.
    const info = node('span', 'task-info');
    // 메타(5C2)는 [담당 · 상태 · 모델][·][시각] 한 줄입니다. 넘치면 styles.css가 앞 묶음만 말줄임하고 시각은 남깁니다. 전체는 title로 봅니다.
    const metaText = [people[task.agent].name, taskStates[task.status], modelText(task.model)].filter(Boolean).join(' · ');
    const when = runDate(last?.at || task.createdAt);
    const meta = node('span', 'task-meta');
    meta.append(node('span', 'task-meta-text', metaText));
    if (when) meta.append(node('span', 'task-meta-sep', '·'), node('span', 'task-time', when));
    meta.title = [metaText, when].filter(Boolean).join(' · ');
    info.append(node('span', 'task-title', task.title), meta);
    if (last) {
      const who = senderName(last);
      const preview = node('span', 'task-preview', (who === people[task.agent].name ? '' : who + ': ') + last.text.replace(/\s+/gu, ' ').slice(0, 160));
      preview.title = who + ' · ' + runDate(last.at);
      info.append(preview);
    }
    row.append(mark, info);
    // 확인이 필요한 줄(!: 실패·중단됨·확인 필요)은 넓은 화면에서도 이어서 지시를 늘 보입니다(5C2).
    const li = node('li', 'task-item' + (retryable.has(task.status) ? ' needs-review' : '') + (splitTaskId === task.id ? ' is-selected' : ''));
    const followup = button('quiet-button task-followup', '이어서 지시', () => selectTarget(task.id, true));
    followup.dataset.taskId = task.id;
    followup.setAttribute('aria-label', task.title + ' 이어서 지시');
    li.append(row, followup);
    return li;
  }));
  if (focused) list.querySelector('.' + focused.role + '[data-task-id="' + CSS.escape(focused.id) + '"]')?.focus({ preventScroll: true });
}

function renderMcpPermissions(container, taskId) {
  const area = $(container);
  const requests = running() ? (room.run.mcpPermissions || []).filter(request => !taskId || request.taskId === taskId) : [];
  area.hidden = requests.length === 0;
  const signature = requests.map(request => request.id).join();
  if (area.dataset.signature === signature) return;
  area.dataset.signature = signature;
  const roomId = room?.id;
  area.replaceChildren(...requests.map(request => {
    const card = node('div', 'mcp-permission');
    const info = node('div');
    const agent = people[request.agent]?.name || '참여자';
    const task = taskById(request.taskId);
    const titleRow = node('div', 'mcp-permission-title-row');
    titleRow.append(node('span', 'mcp-badge', '승인 필요'));
    if (request.kind === 'computer') {
      titleRow.append(node('strong', '', agent + '의 앱 사용 요청'));
      info.append(titleRow, node('code', 'mcp-tool-name', request.tool));
    } else {
      titleRow.append(node('strong', '', agent + '의 MCP 실행 요청'));
      info.append(titleRow, node('code', 'mcp-tool-name', request.server + ' / ' + request.tool));
    }
    if (!taskId && task) info.append(node('p', 'field-hint', task.title));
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
    actions.append(button('secondary', '거절', () => decide(false)));
    // 서버가 도구를 확실히 구분한 요청에만 계속 허용을 보입니다. 컴퓨터 사용과 이름 없는 도구는 이번만 허용합니다.
    if (request.rememberable === true && request.kind !== 'computer') {
      const remember = button('secondary', '이 방에서 계속 허용', () => decide(true, true));
      remember.title = '앱을 다시 시작할 때까지 이 방에서 ' + agent + '의 같은 도구 실행을 묻지 않습니다.';
      actions.append(remember);
    }
    actions.append(button('primary', '이번만 허용', () => decide(true)));
    card.append(info, actions);
    return card;
  }));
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
    info.append(node('span', 'mcp-allowed-agent', agent), node('code', 'mcp-tool-name', item.server + ' / ' + item.tool));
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
    release.setAttribute('aria-label', `${agent}의 ${item.server} / ${item.tool} 계속 허용 해제`);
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
  const available = links.some(item => item.installed && item.computerUse);
  const needsApproval = active && room.run.mcpPermissions?.some(request => request.kind === 'computer');
  label.hidden = !eligible && !active;
  label.classList.toggle('active', active);
  label.title = available ? '' : checking ? '연결 및 화면 권한을 확인하는 중입니다.' : 'macOS 시스템 설정에서 화면 기록·손쉬운 사용 권한을 허용하세요.';
  input.hidden = active;
  if (!eligible || !available) input.checked = false;
  input.disabled = !eligible || !available || active || sending;
  statusText($(id + '-text'), needsApproval ? '앱 승인 대기' : active ? '컴퓨터 사용 중' : '컴퓨터 사용');
  return !active && input.checked;
}

function elapsedLabel(milliseconds) {
  const seconds = Math.max(0, Math.floor(milliseconds / 1000));
  if (seconds < 60) return seconds + '초';
  if (seconds < 3600) return Math.floor(seconds / 60) + '분 ' + seconds % 60 + '초';
  return Math.floor(seconds / 3600) + '시간 ' + Math.floor(seconds % 3600 / 60) + '분';
}

function activityFor(id, taskId) {
  const run = room.run;
  if (!run) return undefined;
  const permission = run.mcpPermissions?.find(item => item.agent === id && (taskId === undefined || item.taskId === taskId));
  if (permission) return { label: permission.kind === 'computer' ? '앱 승인 대기' : '도구 승인 대기' };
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

function renderLiveProgress() {
  const panel = $('room-progress');
  const list = $('run-live-agents');
  const run = running() ? room.run : undefined;
  const accepted = awaitingRun();
  panel.hidden = !room || (!run && !sending && !accepted);
  if (panel.hidden) return;
  statusText($('run-live-stage'), liveStageText(run?.stage) || (accepted ? '요청 접수 · 실행 상태 확인 중' : '요청 보내는 중'));
  const duration = $('run-live-elapsed');
  duration.dataset.age = 'run';
  duration.dataset.timestamp = run?.startedAt || (accepted ? acceptedRun.at : '');
  // 과제를 나눈 실행이면 과제마다 한 줄(담당 · 과제 제목 · 지금 하는 일)이고, 머리줄에 '과제 2/3'을 둡니다.
  const tasks = run ? runTasks(run, room.tasks) : [];
  const count = $('run-live-count');
  statusText(count, taskCount(tasks));
  count.hidden = !count.textContent;
  const nextIndex = tasks.findIndex(task => task.status === 'queued');
  const taskRows = tasks.map((task, index) => {
    const progress = taskProgress(task);
    return { id: task.agent, task, progress, row: taskRow({ task, order: index + 1, next: index === nextIndex, progress, duration: taskDuration(task, run) }) };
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
    if (shown.hidden) items.push(node('li', 'run-live-agent run-live-more', '끝난 과제 ' + shown.hidden + '개는 작업 탭에 있습니다'));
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
    node('strong', 'message-author', people[task.agent].name),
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
  const before = area.offsetHeight;
  const run = room?.run;
  const live = running();
  const tasks = run ? runTasks(run, room.tasks) : [];
  const nextIndex = live ? tasks.findIndex(task => task.status === 'queued') : -1;
  const cards = tasks.map((task, index) => {
    const entry = taskTurn(task, run);
    const card = taskCard({
      task, order: index + 1, total: tasks.length, next: index === nextIndex, live, progress: live ? taskProgress(task) : undefined,
      entry, resulted: Boolean(taskResult(task, run)),
    });
    return card && { task, card, entry };
  }).filter(Boolean);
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
    const signature = JSON.stringify([card, entry?.at]);
    if (item.dataset.signature === signature) continue;
    item.dataset.signature = signature;
    item.classList.toggle('is-active', card.active);
    // 620px 이하에서 대기 카드는 머리 줄 한 줄(담당 · 과제 n/3 · 대기 · 차례)만 보입니다(제목은 화면 읽기 프로그램용으로 남깁니다).
    item.classList.toggle('is-queued', card.state === 'queued');
    const order = item.querySelector('.live-task-order');
    statusText(order, card.order ? '과제 ' + card.order : '');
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
  if (follow && area.offsetHeight !== before) scroll.scrollTop = scroll.scrollHeight;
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

function renderSplitTask(force = false) {
  const task = splitTaskId ? taskById(splitTaskId) : null;
  const showSplit = Boolean(task);
  $('tasks-list-view').hidden = showSplit;
  $('split-task-view').hidden = !showSplit;
  if (!task) return;
  renderMcpPermissions('split-task-mcp-permissions', task.id);
  statusText($('split-task-title'), task.title);
  statusText($('split-task-meta'), people[task.agent].name + ' · ' + (taskStates[task.status] || task.status) +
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
  $('split-retry-task').disabled = taskRetrying || sending || running();
  $('split-resolve-task').hidden = Boolean(room.demo);
  $('split-resolve-task').disabled = taskRetrying || sending || running();
  $('split-task-write-label').hidden = !room.demo && !room.workspace;
  const thisTaskRunning = running() && room.run.taskIds?.includes(task.id);
  renderComputerOption('split-task-computer-use', !room.demo && !$('split-task-write').checked,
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
  const last = lastTaskMessage(task);
  renderFeed(pane, task.messages, pane, force, last?.id, false, task.id);
  if (!task.messages.length) {
    const empty = node('p', 'field-hint', '이 작업 세션에 아직 메시지가 없습니다.');
    empty.dataset.id = 'empty-split-task';
    pane.append(empty);
  }
}

function renderTask(force = false) {
  renderSplitTask(force);
  if (!$('task-dialog').open && !force) return;
  const task = taskById(sessionTaskId);
  if (!task) return;
  renderMcpPermissions('task-mcp-permissions', task.id);
  $('task-dialog-title').textContent = task.title;
  $('task-dialog-meta').textContent = people[task.agent].name + ' · ' + taskStateLabel(task.status, sessionRunStatus) +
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
  statusText($('task-draft-label'), people[task.agent].name + '에게 후속 지시');
  $('task-recovery').hidden = !retryable.has(task.status);
  $('retry-task').hidden = !room.demo && !room.workspace;
  $('retry-task').disabled = taskRetrying || sending || running();
  $('resolve-task').hidden = Boolean(room.demo);
  $('resolve-task').disabled = taskRetrying || sending || running();
  $('task-write-label').hidden = !room.demo && !room.workspace;
  const thisTaskRunning = running() && room.run.taskIds?.includes(task.id);
  const computer = renderComputerOption('task-computer-use', !room.demo && !$('task-write').checked,
    Boolean(thisTaskRunning && room.run.computerUse));
  $('task-send').disabled = sending || running() || awaitingRun();
  $('task-stop').hidden = !thisTaskRunning;
  $('task-stop').disabled = room.run?.status === 'stopping';
  const activity = thisTaskRunning ? activityFor(task.agent, task.id) : undefined;
  statusText($('task-send-status'), running()
    ? thisTaskRunning ? activity?.label || room.run.stage : '이 방의 실행이 끝나면 보낼 수 있습니다.'
    : awaitingRun() && acceptedRun.taskId === task.id ? '요청 접수 · 실행 상태 확인 중'
    : sending ? '요청 보내는 중'
    : computer ? '이번 후속 지시에서 컴퓨터를 사용합니다.' : '');
  setActivityAge($('task-live-age'), activity);
  renderProgressTimes();
  const pane = $('task-messages');
  const last = lastTaskMessage(task);
  $('task-latest-bar').hidden = !last;
  if (last) statusText($('task-latest-summary'), senderName(last) + ' · ' + runDate(last.at));
  renderFeed(pane, task.messages, pane, force, last?.id, false, task.id);
  if (!task.messages.length) {
    const empty = node('p', 'field-hint', '이 작업 세션에 아직 메시지가 없습니다.');
    empty.dataset.id = 'empty-task';
    pane.append(empty);
  }
}

function renderTargets(task) {
  const select = $('target-task');
  const tasks = room?.tasks || [];
  const signature = JSON.stringify(tasks.map(({ id, title }) => [id, title]));
  if (select.dataset.signature !== signature) {
    select.dataset.signature = signature;
    const shared = node('option', '', '공용 채팅');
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
  $('draft').placeholder = draftPlaceholder({ agentName: task ? people[task.agent].name : '', narrow: narrowScreen.matches });
}

function renderWorktrees(modeValue, task) {
  const picker = $('worktree-picker');
  const select = $('worktree-select');
  const worktrees = gitInfo?.worktrees || [];
  const eligible = Boolean(room && !room.demo && !task && modeValue === 'team' && worktrees.length > 1);
  picker.hidden = !eligible;
  if (!eligible) return;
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

// 폴더 없는 방에서 협업·계획·작업이 꺼진 이유입니다(모드 안내와 꺼진 모드 버튼의 title에 씁니다).
const folderHint = '프로젝트 폴더를 지정하면 협업·계획·작업을 쓸 수 있습니다.';
// 작업을 보낼 대상으로 고른 때 협업·계획이 꺼진 이유입니다(꺼진 모드 버튼의 title). 390px에서는 그 버튼이 화면에서 빠지고
// 화면 읽기 프로그램에만 남으므로, 꺼짐과 함께 이 설명이 읽힙니다(5차 D).
const taskModeHint = '작업 세션에 보낼 때는 쓸 수 없습니다. 공용으로 바꾸면 고를 수 있습니다.';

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
    statusText(attachBtn, uploadingAttachment ? '업로드 중…' : '이미지 첨부');
  }
  const isRunningNow = running();
  $('send').disabled = !room || sending || isRunningNow || awaitingRun() || uploadingAttachment;
  $('stop').hidden = !isRunningNow;
  $('stop').disabled = room?.run?.status === 'stopping';
  const steerBtn = $('steer');
  if (steerBtn) {
    steerBtn.hidden = !(isRunningNow && !room?.demo);
    steerBtn.disabled = sending || !$('draft').value.trim();
  }
  const mode = $('mode');
  const needsWorkspace = Boolean(room && !room.demo && !room.workspace);
  const waitingForTeamAnswer = room?.run?.mode === 'team' && room.run.awaitingReply ? room.run.id : undefined;
  if (waitingForTeamAnswer && waitingForTeamAnswer !== noticedTeamQuestion && !task && !needsWorkspace && mode.value === 'discuss') {
    mode.value = 'team';
  }
  noticedTeamQuestion = waitingForTeamAnswer;
  mode.querySelector('[value="plan"]').disabled = Boolean(task) || needsWorkspace || room?.plan?.status === 'pending';
  mode.querySelector('[value="team"]').disabled = Boolean(task) || needsWorkspace;
  const workOption = mode.querySelector('[value="work"]');
  workOption.disabled = needsWorkspace;
  statusText(workOption, task ? '작업 이어가기' : '새 작업');
  if (mode.selectedOptions[0]?.disabled) mode.value = 'auto';

  const consensusSelected = Boolean(activeConsensusPreset && !task);
  $('composer')?.classList.toggle('is-consensus', consensusSelected);
  for (const btn of document.querySelectorAll('#mode-segment .mode-seg-btn')) {
    const opt = mode.querySelector(`[value="${btn.dataset.mode}"]`);
    btn.disabled = Boolean(opt?.disabled);
    btn.title = !btn.disabled ? '' : needsWorkspace ? folderHint : task ? taskModeHint : '';
    btn.classList.toggle('is-active', mode.value === btn.dataset.mode);
    btn.setAttribute('aria-pressed', String(mode.value === btn.dataset.mode));
    if (consensusSelected) {
      btn.classList.remove('is-active');
      btn.setAttribute('aria-pressed', 'false');
    }
    if (btn.dataset.mode === 'work') statusText(btn, task ? '이어가기' : '작업');
  }

  // 좁은 화면의 접은 모드 버튼과 아래 시트(자동 방식): 칸과 같은 선택·꺼짐을 따릅니다. 시트 설명은 아래 hints의 공용 문구입니다.
  const shortNames = { auto: '자동', discuss: '논의', team: '협업', plan: '계획', work: task ? '이어가기' : '작업' };
  const presetShortNames = { general: '합의', review: '리뷰', architecture: '설계', redteam: '레드팀' };
  const activeShortLabel = consensusSelected
    ? (presetShortNames[activeConsensusPreset] || '합의')
    : shortNames[mode.value];
  statusText($('mode-menu-current'), activeShortLabel);
  $('mode-menu-trigger').setAttribute('aria-label', '실행 방식: ' + activeShortLabel);
  for (const item of document.querySelectorAll('#mode-menu .mode-menu-item')) {
    const opt = mode.querySelector(`[value="${item.dataset.mode}"]`);
    item.disabled = Boolean(opt?.disabled);
    item.title = !item.disabled ? '' : needsWorkspace ? folderHint : task ? taskModeHint : '';
    item.setAttribute('aria-checked', String(!consensusSelected && mode.value === item.dataset.mode));
  }

  renderWorktrees(mode.value, task);

  const busy = !room || sending || isRunningNow || awaitingRun();
  const presetsBar = $('quorum-preset-bar');
  if (presetsBar) {
    presetsBar.hidden = Boolean(task);
    for (const chip of presetsBar.querySelectorAll('.quorum-preset-chip')) {
      const on = activeConsensusPreset === chip.dataset.quorumPreset;
      chip.classList.toggle('is-active', on);
      chip.setAttribute('aria-pressed', String(on));
      chip.disabled = busy;
    }
  }
  const emptyPresets = $('empty-presets');
  if (emptyPresets) {
    for (const card of emptyPresets.querySelectorAll('.empty-preset-card')) {
      card.disabled = busy;
    }
  }
  const computerActive = Boolean(running() && room.run.computerUse);
  const computerModes = task ? ['auto', 'discuss'] : ['auto', 'discuss', 'team', 'work'];
  const computer = renderComputerOption('computer-use', Boolean(room && !room.demo && !activeConsensusPreset && computerModes.includes(mode.value)),
    computerActive);
  const hints = {
    auto: task ? '보낸 내용에 맞춰 답만 하거나 이 작업 세션에서 이어서 작업합니다.'
      : waitingForTeamAnswer ? '질문에 답하면 원래 협업 작업을 이어갑니다.' : '진행자가 내용을 보고 답하거나 일을 나눠 맡깁니다.',
    discuss: task ? '기존 작업 세션에서 파일 수정 없이 답합니다.'
      : '진행자가 답하고 필요한 참여자를 부릅니다.',
    team: waitingForTeamAnswer ? '질문에 답하면 원래 협업 작업을 이어갑니다.' : '세 명이 논의하고 역할을 나눠 이 프로젝트에서 작업합니다.',
    plan: '역할과 작업 범위를 정한 뒤 검토를 기다립니다.',
    work: task ? '기존 작업 세션에서 파일을 수정할 수 있습니다.' : '담당자마다 새 작업 세션을 시작합니다.',
  };
  for (const item of document.querySelectorAll('#mode-menu .mode-menu-item')) statusText(item.querySelector('.mode-menu-hint'), hints[item.dataset.mode]);
  $('mode-hint').textContent = activeConsensusPreset
    ? quorumPresetHints[activeConsensusPreset] || hints.discuss
    : computerActive ? '' : computer
    ? mode.value === 'team' ? '화면을 확인하고, 세 명이 논의한 뒤 작업합니다.'
      : mode.value === 'work' ? '맡은 과제에서 컴퓨터를 사용합니다.' : '이번 요청에서 컴퓨터를 사용합니다.'
    : needsWorkspace ? folderHint : hints[mode.value];
  // 폴더 없는 방(S1): 꺼진 모드의 이유 바로 옆에서 설정을 열어 폴더를 지정합니다.
  $('set-folder').hidden = $('mode-hint').textContent !== folderHint;
  const stage = room?.run?.stage;
  const pendingApproval = Boolean(running() && room?.run?.mcpPermissions?.length);
  const status = composeStage({ run: room?.run, entries: room?.messages, busy: running() || awaitingRun() || sending, tasks: room?.run ? runTasks(room.run, room.tasks) : [] });
  $('compose-status').classList.toggle('error', Boolean(composerError || status.error));
  // 과제 요약('과제 2개 완료 · 1개 실패')은 실패 조각만 위험 색이고, 앞의 점도 위험 색입니다.
  $('compose-status').classList.toggle('has-failure', !composerError && Boolean(status.failed));
  renderStatusParts($('compose-status'), composerError ? [{ text: composerError }] : status.parts || [{ text: status.text }]);
  renderLiveProgress();
  // 단계만 비교하면 단계가 같은 방으로 옮겼을 때 이전 방 이름이 남으므로, 지금 방 기준으로 매번 계산해 달라졌을 때만 바꿉니다.
  const title = pageTitle({ name: room?.name, running: running(), approval: pendingApproval, stage });
  if (document.title !== title) document.title = title;
}

function renderPlan() {
  const plan = room?.plan;
  const pending = plan?.status === 'pending';
  $('plan-banner').hidden = !pending;
  if (pending) $('plan-banner-detail').textContent = '하위 작업 ' + plan.tasks.length + '개를 확인하고 실행할 항목을 고르세요.';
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
  return (room?.messages || []).filter(entry => agentIds.includes(entry.author) && !entry.pending && (entry.error || entry.failure)).map(entry => ({
    name: people[entry.author].name,
    notice: (failureNotes[entry.failure?.kind] ? splitFailureText(entry).notice : '') || (entry.error ? entry.text || '' : ''),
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

function renderBrief() {
  const brief = briefOf(room?.brief);
  const section = $('room-brief');
  section.hidden = !brief;
  if (!brief) return;
  const open = briefOpen(room.id);
  const toggle = $('room-brief-toggle');
  toggle.setAttribute('aria-expanded', String(open));
  section.classList.toggle('is-open', open);
  const goal = $('room-brief-goal');
  goal.hidden = !brief.goal || open;
  goal.replaceChildren(...(brief.goal ? labeled('room-brief-pair', '시킨 일', brief.goal).childNodes : []));
  const urgent = briefUrgent(brief);
  const urgentNode = $('room-brief-urgent');
  urgentNode.hidden = !urgent || open;
  urgentNode.className = 'room-brief-urgent' + (urgent ? ' ' + urgent.kind : '');
  // 막힌 것이 대화의 실패 안내와 같은 문장이면 접힌 줄에는 '코덱 응답 실패'처럼 줄여 적고(4차 B), 원문은 title과 펼친 보드에서 봅니다.
  const blocked = urgent?.kind === 'is-blocked' ? briefBlockedText(urgent.text, briefFailures()) : null;
  urgentNode.title = blocked?.short ? urgent.text : '';
  urgentNode.replaceChildren(...(urgent ? labeled('room-brief-pair', urgent.label, blocked?.short ? blocked.text : urgent.text).childNodes : []));
  // 좁은 화면에서 접힌 보드는 급한 항목이 있으면 그것만 보이고 시킨 일은 화면 읽기 프로그램용으로만 남깁니다(CSS).
  section.classList.toggle('has-urgent', Boolean(urgent && !open && brief.goal));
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
  $('plan-hint').textContent = room.demo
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
      node('span', 'plan-agent', people[task.agent].name + (task.computerUse ? ' · 컴퓨터 사용' : '')));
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

function runLabel(run) {
  if (run.planId) return '계획 검토';
  if (run.awaitingReply) return '사용자 답변 대기';
  if (run.status === 'done') return '완료';
  if (run.status === 'stopped') return '중단됨';
  return '확인 필요';
}

function runDate(startedAt) {
  const time = Date.parse(startedAt);
  return Number.isFinite(time) ? shortDate.format(time) : '';
}

function taskStateLabel(status, pastStatus) {
  const current = taskStates[status] || status;
  if (!pastStatus || pastStatus === status) return current;
  return '실행 당시 ' + (taskStates[pastStatus] || pastStatus) + ' · 현재 ' + current;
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
    renderDiff(targetViewer, result, { onRestore, onExpand });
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
    row.append(node('span', '', task.title), node('small', '', people[task.agent].name + ' · ' + taskStateLabel(task.status, pastStatus)));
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
        const res = await api(route() + '/rollback', { runId: run.id });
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
            : status.dirtyWorktree ? '작업 사본에 미커밋 변경이 있습니다.'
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
  actionsBar.replaceChildren(...actionButtons);
  const files = changes?.files || [];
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
      ? people[task.agent].name + ' · ' + taskStateLabel(task.status, row.dataset.pastStatus)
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
  const entries = room.messages;
  if (!running() || room.run.taskIds?.length !== 1) return entries;
  const task = taskById(room.run.taskIds[0]);
  const reply = task?.messages.at(-1);
  const request = task?.messages.at(-2);
  if (!reply?.pending || request?.author !== 'user' || !byId(entries, request.id)) return entries;
  return [...entries, { ...reply, taskId: task.id }];
}

function renderFullAccessToggle() {
  const btn = $('composer-full-access');
  const label = $('composer-full-access-label');
  if (!btn) return;
  const show = Boolean(room && !room.demo);
  const hasWorkspace = Boolean(room?.workspace);
  const on = Boolean(hasWorkspace && room?.fullAccess);
  const modeLabel = on ? '전체 권한' : '기본 권한';
  btn.hidden = !show;
  btn.disabled = !show || !hasWorkspace || sending;
  btn.title = hasWorkspace ? '에이전트 권한 모드 선택' : '프로젝트 폴더를 지정하면 권한 모드를 변경할 수 있습니다.';
  btn.classList.toggle('is-on', on);
  btn.setAttribute('aria-label', '에이전트 권한: ' + modeLabel);
  if (label) label.textContent = modeLabel;
  for (const item of document.querySelectorAll('#permission-menu .permission-menu-item')) {
    const isSelected = (item.dataset.permission === 'full') === on;
    item.setAttribute('aria-checked', String(isSelected));
    item.disabled = !hasWorkspace || sending;
  }
}

function render(force = false) {
  if (!room) return;
  const scroll = $('scroll');
  const follow = force || scroll.scrollHeight - scroll.scrollTop - scroll.clientHeight < 80;
  $('room-title').textContent = room.name;
  $('demo-tag').hidden = !room.demo;
  renderFullAccessToggle();
  renderGhAccountControls();
  $('open-settings').hidden = room.demo;
  if ($('open-decisions')) $('open-decisions').hidden = room.demo;
  if ($('open-reputation')) $('open-reputation').hidden = room.demo;
  const branchPill = $('git-branch-pill');
  branchPill.hidden = !(gitInfo?.isGit && gitInfo.branch);
  if (!branchPill.hidden) {
    if (branchPill.dataset.branch !== gitInfo.branch) {
      branchPill.dataset.branch = gitInfo.branch;
      branchPill.replaceChildren(svgIcon('branch'), document.createTextNode(gitInfo.branch));
    }
  } else {
    branchPill.dataset.branch = '';
  }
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
  renderPlan();
  renderBrief();
  renderMcpPermissions('room-mcp-permissions');
  renderMcpAllowed();
  renderComposer();
  codeUi?.sync(studioTab);
  if (room && memoryRoomId !== room.id) fetchRoomMemory(room.id);
  renderFeed($('messages'), entries, scroll, follow, undefined, true);
  renderLiveTasks(follow);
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
    const msg = byId(channel, delta.messageId);
    if (msg) msg.context = delta.context;
    renderRoomModels();
    renderMembers();
    renderTask();
    return;
  }
  if (delta.type === 'stream' && delta.messageId) {
    const task = delta.taskId ? taskById(delta.taskId) : null;
    const channel = task ? task.messages : room.messages;
    const msg = byId(channel, delta.messageId);
    if (msg) msg.text = delta.text;
    scheduleLiveRender();
    return;
  }
  if (delta.type === 'trace' && delta.trace && delta.messageId) {
    const task = delta.taskId ? taskById(delta.taskId) : null;
    const channel = task ? task.messages : room.messages;
    const msg = byId(channel, delta.messageId);
    if (msg) {
      msg.trace = Array.isArray(delta.trace) ? delta.trace : [...(msg.trace || []), delta.trace];
    }
    scheduleLiveRender();
    return;
  }
  if (delta.type === 'activity') scheduleLiveRender();
}

// 실시간 갱신(방 전체·글 흐름·활동·도구 기록)은 받은 즉시 데이터에 반영하고, 화면은 200ms에 한 번까지만 다시 그립니다
// (초당 5회 이하, 바뀐 뒤 늦어도 200ms 안에 보입니다). 쉬고 있었으면 바로 그립니다.
// 방 전체 갱신이 끼어 있으면 전체(render)를, 아니면 진행 표시에 필요한 부분만 다시 그립니다.
let liveRenderTimer = 0;
let liveRenderAt = -Infinity;
let liveRenderFull = false;
function scheduleLiveRender(full = false) {
  liveRenderFull ||= full;
  if (liveRenderTimer) return;
  liveRenderTimer = setTimeout(() => {
    liveRenderTimer = 0;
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
    renderFeed($('messages'), roomFeedEntries(), scroll, false, undefined, true);
    renderLiveTasks(follow);
    renderLiveProgress();
    renderMembers();
    renderTask();
  }, Math.max(0, 200 - (performance.now() - liveRenderAt)));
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
function hideAppToast() {
  if (toastTimer) {
    clearTimeout(toastTimer);
    toastTimer = null;
  }
  const el = $('app-toast');
  if (el) el.hidden = true;
}
function showAppToast({ kind = 'done', title = '', body = '', persistent = false } = {}) {
  const el = $('app-toast');
  if (!el || !title) return;
  if (toastTimer) {
    clearTimeout(toastTimer);
    toastTimer = null;
  }
  el.classList.remove('is-approval', 'is-error', 'is-partial');
  if (kind === 'approval' || kind === 'question') el.classList.add('is-approval');
  else if (kind === 'error') el.classList.add('is-error');
  else if (kind === 'partial') el.classList.add('is-partial');
  statusText($('app-toast-title'), title);
  statusText($('app-toast-text'), body);
  el.hidden = false;
  if (!persistent) {
    toastTimer = setTimeout(() => hideAppToast(), 7500);
  }
}
$('app-toast-close')?.addEventListener('click', hideAppToast);

function connectRoom(id) {
  const connection = new EventSource(route(id) + '/events');
  stream = connection;
  lastStreamBeat = Date.now();
  connection.addEventListener('server-info', event => {
    if (stream !== connection) return;
    lastStreamBeat = Date.now();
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
    const wasRunning = Boolean(room?.run);
    maybeNotify(room, nextRoom, notifyEnabled, { onToast: showAppToast });
    room = nextRoom;
    if (acceptedRun?.id === room.run?.id) acceptedRun = undefined;
    scheduleLiveRender(true);
    if (['running', 'stopping'].includes(prevStatus) && nextRoom.run?.status === 'done' && !nextRoom.demo && nextRoom.workspace) {
      previewUi?.reloadIfInteractive();
    }
    if (wasRunning && !room.run) {
      fetchReputation();
      if (!room.demo && room.workspace) fetchGitInfo(room.id);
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
      previewUi?.handleDaemonsUpdate(daemons, { autoOpenOnNewPort: running() });
    }
  });
  connection.addEventListener('room-browser', event => {
    if (stream === connection) {
      previewUi?.handleAgentBrowserEvent(JSON.parse(event.data));
    }
  });
  connection.addEventListener('room-summary', event => {
    if (stream === connection) updateRoomSummary(JSON.parse(event.data));
  });
  connection.addEventListener('room-deleted', event => {
    if (stream !== connection) return;
    const { id: deletedId } = JSON.parse(event.data);
    rooms = rooms.filter(item => item.id !== deletedId);
    renderRooms();
    if (room?.id === deletedId && rooms[0]) selectRoom(rooms[0].id);
  });
  connection.addEventListener('storage', event => {
    if (stream === connection) storageUi.setStorageState(JSON.parse(event.data));
  });
  connection.onerror = () => {
    if (stream !== connection) return;
    composerError = '채팅 연결을 복구하는 중입니다…';
    renderComposer();
  };
}

async function fetchReputation() {
  try {
    const data = await api('/api/reputation');
    modelReputation = Array.isArray(data?.models) ? data.models : [];
    renderMembers();
  } catch {}
}

async function fetchGitInfo(id) {
  if (!room || room.id !== id || room.demo || !room.workspace) {
    gitInfo = null;
    render();
    return;
  }
  try {
    const info = await api(route(id) + '/git-info');
    if (room?.id === id) {
      gitInfo = info;
      render();
    }
  } catch {
    if (room?.id === id) gitInfo = null;
  }
}

async function selectRoom(id, { runId, searchRevision, messageId } = {}) {
  const transition = ++switched;
  const fromSearch = searchRevision !== undefined;
  const current = () => transition === switched && (!fromSearch || searchUi.isCurrent(searchRevision));
  try {
    const selected = await api(route(id));
    if (!current()) return false;
    const run = runId && byId(selected.history || [], runId);
    const missingRun = '이 실행 기록을 찾을 수 없습니다.';
    // 실행 기록 결과(runId)에서만 기록이 없을 때 멈춥니다. 방·메시지 결과는 방을 엽니다.
    if (fromSearch && runId && !run) {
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
      splitTaskId = '';
      selectedRunId = '';
      selectedDiffPath = '';
      composerExtras.resetRoom();
      activeConsensusPreset = '';
      gitInfo = null;
      $('worktree-select').dataset.signature = '';
      $('computer-use').checked = false;
      clearContinuation();
      $('draft').value = savedDraft(id);
      $('mode').value = 'auto';
      noticedTeamQuestion = undefined;
      togglePanel(null);
      if ($('task-dialog').open) $('task-dialog').close();
      for (const dialog of ['plan-dialog', 'run-dialog', 'settings-dialog']) if ($(dialog).open) $(dialog).close();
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
    if (fromSearch) {
      searchUi.closeIfOpen();
      // 좁은 화면의 검색 버튼은 '더 보기' 목록 안에 있으므로, 목록이 닫혀 있으면 '더 보기' 버튼으로 초점을 돌립니다.
      const desktop = $('open-run-search');
      const mobile = $('open-run-search-mobile').getClientRects().length ? $('open-run-search-mobile') : $('header-more-trigger');
      (window.getComputedStyle(desktop).visibility === 'hidden' || narrowScreen.matches ? mobile : desktop).focus();
    }
    if (run) showRun(run);
    // 검색한 메시지로 이동합니다. 접힌 참여자 의견 안이면 펼친 뒤 이동합니다.
    else if (messageId) revealMessage($('messages'), messageId);
    return true;
  } catch (error) {
    if (!current()) return false;
    if (fromSearch) {
      searchUi.setRunSearchStatus(error.status === 404 ? '이 실행의 채팅방을 찾을 수 없습니다.' : '실행 기록을 열지 못했습니다. 다시 선택하세요.', true);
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
    const input = $('draft');
    keepDraft(draftScope(room.id, composerTaskId), input.value);
    composerTaskId = id;
    $('computer-use').checked = false;
    clearContinuation();
    input.value = savedDraft(draftScope(room.id, id));
    $('mode').value = 'auto';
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
  $('split-task-write').checked = false;
  $('split-task-computer-use').checked = false;
  $('split-task-error').textContent = '';
  setStudioTab('tasks');
  setInspectorOpen(true);
  renderTasks();
  renderSplitTask(true);
}

function showTask(id, trigger, pastStatus) {
  if (!taskById(id)) return;
  sessionTaskId = id;
  sessionRunStatus = pastStatus;
  taskReturnFocus = trigger;
  $('task-draft').value = savedDraft(draftScope(room.id, id));
  fitDraft($('task-draft'));
  $('task-write').checked = false;
  $('task-computer-use').checked = false;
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
    choice.append(node('span', 'continuation-agent', people[task.agent].name), node('span', '', task.title));
    return choice;
  }));
  panel.hidden = false;
  panel.focus({ preventScroll: true });
}

async function sendMessage({ textarea, mode, preset, taskId }) {
  if (!room || sending || running() || awaitingRun()) return;
  const roomId = room.id;
  const inRoom = textarea === $('draft');
  const inSplit = textarea === $('split-task-draft');
  const sourceTask = inRoom ? composerTaskId : taskId;
  const scope = draftScope(roomId, sourceTask);
  const computerId = inRoom ? 'computer-use' : inSplit ? 'split-task-computer-use' : 'task-computer-use';
  const errorId = inRoom ? null : inSplit ? 'split-task-error' : 'task-error';
  const computerOption = $(computerId);
  const computerUse = computerOption.checked && !computerOption.disabled;
  const worktreeOption = inRoom && !taskId && mode === 'team' && !$('worktree-picker').hidden
    ? $('worktree-select').value || undefined : undefined;
  const content = textarea.value.trim();
  const staged = inRoom && !taskId ? composerExtras.getOutgoingAttachments() : [];
  const outgoingAttachments = staged.length ? staged : undefined;
  if (!content && !outgoingAttachments?.length) return;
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
    const { runId } = await api(route(roomId) + '/message', {
      text: content || '첨부 이미지를 확인해 주세요.',
      mode,
      ...(preset && { preset }),
      taskId,
      computerUse,
      worktree: worktreeOption,
      attachments: outgoingAttachments,
      fromRoom: taskId && inRoom ? true : undefined,
    });
    if (inRoom && activeConsensusPreset) activeConsensusPreset = '';
    if (outgoingAttachments && room?.id === roomId) {
      composerExtras.clearAttachments();
    }
    if (savedDraft(scope).trim() === content) keepDraft(scope, '');
    if (room.id === roomId) {
      if (computerUse) computerOption.checked = false;
      if (composerTaskId === (sourceTask || '') && $('draft').value.trim() === content) $('draft').value = '';
      if (inRoom && !taskId && !composerTaskId && ['work', 'team'].includes(mode) && $('mode').value === mode) $('mode').value = 'auto';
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
      render(room.id === roomId);
    }
  } catch (error) {
    if (room.id === roomId) {
      if (inRoom && composerTaskId === (sourceTask || '') && textarea.value.trim() === content) {
        if (error.continuation) askContinuation(error, content);
        else composerError = error.message;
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

async function fetchRoomMemory(id) {
  try {
    const data = await api(route(id) + '/memory');
    if (room?.id === id) {
      roomMemory = data;
      memoryRoomId = id;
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
  const textarea = $('draft');
  const text = textarea.value.trim();
  if (!text) return;
  sending = true;
  composerError = '';
  renderComposer();
  try {
    await api(route(room.id) + '/steer', { text });
    if ($('draft').value.trim() === text) $('draft').value = '';
    keepDraft(draftScope(room.id, composerTaskId), '');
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
let loginPollTimer = null;

function billingCountdown(entry) {
  if (!entry) return null;
  const now = new Date();
  const todayMs = Date.UTC(now.getFullYear(), now.getMonth(), now.getDate());
  let targetMs;
  let nextDate;
  if (entry.mode === 'monthly') {
    const dom = Number(entry.dayOfMonth);
    if (!Number.isInteger(dom) || dom < 1 || dom > 31) return null;
    let y = now.getFullYear();
    let m = now.getMonth();
    const dim = (yr, mo) => new Date(Date.UTC(yr, mo + 1, 0)).getUTCDate();
    let d = Math.min(dom, dim(y, m));
    targetMs = Date.UTC(y, m, d);
    if (targetMs < todayMs) {
      m += 1;
      if (m > 11) { m = 0; y += 1; }
      d = Math.min(dom, dim(y, m));
      targetMs = Date.UTC(y, m, d);
    }
    nextDate = `${String(y).padStart(4, '0')}-${String(m + 1).padStart(2, '0')}-${String(d).padStart(2, '0')}`;
  } else if (entry.mode === 'date') {
    const match = /^(\d{4})-(\d{2})-(\d{2})$/u.exec(String(entry.date || ''));
    if (!match) return null;
    targetMs = Date.UTC(Number(match[1]), Number(match[2]) - 1, Number(match[3]));
    nextDate = entry.date;
  } else {
    return null;
  }
  const daysLeft = Math.round((targetMs - todayMs) / 86400000);
  return { nextDate, daysLeft, expired: daysLeft < 0, urgent: daysLeft <= 3 };
}

function billingKeyFor(agent, link) {
  const activeProfile = (link?.profiles || []).find(p => p.active);
  const pid = activeProfile?.id || link?.profile?.id || 'default';
  return `${agent}:${pid}`;
}

function earliestBillingAlert() {
  let best = null;
  for (const id of agentIds) {
    const link = byId(links, id);
    const entry = billingState.entries?.[billingKeyFor(id, link)];
    const cd = billingCountdown(entry);
    if (!cd || cd.daysLeft > 3 || cd.daysLeft < 0) continue;
    if (!best || cd.daysLeft < best.daysLeft) {
      best = { agent: id, agentName: people[id]?.name || id, daysLeft: cd.daysLeft };
    }
  }
  return best;
}

async function refreshBilling() {
  if (staticPreview) return;
  try {
    const res = await api('/api/billing');
    if (res && typeof res === 'object') {
      billingState = { entries: res.entries || {}, portals: res.portals || {} };
      renderEngineStrip();
      if ($('connection-dialog')?.open) renderConnections();
    }
  } catch {}
}

function stopLoginPolling() {
  if (loginPollTimer) {
    clearTimeout(loginPollTimer);
    loginPollTimer = null;
  }
}

async function pollOneClickLogin(id, attempt = 0) {
  stopLoginPolling();
  if (!$('connection-dialog')?.open || attempt >= 24) return;
  loginPollTimer = setTimeout(async () => {
    await refreshConnections(true, true);
    const link = byId(links, id);
    if (link?.loggedIn === true) {
      loginLive[id] = { status: 'done', url: '', message: t('account.loginDone', { agent: people[id]?.name || id }) };
      showAppToast({ kind: 'done', title: people[id]?.name || id, body: t('account.loginDone', { agent: people[id]?.name || id }) });
      renderConnections();
      return;
    }
    if ($('connection-dialog')?.open && loginLive[id]?.status === 'pending') {
      pollOneClickLogin(id, attempt + 1);
    }
  }, 2500);
}

async function startOneClickLogin(id, profile) {
  const profileId = profile?.id || 'default';
  loginLive[id] = { status: 'pending', url: '', message: t('account.openingLogin') };
  renderConnections();
  try {
    const res = await api(`/api/accounts/${encodeURIComponent(id)}/login`, { profileId });
    loginLive[id] = {
      status: res.status === 'error' ? 'error' : res.status === 'done' ? 'done' : 'pending',
      url: res.url || '',
      message: res.message || t('account.loginPending'),
    };
    renderConnections();
    if (res.status === 'done') {
      await refreshConnections(true, true);
    } else if (res.status !== 'error') {
      pollOneClickLogin(id, 0);
    }
  } catch (error) {
    loginLive[id] = { status: 'error', url: '', message: error.message };
    renderConnections();
  }
}

function focusKey(element, key) {
  element.dataset.focusKey = key;
  return element;
}

// 받침에 맞춘 목적격 조사입니다(클로를, 코덱을).
const withObject = name => name + (/[가-힣]$/u.test(name) && (name.at(-1).charCodeAt(0) - 0xac00) % 28 ? '을' : '를');

// loggedIn: true·false는 확인 결과, null은 확인을 시도했지만 실패, 없으면 아직 확인 전입니다.
function profileStatus(profile, link) {
  if (link?.installed === false) return ['unknown', 'CLI 설치 필요'];
  if (profile.loggedIn === true) return ['ok', '로그인됨'];
  if (profile.loggedIn === false) return ['warn', '로그인 필요'];
  if (profile.loggedIn === null && !checking) return ['unknown', '로그인 확인 못 함'];
  return ['unknown', '확인 중'];
}

// 받침에 맞춘 주격 조사입니다(…KEY가, …TOKEN이).
const variableSubject = names => names.join(', ') + (/TOKEN$/u.test(names.at(-1)) ? '이' : '가');

async function accountAction(id, path, data, done) {
  const ui = accountState(id);
  ui.busy = true;
  ui.error = '';
  ui.message = '';
  renderConnections();
  try {
    const result = await api('/api/accounts/' + encodeURIComponent(id) + path, data);
    done?.(result);
    ui.busy = false;
    applyAccountView(id, result.accounts?.[id]);
    await refreshConnections(true, true);
  } catch (error) {
    ui.error = error.message;
    accountFocus = 'error-' + id;
  } finally {
    ui.busy = false;
    renderConnections();
  }
}

// 변경 API가 돌려준 프로필 목록을 바로 반영합니다. 계정을 바꿨으면 새 연결 정보를 받을 때까지
// 이전 계정의 이메일·사용량을 보이지 않습니다.
function applyAccountView(id, view) {
  const link = byId(links, id);
  if (!link || !view?.profiles) return;
  const known = new Map((link.profiles || []).map(profile => [profile.id, profile.loggedIn]));
  const switched = link.profile?.id !== view.active;
  link.profiles = view.profiles.map(profile => ({ ...profile, ...(known.has(profile.id) && { loggedIn: known.get(profile.id) }) }));
  const current = link.profiles.find(profile => profile.active);
  link.profile = current ? { id: current.id, name: current.name } : link.profile;
  if (switched) {
    link.loggedIn = current?.loggedIn ?? null;
    delete link.account;
    delete link.quota;
  }
  renderEngineStrip();
  renderConnections();
}

function switchProfile(id, profile, force = false) {
  const ui = accountState(id);
  if (!force && profile.loggedIn === false) {
    ui.mode = 'login:' + profile.id;
    ui.message = '';
    ui.error = '';
    accountFocus = 'confirm-' + id + '-' + profile.id;
    renderConnections();
    return;
  }
  accountAction(id, '/activate', { profileId: profile.id }, () => {
    ui.mode = '';
    ui.message = `‘${profile.name}’ 계정으로 바꿨습니다. 이 계정에서 처음 이어가는 대화는 새 세션으로 시작하고, 원래 계정으로 돌아오면 이전 세션을 다시 씁니다.`;
    accountFocus = 'message-' + id;
  });
}

function accountForm(id, { label, submitText, fields, onSubmit }) {
  const ui = accountState(id);
  const form = node('form', 'account-form');
  form.setAttribute('aria-label', label);
  for (const field of fields) form.append(field);
  const actions = node('div', 'account-form-actions');
  const cancel = button('secondary', '취소', () => {
    ui.mode = '';
    ui.error = '';
    accountFocus = 'manage-' + id;
    renderConnections();
  });
  const submit = node('button', 'primary', submitText);
  submit.type = 'submit';
  submit.disabled = ui.busy;
  actions.append(cancel, submit);
  form.append(actions);
  form.addEventListener('submit', event => {
    event.preventDefault();
    onSubmit();
  });
  form.addEventListener('keydown', event => {
    if (event.key !== 'Escape') return;
    event.preventDefault();
    event.stopPropagation();
    cancel.click();
  });
  return form;
}

function textField(text, { key, value, maxLength, placeholder, optional, onInput, required }) {
  const label = node('label', 'field');
  label.append(text);
  if (optional) label.append(node('span', 'optional', '선택'));
  const input = node('input');
  input.type = 'text';
  input.value = value;
  input.maxLength = maxLength;
  input.spellcheck = false;
  if (placeholder) input.placeholder = placeholder;
  if (required) input.required = true;
  input.addEventListener('input', () => onInput(input.value));
  label.append(focusKey(input, key));
  return label;
}

function renderLoginLiveBox(id) {
  const live = loginLive[id];
  if (!live?.message) return null;
  const box = node('div', 'account-login-live' + (live.status === 'error' ? ' is-error' : ''));
  box.setAttribute('role', 'status');
  box.append(node('span', '', live.message));
  if (live.url) {
    const link = node('a', 'connection-link', t('account.loginOpenLink'));
    link.href = live.url;
    link.target = '_blank';
    link.rel = 'noreferrer';
    box.append(link);
  }
  return box;
}

function loginHelp(id, profile) {
  const person = people[id];
  const box = node('div', 'account-login');
  box.append(node('p', 'field-hint', '터미널에서 이 명령으로 로그인한 뒤 ‘상태 다시 확인’을 누르세요.'));
  box.append(node('code', '', profile.loginCommand));
  const actions = node('div', 'account-actions');
  const browserLogin = button('secondary account-browser-login', t('account.browserLogin'), () => startOneClickLogin(id, profile));
  browserLogin.disabled = loginLive[id]?.status === 'pending';
  const copy = button('quiet-button', '명령 복사', async () => {
    const ok = await copyText(profile.loginCommand);
    statusText(copy, ok ? '복사함' : '복사 못 함');
    setTimeout(() => statusText(copy, '명령 복사'), 1600);
  });
  copy.setAttribute('aria-label', `${person.name} ${profile.name} 계정 로그인 명령 복사`);
  const recheck = button('quiet-button', '상태 다시 확인', () => refreshConnections(true, true));
  recheck.setAttribute('aria-label', `${person.name} 계정 로그인 상태 다시 확인`);
  recheck.disabled = checking;
  actions.append(browserLogin, copy, recheck);
  box.append(actions);
  const liveBox = renderLoginLiveBox(id);
  if (liveBox) box.append(liveBox);
  return box;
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
  const email = link?.loggedIn ? link.account?.email : '';
  if (email) head.append(node('span', 'account-email', email));
  box.append(head);
  const overrides = link?.accountSwitch?.overrides || [];
  if (overrides.length) {
    box.append(node('p', 'field-hint account-override', `환경 변수 ${variableSubject(overrides)} 설정돼 있어 계정을 바꿔도 같은 로그인을 씁니다.`));
  }
  if (!profiles.length) return box;

  const manage = node('details', 'account-manage');
  manage.open = ui.open || Boolean(ui.mode || ui.message || ui.error);
  manage.addEventListener('toggle', () => { ui.open = manage.open; });
  const summary = focusKey(node('summary', 'disclosure', `계정 바꾸기·관리 (${profiles.length})`), 'manage-' + id);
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
      const [tone, text] = profileStatus(profile, link);
      line.append(name, node('span', 'account-status is-' + tone, text));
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
      // 기본이 아닌 계정은 로그인됨이 확인된 경우만 빼고 처음부터 로그인 명령을 보입니다.
      const needsLogin = profile.default ? profile.loggedIn === false : profile.loggedIn !== true;
      if (needsLogin && link.installed !== false) item.append(loginHelp(id, profile));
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
  const key = billingKeyFor(id, link);
  const [agentKey, profileId] = key.split(':');
  const entry = billingState.entries?.[key];
  const countdown = billingCountdown(entry);
  const portalUrl = billingState.portals?.[id];
  const box = node('div', 'billing-box');
  const head = node('div', 'billing-head');
  let labelText = t('billing.unset');
  let toneClass = '';
  if (countdown) {
    if (countdown.daysLeft === 0) {
      labelText = t('billing.ddayToday', { date: countdown.nextDate });
      toneClass = ' is-urgent';
    } else if (countdown.daysLeft < 0) {
      labelText = t('billing.ddayExpired', { days: Math.abs(countdown.daysLeft), date: countdown.nextDate });
      toneClass = ' is-expired';
    } else {
      labelText = t('billing.ddaySoon', { days: countdown.daysLeft, date: countdown.nextDate });
      if (countdown.urgent) toneClass = ' is-urgent';
    }
    if (entry?.note) labelText += ` · ${entry.note}`;
  }
  const pill = node('span', 'billing-pill' + toneClass, `${t('billing.title')}: ${labelText}`);
  const actions = node('div', 'billing-actions');
  const editBtn = button('quiet-button', entry ? t('billing.editBtn') : t('billing.setBtn'), () => {
    billingEditAgent = billingEditAgent === id ? '' : id;
    renderConnections();
  });
  actions.append(editBtn);
  if (portalUrl) {
    const portalLink = node('a', 'connection-link', t('billing.portalBtn'));
    portalLink.href = portalUrl;
    portalLink.target = '_blank';
    portalLink.rel = 'noreferrer';
    actions.append(portalLink);
  }
  head.append(pill, actions);
  box.append(head);

  if (billingEditAgent === id) {
    const form = node('form', 'billing-form');
    const row = node('div', 'billing-row');
    const modeSelect = node('select');
    const optMonthly = node('option', '', t('billing.modeMonthly'));
    optMonthly.value = 'monthly';
    const optDate = node('option', '', t('billing.modeDate'));
    optDate.value = 'date';
    modeSelect.append(optMonthly, optDate);
    modeSelect.value = entry?.mode || 'monthly';

    const valueInput = node('input');
    const syncInputType = () => {
      const isDate = modeSelect.value === 'date';
      valueInput.type = isDate ? 'date' : 'number';
      if (isDate) {
        valueInput.removeAttribute('min');
        valueInput.removeAttribute('max');
        valueInput.placeholder = 'YYYY-MM-DD';
        valueInput.value = entry?.mode === 'date' ? entry.date : '';
      } else {
        valueInput.min = '1';
        valueInput.max = '31';
        valueInput.placeholder = t('billing.dayPlaceholder');
        valueInput.value = entry?.mode === 'monthly' ? String(entry.dayOfMonth) : String(new Date().getDate());
      }
    };
    syncInputType();
    modeSelect.addEventListener('change', syncInputType);
    row.append(modeSelect, valueInput);

    const noteInput = node('input');
    noteInput.type = 'text';
    noteInput.maxLength = 80;
    noteInput.placeholder = t('billing.notePlaceholder');
    noteInput.value = entry?.note || '';

    const formErr = node('p', 'form-error', '');
    formErr.setAttribute('role', 'alert');

    const formActions = node('div', 'account-form-actions');
    const cancelBtn = button('secondary', t('billing.cancel'), () => {
      billingEditAgent = '';
      renderConnections();
    });
    if (entry) {
      const clearBtn = button('quiet-button', t('billing.clear'), async () => {
        billingSaving = true;
        try {
          billingState = await api('/api/billing', { agent: agentKey, profileId, clear: true });
          billingEditAgent = '';
          renderEngineStrip();
          renderConnections();
        } catch (err) {
          formErr.textContent = err.message;
        } finally {
          billingSaving = false;
        }
      });
      clearBtn.disabled = billingSaving;
      formActions.append(clearBtn);
    }
    const saveBtn = node('button', 'primary', t('billing.save'));
    saveBtn.type = 'submit';
    saveBtn.disabled = billingSaving;
    formActions.append(cancelBtn, saveBtn);
    form.append(row, noteInput, formErr, formActions);

    form.addEventListener('submit', async event => {
      event.preventDefault();
      billingSaving = true;
      formErr.textContent = '';
      try {
        const mode = modeSelect.value;
        const payload = mode === 'monthly'
          ? { agent: agentKey, profileId, mode, dayOfMonth: Number(valueInput.value), note: noteInput.value.trim() }
          : { agent: agentKey, profileId, mode, date: valueInput.value.trim(), note: noteInput.value.trim() };
        billingState = await api('/api/billing', payload);
        billingEditAgent = '';
        renderEngineStrip();
        renderConnections();
      } catch (err) {
        formErr.textContent = err.message;
      } finally {
        billingSaving = false;
      }
    });
    box.append(form);
  }
  return box;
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
          ['플랜', { pro: 'Pro', prolite: 'Pro Lite', plus: 'Plus', team: 'Team', business: 'Business' }[account.plan] || account.plan],
          [t('info.credits'), creditDisplay],
          [t('info.loginExpires'), loginExpDisplay],
          ['이 방 모델', roomModel(id) ? modelText(roomModel(id)) : ''],
          ['CLI 기본 모델', link.defaultModel?.id],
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
    // 계정 전환을 지원하는 CLI는 계정 목록에서 프로필별 로그인 명령을 안내합니다.
    if (!link?.loggedIn && link?.installed && !link.accountSwitch?.supported) {
      const commands = { claude: 'claude auth login', codex: 'codex login', anti: './.tools/agy acp --login' };
      const box = node('div', 'account-login');
      box.append(node('code', '', commands[id]));
      const actions = node('div', 'account-actions');
      const browserLogin = button('secondary account-browser-login', t('account.browserLogin'), () => startOneClickLogin(id, null));
      browserLogin.disabled = loginLive[id]?.status === 'pending';
      actions.append(browserLogin);
      box.append(actions);
      const liveBox = renderLoginLiveBox(id);
      if (liveBox) box.append(liveBox);
      li.append(box);
    }
    if (link && !link.installed) {
      const hrefs = { claude: 'https://code.claude.com/docs/en/setup', codex: 'https://learn.chatgpt.com/docs/cli', anti: 'https://antigravity.google/docs/cli/acp' };
      const help = node('a', 'connection-link', person.product + ' 설치 안내');
      help.href = hrefs[id];
      help.target = '_blank';
      help.rel = 'noreferrer';
      li.append(help);
    }
    li.append(renderBillingBox(id, link));
    return li;
  }));
  const target = accountFocus || focused;
  accountFocus = '';
  if (target) list.querySelector(`[data-focus-key="${CSS.escape(target)}"]`)?.focus();
}

let connectionRequest = 0;
async function refreshConnections(refresh = false, details = false) {
  const request = ++connectionRequest;
  checking = true;
  $('refresh-connections').disabled = true;
  statusText($('connection-status'), '계정 사용량을 불러오는 중입니다…');
  try {
    const params = new URLSearchParams();
    if (refresh) params.set('refresh', 'yes');
    if (details) params.set('details', 'yes');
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
      renderRoomModels();
      renderMembers();
      renderComposer();
      renderTask();
    }
  }
}

const storageUi = createStorageController({
  $, node, openModal, togglePanel, statusText, api, runDate, quantity,
});
const remoteUi = createRemoteController({
  $, node, button, openModal, togglePanel, statusText, api, runDate, copyText,
});
const mcpUi = createMcpController({
  $, node, button, openModal, togglePanel, statusText, api,
});
const searchUi = createSearchController({
  $, node, button, statusText, api, selectRoom, modeNames, people, runLabel, runDate, highlightParts,
  getQuickActions: () => {
    const actions = [
      { label: '코드 · Diff 리뷰 합의 (3-AI)', hint: '현재 Diff · PR 교차 검증', keywords: 'review diff pr consensus 리뷰', run: () => activateConsensusPreset('review', { prefill: true }) },
      { label: '아키텍처 설계 검증 합의', hint: '확장성 · ADR 도출', keywords: 'architecture arch design 설계 아키텍처', run: () => activateConsensusPreset('architecture', { prefill: true }) },
      { label: '스펙 · 기획서 레드팀 검증', hint: '허점 · 실패 시나리오 공격', keywords: 'redteam spec 공격 레드팀', run: () => activateConsensusPreset('redteam', { prefill: true }) },
      { label: '새 세션 만들기', hint: '프로젝트 또는 일반 세션 추가', keywords: 'new room session create 프로젝트 세션 방 만들기', run: () => $('open-create')?.click() },
      { label: '리모트 접속 · 폰 연결', hint: 'QR 페어링 · 영구 연결 관리', keywords: 'remote qr tailscale phone 리모트 폰 원격', run: () => remoteUi.showRemote() },
      { label: '공용 MCP 서버 · 3사 공통', hint: '안티·클로·코덱 통합 MCP 관리', keywords: 'mcp server stdio http 공용 도구', run: () => mcpUi.showMcp() },
      { label: '에이전트 연결 · 사용량', hint: 'CLI 계정 · 할당량 확인', keywords: 'usage accounts connections 사용량 계정', run: () => showUsage() },
      { label: '데이터 백업 · 복구', hint: '스토리지 상태 · 백업 내려받기', keywords: 'storage backup 데이터 백업', run: () => storageUi.showStorage() },
      {
        label: '화면 테마 전환 (시스템 · 라이트 · 다크)',
        hint: `현재: ${savedTheme()}`,
        keywords: 'theme dark light system 테마 다크 라이트',
        run: () => {
          const next = themeOrder[(themeOrder.indexOf(savedTheme()) + 1) % themeOrder.length];
          try { localStorage.setItem(themeKey, next); } catch {}
          applyTheme(next);
        },
      },
      {
        label: '화면 언어 전환 (자동 · 한국어 · English)',
        hint: `${t('locale.' + savedLocale())} (${resolveLocale()})`,
        keywords: 'language locale english korean 언어 영문 한국어',
        run: () => {
          const order = ['auto', 'ko', 'en'];
          const next = order[(order.indexOf(savedLocale()) + 1) % order.length];
          selectLocaleChoice(next);
        },
      },
    ];
    if (room && !room.demo) {
      actions.unshift(
        { label: '의사결정 해시 원장 열기', hint: 'SHA-256 무결성 · ADR 기록', keywords: 'decisions ledger adr sha256 원장', run: () => quorumUi.openDecisionLedger(room) },
        { label: '모델 평판 · 텔레메트리 열기', hint: 'model.id 가중치 · 초기화', keywords: 'reputation telemetry weights 평판', run: () => quorumUi.openReputationDialog() },
        { label: '워크스페이스 설정 열기', hint: '폴더 · 규칙 · 자동 검증 명령', keywords: 'settings verify rules 설정 검증', run: () => openSettingsModal() },
      );
    }
    return actions;
  },
});
const composerExtras = createComposerExtras({
  $, node, button, svgIcon, statusText, openModal, api, route, keepDraft, draftScope,
  closeComposerTools, renderComposer, people, enabledAgentIds,
  getRoom: () => room,
  getComposerTaskId: () => composerTaskId,
  getCommands: () => roomMemory?.commands || [],
  isRunning: running,
  isSending: () => sending,
  setComposerError: err => { composerError = err; },
  onPinLocation({ xPct, yPct, title }) {
    const draft = $('draft');
    if (!draft) return;
    if (composerTaskId) selectTarget('');
    const prefix = `[화면 위치: x=${xPct}%, y=${yPct}% · ${title}] `;
    draft.value = draft.value ? `${draft.value.trimEnd()}\n${prefix}` : prefix;
    fitDraft(draft);
    if (room) keepDraft(draftScope(room.id, composerTaskId), draft.value);
    draft.focus();
    draft.setSelectionRange(draft.value.length, draft.value.length);
    showAppToast({ kind: 'done', title: '화면 좌표 입력됨', body: prefix });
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
  getRoom: () => room,
  isRunning: running,
  isSending: () => sending,
  onPrefillDraft(text) {
    const draft = $('draft');
    if (!draft) return;
    if (composerTaskId) selectTarget('');
    draft.value = text;
    fitDraft(draft);
    if (window.innerWidth <= 880 && document.body.classList.contains('show-inspector')) {
      togglePanel(null);
    }
    draft.focus();
    if (running()) renderComposer();
  },
  onGitChanged() {
    if (room) {
      fetchGitInfo(room.id);
      render();
    }
  },
});
codeUi.bind();
const previewUi = createPreviewController({
  $, node, button, statusText, api, route,
  getRoom: () => room,
  t,
  onAutoOpen(mode) {
    if (mode === 'live' || mode === 'interactive') previewUi?.setMode(mode);
    setStudioTab('preview');
    setInspectorOpen(true);
  },
});

function snapInspectorWidth(px) {
  const maxAllowed = Math.max(320, Math.min(860, window.innerWidth - 340));
  const clamped = Math.max(320, Math.min(maxAllowed, px));
  const step = 320 + Math.round((clamped - 320) / 12) * 12;
  return Math.max(320, Math.min(860, step));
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
  let dragging = false;
  inspectorResizer.addEventListener('pointerdown', event => {
    if (window.innerWidth <= 880 || event.button !== 0) return;
    dragging = true;
    document.body.classList.add('is-resizing-inspector');
    inspectorResizer.setPointerCapture?.(event.pointerId);
    event.preventDefault();
  });
  inspectorResizer.addEventListener('pointermove', event => {
    if (!dragging) return;
    applyInspectorWidth(window.innerWidth - event.clientX, false);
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
    const cur = Number(document.body.dataset.inspectorW || Math.round($('inspector')?.getBoundingClientRect().width || 368));
    if (event.key === 'ArrowLeft') {
      event.preventDefault();
      applyInspectorWidth(cur + 24, true);
    } else if (event.key === 'ArrowRight') {
      event.preventDefault();
      applyInspectorWidth(cur - 24, true);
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
    activeConsensusPreset = '';
    $('mode').value = 'work';
    $('draft').value = text;
    fitDraft($('draft'));
    renderComposer();
    $('draft').focus();
    statusText($('compose-status'), '합의 항목을 입력창에 채웠습니다 · Enter로 바로 실행');
  },
  onRerunConsensus({ preset, text }) {
    if (!room || sending || running() || awaitingRun() || !text) return;
    if (composerTaskId) selectTarget('');
    activeConsensusPreset = preset || 'general';
    $('draft').value = text;
    fitDraft($('draft'));
    renderComposer();
    sendMessage({ textarea: $('draft'), mode: 'consensus', preset: activeConsensusPreset });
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

$('collapse-sidebar').onclick = () => {
  document.body.classList.add('sidebar-collapsed');
  try { localStorage.setItem(sidebarKey, '1'); } catch {}
};

$('toggle-rooms').onclick = () => {
  if (window.innerWidth > 620 && document.body.classList.contains('sidebar-collapsed')) {
    document.body.classList.remove('sidebar-collapsed');
    try { localStorage.setItem(sidebarKey, '0'); } catch {}
    return;
  }
  togglePanel('rooms');
};
$('toggle-inspector').onclick = () => {
  if (window.innerWidth > 880) {
    setInspectorOpen(document.body.classList.contains('inspector-collapsed'));
    return;
  }
  togglePanel('inspector');
};
$('close-panels').onclick = () => togglePanel(null);
window.addEventListener('resize', syncInspectorToggle);
syncInspectorToggle();

for (const tabBtn of document.querySelectorAll('.studio-tab')) {
  tabBtn.addEventListener('click', () => setStudioTab(tabBtn.dataset.studioTab));
}
for (const filterBtn of document.querySelectorAll('#task-filters .filter-pill')) {
  filterBtn.addEventListener('click', () => {
    taskFilter = filterBtn.dataset.taskFilter;
    renderTasks();
  });
}
$('split-task-back').onclick = () => {
  splitTaskId = '';
  renderTasks();
  renderSplitTask();
};
$('studio-run-back').onclick = () => {
  selectedRunId = '';
  renderHistory();
};
$('split-task-popout').onclick = event => showTask(splitTaskId, event.currentTarget);
$('split-reset-session').onclick = () => resetSession({ taskId: splitTaskId });
$('studio-run-popout').onclick = () => {
  const run = selectedRunId ? byId(room?.history || [], selectedRunId) : null;
  if (run) showRun(run);
};

// 좁은 화면의 모드 시트(자동 방식): 열면 지금 방식에 초점을 두고, 위아래 화살표·Home·End로 옮기며, 고르거나 Esc로 닫으면 버튼으로 초점을 돌립니다.
const modeMenuItems = () => [...$('mode-menu').querySelectorAll('.mode-menu-item')].filter(item => !item.disabled);
$('mode-menu').addEventListener('toggle', event => {
  const open = event.newState === 'open';
  $('mode-menu-trigger').setAttribute('aria-expanded', String(open));
  if (open) {
    const items = modeMenuItems();
    (items.find(item => item.getAttribute('aria-checked') === 'true') || items[0])?.focus();
  } else if (document.activeElement === document.body || $('mode-menu').contains(document.activeElement)) {
    $('mode-menu-trigger').focus();
  }
});
$('mode-menu').addEventListener('keydown', event => {
  const items = modeMenuItems();
  const index = items.indexOf(document.activeElement);
  const next = { ArrowDown: index + 1, ArrowUp: index - 1, Home: 0, End: items.length - 1 }[event.key];
  if (next === undefined || !items.length) return;
  event.preventDefault();
  items[(next + items.length) % items.length].focus();
});
for (const item of document.querySelectorAll('#mode-menu .mode-menu-item')) {
  item.addEventListener('click', () => {
    if (item.disabled) return;
    activeConsensusPreset = '';
    $('mode').value = item.dataset.mode;
    clearContinuation();
    renderComposer();
    $('mode-menu').hidePopover();
    $('mode-menu-trigger').focus();
  });
}
// 넓은 화면으로 바뀌면 접은 버튼이 사라지므로 열린 시트도 닫습니다.
narrowScreen.addEventListener('change', () => { if (!narrowScreen.matches && $('mode-menu').matches(':popover-open')) $('mode-menu').hidePopover(); });

for (const segBtn of document.querySelectorAll('#mode-segment .mode-seg-btn')) {
  segBtn.addEventListener('click', () => {
    if (segBtn.disabled) return;
    activeConsensusPreset = '';
    $('mode').value = segBtn.dataset.mode;
    clearContinuation();
    renderComposer();
  });
}

function activateConsensusPreset(presetId, { prefill = false } = {}) {
  if (running() || sending || composerTaskId) return;
  const togglingOff = !prefill && activeConsensusPreset === presetId;
  activeConsensusPreset = togglingOff ? '' : presetId;
  if (!togglingOff) {
    const draft = $('draft');
    if (draft && !draft.value.trim() && (prefill || presetId === 'review')) {
      draft.value = quorumStarters[presetId] || '';
      fitDraft(draft);
    }
    draft?.focus();
  }
  renderComposer();
}

for (const btn of document.querySelectorAll('[data-quorum-preset]')) {
  btn.addEventListener('click', () => {
    activateConsensusPreset(btn.dataset.quorumPreset, { prefill: btn.classList.contains('empty-preset-card') });
  });
}

for (const btn of document.querySelectorAll('[data-autopilot-cmd]')) {
  btn.addEventListener('click', () => {
    if (running() || sending || composerTaskId) return;
    const cmd = btn.dataset.autopilotCmd;
    const draft = $('draft');
    if (!draft) return;
    activeConsensusPreset = '';
    const prefix = `/${cmd} `;
    if (!draft.value.trim().startsWith(prefix.trim())) {
      draft.value = draft.value.trim() ? `${prefix}${draft.value.trim()}` : prefix;
    }
    fitDraft(draft);
    draft.focus();
    draft.setSelectionRange(draft.value.length, draft.value.length);
    renderComposer();
  });
}

for (const chip of document.querySelectorAll('[data-verify-preset]')) {
  chip.addEventListener('click', () => {
    const input = $('settings-verify-command');
    if (!input || input.disabled) return;
    input.value = chip.dataset.verifyPreset || '';
    input.focus();
  });
}

$('scroll')?.addEventListener('scroll', updateJumpLatest, { passive: true });
$('chat-jump-latest')?.addEventListener('click', () => {
  const scroll = $('scroll');
  if (scroll) scroll.scrollTo({ top: scroll.scrollHeight, behavior: 'smooth' });
});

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
  if (event.key === 'Escape' && !document.querySelector('dialog[open]')) {
    const panel = document.body.classList.contains('show-inspector') ? 'inspector'
      : document.body.classList.contains('show-rooms') ? 'rooms' : null;
    if (panel) {
      togglePanel(null);
      $('toggle-' + panel).focus();
    }
  }
});

document.querySelectorAll('[data-hub-target]').forEach(btn => {
  btn.addEventListener('click', () => {
    const target = btn.dataset.hubTarget;
    const currentDialog = btn.closest('dialog');
    const dialogMap = {
      connection: ['connection-dialog', () => showUsage()],
      mcp: ['mcp-dialog', () => $('open-mcp')?.click()],
      remote: ['remote-dialog', () => $('open-remote')?.click()],
      storage: ['storage-dialog', () => $('open-storage')?.click()],
    };
    const entry = dialogMap[target];
    if (!entry) return;
    if (currentDialog?.id === entry[0]) return;
    currentDialog?.close();
    entry[1]();
  });
});

document.querySelectorAll('[data-close]').forEach(control => control.addEventListener('click', () => $(control.dataset.close).close()));
$('open-create').onclick = () => {
  const activeProject = room && !room.demo ? collectProjects().find(p => p.workspace === room.workspace) : null;
  openCreateSession({
    workspace: room && !room.demo ? room.workspace : '',
    coordinator: room && !room.demo ? room.coordinator : 'codex',
    ghAccount: room && !room.demo ? (room.ghAccount || '') : '',
    projectName: activeProject?.workspace ? activeProject.name : '',
  });
};
function showUsage() {
  openModal($('connection-dialog'));
  refreshConnections(false, true);
  refreshBilling();
  renderConnections();
}
if ($('open-connections')) $('open-connections').onclick = showUsage;
$('sidebar-engines').onclick = showUsage;
$('open-usage').onclick = showUsage;
if ($('open-decisions')) $('open-decisions').onclick = () => quorumUi.openDecisionLedger(room);
if ($('open-reputation')) $('open-reputation').onclick = () => quorumUi.openReputationDialog();
$('refresh-connections').onclick = () => refreshConnections(true, true);
$('open-plan').onclick = showPlan;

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

function openSettingsModal() {
  if (!room || room.demo) return;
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
  if (fields.allowTestShell) fields.allowTestShell.checked = Boolean(room.allowTestShell);
  if (fields.fullAccess) fields.fullAccess.checked = Boolean(room.fullAccess);
  if (fields.verifyCommand) fields.verifyCommand.value = room.verifyCommand || '';
  if (fields.autoReview) fields.autoReview.checked = Boolean(room.autoReview);
  if (fields.parallelWorktrees) fields.parallelWorktrees.checked = Boolean(room.parallelWorktrees);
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
  if (!window.confirm(`'${room.name}' 세션과 대화 기록을 삭제할까요? 프로젝트 폴더의 파일은 삭제되지 않습니다.`)) return;
  const id = room.id;
  $('delete-room').disabled = true;
  $('settings-error').textContent = '';
  try {
    await api(route(id) + '/delete', {});
    rooms = rooms.filter(item => item.id !== id);
    $('settings-dialog').close();
    renderRooms();
    if (rooms[0]) await selectRoom(rooms[0].id);
  } catch (error) {
    $('settings-error').textContent = error.message;
  } finally {
    $('delete-room').disabled = false;
  }
};

let settingsPayload;

async function saveSettingsForm(payload, submit) {
  const id = room.id;
  const attaching = Boolean(payload.confirmNewSessions);
  submit.disabled = true;
  $('settings-error').textContent = '';
  try {
    const updated = await api(route(id) + '/settings', payload);
    if (room.id === id) {
      room = updated;
      updateRoomSummary({
        id, name: room.name, workspace: room.workspace, demo: false,
        coordinator: room.coordinator || 'codex',
        status: room.run?.status, pendingPlan: room.plan?.status === 'pending',
      });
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
  if (form.elements.autoReview) payload.autoReview = Boolean(form.elements.autoReview.checked);
  if (form.elements.parallelWorktrees) payload.parallelWorktrees = Boolean(form.elements.parallelWorktrees.checked);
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

async function savePlan(action, tasks) {
  if (planSaving || running() || room.plan?.id !== planViewId || room.plan.status !== 'pending') return;
  const id = room.id;
  planSaving = true;
  $('plan-error').textContent = '';
  renderPlan();
  try {
    const updated = await api(route(id) + '/' + action, { planId: planViewId, tasks });
    if (room.id !== id) return;
    if (action === 'dismiss-plan') room = updated;
    $('plan-dialog').close();
    $('draft').focus();
    render();
  } catch (error) {
    $('plan-error').textContent = error.message;
  } finally {
    planSaving = false;
    renderPlan();
  }
}

$('dismiss-plan').onclick = () => savePlan('dismiss-plan');
$('plan-form').onsubmit = event => {
  event.preventDefault();
  const selected = [...$('plan-tasks').children].filter(item => item.querySelector('input').checked);
  const firstEmpty = selected.find(item => !item.querySelector('textarea').value.trim());
  if (firstEmpty) {
    $('plan-error').textContent = '선택한 작업의 지시를 입력하세요.';
    firstEmpty.querySelector('textarea').focus();
    return;
  }
  savePlan('approve-plan', selected.map(item => ({ id: item.dataset.planTask, instruction: item.querySelector('textarea').value })));
};

async function retryActiveTask(taskId, errorEl) {
  if (taskRetrying || running() || !taskId) return;
  taskRetrying = true;
  errorEl.textContent = '';
  renderTask();
  try {
    await api(route() + '/retry-task', { taskId });
  } catch (error) {
    errorEl.textContent = error.message;
  } finally {
    taskRetrying = false;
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
  for (const chip of document.querySelectorAll('#create-project-picks .project-pick-chip')) {
    chip.classList.toggle('is-active', chip.dataset.workspace === val);
  }
});

$('create-form').onsubmit = async event => {
  event.preventDefault();
  const form = event.currentTarget;
  const submit = form.querySelector('[type=submit]');
  submit.disabled = true;
  $('create-error').textContent = '';
  try {
    const selected = await api('/api/rooms', Object.fromEntries(new FormData(form)));
    const existingProject = selected.workspace ? collectProjects().find(p => p.workspace === selected.workspace) : null;
    updateRoomSummary({
      id: selected.id, name: selected.name, workspace: selected.workspace, demo: false,
      coordinator: selected.coordinator || 'codex', pendingPlan: false,
      updatedAt: new Date().toISOString(),
      ghAccount: selected.ghAccount || '',
      projectName: existingProject?.hasCustomName ? existingProject.name : '',
    });
    if (selected.workspace) {
      collapsedProjects.delete(selected.workspace);
      saveCollapsedProjects();
    }
    form.reset();
    $('create-dialog').close();
    await selectRoom(selected.id);
    $('draft').focus();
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

$('mode').onchange = () => {
  clearContinuation();
  renderComposer();
};
$('computer-use').onchange = () => renderComposer();
$('task-computer-use').onchange = $('task-write').onchange = () => renderTask();
$('split-task-computer-use').onchange = $('split-task-write').onchange = () => renderSplitTask();
$('target-task').onchange = event => selectTarget(event.currentTarget.value);
$('open-target-task').onclick = () => openTaskSplit(composerTaskId);
$('clear-target-task').onclick = () => selectTarget('', true);
$('stop').onclick = stopMessage;
$('steer')?.addEventListener('click', sendSteer);
$('task-stop').onclick = stopMessage;
$('split-task-stop').onclick = stopMessage;

$('composer').onsubmit = event => {
  event.preventDefault();
  if (running() && !room?.demo && $('draft').value.trim()) {
    sendSteer();
    return;
  }
  const useConsensus = Boolean(activeConsensusPreset && !composerTaskId);
  sendMessage({
    textarea: $('draft'),
    mode: useConsensus ? 'consensus' : $('mode').value,
    ...(useConsensus && { preset: activeConsensusPreset }),
    taskId: composerTaskId || undefined,
  });
};
$('task-form').onsubmit = event => {
  event.preventDefault();
  sendMessage({ textarea: $('task-draft'), mode: $('task-write').checked ? 'work' : 'discuss', taskId: sessionTaskId });
};
$('split-task-form').onsubmit = event => {
  event.preventDefault();
  sendMessage({ textarea: $('split-task-draft'), mode: $('split-task-write').checked ? 'work' : 'discuss', taskId: splitTaskId });
};

async function resetSession({ agent, taskId }) {
  if (!room || room.demo || running() || sending) return;
  const label = taskId ? '이 작업의 CLI 세션을' : agent === 'all' ? '모든 참여자의 공용 CLI 세션을' : `${people[agent].name}의 공용 CLI 세션을`;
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

function renderNotifyButton() {
  const buttonEl = $('toggle-notify');
  if (!buttonEl) return;
  const hasDesktop = typeof Notification === 'function';
  buttonEl.hidden = false;
  const active = hasDesktop ? (notifyEnabled && Notification.permission === 'granted') : notifyEnabled;
  buttonEl.setAttribute('aria-pressed', String(active));
  buttonEl.classList.toggle('is-active', active);
  // 아이콘(svg)은 그대로 두고 글자 칸만 바꿉니다. 621px 이상 상단 바에서는 글자가 숨으므로 이름은 aria-label과 title로 보입니다(5차 보정 B).
  const label = active ? '알림 켬' : '알림';
  statusText(buttonEl.querySelector('.quiet-label') || buttonEl, label);
  buttonEl.setAttribute('aria-label', label);
  buttonEl.title = label;
}

function selectLocaleChoice(choice, { syncServer = true } = {}) {
  const clean = setLocaleChoice(choice);
  applyI18n();
  renderRooms();
  renderEngineStrip();
  if ($('connection-dialog')?.open) renderConnections();
  if (room) render();
  if (syncServer && !staticPreview) {
    api('/api/preferences/locale', { locale: clean }).catch(() => {});
  }
}

for (const btn of document.querySelectorAll('#locale-switcher .locale-opt')) {
  btn.addEventListener('click', () => selectLocaleChoice(btn.dataset.localeChoice));
}
$('connection-dialog')?.addEventListener('close', () => {
  stopLoginPolling();
  billingEditAgent = '';
});
applyI18n();

for (const btn of document.querySelectorAll('#theme-switcher .theme-opt')) {
  btn.addEventListener('click', () => {
    const next = btn.dataset.themeChoice;
    if (!themeOrder.includes(next)) return;
    try { localStorage.setItem(themeKey, next); } catch {}
    applyTheme(next);
  });
}

$('toggle-notify').onclick = async () => {
  const hasDesktop = typeof Notification === 'function';
  if (!hasDesktop) {
    notifyEnabled = !notifyEnabled;
    try { localStorage.setItem(notifyKey, notifyEnabled ? 'on' : 'off'); } catch {}
    renderNotifyButton();
    if (!staticPreview) api('/api/preferences/notify', { osNotify: notifyEnabled }).catch(() => {});
    return;
  }
  if (Notification.permission === 'denied') {
    composerError = '브라우저 설정에서 알림 권한이 차단되어 있습니다.';
    renderComposer();
    return;
  }
  const active = notifyEnabled && Notification.permission === 'granted';
  if (active) {
    notifyEnabled = false;
    try { localStorage.setItem(notifyKey, 'off'); } catch {}
    renderNotifyButton();
    if (!staticPreview) api('/api/preferences/notify', { osNotify: false }).catch(() => {});
    return;
  }
  const permission = Notification.permission === 'granted' ? 'granted' : await Notification.requestPermission();
  notifyEnabled = permission === 'granted';
  try { localStorage.setItem(notifyKey, notifyEnabled ? 'on' : 'off'); } catch {}
  renderNotifyButton();
  if (!staticPreview) api('/api/preferences/notify', { osNotify: notifyEnabled }).catch(() => {});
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
        : status.dirtyWorktree ? '작업 사본에 미커밋 변경이 있습니다.'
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
const ghAccountMenuItems = () => [...($('gh-account-menu')?.querySelectorAll('.gh-account-menu-item') || [])].filter(item => !item.disabled);
$('gh-account-menu')?.addEventListener('toggle', event => {
  const open = event.newState === 'open';
  $('composer-gh-account')?.setAttribute('aria-expanded', String(open));
  if (open) {
    const items = ghAccountMenuItems();
    (items.find(item => item.getAttribute('aria-checked') === 'true') || items[0])?.focus();
  } else if (document.activeElement === document.body || $('gh-account-menu')?.contains(document.activeElement)) {
    $('composer-gh-account')?.focus();
  }
});
$('gh-account-menu')?.addEventListener('keydown', event => {
  const items = ghAccountMenuItems();
  const index = items.indexOf(document.activeElement);
  const next = { ArrowDown: index + 1, ArrowUp: index - 1, Home: 0, End: items.length - 1 }[event.key];
  if (next === undefined || !items.length) return;
  event.preventDefault();
  items[(next + items.length) % items.length].focus();
});
const permissionMenuItems = () => [...($('permission-menu')?.querySelectorAll('.permission-menu-item') || [])].filter(item => !item.disabled);
$('permission-menu')?.addEventListener('toggle', event => {
  const open = event.newState === 'open';
  $('composer-full-access')?.setAttribute('aria-expanded', String(open));
  if (open) {
    const items = permissionMenuItems();
    (items.find(item => item.getAttribute('aria-checked') === 'true') || items[0])?.focus();
  } else if (document.activeElement === document.body || $('permission-menu')?.contains(document.activeElement)) {
    $('composer-full-access')?.focus();
  }
});
$('permission-menu')?.addEventListener('keydown', event => {
  const items = permissionMenuItems();
  const index = items.indexOf(document.activeElement);
  const next = { ArrowDown: index + 1, ArrowUp: index - 1, Home: 0, End: items.length - 1 }[event.key];
  if (next === undefined || !items.length) return;
  event.preventDefault();
  items[(next + items.length) % items.length].focus();
});
for (const item of document.querySelectorAll('#permission-menu .permission-menu-item')) {
  item.addEventListener('click', () => {
    if (item.disabled) return;
    const wantFull = item.dataset.permission === 'full';
    $('permission-menu')?.hidePopover();
    $('composer-full-access')?.focus();
    if (wantFull !== Boolean(room?.fullAccess)) {
      saveRoomSettings({ fullAccess: wantFull });
    }
  });
}

$('draft').addEventListener('paste', event => {
  composerExtras.handleDraftPaste(event);
});

for (const [textareaId, formId] of [['draft', 'composer'], ['task-draft', 'task-form'], ['split-task-draft', 'split-task-form']]) {
  $(textareaId).addEventListener('keydown', event => {
    if (textareaId === 'draft' && composerExtras.handleDraftKeydown(event)) return;
    if (textareaId === 'draft' && event.key === 'Escape' && activeConsensusPreset && !event.isComposing) {
      event.preventDefault();
      activeConsensusPreset = '';
      renderComposer();
      return;
    }
    if (event.key === 'Enter' && !event.shiftKey && !event.isComposing && event.keyCode !== 229) {
      event.preventDefault();
      $(formId).requestSubmit();
    }
  });
}

$('draft').addEventListener('input', () => {
  fitDraft();
  clearContinuation();
  if (room) keepDraft(draftScope(room.id, composerTaskId), $('draft').value);
  composerExtras.refreshMentionPopover();
  if (running() && $('steer')) renderComposer();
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
  renderComposer();
});
// 좁은 화면의 '더 보기' 목록에서 항목을 누르면 목록을 닫고 원래 동작(창 열기 등)을 이어갑니다.
$('header-more').addEventListener('click', event => {
  if (event.target.closest('button') && $('header-more').matches(':popover-open')) $('header-more').hidePopover();
});

renderNotifyButton();
refreshConnections();
refreshBilling();
fetchReputation();
storageUi.refreshStorage();
if (!staticPreview) {
  remoteUi.refreshRemote();
  mcpUi.refreshMcp();
  loadGhAccounts();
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
  if (linkedId && !linkedRoom) {
    composerError = '링크의 채팅방을 찾을 수 없습니다.';
    renderComposer();
  }
} catch (error) {
  checking = false;
  $('workspace-detail').textContent = '채팅방을 불러오지 못했습니다. 페이지를 새로고침하세요.';
  $('workspace-detail').classList.remove('is-path');
  composerError = error.message;
  renderComposer();
}
