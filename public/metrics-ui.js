// 데이터 백업 창의 "실행 결과" 탭입니다. GET /api/metrics 결과를 DOM API와 SVG 속성만으로 그립니다(strict CSP).
import { stateInfo } from './run-state.js';
import { agentName, countedStates } from './ui-format.js';

const svgNs = 'http://www.w3.org/2000/svg';
export const metricsDayOptions = [7, 14, 30];
export const smallSampleRuns = 10;

export const runStatusOrder = ['done', 'partial', 'stopped', 'error'];
export const runStatusLabels = { done: stateInfo('done').word, partial: '확인 필요', stopped: stateInfo('stopped').word, error: stateInfo('failed').word };
// 무늬가 있는 상태입니다. 색을 구분하기 어려워도 막대와 범례에서 같은 무늬로 알아볼 수 있게 합니다.
const patternedStatuses = { partial: 'run-metrics-pattern-partial', stopped: 'run-metrics-pattern-stopped', error: 'run-metrics-pattern-error' };

const sharedLabels = { permission: '권한 없음', external: '사용자·바깥 조건', conflict: '변경 충돌', project: '프로젝트 준비 안 됨' };
const reasonLabels = {
  ...sharedLabels, tool: '도구 실패', dependency: '앞 작업이 끝나지 않음', other: '기타', unclassified: '이유 기록 없음',
};
const failureKindLabels = {
  ...sharedLabels, connection: '연결 끊김', timeout: '시간 초과', quota: '사용 한도', empty: '빈 응답', stopped: '중단', blocked: '보류', input: '요청 내용',
  plan: '계획 오류', review: '검토 중단', session: '세션 오류', approval: '승인 거절', unknown: '분류 안 됨', unclassified: '종류 기록 없음', none: '오류 메시지 없음',
};
const actionLabels = {
  answer: '답변', ask: '질문', consult: '의견 묻기', discuss: '논의', consensus: '정족수 합의', team: '협업 작업',
  work: '작업', plan: '계획 검토', approve: '계획 실행', resume: '이어서 하기', ship: '배포', 'heal-ci': 'CI 고치기', unknown: '알 수 없음',
};
export const taskStatusOrder = ['done', 'blocked', 'unverified', 'error', 'stopped'];
export const taskStatusLabels = countedStates;

// 앱 서버가 새로 보내는 값은 내부 이름을 그대로 보이지 않고 '기타' 쪽으로 모읍니다.
const kindAliases = { usage_limit: 'quota' };
const knownReason = value => (Object.hasOwn(reasonLabels, value || 'unclassified') ? value || 'unclassified' : 'other');
function knownKind(value) {
  const kind = kindAliases[value] || value || 'unclassified';
  return Object.hasOwn(failureKindLabels, kind) ? kind : 'unknown';
}
export const reasonLabel = value => reasonLabels[knownReason(value)];
export const failureKindLabel = value => failureKindLabels[knownKind(value)];
export const actionLabel = value => actionLabels[value] || actionLabels.unknown;
export const agentLabel = agentName;

export function percentText(rate) {
  if (typeof rate !== 'number' || !Number.isFinite(rate)) return '—';
  return Math.round(rate * 100) + '%';
}

export function minutesText(value) {
  if (typeof value !== 'number' || !Number.isFinite(value)) return '—';
  if (value < 1) return '1분 미만';
  if (value >= 60) {
    const hours = Math.floor(value / 60);
    const rest = Math.round(value - hours * 60);
    return rest ? `${hours}시간 ${rest}분` : `${hours}시간`;
  }
  return (Math.round(value * 10) / 10) + '분';
}

export function shortDate(key) {
  const match = /^\d{4}-(\d\d)-(\d\d)$/u.exec(key || '');
  return match ? `${Number(match[1])}/${Number(match[2])}` : key || '';
}

// 큰 숫자 옆에 붙일 문장과 표본 경고입니다.
export function completionSummary(metrics) {
  const totals = metrics?.totals || {};
  const runs = totals.runs || 0;
  const done = totals.done || 0;
  return {
    rate: percentText(runs ? done / runs : null),
    detail: `실행 ${runs}건 중 ${done}건 완료`,
    smallSample: runs > 0 && runs < smallSampleRuns,
    sample: `표본 ${runs}건`,
  };
}

// 보류되거나 고칠 것이 남아 끝나지 않은 실행을 앱 서버에 따라 partial이나 blocked로 셉니다. 화면에서는 한 칸입니다.
export function withHeldRuns(metrics) {
  const merge = counts => ({ ...counts, partial: (counts.partial || 0) + (counts.blocked || 0) });
  return { ...metrics, totals: merge(metrics?.totals || {}), byDay: (metrics?.byDay || []).map(merge) };
}

export function statusCountsText(counts, order = runStatusOrder, labels = runStatusLabels) {
  const keys = [...order, ...Object.keys(labels).filter(key => !order.includes(key))];
  // 이름과 숫자 사이는 줄이 바뀌지 않는 공백으로 이어, 좁은 화면에서 숫자만 다음 줄로 떨어지지 않게 합니다.
  return keys.filter(key => counts?.[key]).map(key => `${labels[key]}\u00a0${counts[key]}`).join(' · ');
}

// 에이전트가 맡은 작업의 결과를 "8건 (완료 6 · 오류 2)"처럼 합과 함께 적습니다.
// 맡은 작업 칸은 건수 한 줄과 상태별 내역 한 줄로 나눠, 옆 칸의 실행 수와 붙어 읽히지 않게 합니다.
export function agentTasksParts(tasks) {
  const total = Object.values(tasks || {}).reduce((sum, count) => sum + (Number(count) || 0), 0);
  if (!total) return { total: '맡은 작업 없음', detail: '' };
  return { total: `작업 ${total}건`, detail: statusCountsText(tasks, taskStatusOrder, taskStatusLabels) };
}

// 세로 눈금의 위 끝입니다. 가운데 눈금이 정수가 되도록 짝수로 올립니다.
// 세로축 최댓값입니다. 가장 높은 막대 위에 숫자가 들어갈 만큼(약 1.2배) 여유를 두고, 중간 눈금이 정수가 되게 짝수로 올립니다.
export function chartScaleMax(maxRuns) {
  if (!maxRuns || maxRuns <= 1) return 2;
  const room = Math.ceil(maxRuns * 1.2);
  return room % 2 ? room + 1 : room;
}

// 하루 막대를 아래에서 위로 쌓을 조각입니다. 조각 사이에 gap만큼 틈을 둡니다.
export function dayBarSegments(day, scaleMax, height, gap = 0) {
  if (!day?.runs || !scaleMax) return [];
  let bottom = height;
  const segments = [];
  for (const status of runStatusOrder) {
    const count = day[status] || 0;
    if (!count) continue;
    const full = (count / scaleMax) * height;
    const size = Math.max(2, full - (segments.length ? gap : 0));
    bottom -= full;
    segments.push({ status, count, y: Math.max(0, bottom), height: size });
  }
  return segments;
}

// 원인 표 위의 한 줄 안내입니다. 이유가 모두 남았으면 적지 않습니다.
export function causesNote(rows) {
  const missingReason = rows.unclassified.reduce((sum, item) => sum + item.count, 0) + rows.missing;
  if (!rows.total || !missingReason) return '';
  if (missingReason === rows.total) return `${rows.total}건 모두 이유가 남지 않아 오류 종류로만 나눕니다.`;
  return `${rows.total}건 중 ${missingReason}건은 이유가 남지 않았습니다.`;
}

// 원인 표의 행 순서입니다. 이유가 기록된 것을 먼저, 이유가 없는 옛 기록은 아래에 묶고, 이유도 종류도 없는 건은 맨 끝 한 줄로 둡니다.
export function causeRows(causes) {
  const merged = new Map();
  for (const item of Array.isArray(causes) ? causes : []) {
    if (!(item?.count > 0)) continue;
    const [reason, failureKind] = [knownReason(item.reason), knownKind(item.failureKind)];
    const count = (merged.get(reason + ' ' + failureKind)?.count || 0) + item.count;
    merged.set(reason + ' ' + failureKind, { reason, failureKind, count });
  }
  const list = [...merged.values()];
  const byCount = (a, b) => b.count - a.count;
  const classified = list.filter(item => item.reason !== 'unclassified').toSorted(byCount);
  const unclassified = list.filter(item => item.reason === 'unclassified' && item.failureKind !== 'unclassified').toSorted(byCount);
  const missing = list.filter(item => item.reason === 'unclassified' && item.failureKind === 'unclassified')
    .reduce((sum, item) => sum + item.count, 0);
  return {
    classified,
    unclassified,
    missing,
    total: list.reduce((sum, item) => sum + item.count, 0),
    max: Math.max(0, ...list.map(item => item.count), missing),
  };
}

// 불러오기 실패의 원인 한 줄입니다. 확인된 사실만 적습니다.
export function loadFailureCause(error) {
  if (error?.localAuthRequired) return '이 창이 Quorum에 연결되지 않았습니다. 연결한 뒤 다시 불러오세요.';
  if (typeof error?.status === 'number' && error.status >= 500) return `서버가 오류로 응답했습니다 (${error.status}).`;
  if (typeof error?.status === 'number') return `서버가 요청을 받지 않았습니다 (${error.status}).`;
  return '앱 서버에 연결하지 못했습니다. 앱이 켜져 있는지 확인하세요.';
}

function svg(tag, attrs = {}) {
  const item = document.createElementNS(svgNs, tag);
  for (const [key, value] of Object.entries(attrs)) item.setAttribute(key, String(value));
  return item;
}

function patternDefs() {
  const defs = svg('defs');
  const stopped = svg('pattern', { id: patternedStatuses.stopped, width: 6, height: 6, patternUnits: 'userSpaceOnUse' });
  stopped.append(svg('rect', { class: 'run-metrics-pattern-bg is-stopped', width: 6, height: 6 }), svg('circle', { class: 'run-metrics-pattern-mark', cx: 3, cy: 3, r: 1.2 }));
  const error = svg('pattern', { id: patternedStatuses.error, width: 6, height: 6, patternUnits: 'userSpaceOnUse', patternTransform: 'rotate(45)' });
  error.append(svg('rect', { class: 'run-metrics-pattern-bg is-error', width: 6, height: 6 }), svg('rect', { class: 'run-metrics-pattern-mark', width: 2, height: 6 }));
  // 확인 필요는 가로줄로 그려, 완료(민무늬)·중단(점)·실패(빗금)와 색 없이도 갈리게 합니다.
  const partial = svg('pattern', { id: patternedStatuses.partial, width: 6, height: 4, patternUnits: 'userSpaceOnUse' });
  partial.append(svg('rect', { class: 'run-metrics-pattern-bg is-partial', width: 6, height: 4 }), svg('rect', { class: 'run-metrics-pattern-mark', y: 1.4, width: 6, height: 1.2 }));
  defs.append(partial, stopped, error);
  return defs;
}

function swatch(status) {
  const icon = svg('svg', { class: 'run-metrics-swatch', width: 12, height: 12, viewBox: '0 0 12 12', 'aria-hidden': 'true', focusable: 'false' });
  icon.append(svg('rect', { class: `run-metrics-bar is-${status}`, width: 12, height: 12, rx: 2 }));
  return icon;
}

function warningIcon() {
  const icon = svg('svg', { class: 'run-metrics-warning-icon', width: 18, height: 18, viewBox: '0 0 16 16', fill: 'none', 'aria-hidden': 'true', focusable: 'false' });
  icon.append(
    svg('path', { d: 'M8 1.75 15 14.25H1L8 1.75Z', 'stroke-linejoin': 'round' }),
    svg('path', { d: 'M8 6v3.75', 'stroke-linecap': 'round' }),
    svg('circle', { cx: 8, cy: 12, r: 0.6 }),
  );
  return icon;
}

export function createRunMetricsController({ container, api, node }) {
  if (!container) return { refresh: async () => {} };
  let days = 14;
  let requestId = 0;

  const head = node('div', 'run-metrics-head');
  const title = node('h3', '', '');
  title.id = 'run-metrics-title';
  const range = node('div', 'run-metrics-range');
  range.setAttribute('role', 'group');
  range.setAttribute('aria-label', '기간');
  const rangeButtons = metricsDayOptions.map(option => {
    const button = node('button', 'run-metrics-range-btn', `${option}일`);
    button.type = 'button';
    button.dataset.days = String(option);
    button.onclick = () => {
      if (days === option) return;
      days = option;
      refresh();
    };
    return button;
  });
  range.append(...rangeButtons);
  head.append(title, range);
  const body = node('div', 'run-metrics-body');
  body.setAttribute('aria-live', 'polite');
  container.setAttribute('aria-labelledby', title.id);
  container.replaceChildren(head, body);

  function syncRange() {
    title.textContent = `최근 ${days}일`;
    for (const button of rangeButtons) button.setAttribute('aria-pressed', String(Number(button.dataset.days) === days));
  }

  function showMessage(text) {
    const box = node('div', 'run-metrics-message');
    box.append(node('p', '', text));
    body.replaceChildren(box);
  }

  function showFailure(error) {
    const box = node('div', 'run-metrics-failure');
    box.setAttribute('role', 'alert');
    const text = node('div', 'run-metrics-failure-text');
    text.append(node('p', 'run-metrics-failure-title', '실행 결과를 불러오지 못했습니다.'), node('p', 'run-metrics-failure-cause', loadFailureCause(error)));
    const again = node('button', 'secondary', '다시 불러오기');
    again.type = 'button';
    again.onclick = () => refresh();
    text.append(again);
    box.append(warningIcon(), text);
    body.replaceChildren(box);
  }

  function summaryBlock(metrics) {
    const summary = completionSummary(metrics);
    const block = node('div', 'run-metrics-summary');
    const rateBox = node('div', 'run-metrics-rate');
    rateBox.append(node('span', 'run-metrics-rate-value', summary.rate), node('span', 'run-metrics-rate-label', '완료율'));
    const facts = node('div', 'run-metrics-facts');
    facts.append(node('p', 'run-metrics-detail', summary.detail));
    if (summary.smallSample) {
      facts.append(node('p', 'run-metrics-sample', `${summary.sample}이라 수치가 크게 흔들릴 수 있습니다.`));
    }
    facts.append(node('p', 'run-metrics-sub', `끝내지 못한 뒤 다시 시킨 횟수 ${metrics.retries || 0}회`));
    block.append(rateBox, facts);
    return block;
  }

  function dayChart(metrics) {
    const section = node('section', 'run-metrics-part');
    const heading = node('h4', '', '날짜별 실행');
    heading.id = 'run-metrics-days-title';
    section.setAttribute('aria-labelledby', heading.id);
    const legend = node('ul', 'run-metrics-legend');
    legend.setAttribute('aria-label', '막대 설명');
    for (const status of runStatusOrder) {
      const item = node('li', 'run-metrics-legend-item');
      item.append(swatch(status), document.createTextNode(`${runStatusLabels[status]} ${metrics.totals?.[status] || 0}`));
      legend.append(item);
    }
    const daysList = metrics.byDay || [];
    const scaleMax = chartScaleMax(Math.max(0, ...daysList.map(day => day.runs || 0)));
    // 넓은 화면에서는 그래프를 키워 1건짜리 조각의 무늬도 보이게 합니다. 기준 폭은 styles.css의 620px과 같습니다.
    const tall = globalThis.matchMedia?.('(min-width: 621px)')?.matches ?? false;
    const height = tall ? 150 : 96;
    const top = 16;
    const gap = 1.5;

    const plot = node('div', 'run-metrics-plot' + (tall ? ' is-tall' : ''));
    const axis = node('div', 'run-metrics-y-axis');
    axis.setAttribute('aria-hidden', 'true');
    axis.append(node('span', 'run-metrics-tick is-max', String(scaleMax)), node('span', 'run-metrics-tick is-mid', String(scaleMax / 2)), node('span', 'run-metrics-tick is-zero', '0'));
    const chart = svg('svg', { class: 'run-metrics-chart', width: '100%', height: height + top + 20, role: 'img' });
    chart.setAttribute('aria-label', `날짜별 실행 ${daysList.length}일. 자세한 숫자는 아래 표에 있습니다.`);
    chart.append(patternDefs());
    for (const [index, y] of [top, top + height / 2].entries()) {
      chart.append(svg('line', { class: 'run-metrics-grid' + (index ? ' is-mid' : ''), x1: '0%', x2: '100%', y1: y + 0.5, y2: y + 0.5 }));
    }
    chart.append(svg('line', { class: 'run-metrics-axis', x1: '0%', x2: '100%', y1: top + height + 0.5, y2: top + height + 0.5 }));
    const slot = 100 / Math.max(1, daysList.length);
    const barWidth = slot * 0.64;
    const showCounts = daysList.length <= 14;
    const labelEvery = daysList.length <= 7 ? 1 : daysList.length <= 14 ? 3 : 6;
    const lastIndex = daysList.length - 1;
    // 첫날과 마지막 날은 늘 적고, 그 사이는 첫날부터 일정 간격으로 적되 마지막 날과 너무 가까운 것은 뺍니다.
    const showDate = index => index === 0 || index === lastIndex || (index % labelEvery === 0 && lastIndex - index >= labelEvery * 0.6);
    daysList.forEach((day, index) => {
      const x = index * slot + (slot - barWidth) / 2;
      const group = svg('g', { class: 'run-metrics-day' });
      const tip = svg('title');
      tip.textContent = `${shortDate(day.date)} · 실행 ${day.runs}건${day.runs ? ' · ' + statusCountsText(day) : ''}`;
      group.append(tip);
      if (!day.runs) {
        // 실행이 없는 날도 자리가 비어 보이지 않도록 바닥에 짧은 표시를 둡니다.
        group.append(svg('rect', { class: 'run-metrics-empty-day', x: x + '%', width: barWidth + '%', y: top + height - 2, height: 2 }));
      }
      for (const segment of dayBarSegments(day, scaleMax, height, gap)) {
        group.append(svg('rect', {
          class: `run-metrics-bar is-${segment.status}`, x: x + '%', width: barWidth + '%', y: top + segment.y, height: segment.height,
        }));
      }
      if (showCounts && day.runs) {
        const count = svg('text', { class: 'run-metrics-count', x: (index * slot + slot / 2) + '%', y: top + height - (day.runs / scaleMax) * height - 4, 'text-anchor': 'middle' });
        count.textContent = String(day.runs);
        group.append(count);
      }
      const last = index === lastIndex;
      if (showDate(index)) {
        // 양 끝 날짜는 막대 끝에 맞춰 그래프 밖으로 넘치지 않게 합니다.
        const edge = last ? { x: (x + barWidth) + '%', 'text-anchor': 'end' } : index === 0 ? { x: x + '%', 'text-anchor': 'start' } : { x: (index * slot + slot / 2) + '%', 'text-anchor': 'middle' };
        const label = svg('text', { class: 'run-metrics-date', ...edge, y: top + height + 16 });
        label.textContent = shortDate(day.date);
        group.append(label);
      }
      chart.append(group);
    });
    plot.append(axis, chart);

    const details = node('details', 'run-metrics-details');
    details.append(node('summary', '', '날짜별 숫자 보기'));
    const table = node('table', 'run-metrics-table');
    const headRow = node('tr');
    for (const label of ['날짜', '실행', ...runStatusOrder.map(status => runStatusLabels[status])]) {
      const cell = node('th', label === '날짜' ? '' : 'is-num', label);
      cell.setAttribute('scope', 'col');
      headRow.append(cell);
    }
    const thead = node('thead');
    thead.append(headRow);
    const tbody = node('tbody');
    for (const day of daysList.toReversed()) {
      const row = node('tr');
      const date = node('th', '', shortDate(day.date));
      date.setAttribute('scope', 'row');
      row.append(date, node('td', 'is-num', String(day.runs)), ...runStatusOrder.map(status => node('td', 'is-num', String(day[status] || 0))));
      tbody.append(row);
    }
    table.append(thead, tbody);
    details.append(table);
    section.append(heading, legend, plot, details);
    return section;
  }

  function tableSection(titleText, notes = []) {
    const section = node('section', 'run-metrics-part');
    section.append(node('h4', '', titleText));
    for (const text of notes) if (text) section.append(node('p', 'run-metrics-part-note', text));
    return section;
  }

  function table(columns, rows) {
    const element = node('table', 'run-metrics-table');
    const headRow = node('tr');
    for (const column of columns) {
      const cell = node('th', column.numeric ? 'is-num' : '', column.label);
      cell.setAttribute('scope', 'col');
      headRow.append(cell);
    }
    const thead = node('thead');
    thead.append(headRow);
    const tbody = node('tbody');
    for (const row of rows) tbody.append(row);
    element.append(thead, tbody);
    return element;
  }

  function row(cells, className = '', { header = true } = {}) {
    const element = node('tr', className);
    cells.forEach((cell, index) => {
      const isHeader = header && index === 0;
      const item = node(isHeader ? 'th' : 'td', [cell.numeric ? 'is-num' : '', cell.muted ? 'is-muted' : ''].filter(Boolean).join(' '), '');
      if (isHeader) item.setAttribute('scope', 'row');
      if (cell.colSpan) item.colSpan = cell.colSpan;
      if (cell.rowSpan) item.rowSpan = cell.rowSpan;
      if (cell.content instanceof Node) item.append(cell.content);
      else item.textContent = String(cell.content ?? '');
      element.append(item);
    });
    return element;
  }

  function causeCount(count, max) {
    const wrap = node('span', 'run-metrics-cause-count');
    const bar = node('meter', 'run-metrics-meter');
    bar.min = 0;
    bar.max = Math.max(1, max);
    bar.value = count;
    bar.setAttribute('aria-hidden', 'true');
    wrap.append(node('span', '', String(count)), bar);
    return wrap;
  }

  // 칸 이름 아래에 12px 보조 글을 붙입니다.
  function labelWithSub(label, sub) {
    const wrap = node('span', 'run-metrics-cell-label');
    wrap.append(node('span', '', label), node('span', 'run-metrics-cell-sub', sub));
    return wrap;
  }

  // 오류 종류 칸입니다. 이유가 남은 행의 "오류 메시지 없음"만 반복을 줄이려고 "—"로 보이고(화면 읽기에는 뜻을 그대로 읽힘), 이유 없는 묶음에서는 글로 적어 "기록 없음" 행과 헷갈리지 않게 합니다.
  function kindCell(kind, { dash }) {
    if (kind === 'none' && dash) {
      const wrap = node('span', '');
      const mark = node('span', '', '—');
      mark.setAttribute('aria-hidden', 'true');
      wrap.append(mark, node('span', 'sr-only', failureKindLabel('none')));
      return { content: wrap, muted: true };
    }
    if (kind === 'unknown') return { content: labelWithSub(failureKindLabel(kind), '알려진 종류 밖의 오류') };
    return { content: failureKindLabel(kind), muted: kind === 'none' };
  }

  function causesPart(metrics) {
    const rows = causeRows(metrics.causes);
    const note = causesNote(rows);
    const section = tableSection('끝내지 못한 원인', note ? [note] : []);
    if (!rows.total) {
      section.append(node('p', 'field-hint', '이 기간에 끝내지 못한 작업이 없습니다.'));
      return section;
    }
    const missingRow = withReason => row([
      { content: labelWithSub('기록 없음', withReason ? '오류는 났지만 이유도 종류도 남지 않았습니다' : '오류는 났지만 종류가 남지 않았습니다'), colSpan: withReason ? 2 : 1 },
      { content: causeCount(rows.missing, rows.max), numeric: true },
    ], 'is-missing');
    // 이유가 하나도 남지 않았으면 같은 말만 되풀이되는 "막힌 이유" 열을 빼고 오류 종류로만 나눕니다.
    if (!rows.classified.length) {
      const tableRows = rows.unclassified.map(item => row([kindCell(item.failureKind, { dash: false }), { content: causeCount(item.count, rows.max), numeric: true }]));
      if (rows.missing) tableRows.push(missingRow(false));
      const kindsTable = table([{ label: '오류 종류' }, { label: '작업 수', numeric: true }], tableRows);
      kindsTable.classList.add('is-causes', 'is-kinds-only');
      section.append(kindsTable);
      return section;
    }
    const tableRows = rows.classified.map(item => row([
      { content: reasonLabel(item.reason) }, kindCell(item.failureKind, { dash: true }), { content: causeCount(item.count, rows.max), numeric: true },
    ]));
    rows.unclassified.forEach((item, index) => {
      const cells = [kindCell(item.failureKind, { dash: false }), { content: causeCount(item.count, rows.max), numeric: true }];
      if (index === 0) cells.unshift({ content: reasonLabel('unclassified'), rowSpan: rows.unclassified.length });
      // 묶인 행의 첫 칸은 위 행의 rowspan이 차지하므로, 둘째 행부터는 머리 칸 없이 그립니다.
      tableRows.push(row(cells, 'is-unclassified' + (index === 0 ? ' is-group-start' : ''), { header: index === 0 }));
    });
    if (rows.missing) tableRows.push(missingRow(true));
    const causesTable = table([{ label: '막힌 이유' }, { label: '오류 종류' }, { label: '작업 수', numeric: true }], tableRows);
    causesTable.classList.add('is-causes');
    section.append(causesTable);
    return section;
  }

  function actionPart(metrics) {
    const list = metrics.byAction || [];
    const section = tableSection('실행 방식별');
    if (!list.length) {
      section.append(node('p', 'field-hint', '실행 방식 기록이 없습니다.'));
      return section;
    }
    section.append(table([{ label: '방식' }, { label: '완료 / 실행', numeric: true }, { label: '걸린 시간 중앙값', numeric: true }],
      list.map(item => row([{ content: actionLabel(item.action) }, { content: `${item.done} / ${item.runs}`, numeric: true }, { content: minutesText(item.medianMinutes), numeric: true }]))));
    return section;
  }

  function tasksCell(tasks) {
    const parts = agentTasksParts(tasks);
    const wrap = node('span', 'run-metrics-tasks');
    wrap.append(node('span', 'run-metrics-tasks-total', parts.total));
    if (parts.detail) wrap.append(node('span', 'run-metrics-tasks-detail', parts.detail));
    return wrap;
  }

  function agentPart(metrics) {
    const list = metrics.byAgent || [];
    const section = tableSection('에이전트별', list.length
      ? ['보류된 작업이 있어 끝내지 못한 실행은 확인 필요로 셉니다. 참여한 실행은 응답한 실행 수이고, 맡은 작업은 답변·논의만 한 실행을 뺀 수입니다.']
      : []);
    if (!list.length) {
      section.append(node('p', 'field-hint', '참여 기록이 없습니다.'));
      return section;
    }
    section.append(table([{ label: '에이전트' }, { label: '참여한 실행', numeric: true }, { label: '맡은 작업' }],
      list.map(item => row([{ content: agentLabel(item.agent) }, { content: `${item.runs}건`, numeric: true }, { content: tasksCell(item.tasks) }]))));
    return section;
  }

  function render(metrics) {
    if (!metrics?.totals?.runs) {
      showMessage(`최근 ${metrics?.days || days}일 동안 끝난 실행이 없습니다. 작업을 맡기면 여기에 결과가 모입니다.`);
      return;
    }
    const note = node('p', 'field-hint run-metrics-note', `${shortDate(metrics.from)}~${shortDate(metrics.to)} · 논의만 한 실행과 데모 세션은 세지 않습니다.`);
    body.replaceChildren(summaryBlock(metrics), dayChart(metrics), causesPart(metrics), actionPart(metrics), agentPart(metrics), note);
  }

  async function refresh() {
    const current = ++requestId;
    syncRange();
    container.setAttribute('aria-busy', 'true');
    if (!body.childElementCount) showMessage('실행 결과를 불러오는 중입니다…');
    try {
      const metrics = withHeldRuns(await api('/api/metrics?days=' + days));
      if (current !== requestId) return;
      render(metrics);
    } catch (error) {
      if (current !== requestId) return;
      showFailure(error);
    } finally {
      if (current === requestId) container.removeAttribute('aria-busy');
    }
  }

  syncRange();
  return { refresh, get days() { return days; } };
}
