// Sessions with work that is still open, most urgent first. Looking at one does not take it out.
import { attentionRank, isOpen, sessionStateKey } from './run-state.js';

export function collectNeedsYouItems(rooms = []) {
  return rooms.filter(isOpen)
    .map(room => ({ id: room.id, name: room.name || '이름 없는 세션', kind: sessionStateKey(room) }))
    .sort((a, b) => attentionRank(a.kind) - attentionRank(b.kind) || a.name.localeCompare(b.name, 'ko'));
}
