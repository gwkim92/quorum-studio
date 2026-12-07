// 3-AI 정족수 합의 프로토콜(독립 초안 -> 적대적 교차 반박/투표 -> 가중 정족수 판정 + SHA-256 결정 체인)입니다.
import { createHash, randomUUID } from 'node:crypto';
import { agents, agentIds } from './agents.js';
import { withBrief } from './room-brief.js';

export const consensusPresets = Object.freeze({
  general: Object.freeze({
    id: 'general',
    command: 'consensus',
    label: '정족수 합의',
    shortLabel: '합의',
    description: '3-AI 독립 판단 → 교차 반박 → 정족수 판정',
    placeholder: '검증하거나 결정을 내릴 주제를 입력하세요',
    draftFocus: '핵심 판단, 근거, 리스크, 권장안을 다른 모델과 무관하게 독립적으로 제시하세요.',
  }),
  review: Object.freeze({
    id: 'review',
    command: 'review',
    label: '코드 · Diff 리뷰',
    shortLabel: '코드 리뷰',
    description: '현재 변경 Diff·코드를 보안/버그/성능 관점으로 교차 검증 후 머지 판정',
    placeholder: '리뷰할 변경 사항이나 집중 점검할 파일/포인트를 입력하세요 (비우면 현재 Git Diff 자동 검토)',
    draftFocus: '보안 취약점, 버그·회귀 위험, 경계 조건, 테스트 누락을 중심으로 검증하고 머지 가능 여부를 판정하세요.',
  }),
  architecture: Object.freeze({
    id: 'architecture',
    command: 'arch',
    label: '아키텍처 설계 검증',
    shortLabel: '설계 검증',
    description: '확장성·장애·운영 트레이드오프 반박 후 결정안(ADR) 도출',
    placeholder: '검증할 아키텍처 설계안, 기술 선택, 트레이드오프를 입력하세요',
    draftFocus: '확장성, 단일 장애점, 데이터 일관성, 운영 복잡도, 더 단순한 대안을 중심으로 검증하세요.',
  }),
  redteam: Object.freeze({
    id: 'redteam',
    command: 'redteam',
    label: '기획서 · 스펙 레드팀',
    shortLabel: '레드팀',
    description: '모호한 요구사항·엣지케이스·실패 시나리오 집중 공격',
    placeholder: '공격적으로 검증할 기획서, 스펙, 정책이나 가설을 입력하세요',
    draftFocus: '요구사항의 모호함, 숨은 가정, 실패 시나리오, 비용/보안 함정, 사용자 이탈 요인을 공격적으로 찾아내세요.',
  }),
});

export const consensusPresetIds = Object.freeze(Object.keys(consensusPresets));

export const builtInConsensusCommands = Object.freeze(
  Object.values(consensusPresets).map(p => Object.freeze({
    name: p.command,
    description: p.description,
    mode: 'consensus',
    preset: p.id,
    builtIn: true,
    source: 'built-in',
  })),
);

const commandToPreset = Object.freeze(
  Object.fromEntries(Object.values(consensusPresets).map(p => [p.command, p.id])),
);

export function matchConsensusSlash(rawText) {
  if (typeof rawText !== 'string') return null;
  const trimmed = rawText.trim();
  const match = /^\/(consensus|review|arch|redteam)(?:\s+([\s\S]*))?$/iu.exec(trimmed);
  if (!match) return null;
  const cmd = match[1].toLowerCase();
  const preset = commandToPreset[cmd];
  if (!preset) return null;
  const rest = (match[2] || '').trim();
  const defaultBody = preset === 'review'
    ? '현재 프로젝트 변경 사항(Git Diff)을 코드 리뷰하고 머지 가능 여부를 판정하세요.'
    : `${consensusPresets[preset].label} 관점에서 아래 요청을 검토해 주세요.`;
  return {
    preset,
    command: cmd,
    bodyText: (rest || defaultBody).slice(0, 9000),
  };
}

export const consensusDraftSchema = {
  type: 'object',
  additionalProperties: false,
  required: ['stance', 'summary', 'risks', 'recommendation'],
  properties: {
    stance: { type: 'string', enum: ['approve', 'concern', 'block'] },
    summary: { type: 'string' },
    risks: { type: 'array', items: { type: 'string' } },
    recommendation: { type: 'string' },
  },
};

export const consensusVoteSchema = {
  type: 'object',
  additionalProperties: false,
  required: ['vote', 'confidence', 'summary', 'critiques', 'conditions'],
  properties: {
    vote: { type: 'string', enum: ['approve', 'concern', 'block'] },
    confidence: { type: 'string', enum: ['high', 'medium', 'low'] },
    summary: { type: 'string' },
    critiques: { type: 'array', items: { type: 'string' } },
    conditions: { type: 'array', items: { type: 'string' } },
  },
};

export const consensusSynthesisSchema = withBrief({
  type: 'object',
  additionalProperties: false,
  required: ['conclusion', 'actionItems', 'openConflicts', 'adoptedCritiqueAgents'],
  properties: {
    conclusion: { type: 'string' },
    actionItems: { type: 'array', items: { type: 'string' } },
    openConflicts: { type: 'array', items: { type: 'string' } },
    adoptedCritiqueAgents: { type: 'array', items: { type: 'string', enum: ['anti', 'claude', 'codex'] } },
  },
});

const validStances = new Set(['approve', 'concern', 'block']);
const validConfidences = new Set(['high', 'medium', 'low']);

function cleanText(value, max = 1200) {
  const s = typeof value === 'string' ? value.replace(/\s+/gu, ' ').trim() : '';
  return s.length > max ? s.slice(0, max - 1) + '…' : s;
}

function cleanList(list, { maxItems = 10, maxChars = 1000 } = {}) {
  const out = [];
  const seen = new Set();
  for (const item of Array.isArray(list) ? list : []) {
    const cleaned = cleanText(item, maxChars);
    if (!cleaned || seen.has(cleaned.toLowerCase())) continue;
    seen.add(cleaned.toLowerCase());
    out.push(cleaned);
    if (out.length >= maxItems) break;
  }
  return out;
}

function tryJson(text) {
  if (typeof text !== 'string') return null;
  const trimmed = text.trim();
  const fenced = /^```(?:json)?\s*([\s\S]*?)\s*```$/iu.exec(trimmed);
  const candidate = fenced ? fenced[1].trim() : trimmed;
  try {
    const parsed = JSON.parse(candidate);
    if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) return parsed;
  } catch {}
  const objMatch = /\{[\s\S]*\}/u.exec(candidate);
  if (objMatch) {
    try {
      const parsed = JSON.parse(objMatch[0]);
      if (parsed && typeof parsed === 'object' && !Array.isArray(parsed)) return parsed;
    } catch {}
  }
  return null;
}

function inferStanceFromText(text) {
  const s = String(text || '').toLowerCase();
  if (/\bblock\b|반대|차단|불가|reject|치명적\s*결함/u.test(s)) return 'block';
  if (/\bconcern\b|조건부|보완|우려|주의|검토\s*필요/u.test(s)) return 'concern';
  return 'approve';
}

export function parseConsensusDraft(text) {
  const parsed = tryJson(text);
  if (parsed) {
    const stance = validStances.has(parsed.stance) ? parsed.stance : inferStanceFromText(parsed.summary || text);
    const summary = cleanText(parsed.summary || parsed.recommendation || text, 2400) || '핵심 입장을 요약하지 못했습니다.';
    return {
      stance,
      summary,
      risks: cleanList(parsed.risks, { maxItems: 8, maxChars: 800 }),
      recommendation: cleanText(parsed.recommendation, 1500),
      structured: true,
    };
  }
  return {
    stance: inferStanceFromText(text),
    summary: cleanText(text, 2400) || '응답 없음',
    risks: [],
    recommendation: '',
    structured: false,
  };
}

export function parseConsensusVote(text) {
  const parsed = tryJson(text);
  if (parsed) {
    const rawVote = parsed.vote ?? parsed.stance;
    const vote = validStances.has(rawVote) ? rawVote : inferStanceFromText(parsed.summary || text);
    const confidence = validConfidences.has(parsed.confidence) ? parsed.confidence : 'medium';
    const summary = cleanText(parsed.summary || text, 2000) || '판정 요약 없음';
    return {
      vote,
      confidence,
      summary,
      critiques: cleanList(parsed.critiques, { maxItems: 8, maxChars: 800 }),
      conditions: cleanList(parsed.conditions, { maxItems: 8, maxChars: 800 }),
      structured: true,
    };
  }
  return {
    vote: inferStanceFromText(text),
    confidence: 'low',
    summary: cleanText(text, 2000) || '응답 없음',
    critiques: [],
    conditions: [],
    structured: false,
  };
}

export function parseConsensusSynthesis(text) {
  const parsed = tryJson(text);
  if (parsed) {
    const adopted = Array.isArray(parsed.adoptedCritiqueAgents)
      ? [...new Set(parsed.adoptedCritiqueAgents.filter(id => agentIds.includes(id)))]
      : [];
    return {
      conclusion: typeof parsed.conclusion === 'string' && parsed.conclusion.trim()
        ? parsed.conclusion.trim().slice(0, 12000)
        : cleanText(parsed.message || text, 8000),
      actionItems: cleanList(parsed.actionItems, { maxItems: 10, maxChars: 1500 }),
      openConflicts: cleanList(parsed.openConflicts, { maxItems: 10, maxChars: 1000 }),
      adoptedCritiqueAgents: adopted,
      brief: parsed.brief || null,
      structured: true,
    };
  }
  return {
    conclusion: typeof text === 'string' ? text.trim().slice(0, 12000) : '',
    actionItems: [],
    openConflicts: [],
    adoptedCritiqueAgents: [],
    brief: null,
    structured: false,
  };
}

export function canFastPathConsensus(drafts, { preset = 'general' } = {}) {
  if (preset === 'redteam' || !Array.isArray(drafts) || drafts.length < 2) return false;
  return drafts.every(d => d && d.stance === 'approve' && (!Array.isArray(d.risks) || d.risks.length === 0));
}

export function pickSkepticAgent(participants, drafts = [], { preset = 'general', coordinator = '' } = {}) {
  if (!Array.isArray(participants) || participants.length < 2) return '';
  const dissenter = drafts.find(d => d && (d.stance === 'block' || d.stance === 'concern') && d.agent !== coordinator)
    || drafts.find(d => d && (d.stance === 'block' || d.stance === 'concern'));
  if (dissenter?.agent && participants.includes(dissenter.agent)) return dissenter.agent;
  return participants.find(id => id !== coordinator) || participants[0] || '';
}

function clampWeight(value) {
  const n = Number(value);
  if (!Number.isFinite(n) || n <= 0) return 1;
  return Number(Math.max(0.5, Math.min(2.0, n)).toFixed(2));
}

export function computeQuorumVerdict(votes, { preset = 'general', fastPath = false, skeptic = '' } = {}) {
  const list = Array.isArray(votes)
    ? votes.filter(v => v && v.agent && validStances.has(v.vote))
    : [];
  const total = list.length;
  const counts = { approve: 0, concern: 0, block: 0, total };
  const dissenters = [];
  const allConditions = [];
  const allCritiques = [];

  let approveWeight = 0;
  let concernWeight = 0;
  let blockWeight = 0;
  const normalized = list.map(v => {
    const w = clampWeight(v.weight ?? 1);
    counts[v.vote] += 1;
    if (v.vote === 'approve') approveWeight += w;
    else if (v.vote === 'concern') concernWeight += w;
    else blockWeight += w;
    if (v.vote !== 'approve') {
      dissenters.push({ agent: v.agent, modelId: v.modelId || v.agent, weight: w, vote: v.vote, reason: cleanText(v.summary, 800) });
    }
    for (const c of v.conditions || []) allConditions.push(c);
    for (const cr of v.critiques || []) allCritiques.push(cr);
    return {
      agent: v.agent,
      name: agents[v.agent]?.name || v.agent,
      modelId: cleanText(v.modelId || v.agent, 80),
      weight: w,
      isSkeptic: Boolean(v.isSkeptic || (skeptic && v.agent === skeptic)),
      vote: v.vote,
      confidence: validConfidences.has(v.confidence) ? v.confidence : 'medium',
      summary: cleanText(v.summary, 1500),
      critiques: cleanList(v.critiques, { maxItems: 6, maxChars: 800 }),
      conditions: cleanList(v.conditions, { maxItems: 6, maxChars: 800 }),
    };
  });

  const round2 = x => Number(x.toFixed(2));
  const totalWeight = round2(approveWeight + concernWeight + blockWeight);
  approveWeight = round2(approveWeight);
  concernWeight = round2(concernWeight);
  blockWeight = round2(blockWeight);
  const weightThreshold = totalWeight > 0 ? round2((totalWeight * 2) / 3) : 0;
  const approvePercent = totalWeight > 0 ? Math.round((approveWeight / totalWeight) * 100) : 0;
  const hasCustomWeights = normalized.some(v => Math.abs(v.weight - 1) > 0.001);

  const threshold = total > 0 ? Math.max(1, Math.ceil((total * 2) / 3)) : 0;
  let status = 'deadlock';
  let statusLabel = '판정 불가';
  if (total > 0) {
    const meetsQuorum = approveWeight + 1e-6 >= weightThreshold;
    if (counts.block > 0 && !meetsQuorum) {
      status = 'deadlock';
      statusLabel = '합의 불성립 · 차단';
    } else if (counts.block > 0 && meetsQuorum) {
      status = 'conditional';
      statusLabel = '조건부 합의 · 반대 의견 존재';
    } else if (counts.approve === total) {
      status = 'reached';
      statusLabel = fastPath ? '만장일치 합의 (Fast-Path)' : '만장일치 합의';
    } else if (meetsQuorum) {
      status = 'reached';
      statusLabel = hasCustomWeights ? '가중 정족수 합의' : '정족수 합의';
    } else {
      status = 'conditional';
      statusLabel = '조건부 합의 · 보완 필요';
    }
  }

  return {
    preset: consensusPresets[preset] ? preset : 'general',
    status,
    statusLabel,
    fastPath: Boolean(fastPath),
    skeptic: skeptic || normalized.find(v => v.isSkeptic)?.agent || '',
    threshold,
    quorumCount: counts.approve,
    counts,
    weights: {
      totalWeight,
      approveWeight,
      concernWeight,
      blockWeight,
      weightThreshold,
      approvePercent,
    },
    votes: normalized,
    dissenters,
    conditions: cleanList(allConditions, { maxItems: 10, maxChars: 800 }),
    critiques: cleanList(allCritiques, { maxItems: 10, maxChars: 800 }),
  };
}

export function canonicalJson(value) {
  if (value === null || typeof value !== 'object') return JSON.stringify(value);
  if (Array.isArray(value)) return '[' + value.map(v => canonicalJson(v === undefined ? null : v)).join(',') + ']';
  const keys = Object.keys(value).filter(k => value[k] !== undefined).sort();
  return '{' + keys.map(k => JSON.stringify(k) + ':' + canonicalJson(value[k])).join(',') + '}';
}

export function sha256Hex(text) {
  return createHash('sha256').update(String(text || '')).digest('hex');
}

export function appendDecisionRecord(room, payload = {}) {
  if (!room || typeof room !== 'object') return null;
  const chain = (room.decisionChain ??= []);
  const prev = chain.at(-1);
  const seq = (prev?.seq || 0) + 1;
  const prevHash = prev?.contentHash || 'GENESIS';
  const body = {
    id: payload.id || randomUUID(),
    seq,
    type: payload.type === 'human-decision' ? 'human-decision' : 'verdict',
    prevHash,
    createdAt: payload.createdAt || new Date().toISOString(),
    runId: payload.runId || '',
    messageId: payload.messageId || '',
    preset: payload.preset || 'general',
    status: payload.status || 'deadlock',
    statusLabel: payload.statusLabel || '',
    fastPath: Boolean(payload.fastPath),
    skeptic: payload.skeptic || '',
    gitHead: payload.gitHead || '',
    diffHash: payload.diffHash || '',
    counts: payload.counts || { approve: 0, concern: 0, block: 0, total: 0 },
    weights: payload.weights || null,
    votes: Array.isArray(payload.votes) ? payload.votes : [],
    dissenters: Array.isArray(payload.dissenters) ? payload.dissenters : [],
    conclusion: String(payload.conclusion || '').slice(0, 6000),
    actionItems: Array.isArray(payload.actionItems) ? payload.actionItems : [],
    openConflicts: Array.isArray(payload.openConflicts) ? payload.openConflicts : [],
    humanDecision: payload.humanDecision || null,
  };
  const contentHash = sha256Hex(canonicalJson(body));
  const record = { ...body, contentHash };
  chain.push(record);
  if (chain.length > 100) chain.splice(0, chain.length - 100);
  return record;
}

export function verifyDecisionChain(chain) {
  if (!Array.isArray(chain) || !chain.length) {
    return { valid: true, length: 0, brokenAt: null, latestHash: 'GENESIS' };
  }
  for (let i = 0; i < chain.length; i += 1) {
    const rec = chain[i];
    if (!rec || typeof rec !== 'object' || typeof rec.contentHash !== 'string') {
      return { valid: false, length: chain.length, brokenAt: i, latestHash: '' };
    }
    const { contentHash, ...body } = rec;
    const expected = sha256Hex(canonicalJson(body));
    if (expected !== contentHash) {
      return { valid: false, length: chain.length, brokenAt: i, latestHash: '' };
    }
    if (i === 0 && rec.seq === 1 && rec.prevHash !== 'GENESIS') {
      return { valid: false, length: chain.length, brokenAt: 0, latestHash: '' };
    }
    if (i > 0 && rec.prevHash !== chain[i - 1].contentHash) {
      return { valid: false, length: chain.length, brokenAt: i, latestHash: '' };
    }
  }
  return { valid: true, length: chain.length, brokenAt: null, latestHash: chain.at(-1).contentHash };
}

const voteLabels = { approve: '찬성', concern: '조건부', block: '반대' };

export function formatConsensusMarkdown(quorum) {
  if (!quorum) return '';
  const presetLabel = quorum.presetLabel || consensusPresets[quorum.preset]?.label || '정족수 합의';
  const weightLine = quorum.weights?.totalWeight
    ? `- 가중 정족수: 찬성 가중치 ${quorum.weights.approveWeight}/${quorum.weights.totalWeight} (${quorum.weights.approvePercent}%, 기준 ${quorum.weights.weightThreshold}) · 인원 ${quorum.counts.approve}/${quorum.counts.total} (조건부 ${quorum.counts.concern} · 반대 ${quorum.counts.block})`
    : `- 정족수 판정: ${quorum.counts.approve}/${quorum.counts.total} 찬성 (기준 ${quorum.threshold}명 · 조건부 ${quorum.counts.concern} · 반대 ${quorum.counts.block})`;
  const lines = [
    `# ${presetLabel} · ${quorum.statusLabel}`,
    weightLine,
    ...(quorum.contentHash ? [`- 결정 체인 해시: \`#${quorum.seq || 1} sha256:${quorum.contentHash.slice(0, 12)}\` (이전: \`${String(quorum.prevHash || 'GENESIS').slice(0, 12)}\`)`] : []),
    '',
    '## 에이전트별 투표',
    ...(quorum.votes || []).map(v => {
      const tag = [v.modelId || v.agent, `×${v.weight ?? 1}`, v.isSkeptic ? 'Skeptic' : ''].filter(Boolean).join(' · ');
      return `- **${v.name || v.agent}** (${tag}) [${voteLabels[v.vote] || v.vote} · 신뢰도 ${v.confidence}]: ${v.summary}`;
    }),
  ];
  if (quorum.conclusion) {
    lines.push('', '## 합의 결론', quorum.conclusion);
  }
  if (quorum.actionItems?.length) {
    lines.push('', '## 권장 실행 항목', ...quorum.actionItems.map(item => `- ${item}`));
  }
  if (quorum.openConflicts?.length) {
    lines.push('', '## 남은 쟁점 · 소수 의견', ...quorum.openConflicts.map(item => `- ${item}`));
  }
  if (quorum.humanDecision) {
    lines.push('', '## 사용자 최종 의결', `- 결정: ${quorum.humanDecision.decision}${quorum.humanDecision.note ? ` — ${quorum.humanDecision.note}` : ''}`);
  }
  return lines.join('\n');
}

export function consensusDraftPrompt({ preset = 'general', diffContext = '' } = {}) {
  const cfg = consensusPresets[preset] || consensusPresets.general;
  return [
    `[Quorum 합의 프로토콜 · 1단계 독립 분석 (${cfg.label})]`,
    '지금은 다른 참여자의 의견을 보기 전입니다. 동조 편향 없이 철저히 독립적인 1차 판정을 내리세요.',
    cfg.draftFocus,
    '빈 칭찬이나 모호한 일반론을 금지합니다. 구체적 근거, 파일/모듈/시나리오, 리스크를 제시하세요.',
    '파일을 수정하거나 외부 명령을 실행하지 말고 읽기/분석만 수행한 뒤 JSON 스키마에 맞춰 응답하세요.',
    diffContext ? `현재 프로젝트 변경 Diff 참고:\n${diffContext}` : '',
  ].filter(Boolean).join('\n\n');
}

export function consensusCritiquePrompt({ preset = 'general', peerDrafts = [], selfId = '', isSkeptic = false } = {}) {
  const cfg = consensusPresets[preset] || consensusPresets.general;
  const list = Array.isArray(peerDrafts) ? peerDrafts : [];
  const selfIdx = list.findIndex(d => d.agent === selfId);
  const rotated = selfIdx > 0
    ? [...list.slice(selfIdx + 1), ...list.slice(0, selfIdx + 1)]
    : selfIdx === 0 && list.length > 1
      ? [...list.slice(1), list[0]]
      : list;
  const labels = ['A', 'B', 'C', 'D', 'E'];
  let peerCounter = 0;
  const serialized = rotated.map(d => ({
    participant: d.agent === selfId ? '본인 초안' : `참여자 ${labels[peerCounter++] || peerCounter}`,
    stance: d.stance,
    summary: d.summary,
    risks: d.risks,
    recommendation: d.recommendation,
  }));
  return [
    `[Quorum 합의 프로토콜 · 2단계 적대적 교차 반박 및 최종 투표 (${cfg.label})]`,
    isSkeptic
      ? '[지정 반박자(Designated Skeptic) 임무] 이번 라운드에서 당신은 공식 반박자입니다. 다수가 찬성하더라도 반드시 최악의 실패 시나리오·보안/엣지케이스·반례를 최소 1개 이상 critiques에 구체적으로 제기하세요.'
      : '',
    '규칙: "좋은 의견입니다", "동의합니다" 같은 단순 동조나 칭찬을 금지합니다.',
    '참여자 라벨(A/B)에 구애받지 말고, 다른 참여자(및 자신의 1단계 초안)가 놓친 허점, 반례, 보안/운영/성능 결함, 과도한 복잡성만 날카롭게 지적하세요(critiques).',
    '타당한 치명적 반박이 있었다면 1단계 입장을 그대로 고수하지 말고 vote(approve/concern/block)와 conditions를 객관적으로 수정해 투표하세요.',
    `익명화된 1단계 초안:\n${JSON.stringify(serialized, null, 2)}`,
    '읽기 전용으로 JSON 스키마(vote, confidence, summary, critiques, conditions)에 맞춰 응답하세요.',
  ].filter(Boolean).join('\n\n');
}

export function consensusSynthesisPrompt({ preset = 'general', verdict, drafts = [] } = {}) {
  const cfg = consensusPresets[preset] || consensusPresets.general;
  const weightNote = verdict.weights?.totalWeight
    ? `, 가중치 ${verdict.weights.approveWeight}/${verdict.weights.totalWeight} (${verdict.weights.approvePercent}%)`
    : '';
  return [
    `[Quorum 합의 프로토콜 · 3단계 최종 판정 정리 (${cfg.label})]`,
    `결정론적 투표 집계 결과: ${verdict.statusLabel} (찬성 ${verdict.counts.approve}/${verdict.counts.total}${weightNote}, 정족수 기준 ${verdict.threshold}, 조건부 ${verdict.counts.concern}, 반대 ${verdict.counts.block}).`,
    '규칙: 장황한 서론이나 참여자 칭찬 없이 결론(conclusion), 바로 실행할 항목(actionItems), 해소되지 않은 반대/소수 의견(openConflicts)만 날카롭게 정리하세요.',
    '2라운드 반박·전제 조건이 실제로 결론이나 실행 항목에 채택된 참여자 ID만 adoptedCritiqueAgents(예: ["claude"])에 기록하세요. 실질적 반박 채택이 없으면 빈 배열([])을 반환하세요.',
    '투표 집계 결과(statusLabel/찬성 수/가중치)를 임의로 뒤집지 마세요. 반대/조건부 의견이 있으면 openConflicts에 반드시 남기세요.',
    `2단계 투표 및 교차 반박 데이터:\n${JSON.stringify(verdict.votes, null, 2)}`,
    drafts.length ? `1단계 초안 리스크 요약:\n${JSON.stringify(drafts.map(d => ({ agent: d.agent, risks: d.risks })), null, 2)}` : '',
    'JSON 스키마(conclusion, actionItems, openConflicts, adoptedCritiqueAgents, brief)에 맞춰 응답하세요.',
  ].filter(Boolean).join('\n\n');
}
