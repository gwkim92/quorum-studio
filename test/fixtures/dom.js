// 화면 모듈을 브라우저 없이 돌려 보는 작은 DOM입니다. 이 저장소의 화면 코드가 쓰는 만큼만 흉내 냅니다.
const simple = /^([a-z0-9*]+)?((?:#[\w-]+|\.[\w-]+|\[[^\]]+\]|:not\([^)]+\)|:disabled|:focus(?:-visible)?|:popover-open)*)$/iu;

function matchesSimple(element, selector) {
  const [, tag, rest] = simple.exec(selector) || (() => { throw new Error('이 DOM이 모르는 선택자: ' + selector); })();
  if (tag && tag !== '*' && element.tagName !== tag.toUpperCase()) return false;
  for (const part of rest.match(/#[\w-]+|\.[\w-]+|\[[^\]]+\]|:not\([^)]+\)|:disabled|:focus(?:-visible)?|:popover-open/gu) || []) {
    if (part[0] === '#' ? element.id !== part.slice(1)
      : part[0] === '.' ? !element.classList.contains(part.slice(1))
        : part === ':disabled' ? !element.disabled : part === ':popover-open' ? !element.popoverOpen
          : part.startsWith(':focus') ? element.ownerDocument.activeElement !== element
            : part.startsWith(':not(') ? matchesSimple(element, part.slice(5, -1))
              : !matchesAttribute(element, part.slice(1, -1))) return false;
  }
  return true;
}

function matchesAttribute(element, source) {
  const [, name, operator, value] = /^([\w-]+)(?:(\^?=)"?([^"]*)"?)?$/u.exec(source);
  const actual = name === 'hidden' ? (element.hidden ? '' : null) : element.getAttribute(name);
  if (operator === undefined) return actual !== null;
  return operator === '=' ? actual === value : Boolean(actual?.startsWith(value));
}

function matches(element, selector) {
  return selector.split(',').some(one => {
    const parts = one.trim().replace(/\s*>\s*/gu, ' ').split(/\s+(?![^[]*\])/u);
    if (!matchesSimple(element, parts.at(-1))) return false;
    let index = parts.length - 2;
    for (let parent = element.parentElement; parent && index >= 0; parent = parent.parentElement) {
      if (matchesSimple(parent, parts[index])) index -= 1;
    }
    return index < 0;
  });
}

class FakeElement {
  constructor(doc, tag) {
    this.ownerDocument = doc;
    this.tagName = tag.toUpperCase();
    this.attributes = new Map();
    this.childNodes = [];
    this.parentElement = null;
    this.listeners = {};
    this.className = '';
    this.id = '';
    this.value = '';
    this.title = '';
    this.hidden = false;
    this.disabled = false;
    if (tag === 'dialog' || tag === 'details') this.open = false;
    this.dataset = new Proxy({}, {
      set: (target, key, value) => { target[key] = String(value); this.attributes.set('data-' + key.replace(/[A-Z]/gu, c => '-' + c.toLowerCase()), String(value)); return true; },
      deleteProperty: (target, key) => { delete target[key]; this.attributes.delete('data-' + key.replace(/[A-Z]/gu, c => '-' + c.toLowerCase())); return true; },
    });
  }
  get classList() {
    const read = () => this.className.split(/\s+/u).filter(Boolean);
    return {
      contains: name => read().includes(name),
      add: (...names) => { this.className = [...new Set([...read(), ...names])].join(' '); },
      remove: (...names) => { this.className = read().filter(name => !names.includes(name)).join(' '); },
      toggle: (name, on = !read().includes(name)) => { this.classList[on ? 'add' : 'remove'](name); return on; },
    };
  }
  get children() { return this.childNodes.filter(child => child instanceof FakeElement); }
  get firstElementChild() { return this.children[0] || null; }
  get lastElementChild() { return this.children.at(-1) || null; }
  get nextElementSibling() { const all = this.parentElement?.children || []; return all[all.indexOf(this) + 1] || null; }
  get previousElementSibling() { const all = this.parentElement?.children || []; return all[all.indexOf(this) - 1] || null; }
  get isConnected() { return this === this.ownerDocument.body || Boolean(this.parentElement?.isConnected); }
  get textContent() { return this.childNodes.map(child => (child instanceof FakeElement ? child.textContent : child)).join(''); }
  set textContent(value) { this.replaceChildren(...(value === '' ? [] : [String(value)])); }
  setAttribute(name, value) { if (name === 'id') this.id = value; else if (name === 'class') this.className = value; this.attributes.set(name, String(value)); }
  getAttribute(name) { return name === 'id' ? this.id || null : name === 'class' ? this.className || null : this.attributes.get(name) ?? null; }
  hasAttribute(name) { return this.attributes.has(name); }
  removeAttribute(name) { this.attributes.delete(name); }
  detach(nodes) { for (const item of nodes) if (item instanceof FakeElement) item.remove(); return nodes.map(item => { if (item instanceof FakeElement) item.parentElement = this; return item instanceof FakeElement ? item : String(item); }); }
  append(...nodes) { this.childNodes.push(...this.detach(nodes)); }
  prepend(...nodes) { this.childNodes.unshift(...this.detach(nodes)); }
  // 속성과 글자만 봅니다. 브라우저처럼 입력한 값과 리스너는 보지 않습니다.
  isEqualNode(other) {
    const look = item => JSON.stringify([item.tagName, item.className, item.id, item.hidden, item.disabled, item.open, [...item.attributes].sort(), item.childNodes.map(child => (child instanceof FakeElement ? look(child) : child))]);
    return look(this) === look(other);
  }
  insertBefore(item, next) { this.detach([item]); this.childNodes.splice(next ? this.childNodes.indexOf(next) : this.childNodes.length, 0, item); return item; }
  before(...nodes) { for (const item of nodes) this.parentElement.insertBefore(item, this); }
  after(...nodes) { const next = this.nextElementSibling; for (const item of nodes) this.parentElement.insertBefore(item, next); }
  replaceChildren(...nodes) { for (const child of this.children) child.parentElement = null; this.childNodes = []; this.append(...nodes); }
  remove() { const parent = this.parentElement; if (!parent) return; parent.childNodes = parent.childNodes.filter(child => child !== this); this.parentElement = null; }
  contains(other) { for (let item = other; item; item = item.parentElement) if (item === this) return true; return false; }
  matches(selector) { return matches(this, selector); }
  closest(selector) { for (let item = this; item; item = item.parentElement) if (item.matches(selector)) return item; return null; }
  querySelectorAll(selector) { return this.children.flatMap(child => [...(child.matches(selector) ? [child] : []), ...child.querySelectorAll(selector)]); }
  querySelector(selector) { return this.querySelectorAll(selector)[0] || null; }
  addEventListener(type, listener) { (this.listeners[type] ??= []).push(listener); }
  dispatch(type, event = {}) {
    const full = { type, target: this, defaultPrevented: false, preventDefault() { this.defaultPrevented = true; }, stopPropagation() { this.stopped = true; }, ...event };
    // 브라우저의 close는 부모로 올라가지 않습니다.
    for (let item = this; item && !full.stopped; item = type === 'close' ? null : item.parentElement) {
      full.currentTarget = item;
      for (const listener of item.listeners[type] || []) listener(full);
      item['on' + type]?.(full);
    }
    return full;
  }
  dispatchEvent(event) { return this.dispatch(event.type); }
  click() { if (!this.disabled) this.dispatch('click'); }
  showModal() { this.open = true; }
  close() { if (!this.open) return; this.open = false; this.dispatch('close'); }
  // 열기 전과 연 뒤에 알리고, 닫으면 열기 전의 초점으로 돌아갑니다. 부모로는 올라가지 않습니다.
  togglePopover(open) {
    if (Boolean(this.popoverOpen) === open) return;
    const tell = type => { for (const listener of this.listeners[type] || []) listener({ type, newState: open ? 'open' : 'closed' }); };
    if (open) this.focusBefore = this.ownerDocument.activeElement;
    tell('beforetoggle');
    this.popoverOpen = open;
    if (!open && this.contains(this.ownerDocument.activeElement)) this.focusBefore?.focus();
    tell('toggle');
  }
  showPopover() { this.togglePopover(true); }
  hidePopover() { this.togglePopover(false); }
  focus() { if (!this.disabled && !this.hidden) this.ownerDocument.activeElement = this; }
  get tabIndex() { return Number(this.getAttribute('tabindex') ?? (/^(?:BUTTON|A|INPUT|TEXTAREA|SELECT|SUMMARY)$/u.test(this.tagName) ? 0 : -1)); }
  set tabIndex(value) { this.setAttribute('tabindex', value); }
  getClientRects() { return this.isConnected && !this.closest('[hidden]') ? [{}] : []; }
  checkVisibility() {
    for (let item = this; item?.parentElement; item = item.parentElement) {
      if (item.hidden || (item.parentElement.tagName === 'DETAILS' && !item.parentElement.open && item.tagName !== 'SUMMARY')) return false;
    }
    return this.isConnected;
  }
  getBoundingClientRect() { return this.box || { top: 0, bottom: 0, height: 0 }; }
  // select와 form이 쓰는 만큼입니다. 양식을 비우면 처음 값으로 돌아갑니다.
  get options() { return this.querySelectorAll('option'); }
  get elements() { return Object.fromEntries(this.querySelectorAll('[name]').map(field => [field.getAttribute('name'), field])); }
  reset() { for (const field of this.querySelectorAll('[name]')) { field.value = field.getAttribute('value') || field.options[0]?.value || ''; field.checked = false; } }
  setCustomValidity(text) { this.validationMessage = text; }
  reportValidity() { return !this.validationMessage; }
  scrollIntoView() {}
  select() {}
}

export function fakeDocument() {
  const doc = { listeners: {} };
  doc.createElement = tag => new FakeElement(doc, tag);
  doc.createElementNS = (_, tag) => new FakeElement(doc, tag);
  doc.createTextNode = text => String(text);
  doc.body = doc.createElement('body');
  doc.activeElement = doc.body;
  doc.getElementById = id => doc.body.querySelector('#' + id);
  doc.querySelector = selector => doc.body.querySelector(selector);
  doc.querySelectorAll = selector => doc.body.querySelectorAll(selector);
  doc.addEventListener = (type, listener) => { (doc.listeners[type] ??= []).push(listener); };
  // app.js의 node()·button()과 같은 모양입니다.
  doc.node = (tag, className, text) => { const item = doc.createElement(tag); if (className) item.className = className; if (text !== undefined) item.textContent = text; return item; };
  doc.button = (className, text, action) => { const item = doc.node('button', className, text); item.type = 'button'; item.addEventListener('click', action); return item; };
  doc.element = (tag, { dataset, ...props } = {}) => {
    const item = doc.createElement(tag);
    for (const [key, value] of Object.entries(props)) if (key in item) item[key] = value; else item.setAttribute(key, value);
    for (const [key, value] of Object.entries(dataset || {})) item.dataset[key] = value;
    return item;
  };
  return doc;
}

// app.js처럼 불러올 수 없는 파일에서 꺼낸 식 하나를 돌립니다. scope에 없는 이름은 아무 일도 하지 않습니다.
export function runPart(source, scope) {
  const nothing = new Proxy(() => nothing, { get: (_, name) => (typeof name === 'symbol' || name === 'then' ? undefined : nothing) });
  const names = new Proxy(scope, { has: () => true, get: (own, name) => (typeof name === 'symbol' ? undefined : name in own ? own[name] : name in globalThis ? globalThis[name] : nothing) });
  return Function('names', 'with (names) { return ' + source + '; }')(names);
}
