import { orderPlanSteps } from './collab-protocol.js';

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
  // A missing phase cannot certify a writer. Only an explicit verify step covers it.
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
