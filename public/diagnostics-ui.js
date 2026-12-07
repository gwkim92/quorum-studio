// Runtime diagnostics & provider capability formatting (strict CSP: zero innerHTML/style).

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

export function renderDiagnosticsSummary({ container, badge, diag, node, statusText }) {
  if (!container) return;
  if (!diag || !diag.ok) {
    if (badge) {
      statusText(badge, '확인 필요');
      badge.className = 'tag storage-health is-unknown';
    }
    container.replaceChildren();
    return;
  }
  if (badge) {
    statusText(badge, '정상');
    badge.className = 'tag storage-health is-ok';
  }
  const rows = formatDiagnosticsRows(diag);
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
