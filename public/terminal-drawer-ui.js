// 채팅 아래에 여는 터미널(⌘J)입니다. 명령마다 프로젝트 폴더에서 새로 실행하고, 결과를 채팅에 첨부할 수 있습니다.
import { stateInfo } from './run-state.js';
import { createStatusIcon } from './uistacks-ui.js';

const historyKey = 'quorum:terminal-history';
const historyLimit = 50;
const rowLimit = 30;
const outputLimit = 8000;
// cd만 적은 줄입니다. 다음 명령은 다시 프로젝트 폴더에서 시작하므로 실행해도 남는 것이 없습니다.
const bareCd = /^cd(?:\s+(?:"[^"]*"|'[^']*'|[^\s&|;]+))?$/u;

const seconds = ms => (ms < 10000 ? (ms / 1000).toFixed(1).replace(/\.0$/u, '') : Math.round(ms / 1000)) + '초';

// 끝난 명령의 상태입니다. 낱말은 세션 상태와 같은 것을 씁니다.
export function commandResult({ exitCode, timedOut, durationMs }) {
  const key = exitCode === 0 ? 'done' : timedOut || exitCode === 130 ? 'stopped' : 'failed';
  return {
    key,
    text: [
      stateInfo(key).word,
      key === 'failed' && '종료 코드 ' + exitCode,
      timedOut ? '제한 시간 ' + seconds(durationMs) + '를 넘김' : durationMs >= 100 && seconds(durationMs),
    ].filter(Boolean).join(' · '),
  };
}

// 색상 코드와 글자 방향을 바꾸는 문자를 지우고, 진행률처럼 고쳐 쓴 줄은 마지막 것만 남깁니다.
export function readableOutput(source, truncated = false) {
  const text = source.replace(/\u001b\[[0-?]*[ -/]*[@-~]/gu, '')
    .replace(/\r+\n/gu, '\n').replace(/[^\n]*\r/gu, '')
    .replace(/[\u0000-\u0008\u000b-\u001f\u007f\u202a-\u202e\u2066-\u2069]/gu, '')
    .replace(/^\n+/u, '').trimEnd();
  return truncated || text.length > outputLimit ? '… 앞부분 생략\n' + text.slice(-outputLimit) : text;
}

function savedHistory() {
  try {
    const list = JSON.parse(sessionStorage.getItem(historyKey));
    return Array.isArray(list) ? list.filter(command => typeof command === 'string') : [];
  } catch { return []; }
}

// getTestCommand(room): 이 프로젝트의 테스트 명령(없으면 빈 글자)을 주는 약속
export function createTerminalDrawerController({
  $,
  node,
  button,
  api,
  route,
  getRoom,
  isReadOnly,
  getTestCommand,
  canType,
  onAttachOutput,
  onToggleState,
  onFinished,
}) {
  const drawer = $('terminal-drawer'), output = $('terminal-output'), form = $('terminal-form'), input = $('terminal-input'), clear = $('terminal-clear');
  const presets = drawer.querySelector('.terminal-presets');
  const testPreset = presets.querySelector('[data-term-cmd="npm test"]');
  // 출력이 0.8초마다 바뀌므로 화면 읽기 프로그램에는 끝난 결과만 따로 알립니다.
  const announcer = node('p', 'sr-only'), note = node('p', 'terminal-note');
  const empty = node('p', 'terminal-empty'), readOnlyNote = node('div', 'terminal-empty');
  const rows = new Map(), running = new Map();
  const history = savedHistory();
  let place = history.length, unsent = '';
  let jobs = [], opened = false, shownRoom = '';

  output.setAttribute('aria-live', 'off');
  announcer.setAttribute('role', 'status');
  note.setAttribute('role', 'alert');
  note.hidden = true;
  form.before(announcer, note);
  testPreset.hidden = true;
  const howTo = button('quiet-button', '편집 허용 방법');
  howTo.setAttribute('popovertarget', 'project-access');
  readOnlyNote.append(node('p', '', '읽기 전용 프로젝트에서는 명령을 실행할 수 없습니다.'), howTo);

  const hasProject = room => Boolean(room && !room.demo && room.workspace);
  const rowsOf = id => rows.get(id) || rows.set(id, []).get(id);
  const atEnd = () => output.scrollHeight - output.scrollTop - output.clientHeight < 40;
  const toEnd = () => { output.scrollTop = output.scrollHeight; };

  function say(text, isError = false) {
    note.textContent = text;
    note.hidden = !text;
    note.classList.toggle('is-error', isError);
  }

  // 줄이 그대로면 손대지 않습니다. 고른 글자와 스크롤 위치가 남습니다.
  function show(list) {
    const shown = output.children;
    if (list.length === shown.length && list.every((row, index) => row === shown[index])) return;
    const follow = atEnd();
    output.replaceChildren(...list);
    if (follow) toEnd();
  }

  function render() {
    const room = getRoom();
    drawer.hidden = !(opened && hasProject(room));
    if (drawer.hidden) return;
    const readOnly = isReadOnly(), list = rowsOf(room.id);
    form.hidden = presets.hidden = readOnly;
    clear.hidden = readOnly || !list.some(row => row !== running.get(room.id)?.row);
    show(readOnly ? [readOnlyNote] : list.length ? list : [empty]);
    if (shownRoom !== room.id) enter(room);
  }

  function enter(room) {
    shownRoom = room.id;
    empty.textContent = '명령은 매번 ' + room.workspace.split(/[\\/]/u).filter(Boolean).at(-1) + ' 폴더에서 시작합니다. 결과를 채팅에 첨부해 에이전트에게 보낼 수 있습니다.';
    say('');
    toEnd();
    showTestCommand(room);
  }

  async function showTestCommand(room) {
    testPreset.hidden = true;
    const command = await getTestCommand(room);
    if (shownRoom !== room.id) return;
    if (command) testPreset.dataset.termCmd = testPreset.textContent = testPreset.title = command;
    testPreset.hidden = !command;
  }

  function createRun(roomId, command) {
    const run = {
      roomId, command, key: '', startedAt: 0, timer: 0, jobId: '', stopping: false,
      // 에이전트가 먼저 띄운 같은 명령의 서버를 이 명령으로 보지 않습니다.
      known: new Set(jobs.map(job => job.id)),
      row: node('article', 'terminal-entry'), head: node('div', 'terminal-entry-head'), body: node('pre', 'terminal-entry-body'),
      state: node('span', 'terminal-entry-state'), label: node('span'),
    };
    run.stop = button('quiet-button terminal-stop-btn', '중단', () => stopRun(run));
    run.head.append(node('code', 'terminal-entry-cmd', '$ ' + command), run.state, run.stop);
    run.row.append(run.head, run.body);
    showProgress(run);
    return run;
  }

  function mark(run, key, text) {
    // 같은 상태에서는 그림을 다시 만들지 않습니다. 돌던 그림이 처음으로 튀지 않습니다.
    if (run.key !== key) {
      const { icon, tone } = stateInfo(key);
      run.key = key;
      run.state.dataset.tone = tone;
      run.state.replaceChildren(createStatusIcon(icon, 14), run.label);
    }
    run.label.textContent = text;
  }

  function showOutput(run, text) {
    if (run.body.textContent === text) return;
    const follow = atEnd();
    run.body.textContent = text;
    if (follow) toEnd();
  }

  function showProgress(run) {
    const key = run.stopping ? 'stopping' : 'running';
    const took = run.startedAt ? Math.floor((Date.now() - run.startedAt) / 1000) : 0;
    mark(run, key, [stateInfo(key).word, took && took + '초'].filter(Boolean).join(' · '));
    run.stop.hidden = !run.jobId;
    run.stop.disabled = run.stopping;
  }

  async function stopRun(run) {
    run.stopping = true;
    showProgress(run);
    try {
      await api(route(run.roomId) + '/daemons/stop', { id: run.jobId });
    } catch (error) {
      if (running.get(run.roomId) !== run) return;
      run.stopping = false;
      showProgress(run);
      say(error.message, true);
    }
  }

  function finishRun(run, result) {
    const { key, text } = commandResult(result);
    const shown = [result.stdout, result.stderr].map(part => readableOutput(part || '', result.truncated)).filter(Boolean).join('\n');
    mark(run, key, text);
    showOutput(run, shown);
    run.stop.remove();
    run.head.append(button('quiet-button terminal-attach-btn', '채팅에 첨부', () => {
      onAttachOutput({ command: run.command, exitCode: result.exitCode, output: shown || '(출력 없음)' });
    }));
    announcer.textContent = run.command + ' ' + text;
  }

  // 실행됐거나 실행됐을 수 있지만 결과를 모르는 명령입니다. 지금까지의 출력과 함께 줄을 남깁니다.
  function loseRun(run, key, reason) {
    const follow = atEnd(), { word } = stateInfo(key);
    mark(run, key, word);
    run.stop.remove();
    run.row.append(node('p', 'terminal-entry-note', reason));
    if (follow) toEnd();
    announcer.textContent = run.command + ' ' + word + '. ' + reason;
  }

  function remember(command) {
    if (history.at(-1) !== command) history.push(command);
    history.splice(0, history.length - historyLimit);
    place = history.length;
    unsent = '';
    // 저장할 수 없으면 이 화면을 연 동안에만 기억합니다.
    try { sessionStorage.setItem(historyKey, JSON.stringify(history)); } catch {}
  }

  async function runCommand(text) {
    const room = getRoom(), command = text.trim();
    if (!command || !hasProject(room) || isReadOnly()) return;
    if (running.has(room.id)) return say('앞 명령이 끝난 뒤 실행하세요.');
    if (bareCd.test(command)) {
      input.value = command + ' && ';
      return say('명령은 매번 프로젝트 폴더에서 시작합니다. 이어서 할 명령을 같은 줄에 적으세요.');
    }
    say('');
    remember(command);
    const list = rowsOf(room.id), run = createRun(room.id, command);
    running.set(room.id, run);
    const start = () => {
      if (run.startedAt) return;
      run.startedAt = Date.now();
      run.timer = setInterval(() => showProgress(run), 1000);
      list.push(run.row);
      list.splice(0, list.length - rowLimit);
      if (input.value.trim() === command) input.value = '';
      announcer.textContent = '';
      render();
      toEnd();
      onToggleState();
    };
    // 확인 창이 떠 있는 동안에는 타이머도 멈춥니다. 답한 뒤에 도는 이 타이머부터 실행 중입니다.
    const answered = setTimeout(start);
    try {
      const result = await api(route(room.id) + '/terminal', { command });
      start();
      finishRun(run, result);
      onFinished(room.id);
    } catch (error) {
      if (error.code === 'CANCELLED') return;
      if (!error.status) return loseRun(run, 'interrupted', '연결이 끊겨 결과를 받지 못했습니다. 명령은 끝까지 실행됐을 수 있습니다.');
      if (error.code === 'CLEANUP') {
        loseRun(run, run.stopping ? 'stopped' : 'interrupted', '이 명령이 띄운 프로그램이 모두 끝났는지 확인하지 못했습니다. 남은 프로그램이 있으면 직접 끝내세요.');
        return onFinished(room.id);
      }
      if (run.startedAt) list.splice(list.indexOf(run.row), 1);
      input.value ||= command;
      say(error.message, true);
    } finally {
      clearTimeout(answered);
      clearInterval(run.timer);
      running.delete(room.id);
      render();
      onToggleState();
    }
  }

  // 서버가 이 세션에서 도는 명령과 마지막 출력을 알려 줄 때마다 부릅니다.
  function applyJobs(list) {
    jobs = list;
    const run = running.get(getRoom()?.id);
    const job = run && list.find(item => item.command === run.command && !run.known.has(item.id));
    if (!job) return;
    run.jobId = job.id;
    run.stopping ||= job.status === 'stopping';
    showOutput(run, readableOutput((job.logsTail || []).join('\n')));
    showProgress(run);
  }

  function setOpen(next) {
    opened = next && hasProject(getRoom());
    shownRoom = '';
    render();
    if (opened && !form.hidden && canType()) input.focus();
    onToggleState();
  }

  form.addEventListener('submit', event => {
    event.preventDefault();
    runCommand(input.value);
  });
  input.addEventListener('keydown', event => {
    const step = { ArrowUp: -1, ArrowDown: 1 }[event.key];
    if (!step || event.isComposing || !history.length) return;
    event.preventDefault();
    if (place === history.length) unsent = input.value;
    place = Math.min(history.length, Math.max(0, place + step));
    input.value = history[place] ?? unsent;
  });
  presets.addEventListener('click', event => {
    const preset = event.target.closest('[data-term-cmd]');
    if (preset) runCommand(preset.dataset.termCmd);
  });
  clear.addEventListener('click', () => {
    const { id } = getRoom(), list = rowsOf(id);
    list.splice(0, list.length, ...list.filter(row => row === running.get(id)?.row));
    render();
  });
  $('terminal-close').addEventListener('click', () => setOpen(false));

  return {
    open: () => setOpen(true),
    close: () => setOpen(false),
    toggle: () => setOpen(drawer.hidden),
    isOpen: () => !drawer.hidden,
    isRunning: () => Boolean(running.get(getRoom()?.id)?.startedAt),
    sync: render,
    applyJobs,
    runCommand,
  };
}
