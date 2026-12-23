// Runtime diagnostics & provider capability formatting (strict CSP: DOM APIs only).

export function formatDiagnosticsRows(diag) {
  if (!diag || typeof diag !== 'object') return [];
  const rows = [];
  if (diag.storage) {
    const sqlite = diag.storage.sqlite;
    const detail = sqlite
      ? `${diag.storage.engine || 'sqlite-wal'} · 방 ${sqlite.roomCount ?? 0} · 이벤트 ${sqlite.eventCount ?? 0}`
      : (diag.storage.engine || 'json');
    rows.push(['저장 엔진', detail]);
  }
  if (diag.sessionPool) {
    const p = diag.sessionPool;
    rows.push(['Codex 세션 풀', `적중 ${p.hits ?? 0} · 미스 ${p.misses ?? 0} · 대기 ${p.idle ?? 0} · 활성 ${p.active ?? 0}`]);
  }
  if (diag.keepAwake) {
    const k = diag.keepAwake;
    const text = !k.supported
      ? '미지원'
      : k.holding
        ? `유지 중 (활성 ${k.activeRuns ?? 0})`
        : '대기 (지원)';
    rows.push(['절전 방지', text]);
  }
  if (diag.limitRecovery) {
    const l = diag.limitRecovery;
    rows.push(['한도 자동 복구', l.running ? `활성 (재개 ${l.resumedCount ?? 0}건)` : '꺼짐']);
  }
  if (diag.eventLoop) {
    rows.push(['이벤트 루프', `평균 ${diag.eventLoop.meanMs ?? 0}ms · p95 ${diag.eventLoop.p95Ms ?? 0}ms`]);
  }
  if (diag.memory) {
    rows.push(['메모리', `RSS ${diag.memory.rssMb ?? 0} MiB · Heap ${diag.memory.heapUsedMb ?? 0} MiB`]);
  }
  if (diag.sse) {
    const s = diag.sse;
    rows.push(['SSE 스트림', `연결 ${s.connections ?? 0} · 전송 ${s.eventsSent ?? 0}건 · 드롭 ${s.backpressureDrops ?? 0}건`]);
  }
  return rows;
}

// 화면에서 난 오류의 기록입니다. 오류 문구에는 대화나 파일의 내용이 섞일 수 있어 이름과 난 곳만 남깁니다.
const keptFaults = 20;
let faults = [];

// 처음 보는 오류면 true입니다. 같은 부분의 같은 오류는 횟수만 셉니다.
export function recordFault(part, error, at = Date.now()) {
  const kind = error?.code || error?.status || error?.name || '오류';
  const [, file = '', line = ''] = /([\w-]+\.js)(?:\?[^:)\s]*)?:(\d+):\d+/u.exec(error?.stack || '') || [];
  const text = [part, kind, file && file + ':' + line].filter(Boolean).join(' · ');
  const known = faults.find(fault => fault.text === text);
  faults = [{ text, at, count: (known?.count || 0) + 1 }, ...faults.filter(fault => fault !== known)].slice(0, keptFaults);
  return !known;
}

export const formatFaultRows = () => faults.map(({ text, at, count }) => [
  '화면 오류 ' + new Date(at).toLocaleTimeString('ko-KR', { hour: '2-digit', minute: '2-digit', hour12: false }),
  text + (count > 1 ? ` · ${count}번` : ''),
]);

export function renderDiagnosticsSummary({ container, badge, diag, node, statusText }) {
  if (!container) return;
  const ok = Boolean(diag?.ok);
  if (badge) {
    statusText(badge, ok ? '정상' : '확인 필요');
    badge.className = 'tag storage-health ' + (ok ? 'is-ok' : 'is-unknown');
  }
  const rows = [...(ok ? formatDiagnosticsRows(diag) : []), ...formatFaultRows()];
  container.replaceChildren(...rows.map(([label, value]) => {
    const field = node('div');
    field.append(node('dt', '', label), node('dd', '', value));
    return field;
  }));
}

export function formatCapabilitiesSummary(caps) {
  if (!caps || typeof caps !== 'object') return '';
  const tags = [];
  if (caps.streaming) tags.push('스트리밍');
  if (caps.sessionResume) tags.push('세션 이어가기');
  if (caps.nativeStructuredOutput) tags.push('구조화 출력');
  if (caps.nativeComputerUse) tags.push('네이티브 컴퓨터 사용');
  if (caps.mcpTransport && caps.mcpTransport !== 'none') tags.push(`MCP(${caps.mcpTransport})`);
  return tags.join(' · ');
}
