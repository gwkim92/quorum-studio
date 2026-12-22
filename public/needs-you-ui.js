// Sessions that wait for the user: approval, reply, plan review or failure recovery, most urgent first.

const KIND_PRIORITY = {
  approval: 0,
  reply: 1,
  plan: 2,
  failed: 3,
  blocked: 4,
  review: 5,
};

const KIND_LABELS = {
  approval: '승인 필요',
  reply: '답변 대기',
  plan: '계획 검토',
  failed: '실패',
  blocked: '보류',
  review: '확인 필요',
};

export function collectNeedsYouItems(rooms) {
  const items = [];
  for (const r of rooms || []) {
    if (!r || r.demo) continue;
    let kind = '';
    if (['approval', 'reply', 'failed', 'review', 'blocked'].includes(r.attention)) {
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
