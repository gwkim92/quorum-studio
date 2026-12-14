// The same front-end as the traditional app. Authorize before loading modules
// so none of the initial requests can race browser registration.
import {connectBrowser} from './browser-link.js';
import {api, startNativeSession} from './classic/api-client.js';

const node = (tag, text = '', cls = '') => {
  const el = document.createElement(tag);
  el.textContent = text;
  el.className = cls;
  return el;
};
window.quorumNativeClassic = true;
const layout = document.querySelector('.layout');
layout.hidden = true;
try {
  const mac = navigator.userAgentData?.platform === 'macOS' || navigator.platform?.startsWith('Mac');
  await connectBrowser(node, startNativeSession, mac ? api : undefined);
  layout.hidden = false;
  await import('./classic/app.js');
} catch (error) {
  layout.hidden = false;
  const status = document.getElementById('compose-status');
  status.textContent = 'Quorum 화면을 열지 못했습니다. 서버 연결을 확인하고 새로고침하세요.';
  throw error;
}
