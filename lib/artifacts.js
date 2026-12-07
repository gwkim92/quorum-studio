// 방별 고정 아티팩트(계획·검증 리포트·교차 리뷰·작업 요약) 저장소 헬퍼입니다.
import { randomUUID } from 'node:crypto';

export const artifactKinds = Object.freeze(['plan', 'verify', 'review', 'summary', 'consensus', 'ship', 'ci-heal']);
const maxArtifacts = 12;
const maxContentChars = 8000;

export function upsertArtifact(room, { kind, title, content, runId = '', author = 'system' } = {}) {
  if (!room || !artifactKinds.includes(kind) || typeof content !== 'string' || !content.trim()) return null;
  const list = (room.artifacts ??= []);
  const cleanTitle = String(title || kind).replace(/\s+/gu, ' ').trim().slice(0, 120) || kind;
  const trimmed = content.trim();
  const clipped = trimmed.length > maxContentChars ? trimmed.slice(0, maxContentChars - 1) + '…' : trimmed;
  const now = new Date().toISOString();

  const existing = runId
    ? list.find(item => item.kind === kind && item.runId === runId && item.title === cleanTitle)
    : null;
  if (existing) {
    existing.content = clipped;
    existing.updatedAt = now;
    existing.author = author;
    return existing;
  }

  const entry = {
    id: randomUUID(),
    kind,
    title: cleanTitle,
    content: clipped,
    ...(runId && { runId }),
    author,
    updatedAt: now,
  };
  list.unshift(entry);
  if (list.length > maxArtifacts) list.length = maxArtifacts;
  return entry;
}

export function removeArtifact(room, id) {
  if (!room || !Array.isArray(room.artifacts) || typeof id !== 'string' || !id) return false;
  const index = room.artifacts.findIndex(item => item.id === id);
  if (index === -1) return false;
  room.artifacts.splice(index, 1);
  return true;
}
