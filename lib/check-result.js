// Only runner protocol records are interpreted here. Review prose and raw
// command output without a recognized report never supply a positive verdict.
function nodeTestStatus(lines) {
  let counts;
  let passed = 0;
  let tap = false;
  let points = 0;
  let plans = 0;
  for (const line of lines) {
    if (line === 'TAP version 13') {
      if (tap) return 'not_run';
      tap = true;
      continue;
    }
    if (tap && /^\s*(?:Bail out!|not ok \d+ - )/u.test(line)) return 'failed';
    if (tap && /^\s*ok \d+ - /u.test(line)) {
      if (/ # (?:SKIP|TODO)\b/iu.test(line)) return 'not_run';
      points++;
    }
    if (tap && /^1\.\.\d+$/u.test(line)) plans++;
    const match = /^(#|ℹ) (tests|suites|pass|fail|cancelled|skipped|todo) (\d+)$/u.exec(line);
    if (!match) continue;
    const [, source, field, raw] = match;
    if (field === 'tests') {
      if (counts || (source === '#') !== tap) return 'not_run';
      counts = { source };
    }
    if (!counts || source !== counts.source || Object.hasOwn(counts, field)) return 'not_run';
    counts[field] = Number(raw);
    if (field === 'todo') {
      if (counts.fail > 0) return 'failed';
      if (!counts.tests || counts.tests !== counts.pass || counts.fail !== 0 ||
          counts.cancelled !== 0 || counts.skipped !== 0 || counts.todo !== 0) return 'not_run';
      if (tap && (plans !== 1 || points !== counts.tests + (counts.suites || 0))) return 'not_run';
      passed += counts.pass;
      counts = null;
      tap = false;
      points = plans = 0;
    }
  }
  if (counts || tap) return 'not_run';
  if (passed) return 'passed';
}

const pytest = /^(?:python3?\s+-m\s+)?pytest(?:\s|$)/u;
const directJsTest = /^(?:(?:npx|bunx|pnpm(?:\s+exec)?|yarn|npm\s+exec(?:\s+--)?)\s+)?(?:jest|vitest)(?:\s|$)/u;

// Exact runner summaries, including their delimiters and totals. A project
// script with its own output format keeps its exit-code contract.
function runnerStatus(command, output) {
  const lines = typeof output === 'string' ? output.trimEnd().split(/\r?\n/u) : [];
  const node = nodeTestStatus(lines);
  if (node || /^node\s+--test(?:\s|$)/u.test(command)) return node || 'not_run';
  let passed = 0;
  if (/^cargo\s+test(?:\s|$)/u.test(command)) {
    let total;
    for (const line of lines) {
      const header = /^running (\d+) tests?$/u.exec(line);
      if (header) {
        if (total !== undefined) return 'not_run';
        total = Number(header[1]);
      }
      const summary = /^test result: (ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored; (\d+) measured; \d+ filtered out; finished in [\d.]+s$/u.exec(line);
      if (!summary) continue;
      if (summary[1] !== 'ok' || Number(summary[3])) return 'failed';
      if (Number(summary[4]) || Number(summary[5]) || total !== Number(summary[2])) return 'not_run';
      passed += total;
      total = undefined;
    }
    return passed && total === undefined ? 'passed' : 'not_run';
  }
  if (directJsTest.test(command) || /^(?:npm|npx|pnpm|bun|yarn)\s/u.test(command)) {
    for (const line of lines) {
      const result = /^\s*Tests:\s+(.+), (\d+) total$/u.exec(line) ?? /^\s*Tests\s+(.+) \((\d+)\)$/u.exec(line);
      if (!result) continue;
      if (/\b[1-9]\d* failed\b/u.test(result[1])) return 'failed';
      if (result[1] !== result[2] + ' passed' || !Number(result[2])) return 'not_run';
      passed += Number(result[2]);
    }
  }
  if (directJsTest.test(command) && !passed) return 'not_run';
  if (pytest.test(command)) {
    const summary = /^=*[ ]*(.*?) in [\d.]+s[ ]*=*$/u.exec(lines.at(-1) || '')?.[1];
    if (!summary || !/^[1-9]\d* passed(?:, \d+ (?:warnings?|deselected))*$/u.test(summary)) return 'not_run';
    return 'passed';
  }
  if (passed) return 'passed';
}

export function commandStatus(result, command = '') {
  if (!result || result.timedOut || result.aborted || result.denied || result.skipped || result.notRun ||
      result.executed === false || !Number.isInteger(result.exitCode)) return 'not_run';
  if ([126, 127].includes(result.exitCode) || (pytest.test(command) && result.exitCode === 5)) return 'not_run';
  if (result.status !== undefined && !['passed', 'failed'].includes(result.status)) return 'not_run';
  if (result.exitCode !== 0 || result.status === 'failed') return 'failed';
  if (result.ok !== true) return 'not_run';
  if (result.checks !== undefined && (!Array.isArray(result.checks) || !result.checks.length ||
      !result.checks.every(check => check?.status === 'passed'))) return 'not_run';
  if (result.truncated) return ['passed', 'failed'].includes(result.reportStatus) ? result.reportStatus : 'not_run';
  return runnerStatus(command, result.output) ?? 'passed';
}

// Keep the exit code for diagnostics, including the zero code of a skipped test
// suite. The bit alone was insufficient for consumers of old room records.
export function verificationSummary(result) {
  // A verify loop has already evaluated the full runner report. Its output
  // may be only the excerpt shown to the user.
  const status = commandStatus(result?.status ? { ...result, output: undefined } : result);
  return { ok: status === 'passed', status, attempts: result?.attempts || 0, exitCode: result?.exitCode ?? null };
}

export function storedCheckStatus(run, steps = []) {
  if (run.verification) return commandStatus(run.verification);
  return steps.some(step => step.commandGate && step.requiresCommand) ? 'not_run' : '';
}
