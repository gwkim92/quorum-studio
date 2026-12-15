import { agents } from './agents.js';
import { upsertArtifact } from './artifacts.js';
import { snippet } from './collab-protocol.js';
import {
  appendDecisionRecord, canFastPathConsensus, computeQuorumVerdict,
  consensusCritiquePrompt, consensusDraftPrompt, consensusPresets,
  consensusSynthesisPrompt, formatConsensusMarkdown, pickSkepticAgent,
} from './consensus.js';
import {
  extractReviewTarget, gitFileDiff, gitReviewDiff, workspaceFingerprint,
} from './project-changes.js';
import { getModelReputation, modelKeyOf, recordReputationEvent } from './reputation.js';

export async function executeConsensusRun(ctx, overridePreset, overrideParticipants = null) {
  const {
    preset, mentioned, enabled, roomCoordinator, runState, room,
    workspace, request, snapshot, refresh, turn, controller, store, commit,
    limitedAgents = [], note,
  } = ctx;

  const presetId = consensusPresets[overridePreset]
    ? overridePreset
    : consensusPresets[preset] ? preset : 'general';
  const presetCfg = consensusPresets[presetId];
  const baseParticipants = Array.isArray(overrideParticipants) && overrideParticipants.length >= 2
    ? overrideParticipants
    : mentioned.length >= 2 ? mentioned : enabled;
  const limitedSet = new Set(limitedAgents);
  const healthyParticipants = baseParticipants.filter(id => !limitedSet.has(id));
  const participants = !room.demo && healthyParticipants.length >= 2 ? healthyParticipants : baseParticipants;
  if (!room.demo && participants.length < baseParticipants.length && note) {
    const skippedNames = baseParticipants.filter(id => !participants.includes(id)).map(id => agents[id]?.name || id).join('·');
    room.messages.push(note('system', `${skippedNames}이(가) 사용 한도 상태여서 남아 있는 참여자(${participants.map(id => agents[id]?.name || id).join('·')})끼리 정족수 합의를 진행합니다.`));
    commit(room);
  }
  const coordinator = participants.includes(roomCoordinator)
    ? roomCoordinator
    : participants.includes('codex') ? 'codex' : participants[0];
  runState.coordinator = coordinator;
  runState.collaborated = participants.length > 1;
  runState.preset = presetId;

  const fp = !room.demo && workspace
    ? await workspaceFingerprint(workspace).catch(() => ({ isGit: false, head: '', diffHash: '' }))
    : { isGit: false, head: '', diffHash: '' };

  let diffContext = '';
  if (presetId === 'review' && !room.demo && workspace) {
    try {
      const reviewTarget = extractReviewTarget(request);
      const explicitDiff = reviewTarget ? await gitReviewDiff(workspace, reviewTarget) : null;
      if (explicitDiff?.content) {
        diffContext = `[대상: ${explicitDiff.label}]\n${explicitDiff.content}`;
      } else {
        const snap = await snapshot(workspace);
        const dirtyPaths = snap?.files instanceof Map ? [...snap.files.keys()] : [];
        if (dirtyPaths.length) {
          const diffs = (await Promise.all(
            dirtyPaths.slice(0, 8).map(p => gitFileDiff(workspace, p).catch(() => null)),
          )).filter(d => d?.content).map(d => `--- ${d.path} ---\n${snippet(d.content, 1600)}`);
          if (diffs.length) diffContext = snippet(diffs.join('\n\n'), 9000);
        }
      }
    } catch {}
  }

  refresh(`${presetCfg.label} · 1단계 독립 분석 중`);
  const draftResults = await Promise.all(participants.map(id =>
    turn(id, 'consensus-draft', consensusDraftPrompt({ preset: presetId, diffContext }), { visible: false, opinion: true }),
  ));
  controller.signal.throwIfAborted();

  const observedModels = new Map();
  for (const r of draftResults) {
    if (r.model?.id) observedModels.set(r.id, r.model);
  }

  const drafts = draftResults
    .filter(r => r.ok && r.consensusDraft)
    .map(r => ({ agent: r.id, ...r.consensusDraft }));

  const fastPath = canFastPathConsensus(drafts, { preset: presetId });
  let skepticId = '';
  let voteResults = [];
  let rawVotes = [];
  let rounds = 1;
  if (!fastPath && drafts.length >= 2) {
    rounds = 2;
    skepticId = pickSkepticAgent(participants, drafts, { preset: presetId, coordinator });
    refresh(`${presetCfg.label} · 2단계 교차 반박${skepticId ? ` (${agents[skepticId]?.name || skepticId} Skeptic)` : ''} · 투표 중`);
    const critiqueEligible = participants.filter(id => drafts.some(d => d.agent === id) || draftResults.find(r => r.id === id)?.ok);
    voteResults = await Promise.all((critiqueEligible.length ? critiqueEligible : participants).map(id =>
      turn(id, 'consensus-critique', consensusCritiquePrompt({
        preset: presetId,
        peerDrafts: drafts,
        selfId: id,
        isSkeptic: id === skepticId,
      }), { visible: false, opinion: true }),
    ));
    controller.signal.throwIfAborted();
    for (const r of voteResults) {
      if (r.model?.id) observedModels.set(r.id, r.model);
    }
    rawVotes = voteResults
      .filter(r => r.ok && r.consensusVote)
      .map(r => ({ agent: r.id, ...r.consensusVote }));
  }
  if (!rawVotes.length && drafts.length) {
    rawVotes = drafts.map(d => ({
      agent: d.agent,
      vote: d.stance,
      confidence: 'medium',
      summary: d.summary,
      critiques: d.risks || [],
      conditions: d.recommendation ? [d.recommendation] : [],
    }));
  }

  const weightedVotes = rawVotes.map(v => {
    const modelKey = modelKeyOf({
      model: observedModels.get(v.agent) || room.models?.[v.agent],
      preferredModel: room.preferredModels?.[v.agent],
      agent: v.agent,
    });
    const rep = getModelReputation(store.data, modelKey, { domain: presetId });
    return {
      ...v,
      modelId: modelKey,
      weight: rep.weight,
      isSkeptic: v.agent === skepticId,
    };
  });

  const verdict = computeQuorumVerdict(weightedVotes, { preset: presetId, fastPath, skeptic: skepticId });
  refresh(`${presetCfg.label} · 최종 정족수 판정 정리 중`);
  const synthResult = await turn(coordinator, 'consensus-synthesize', consensusSynthesisPrompt({
    preset: presetId,
    verdict,
    drafts,
  }));

  const synth = synthResult.consensusSynthesis || {
    conclusion: synthResult.text || verdict.statusLabel,
    actionItems: [],
    openConflicts: verdict.dissenters.map(d => `${agents[d.agent]?.name || d.agent}: ${d.reason}`),
    adoptedCritiqueAgents: [],
  };
  const conclusion = synth.conclusion || synthResult.text || verdict.statusLabel;
  const actionItems = synth.actionItems || [];
  const openConflicts = synth.openConflicts?.length
    ? synth.openConflicts
    : verdict.dissenters.map(d => `${agents[d.agent]?.name || d.agent}: ${d.reason}`);

  if (!room.demo && rounds === 2) {
    const adoptedAgents = Array.isArray(synth.adoptedCritiqueAgents) ? synth.adoptedCritiqueAgents : [];
    const stopwords = new Set([
      '확인', '추가', '필요', '검증', '수정', '구현', '테스트', '문제', '부분', '처리', '사용', '경우', '가능',
      'the', 'and', 'for', 'with', 'this', 'that', 'from', 'add', 'fix', 'check', 'test', 'use', 'make',
    ]);
    const finalCorpus = [conclusion, ...actionItems, ...openConflicts].join(' ').toLowerCase();
    const rewarded = new Set();
    for (const v of verdict.votes) {
      if (rewarded.has(v.modelId)) continue;
      const hasCritique = (v.conditions?.length || 0) + (v.critiques?.length || 0) > 0;
      if (!hasCritique) continue;
      let adopted = false;
      if (adoptedAgents.length > 0) {
        adopted = adoptedAgents.includes(v.agent);
      } else if (v.vote !== 'approve' || v.isSkeptic) {
        const tokens = [...new Set(
          [...(v.conditions || []), ...(v.critiques || [])]
            .flatMap(t => String(t).toLowerCase().split(/[\s,.:;!?()[\]{}"'`/\\]+/u))
            .filter(w => w.length >= 3 && !stopwords.has(w)),
        )];
        let matches = 0;
        for (const tok of tokens) {
          if (finalCorpus.includes(tok)) matches += 1;
        }
        adopted = matches >= 2;
      }
      if (adopted) {
        recordReputationEvent(store.data, v.modelId, 'critiqueAdopted', { domain: presetId, confidence: v.confidence });
        rewarded.add(v.modelId);
      }
    }
  }

  const quorumData = {
    ...verdict,
    presetLabel: presetCfg.label,
    conclusion,
    actionItems,
    openConflicts,
    rounds,
    requestText: snippet(request, 600),
    gitHead: fp.head,
    diffHash: fp.diffHash,
  };

  const record = appendDecisionRecord(room, {
    type: 'verdict',
    runId: runState.id,
    messageId: synthResult.entry?.id || '',
    gitHead: fp.head,
    diffHash: fp.diffHash,
    ...quorumData,
  });
  if (record) {
    quorumData.recordId = record.id;
    quorumData.seq = record.seq;
    quorumData.contentHash = record.contentHash;
    quorumData.prevHash = record.prevHash;
    quorumData.decidedAt = record.createdAt;
  }

  if (synthResult.entry) {
    synthResult.entry.quorum = quorumData;
    synthResult.entry.coordinator = true;
    const reviewedBy = [...new Set(weightedVotes.map(v => v.agent))];
    if (reviewedBy.length) synthResult.entry.reviewedBy = reviewedBy;
  }
  upsertArtifact(room, {
    kind: 'consensus',
    title: `${presetCfg.label} · ${verdict.statusLabel}`,
    content: formatConsensusMarkdown(quorumData),
    runId: runState.id,
    author: coordinator,
  });
  if (synthResult.ok && drafts.length >= 1) {
    for (const item of [...draftResults, ...voteResults]) {
      if (item && !item.ok && item.failure?.quotaLimited) item.recoveredByHandoff = true;
    }
    if (![...draftResults, ...voteResults].some(item => item && !item.ok && !item.recoveredByHandoff)) {
      delete runState.lastErrorClass;
      delete runState.usageLimitResetAt;
    }
  }
  commit(room);
  return [...draftResults, ...voteResults, synthResult].map(item => Boolean(item.ok || item.recoveredByHandoff));
}
