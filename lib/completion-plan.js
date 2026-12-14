import { orderPlanSteps } from './collab-protocol.js';

// 제목이 '테스트'여도 테스트 코드를 작성·수정하는 구현 단계일 수 있습니다.
const checkTitle = /^(?:최종 )?(?:테스트|검증|검수|test|verify)$/iu;
const checkOnly = /^(?:(?:최종 )?(?:검증|검수)(?:\s*(?:실행|수행))?|테스트\s*(?:실행|수행)|verify|run tests?)\.?$/iu;

export function isCheckOnly(step) {
  return checkTitle.test(step?.title?.trim() || '') && checkOnly.test(step?.instruction?.trim() || '');
}

export const automaticCheckText = Object.freeze({
  title: '최종 결과 확인',
  instruction: '사용자 요청과 실제 결과물을 대조하고 필요한 검사를 실행해 대상과 관찰한 근거를 보고하세요. 구현을 변경하거나 외부로 전송·배포하지 마세요.',
});

function uncoveredWriters(check, reversed, writers) {
  const covered = new Set(check.dependsOn);
  for (const step of reversed) {
    if (covered.has(step.stepId)) for (const id of step.dependsOn) covered.add(id);
  }
  return writers.filter(id => !covered.has(id));
}

// 새 계획 전용입니다. 재시도는 저장된 단계와 검증 근거를 그대로 사용합니다.
export function completionPlan(tasks, { reviewer, command = false } = {}) {
  const legacy = !tasks.some(task => Object.hasOwn(task, 'stepId'));
  const steps = tasks.map(task => {
    if (task.dependsOn !== undefined && !Array.isArray(task.dependsOn)) throw Error('선행 단계 목록이 잘못되었습니다.');
    return { ...task, stepId: legacy ? task.agent : task.stepId, dependsOn: [...(task.dependsOn || [])] };
  });
  const required = new Set(steps.flatMap(step => step.dependsOn));
  const last = steps.at(-1);
  // 일부 배정 응답은 마지막 검증 과제에 phase를 생략합니다.
  if (!legacy && !command && steps.length > 1 && !last.phase && !required.has(last.stepId) &&
      isCheckOnly(last)) {
    last.phase = 'verify';
  }
  const writers = steps.filter(step => step.phase !== 'verify').map(step => step.stepId);
  // 이전 형식은 담당자 ID를 참조하며 모든 구현이 끝나야 검증을 시작했습니다.
  if (legacy) {
    for (const step of steps) {
      if (step.phase === 'verify') step.dependsOn = [...new Set([...step.dependsOn, ...writers])];
    }
  }
  const ordered = orderPlanSteps(steps);
  if (!ordered) throw Error('계획의 선행 단계가 누락됐거나 순환합니다.');
  if (command || !writers.length) return steps;

  // 중간 검증이 후속 구현을 기다리면 순환합니다. 말단 검증 중 가장 넓은 범위를 재사용합니다.
  const reversed = ordered.toReversed();
  let best;
  for (const step of reversed) {
    if (step.phase !== 'verify' || required.has(step.stepId)) continue;
    const missing = uncoveredWriters(step, reversed, writers);
    if (!missing.length) return steps;
    if (!best || missing.length < best.missing.length) best = { step, missing };
  }
  if (best) {
    best.step.dependsOn.push(...best.missing);
    return steps;
  }

  const ids = new Set(steps.map(step => step.stepId));
  let stepId = 'auto-verify';
  for (let n = 2; ids.has(stepId); n++) stepId = 'auto-verify-' + n;
  steps.push({
    stepId, agent: reviewer || ordered.findLast(step => step.phase !== 'verify').agent,
    phase: 'verify', dependsOn: writers, automaticCheck: true, ...automaticCheckText,
  });
  return steps;
}
