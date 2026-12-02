const bases = new Set(['default', 'selected', 'reported', 'recorded']);

export function modelInfo(id, basis, label) {
  if (typeof id !== 'string' || !/^[a-z0-9][-a-z0-9._:/@+]{0,119}$/iu.test(id) || !bases.has(basis)) return null;
  const name = typeof label === 'string' ? label.replace(/[\u0000-\u001f\u007f]/gu, '').trim().slice(0, 100) : '';
  return { id, basis, ...(name && name !== id && { label: name }) };
}

export function antigravityModel(session) {
  const option = session?.configOptions?.find(value => value.id === 'model' || value.category === 'model');
  const id = option?.currentValue ?? session?.models?.currentModelId;
  const label = option?.options?.find(value => value.value === id)?.name ??
    session?.models?.availableModels?.find(value => value.modelId === id)?.name;
  return modelInfo(id, 'selected', label);
}
