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
