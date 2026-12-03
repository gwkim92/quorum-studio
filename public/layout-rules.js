// 화면 배치에서 쓰는 순수 규칙입니다. DOM 없이 쓰며 브라우저(app.js)와 테스트가 함께 씁니다.

// 입력란이 늘어날 수 있는 최대 줄 수입니다. 넘으면 입력란 안에서 스크롤합니다.
export const draftMaxRows = 8;

// CSS `field-sizing: content`를 지원하지 않는 브라우저에서 입력란의 rows 값을 정합니다.
// rows를 1로 둔 상태의 scrollHeight에서 위아래 여백을 빼고 줄 높이로 나눠 1~max 줄 사이로 맞춥니다.
// 인라인 style 대신 rows 속성만 바꾸므로 CSP(style-src 'self')에 걸리지 않습니다.
export function draftRows({ scrollHeight, lineHeight, padding = 0, max = draftMaxRows }) {
  if (!(lineHeight > 0) || !Number.isFinite(scrollHeight)) return 1;
  const lines = Math.round((scrollHeight - padding) / lineHeight);
  return Math.min(max, Math.max(1, lines));
}

// 입력란 자리 표시 문구입니다. 좁은 화면(620px 이하)에서는 한 줄에 들어가도록 키 안내를 뺍니다.
export function draftPlaceholder({ agentName = '', narrow = false } = {}) {
  if (agentName) return agentName + '에게 이어갈 내용을 입력하세요';
  return narrow ? '메시지를 입력하거나 @이름으로 부르세요' : '메시지를 입력하거나 @이름으로 부르세요 · Shift+Enter 줄바꿈';
}

// 접힌 상태 보드에 시킨 일과 함께 보일 급한 항목입니다. 우선순위는 막힌 것 > 다음 할 일이고,
// 시킨 일이 없을 때만 마지막으로 끝난 것을 보입니다. 없으면 null입니다.
// 620px 이하에서는 급한 항목(kind가 is-blocked·is-next)이 있으면 그것만, 없으면 시킨 일만 한 줄 전체 폭으로 보입니다.
export function briefUrgent(brief) {
  if (!brief) return null;
  if (brief.blocked?.length) return { label: '막힌 것', text: brief.blocked[0], kind: 'is-blocked' };
  if (brief.next?.length) return { label: '다음 할 일', text: brief.next[0], kind: 'is-next' };
  if (!brief.goal && brief.done?.length) return { label: '끝난 것', text: brief.done.at(-1), kind: 'is-done' };
  return null;
}

// 접힌 보드의 '막힌 것' 문구(4차 B)입니다. 같은 화면의 메시지 실패 안내와 같은 문장이면 '코덱 응답 실패'처럼 짧은 요약만 남깁니다.
// failures: [{ name, notice }] — 실패 안내가 보이는 메시지의 참여자 이름과 안내 문장입니다.
// 서버가 남기는 '응답 실패 · 이름: 원인'·'요청 실패 · 원인'과 모델이 쓴 '이름: 원인'을 봅니다. 서버는 오류의 첫 줄만
// 빈칸을 줄여 200자까지 남기므로(lib/room-brief.js failureLine) 안내도 첫 줄을 같은 방식으로 견주고, 잘린 문장(…)은 앞부분으로 견줍니다.
// 돌려주는 short가 false면 text는 원문 그대로입니다. 펼친 보드에는 원문을 둡니다.
const squash = value => String(value || '').replace(/\s+/gu, ' ').trim();
export function briefBlockedText(line, failures = []) {
  const text = squash(line);
  const keep = { text, short: false };
  const rest = text.replace(/^(?:응답 실패|요청 실패) · /u, '');
  const match = rest.match(/^(?:([^\s:·][^:·]{0,19}): )?(.+)$/u);
  if (!match) return keep;
  const [, name = '', cause] = match;
  const same = (notice, value) => notice === value || Boolean(value.endsWith('…') && notice.startsWith(value.slice(0, -1).trimEnd()));
  let who = '';
  const failure = failures.find(item => {
    const notice = squash(String(item?.notice || '').split('\n').find(part => part.trim()) || '');
    if (!notice) return false;
    // 안내 문장 자체에 ':'가 있으면 '이름: 원인'으로 나누지 않은 전체와도 견줍니다.
    if (same(notice, rest)) return Boolean((who = item.name));
    return Boolean(name && item.name === name && same(notice, cause) && (who = name));
  });
  return failure && who ? { text: who + ' 응답 실패', short: true } : keep;
}

// 상단 바의 폴더 표시(H1)입니다. 마지막 두 단계만 남기고, 줄였으면 앞에 '…/'를 붙입니다. 전체 경로는 title로 봅니다.
export function shortPath(path) {
  const value = String(path || '');
  const parts = value.split('/').filter(Boolean);
  return parts.length <= 2 ? value : '…/' + parts.slice(-2).join('/');
}

// 파일 경로를 폴더·이름·확장자로 나눕니다(D1). 화면에서는 이름과 확장자를 늘 보이고 폴더만 줄입니다.
// 점으로 시작하는 이름(.env 등)은 확장자 없이 이름 전체로 봅니다.
export function splitPath(path) {
  const value = String(path || '');
  const slash = value.lastIndexOf('/') + 1;
  const name = value.slice(slash);
  const dot = name.lastIndexOf('.');
  const ext = dot > 0 && dot < name.length - 1 ? name.slice(dot) : '';
  return { dir: value.slice(0, slash), stem: ext ? name.slice(0, dot) : name, ext };
}

// 입력 영역 아래 상태 줄에 보일 실행 단계입니다. 진행 중이면 비웁니다(진행 상황은 다른 곳에서 보입니다).
// 실패·일부 실패·중단으로 끝난 실행은 대화에 그 실행의 실패 안내(실패한 응답·중단된 응답·오류 알림)가 이미 있으면
// 같은 내용을 다시 적지 않으려고 비웁니다. 대화에서 찾지 못하면 지금처럼 단계를 보입니다.
// 돌려주는 error는 상태 줄을 빨간색으로 보일지입니다.
const endedBadly = new Set(['partial', 'error', 'stopped']);
// 자동 방식으로 보낸 실행이 실제로 고른 방식입니다(상태 줄: '자동 · 협업으로 진행 중').
const autoModes = { discuss: ['논의', '논의로'], plan: ['계획', '계획으로'], work: ['작업', '작업으로'], team: ['협업', '협업으로'] };
export function composeStage({ run, entries = [], busy = false } = {}) {
  const auto = run?.requestedMode === 'auto' ? autoModes[run.mode] : undefined;
  if (busy) {
    // 진행 중에는 단계 대신 자동이 고른 방식만 알립니다. 보내는 중(아직 새 실행이 오기 전)에는 이전 실행을 쓰지 않습니다.
    // 진행자가 아직 할 일을 정하는 중이면(mode 'auto') 판단 중임을 알립니다.
    const live = ['running', 'stopping'].includes(run?.status);
    if (live && run.requestedMode === 'auto' && run.mode === 'auto') return { text: '자동 · 진행자가 판단 중', error: false };
    return auto && live ? { text: '자동 · ' + auto[1] + ' 진행 중', error: false } : { text: '', error: false };
  }
  if (!run?.stage) return { text: '', error: false };
  if (endedBadly.has(run.status) && run.id && entries.some(entry => entry?.runId === run.id
    && (entry.failure || entry.error === true || entry.interrupted === true))) {
    // 실패는 메시지 목록이 알립니다. 자동 실행이면 고른 방식만 남깁니다.
    return { text: auto ? '자동 · ' + auto[0] : '', error: false };
  }
  // 끝난 자동 실행은 단계 앞에 고른 방식을 붙입니다. 단계에 이미 방식 이름이 있으면('논의 정리 완료') 되풀이하지 않습니다.
  const text = !auto ? run.stage : run.stage.includes(auto[0]) ? '자동 · ' + run.stage : '자동 · ' + auto[0] + ' · ' + run.stage;
  return { text, error: run.status === 'partial' || run.status === 'error' };
}

// ── 진행 중 과제 표시(상태 상자의 줄과 대화의 과제 카드) ──
// 서버의 run.progress[agent]에는 마지막 도구 대상(detail, detailKind)이 실립니다. 아래 함수는 그 값을 화면 글자로 바꿉니다.
// 파일 경로·명령은 화면에서 textContent로만 넣습니다(HTML로 해석하지 않습니다).

// 끝난 활동입니다. 이 활동에는 대상을 붙이지 않습니다.
const endedKinds = new Set(['done', 'failed', 'stopped']);
// 대상이 파일 경로인 활동입니다. 화면에는 파일 이름만 보이고 전체 경로는 title로 봅니다.
const fileKinds = new Set(['reading', 'editing']);
// 지금 활동이 대상과 다른 활동으로 바뀌었을 때(예: 파일 수정 뒤 생각 중) 대상 뒤에 붙이는 말입니다.
const afterWords = {
  reading: '확인 후', editing: '수정 후', executing: '실행 후', searching: '검색 후',
  tool: '사용 후', computer: '사용 후', delegate: '맡긴 뒤',
};

// 활동 대상(파일 경로·명령·검색어)을 화면용 짧은 글자와 전체 글자(title)로 나눕니다. 없으면 null입니다.
export function activityTarget(detail, kind) {
  const full = String(detail || '').replace(/\s+/gu, ' ').trim();
  if (!full) return null;
  if (fileKinds.has(kind) && !full.includes(' ')) {
    const name = full.replace(/[\\/]+$/u, '').split(/[\\/]/u).pop();
    if (name) return { text: name, title: full };
  }
  return { text: full, title: full };
}

// 지금 하는 일: { label: '파일 수정 중', target: { text, title } | null, after: '' | '수정 후' }.
// 활동이 대상의 활동과 같으면 '파일 수정 중 page.tsx', 다르면 'page.tsx 수정 후 생각 중'으로 씁니다
// (좁은 화면에서 뒤쪽이 잘려도 대상이 먼저 보이게 대상을 앞에 둡니다).
export function activityParts(progress) {
  if (!progress?.label) return null;
  const parts = { label: progress.label, target: null, after: '' };
  if (endedKinds.has(progress.kind) || progress.kind === 'queued') return parts;
  const target = activityTarget(progress.detail, progress.detailKind);
  if (!target) return parts;
  parts.target = target;
  if (progress.detailKind !== progress.kind) parts.after = afterWords[progress.detailKind] || '사용 후';
  return parts;
}

// 화면 읽기 프로그램과 테스트에서 쓰는 한 줄 글자입니다.
export function activityText(parts) {
  if (!parts) return '';
  if (!parts.target) return parts.label;
  return parts.after ? parts.target.text + ' ' + parts.after + ' ' + parts.label : parts.label + ' ' + parts.target.text;
}

// 이번 실행이 나눈 과제만 순서대로 고릅니다. 하위 세션에 이어서 지시한 실행(이미 있던 과제)은 빼고,
// 실행을 시작한 뒤 만든 과제만 봅니다(서버 addTask가 실행 안에서 과제를 만듭니다).
export function runTasks(run, tasks = []) {
  if (!run?.taskIds?.length) return [];
  const startedAt = run.startedAt || '';
  return run.taskIds.map(id => tasks.find(task => task?.id === id))
    .filter(task => task && (!startedAt || String(task.createdAt || '') >= startedAt));
}

// 과제의 화면 상태입니다. 실행이 끝났는데 시작하지 못한 과제(대기 중이거나 시도 없이 중단됨)는 'skipped'입니다.
export function taskState(task, live = true) {
  const status = task?.status;
  if (status === 'queued') return live ? 'queued' : 'skipped';
  if (status === 'stopped' && !task.attempts) return 'skipped';
  if (status === 'running') return live ? 'running' : 'stopped';
  if (status === 'error') return 'failed';
  return ['done', 'stopped', 'unverified'].includes(status) ? status : 'queued';
}

export const taskStateLabels = Object.freeze({
  queued: '대기', running: '진행 중', done: '완료', failed: '실패', unverified: '확인 필요', stopped: '중단됨', skipped: '시작 전 중단',
});

// 머리줄의 전체 진행입니다. 과제가 둘 이상일 때만 '과제 2/3'을 돌려줍니다.
// 도는 과제가 있으면 그 차례, 없으면 시작한 과제 수(처음에는 1)입니다.
export function taskCount(list = []) {
  if (list.length < 2) return '';
  const running = list.findIndex(task => task.status === 'running');
  const started = list.filter(task => task.status !== 'queued').length;
  const current = running >= 0 ? running + 1 : Math.min(list.length, Math.max(1, started));
  return '과제 ' + current + '/' + list.length;
}

// 상태 상자의 과제 한 줄입니다. 가운데 칸은 [제목] · [지금 하는 일 또는 상태(끝난 과제는 '완료 15초'처럼 걸린 시간까지)],
// 오른쪽 칸은 진행 중일 때의 최근 신호뿐입니다.
// order: 1부터 센 과제 차례, progress: 그 담당자의 run.progress(이 과제의 것일 때만 씁니다), duration: 끝난 과제의 걸린 시간 글자.
export function taskRow({ task, order, progress, live = true, duration = '' }) {
  const state = taskState(task, live);
  const row = { title: String(task?.title || ''), state, status: taskStateLabels[state], activity: null, note: '', signal: false };
  if (state === 'running') {
    const own = progress && progress.taskId === task.id ? progress : null;
    row.activity = activityParts(own) || { label: taskStateLabels.running, target: null, after: '' };
    row.signal = Boolean(own);
  } else if (state === 'queued') row.status = order + '번째 차례';
  else if (state !== 'skipped' && duration) row.status += ' ' + duration;
  return row;
}

// 상태 상자에 보일 과제 줄입니다. max를 넘으면 끝난 과제부터(앞에서부터) 빼고, 그래도 넘으면 뒤쪽 대기 과제를 뺍니다.
// 돌려주는 hidden은 뺀 과제 수입니다.
export function visibleTaskRows(states = [], max = 4) {
  const keep = states.map((_, index) => index);
  const finished = new Set(['done', 'failed', 'unverified', 'stopped', 'skipped']);
  while (keep.length > max) {
    const at = keep.findIndex(index => finished.has(states[index]));
    keep.splice(at >= 0 ? at : keep.length - 1, 1);
  }
  return { indexes: keep, hidden: states.length - keep.length };
}

// 담당자가 쓰고 있는 글의 끝부분입니다. 빈칸을 한 칸으로 줄이고, 길면 앞을 자르고 '…'를 붙입니다.
export function previewTail(text, max = 140) {
  const flat = String(text || '').replace(/\s+/gu, ' ').trim();
  if (flat.length <= max) return flat;
  return '…' + flat.slice(flat.length - max + 1).trimStart();
}

// 대화의 진행 중 과제 카드입니다. 결과 메시지가 이미 올라왔으면 카드는 없고(null) 그 자리를 결과 메시지가 대신합니다.
// entry: 이 실행에서 그 과제의 담당 턴 메시지(진행 중이면 pending), resulted: 공용 대화에 결과 메시지가 있는지.
export function taskCard({ task, order, total, live = true, progress, entry, resulted = false, traceLines = 4 }) {
  if (!task || resulted) return null;
  const state = taskState(task, live);
  const card = {
    state, title: String(task.title || ''), order: total > 1 ? order + '/' + total : '',
    badge: taskStateLabels[state], trace: [], preview: '', active: state === 'running',
    // 시작하지 않은 과제의 하위 세션은 비어 있으므로 스플릿 보기를 두지 않습니다.
    openable: state !== 'queued' && state !== 'skipped',
  };
  if (state === 'queued') card.badge = '대기 · ' + order + '번째 차례';
  if (state === 'running') {
    const own = progress && progress.taskId === task.id ? progress : null;
    card.badge = own?.label && !endedKinds.has(own.kind) && own.kind !== 'queued' ? own.label : taskStateLabels.running;
  }
  const trace = Array.isArray(entry?.trace) ? entry.trace : [];
  // 지난 활동은 '파일 수정'처럼 '중' 없이 씁니다(provider마다 '파일 수정 중'·'파일 수정'으로 달라서 맞춥니다). 지금 하는 일은 배지 하나로만 보입니다.
  card.trace = trace.slice(-traceLines).map(item => ({
    label: String(item?.label || '').replace(/\s*중$/u, ''),
    target: activityTarget(item?.detail, item?.kind),
    at: String(item?.at || ''),
  })).filter(item => item.label);
  if (state === 'running' || state === 'stopped' || state === 'failed') card.preview = previewTail(entry?.text);
  return card;
}
