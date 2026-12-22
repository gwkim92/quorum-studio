// UI Stacks (MIT) 기반 재사용 UI 프리미티브 모음입니다.
// Strict CSP 준수: DOM createElement / createElementNS만 사용하며 인라인 CSS 접근을 하지 않습니다.

import { elapsedLabel } from './ui-format.js';
import { RUN_STATES, stateInfo } from './run-state.js';

const SVG_NS = 'http://www.w3.org/2000/svg';

function svgEl(tag, attrs = {}) {
  const el = document.createElementNS(SVG_NS, tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v !== undefined && v !== null) el.setAttribute(k, String(v));
  }
  return el;
}

export function normalizeStatusKind(status) {
  const s = String(status || '').toLowerCase();
  if (['done', 'ok', 'completed', 'complete'].includes(s)) return 'done';
  if (['running', 'active', 'in_progress', 'stopping'].includes(s)) return 'running';
  if (['failed', 'error'].includes(s)) return 'failed';
  if (s === 'approval') return 'approval';
  if (['review', 'blocked', 'reply', 'plan', 'partial', 'unverified'].includes(s)) return 'review';
  if (['stopped', 'cancelled', 'canceled'].includes(s)) return 'stopped';
  return 'queued';
}

const ring = attrs => svgEl('circle', { cx: 8, cy: 8, r: 6.25, ...attrs });
const stroke = d => svgEl('path', { d });
const dot = cy => svgEl('circle', { cx: 8, cy, r: 0.65, fill: 'currentColor', stroke: 'none' });
// 색을 구분하지 못해도 알아볼 수 있게 상태마다 모양이 다릅니다.
const stateShapes = {
  done: () => [ring(), stroke('M5.25 8.2 7.1 10.05 10.9 6.25')],
  unverified: () => [ring({ 'stroke-dasharray': '2.4 2.2' }), stroke('M5.25 8.2 7.1 10.05 10.9 6.25')],
  running: () => [svgEl('circle', { cx: 8, cy: 8, r: 6, class: 'us-spinner-track' }), svgEl('path', { d: 'M8 2a6 6 0 0 1 6 6', class: 'us-spinner-arc' })],
  failed: () => [ring(), stroke('M5.75 5.75 10.25 10.25M10.25 5.75 5.75 10.25')],
  approval: () => [stroke('M8 2.25 13.75 12.75H2.25L8 2.25Z'), stroke('M8 6.25v3'), dot(11)],
  reply: () => [ring(), stroke('M6.3 6.6a1.75 1.75 0 1 1 2.5 1.6c-.5.25-.8.55-.8 1.1'), dot(11.2)],
  review: () => [ring(), stroke('M8 4.9v3.5'), dot(10.9)],
  blocked: () => [ring(), stroke('M6.5 6v4M9.5 6v4')],
  stopped: () => [ring(), svgEl('rect', { x: 5.75, y: 5.75, width: 4.5, height: 4.5, rx: 0.75, fill: 'currentColor', stroke: 'none' })],
  queued: () => [ring({ r: 5.75, 'stroke-dasharray': '2.4 2.2' })],
  idle: () => [],
};

// status는 run-state.js의 상태 이름입니다. 작업 기록에만 있는 예전 값은 가까운 상태로 읽습니다.
export function createStatusIcon(status, size = 14) {
  const info = Object.hasOwn(RUN_STATES, status || '') ? RUN_STATES[status] : null;
  const kind = info ? info.icon : normalizeStatusKind(status);
  const wrap = document.createElement('span');
  wrap.className = `us-status-icon is-${kind}`;
  wrap.dataset.icon = kind;
  if (info) wrap.dataset.tone = info.tone;
  wrap.setAttribute('aria-hidden', 'true');
  const svg = svgEl('svg', {
    viewBox: '0 0 16 16', width: size, height: size, fill: 'none', stroke: 'currentColor',
    'stroke-width': '1.6', 'stroke-linecap': 'round', 'stroke-linejoin': 'round', 'aria-hidden': 'true',
  });
  svg.append(...stateShapes[kind]());
  wrap.append(svg);
  return wrap;
}

// 상태 하나를 어디서나 같은 그림·말·색으로 그립니다. text는 상태에 덧붙일 것이 있을 때의 글이고,
// quiet이면 옆의 글이 같은 말을 하므로 그림만 보이고 말은 화면 읽기 프로그램에만 남깁니다.
export function createStateMark(key, { size = 14, text = '', quiet = false } = {}) {
  const info = stateInfo(key);
  const mark = document.createElement('span');
  mark.className = 'state-mark';
  mark.dataset.state = key;
  mark.dataset.tone = info.tone;
  const word = document.createElement('span');
  word.className = 'state-word' + (quiet ? ' sr-only' : '');
  word.textContent = text || info.word;
  mark.append(createStatusIcon(key, size), word);
  return mark;
}

// 목록 한 줄의 오른쪽 끝에 붙는 상태 말입니다. 그림은 줄 앞에 이미 있습니다.
export function createStatePill(key) {
  const info = stateInfo(key);
  const pill = document.createElement('span');
  pill.className = 'state-pill';
  pill.dataset.tone = info.tone;
  pill.textContent = info.word;
  return pill;
}

const STAGE_DEFS = [
  { id: 'decide', label: '판단' },
  { id: 'implement', label: '구현' },
  { id: 'verify', label: '검증' },
  { id: 'review', label: '교차 리뷰' },
  { id: 'summary', label: '요약' },
];

export function deriveGenerationStages({ run, tasks = [], active = false } = {}) {
  const status = String(run?.status || '').toLowerCase();
  const stageText = String(run?.stage || '').toLowerCase();
  const phase = String(run?.phase || '').toLowerCase();
  const combined = `${phase} ${stageText}`;
  const isError = status === 'error';
  const isAllDone = status === 'done';

  let activeIndex = 0;
  if (isAllDone) {
    activeIndex = 4;
  } else if (/요약|정리|완료|합의|synth|summar/iu.test(combined)) {
    activeIndex = 4;
  } else if (/리뷰|비평|교차|검토|review|consensus|critique/iu.test(combined)) {
    activeIndex = 3;
  } else if (/검증|테스트|진단|verify|test|lint|check/iu.test(combined)) {
    activeIndex = 2;
  } else if (
    /구현|작업|실행|작성|나눠|논의|수정|work|exec|discuss|team|implement/iu.test(combined)
    || tasks.some(t => ['running', 'done', 'error', 'blocked', 'unverified'].includes(t?.status))
  ) {
    const taskList = Array.isArray(tasks) ? tasks : [];
    const allTasksSettled = taskList.length > 0 && taskList.every(t => !['queued', 'running'].includes(t?.status));
    activeIndex = allTasksSettled ? 2 : 1;
  } else if (!run && active) {
    activeIndex = 0;
  }

  return STAGE_DEFS.map((def, idx) => {
    let state = 'pending';
    if (isAllDone || idx < activeIndex) state = 'done';
    else if (idx === activeIndex) state = status === 'blocked' ? 'blocked' : isError ? 'failed' : (active || run ? 'active' : 'pending');
    return { id: def.id, label: def.label, state };
  });
}

export function renderGenerationRail(container, state = {}) {
  if (!container) return;
  const stages = deriveGenerationStages(state);
  const sig = stages.map(s => `${s.id}:${s.state}`).join('|');
  if (container.dataset.signature === sig) return;
  container.dataset.signature = sig;

  const list = document.createElement('ol');
  list.className = 'us-gen-rail';
  list.setAttribute('aria-label', '진행 단계');

  stages.forEach((step, idx) => {
    const li = document.createElement('li');
    li.className = `us-gen-step is-${step.state}`;
    if (step.state === 'active') li.setAttribute('aria-current', 'step');

    const nodeWrap = document.createElement('span');
    nodeWrap.className = 'us-gen-node';
    nodeWrap.setAttribute('aria-hidden', 'true');
    if (step.state === 'done') {
      const check = svgEl('svg', { viewBox: '0 0 12 12', width: 10, height: 10, fill: 'none', stroke: 'currentColor', 'stroke-width': '2', 'stroke-linecap': 'round', 'stroke-linejoin': 'round' });
      check.append(svgEl('path', { d: 'M2.5 6.2 5 8.7 9.5 3.6' }));
      nodeWrap.append(check);
    } else if (step.state === 'failed') {
      const cross = svgEl('svg', { viewBox: '0 0 12 12', width: 10, height: 10, fill: 'none', stroke: 'currentColor', 'stroke-width': '2', 'stroke-linecap': 'round' });
      cross.append(svgEl('path', { d: 'M3.2 3.2 8.8 8.8M8.8 3.2 3.2 8.8' }));
      nodeWrap.append(cross);
    } else {
      const dot = document.createElement('span');
      dot.className = 'us-gen-dot';
      nodeWrap.append(dot);
    }

    const label = document.createElement('span');
    label.className = 'us-gen-label';
    label.textContent = step.state === 'blocked' ? step.label + ' 보류' : step.label;
    li.append(nodeWrap, label);

    if (idx < stages.length - 1) {
      const line = document.createElement('span');
      line.className = 'us-gen-connector' + (step.state === 'done' ? ' is-filled' : '');
      line.setAttribute('aria-hidden', 'true');
      li.append(line);
    }
    list.append(li);
  });

  container.replaceChildren(list);
}

// 완료된 검토 단계의 집계입니다. 전체 실행 시간이나 토큰 수로 검토 시간·비용을 추정하지 않습니다.
function reviewParts(p) {
  if (!p) return null;
  const count = n => Number.isSafeInteger(n) && n >= 0;
  const positive = n => count(n) && n > 0;
  const ratio = (n, total) => count(n) && positive(total) && n <= total;
  const checks = ratio(p.passed, p.total);
  const result = [];
  const usage = [];
  const more = [];
  if (checks) result.push(`${p.passed}/${p.total} 통과`);
  if (positive(p.failed)) result.push(`실패 ${p.failed}건`);
  if (positive(p.pending)) result.push(`미확인 ${p.pending}건`);
  const req = p.requirements;
  if (ratio(req?.done, req?.total)) result.push(`요구사항 ${req.done}/${req.total} 확인`);
  if (positive(req?.partial)) more.push(`승인된 범위만 확인한 요구사항 ${req.partial}건`);
  if (p.browser === 'not_run') {
    result.push('브라우저 확인 필요');
    const reason = new Map([
      ['BROWSER_URL', '사용할 로컬 페이지 주소를 요청에 하나만 적어 주세요.'],
      ['PERMISSION_REQUIRED', '세션의 브라우저 사용 권한을 확인하세요.'],
      ['BROWSER_ISOLATED', '격리 사본과 연결된 페이지를 확인할 수 없습니다.'],
      ['BROWSER_REVISION', '확인 중 파일이 변경되어 다시 검토해야 합니다.'],
      ['BROWSER_NOT_OPEN', '검토자가 페이지를 열지 못했습니다.'],
      ['BROWSER_ACTION_REQUIRED', '입력이나 클릭을 확인하지 못했습니다.'],
      ['BROWSER_RESULT_REQUIRED', '조작 후 화면을 확인하지 못했습니다.'],
      ['BROWSER_UNCHANGED', '조작 후 화면 변화가 감지되지 않았습니다.'],
      ['BROWSER_PAGE', '페이지 응답을 확인하지 못했습니다.']
    ]).get(p.browserReason);
    if (reason) more.push(reason);
  }
  if (p.browser === 'observed') more.push('브라우저 실행 확인');
  if (positive(p.elapsedMs)) usage.push('누적 ' + (p.elapsedMs < 1000 ? '1초 미만' : elapsedLabel(p.elapsedMs)));
  const tokens = [];
  if (count(p.inputTokens)) tokens.push('입력 ' + p.inputTokens.toLocaleString('ko-KR'));
  if (count(p.outputTokens)) tokens.push('출력 ' + p.outputTokens.toLocaleString('ko-KR'));
  const hasCost = Number.isFinite(p.costUsd) && p.costUsd >= 0;
  if (hasCost) {
    const amount = p.costUsd.toLocaleString('ko-KR', { minimumFractionDigits: 2, maximumFractionDigits: 8 });
    usage.push('보고된 비용 ' + (p.costUsd > 0 && p.costUsd < 1e-8 ? '0.00000001 USD 미만' : amount + ' USD'));
  }
  if (tokens.length) (hasCost ? more : usage).push('토큰 ' + tokens.join(' · '));
  if (positive(p.executed)) more.push(`검증 명령 ${p.executed}회 실행`);
  if (positive(p.reused)) more.push(`검증 결과 ${p.reused}건 재사용`);
  const scope = p.impact;
  if (positive(scope?.changedFiles) && positive(scope.candidates)) {
    more.push(`변경 파일 ${scope.changedFiles}개에서 관련 검사 ${scope.candidates}개 추천`);
    if (scope.requiresFull === true) more.push('전체 검증 필요');
  }
  const baseline = p.baseline;
  if (positive(baseline?.existing)) more.push(`수정 전에도 실패한 검사 ${baseline.existing}건`);
  if (positive(baseline?.new)) more.push(`수정 후 새로 실패한 검사 ${baseline.new}건`);
  if (positive(baseline?.unknown)) more.push(`비교 불가 ${baseline.unknown}건`);
  if (!result.length && !usage.length && !more.length) return null;
  return { checks, result: result.length ? '검토 ' + result.join(' · ') : '검토 내역', usage: usage.join(' · '), more: more.join(' · ') };
}

export function renderReviewProgress(host, run) {
  const p = run?.reviewProgress;
  const parts = reviewParts(p);
  host.hidden = !parts;
  if (!parts) {
    if (host.firstElementChild) host.replaceChildren();
    return;
  }
  const { checks, result, usage, more } = parts;
  // 같은 실행의 수치가 바뀌어도 펼침 상태와 키보드 초점을 보존합니다.
  let body = host.firstElementChild;
  const tag = more ? 'details' : 'div';
  const runId = run.id || run.batch || '';
  if (body?.localName !== tag || body.dataset.run !== runId) {
    body = document.createElement(tag);
    body.dataset.run = runId;
    const head = document.createElement(more ? 'summary' : 'div');
    head.className = 'review-head' + (more ? ' disclosure' : '');
    const label = document.createElement('span');
    label.setAttribute('role', 'status');
    const meter = document.createElement('progress');
    meter.setAttribute('aria-hidden', 'true'); // 바로 옆에 통과 수와 전체 수가 있습니다.
    head.append(label, meter, document.createElement('span'));
    body.append(head);
    if (more) body.append(document.createElement('p'));
    host.replaceChildren(body);
  }
  const [label, meter, metrics] = body.firstElementChild.children;
  if (label.textContent !== result) label.textContent = result;
  if (metrics.textContent !== usage) metrics.textContent = usage;
  if (more && body.lastElementChild.textContent !== more) body.lastElementChild.textContent = more;
  meter.hidden = !checks;
  if (checks) {
    meter.max = p.total;
    meter.value = p.passed;
  }
}

export function computeRingMetrics(percent, size = 34, stroke = 3.25) {
  const num = Number(percent);
  const clamped = Number.isFinite(num) ? Math.max(0, Math.min(100, num)) : 0;
  const r = Math.max(2, (size - stroke) / 2);
  const circumference = 2 * Math.PI * r;
  const dashoffset = circumference * (1 - clamped / 100);
  return {
    percent: Math.round(clamped * 10) / 10,
    cx: size / 2,
    cy: size / 2,
    r: Number(r.toFixed(2)),
    circumference: Number(circumference.toFixed(2)),
    dashoffset: Number(dashoffset.toFixed(2)),
  };
}

export function createQuotaRing(percent, { size = 34, stroke = 3.25, level = 'ok', showValue = false } = {}) {
  const metrics = computeRingMetrics(percent, size, stroke);
  const wrap = document.createElement('span');
  wrap.className = `us-ring-wrap is-${level}`;
  wrap.setAttribute('aria-hidden', 'true');

  const svg = svgEl('svg', {
    class: `us-ring-svg is-${level}`,
    width: size,
    height: size,
    viewBox: `0 0 ${size} ${size}`,
  });

  svg.append(
    svgEl('circle', {
      class: 'us-ring-track',
      cx: metrics.cx,
      cy: metrics.cy,
      r: metrics.r,
      fill: 'none',
      'stroke-width': stroke,
    }),
    svgEl('circle', {
      class: 'us-ring-fill',
      cx: metrics.cx,
      cy: metrics.cy,
      r: metrics.r,
      fill: 'none',
      'stroke-width': stroke,
      'stroke-linecap': 'round',
      'stroke-dasharray': metrics.circumference,
      'stroke-dashoffset': metrics.dashoffset,
      transform: `rotate(-90 ${metrics.cx} ${metrics.cy})`,
    }),
  );

  wrap.append(svg);
  if (showValue) {
    const val = document.createElement('span');
    val.className = 'us-ring-value';
    val.textContent = `${Math.round(metrics.percent)}%`;
    wrap.append(val);
  }
  return wrap;
}

async function fallbackCopyText(source) {
  try {
    await navigator.clipboard.writeText(source || '');
    return true;
  } catch {
    const area = document.createElement('textarea');
    area.value = source || '';
    area.setAttribute('readonly', '');
    area.className = 'sr-only';
    document.body.append(area);
    area.select();
    let ok = false;
    try { ok = document.execCommand('copy'); } catch {}
    area.remove();
    return ok;
  }
}

export function createCopyIconButton({
  getText,
  label = '복사',
  copiedLabel = '복사됨',
  className = 'code-copy quiet-button us-copy-btn',
  iconOnly = false,
  copyFn = fallbackCopyText,
} = {}) {
  const btn = document.createElement('button');
  btn.type = 'button';
  btn.className = className;
  btn.setAttribute('aria-label', label);
  btn.title = label;

  const iconBox = document.createElement('span');
  iconBox.className = 'us-copy-icons';
  iconBox.setAttribute('aria-hidden', 'true');

  const copySvg = svgEl('svg', {
    class: 'us-icon-copy',
    viewBox: '0 0 16 16',
    width: 13,
    height: 13,
    fill: 'none',
    stroke: 'currentColor',
    'stroke-width': '1.5',
    'stroke-linecap': 'round',
    'stroke-linejoin': 'round',
  });
  copySvg.append(
    svgEl('rect', { x: 5.5, y: 5.5, width: 7.5, height: 8, rx: 1.5 }),
    svgEl('path', { d: 'M3.5 10.5H3A1.5 1.5 0 0 1 1.5 9V3A1.5 1.5 0 0 1 3 1.5h6A1.5 1.5 0 0 1 10.5 3v.5' }),
  );

  const checkSvg = svgEl('svg', {
    class: 'us-icon-check',
    viewBox: '0 0 16 16',
    width: 13,
    height: 13,
    fill: 'none',
    stroke: 'currentColor',
    'stroke-width': '1.8',
    'stroke-linecap': 'round',
    'stroke-linejoin': 'round',
  });
  checkSvg.append(svgEl('path', { d: 'M3.5 8.5 6.5 11.5 12.75 4.75' }));

  iconBox.append(copySvg, checkSvg);
  btn.append(iconBox);

  const textSpan = document.createElement('span');
  textSpan.className = iconOnly ? 'sr-only' : 'us-copy-label';
  textSpan.textContent = label;
  btn.append(textSpan);

  let timer = 0;
  btn.addEventListener('click', async () => {
    const source = typeof getText === 'function' ? getText() : '';
    if (!await copyFn(source)) return;
    btn.classList.add('is-copied', 'copied');
    textSpan.textContent = copiedLabel;
    btn.setAttribute('aria-label', copiedLabel);
    clearTimeout(timer);
    timer = setTimeout(() => {
      btn.classList.remove('is-copied', 'copied');
      textSpan.textContent = label;
      btn.setAttribute('aria-label', label);
    }, 1800);
  });

  return btn;
}

export function attachInlineTitleEdit({ titleEl, canEdit, getCurrentName, onSave } = {}) {
  if (!titleEl || titleEl.dataset.inlineEditReady === '1') return;
  titleEl.dataset.inlineEditReady = '1';
  titleEl.classList.add('us-inline-title');

  let editing = false;
  let saving = false;

  const syncEditableAttr = () => {
    const allowed = typeof canEdit === 'function' ? Boolean(canEdit()) : true;
    titleEl.classList.toggle('is-editable', allowed);
    if (allowed) {
      titleEl.tabIndex = 0;
      titleEl.setAttribute('role', 'button');
      titleEl.title = '클릭하면 세션 이름을 바꿉니다';
    } else {
      titleEl.removeAttribute('tabindex');
      titleEl.removeAttribute('role');
      titleEl.removeAttribute('title');
    }
  };

  syncEditableAttr();

  const startEdit = () => {
    if (editing || saving) return;
    if (typeof canEdit === 'function' && !canEdit()) return;
    editing = true;
    const original = String((typeof getCurrentName === 'function' ? getCurrentName() : titleEl.textContent) || '').trim();
    const input = document.createElement('input');
    input.type = 'text';
    input.className = 'us-inline-edit-input';
    input.value = original;
    input.maxLength = 80;
    input.setAttribute('aria-label', '세션 이름');

    titleEl.hidden = true;
    titleEl.after(input);
    input.focus();
    input.select();

    let closed = false;
    const finish = async commit => {
      if (closed) return;
      closed = true;
      const next = input.value.trim();
      input.remove();
      titleEl.hidden = false;
      editing = false;
      syncEditableAttr();
      if (!commit || !next || next === original) return;
      saving = true;
      titleEl.classList.add('is-saving');
      try {
        await onSave?.(next);
      } finally {
        saving = false;
        titleEl.classList.remove('is-saving');
      }
    };

    input.addEventListener('keydown', event => {
      if (event.key === 'Enter') {
        event.preventDefault();
        finish(true);
      } else if (event.key === 'Escape') {
        event.preventDefault();
        finish(false);
      }
    });
    input.addEventListener('blur', () => finish(true));
  };

  titleEl.addEventListener('click', startEdit);
  titleEl.addEventListener('keydown', event => {
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      startEdit();
    }
  });

  return { sync: syncEditableAttr };
}

export function ringBellButton(btn) {
  if (!btn) return;
  btn.classList.remove('is-ringing');
  requestAnimationFrame(() => {
    btn.classList.add('is-ringing');
  });
  const clear = () => btn.classList.remove('is-ringing');
  btn.addEventListener('animationend', clear, { once: true });
  setTimeout(clear, 950);
}

export function createTreeIcon(type, expanded = false) {
  const svg = svgEl('svg', {
    class: `us-tree-icon is-${type}` + (expanded ? ' is-expanded' : ''),
    viewBox: '0 0 16 16',
    width: 14,
    height: 14,
    fill: 'none',
    stroke: 'currentColor',
    'stroke-width': '1.5',
    'stroke-linecap': 'round',
    'stroke-linejoin': 'round',
    'aria-hidden': 'true',
  });
  if (type === 'chevron') {
    svg.append(svgEl('path', { d: 'M6 4.25 9.75 8 6 11.75' }));
  } else if (type === 'dir') {
    svg.append(svgEl('path', { d: 'M2.25 4.25A1.25 1.25 0 0 1 3.5 3h2.6l1.3 1.5h5.1a1.25 1.25 0 0 1 1.25 1.25v6A1.25 1.25 0 0 1 12.5 13h-9a1.25 1.25 0 0 1-1.25-1.25z' }));
  } else {
    svg.append(
      svgEl('path', { d: 'M4 2.25h5.25L12.5 5.5v8.25H4a1.25 1.25 0 0 1-1.25-1.25v-9A1.25 1.25 0 0 1 4 2.25Z' }),
      svgEl('path', { d: 'M9 2.5v3.25h3.25' }),
    );
  }
  return svg;
}

export function createSkeletonLines(count = 5) {
  const rows = [];
  const widthClasses = ['is-w-75', 'is-w-90', 'is-w-60', 'is-w-85', 'is-w-50'];
  for (let i = 0; i < count; i += 1) {
    const li = document.createElement('li');
    li.className = 'us-skeleton-row';
    li.setAttribute('aria-hidden', 'true');
    const bar = document.createElement('span');
    bar.className = `us-skeleton-bar ${widthClasses[i % widthClasses.length]}`;
    li.append(bar);
    rows.push(li);
  }
  return rows;
}
