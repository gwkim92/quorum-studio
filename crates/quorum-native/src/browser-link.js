// The browser keeps its own secret. Both approval paths use the same short-lived
// public verifier and confirm access again before saving the browser token.
const store = 'quorum.nativeBrowser.v1';
function saved() {
  const keys = [];
  try {
    keys.push(localStorage.getItem(store));
    keys.push(JSON.parse(localStorage.getItem('quorum.localAuth.v1'))?.token);
  } catch { /* Storage may be unavailable or contain an invalid legacy entry. */ }
  return keys;
}

async function registration() {
  const bytes = crypto.getRandomValues(new Uint8Array(32));
  const secret = btoa(String.fromCharCode(...bytes)).replaceAll('+','-').replaceAll('/','_').replace(/=+$/u,'');
  const digest = await crypto.subtle.digest('SHA-256',new TextEncoder().encode(secret));
  const hex = Array.from(new Uint8Array(digest),n=>n.toString(16).padStart(2,'0')).join('');
  const id = crypto.randomUUID();
  return {
    request: ['qb1',location.port,Math.floor(Date.now()/1000),id,hex].join('.'),
    token: 'qa1.'+id+'.'+secret,
  };
}

export async function connectBrowser(node, authorized, api) {
  for (const token of saved()) {
    if (typeof token==='string' && token && await authorized(token)) return token;
  }
  const dialog = node('dialog','','local-auth-dialog');
  const title = node('h2','이 브라우저를 Quorum에 연결하세요','local-auth-title');
  title.id = 'native-browser-title';
  dialog.setAttribute('aria-labelledby',title.id);
  const text = message => node('p',message,'local-auth-text');
  const intro = text('연결하면 이 브라우저에서 등록된 모든 프로젝트를 열 수 있습니다. 한 번 연결하면 Quorum을 다시 시작해도 유지됩니다.');
  // Each failure is written directly below the button that failed.
  const problem = () => {
    const item = node('p','','form-error local-auth-error');
    item.setAttribute('role','status');
    return item;
  };
  const startProblem = problem();
  const codeProblem = problem();
  const createProblem = problem();
  const copyProblem = problem();
  const verifyProblem = problem();
  const problems = [startProblem,codeProblem,createProblem,copyProblem,verifyProblem];
  const start = node('button','이 Mac 화면에 연결 코드 띄우기','primary local-auth-start');
  const form = node('form','','local-auth-form');
  form.hidden = true;
  const input = node('input','','local-auth-input');
  input.id = 'local-auth-code';
  input.name = 'code';
  input.inputMode = 'numeric';
  input.autocomplete = 'one-time-code';
  input.placeholder = '8자리 숫자';
  input.maxLength = 9;
  input.required = true;
  input.spellcheck = false;
  const label = node('label','연결 코드','local-auth-label');
  label.htmlFor = input.id;
  const hint = node('p','새 코드를 받으면 이전 코드는 만료됩니다.','field-hint local-auth-hint');
  hint.id = 'local-auth-code-hint';
  const codeError = node('p','','form-error local-auth-code-error');
  codeError.id = 'local-auth-code-error';
  codeError.setAttribute('role','alert');
  input.setAttribute('aria-describedby',codeError.id+' '+hint.id);
  const codeActions = node('div','','local-auth-actions');
  const again = node('button','새 코드 받기','secondary');
  again.type = 'button';
  const submit = node('button','연결','primary');
  submit.type = 'submit';
  codeActions.append(again,submit);
  form.append(text('Mac 화면에 표시된 8자리 숫자를 5분 안에 입력하세요.'),label,input,codeError,hint,codeActions,codeProblem);

  const terminal = node('details','','local-auth-more');
  const create = node('button','등록 요청 만들기','secondary local-auth-start');
  const guide = node('section','','local-auth-form');
  guide.hidden = true;
  const request = node('code','','local-auth-command-text');
  const box = node('div','','local-auth-command');
  const head = node('div','','local-auth-command-head');
  const copy = node('button','요청 복사','secondary local-auth-copy');
  head.append(node('span','등록 요청 · 5분간 유효'),copy);
  box.append(head,request);
  const command = node('code','quorum-native trust-browser PRIVATE_DIR','local-auth-command-text');
  guide.append(text('이 Mac의 터미널에서 PRIVATE_DIR을 Quorum 설정 폴더 경로로 바꿔 실행하세요.'),
    command,text('터미널에 입력 안내가 나오면 아래 요청을 붙여넣고 Enter를 누르세요. 이 탭은 열어 두세요.'),box,copyProblem);
  const actions = node('div','','local-auth-actions');
  const reload = node('button','다시 불러오기','secondary');
  const verify = node('button','연결 확인','primary');
  actions.append(reload,verify);
  guide.append(actions,verifyProblem);
  dialog.append(title,intro);
  if (api) {
    terminal.append(node('summary','터미널에서 연결하기'),create,createProblem,guide);
    dialog.append(start,startProblem,form,terminal);
  } else {
    create.className = 'primary local-auth-start';
    dialog.append(create,createProblem,guide);
  }
  document.body.append(dialog);
  dialog.oncancel = e => e.preventDefault();
  reload.onclick = () => location.reload();
  copy.onclick = async () => {
    try { await navigator.clipboard.writeText(request.textContent); copy.textContent='복사됨'; }
    catch { copyProblem.textContent='복사할 수 없습니다. 등록 요청을 직접 선택해 복사하세요.'; }
  };
  dialog.showModal();
  return new Promise(resolve => {
    let pair = null;
    let challenge = '';
    let busy = false;
    const digits = () => /^\d{4}[- ]?\d{4}$/u.test(input.value) ? input.value.replace(/[- ]/u,'') : '';
    function sync(pending) {
      busy = pending;
      start.disabled = again.disabled = create.disabled = verify.disabled = input.disabled = pending;
      submit.disabled = pending || !challenge || !digits();
    }
    function clearErrors() {
      for (const item of problems) item.textContent = '';
      clearError();
    }
    function clearError() {
      codeError.textContent = '';
      input.removeAttribute('aria-invalid');
    }
    input.oninput = () => { clearError(); sync(busy); };

    function showTerminal() {
      terminal.open = true;
      create.hidden = true;
      request.textContent = pair.request;
      copy.textContent = '요청 복사';
      guide.hidden = false;
      copy.focus();
    }
    async function begin(withCode) {
      if (busy) return;
      sync(true);
      clearErrors();
      try {
        if (!pair || withCode) pair = await registration();
        if (!withCode) return showTerminal();
        challenge = '';
        input.value = '';
        request.textContent = '';
        form.hidden = guide.hidden = true;
        terminal.open = create.hidden = false;
        start.hidden = false;
        start.textContent = '코드 창을 여는 중입니다…';
        const result = await api('/api/local-auth/request',{request:pair.request});
        if (!result.dialog || !result.challenge) {
          startProblem.textContent = '이 Mac에서 코드 창을 열지 못했습니다. 터미널에서 연결하세요.';
          return showTerminal();
        }
        challenge = result.challenge;
        start.hidden = true;
        form.hidden = false;
      } catch (failure) {
        (withCode ? startProblem : createProblem).textContent = failure.status === 429 ? failure.message :
          '등록 요청을 만들지 못했습니다. 서버 연결을 확인한 뒤 다시 시도하세요.';
      } finally {
        start.textContent = '이 Mac 화면에 연결 코드 띄우기';
        sync(false);
        if (withCode && !form.hidden) input.focus();
      }
    }
    async function finish(withCode) {
      const place = withCode ? codeProblem : verifyProblem;
      if (busy || !pair || (withCode && (!challenge || !digits()))) return;
      sync(true);
      clearErrors();
      try {
        if (withCode) {
          await api('/api/local-auth/redeem',{request:pair.request,challenge,code:digits()});
          input.value = '';
        }
        if (!await authorized(pair.token)) {
          place.textContent = '아직 등록되지 않았습니다. 등록을 마친 뒤 다시 확인하세요.';
          return;
        }
        try { localStorage.setItem(store,pair.token); }
        catch {
          showTerminal();
          verifyProblem.textContent = '연결 정보를 저장할 수 없습니다. 이 사이트의 데이터 저장을 허용하고 다시 확인하세요.';
          return;
        }
        dialog.close();
        dialog.remove();
        resolve(pair.token);
      } catch (failure) {
        if (withCode && [400,401].includes(failure.status)) {
          input.value = '';
          input.setAttribute('aria-invalid','true');
          codeError.textContent = '코드가 맞지 않거나 만료됐습니다. 다시 입력하거나 새 코드를 받으세요.';
        } else {
          place.textContent = failure.status ? failure.message : '서버 연결을 확인한 뒤 다시 시도하세요.';
        }
      } finally {
        sync(false);
        if (dialog.open && withCode && !guide.hidden) verify.focus();
        else if (dialog.open && withCode) input.focus();
      }
    }
    start.onclick = again.onclick = () => begin(true);
    create.onclick = () => begin(false);
    verify.onclick = () => finish(false);
    form.onsubmit = event => { event.preventDefault(); return finish(true); };
    sync(false);
  });
}
