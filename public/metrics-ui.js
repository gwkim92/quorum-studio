// 진단 화면의 "실행 결과" 구역입니다. GET /api/metrics 결과를 DOM API와 SVG 속성만으로 그립니다(strict CSP).

const svgNs = 'http://www.w3.org/2000/svg';
export const metricsDayOptions = [7, 14, 30];
export const smallSampleRuns = 10;

export const runStatusOrder = ['done', 'partial', 'stopped', 'error'];
export const runStatusLabels = { done: '완료', partial: '일부', stopped: '중단', error: '오류' };

const reasonLabels = {
  permission: '권한 없음', external: '사용자·바깥 조건', tool: '도구 실패', conflict: '변경 충돌', other: '기타', unclassified: '분류 없음',
};
const failureKindLabels = {
  connection: '연결 끊김', timeout: '시간 초과', quota: '사용량 한도', empty: '빈 응답', stopped: '중단',
  session: '세션 오류', approval: '승인 거절', unknown: '원인 불명', unclassified: '분류 없음', none: '오류 메시지 없음',
};
const actionLabels = {
  answer: '답변', ask: '질문', consult: '의견 묻기', discuss: '논의', consensus: '정족수 합의', team: '협업 작업',
  work: '작업', plan: '계획 검토', approve: '계획 실행', resume: '이어서 하기', ship: '배포', 'heal-ci': 'CI 고치기', unknown: '알 수 없음',
};
const agentLabels = { anti: '안티', claude: '클로', codex: '코덱' };
const taskStatusOrder = ['done', 'blocked', 'unverified', 'error', 'stopped'];
const taskStatusLabels = { done: '완료', blocked: '보류', unverified: '확인 필요', error: '오류', stopped: '중단', queued: '대기', running: '진행 중' };

export const reasonLabel = value => reasonLabels[value] || value || '분류 없음';
export const failureKindLabel = value => failureKindLabels[value] || value || '분류 없음';
export const actionLabel = value => actionLabels[value] || value || '알 수 없음';
export const agentLabel = value => agentLabels[value] || value;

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

export function statusCountsText(counts, order = runStatusOrder, labels = runStatusLabels) {
  const keys = [...order, ...Object.keys(counts || {}).filter(key => !order.includes(key))];
  return keys.filter(key => counts?.[key]).map(key => `${labels[key] || key} ${counts[key]}`).join(' · ');
}

// 하루 막대를 아래에서 위로 쌓을 조각입니다. 높이는 가장 많은 날을 기준으로 맞춥니다.
export function dayBarSegments(day, maxRuns, height) {
  if (!day?.runs || !maxRuns) return [];
  let bottom = height;
  const segments = [];
  for (const status of runStatusOrder) {
    const count = day[status] || 0;
    if (!count) continue;
    const size = Math.max(2, (count / maxRuns) * height);
    bottom -= size;
    segments.push({ status, count, y: Math.max(0, bottom), height: size });
  }
  return segments;
}

function svg(tag, attrs = {}) {
  const item = document.createElementNS(svgNs, tag);
  for (const [key, value] of Object.entries(attrs)) item.setAttribute(key, String(value));
  return item;
}

export function createRunMetricsController({ container, api, node }) {
  if (!container) return { refresh: async () => {} };
  let days = 14;
  let requestId = 0;

  const head = node('div', 'storage-summary-head run-metrics-head');
  const title = node('h3', '', '실행 결과');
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
    for (const button of rangeButtons) button.setAttribute('aria-pressed', String(Number(button.dataset.days) === days));
  }

  function showMessage(text, { error = false, retry = false } = {}) {
    const box = node('div', 'run-metrics-message' + (error ? ' is-error' : ''));
    const line = node('p', '', text);
    if (error) line.setAttribute('role', 'alert');
    box.append(line);
    if (retry) {
      const again = node('button', 'secondary', '다시 불러오기');
      again.type = 'button';
      again.onclick = () => refresh();
      box.append(again);
    }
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
    facts.append(node('p', 'run-metrics-sub', `다시 시킨 횟수 ${metrics.retries || 0}회`));
    block.append(rateBox, facts);
    return block;
  }

  function dayChart(metrics) {
    const section = node('section', 'run-metrics-part');
    const heading = node('h4', '', '날짜별 실행');
    heading.id = 'run-metrics-days-title';
    section.setAttribute('aria-labelledby', heading.id);
    const legend = node('ul', 'run-metrics-legend');
    legend.setAttribute('aria-label', '막대 색 설명');
    for (const status of runStatusOrder) {
      const item = node('li', 'run-metrics-legend-item');
      item.append(node('span', `run-metrics-swatch is-${status}`), document.createTextNode(`${runStatusLabels[status]} ${metrics.totals?.[status] || 0}`));
      legend.append(item);
    }
    const daysList = metrics.byDay || [];
    const maxRuns = Math.max(0, ...daysList.map(day => day.runs || 0));
    const height = 96;
    const top = 16;
    const chart = svg('svg', { class: 'run-metrics-chart', width: '100%', height: height + top + 20, role: 'img' });
    chart.setAttribute('aria-label', `날짜별 실행 ${daysList.length}일. 자세한 숫자는 아래 표에 있습니다.`);
    const slot = 100 / Math.max(1, daysList.length);
    const barWidth = slot * 0.64;
    chart.append(svg('line', { class: 'run-metrics-axis', x1: '0%', x2: '100%', y1: top + height + 0.5, y2: top + height + 0.5 }));
    const showCounts = daysList.length <= 14;
    const labelEvery = daysList.length <= 7 ? 1 : daysList.length <= 14 ? 3 : 6;
    daysList.forEach((day, index) => {
      const x = index * slot + (slot - barWidth) / 2;
      const group = svg('g', { class: 'run-metrics-day' });
      const tip = svg('title');
      tip.textContent = `${shortDate(day.date)} · 실행 ${day.runs}건${day.runs ? ' · ' + statusCountsText(day) : ''}`;
      group.append(tip);
      for (const segment of dayBarSegments(day, maxRuns, height)) {
        group.append(svg('rect', {
          class: `run-metrics-bar is-${segment.status}`, x: x + '%', width: barWidth + '%', y: top + segment.y, height: segment.height,
        }));
      }
      if (showCounts && day.runs) {
        const count = svg('text', { class: 'run-metrics-count', x: (index * slot + slot / 2) + '%', y: top + height - (day.runs / maxRuns) * height - 4, 'text-anchor': 'middle' });
        count.textContent = String(day.runs);
        group.append(count);
      }
      const last = index === daysList.length - 1;
      if ((daysList.length - 1 - index) % labelEvery === 0 || last) {
        // 양 끝 날짜는 막대 끝에 맞춰 그래프 밖으로 넘치지 않게 합니다.
        const edge = last ? { x: (x + barWidth) + '%', 'text-anchor': 'end' } : index === 0 ? { x: x + '%', 'text-anchor': 'start' } : { x: (index * slot + slot / 2) + '%', 'text-anchor': 'middle' };
        const label = svg('text', { class: 'run-metrics-date', ...edge, y: top + height + 16 });
        label.textContent = shortDate(day.date);
        group.append(label);
      }
      chart.append(group);
    });

    const details = node('details', 'run-metrics-details');
    details.append(node('summary', '', '날짜별 숫자 보기'));
    const table = node('table', 'run-metrics-table');
    const headRow = node('tr');
    for (const label of ['날짜', '실행', ...runStatusOrder.map(status => runStatusLabels[status])]) headRow.append(node('th', '', label));
    const thead = node('thead');
    thead.append(headRow);
    const tbody = node('tbody');
    for (const day of daysList.toReversed()) {
      const row = node('tr');
      row.append(node('th', '', shortDate(day.date)), node('td', '', String(day.runs)), ...runStatusOrder.map(status => node('td', '', String(day[status] || 0))));
      row.firstChild.setAttribute('scope', 'row');
      tbody.append(row);
    }
    table.append(thead, tbody);
    details.append(table);
    section.append(heading, legend, chart, details);
    return section;
  }

  function tablePart(titleText, columns, rows, emptyText) {
    const section = node('section', 'run-metrics-part');
    section.append(node('h4', '', titleText));
    if (!rows.length) {
      section.append(node('p', 'field-hint', emptyText));
      return section;
    }
    const table = node('table', 'run-metrics-table');
    const headRow = node('tr');
    for (const column of columns) {
      const cell = node('th', column.numeric ? 'is-num' : '', column.label);
      cell.setAttribute('scope', 'col');
      headRow.append(cell);
    }
    const thead = node('thead');
    thead.append(headRow);
    const tbody = node('tbody');
    for (const values of rows) {
      const row = node('tr');
      values.forEach((value, index) => {
        const cell = index === 0 ? node('th', '', '') : node('td', columns[index].numeric ? 'is-num' : '', '');
        if (index === 0) cell.setAttribute('scope', 'row');
        if (value instanceof Node) cell.append(value);
        else cell.textContent = String(value);
        row.append(cell);
      });
      tbody.append(row);
    }
    table.append(thead, tbody);
    section.append(table);
    return section;
  }

  function causeCount(count, total) {
    const wrap = node('span', 'run-metrics-cause-count');
    const bar = node('meter', 'run-metrics-meter');
    bar.min = 0;
    bar.max = Math.max(1, total);
    bar.value = count;
    bar.setAttribute('aria-hidden', 'true');
    wrap.append(node('span', '', String(count)), bar);
    return wrap;
  }

  function render(metrics) {
    if (!metrics?.totals?.runs) {
      showMessage(`최근 ${metrics?.days || days}일 동안 끝난 실행이 없습니다. 작업을 맡기면 여기에 결과가 모입니다.`);
      return;
    }
    const causes = metrics.causes || [];
    const causeTotal = causes.reduce((sum, item) => sum + (item.count || 0), 0);
    const parts = [
      summaryBlock(metrics),
      dayChart(metrics),
      tablePart('끝내지 못한 원인', [{ label: '이유' }, { label: '오류 종류' }, { label: '건수', numeric: true }],
        causes.map(item => [reasonLabel(item.reason), failureKindLabel(item.failureKind), causeCount(item.count, causeTotal)]),
        '이 기간에 끝내지 못한 작업이 없습니다.'),
      tablePart('실행 방식별', [{ label: '방식' }, { label: '완료 / 실행', numeric: true }, { label: '걸린 시간 중앙값', numeric: true }],
        (metrics.byAction || []).map(item => [actionLabel(item.action), `${item.done} / ${item.runs}`, minutesText(item.medianMinutes)]),
        '실행 방식 기록이 없습니다.'),
      tablePart('에이전트별', [{ label: '에이전트' }, { label: '참여', numeric: true }, { label: '작업 상태' }],
        (metrics.byAgent || []).map(item => [agentLabel(item.agent), `${item.runs}건`, statusCountsText(item.tasks, taskStatusOrder, taskStatusLabels) || '맡은 작업 없음']),
        '참여 기록이 없습니다.'),
    ];
    const note = node('p', 'field-hint run-metrics-note', `${shortDate(metrics.from)}~${shortDate(metrics.to)} · 논의만 한 실행과 데모 방은 세지 않습니다.`);
    body.replaceChildren(...parts, note);
  }

  async function refresh() {
    const current = ++requestId;
    syncRange();
    container.setAttribute('aria-busy', 'true');
    if (!body.childElementCount) showMessage('실행 결과를 불러오는 중입니다…');
    try {
      const metrics = await api('/api/metrics?days=' + days);
      if (current !== requestId) return;
      render(metrics);
    } catch {
      if (current !== requestId) return;
      showMessage('실행 결과를 불러오지 못했습니다.', { error: true, retry: true });
    } finally {
      if (current === requestId) container.removeAttribute('aria-busy');
    }
  }

  syncRange();
  return { refresh, get days() { return days; } };
}
