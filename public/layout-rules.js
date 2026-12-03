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
