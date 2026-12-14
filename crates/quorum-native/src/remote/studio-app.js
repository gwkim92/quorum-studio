// This id pairs requests with the short-lived HttpOnly cookie on this origin.
// The desktop login flow and its local storage are deliberately not used.
import { api, startStudioSession } from './classic/api-client.js';

const deviceId = '__QUORUM_DEVICE_ID__';
const layout = document.querySelector('.layout');
layout.hidden = true;
try {
  startStudioSession(deviceId);
  const status = await api('/api/remote/status');
  if (!status.isRemoteClient || !status.enabled || status.device?.id !== deviceId) {
    throw Error('원격 기기를 확인할 수 없습니다.');
  }
  window.quorumNativeClassic = true;
  layout.hidden = false;
  await import('./classic/app.js');
} catch (error) {
  if (error.status !== 401) {
    const message = document.createElement('p');
    message.setAttribute('role', 'alert');
    message.textContent = '원격 세션을 열지 못했습니다. 연결 상태를 확인한 뒤 다시 시도하세요.';
    const back = document.createElement('a');
    back.href = '/';
    back.textContent = '기기 화면으로 돌아가기';
    document.body.replaceChildren(message, back);
  }
}
