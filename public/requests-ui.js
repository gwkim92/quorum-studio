// 요청 막대와 요청 목록, 그리고 ‘작업’ 탭 맨 위의 세션 요약입니다.
// 막대는 대화 위에 겹쳐 놓여 자리를 차지하지 않습니다. 맨 위에 보이는 답이 어느 요청의 것인지 적고, 누르면 그 요청으로 갑니다.
import { filesOnlyText } from './composer-extras.js';
import { requestLine } from './diff-review-ui.js';
import { needsUser, renamed, sessionStateKey, stateInfo } from './run-state.js';
import { moveFocus } from './sidebar-ui.js';
import { createStateMark, createStatusIcon } from './uistacks-ui.js';
import { dayTime, shortDate, unquoted } from './ui-format.js';

// 요청의 첫 줄입니다. 부른 이름(@이름)이나 인용만 보냈으면 그 글을, 글 없이 파일만 보냈으면 파일 이름을 적습니다.
export function askedLine({ text, attachments }) {
  const [file, ...more] = attachments || [];
  const said = file && Object.values(filesOnlyText).includes(text) ? '' : text;
  return requestLine(said) || unquoted(said).trim().split('\n')[0] || (file?.name || '첨부 파일') + (more.length ? ` 외 ${more.length}개` : '');
}

// 마지막 결과가 답한 요청입니다. 스스로 이어서 한 실행에는 제 요청이 없으므로 마지막 요청으로 봅니다.
export function askedFor({ messages, run }) {
  const asks = messages.filter(entry => entry.author === 'user');
  return asks.find(entry => run && entry.runId === run.id) || asks.at(-1);
}

const summaryGroups = [['blocked', '남은 문제'], ['next', '다음 할 일'], ['done', '끝난 것']];
// 저장된 요약에서 지난 이야기를 뺍니다. 이전 실행의 문제는 세션에 볼 일이 있을 때만 보이고,
// 질문은 대화의 ‘확인할 내용’이 묻습니다(답한 뒤에도 요약에는 할 일로 남아 있습니다).
// 요청은 막대와 목록이 말하므로, 대화에 요청이 없는 세션(다른 앱에서 가져온 것 등)에서만 적습니다.
export function summaryOf(room) {
  const { brief, messages } = room;
  if (!brief || typeof brief !== 'object') return null;
  const line = item => (typeof item === 'string' ? item.trim() : '');
  const list = items => (Array.isArray(items) ? items.map(line).filter(Boolean).slice(0, 5) : []);
  const asked = new Set(messages.flatMap(entry => entry.questions || []));
  const items = {
    blocked: needsUser(sessionStateKey(room)) ? list(brief.blocked).map(renamed) : [],
    next: list(brief.next).filter(item => !asked.has(item)), done: list(brief.done),
  };
  const goal = messages.some(entry => entry.author === 'user') ? '' : unquoted(line(brief.goal));
  const groups = [...(goal ? [['goal', '요청', [goal]]] : []), ...summaryGroups.map(([key, name]) => [key, name, items[key]]).filter(([, , rows]) => rows.length)];
  return groups.length ? { groups, at: Number.isFinite(Date.parse(brief.updatedAt)) ? brief.updatedAt : '' } : null;
}

// getRoom()은 열린 세션, stateOf(run)은 실행의 상태 이름(run-state.js), isDropped(run)은 확인할 일에서 뺀 실행인지, go(id)는 그 메시지로 옮기는 일입니다.
export function createRequests({ $, node, getRoom, stateOf, isDropped, go }) {
  const bar = $('room-brief'), press = $('room-brief-toggle'), count = $('request-count'), list = $('request-list'), box = $('request-rows');
  let asks = [];
  let current = '';
  let drawnPlace = '';
  let drawnRows = '';
  let drawnSummary = '';
  let height = 40;

  // 막대 아래에 처음 보이는 것이 속한 요청(id)입니다. 바로 앞의 것이 막대 위로 다 지나간 요청 가운데 마지막 것입니다.
  // gone은 막대에 적을 때인지입니다. 첫 요청은 말풍선이 다 지나가기 전에는 말풍선이 스스로 말합니다.
  function place() {
    const items = [...$('messages').querySelectorAll('.message.user[data-id]')];
    height = bar.offsetHeight || height;
    const { top } = $('scroll').getBoundingClientRect();
    const starts = item => {
      let before = item.previousElementSibling;
      if (before?.matches('.day-divider')) before = before.previousElementSibling;
      return !before || before.getBoundingClientRect().bottom <= top + height;
    };
    let from = 0, to = items.length;
    while (from < to) {
      const middle = (from + to) >> 1;
      if (starts(items[middle])) from = middle + 1; else to = middle;
    }
    const at = Math.max(0, from - 1);
    return { id: items[at]?.dataset.id, gone: at > 0 || items[at]?.getBoundingClientRect().bottom <= top };
  }

  // 대화를 굴릴 때마다 부릅니다. 막대를 키보드로 쓰거나 목록을 연 동안에는 치우지 않습니다.
  function sync() {
    if (!getRoom()) return;
    const { id, gone } = place(), at = asks.findIndex(item => item.id === id);
    const inUse = !bar.hidden && (bar.querySelector(':focus-visible') || list.matches(':popover-open'));
    bar.hidden = at < 0 || !(gone || inUse);
    if (at < 0) return;
    drawPlace(at + 1, asks.length);
    if (id === current) return;
    current = id;
    $('room-brief-goal').textContent = askedLine(asks[at]);
    mark();
  }
  // 몇 번째 요청인지입니다. 9에서 10이 되어도 뒤의 글이 밀리지 않게 모자란 자릿수만큼 보이지 않는 숫자를 둡니다.
  function drawPlace(at, all) {
    const text = all > 1 ? ` ${at}/${all}` : '';
    if (text === drawnPlace) return;
    drawnPlace = text;
    $('request-place').replaceChildren(node('span', '', text), node('span', 'request-place-rest', text && '0'.repeat(String(all).length - String(at).length)));
  }

  const rows = () => [...box.querySelectorAll('.request-row')];
  // 줄이 수백 개일 수 있어 Tab은 화면에 있는 요청의 줄에만 섭니다.
  function mark() {
    for (const row of rows()) {
      const here = row.dataset.id === current;
      row.tabIndex = here ? 0 : -1;
      if (here) row.setAttribute('aria-current', 'true');
      else row.removeAttribute('aria-current');
    }
  }
  function drawRows() {
    const room = getRoom();
    const runs = new Map([...(room.history || []), ...(room.run ? [room.run] : [])].map(run => [run.id, run]));
    const lines = asks.map(entry => {
      const run = runs.get(entry.runId), state = run ? stateOf(run) : '';
      return [entry.id, state, Boolean(run) && needsUser(state) && !isDropped(run), askedLine(entry), dayTime(entry.at)];
    });
    const drawn = JSON.stringify(lines);
    if (drawn === drawnRows) return;
    drawnRows = drawn;
    const held = list.contains(document.activeElement) && document.activeElement.dataset.id;
    box.replaceChildren(...lines.map(([id, state, waits, text, time]) => {
      const row = node('button', 'request-row');
      row.type = 'button';
      row.dataset.id = id;
      const mark = node('span', 'request-state');
      row.append(mark, node('span', 'request-row-text', text));
      // 볼 일이 있는 줄은 왼쪽 세션 목록과 같은 말을 같은 색으로 적습니다. 나머지는 그림만 보입니다.
      if (waits) {
        const { word, short = word, tone } = stateInfo(state), told = node('span', 'request-row-state', short);
        told.dataset.tone = tone;
        mark.append(createStatusIcon(state, 14));
        row.append(told);
      } else if (state) mark.append(createStateMark(state, { size: 14, quiet: true }));
      row.append(node('span', 'request-row-time', time));
      const item = node('li');
      item.append(row);
      return item;
    }));
    mark();
    if (held) rows().find(row => row.dataset.id === held)?.focus();
  }
  // 창에 다 들어가지 않는 목록은 위아래 끝에 반 줄을 비웁니다. 그러면 어느 줄에 멈춰도 더 있는 쪽의 줄이 반만 보입니다(styles.css).
  function fit() {
    const { scrollTop } = box;
    list.classList.remove('is-long');
    list.classList.toggle('is-long', box.scrollHeight > box.clientHeight);
    box.scrollTop = scrollTop;
  }

  // 닫힌 채로 둔 요약은 다시 그려도 닫혀 있고, 다른 세션을 열면 닫습니다.
  function drawSummary(room) {
    const summary = summaryOf(room), box = $('session-summary');
    const drawn = JSON.stringify([room.id, summary]);
    if (drawn === drawnSummary) return;
    if (box.dataset.room !== room.id) box.open = false;
    box.dataset.room = room.id;
    drawnSummary = drawn;
    box.hidden = !summary;
    $('session-summary-time').textContent = summary?.at ? shortDate.format(new Date(summary.at)) : '';
    $('session-summary-body').replaceChildren(...(summary?.groups || []).flatMap(([, name, items]) => {
      const group = node('ul');
      group.append(...items.map(item => node('li', '', item)));
      return [node('h3', '', name), group];
    }));
  }

  // 세션을 다시 그릴 때마다 부릅니다. 대화가 놓인 뒤라야 자리를 잴 수 있습니다.
  function render() {
    const room = getRoom();
    asks = room.messages.filter(entry => entry.author === 'user');
    if (list.dataset.room !== room.id) {
      list.dataset.room = room.id;
      current = '';
      if (list.matches(':popover-open')) list.hidePopover();
    }
    count.hidden = asks.length < 2;
    $('request-list-count').textContent = `요청 ${asks.length}개`;
    count.setAttribute('aria-label', `요청 목록, ${asks.length}개`);
    sync();
    if (list.matches(':popover-open')) {
      drawRows();
      fit();
    }
    drawSummary(room);
  }

  press.addEventListener('click', () => { if (current) go(current); });
  // 줄은 열 때 그리고, 화면에 있는 요청의 줄에서 시작합니다.
  list.addEventListener('beforetoggle', event => {
    count.setAttribute('aria-expanded', String(event.newState === 'open'));
    if (event.newState === 'open') drawRows();
  });
  list.addEventListener('toggle', event => {
    if (event.newState !== 'open') return;
    fit();
    const all = rows(), at = all.findIndex(item => item.dataset.id === current);
    // 위로 세 줄을 함께 보입니다.
    all[Math.max(0, at - 3)]?.scrollIntoView({ block: 'start' });
    all.at(at)?.focus({ preventScroll: true });
  });
  window.addEventListener('resize', () => { if (list.matches(':popover-open')) fit(); });
  box.addEventListener('keydown', event => moveFocus(event, rows()));
  // Tab으로 목록을 나가면 닫습니다. 열린 채 두면 휴대폰에서는 초점이 목록에 가려진 곳으로 갑니다.
  // 누름으로 나갈 때는 닫지 않습니다. 목록 버튼을 누른 것이면 그 누름이 닫기도 전에 닫혀 다시 열립니다.
  let byTab = false;
  list.addEventListener('keydown', event => { byTab = event.key === 'Tab'; });
  list.addEventListener('focusout', ({ relatedTarget }) => {
    const left = byTab && !list.contains(relatedTarget);
    byTab = false;
    if (left) list.hidePopover();
  });
  box.addEventListener('click', event => {
    const row = event.target.closest('.request-row');
    if (!row) return;
    list.hidePopover();
    go(row.dataset.id);
  });

  return { render, sync };
}
