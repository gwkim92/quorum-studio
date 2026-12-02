// 공용 채팅에서 참여자 의견을 진행자 결론 앞에 모으는 판단입니다. DOM 없이 쓰며 브라우저(app.js)와 테스트가 함께 씁니다.
//
// 의견 메시지: 서버가 opinion: true로 남긴 참여자 메시지(진행자에게만 전달한 의견 턴의 결과)입니다.
//   runId가 있어야 하고, 하위 작업 결과(taskId)·진행자 메시지(coordinator)·사용자·시스템 메시지는 의견이 아닙니다.
// 진행자 결론: 같은 runId에서 마지막 의견보다 뒤에 있는, 오류 없는 마지막 진행자 메시지(coordinator: true)입니다.
//   진행자가 의견을 받기 전에 남긴 중간 메시지는 결론이 아니며 접지 않습니다.
// 묶음 규칙
//   - 결론이 있으면 그 실행의 의견을 결론 바로 앞에 모읍니다. 실행이 끝났으면 기본으로 접고, 진행 중이면 펼칩니다.
//   - 결론이 아직 없고 실행이 진행 중이면 첫 의견 자리에 펼친 묶음으로 모읍니다(결론이 오면 그대로 접힙니다).
//   - 결론 없이 끝난 실행, runId가 없는 예전 메시지는 묶지 않고 그대로 둡니다.

const isOpinion = entry => Boolean(entry && entry.opinion === true && typeof entry.runId === 'string' && entry.runId
  && !entry.taskId && !entry.coordinator && entry.author !== 'user' && entry.author !== 'system');

const isConclusion = (entry, runId) => Boolean(entry && entry.runId === runId && entry.coordinator === true
  && !entry.error && !entry.interrupted);

// entries: 화면에 그릴 메시지 배열(순서 그대로). activeRunId: 지금 진행 중인 실행의 id(없으면 undefined).
// 돌려주는 units는 그릴 순서입니다. { kind: 'entry', index } 또는
// { kind: 'group', runId, indexes, concluded, running, defaultOpen, total, failed, authors }.
export function opinionGroups(entries, { activeRunId } = {}) {
  const list = Array.isArray(entries) ? entries : [];
  const byRun = new Map();
  list.forEach((entry, index) => {
    if (!isOpinion(entry)) return;
    if (!byRun.has(entry.runId)) byRun.set(entry.runId, []);
    byRun.get(entry.runId).push(index);
  });
  const groups = new Map();
  const grouped = new Map();
  const anchors = new Map();
  for (const [runId, indexes] of byRun) {
    const last = indexes.at(-1);
    let conclusion = -1;
    for (let index = list.length - 1; index > last; index--) {
      if (isConclusion(list[index], runId)) {
        conclusion = index;
        break;
      }
    }
    const running = Boolean(activeRunId) && activeRunId === runId;
    if (conclusion === -1 && !running) continue;
    const authors = [];
    for (const index of indexes) if (!authors.includes(list[index].author)) authors.push(list[index].author);
    const group = {
      kind: 'group', runId, indexes,
      concluded: conclusion !== -1, running,
      defaultOpen: running || conclusion === -1,
      total: indexes.length,
      failed: indexes.filter(index => list[index].error === true).length,
      authors,
    };
    groups.set(runId, group);
    for (const index of indexes) grouped.set(index, runId);
    // 결론이 있으면 결론 앞, 아직 없으면 첫 의견 자리에 둡니다.
    anchors.set(conclusion !== -1 ? conclusion : indexes[0], group);
  }
  const units = [];
  list.forEach((entry, index) => {
    const group = anchors.get(index);
    if (group) units.push(group);
    if (!grouped.has(index)) units.push({ kind: 'entry', index });
  });
  return { units, groups, groupOf: grouped };
}

// 접힌 줄의 문구입니다. nameOf(author)는 화면 이름을 돌려줍니다. 기본 문구 뒤에 참여자 이름을 덧붙입니다.
export function opinionSummary(group, nameOf = author => author) {
  const parts = [`참여자 의견 ${group.total}건`];
  if (group.failed) parts.push(`실패 ${group.failed}건`);
  const names = group.authors.map(author => nameOf(author)).filter(Boolean);
  if (names.length) parts.push(names.join(', '));
  return parts.join(' · ');
}
