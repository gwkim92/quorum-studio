// 이 Mac의 화면을 Quorum에 처음 연결하는 창입니다. 서버가 맥 화면(대화상자)에 띄운 1회용 코드를 입력받아 기기 토큰을 저장합니다.
import { api, onLocalAuthRequired, saveLocalCredentials } from './api-client.js';

function el(tag, className, text) {
  const item = document.createElement(tag);
  if (className) item.className = className;
  if (text !== undefined) item.textContent = text;
  return item;
}

export function createLocalAuthGate({ onConnected = () => location.reload() } = {}) {
  let dialog = null;

  function build() {
    dialog = el('dialog', 'local-auth-dialog');
    dialog.setAttribute('aria-labelledby', 'local-auth-title');
    dialog.addEventListener('cancel', event => event.preventDefault());
    const title = el('h2', 'local-auth-title', '이 창을 Quorum에 연결하세요');
    title.id = 'local-auth-title';
    const intro = el('p', 'local-auth-text', '이 Mac의 다른 프로그램이 Quorum을 대신 조작하지 못하도록 창마다 한 번 연결합니다. 연결은 앱을 다시 시작해도 유지됩니다.');

    const start = el('button', 'primary local-auth-start', '맥 화면에 연결 코드 띄우기');
    start.type = 'button';

    const form = el('form', 'local-auth-form');
    form.hidden = true;
    const guide = el('p', 'local-auth-text', '맥 화면에 뜬 8자리 코드를 입력하세요. 코드는 10분 동안 쓸 수 있습니다.');
    const label = el('label', 'local-auth-label', '연결 코드');
    const input = el('input', 'local-auth-input');
    input.id = 'local-auth-code';
    input.name = 'code';
    input.autocomplete = 'one-time-code';
    input.spellcheck = false;
    input.maxLength = 12;
    input.placeholder = 'ABCD-2345';
    input.required = true;
    label.htmlFor = input.id;
    const fallback = el('p', 'field-hint local-auth-fallback');
    const actions = el('div', 'local-auth-actions');
    const again = el('button', 'secondary', '새 코드 받기');
    again.type = 'button';
    const submit = el('button', 'primary', '연결');
    submit.type = 'submit';
    actions.append(again, submit);
    form.append(guide, label, input, fallback, actions);

    const error = el('p', 'form-error local-auth-error');
    error.setAttribute('role', 'alert');

    async function requestCode() {
      error.textContent = '';
      start.disabled = true;
      again.disabled = true;
      try {
        const result = await api('/api/local-auth/request', {});
        fallback.textContent = '';
        const lead = result.dialog ? '코드 창이 보이지 않으면 터미널에서 이 파일을 여세요: ' : '맥에 코드 창을 띄우지 못했습니다. 터미널에서 이 파일을 여세요: ';
        fallback.append(lead, el('code', '', result.codeFile || ''));
        start.hidden = true;
        form.hidden = false;
        input.focus();
      } catch (failure) {
        error.textContent = failure.message || '코드를 띄우지 못했습니다. 잠시 뒤 다시 누르세요.';
      } finally {
        start.disabled = false;
        again.disabled = false;
      }
    }

    start.addEventListener('click', requestCode);
    again.addEventListener('click', requestCode);
    form.addEventListener('submit', async event => {
      event.preventDefault();
      error.textContent = '';
      submit.disabled = true;
      try {
        const result = await api('/api/local-auth/redeem', { code: input.value, label: navigator.userAgent.includes('Chrome') ? 'Chrome 창' : '브라우저 창' });
        saveLocalCredentials(result);
        dialog.close();
        onConnected();
      } catch (failure) {
        error.textContent = failure.message || '연결하지 못했습니다. 코드를 다시 확인하세요.';
        input.select();
      } finally {
        submit.disabled = false;
      }
    });

    dialog.append(title, intro, start, form, error);
    document.body.append(dialog);
  }

  function open() {
    if (!dialog) build();
    if (!dialog.open) dialog.showModal();
  }

  onLocalAuthRequired(open);
  return { open };
}
