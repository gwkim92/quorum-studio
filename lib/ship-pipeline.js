// 원클릭 Ship 오토파일럿(구현 -> 교차 리뷰 -> 자동 수정 -> 검증) 및 CI 자동 수리(/heal-ci) 파이프라인입니다.
import { execFile } from 'node:child_process';
import { promisify } from 'node:util';
import { maskSecret } from './gh-accounts.js';

const execDefault = promisify(execFile);

export const builtInAutopilotCommands = Object.freeze([
  Object.freeze({
    name: 'ship',
    description: '구현 → 교차 리뷰 → 자동 수정 → 검증까지 원클릭 오토파일럿 완주',
    mode: 'ship',
    builtIn: true,
    source: 'built-in',
  }),
  Object.freeze({
    name: 'heal-ci',
    description: '최근 실패한 GitHub Actions 로그를 분석해 수정·검증·재푸시까지 자동 수리',
    mode: 'heal-ci',
    builtIn: true,
    source: 'built-in',
  }),
]);

export function matchAutopilotSlash(rawText) {
  if (typeof rawText !== 'string') return null;
  const match = /^\/(ship|heal-ci)(?:\s+([\s\S]*))?$/iu.exec(rawText.trim());
  if (!match) return null;
  const cmd = match[1].toLowerCase();
  const rest = (match[2] || '').trim();
  const defaultText = cmd === 'ship'
    ? '현재 프로젝트의 요청 사항을 구현하고 교차 리뷰와 검증까지 완료하세요.'
    : '현재 브랜치의 최근 실패한 GitHub Actions CI 로그를 분석하고 수정·검증·푸시까지 완료하세요.';
  return {
    mode: cmd,
    text: rest || defaultText,
  };
}

export function parseShipReviewVerdict(rawText) {
  const text = typeof rawText === 'string' ? rawText.trim() : '';
  if (!text) return { verdict: 'PASS', blockers: [], cleanText: '' };

  if (text.startsWith('{')) {
    try {
      const parsed = JSON.parse(text);
      if (parsed && typeof parsed === 'object') {
        const verdict = String(parsed.verdict || '').toUpperCase() === 'FIX' ? 'FIX' : 'PASS';
        const blockers = Array.isArray(parsed.blockers)
          ? parsed.blockers.map(item => String(item || '').trim()).filter(Boolean).slice(0, 8)
          : [];
        const body = typeof parsed.message === 'string' ? parsed.message.trim() : text;
        return { verdict, blockers, cleanText: body };
      }
    } catch {}
  }

  const tagMatch = /(?:^|\n)\s*SHIP_VERDICT\s+(PASS|FIX)\s*$/iu.exec(text);
  const verdict = tagMatch ? tagMatch[1].toUpperCase() : 'PASS';
  const cleanText = tagMatch
    ? text.slice(0, tagMatch.index).trim()
    : text;
  const blockers = verdict === 'FIX'
    ? cleanText
        .split(/\r?\n/u)
        .map(line => line.replace(/^[-*•\d.)\s]+/u, '').trim())
        .filter(Boolean)
        .slice(0, 6)
    : [];
  return { verdict, blockers, cleanText };
}

export function buildShipImplementPrompt({ request, fullAccess = false } = {}) {
  return [
    `[Ship 오토파일럿 · 1단계 구현] 사용자 요청: ${JSON.stringify(String(request || ''))}`,
    '이 프로젝트 안에서 요구된 변경을 깔끔하게 구현하고, 관련 테스트·타입·빌드를 직접 실행해 확인하세요.',
    '배포가 포함된 경우 배포 직전에 검증된 변경을 커밋하고 대상 브랜치에 병합한 뒤 작업이 끝난 워크트리(.worktrees/*)와 임시 브랜치를 삭제하세요.',
    fullAccess ? '전체 권한 모드가 켜져 있으므로 승인 대기 없이 수정과 로컬 검증을 완결하세요.' : '',
    '이 작업의 범위를 벗어나지 말고 기존 동작·주석을 보존하세요.',
  ].filter(Boolean).join('\n');
}

export function buildShipReviewPrompt({ request, changedPaths = [], diffs = [] } = {}) {
  return [
    '[Ship 오토파일럿 · 2단계 적대적 교차 리뷰]',
    `원래 요청: ${JSON.stringify(String(request || ''))}`,
    '다른 에이전트가 구현한 변경 사항입니다. 파일은 절대 수정하지 말고 읽기 전용으로 버그, 보안 취약점, 회귀 위험, 빠진 테스트/경계 조건만 검토하세요.',
    changedPaths.length ? '변경 파일: ' + changedPaths.join(', ') : '',
    diffs.length ? 'Diff 발췌:\n' + diffs.join('\n\n') : '',
    '반드시 마지막 줄에 SHIP_VERDICT PASS (출시 가능) 또는 SHIP_VERDICT FIX (즉시 수정이 필요한 구체적 결함이 있을 때만) 한 줄을 적으세요.',
  ].filter(Boolean).join('\n');
}

export function buildShipFixPrompt({ request, reviewText, attempt = 1 } = {}) {
  return [
    `[Ship 오토파일럿 · 3단계 리뷰 지적 자동 수정 (${attempt}차)]`,
    `원래 요청: ${JSON.stringify(String(request || ''))}`,
    '교차 리뷰에서 수정이 필요한 항목이 지적되었습니다. 타당한 지적만 반영해 수정하고, 테스트·검증을 다시 통과시킨 뒤 보고하세요.',
    reviewText ? `교차 리뷰 지적 내용:\n${String(reviewText).slice(0, 3500)}` : '',
  ].filter(Boolean).join('\n');
}

export function buildHealCiPrompt({ branch, failedRun, logSnippet, request, attempt = 1, maxAttempts = 2, fullAccess = false } = {}) {
  return [
    `[CI 자동 수리 · ${attempt}/${maxAttempts}차] 브랜치 ${branch || 'HEAD'}의 GitHub Actions 실행이 실패했습니다.`,
    failedRun?.workflowName ? `워크플로: ${failedRun.workflowName} (#${failedRun.databaseId || ''})` : '',
    failedRun?.url ? `실행 링크: ${failedRun.url}` : '',
    request ? `사용자 추가 지시: ${JSON.stringify(String(request))}` : '',
    '아래 실패 로그의 근본 원인을 찾아 수정하고, 로컬에서 같은 검사를 통과시킨 뒤 가능한 경우 커밋·푸시하고 재실행 결과까지 확인하세요.',
    fullAccess ? '전체 권한 모드가 켜져 있으므로 수정·로컬 검증·커밋·푸시·CI 확인을 직접 진행하세요.' : '',
    logSnippet ? `실패 로그 발췌:\n${logSnippet}` : '',
  ].filter(Boolean).join('\n');
}

export async function fetchLatestFailedCiLog(workspace, { ghToken = '', execFileImpl = execDefault } = {}) {
  const cleanToken = typeof ghToken === 'string' ? ghToken.trim() : '';
  const env = cleanToken ? { ...process.env, GH_TOKEN: cleanToken } : { ...process.env };
  const runOpts = { cwd: workspace, env, timeout: 15000, maxBuffer: 800_000 };

  let branch = '';
  try {
    const { stdout } = await execFileImpl('git', ['rev-parse', '--abbrev-ref', 'HEAD'], runOpts);
    branch = String(stdout || '').trim();
  } catch (err) {
    return { ok: false, status: 'error', branch: '', error: maskSecret(err?.stderr || err?.message || 'Git 브랜치를 확인하지 못했습니다.', [cleanToken]) };
  }

  let runs = [];
  try {
    const { stdout } = await execFileImpl('gh', [
      'run', 'list',
      ...(branch && branch !== 'HEAD' ? ['--branch', branch] : []),
      '--limit', '5',
      '--json', 'databaseId,status,conclusion,headSha,url,workflowName',
    ], runOpts);
    const parsed = JSON.parse(String(stdout || '[]'));
    runs = Array.isArray(parsed) ? parsed : [];
  } catch (err) {
    return {
      ok: false,
      status: 'error',
      branch,
      error: maskSecret(err?.stderr || err?.message || 'GitHub Actions 실행 목록 조회에 실패했습니다.', [cleanToken]),
    };
  }

  const completed = runs.filter(r => r && r.status === 'completed');
  const latestCompleted = completed[0];
  if (!latestCompleted) {
    return { ok: true, status: 'none', branch, run: runs[0] || null };
  }
  if (latestCompleted.conclusion === 'success') {
    return { ok: true, status: 'passing', branch, run: latestCompleted };
  }
  const failedRun = completed.find(r => ['failure', 'timed_out', 'startup_failure', 'action_required'].includes(r.conclusion)) || latestCompleted;
  let logSnippet = '';
  try {
    const { stdout, stderr } = await execFileImpl('gh', [
      'run', 'view', String(failedRun.databaseId), '--log-failed',
    ], runOpts);
    const rawLog = maskSecret(`${stdout || ''}\n${stderr || ''}`.trim(), [cleanToken]);
    logSnippet = rawLog.length > 6000 ? rawLog.slice(-6000) : rawLog;
  } catch (err) {
    logSnippet = maskSecret(err?.stderr || err?.message || '실패 로그를 가져오지 못했습니다.', [cleanToken]).slice(0, 1500);
  }

  return {
    ok: true,
    status: 'failed',
    branch,
    run: failedRun,
    logSnippet,
  };
}
