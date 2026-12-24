// Sessions that wait for the user, most urgent first.
import { attentionRank, needsLook, sessionStateKey } from './run-state.js';

export function collectNeedsYouItems(rooms = []) {
  return rooms.filter(needsLook)
    .map(room => ({ id: room.id, name: room.name || '이름 없는 세션', kind: sessionStateKey(room) }))
    .sort((a, b) => attentionRank(a.kind) - attentionRank(b.kind) || a.name.localeCompare(b.name, 'ko'));
}
