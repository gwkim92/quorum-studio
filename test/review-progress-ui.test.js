import assert from 'node:assert/strict';
import test from 'node:test';
import { renderReviewProgress } from '../public/uistacks-ui.js';

// Exercise the shared renderer, including updates, without a browser dependency.
function fixture(t) {
  function createElement(localName) {
    return {
      localName, children: [], dataset: {}, textContent: '',
      get firstElementChild() { return this.children[0]; },
      get lastElementChild() { return this.children.at(-1); },
      append(...items) { this.children.push(...items); },
      replaceChildren(...items) { this.children = items; },
      setAttribute(key, value) { this[key] = value; },
    };
  }
  const previous = globalThis.document;
  globalThis.document = { createElement };
  t.after(() => {
    if (previous === undefined) delete globalThis.document;
    else globalThis.document = previous;
  });
  return createElement('div');
}

test('review results, measured usage and evidence update in place through a failed run', t => {
  const host = fixture(t);
  const reviewProgress = {
    passed: 2, total: 4, failed: 0, pending: 2, requirements: { total: 3, done: 1 },
    elapsedMs: 61500, executed: 2, reused: 1, inputTokens: 15000, outputTokens: 740,
    costUsd: 0.000041, browser: 'not_run',
  };
  renderReviewProgress(host, { id: 'one', status: 'running', reviewProgress });
  assert.equal(host.hidden, false);
  const panel = host.firstElementChild;
  assert.equal(panel.localName, 'details');
  const [label, progress, usage] = panel.firstElementChild.children;
  assert.equal(label.role, 'status');
  assert.equal(label.textContent, '검토 2/4 통과 · 브라우저 확인 필요');
  assert.deepEqual([progress.hidden, progress.value, progress.max], [false, 2, 4]);
  assert.equal(usage.textContent, '에이전트 실행 합계 1분 1초 · 보고된 비용 0.000041 USD');
  assert.equal(panel.lastElementChild.textContent, '검증 안 됨 2건 · 요구사항 1/3 확인 · 토큰 입력 15,000 · 출력 740 · 테스트 2회 실행 · 테스트 결과 1건 재사용');
  panel.open = true;
  renderReviewProgress(host, { id: 'one', status: 'error', reviewProgress: {
    ...reviewProgress, passed: 3, pending: 0, failed: 1, browser: 'observed',
    baseline: { existing: 1, new: 2, unknown: 3 }, costUsd: null, elapsedMs: 121000,
  } });
  assert.equal(host.firstElementChild, panel);
  assert.equal(panel.open, true);
  assert.equal(label.textContent, '검토 3/4 통과');
  assert.equal(progress.value, 3);
  assert.equal(usage.textContent, '에이전트 실행 합계 2분 1초 · 토큰 입력 15,000 · 출력 740');
  assert.equal(panel.lastElementChild.textContent, '실패 1건 · 요구사항 1/3 확인 · 브라우저 실행 확인 · 테스트 2회 실행 · 테스트 결과 1건 재사용 · 수정 전에도 실패한 검사 1건 · 수정 후 새로 실패한 검사 2건 · 비교 불가 3건');
});

test('completed reviews distinguish missing, zero and fractional usage without estimating costs', t => {
  const host = fixture(t);
  function render(data) {
    renderReviewProgress(host, { id: 'done', status: 'done', reviewProgress: { passed: 1, total: 1, ...data } });
    return host.firstElementChild.firstElementChild.lastElementChild.textContent;
  }
  assert.equal(render({ elapsedMs: 220, inputTokens: 0 }), '에이전트 실행 합계 1초 미만 · 토큰 입력 0');
  assert.equal(host.firstElementChild.localName, 'div', 'no empty disclosure');
  assert.equal(render({ costUsd: 0 }), '보고된 비용 0.00 USD');
  assert.equal(render({ costUsd: 1e-9 }), '보고된 비용 0.00000001 USD 미만');
  assert.equal(render({ costUsd: '9', outputTokens: 7 }), '토큰 출력 7');
  assert.equal(render({ costUsd: -1, estimatedCostUsd: 5, inputTokens: -1 }), '');
});

test('missing or malformed review data clears prior results and never invents passes', t => {
  const host = fixture(t);
  renderReviewProgress(host, { id: 'two', reviewProgress: { passed: 4, total: 2, pending: 1 } });
  const [label, progress] = host.firstElementChild.firstElementChild.children;
  assert.equal(progress.hidden, true);
  assert.equal(label.textContent, '검토 검증 안 됨 1건');
  for (const run of [undefined, {}, { reviewProgress: { passed: 0, total: 0, elapsedMs: 0, baseline: {}, requirements: {} } },
    { reviewProgress: { pending: -1, costUsd: NaN, inputTokens: '1', outputTokens: Infinity, browser: '<img>' } }]) {
    renderReviewProgress(host, run);
    assert.equal(host.hidden, true);
    assert.equal(host.children.length, 0);
  }
});

test('review scope distinguishes suggested tests, partial coverage and browser prerequisites', t => {
  const host = fixture(t);
  renderReviewProgress(host, { id: 'partial', reviewProgress: {
    requirements: { done: 1, total: 2, partial: 1 },
    impact: { changedFiles: 94, candidates: 3, requiresFull: true },
    browser: 'not_run', browserReason: 'BROWSER_REVISION'
  } });
  const details = host.firstElementChild.lastElementChild.textContent;
  assert.match(details, /승인된 범위만 확인한 요구사항 1건/);
  assert.match(details, /파일이 변경/);
  assert.match(details, /관련 검사 3개 추천 · 전체 테스트 필요/);
  assert.doesNotMatch(details, /통과/);
});
