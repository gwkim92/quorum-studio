import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import * as groups from '../public/feed-groups.js';
import * as format from '../public/ui-format.js';

// Exercise the actual feed and SSE handlers without booting the server or connecting providers.
// Stand in for the browser only at the DOM, Markdown, unrelated panels and timer boundaries.
const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
function code(first, next) {
  const start = app.indexOf(first);
  const end = app.indexOf(next, start);
  assert.ok(start >= 0 && end > start, first);
  return app.slice(start, end);
}

function fixture(room) {
  let lookups = 0;
  const timers = [];
  function node(tag, cls, textContent) {
    const parts = new Map();
    return {
      dataset: {}, classList: { toggle() {} }, children: [], textContent, hidden: false,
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
        if (['.message-held', '.message-failure', '.message-latest', '.quorum-card', '.message-attachments'].includes(selector)) return null;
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
  const context = {
    ...groups, ...format, room, node, messageNode: node,
    document: { createElement: node }, $: () => feed, performance: { now: () => 0 },
    setTimeout: fn => timers.push(fn), sessionMail: { feed: () => [] },
    sending: false, acceptedRun: null, agentIds: ['codex', 'claude'], people: {},
    renderMarkdown: (body, value) => { body.textContent = value; },
    renderLiveTasks: noop, renderLiveProgress: noop, renderMembers: noop, renderTask: noop,
    renderDirectWorkDraft: noop, renderRoomModels: noop, taskResultBadge: () => null,
  };
  runInNewContext([
    code('function statusText(', 'function renderStatusParts('),
    code('const running =', 'const preflight ='),
    code('function dayKey(', 'function fillAnswer('),
    code('const opinionOpen =', 'const hasSharedSession ='),
    code('function activityFor(', 'function setActivityAge('),
    code('function roomFeedEntries(', 'function renderFullAccessToggle('),
    code('const streamingMessages =', 'function handleServerVersion('),
  ].join('\n'), context);
  context.renderFeed(feed, context.roomFeedEntries(), feed, false, undefined, true);
  lookups = 0;
  return {
    context, feed, node, delta: context.applyRoomDelta,
    flush() { assert.equal(timers.length, 1); timers.shift()(); },
    lookups: () => lookups,
  };
}

const pending = (id, author = 'codex') => ({ id, author, runId: 'run', pending: true, text: '' });
const sample = messages => ({ id: 'room', run: { id: 'run', status: 'running' }, tasks: [], messages });
const body = item => item.querySelector('.message-body');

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
  assert.equal(reply.querySelector('.message-activity').textContent, 'writing');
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
  room.tasks.push({ id: 't', messages });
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
  room.tasks.push({ id: 't', messages: structuredClone(room.messages) });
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

test('full rendering finds the same last replies as a per-task reverse scan, in linear reads', () => {
  const ui = fixture(sample([]));
  const { context, node } = ui;
  const held = new Map();
  context.renderHeld = (_, entry, latest) => held.set(entry.id, latest);
  context.taskResultBadge = () => null;
  let reads = 0;
  const entries = Array.from({ length: 500 }, (_, i) => ({
    id: 'm' + i, author: ['codex', 'user', 'claude'][i % 3],
    get taskId() { reads++; return i % 11 ? 't' + (i % 200) : undefined; },
  }));
  for (const scope of [undefined, 'split']) {
    reads = 0;
    context.renderFeed(node(), entries, node(), false, undefined, false, scope);
    assert.ok(reads < entries.length * 10, 'the number of task lookups stays proportional to history');
    for (const [i, entry] of entries.entries()) {
      const taskId = entry.taskId || scope;
      const last = entries.findLastIndex(other => context.agentIds.includes(other.author) && (other.taskId || scope) === taskId);
      assert.equal(held.get(entry.id), Boolean(taskId) && last === i);
    }
  }
});
