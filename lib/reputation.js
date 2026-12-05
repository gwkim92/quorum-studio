// 모델 ID 단위 동적 평판·가중치 계산기입니다(벤더명이 아닌 실제 관측된 model.id 기준).

export const reputationDeltas = Object.freeze({
  verifyPass: 0.8,
  escalationFix: 1.2,
  critiqueAdopted: 0.7,
  humanAdopted: 1.0,
  verifyFail: -0.7,
  humanRejected: -0.8,
  rollback: -1.2,
});

const emptyEvents = () => ({
  verifyPass: 0,
  verifyFail: 0,
  escalationFix: 0,
  critiqueAdopted: 0,
  humanAdopted: 0,
  humanRejected: 0,
  rollback: 0,
});

export function modelKeyOf({ model, preferredModel, agent } = {}) {
  const raw = (typeof model?.id === 'string' && model.id.trim())
    || (typeof preferredModel === 'string' && preferredModel.trim())
    || (typeof agent === 'string' && agent.trim())
    || 'unknown';
  return raw.trim().toLowerCase().slice(0, 80);
}

export function weightFromScore(score) {
  const numeric = Number.isFinite(Number(score)) ? Number(score) : 0;
  return Number(Math.max(0.5, Math.min(2.0, 1 + Math.tanh(numeric / 6) * 0.85)).toFixed(2));
}

export function getModelReputation(storeData, modelKey) {
  const key = modelKeyOf({ preferredModel: modelKey });
  const stored = storeData?.reputation?.[key];
  if (!stored || typeof stored !== 'object') {
    return {
      modelId: key,
      weight: 1,
      score: 0,
      events: emptyEvents(),
      updatedAt: null,
    };
  }
  const score = Number.isFinite(Number(stored.score)) ? Number(stored.score) : 0;
  return {
    modelId: key,
    weight: weightFromScore(score),
    score: Number(score.toFixed(2)),
    events: { ...emptyEvents(), ...(stored.events || {}) },
    updatedAt: stored.updatedAt || null,
  };
}

export function recordReputationEvent(storeData, modelKey, eventKind) {
  if (!storeData || !Object.hasOwn(reputationDeltas, eventKind)) return null;
  const key = modelKeyOf({ preferredModel: modelKey });
  const map = (storeData.reputation ??= {});
  const current = map[key] && typeof map[key] === 'object'
    ? map[key]
    : { modelId: key, score: 0, weight: 1, events: emptyEvents(), updatedAt: null };
  const events = { ...emptyEvents(), ...(current.events || {}) };
  events[eventKind] = (Number(events[eventKind]) || 0) + 1;
  const nextScore = Math.max(-20, Math.min(20, (Number(current.score) || 0) + reputationDeltas[eventKind]));
  const roundedScore = Number(nextScore.toFixed(2));
  const record = {
    modelId: key,
    score: roundedScore,
    weight: weightFromScore(roundedScore),
    events,
    updatedAt: new Date().toISOString(),
  };
  map[key] = record;
  return record;
}

export function listReputation(storeData) {
  const map = storeData?.reputation;
  if (!map || typeof map !== 'object') return [];
  return Object.keys(map)
    .map(key => getModelReputation(storeData, key))
    .sort((a, b) => b.weight - a.weight || b.score - a.score || a.modelId.localeCompare(b.modelId));
}
