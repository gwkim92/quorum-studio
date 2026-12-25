// 화면 모듈 테스트용 최소 DOM입니다. 브라우저 패키지 없이 만들기·찾기·누르기만 흉내 냅니다.
const attributeName = key => 'data-' + key.replace(/[A-Z]/gu, letter => '-' + letter.toLowerCase());

function matches(element, selector) {
  if (selector === '*') return true;
  const parts = selector.match(/^[a-z][\w-]*|\.[\w-]+|#[\w-]+|\[[^\]]+\]/giu) || [];
  return parts.length > 0 && parts.every(part => {
    if (part[0] === '.') return element.classList.contains(part.slice(1));
    if (part[0] === '#') return element.id === part.slice(1);
    if (part[0] !== '[') return element.tagName === part.toUpperCase();
    const [, name, value] = /^\[([\w-]+)(?:="?([^"\]]*)"?)?\]$/u.exec(part);
    const current = element.getAttribute(name) ?? (typeof element[name] === 'string' ? element[name] : null);
    return value === undefined ? current !== null : current === value;
  });
}

export class MiniElement {
  constructor(tag) {
    this.tagName = tag.toUpperCase();
    this.localName = tag;
    this.childNodes = [];
    this.parentElement = null;
    this.listeners = {};
    this.attributes = new Map();
    this.hidden = false;
    const element = this;
    this.dataset = new Proxy({}, {
      get: (_, key) => element.attributes.get(attributeName(key)),
      set: (_, key, value) => (element.attributes.set(attributeName(key), String(value)), true),
      has: (_, key) => element.attributes.has(attributeName(key)),
      deleteProperty: (_, key) => (element.attributes.delete(attributeName(key)), true),
    });
    const names = () => new Set((this.attributes.get('class') || '').split(/\s+/u).filter(Boolean));
    const save = set => this.attributes.set('class', [...set].join(' '));
    this.classList = {
      contains: name => names().has(name),
      add: (...list) => save(new Set([...names(), ...list])),
      remove: (...list) => save(new Set([...names()].filter(name => !list.includes(name)))),
      toggle: (name, force = !names().has(name)) => (force ? this.classList.add(name) : this.classList.remove(name), force),
    };
  }
  get className() { return this.attributes.get('class') || ''; }
  set className(value) { this.attributes.set('class', String(value)); }
  get id() { return this.attributes.get('id') || ''; }
  set id(value) { this.attributes.set('id', String(value)); }
  get isConnected() { return Boolean(globalThis.document?.body?.contains(this)); }
  get children() { return this.childNodes.filter(child => child instanceof MiniElement); }
  get firstElementChild() { return this.children[0] || null; }
  get lastElementChild() { return this.children.at(-1) || null; }
  get textContent() { return this.childNodes.map(child => (child instanceof MiniElement ? child.textContent : child.data)).join(''); }
  set textContent(value) { this.replaceChildren(...(value === '' ? [] : [String(value)])); }
  setAttribute(name, value) { this.attributes.set(name, String(value)); }
  getAttribute(name) { return this.attributes.get(name) ?? null; }
  hasAttribute(name) { return this.attributes.has(name); }
  removeAttribute(name) { this.attributes.delete(name); }
  toggleAttribute(name, force = !this.hasAttribute(name)) { if (force) this.setAttribute(name, ''); else this.removeAttribute(name); return force; }
  insertAt(index, nodes) {
    const list = nodes.map(value => (value instanceof MiniElement || value?.data !== undefined ? value : { data: String(value) }));
    for (const value of list) if (value instanceof MiniElement) { value.remove(); value.parentElement = this; }
    this.childNodes.splice(index, 0, ...list);
  }
  append(...nodes) { this.insertAt(this.childNodes.length, nodes); }
  prepend(...nodes) { this.insertAt(0, nodes); }
  replaceChildren(...nodes) {
    for (const child of this.children) child.parentElement = null;
    this.childNodes = [];
    this.append(...nodes);
  }
  insertBefore(node, next) { node.remove(); this.insertAt(next ? this.childNodes.indexOf(next) : this.childNodes.length, [node]); }
  after(...nodes) { this.parentElement.insertAt(this.parentElement.childNodes.indexOf(this) + 1, nodes); }
  before(...nodes) { this.parentElement.insertAt(this.parentElement.childNodes.indexOf(this), nodes); }
  replaceWith(...nodes) { const parent = this.parentElement; const at = parent.childNodes.indexOf(this); this.remove(); parent.insertAt(at, nodes); }
  remove() {
    if (!this.parentElement) return;
    this.parentElement.childNodes.splice(this.parentElement.childNodes.indexOf(this), 1);
    this.parentElement = null;
  }
  contains(other) { return other === this || this.children.some(child => child.contains(other)); }
  closest(selector) { return this.matches(selector) ? this : this.parentElement?.closest(selector) || null; }
  matches(selector) { return selector.split(',').some(part => matches(this, part.trim())); }
  querySelectorAll(selector) {
    const found = [];
    const visit = (element, path) => {
      for (const child of element.children) {
        const steps = selector.split(',').map(part => part.trim().split(/\s+/u));
        const hit = steps.some(step => {
          if (!matches(child, step.at(-1))) return false;
          let rest = step.length - 2;
          for (let i = path.length - 1; i >= 0 && rest >= 0; i -= 1) if (matches(path[i], step[rest])) rest -= 1;
          return rest < 0;
        });
        if (hit) found.push(child);
        visit(child, [...path, child]);
      }
    };
    visit(this, []);
    return found;
  }
  querySelector(selector) { return this.querySelectorAll(selector)[0] || null; }
  addEventListener(type, listener) { (this.listeners[type] ||= []).push(listener); }
  removeEventListener(type, listener) { this.listeners[type] = (this.listeners[type] || []).filter(item => item !== listener); }
  async dispatch(type, event = {}) {
    const full = { type, target: this, currentTarget: this, preventDefault() {}, stopPropagation() {}, ...event };
    for (const listener of this.listeners[type] || []) await listener(full);
  }
  async click() { if (!this.disabled) await this.dispatch('click'); }
  close() { this.open = false; return this.dispatch('close'); }
  focus() { globalThis.document && (globalThis.document.activeElement = this); }
  setSelectionRange(...range) { this.selection = range; }
  requestSubmit() { return this.dispatch('submit'); }
}

// 전역 document를 잠시 바꾸고 테스트가 끝나면 되돌립니다.
export function installDom(t) {
  const before = globalThis.document;
  const body = new MiniElement('body');
  const document = {
    body, hidden: false, activeElement: body,
    createElement: tag => new MiniElement(tag),
    createElementNS: (_, tag) => new MiniElement(tag),
    createTextNode: text => ({ data: String(text) }),
    getElementById: id => body.querySelector('#' + id),
    querySelector: selector => body.querySelector(selector),
    querySelectorAll: selector => body.querySelectorAll(selector),
    addEventListener() {},
  };
  globalThis.document = document;
  t.after(() => { if (before === undefined) delete globalThis.document; else globalThis.document = before; });
  return document;
}

export function node(tag, className, text) {
  const element = new MiniElement(tag);
  if (className) element.className = className;
  if (text !== undefined) element.textContent = text;
  return element;
}

export function button(className, text, action) {
  const element = node('button', className, text);
  element.type = 'button';
  element.addEventListener('click', action);
  return element;
}
