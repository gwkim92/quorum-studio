// Provider plans are advisory. Only Quorum's own result protocol can complete a step.
const clean = value => typeof value === 'string' ? value.replace(/\s+/gu, ' ').trim().slice(0, 180) : '';
const statusOf = value => {
  if (value === 'completed') return 'done';
  if (value === 'in_progress' || value === 'inProgress') return 'running';
  return 'pending';
};

export function providerPlan(entries) {
  if (!Array.isArray(entries)) return [];
  return entries.slice(0, 60).flatMap(item => {
    const title = clean(item?.step ?? item?.content ?? item?.subject);
    return title ? [{ title, status: statusOf(item.status) }] : [];
  });
}

// Apply Claude task mutations only after the corresponding tool succeeds. Creation
// IDs come from the result, never the order in which parallel tools happen to finish.
export function claudePlanTracker(onPlan) {
  const pending = new Map();
  const tasks = new Map();
  return event => {
    if (!onPlan || event.parent_tool_use_id || !Array.isArray(event.message?.content)) return;
    for (const block of event.message.content) {
      if (block?.type === 'tool_use' && event.type === 'assistant' && block.id &&
          ['TaskCreate', 'TaskUpdate', 'TodoWrite'].includes(block.name) && block.input) {
        if (pending.size >= 100) pending.delete(pending.keys().next().value);
        pending.set(block.id, { name: block.name, input: block.input });
      }
      if (block?.type !== 'tool_result' || event.type !== 'user') continue;
      const operation = pending.get(block.tool_use_id);
      pending.delete(block.tool_use_id);
      if (!operation || block.is_error) continue;
      const { name, input } = operation;
      if (name === 'TodoWrite') {
        if (Array.isArray(input.todos)) onPlan(providerPlan(input.todos));
        continue;
      }
      const result = event.tool_use_result;
      const text = Array.isArray(block.content) ? block.content.map(part => part?.text).join(' ') : block.content;
      const created = result?.task?.id ?? /Task\s+#(\d+)\s+created/iu.exec(String(text))?.[1];
      const id = String((name === 'TaskCreate' ? created : input.taskId) ?? '');
      if (!id || id.length > 100 || result?.success === false) continue;
      const previous = tasks.get(id);
      if (input.status === 'deleted') tasks.delete(id);
      else {
        const subject = clean(input.subject) || previous?.subject || '작업 #' + id;
        if (!previous && tasks.size >= 60) continue;
        tasks.set(id, { subject, status: input.status || previous?.status || 'pending' });
      }
      onPlan(providerPlan([...tasks.values()]));
    }
  };
}
