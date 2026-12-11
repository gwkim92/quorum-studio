// 이 Mac의 화면을 Quorum에 처음 연결하는 창입니다. 서버가 이 Mac 화면(대화상자)에 띄운 1회용 코드를 입력받아 기기 토큰을 저장합니다.
import { api, onLocalAuthRequired, saveLocalCredentials } from './api-client.js';

const CODE_LENGTH = 8;

function el(tag, className, text) {
  const item = document.createElement(tag);
  if (className) item.className = className;
  if (text !== undefined) item.textContent = text;
  return item;
}

export function codeChars(value) {
  return String(value || '').toUpperCase().replace(/[^A-Z0-9]/gu, '');
}

// 코드 창을 띄우지 못하면 파일에서 코드를 읽는 명령을 안내합니다. 경로는 따옴표로 감싸 공백이 있어도 그대로 붙여 넣을 수 있게 합니다.
export function codeFileCommand(path) {
  return `cat "${String(path || '').replace(/(["\\$`])/gu, '\\$1')}"`;
}

function warningIcon() {
  const ns = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(ns, 'svg');
  for (const [key, value] of Object.entries({ viewBox: '0 0 16 16', width: '14', height: '14', 'aria-hidden': 'true', class: 'local-auth-warn-icon' })) svg.setAttribute(key, value);
  const path = document.createElementNS(ns, 'path');
  for (const [key, value] of Object.entries({ d: 'M8 1.8 15 14H1L8 1.8Zm0 4.2v4m0 2v.01', fill: 'none', stroke: 'currentColor', 'stroke-width': '1.5', 'stroke-linecap': 'round', 'stroke-linejoin': 'round' })) path.setAttribute(key, value);
  svg.append(path);
  return svg;
}

export function createLocalAuthGate({ onConnected = () => location.reload() } = {}) {
  let dialog = null;

  function build() {
    dialog = el('dialog', 'local-auth-dialog');
    dialog.setAttribute('aria-labelledby', 'local-auth-title');
    dialog.addEventListener('cancel', event => event.preventDefault());
    const title = el('h2', 'local-auth-title', '이 창을 Quorum에 연결하세요');
    title.id = 'local-auth-title';
    const intro = el('p', 'local-auth-text', '이 Mac의 다른 프로그램이 Quorum을 대신 조작하지 못하도록 창마다 한 번 연결합니다. 한 번 연결하면 Quorum을 다시 시작해도 유지됩니다.');

    const start = el('button', 'primary local-auth-start', '이 Mac 화면에 연결 코드 띄우기');
    start.type = 'button';

    const form = el('form', 'local-auth-form');
    form.hidden = true;
    const failed = el('p', 'local-auth-text local-auth-failed');
    failed.append(warningIcon(), el('span', '', '이 Mac 화면에 코드 창을 띄우지 못했습니다.'));
    const guide = el('p', 'local-auth-text');

    // 터미널 명령과 복사 버튼입니다. 버튼은 상자 위 줄에 두어 명령이 상자 폭을 다 쓰게 합니다.
    const commandBox = el('div', 'local-auth-command');
    const commandHead = el('div', 'local-auth-command-head');
    const copy = el('button', 'secondary local-auth-copy', '명령 복사');
    copy.type = 'button';
    commandHead.append(el('span', '', '터미널 명령'), copy);
    const commandText = el('code', 'local-auth-command-text');
    commandBox.append(commandHead, commandText);
    const more = el('details', 'local-auth-more');
    more.append(el('summary', '', '코드 창이 보이지 않나요?'), el('p', '', '터미널에서 아래 명령을 실행하면 코드가 나옵니다.'));

    const label = el('label', 'local-auth-label', '연결 코드');
    const input = el('input', 'local-auth-input');
    input.id = 'local-auth-code';
    input.name = 'code';
    input.autocomplete = 'one-time-code';
    input.autocapitalize = 'characters';
    input.spellcheck = false;
    input.maxLength = 12;
    input.placeholder = '8자리 코드';
    input.required = true;
    input.setAttribute('aria-describedby', 'local-auth-code-error local-auth-code-hint');
    label.htmlFor = input.id;
    const inputHint = el('p', 'field-hint local-auth-hint', '대시(-)는 빼도 되고, 대소문자는 상관없습니다.');
    inputHint.id = 'local-auth-code-hint';
    const codeError = el('p', 'form-error local-auth-code-error');
    codeError.id = 'local-auth-code-error';
    codeError.setAttribute('role', 'alert');

    const actions = el('div', 'local-auth-actions');
    const again = el('button', 'secondary', '새 코드 받기');
    again.type = 'button';
    const submit = el('button', 'primary', '연결');
    submit.type = 'submit';
    submit.disabled = true;
    actions.append(again, submit);

    const error = el('p', 'form-error local-auth-error');
    error.setAttribute('role', 'alert');

    const syncSubmit = () => { submit.disabled = codeChars(input.value).length !== CODE_LENGTH; };
    const clearCodeError = () => { codeError.textContent = ''; input.removeAttribute('aria-invalid'); };
    input.addEventListener('input', () => { clearCodeError(); syncSubmit(); });

    // 클립보드를 쓸 수 없으면 명령을 선택해 두어 ⌘C로 복사할 수 있게 합니다.
    copy.addEventListener('click', async () => {
      let done = false;
      try { await navigator.clipboard.writeText(commandText.textContent); done = true; } catch {}
      if (!done) getSelection()?.selectAllChildren(commandText);
      copy.textContent = done ? '복사했습니다' : '⌘C로 복사하세요';
      setTimeout(() => { copy.textContent = '명령 복사'; }, 2000);
    });

    // 코드 창을 띄웠으면 입력이 먼저, 명령은 창이 안 보일 때의 보조 안내입니다.
    // 띄우지 못했으면 실패 사실과 명령을 먼저 보여 주고 입력칸을 그 아래에 둡니다.
    function showForm(result) {
      // 경로는 '/' 뒤에서만 줄을 바꿉니다(wbr). 복사되는 글자는 명령 그대로입니다.
      const nodes = [];
      codeFileCommand(result.codeFile).split('/').forEach((part, index) => {
        if (index) nodes.push('/', document.createElement('wbr'));
        if (part) nodes.push(el('span', 'local-auth-seg', part));
      });
      commandText.replaceChildren(...nodes);
      if (result.dialog) {
        guide.textContent = '이 Mac 화면에 뜬 8자리 코드를 입력하세요. 코드는 10분 동안 쓸 수 있습니다.';
        more.open = false;
        more.append(commandBox);
        form.replaceChildren(guide, label, input, codeError, inputHint, more, actions);
      } else {
        guide.textContent = '터미널에서 아래 명령을 실행하면 8자리 코드가 나옵니다. 그 코드를 입력하세요. 코드는 10분 동안 쓸 수 있습니다.';
        form.replaceChildren(failed, guide, commandBox, label, input, codeError, inputHint, actions);
      }
      start.hidden = true;
      form.hidden = false;
      input.value = '';
      clearCodeError();
      syncSubmit();
      input.focus();
    }

    async function requestCode() {
      error.textContent = '';
      start.disabled = true;
      again.disabled = true;
      try {
        showForm(await api('/api/local-auth/request', {}));
      } catch {
        error.textContent = '코드를 만들지 못했습니다. Quorum이 실행 중인지 확인한 뒤 다시 누르세요.';
      } finally {
        start.disabled = false;
        again.disabled = false;
      }
    }

    start.addEventListener('click', requestCode);
    again.addEventListener('click', requestCode);
    form.addEventListener('submit', async event => {
      event.preventDefault();
      if (codeChars(input.value).length !== CODE_LENGTH) return;
      error.textContent = '';
      clearCodeError();
      submit.disabled = true;
      try {
        const result = await api('/api/local-auth/redeem', { code: input.value, label: navigator.userAgent.includes('Chrome') ? 'Chrome 창' : '브라우저 창' });
        saveLocalCredentials(result);
        dialog.close();
        onConnected();
      } catch (failure) {
        if (failure.status === 401) {
          codeError.textContent = '코드가 맞지 않거나 만료되었습니다. 다시 입력하거나 새 코드를 받으세요.';
          input.setAttribute('aria-invalid', 'true');
        } else {
          error.textContent = '연결하지 못했습니다. 잠시 뒤 다시 시도하세요.';
        }
        input.focus();
        syncSubmit();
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
