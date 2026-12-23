// 응답이 없는 에이전트를 언제 멈출지 정하는 세션 설정입니다. 예전 호스트에는 이 설정이 없습니다.
const supported = room => typeof room?.silenceLimit === 'number';

export function fillSilenceLimit(field, room) {
  field.hidden = !supported(room);
  if (field.hidden) return;
  const select = field.querySelector('select');
  const minutes = String(room.silenceLimit);
  // 호스트가 정한 시간은 목록에 없을 수 있습니다.
  if (![...select.options].some(option => option.value === minutes)) select.append(new Option(minutes + '분 뒤 멈추기', minutes));
  select.value = minutes;
}

// 바꾸지 않은 값은 보내지 않아야 호스트가 정한 시간이 이 세션의 선택으로 굳지 않습니다.
export function keepSilenceChoice(payload, room) {
  const minutes = Number(payload.silenceLimit);
  if (supported(room) && minutes !== room.silenceLimit) payload.silenceLimit = minutes;
  else delete payload.silenceLimit;
}
