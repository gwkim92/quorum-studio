import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import * as groups from '../public/feed-groups.js';
import * as format from '../public/ui-format.js';
import * as cards from '../public/run-card.js';
import * as states from '../public/run-state.js';
import * as rules from '../public/layout-rules.js';

// Exercise the actual feed and SSE handlers without booting the server or connecting providers.
// Stand in for the browser only at the DOM, Markdown, unrelated panels and timer boundaries.
const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
function code(first, next) {
  const start = app.indexOf(first);
  const end = app.indexOf(next, start);
  assert.ok(start >= 0 && end > start, first);
  return app.slice(start, end);
}

function fixture(room, { tolerant = false } = {}) {
  let lookups = 0;
  const timers = [];
  const optional = new Set(['.quorum-card', '.message-attachments', '.message-trace', '.message-reviewers', '.message-questions']);
  function node(tag, cls, textContent) {
    const parts = new Map();
    const classes = new Set();
    return {
      dataset: {}, className: cls, children: [], textContent, hidden: false,
      classList: {
        toggle(key, show) { if (show) classes.add(key); else classes.delete(key); },
        contains: key => classes.has(key),
      },
      append(...nodes) { this.children.push(...nodes); },
      replaceChildren(...nodes) { this.children = nodes; },
      get firstChild() { return this.children[0]; },
      get nextSibling() { return this.parent?.children[this.parent.children.indexOf(this) + 1]; },
      remove() {
        if (!this.parent) return;
        this.parent.children.splice(this.parent.children.indexOf(this), 1);
        this.parent = null;
      },
      insertBefore(child, next) {
        child.remove();
        child.parent = this;
        this.children.splice(next ? this.children.indexOf(next) : this.children.length, 0, child);
      },
      contains(child) {
        return this.children.includes(child) || this.children.some(item => item.contains?.(child))
          || parts.get('.message-opinions-list')?.contains(child);
      },
      addEventListener() {}, setAttribute() {},
      querySelector(selector) {
        lookups++;
        if (selector === ':scope > .message-opinions[open]') return this.children.find(child => child.className === 'message-opinions' && child.open);
        if (['.reply-note', '.message-latest'].includes(selector)) return null;
        if (optional.has(selector)) return parts.get('.message-content')?.children.find(child => '.' + child.className === selector) || null;
        if (selector.includes(', .')) return this.children.find(child => selector.split(', ').includes('.' + child.className)) || null;
        const direct = this.children.find(child => child.className?.split(' ').includes(selector.slice(1)));
        if (direct) return direct;
        if (!parts.has(selector)) parts.set(selector, node());
        return parts.get(selector);
      },
      querySelectorAll(selector) {
        lookups++;
        return selector.startsWith(':scope > [data-id]') ? this.children.filter(item => item.dataset.id) : [];
      },
      scrollHeight: 1000, clientHeight: 100, scrollTop: 900,
    };
  }
  const feed = node();
  const noop = () => {};
  const faults = [];
  const context = {
    draw: (part, paint) => { try { paint(); } catch (error) { if (!tolerant) throw error; faults.push(part); } },
    ...groups, ...format, ...cards, ...states, ...rules, room, node, button: noop, messageNode: () => node('article', 'message'),
    createRunCards: () => ({ render: () => node('section', 'run-card') }), createFilePicker: () => noop, openModal: noop, guard: { rest: noop },
    document: { createElement: node }, $: () => feed, performance: { now: () => 0 },
    composerExtras: {}, modelText: model => model.id, commandKey: '⌘', touchScreen: { matches: false },
    setTimeout: fn => timers.push(fn), sessionMail: { feed: () => [] },
    opening: null, sending: false, acceptedRun: null, agentIds: ['codex', 'claude'], people: {},
    renderMarkdown: (body, value) => { body.textContent = value; },
    renderRunStrip: noop, renderMembers: noop, renderTask: noop,
    renderDirectWorkDraft: noop, renderRoomModels: noop, createStateMark: (key, { text }) => ({ textContent: text || key }),
  };
  runInNewContext([
    code('function statusText(', 'function renderStatusParts('),
    code('// 상태 그림과 말을 한자리에', 'const route ='),
    code('const running =', 'const preflight ='),
    code('function dayKey(', 'function fillAnswer('),
    code('const opinionOpen =', 'const hasSharedSession ='),
    code('// 이번 실행에서 작업을 맡은', '// 지금 실행이 하는 일을'),
    code('function roomFeedEntries(', 'function renderFullAccessToggle('),
    code('const streamingMessages =', 'function handleServerVersion('),
  ].join('\n'), context);
  context.renderFeed(feed, context.roomFeedEntries(), feed, false, undefined, true);
  lookups = 0;
  return {
    context, feed, node, faults, delta: context.applyRoomDelta,
    flush() { assert.equal(timers.length, 1); timers.shift()(); },
    lookups: () => lookups,
  };
}

const pending = (id, author = 'codex') => ({ id, author, runId: 'run', pending: true, text: '' });
const sample = messages => ({ id: 'room', run: { id: 'run', status: 'running' }, tasks: [], messages });
const body = item => item.querySelector('.message-body');

test('a full snapshot keeps all saved text searchable and only touches changed bodies', () => {
  const history = Array.from({ length: 1000 }, (_, i) => ({
    id: 'm' + i, author: i % 2 ? 'user' : 'codex', text: 'saved ' + i,
    trace: i % 2 ? [] : [{ label: 'checked' }],
  }));
  const ui = fixture(sample(history));
  const { feed, context } = ui;
  const refresh = () => context.renderFeed(feed, context.roomFeedEntries(), feed, false, undefined, true);
  const original = feed.children.slice();
  feed.scrollTop = 175;
  context.room = structuredClone(context.room);
  refresh();
  assert.ok(ui.lookups() < 10, 'no descendant queries in 1,000 unchanged messages');
  assert.equal(feed.scrollTop, 175);
  assert.equal(feed.children.length, history.length);
  context.room.messages[7].text = 'updated';
  context.room.messages[96].trace[0].label = 'rechecked';
  refresh();
  assert.ok(ui.lookups() < 55, 'only changed messages require descendant queries');
  assert.equal(feed.scrollTop, 175);
  for (const [i, item] of feed.children.entries()) {
    assert.equal(item, original[i]);
    assert.equal(body(item).textContent, context.room.messages[i].text);
  }
  assert.equal(feed.children[96].querySelector('.message-trace').dataset.list, '[{"label":"rechecked"}]');
  ui.delta({ type: 'stream', messageId: 'm7', text: 'late update' });
  ui.flush();
  assert.equal(body(original[7]).dataset.copy, 'late update');
});

test('optional sections arrive in display order without replacing an open trace or the message', () => {
  const ui = fixture(sample([{ id: 'q', author: 'codex', text: 'saved' }]));
  const { feed, context } = ui;
  const item = feed.firstChild;
  const refresh = () => context.renderFeed(feed, context.roomFeedEntries(), feed, false, undefined, true);
  assert.equal(item.querySelector('.message-trace'), null);
  assert.equal(item.querySelector('.message-questions'), null);
  context.people.claude = { name: 'Claude' };
  const entry = context.room.messages[0];
  entry.questions = ['question'];
  refresh();
  entry.trace = [{ label: 'tool' }];
  refresh();
  const trace = item.querySelector('.message-trace');
  trace.open = true;
  entry.reviewedBy = ['claude'];
  refresh();
  assert.equal(feed.firstChild, item);
  assert.equal(item.querySelector('.message-trace'), trace);
  assert.equal(trace.open, true);
  assert.deepEqual(item.querySelector('.message-content').children.map(el => el.className),
    ['message-trace', 'message-reviewers', 'message-questions']);
  entry.trace = entry.questions = entry.reviewedBy = [];
  refresh();
  for (const name of ['.message-trace', '.message-reviewers', '.message-questions']) assert.equal(item.querySelector(name).hidden, true);
});

test('history insertion, run completion and room switches invalidate the appropriate message state', () => {
  const ui = fixture(sample([{ id: 'a', author: 'codex', model: { id: 'x' }, runId: 'run', text: '[link]' }]));
  const { feed, context } = ui;
  const refresh = () => context.renderFeed(feed, context.roomFeedEntries(), feed, false, undefined, true);
  const item = feed.firstChild;
  const model = item.querySelector('.message-model');
  assert.equal(model.classList.contains('sr-only'), false);
  assert.equal(body(item).dataset.imagePhase, 'live');
  context.room.messages.unshift({ id: 'older', author: 'codex', model: { id: 'x' }, text: 'old' });
  refresh();
  assert.equal(feed.children[1], item);
  assert.equal(model.classList.contains('sr-only'), true);
  context.room.run.status = 'done';
  refresh();
  assert.equal(body(item).dataset.imagePhase, 'saved');
  context.room = { ...structuredClone(context.room), id: 'other' };
  refresh();
  assert.notEqual(feed.children[1], item);
});

test('stream bursts keep history untouched and update text, copy data, activity and trace together', () => {
  let reads = 0;
  const history = Array.from({ length: 1000 }, (_, index) => ({
    get id() { reads++; return 'old' + index; }, author: 'user', text: 'saved',
  }));
  const ui = fixture(sample([...history, pending('reply')]));
  const reply = ui.feed.children.at(-1);
  reads = 0;
  for (let i = 0; i < 40; i++) ui.delta({ type: 'stream', messageId: 'reply', text: 'token ' + i });
  ui.delta({ type: 'trace', messageId: 'reply', trace: [{ label: 'one' }] });
  ui.delta({ type: 'trace', messageId: 'reply', trace: { label: 'two' } });
  ui.delta({ type: 'activity', agent: 'codex', progress: { messageId: 'reply', label: 'writing' } });
  ui.flush();
  assert.ok(reads <= history.length, 'at most one lookup in history for the entire burst');
  assert.ok(ui.lookups() < 12, 'only the pending reply needs DOM queries');
  assert.equal(body(reply).textContent, 'token 39');
  assert.equal(body(reply).dataset.copy, 'token 39');
  assert.deepEqual(reply.querySelector('.message-activity').children.map(mark => mark.textContent), ['running'], '하는 일은 입력창 위 표시줄만 말한다');
  assert.equal(reply.querySelector('.message-trace').querySelector('.trace-list').children.length, 2);
  assert.equal(ui.feed.scrollTop, ui.feed.scrollHeight);
  ui.feed.scrollTop = 40;
  ui.delta({ type: 'stream', messageId: 'reply', text: 'next' });
  ui.flush();
  assert.equal(ui.feed.scrollTop, 40, 'do not move a reader back to the bottom');
});

test('pending opinion previews match a full render and stay inside their original disclosure', () => {
  const room = sample([{ ...pending('op', 'claude'), opinion: true }, pending('answer')]);
  const ui = fixture(room);
  const group = ui.feed.children[0];
  group.open = false;
  ui.delta({ type: 'stream', messageId: 'op', text: '# First line\nMore' });
  ui.delta({ type: 'stream', messageId: 'answer', text: 'response' });
  ui.flush();
  const full = fixture(room);
  const preview = item => item.querySelector('.message-opinions-preview').textContent;
  assert.equal(preview(group), 'claude: First line');
  assert.equal(preview(group), preview(full.feed.children[0]));
  assert.equal(body(ui.feed.children.at(-1)).textContent, body(full.feed.children.at(-1)).textContent);
  assert.equal(group.open, false);
});

test('a task stream updates the room mirror and its own pane with channel-local IDs', () => {
  const request = { id: 'req', author: 'user', text: 'do it' };
  const room = sample([request]);
  room.run.taskIds = ['t'];
  const messages = [request, pending('reply')];
  room.tasks.push({ id: 't', agent: 'codex', messages });
  const ui = fixture(room);
  const pane = ui.node();
  ui.context.renderFeed(pane, messages, pane, false, undefined, false, 't');
  ui.delta({ type: 'stream', taskId: 't', messageId: 'reply', text: 'in task' });
  ui.delta({ type: 'trace', taskId: 't', messageId: 'reply', trace: [{ label: 'tool' }] });
  ui.flush();
  assert.equal(ui.context.patchLiveFeed(pane, pane, 'other'), false);
  assert.equal(ui.context.patchLiveFeed(pane, pane, 't'), true);
  for (const element of [ui.feed, pane]) {
    const reply = element.children.at(-1);
    assert.equal(body(reply).textContent, 'in task');
    assert.equal(reply.querySelector('.message-trace').dataset.list, '[{"label":"tool"}]');
  }
  assert.equal(room.messages.length, 1);
});

test('a reply already streamed in both channels appears once and is removed by the final snapshot', () => {
  const request = { id: 'req', author: 'user', taskId: 't', text: 'continue' };
  const reply = { ...pending('room-0-stream'), taskId: 't' };
  const room = sample([request, reply]);
  room.run.taskIds = ['t'];
  room.tasks.push({ id: 't', agent: 'codex', messages: structuredClone(room.messages) });
  const ui = fixture(room);
  const pane = ui.node();
  ui.context.renderFeed(pane, room.tasks[0].messages, pane, false, undefined, false, 't');
  assert.deepEqual(ui.feed.children.map(el => el.dataset.id), ['req', reply.id]);
  for (const taskId of [null, 't']) ui.delta({ type: 'stream', taskId, messageId: reply.id, text: 'writing' });
  ui.flush();
  assert.equal(ui.context.patchLiveFeed(pane, pane, 't'), true);
  for (const el of [ui.feed, pane]) {
    assert.equal(el.children.length, 2);
    assert.equal(body(el.children[1]).textContent, 'writing');
  }
  const final = structuredClone(room);
  final.run.status = 'done';
  final.messages[1] = { ...reply, id: 'saved', pending: false, text: 'complete' };
  final.tasks[0].messages = structuredClone(final.messages);
  ui.context.room = final;
  ui.context.renderFeed(ui.feed, ui.context.roomFeedEntries(), ui.feed, false, undefined, true);
  ui.context.renderFeed(pane, final.tasks[0].messages, pane, false, undefined, false, 't');
  for (const el of [ui.feed, pane]) {
    assert.deepEqual(el.children.map(child => child.dataset.id), ['req', 'saved']);
    assert.equal(body(el.children[1]).textContent, 'complete');
  }
});

test('a full snapshot, a detached reply or an update to a completed message invalidates the fast path', () => {
  const room = sample([{ id: 'old', author: 'codex', text: 'saved' }, pending('reply')]);
  const ui = fixture(room);
  const patch = () => ui.context.patchLiveFeed(ui.feed, ui.feed);
  assert.equal(patch(), true);
  const reply = ui.feed.children.pop();
  assert.equal(patch(), false);
  ui.feed.children.push(reply);
  ui.context.room = structuredClone(room);
  assert.equal(patch(), false);
  ui.context.room = room;
  ui.delta({ type: 'stream', messageId: 'old', text: 'late update' });
  assert.equal(patch(), false);
});

test('full rendering finds the last failed reply of each run in linear reads', () => {
  const ui = fixture(sample([]));
  const { context, node } = ui;
  const covered = new Map();
  context.renderReplyNote = (_, entry, state) => covered.set(entry.id, state.covered);
  let reads = 0;
  const entries = Array.from({ length: 500 }, (_, i) => ({
    id: 'm' + i, author: ['codex', 'user', 'claude'][i % 3], text: 'text ' + i + '\n\n멈췄습니다.', error: i % 5 === 0,
    failure: i % 5 === 0 ? { kind: 'timeout' } : undefined,
    get runId() { reads++; return 'r' + (i % 40); },
  }));
  const models = new Map(Array.from({ length: 40 }, (_, i) => ['r' + i, { runId: 'r' + i, state: 'failed', title: '다른 까닭' }]));
  context.renderFeed(node(), entries, node(), false, undefined, false, undefined, models);
  assert.ok(reads < entries.length * 20, 'the number of run lookups stays proportional to history');
  for (const [i, entry] of entries.entries()) {
    const last = entries.findLastIndex(other => other.failure && other.runId === entry.runId);
    assert.equal(covered.get(entry.id), Boolean(entry.failure) && last === i, entry.id);
  }
});

test('a message that cannot be drawn does not hide the ones after it', () => {
  const ui = fixture(sample([{ id: 'a', author: 'user', text: '고쳐줘' }, { id: 'bad', author: 'codex', text: '깨진 기록', questions: ['무엇을 먼저 할까요?'], questionOptions: [null] }, { id: 'z', author: 'codex', text: '마지막 답' }]), { tolerant: true });
  const refresh = () => ui.context.renderFeed(ui.feed, ui.context.roomFeedEntries(), ui.feed, false, undefined, true);
  const message = ui.context.room.messages[1];
  Object.defineProperty(message, 'reviewedBy', { get() { throw TypeError('bad record'); } });
  message.text = '바뀐 글';
  ui.context.room.messages[2].text = '새 마지막 답';
  refresh();
  assert.deepEqual(ui.faults, ['대화']);
  assert.equal(body(ui.feed.children[2]).textContent, '새 마지막 답');
});
