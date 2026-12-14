import { agents } from './agents.js';
import { upsertArtifact } from './artifacts.js';
import { snippet } from './collab-protocol.js';
import { gitFileDiff } from './project-changes.js';
import {
  buildHealCiPrompt, buildShipFixPrompt, buildShipImplementPrompt,
  buildShipReviewPrompt, parseShipReviewVerdict,
} from './ship-pipeline.js';
import { pickCrossReviewer, runVerifyLoop } from './verify-loop.js';

export async function executeShipRun(ctx) {
  const {
    beginWriting, enabled, roomCoordinator, addTask, cleanTaskTitle,
    request, refresh, turn, room, mirrorChildReply, controller, snapshot,
    resolveChanges, workspace, verifyRunner, note, runState, commit, pruneMergedWorktrees,
  } = ctx;

  await beginWriting();
  const writer = enabled.includes(roomCoordinator) ? roomCoordinator : enabled.includes('codex') ? 'codex' : enabled[0];
  const reviewer = pickCrossReviewer(enabled, [writer], roomCoordinator);
  const child = addTask({
    agent: writer,
    title: 'Ship · ' + cleanTaskTitle(request),
    instruction: request,
    computerUse: false,
  });
  refresh(`Ship · 1/3 ${agents[writer].name} 구현 중`);
  const implResult = await turn(writer, 'work', buildShipImplementPrompt({
    request,
    fullAccess: Boolean(!room.demo && room.fullAccess),
  }), { child, canWrite: true });
  mirrorChildReply(child, implResult);
  if (controller.signal.aborted || !implResult.ok) return [false];

  const outcomes = [implResult];
  let reviewSummary = '변경 파일이 없거나 리뷰 대상이 없어 생략';
  const afterSnapshot = await snapshot(workspace).catch(() => null);
  const changed = afterSnapshot ? await resolveChanges(afterSnapshot).catch(() => ({ files: [] })) : { files: [] };
  const changedPaths = (changed?.files || []).map(item => item.path).slice(0, 8);

  if (reviewer && changedPaths.length) {
    refresh(`Ship · 2/3 ${agents[reviewer].name} 교차 리뷰 중`);
    const diffs = (await Promise.all(
      changedPaths.slice(0, 4).map(filePath => gitFileDiff(workspace, filePath).catch(() => null)),
    )).filter(item => item?.content).map(item => `--- ${item.path} ---\n${snippet(item.content, 1600)}`);
    const reviewTurn = await turn(reviewer, 'review', buildShipReviewPrompt({ request, changedPaths, diffs }));
    outcomes.push(reviewTurn);
    if (controller.signal.aborted) return outcomes.map(item => item.ok);
    if (reviewTurn.ok) {
      const parsed = parseShipReviewVerdict(reviewTurn.text);
      reviewSummary = `${agents[reviewer].name}: ${parsed.verdict}`;
      if (parsed.verdict === 'FIX') {
        refresh(`Ship · 3/3 ${agents[writer].name} 리뷰 반영 수정 중`);
        const fixTurn = await turn(writer, 'work', buildShipFixPrompt({
          request,
          reviewText: parsed.cleanText,
          attempt: 1,
        }), { child, canWrite: true });
        mirrorChildReply(child, fixTurn);
        outcomes.push(fixTurn);
        if (!fixTurn.ok) return outcomes.map(item => item.ok);
      }
    }
  }

  if (!room.demo && workspace && room.verifyCommand && !controller.signal.aborted) {
    const verified = await runVerifyLoop({
      command: room.verifyCommand,
      cwd: workspace,
      signal: controller.signal,
      ...(verifyRunner && { runCommand: verifyRunner }),
      maxFixAttempts: 1,
      onAttempt({ attempt, command }) {
        refresh(`Ship · 자동 검증 (${attempt}차 · ${command})`);
      },
      async onFix({ command, exitCode, output }) {
        const fixTurn = await turn(writer, 'work', [
          `자동 검증 명령 ${JSON.stringify(command)} 실행이 실패했습니다(exit ${exitCode}).`,
          output ? '오류 출력:\n' + snippet(output, 2400) : '',
        ].filter(Boolean).join('\n'), { child, canWrite: true });
        mirrorChildReply(child, fixTurn);
        outcomes.push(fixTurn);
      },
    });
    room.messages.push(note('system', verified.ok
      ? `Ship 자동 검증 통과 (${room.verifyCommand})`
      : `Ship 자동 검증 실패 (${room.verifyCommand} · exit ${verified.exitCode})`, {
      ...(!verified.ok && { error: true, failure: { kind: verified.timedOut ? 'timeout' : 'unknown', retryable: false } }),
    }));
    outcomes.push({ ok: verified.ok });
  }

  upsertArtifact(room, {
    kind: 'ship',
    title: `Ship · ${cleanTaskTitle(request)}`,
    content: [
      '# Ship 오토파일럿 요약',
      `- **담당 구현**: ${agents[writer].name}`,
      `- **교차 리뷰**: ${reviewSummary}`,
      `- **변경 파일(${changedPaths.length})**: ${changedPaths.length ? changedPaths.join(', ') : '없음'}`,
    ].join('\n'),
    runId: runState.id,
    author: writer,
  });
  await pruneMergedWorktrees?.();
  commit(room);
  return outcomes.map(item => item.ok);
}

export async function executeHealCiRun(ctx) {
  const {
    beginWriting, refresh, room, resolveGhToken, ciFetcher, workspace,
    note, commit, enabled, roomCoordinator, addTask, request, turn,
    mirrorChildReply, runState, pushRequested,
  } = ctx;

  await beginWriting();
  refresh('최근 GitHub Actions 실패 로그 조회 중');
  const ghToken = !room.demo && room.ghAccount ? await resolveGhToken(room.ghAccount).catch(() => '') : '';
  const requestPush = pushRequested === true && !room.demo && room.fullAccess === true;
  const ci = await ciFetcher(workspace, { ghToken, pushRequested: requestPush }).catch(() => ({ ok: false, status: 'error' }));
  runState.ciStatus = ci.status;
  if (!ci.ok) {
    room.messages.push(note('system', `CI 로그 조회 실패: ${ci.error || '원인을 확인하세요.'}`, { error: true, failure: { kind: 'connection', retryable: false } }));
    commit(room);
    return [false];
  }
  if (ci.status === 'passing' || ci.status === 'observed') {
    room.messages.push(note('system', ci.status === 'passing'
      ? `${ci.branch || '현재 브랜치'}의 CI 검사가 이미 통과 상태입니다.`
      : `${ci.branch}에서 확인한 검사 ${ci.total}건이 통과했습니다. 필수 검사 전체의 통과 여부는 확인하지 못했습니다.`));
    commit(room);
    return [true];
  }
  if (ci.status !== 'failed') {
    const reason = ci.status === 'none' ? '현재 커밋의 CI 실행 기록이 없습니다.'
      : ci.status === 'pending' ? '현재 커밋의 CI 검사가 진행 중입니다.' : '현재 커밋의 CI 결과를 모두 확인하지 못했습니다.';
    room.messages.push(note('system', reason + ' GitHub Actions에서 결과를 확인한 뒤 다시 실행하세요.', {
      error: true, failure: { kind: 'unknown', retryable: false },
    }));
    commit(room);
    return [false];
  }

  runState.ciCanPush = requestPush && room.fullAccess === true && ci.canPush === true &&
    Boolean(ci.repo && ci.head && ci.branch && !['main', 'master', 'HEAD'].includes(ci.branch));
  const writer = enabled.includes(roomCoordinator) ? roomCoordinator : enabled.includes('codex') ? 'codex' : enabled[0];
  const child = addTask({
    agent: writer,
    title: `CI 자동 수리 · ${ci.branch || 'HEAD'}`,
    instruction: request,
    computerUse: false,
  });
  refresh(`CI 자동 수리 중 · ${agents[writer].name}`);
  const healRes = await turn(writer, 'work', buildHealCiPrompt({
    branch: ci.branch,
    repo: ci.repo,
    head: ci.head,
    failedRun: ci.run,
    logSnippet: ci.logSnippet,
    request,
    canPush: runState.ciCanPush,
  }), { child, canWrite: true });
  mirrorChildReply(child, healRes);

  upsertArtifact(room, {
    kind: 'ci-heal',
    title: `CI 수리 · ${ci.run?.workflowName || ci.branch || 'Actions'}`,
    content: [
      '# CI 자동 수리 보고',
      `- **브랜치**: ${ci.branch}`,
      ci.run?.url ? `- **대상 실행**: ${ci.run.url}` : '',
      `- **수리 결과**: ${healRes.ok ? '완료' : '보류/확인 필요'}`,
    ].filter(Boolean).join('\n'),
    runId: runState.id,
    author: writer,
  });
  commit(room);
  return [healRes.ok];
}
