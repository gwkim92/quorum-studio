// 공용 채팅에서 참여자 의견을 진행자 결론 앞에 모으는 판단입니다. DOM 없이 쓰며 브라우저(app.js)와 테스트가 함께 씁니다.
//
// 의견 메시지: 서버가 opinion: true로 남긴 참여자 메시지입니다. 논의·협업 모드에서 진행자에게만 전달한 의견 턴의 결과와
//   계획·작업 모드에서 여러 명을 불렀을 때의 첫 의견(propose)이 여기에 해당합니다.
//   runId가 있어야 하고, 하위 작업 결과(taskId)·진행자 메시지(coordinator)·사용자·시스템 메시지는 의견이 아닙니다.
// 진행자 결론: 같은 요청에서 마지막 의견보다 뒤에 있는, 오류 없는 마지막 진행자 메시지(coordinator: true)입니다.
//   계획·작업 모드에서는 담당 배정(assign) 메시지가 결론입니다.
//   서버가 형식을 읽지 못했다고 표시한 진행자 메시지(unparsed: true)는 결론이 아닙니다. 이 표시가 없는 예전 메시지는 지금처럼 봅니다.
//   진행자가 의견을 받기 전에 남긴 중간 메시지는 결론이 아니며 접지 않습니다.
// 묶음 규칙
//   - 결론이 있으면 그 실행의 의견을 결론 바로 앞에 모읍니다. 결론이 다 쓰였으면 기본으로 접고,
//     실행이 진행 중이고 결론을 아직 쓰는 중이면 펼칩니다(작업 모드처럼 배정 뒤에도 실행이 이어지면 배정이 끝날 때 접힙니다).
//   - 결론이 아직 없고 실행이 진행 중이면 첫 의견 자리에 펼친 묶음으로 모읍니다(결론이 오면 그대로 접힙니다).
//   - 결론 없이 끝난 실행, runId가 없는 예전 메시지는 묶지 않고 그대로 둡니다.

import { isBlockedFailure } from './ui-format.js';

const isOpinion = entry => Boolean(entry && entry.opinion === true && typeof entry.runId === 'string' && entry.runId
  && !entry.taskId && !entry.coordinator && entry.author !== 'user' && entry.author !== 'system');

// Rust 호스트의 lineageId는 재시도해도 유지됩니다. 이전 기록은 실행 ID가 정확히 일치할 때만 묶습니다.
const requestKey = (runId, lineageId) => typeof lineageId === 'string' && lineageId
  ? 'lineage:' + lineageId : 'run:' + runId;

const isConclusion = entry => Boolean(entry && entry.runId && entry.coordinator === true
  && !entry.error && !entry.interrupted && entry.unparsed !== true);

// entries: 화면에 그릴 메시지 배열(순서 그대로). activeRunId: 지금 진행 중인 실행의 id(없으면 undefined).
// 돌려주는 units는 그릴 순서입니다. { kind: 'entry', index } 또는
// { kind: 'group', runId, indexes, concluded, conclusion, running, defaultOpen, total, failed, authors }.
// conclusion은 결론 메시지의 index이고, 결론이 아직 없으면 -1입니다.
export function opinionGroups(entries, { activeRunId, activeLineageId } = {}) {
  const list = Array.isArray(entries) ? entries : [];
  // 예전 진행자 메시지는 같은 실행의 의견에만 계보가 남아 있을 수 있습니다.
  const lineageByRun = new Map();
  for (const entry of list) {
    if (entry?.runId && typeof entry.lineageId === 'string' && entry.lineageId) {
      lineageByRun.set(entry.runId, entry.lineageId);
    }
  }
  if (activeRunId && activeLineageId) lineageByRun.set(activeRunId, activeLineageId);
  const active = activeRunId && requestKey(activeRunId, lineageByRun.get(activeRunId));
  const byRequest = new Map();
  const conclusions = new Map();
  list.forEach((entry, index) => {
    if (!entry?.runId) return;
    const key = requestKey(entry.runId, entry.lineageId || lineageByRun.get(entry.runId));
    if (isConclusion(entry)) conclusions.set(key, index);
    if (!isOpinion(entry)) return;
    if (!byRequest.has(key)) byRequest.set(key, []);
    byRequest.get(key).push(index);
  });
  const groups = new Map();
  const grouped = new Map();
  const anchors = new Map();
  for (const [key, candidates] of byRequest) {
    const running = active === key;
    let conclusion = conclusions.get(key) ?? -1;
    const runId = running ? activeRunId : list[conclusion]?.runId;
    if (!runId) continue;
    // 이전 시도에서 실패하거나 중단된 답은 원래 위치에 남깁니다.
    const indexes = candidates.filter(index => {
      const entry = list[index];
      return entry.runId === runId || (!entry.error && !entry.interrupted && !entry.pending);
    });
    if (!indexes.length) continue;
    if (conclusion <= indexes.at(-1)) conclusion = -1;
    if (conclusion === -1 && !running) continue;
    const authors = [];
    for (const index of indexes) if (!authors.includes(list[index].author)) authors.push(list[index].author);
    const group = {
      kind: 'group', runId, indexes,
      concluded: conclusion !== -1, conclusion, running,
      defaultOpen: conclusion === -1 || (running && list[conclusion].pending === true),
      total: indexes.length,
      failed: indexes.filter(index => list[index].error === true && !isBlockedFailure(list[index])).length,
      blocked: indexes.filter(index => isBlockedFailure(list[index])).length,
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

// ---------------------------------------------------------------------------------------------
// 다시 시도한 실패를 한 줄로 접는 판단입니다.
//
// 새 기록은 이전 실행 ID로 연결하고, 기존 JS·Rust 기록은 시스템 문구로 판별합니다.
export const retryNoteText = '실패한 응답을 같은 요청으로 다시 시도합니다.';

const retryTexts = new Set([
  retryNoteText,
  '이전 결과를 유지하고 남은 단계부터 다시 시작합니다.',
  '사용 한도가 회복되어 중단된 단계부터 이어갑니다.',
  '사용 한도가 회복되어 전송하지 못한 요청을 시작합니다.',
]);
const isRetryNote = entry => Boolean(entry?.author === 'system' && (entry.retryOf || retryTexts.has(entry.text)));

// 실패한 응답: 실패 종류(failure)가 있고 오류(error) 또는 사용자 중단(interrupted)으로 끝난 참여자 메시지입니다.
const isFailedReply = entry => Boolean(entry && entry.failure && (entry.error === true || entry.interrupted === true)
  && !entry.pending && entry.author !== 'user' && entry.author !== 'system');

// 묶음 규칙
//   - 사용자 메시지와 다시 시도 알림이 구간을 나눕니다. 다시 시도 알림 바로 앞 구간의 실패한 응답은 '이미 다시 시도한 실패'입니다.
//   - 한 사용자 요청 안에서 이미 다시 시도한 실패와 그 다시 시도 알림을 하나의 접힌 묶음으로 모읍니다.
//     묶음은 처음 접힌 항목 자리에 둡니다. 마지막 시도의 결과(성공이든 실패든)는 접지 않습니다.
//   - 성공한 응답은 다시 시도한 구간에 있어도 접지 않습니다.
//   - skip(index → true)인 항목(참여자 의견 묶음에 들어간 메시지 등)은 건드리지 않습니다.
// 돌려주는 groups는 { key, indexes, attempts, stopped, anchor }의 배열이고 groupOf는 index → key입니다.
//   attempts는 접은 시도 수(다시 시도 알림 수), stopped는 접은 실패가 모두 사용자 중단이면 true입니다.
export function retryGroups(entries, { skip } = {}) {
  const list = Array.isArray(entries) ? entries : [];
  const skipped = index => Boolean(skip && (typeof skip.has === 'function' ? skip.has(index) : skip[index]));
  const groups = [];
  const groupOf = new Map();
  let group = null;
  let segment = [];
  const flush = () => {
    if (group?.indexes.length && group.attempts) {
      group.indexes.sort((a, b) => a - b);
      group.anchor = group.indexes[0];
      group.key = 'retry:' + (list[group.anchor]?.id ?? group.anchor);
      group.stopped = group.indexes.every(index => isRetryNote(list[index]) || list[index].interrupted === true && list[index].error !== true);
      group.blocked = group.indexes.some(index => isBlockedFailure(list[index]));
      for (const index of group.indexes) groupOf.set(index, group.key);
      groups.push(group);
    }
    group = null;
  };
  list.forEach((entry, index) => {
    if (entry?.author === 'user') {
      flush();
      segment = [];
      return;
    }
    if (isRetryNote(entry)) {
      const failed = segment.filter(item => isFailedReply(list[item]) && !skipped(item)
        && (!entry.retryOf || list[item].runId === entry.retryOf));
      if (failed.length) {
        group ??= { indexes: [], attempts: 0 };
        group.indexes.push(...failed, index);
        group.attempts += 1;
      }
      segment = [];
      return;
    }
    segment.push(index);
  });
  flush();
  return { groups, groupOf };
}

// 그릴 순서(units)에 다시 시도 묶음을 끼웁니다. 묶음에 든 항목은 각자 자리에서 빼고 묶음 자리(anchor)에 한 번만 둡니다.
// 돌려주는 묶음 단위는 { kind: 'retries', key, indexes, attempts, stopped }입니다.
export function withRetryGroups(units, retry) {
  if (!retry?.groups.length) return units;
  const byAnchor = new Map(retry.groups.map(group => [group.anchor, group]));
  const out = [];
  for (const unit of units) {
    if (unit.kind !== 'entry' || !retry.groupOf.has(unit.index)) {
      out.push(unit);
      continue;
    }
    const group = byAnchor.get(unit.index);
    if (group) out.push({ kind: 'retries', key: group.key, indexes: group.indexes, attempts: group.attempts, stopped: group.stopped });
  }
  return out;
}

// 실행 카드를 둘 자리(단위 번호 → 실행 id)입니다. 실행의 마지막 메시지가 든 단위 바로 뒤에 둡니다.
// 이미 다시 시도한 실패로 끝난 실행에는 카드를 두지 않습니다. 함께 접힌 다시 시도 알림만 남긴 실행은 그 알림이 있던 자리에,
// 메시지를 하나도 남기지 못한 마지막 실행은 대화 끝에 둡니다.
export function cardPlaces(entries, units, runIds) {
  const unitOf = new Map();
  units.forEach((unit, number) => { for (const index of unit.indexes || [unit.index]) unitOf.set(index, number); });
  const last = new Map();
  entries.forEach((entry, index) => { if (entry?.runId) last.set(entry.runId, index); });
  const lastBefore = at => entries.slice(0, at).reduce((most, _, index) => Math.max(most, unitOf.get(index) ?? -1), -1);
  const places = new Map();
  for (const runId of runIds) {
    const at = last.get(runId);
    let number = last.has(runId) ? unitOf.get(at) : runId === runIds.at(-1) ? units.length - 1 : -1;
    if (units[number]?.kind === 'retries') number = isRetryNote(entries[at]) ? lastBefore(at) : -1;
    if (number < 0) continue;
    places.set(number, [...(places.get(number) || []), runId]);
  }
  return places;
}

// 접힌 다시 시도 묶음의 문구입니다.
export function retrySummary(group) {
  if (group.blocked) return `이전 시도 ${group.attempts}건 · 보류 내역`;
  return `이전 시도 ${group.attempts}건 ${group.stopped ? '중단' : '실패'}`;
}

// 실패한 응답의 글을 본문(실패 전까지 받은 내용)과 안내(오류·중단 문구)로 나눕니다.
// 서버는 실패하면 받은 내용 뒤에 빈 줄 하나를 두고 오류 문구를 붙이고(받은 내용이 없으면 오류 문구만),
// 사용자가 멈추면 받은 내용 뒤에 '요청을 중단했습니다.'를 붙입니다. 실패가 아니면 글 전체가 본문입니다.
export function splitFailureText(entry) {
  const text = typeof entry?.text === 'string' ? entry.text : '';
  if (!isFailedReply(entry) || !text) return { body: text, notice: '' };
  const cut = text.lastIndexOf('\n\n');
  if (cut === -1) return { body: '', notice: text.trim() };
  return { body: text.slice(0, cut).trimEnd(), notice: text.slice(cut + 2).trim() };
}

// 접힌 줄의 문구입니다. nameOf(author)는 화면 이름을 돌려줍니다. 기본 문구 뒤에 참여자 이름을 덧붙입니다.
export function opinionSummary(group, nameOf = author => author) {
  const parts = [`에이전트 의견 ${group.total}건`];
  if (group.failed) parts.push(`실패 ${group.failed}건`);
  if (group.blocked) parts.push(`보류 ${group.blocked}건`);
  const names = group.authors.map(author => nameOf(author)).filter(Boolean);
  if (names.length) parts.push(names.join(', '));
  return parts.join(' · ');
}

// 접힌 의견 요약 줄에 붙일 참여자별 한 줄 핵심 미리보기입니다. 오류가 아닌 의견만 추출합니다.
export function opinionPreview(entries, group, nameOf = author => author) {
  if (!Array.isArray(entries) || !Array.isArray(group?.indexes)) return '';
  const parts = [];
  for (const index of group.indexes) {
    const entry = entries[index];
    if (!entry || entry.error === true || typeof entry.text !== 'string') continue;
    const rawLine = entry.text
      .split(/\r?\n/u)
      .map(line => line.replace(/^[#>*\-\d.\s`]+/u, '').replace(/[`*_]+/gu, '').replace(/\s+/gu, ' ').trim())
      .find(Boolean);
    if (!rawLine) continue;
    const short = rawLine.length > 44 ? rawLine.slice(0, 43) + '…' : rawLine;
    const label = nameOf(entry.author) || entry.author;
    parts.push(label ? `${label}: ${short}` : short);
  }
  const combined = parts.join(' · ');
  return combined.length > 140 ? combined.slice(0, 139) + '…' : combined;
}

// ---------------------------------------------------------------------------------------------
// 메시지 머리 줄에 도구 이름(Codex 등)과 모델 칩을 보일지 정합니다(4차 A). 화면에 늘 보이는 것은 이름·진행자 표시·시각이고,
// 도구 이름·모델은 그 에이전트의 바로 앞 메시지와 달라졌을 때(그 방에서 처음 나올 때 포함)만 보입니다.
// 숨긴 때에도 app.js가 이름의 title과 화면 읽기 프로그램용 글로 남깁니다.
//
// 판단 규칙(돌려주는 배열의 i번째가 entries[i]의 표시 여부입니다)
//   - 사용자·시스템 메시지는 false입니다.
//   - 그 에이전트가 처음 나오면 true입니다.
//   - 모델이 있는 메시지는 그 에이전트의 앞 메시지들 가운데 마지막으로 알려진 모델 이름(model.id)과 다르면 true입니다.
//     모델 출처(basis: 응답 기록·선택 모델 등)만 다른 것은 바뀐 것으로 보지 않습니다.
//   - 모델이 없는 메시지(실패·예전 기록 등)는 모델을 모르는 것으로 보고, 처음 나올 때만 true입니다. 비교 기준도 바꾸지 않습니다.
//   - grouped(index → 묶음에 든 메시지)는 접을 수 있는 묶음(참여자 의견·이전 시도)에 든 메시지입니다.
//     묶음 밖 메시지는 묶음 안 메시지를 '앞 메시지'로 세지 않습니다(묶음이 접혀 있으면 보이지 않기 때문입니다).
//     묶음 안 메시지는 묶음 안팎의 앞 메시지 모두와 견줍니다.
export function headMeta(entries, { grouped } = {}) {
  const list = Array.isArray(entries) ? entries : [];
  const inGroup = index => Boolean(grouped && (typeof grouped.has === 'function' ? grouped.has(index) : grouped[index]));
  const all = new Map();
  const outside = new Map();
  const note = (seen, author, id) => {
    const last = seen.get(author);
    seen.set(author, { model: id || last?.model || '' });
  };
  return list.map((entry, index) => {
    const author = entry?.author;
    if (!author || author === 'user' || author === 'system') return false;
    const id = typeof entry.model?.id === 'string' ? entry.model.id : '';
    const folded = inGroup(index);
    const last = (folded ? all : outside).get(author);
    const show = !last || Boolean(id && id !== last.model);
    note(all, author, id);
    if (!folded) note(outside, author, id);
    return show;
  });
}
