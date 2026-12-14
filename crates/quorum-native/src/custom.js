// Registration stays on this device. Do not load configuration from room messages or a project.
export function mountCustom({api, node, picker, commands}) {
  const button = (text, onClick) => {
    const el = node('button', text, 'secondary');
    el.type = 'button';
    el.onclick = onClick;
    return el;
  };
  const dialog = node('dialog', '', 'native-tools native-custom');
  const rows = node('section');
  const status = node('p');
  status.setAttribute('role', 'status');
  const form = node('form');
  const heading = node('h3');
  const input = (text, placeholder, tag = 'input') => {
    const label = node('label', text);
    const item = node(tag);
    item.autocomplete = 'off';
    item.spellcheck = false;
    item.placeholder = placeholder;
    label.append(item);
    form.append(label);
    return item;
  };
  form.append(heading);
  const name = input('이름', 'my-server');
  name.maxLength = 48;
  name.required = true;
  name.pattern = '[a-zA-Z][a-zA-Z0-9_\\-]{0,47}';
  name.title = '영문으로 시작하고 영문, 숫자, 밑줄, 하이픈만 사용하세요.';
  const transport = input('연결 방식', '', 'select');
  transport.add(new Option('실행 파일 · stdio','stdio'));
  transport.add(new Option('서버 주소 · Streamable HTTP','http'));
  const url = input('서버 주소', 'https://example.org/mcp');
  url.type = 'url';
  url.maxLength = 2048;
  const program = input('실행 파일의 절대 경로', '/Users/me/.local/bin/my-server');
  program.required = true;
  const args = input('인수 · 한 줄에 하나씩', '--stdio', 'textarea');
  args.rows = 3;
  const enabled = node('input');
  enabled.type = 'checkbox';
  const enabledLabel = node('label');
  enabledLabel.append(enabled, ' 사용 가능 목록에 표시');
  const save = node('button', '저장', 'secondary');
  save.type = 'submit';
  const formButtons = node('div');
  formButtons.append(save, button('취소', () => { form.hidden = true; }));
  const help = node('p');
  transport.onchange = () => {
    const http = transport.value === 'http';
    program.parentElement.hidden = args.parentElement.hidden = http;
    program.required = !http;
    url.parentElement.hidden = !http;
    url.required = http;
    url.disabled = !http;
    help.textContent = http
      ? '인증이 필요 없는 HTTPS 주소를 입력하세요. 이 컴퓨터에서는 HTTP도 지원합니다. 주소가 실행 인수에 표시되므로 인증 정보나 쿼리를 포함할 수 없습니다.'
      : '절대 경로를 사용하고 따옴표로 감싸지 마세요. 인수는 파일과 프로세스 목록에 표시될 수 있습니다. 인증 정보는 입력하지 마세요.';
  };
  form.append(help, enabledLabel, formButtons);
  form.hidden = true;
  const top = node('div');
  const close = button('닫기', () => dialog.close());
  top.append(node('h2', '사용자 MCP'), close);
  const toolbar = node('div');
  toolbar.append(button('서버 추가', () => edit()), button('새로고침', () => task(reload)));
  dialog.append(top, node('p', '신뢰하는 실행 파일이나 서버 주소를 등록하세요. 편집을 허용한 요청에서 서버 하나를 선택할 수 있습니다. Claude는 선택한 서버의 모든 도구를 사용할 수 있습니다.'), toolbar, rows, form, status);
  document.body.append(dialog);

  let busy = false;
  let editing;
  async function task(work) {
    if (busy) return;
    busy = true;
    status.textContent = '확인 중…';
    const inputs = [...dialog.querySelectorAll('button,input,textarea,select')].filter(el => !el.disabled && el !== close);
    for (const el of inputs) el.disabled = true;
    try { status.textContent = await work() || ''; }
    catch (error) { status.textContent = error.message; }
    finally {
      for (const el of inputs) el.disabled = false;
      busy = false;
    }
  }
  function edit(server) {
    if (busy) return;
    editing = server?.key;
    heading.textContent = server ? '서버 수정' : '서버 추가';
    name.value = server?.name || '';
    transport.value = server?.transport || 'stdio';
    url.value = server?.url || '';
    transport.onchange();
    program.value = server?.program || '';
    args.value = server?.args.join('\n') || '';
    enabled.checked = server?.enabled ?? true;
    form.hidden = false;
    status.textContent = '';
    name.focus();
    form.scrollIntoView({block:'nearest'});
  }
  function confirmServer(server, purpose) {
    if (server.transport === 'http') {
      return confirm(server.name + ' · ' + purpose + '\n신뢰하는 서버인지 확인하세요. 사용 시 도구 인수와 프로젝트 정보가 서버로 전송될 수 있습니다.\n\n' + server.url);
    }
    const details = [server.program, ...server.args].join('\n');
    return confirm(server.name + ' · ' + purpose + '\n실행 파일과 인수를 신뢰할 때만 진행하세요.\n\n' + details);
  }
  form.onsubmit = event => {
    event.preventDefault();
    const endpoint = transport.value === 'http' ? {url:url.value.trim()} : {
      program:program.value.trim(), args:args.value.split('\n').map(s => s.trim()).filter(Boolean)
    };
    const data = {action:'save', key:editing, name:name.value.trim(), transport:transport.value,
      ...endpoint, enabled:enabled.checked, confirmed:true};
    if (!confirmServer(data, '서버 저장')) return;
    task(async () => {
      await api('custom', data);
      form.hidden = true;
      await reload();
      return '저장했습니다. 진단으로 서버 연결을 확인할 수 있습니다.';
    });
  };

  function render(server) {
    const row = node('article');
    const info = node('section');
    info.append(node('strong',server.name), node('span', server.changed ? '경로 또는 파일 변경' : server.enabled ? '사용 가능' : '사용 중지'));
    const path = node('code',server.url || server.program);
    const actions = node('div');
    const probe = button('진단', () => {
      if (!confirmServer(server, '서버 연결 및 도구 목록 조회')) return;
      task(async () => {
        const result = await api('custom', {action:'diagnose', key:server.key, confirmed:true});
        return server.name + ' · 연결 확인 · 도구 ' + result.toolCount + '개';
      });
    });
    probe.disabled = server.changed || !server.enabled;
    const toggle = button(server.enabled ? '사용 중지' : '사용', () => {
      if (!server.enabled && !confirmServer(server,'서버 사용')) return;
      task(async () => {
        const {key,name,transport,url,program,args} = server;
        await api('custom', {action:'save',key,name,transport,url,program,args,enabled:!server.enabled,confirmed:true});
        await reload();
        return server.enabled ? '이후 요청에서 이 서버를 제외합니다.' : '이후 요청에서 선택할 수 있습니다.';
      });
    });
    toggle.disabled = server.changed;
    actions.append(probe, toggle, button('수정', () => edit(server)), button('삭제', () => {
      if (!confirm(server.name + ' 등록을 삭제할까요? 실행 파일은 유지됩니다.')) return;
      task(async () => {
        await api('custom',{action:'remove',key:server.key});
        if (editing === server.key) form.hidden = true;
        await reload();
        return '등록을 삭제했습니다.';
      });
    }));
    row.append(info, path, actions);
    if (server.changed) row.append(node('p', '연결 설정을 확인하고 다시 저장하세요.'));
    return row;
  }

  async function reload() {
    const {servers} = await api('custom', {action:'list'});
    const selected = picker.value;
    for (const option of [...picker.options]) {
      if (option.value.startsWith('custom:')) option.remove();
    }
    for (const server of servers) {
      if (server.enabled && !server.changed) picker.add(new Option(server.name + ' MCP',server.key));
    }
    if (selected.startsWith('custom:')) {
      // A stale selection must fail validation if sent, never bind to a new
      // executable or turn into an unrequested no-MCP run.
      if (![...picker.options].some(option => option.value === selected)) {
        picker.add(new Option('MCP 변경됨 · 다시 선택', selected));
      }
      picker.value = selected;
    }
    rows.replaceChildren(...servers.map(render));
    if (!servers.length) rows.append(node('p','아직 등록된 서버가 없습니다.'));
  }
  commands.append(button('사용자 MCP', () => {
    dialog.showModal();
    form.hidden = true;
    task(reload);
  }));
  task(reload);
}
