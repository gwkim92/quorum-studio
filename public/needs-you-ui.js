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
      // 확인 필요(review)의 까닭이 보류 작업이면 작업 패널·대화와 같은 낱말 '보류'로 적습니다.
      label: kind === 'review' && r.held ? '보류' : KIND_LABELS[kind] || '확인 필요',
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

  const signature = JSON.stringify([activeRoomId, items.map(i => [i.id, i.kind, i.name, i.label])]);
  if (container.dataset.signature === signature) {
    container.hidden = false;
    return;
  }
  container.dataset.signature = signature;
  container.hidden = false;

  const head = node('div', 'needs-you-head');
  head.append(
    // 이 묶음이 세는 것은 작업이 아니라 세션입니다(승인·답변·실패·보류가 남은 세션 수).
    node('span', 'needs-you-title', '확인할 세션'),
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
