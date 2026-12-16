// 작업 완료 후 자동 검증·자가 수정(Verify & Self-Heal) 루프와 타 에이전트 교차 리뷰 선택 도우미입니다.
import { commandStatus } from './check-result.js';
import { resultReasonConflict } from './collab-protocol.js';
import { classifyCommand, isReadOnlyCommand, runShellCommand } from './command-policy.js';

const verifyError = (status, message) => Object.assign(Error(message), { status });

export function validateVerifyCommand(input) {
  if (input === undefined || input === null) return '';
  if (typeof input !== 'string') throw verifyError(400, '자동 검증 명령은 문자열로 입력하세요.');
  const trimmed = input.trim();
  if (!trimmed) return '';
  if (trimmed.length > 300) throw verifyError(400, '자동 검증 명령은 300자 이하로 입력하세요.');
  const verdict = classifyCommand(trimmed);
  if (verdict.decision === 'block') throw verifyError(400, verdict.reason);
  return trimmed;
}

export async function runVerifyLoop({
  command,
  cwd,
  signal,
  runCommand = runShellCommand,
  maxFixAttempts = 2,
  shouldRetry = state => !state.ok && !state.aborted && state.canFix && state.attempt <= state.maxFixAttempts,
  onAttempt,
  onFix,
}) {
  const execute = async () => {
    if (signal?.aborted) return { aborted: true };
    return await runCommand(command, { cwd, signal }) ?? {};
  };
  let attempt = 1;
  await onAttempt?.({ attempt, command });
  let result = await execute();

  while (commandStatus(result, command) === 'failed' && shouldRetry({ ok: false, aborted: Boolean(signal?.aborted), canFix: typeof onFix === 'function', attempt, maxFixAttempts })) {
    const retry = await onFix({
      attempt,
      command,
      exitCode: result.exitCode,
      output: result.output || '',
    });
    if (retry === false || signal?.aborted) break;
    attempt += 1;
    await onAttempt?.({ attempt, command });
    result = await execute();
  }

  const status = signal?.aborted ? 'not_run' : commandStatus(result, command);
  return {
    ok: status === 'passed', status,
    attempts: attempt,
    exitCode: result.exitCode,
    timedOut: Boolean(result.timedOut),
    aborted: Boolean(result.aborted || signal?.aborted),
    durationMs: result.durationMs || 0,
    output: result.output || '',
  };
}

export function pickCrossReviewer(enabledAgents = [], writerAgents = [], coordinator = 'codex') {
  const uniqueEnabled = [...new Set(enabledAgents)].filter(Boolean);
  if (uniqueEnabled.length < 2) return null;
  const writers = new Set(writerAgents.filter(Boolean));
  const nonWriters = uniqueEnabled.filter(id => !writers.has(id));
  if (nonWriters.length) {
    if (nonWriters.includes(coordinator)) return coordinator;
    return nonWriters[0];
  }
  const primaryWriter = writerAgents.at(-1);
  return uniqueEnabled.find(id => id !== primaryWriter) || null;
}

export function pickEscalationAgent(enabledAgents = [], failedAgents = [], coordinator = 'codex') {
  const uniqueEnabled = [...new Set(enabledAgents)].filter(Boolean);
  const failed = new Set(failedAgents.filter(Boolean));
  const candidates = uniqueEnabled.filter(id => !failed.has(id));
  if (!candidates.length) return null;
  if (candidates.includes(coordinator)) return coordinator;
  return candidates[0];
}

const verdictTagLine = /^\s*[`*_]*(?:REVIEW_VERDICT|VERIFY_VERDICT|SHIP_VERDICT)[`*_]*\s+[`*_]*(PASS|FIX|NOT_RUN)[`*_.]*\s*$/iu;
const checksTagLine = /^\s*VERIFY_CHECKS[ \t]+(.+)$/u;
const protocolLine = /^\s*[`*_]*(?:(?:REVIEW|VERIFY|SHIP)_VERDICT|VERIFY_CHECKS|HABLYU_RESULT)\b/iu;
const hasText = value => typeof value === 'string' && Boolean(value.trim());

export function parseReviewVerdict(raw) {
  if (typeof raw === 'string') {
    const body = raw.trim().replace(/^```(?:json)?\s*|\s*```$/gu, '');
    if (body.startsWith('{')) {
      try { raw = JSON.parse(body); } catch {}
    }
  }
  const report = raw && typeof raw === 'object' ? raw : {};
  const text = typeof raw === 'string' ? raw : report.message ?? report.visible;
  const lines = (typeof text === 'string' ? text.trim() : '').split('\n');
  const tag = verdictTagLine.exec(lines.at(-1));
  if (tag) lines.pop();
  const records = checksTagLine.exec(lines.at(-1));
  let checks = report.checks;
  if (records) {
    lines.pop();
    try { checks = JSON.parse(records[1]); } catch { checks = null; }
  }
  const cleanText = lines.join('\n').trimEnd();
  const verdict = report.verdict ?? tag?.[1].toUpperCase();
  const hasVerdict = Object.hasOwn(report, 'verdict');
  const hasChecks = Object.hasOwn(report, 'checks');
  const known = ['PASS', 'FIX', 'NOT_RUN'].includes(verdict);
  const conflict = Boolean(report.conflict || resultReasonConflict(report.status, report.reason) || tag && hasVerdict || records && hasChecks ||
    lines.some(line => protocolLine.test(line)) || !known && (hasVerdict || hasChecks || records));
  const invalid = conflict || !known;
  return {
    verdict: invalid ? 'unverified' : verdict, explicit: !invalid, cleanText,
    ...(checks !== undefined && { checks }),
    ...(conflict && { conflict: true }),
    ...(Object.hasOwn(report, 'status') && { status: report.status, reason: report.reason }),
    ...(['findings', 'blockers'].some(key => Object.hasOwn(report, key) &&
      (!Array.isArray(report[key]) || report[key].length)) && { findings: true }),
  };
}

// Command strings stay in this turn. A retry supersedes only the same exact
// command in the same directory. Outstanding tool calls never count as passes.
export function verificationObserver(cwd, required) {
  const calls = new Map();
  return {
    record(result, key = Symbol(), command, dir) {
      const prior = calls.get(key);
      const target = typeof command === 'string' ? command.trim() : prior?.command;
      calls.set(key, {
        command: target, dir: dir || prior?.dir || cwd, status: commandStatus(result, target), pending: result == null,
      });
    },
    statuses(checks = []) {
      const latest = new Map();
      const pending = [];
      for (const [key, call] of calls) {
        const { command, dir, status } = call;
        if (call.pending) pending.push('not_run');
        else latest.set(command ? JSON.stringify([dir, command]) : key, { command, dir, status });
      }
      const requested = new Map();
      for (const check of checks) {
        if (!hasText(check?.command)) continue;
        const command = check.command.trim();
        if (requested.has(command) && requested.get(command) !== check.status) pending.push('not_run');
        requested.set(command, check.status);
      }
      for (const { command, dir, status } of latest.values()) {
        const named = dir === cwd && requested.has(command);
        if (named) {
          // A failure in another command cannot justify a repair of this one.
          if (requested.get(command) !== status) pending.push('not_run');
          requested.delete(command);
        }
        if (named || !command || command === required || !isReadOnlyCommand(command, { cwd: dir })) pending.push(status);
      }
      if (requested.size) pending.push('not_run');
      return pending;
    },
  };
}

function validChecks(checks) {
  if (!Array.isArray(checks) || !checks.length) return false;
  const ids = new Set();
  return checks.every(check => {
    if (!hasText(check?.id) || !hasText(check.evidence) || ids.has(check.id.trim())) return false;
    if (Object.keys(check).some(key => !['id', 'status', 'evidence', 'command'].includes(key))) return false;
    if (Object.hasOwn(check, 'command') && typeof check.command !== 'string') return false;
    ids.add(check.id.trim());
    return true;
  });
}

export function verificationFacts(raw, observed = []) {
  const parsed = parseReviewVerdict(raw);
  const checks = Array.isArray(parsed.checks) ? parsed.checks : [];
  return {
    explicit: parsed.explicit, verdict: parsed.verdict, checks: checks.length,
    passed: checks.filter(check => check?.status === 'passed').length,
    valid: validChecks(checks) && !parsed.findings && (!Object.hasOwn(parsed, 'status') || parsed.status === 'done'),
    executionOk: Array.isArray(observed) && observed.every(status => status === 'passed') &&
      (observed.length > 0 || !checks.some(check => hasText(check?.command))),
  };
}

export function verifiedPass(raw, observed) {
  const e = verificationFacts(raw, observed);
  return e.explicit && e.verdict === 'PASS' && e.valid && e.checks > 0 && e.checks === e.passed && e.executionOk;
}

// MCP and final output can each carry a verdict. A conflicting statement is
// never an instruction to start another write or release a dependent step.
export function verificationDecision(channels, observations = [], pass = verifiedPass) {
  const candidates = channels.filter(Boolean).map(raw => ({ raw, parsed: parseReviewVerdict(raw) }));
  const reports = candidates.filter(({ parsed }) => parsed.explicit);
  const primary = reports[0]?.parsed ?? candidates[0]?.parsed;
  const cleanText = primary?.cleanText || '';
  const checks = reports.flatMap(({ parsed }) => Array.isArray(parsed.checks) ? parsed.checks : []);
  if (Array.isArray(observations) && checks.some(check => hasText(check?.command))) {
    return { verdict: 'unverified', cleanText };
  }
  const observed = Array.isArray(observations) ? observations : observations.statuses(checks);
  const statuses = new Set(candidates.map(({ parsed }) => parsed.status).filter(Boolean));
  const conflict = statuses.size > 1 || candidates.some(({ parsed }) => parsed.conflict || (!parsed.explicit && parsed.findings)) ||
    reports.some(({ parsed }) => parsed.verdict !== primary.verdict);
  if (!conflict && primary?.verdict === 'PASS' && !statuses.has('blocked') && reports.every(({ raw }) => pass(raw, observed))) {
    return { verdict: 'PASS', cleanText };
  }
  if (!conflict && primary?.verdict === 'FIX' && cleanText && !observed.includes('not_run') &&
      candidates.every(({ parsed }) => parsed.status === undefined || parsed.status === 'done' ||
        parsed.status === 'blocked' && parsed.reason === 'tool') &&
      reports.every(({ parsed }) => validChecks(parsed.checks) &&
        parsed.checks.some(check => check.status === 'failed') &&
        parsed.checks.every(check => ['failed', 'passed'].includes(check.status)))) {
    return { verdict: 'FIX', cleanText };
  }
  return { verdict: 'unverified', cleanText };
}
