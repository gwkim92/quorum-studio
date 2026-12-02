import assert from 'node:assert/strict';
import test from 'node:test';
import { antigravityQuota, claudeQuota, codexQuota, contextTokens } from '../lib/usage.js';

test('Antigravity reports remaining allowance, including zero and disabled model groups', () => {
  const rows = antigravityQuota([
    'Gemini Models\tWeekly Limit Remaining\t90%\t2026-12-08T07:49:50Z',
    'Claude and GPT models\tWeekly Limit Remaining\t0%\t2026-12-05T19:34:36Z',
    'Claude and GPT models\tFive Hour Limit Remaining\tdisabled',
    'unrecognized\tWeekly Limit Remaining\t17%',
  ].join('\n'));
  assert.deepEqual(rows, [
    { label: 'Gemini 모델', period: '주간', remaining: 90, resetAt: '2026-12-08T07:49:50.000Z' },
    { label: 'Claude·GPT 모델', period: '주간', remaining: 0, resetAt: '2026-12-05T19:34:36.000Z' },
    { label: 'Claude·GPT 모델', period: '5시간', disabled: true },
  ]);
});

test('Claude and Codex convert used percentages into remaining allowance without inventing windows', () => {
  const claude = claudeQuota({
    rate_limits_available: true,
    rate_limits: { limits: [{ kind: 'session', percent: 6 }, { kind: 'weekly_all', percent: 1, percent_precise: 0.3 }] },
  });
  assert.deepEqual(claude.map(i => [i.period, i.label, i.remaining]), [['5시간', '', 94], ['주간', '전체 모델', 99.7]]);
  assert.deepEqual(claudeQuota({ rate_limits_available: false }), []);
  const codex = codexQuota({
    rateLimitsByLimitId: { codex: { limitId: 'codex', primary: { usedPercent: 81, windowDurationMins: 10080, resetsAt: 1796187701 }, secondary: null } },
  });
  assert.deepEqual(codex, [{ label: '', period: '주간', remaining: 19, resetAt: new Date(1796187701000).toISOString() }]);
  assert.deepEqual(codexQuota({ rateLimits: { primary: { usedPercent: 101 } } }), []);
});

test('model context is independent of account allowance and requires a reported capacity', () => {
  assert.equal(contextTokens(0, 24), null);
  assert.deepEqual(contextTokens(475000, 0, 'last'), { limit: 475000, used: 0, scope: 'last' });
  assert.deepEqual(contextTokens(1000000, undefined, 'input', 128000), { limit: 1000000, scope: 'input', maxOutput: 128000 });
});
