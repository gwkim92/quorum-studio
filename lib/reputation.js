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

const negativeEvents = new Set(['verifyFail', 'humanRejected', 'rollback']);
const graceDays = 30;
const halfLifeDays = 90;
const dayMs = 24 * 60 * 60 * 1000;

const emptyEvents = () => ({
  verifyPass: 0,
  verifyFail: 0,
  escalationFix: 0,
  critiqueAdopted: 0,
  humanAdopted: 0,
  humanRejected: 0,
  rollback: 0,
});

function normalizeDomain(domain) {
  const d = typeof domain === 'string' ? domain.trim().toLowerCase() : '';
  return d || 'general';
}

function decayScore(score, updatedAt, now = Date.now()) {
  const num = Number.isFinite(Number(score)) ? Number(score) : 0;
  if (!updatedAt || !num) return num;
  const ts = Date.parse(updatedAt);
  if (!Number.isFinite(ts)) return num;
  const ageDays = Math.max(0, (now - ts) / dayMs);
  if (ageDays <= graceDays) return num;
  const decayFactor = Math.pow(0.5, (ageDays - graceDays) / halfLifeDays);
  return num * decayFactor;
}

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

export function getModelReputation(storeData, modelKey, { domain, now = Date.now() } = {}) {
  const key = modelKeyOf({ preferredModel: modelKey });
  const stored = storeData?.reputation?.[key];
  if (!stored || typeof stored !== 'object') {
    return {
      modelId: key,
      weight: 1,
      score: 0,
      domains: {},
      events: emptyEvents(),
      updatedAt: null,
    };
  }
  const rawScore = Number.isFinite(Number(stored.score)) ? Number(stored.score) : 0;
  const decayedGlobal = decayScore(rawScore, stored.updatedAt, now);
  const rawDomains = stored.domains && typeof stored.domains === 'object' ? stored.domains : {};
  const domains = {};
  for (const [k, v] of Object.entries(rawDomains)) {
    if (Number.isFinite(Number(v))) domains[k] = Number(Number(v).toFixed(2));
  }
  const cleanDomain = domain ? normalizeDomain(domain) : '';
  const hasDomain = cleanDomain && Object.hasOwn(domains, cleanDomain);
  const effectiveScore = hasDomain
    ? decayedGlobal * 0.7 + decayScore(domains[cleanDomain], stored.updatedAt, now) * 0.3
    : decayedGlobal;
  return {
    modelId: key,
    weight: weightFromScore(effectiveScore),
    score: Number(rawScore.toFixed(2)),
    domains,
    events: { ...emptyEvents(), ...(stored.events || {}) },
    updatedAt: stored.updatedAt || null,
  };
}

export function recordReputationEvent(storeData, modelKey, eventKind, { domain = 'general', confidence = 'medium' } = {}) {
  if (!storeData || !Object.hasOwn(reputationDeltas, eventKind)) return null;
  const key = modelKeyOf({ preferredModel: modelKey });
  const map = (storeData.reputation ??= {});
  const current = map[key] && typeof map[key] === 'object'
    ? map[key]
    : { modelId: key, score: 0, weight: 1, domains: {}, events: emptyEvents(), updatedAt: null };
  const events = { ...emptyEvents(), ...(current.events || {}) };
  events[eventKind] = (Number(events[eventKind]) || 0) + 1;

  let delta = reputationDeltas[eventKind];
  if (negativeEvents.has(eventKind)) {
    if (confidence === 'high') delta *= 1.5;
    else if (confidence === 'low') delta *= 0.75;
  }

  const clampScore = val => Number(Math.max(-20, Math.min(20, val)).toFixed(2));
  const roundedScore = clampScore((Number(current.score) || 0) + delta);
  const domKey = normalizeDomain(domain);
  const domains = { ...(current.domains && typeof current.domains === 'object' ? current.domains : {}) };
  domains[domKey] = clampScore((Number(domains[domKey]) || 0) + delta);

  const record = {
    modelId: key,
    score: roundedScore,
    weight: weightFromScore(roundedScore),
    domains,
    events,
    updatedAt: new Date().toISOString(),
  };
  map[key] = record;
  return record;
}

export function resetReputation(storeData, modelKey = '') {
  if (!storeData || typeof storeData !== 'object') return [];
  if (!storeData.reputation || typeof storeData.reputation !== 'object') {
    storeData.reputation = {};
    return [];
  }
  const cleanKey = typeof modelKey === 'string' && modelKey.trim()
    ? modelKeyOf({ preferredModel: modelKey })
    : '';
  if (cleanKey) delete storeData.reputation[cleanKey];
  else storeData.reputation = {};
  return listReputation(storeData);
}

export function listReputation(storeData) {
  const map = storeData?.reputation;
  if (!map || typeof map !== 'object') return [];
  return Object.keys(map)
    .map(key => getModelReputation(storeData, key))
    .sort((a, b) => b.weight - a.weight || b.score - a.score || a.modelId.localeCompare(b.modelId));
}
