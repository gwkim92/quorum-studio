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
  shouldRetry = state => !state.ok && !state.aborted && state.canFix && state.attempt <= state.maxFixAttempts,
  onAttempt,
  onFix,
}) {
  let attempt = 1;
  await onAttempt?.({ attempt, command });
  let result = await runCommand(command, { cwd, signal });

  while (shouldRetry({ ok: Boolean(result.ok), aborted: Boolean(signal?.aborted), canFix: typeof onFix === 'function', attempt, maxFixAttempts })) {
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

// Test runners print both "failed: 0" and "0 failed". Ignore those counters
// only when checking for contradictions, not when measuring report detail.
function contradictsPass(text) {
  const results = text
    .replace(/(?:실패|오류|에러|생략|건너뜀|스킵) *[:=]? *(?:0(?!\d)|없)|(?<!\d)0 *(?:건|개)? *(?:실패|오류|에러|생략|건너뜀|스킵)/gu, ' ')
    .replace(/\b(?:fail(?:ed|ures?)?|errors?|skipped) *[:=]? *0\b|\b(?:0|no|zero) (?:fail(?:ed|ures?)?|errors?|skipped)\b/giu, ' ');
  return [
    /(?:테스트|검증|검사|빌드|실행|확인)[를을은는이가]? *(?:실행|수행|통과)? *(?:[하되]지 *(?:못|않)|(?:못|안) *(?:함|했)|불가|차단[됨되]|할 *수 *없|건너뛰|건너뛴)/u,
    /(?:실패|생략|건너뜀|미실행|미검증|미수행|스킵)(?=하|했|됨|함|입니다| *(?:$|[\d.,:;!()]))|(?:오류|에러) *[:=]? *[1-9]/mu,
    /\b(?:fail(?:ed|ures?)?|skipped|unverified|untested)\b(?= *(?:$|[\d.,:;!()]|to |tests?\b|checks?\b|build\b|validation\b))/imu,
    /\b(?:tests?|checks?|build|verification|validation|lint|[1-9]\d*)(?: | *[:=] *)(?:failed|skipped|errors?)\b|\berrors? *[:=]? *[1-9]/iu,
    /\bnot (?:run|executed|verified|tested|checked|pass(?:ed)?)\b|\b(?:couldn['’]t|can['’]t|didn['’]t|unable to|cannot) (?:run|verify|test|check)\b/iu,
    /(?:\bexit(?:ed with)?(?: code| status)?|종료 *코드) *[:=]? *-?[1-9]/iu,
  ].some(pattern => pattern.test(results));
}

// A task result is independent of its verification verdict. Never infer a pass
// from a generic completion message, a missing tag, or conflicting verdicts.
export function verificationFacts(raw, parsed = parseReviewVerdict(raw)) {
  const lines = String(raw).split('\n').filter(line => verdictTagLine.test(line));
  const text = parsed.cleanText.normalize('NFC').replace(/[`*_#]/gu, '').replace(/[^\S\n]+/gu, ' ');
  const evidence = text.replace(/[^\p{L}\p{N}]/gu, '');
  return {
    explicit: parsed.explicit, verdict: parsed.verdict, markers: lines.length, evidenceLength: evidence.length,
    generic: /^(?:작업|완료|확인|검증|검사|테스트|성공|통과|정상|했습니다만?|되었습니다|모두|[을를]|all|tests?|checks?|done|ok|pass(?:ed)?|verified|success(?:ful(?:ly)?)?)+$/iu.test(evidence),
    contradicted: contradictsPass(text),
  };
}

export function verifiedPass(raw, parsed) {
  const e = verificationFacts(raw, parsed);
  return e.explicit && e.verdict === 'PASS' && e.markers === 1 && e.evidenceLength >= 4 && !e.generic && !e.contradicted;
}
