// 작업 완료 후 자동 검증·자가 수정(Verify & Self-Heal) 루프와 타 에이전트 교차 리뷰 선택 도우미입니다.
import { classifyCommand, runShellCommand } from './command-policy.js';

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
  onAttempt,
  onFix,
}) {
  let attempt = 1;
  await onAttempt?.({ attempt, command });
  let result = await runCommand(command, { cwd, signal });

  while (!result.ok && !signal?.aborted && attempt <= maxFixAttempts) {
    if (typeof onFix !== 'function') break;
    const retry = await onFix({
      attempt,
      command,
      exitCode: result.exitCode,
      output: result.output || '',
    });
    if (retry === false || signal?.aborted) break;
    attempt += 1;
    await onAttempt?.({ attempt, command });
    result = await runCommand(command, { cwd, signal });
  }

  return {
    ok: Boolean(result.ok),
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

const verdictTagLine = /^\s*[`*_]*(?:REVIEW_VERDICT|VERIFY_VERDICT)[`*_]*\s+[`*_]*(PASS|FIX)[`*_.]*\s*$/iu;

export function parseReviewVerdict(rawText) {
  const source = String(rawText ?? '');
  const lines = source.trimEnd().split('\n');
  let verdict = 'PASS';
  let explicit = false;
  while (lines.length) {
    const tail = lines.at(-1).trim();
    if (!tail) {
      lines.pop();
      continue;
    }
    const match = verdictTagLine.exec(tail);
    if (!match) break;
    if (!explicit) {
      verdict = match[1].toUpperCase() === 'FIX' ? 'FIX' : 'PASS';
      explicit = true;
    }
    lines.pop();
  }
  const cleanText = explicit ? lines.join('\n').trimEnd() : source.trim();
  return { verdict, explicit, cleanText };
}

// A task result is independent of its verification verdict. Never infer a pass
// from a generic completion message, a missing tag, or conflicting verdicts.
export function verifiedPass(raw, parsed = parseReviewVerdict(raw)) {
  if (!parsed.explicit || parsed.verdict !== 'PASS') return false;
  const lines = String(raw).split('\n').filter(line => verdictTagLine.test(line));
  if (lines.length !== 1) return false;
  const evidence = parsed.cleanText.replace(/[`*_#.!\s]/gu, '');
  return evidence.length >= 4 && !/^(?:완료|확인|검증|테스트|성공|통과|정상|했습니다|했습니다만|done|ok|pass|passed|verified)+$/iu.test(evidence)
    && !/(?:테스트|검증|검사|빌드)(?:를|을)?(?:실행|수행)?(?:하지못|하지않|불가|안함|미실행|할수없)|(?:tests?notrun|didnotruntests|couldnotruntests)/iu.test(evidence);
}
