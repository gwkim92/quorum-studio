// Embedded in the standalone binary. Only the loopback archive endpoint is available.
const query = document.querySelector('#query');
const count = document.querySelector('#count');
const nav = document.querySelector('nav');
const main = document.querySelector('main');
const labels = new Map(Object.entries({
  user: '사용자', anti: 'Antigravity', claude: 'Claude', codex: 'Codex',
  done: '완료', running: '진행 중', queued: '대기', blocked: '보류',
  stopped: '중단', failed: '실패', pending: '대기', cancelled: '취소',
}));
const label = value => labels.get(value) || value || '기록';
function node(tag, text) {
  const element = document.createElement(tag);
  element.textContent = text;
  return element;
}

function conversation(messages) {
  const group = node('section', '');
  let start = messages.length;
  const more = node('button', '이전 메시지 더 보기');
  function prepend() {
    more.remove();
    const end = start;
    start = Math.max(0, end - 100);
    const items = messages.slice(start, end).map(message => {
      const item = node('article', message.text);
      const date = new Date(message.at);
      const when = message.at && Number.isFinite(date.getTime()) ? ' · ' + date.toLocaleString('ko-KR') : '';
      item.prepend(node('b', label(message.author) + when));
      return item;
    });
    group.prepend(...items);
    if (start) group.prepend(more);
  }
  more.onclick = prepend;
  prepend();
  return group;
}

function render(rooms) {
  const term = query.value.trim().normalize().toLowerCase();
  const matches = value => (value || '').normalize().toLowerCase().includes(term);
  const relevant = message => matches(message.text) || matches(label(message.author));
  nav.replaceChildren();
  main.replaceChildren();
  let active;
  for (const room of rooms) {
    const all = matches(room.name);
    const messages = all ? room.messages : room.messages.filter(relevant);
    const tasks = all ? room.tasks : room.tasks.filter(t =>
      matches(t.title) || matches(label(t.agent)) || t.messages.some(relevant));
    if (!all && !messages.length && !tasks.length) continue;
    const button = node('button', room.name);
    button.append(node('small', '대화 ' + messages.length + ' · 작업 ' + tasks.length));
    button.onclick = () => {
      active?.removeAttribute('aria-current');
      active = button;
      button.setAttribute('aria-current', 'true');
      main.replaceChildren(node('h1', room.name));
      if (!tasks.length && !messages.length) main.append(node('p', '기록이 없습니다.'));
      if (tasks.length) main.append(node('h2', '작업 ' + tasks.length));
      for (const task of tasks) {
        const details = document.createElement('details');
        const summary = node('summary', task.title || '작업');
        summary.append(node('span', [label(task.agent), label(task.status)].join(' · ')));
        details.append(summary);
        const subset = all || matches(task.title) || matches(label(task.agent))
          ? task.messages : task.messages.filter(relevant);
        details.ontoggle = () => {
          if (details.open && details.childElementCount === 1)
            details.append(subset.length ? conversation(subset) : node('p', '메시지가 없습니다.'));
        };
        details.open = !all && subset.length > 0;
        main.append(details);
      }
      if (messages.length) main.append(node('h2', '대화 ' + messages.length), conversation(messages));
      main.scrollTop = 0;
    };
    nav.append(button);
    if (!active) button.click();
  }
  count.textContent = '세션 ' + nav.childElementCount + '개';
  if (!active) main.append(node('p', term ? '검색 결과가 없습니다.' : '저장된 세션이 없습니다.'));
}

async function api() {
  const key = location.hash.slice(1) || sessionStorage.getItem('archive');
  history.replaceState(null, '', '/');
  if (!key) throw Error();
  const response = await fetch(new URL('/api/rooms', location.origin), {
    headers: { 'x-quorum-auth': key }, redirect: 'error', credentials: 'omit',
  });
  if (!response.ok) throw Error();
  sessionStorage.setItem('archive', key);
  return response.json();
}

try {
  const rooms = await api();
  render(rooms);
  let timer;
  query.oninput = () => {
    clearTimeout(timer);
    timer = setTimeout(() => render(rooms), 120);
  };
} catch {
  count.textContent = '터미널에 표시된 주소로 다시 열어 주세요.';
  query.disabled = true;
}
