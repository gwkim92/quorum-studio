// Orca-inspired Needs-You inbox summarizing rooms awaiting approval, reply, plan review, or failure recovery (strict CSP safe).
import { createStatusIcon } from './uistacks-ui.js';

const KIND_PRIORITY = {
  approval: 0,
  reply: 1,
  plan: 2,
  failed: 3,
  review: 4,
};

const KIND_LABELS = {
  approval: '승인 필요',
  reply: '답변 대기',
  plan: '계획 검토',
  failed: '실패',
  review: '확인 필요',
};

export function collectNeedsYouItems(rooms) {
  const items = [];
  for (const r of rooms || []) {
    if (!r || r.demo) continue;
    let kind = '';
    if (r.attention === 'approval' || r.attention === 'reply' || r.attention === 'failed' || r.attention === 'review') {
      kind = r.attention;
    } else if (r.pendingPlan) {
      kind = 'plan';
    }
    if (!kind) continue;
    items.push({
      id: r.id,
      name: r.name || '이름 없는 세션',
      kind,
      priority: KIND_PRIORITY[kind] ?? 9,
      label: KIND_LABELS[kind] || '확인 필요',
    });
  }
  items.sort((a, b) => a.priority - b.priority || a.name.localeCompare(b.name, 'ko'));
  return items;
}

export function renderNeedsYouInbox({ container, rooms, activeRoomId = '', node, onSelectRoom }) {
  if (!container) return;
  const items = collectNeedsYouItems(rooms);
  if (!items.length) {
    container.hidden = true;
    container.dataset.signature = '';
    container.replaceChildren();
    return;
  }

  const signature = JSON.stringify([activeRoomId, items.map(i => [i.id, i.kind, i.name])]);
  if (container.dataset.signature === signature) {
    container.hidden = false;
    return;
  }
  container.dataset.signature = signature;
  container.hidden = false;

  const head = node('div', 'needs-you-head');
  head.append(
    node('span', 'needs-you-title', '확인 필요'),
    node('span', 'needs-you-count', String(items.length)),
  );

  const list = node('div', 'needs-you-list');
  for (const item of items) {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'needs-you-row' + (item.id === activeRoomId ? ' is-selected' : '');
    btn.title = `${item.name} — ${item.label}`;
    btn.append(
      createStatusIcon(item.kind, 13),
      node('span', 'needs-you-name', item.name),
      node('span', 'needs-you-badge', item.label),
    );
    btn.addEventListener('click', () => onSelectRoom?.(item.id));
    list.append(btn);
  }

  container.replaceChildren(head, list);
}
