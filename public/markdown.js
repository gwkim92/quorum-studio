import MarkdownIt from './markdown-it.js';
import { configureMarkdown, pathBreakParts } from './markdown-text.js';
import { fileRefSuffix } from './markdown-text.js';

export async function copyText(source) {
  try {
    await navigator.clipboard.writeText(source || '');
    return true;
  } catch {
    const area = document.createElement('textarea');
    area.value = source || '';
    area.setAttribute('readonly', '');
    area.className = 'sr-only';
    document.body.append(area);
    area.select();
    let copied = false;
    try { copied = document.execCommand('copy'); } catch {}
    area.remove();
    return copied;
  }
}

const markdown = configureMarkdown(new MarkdownIt({ html: false, breaks: true }));

markdown.renderer.rules.image = (tokens, index, options, env, renderer) =>
  markdown.utils.escapeHtml(renderer.renderInlineAsText(tokens[index].children, options, env));

for (const rule of ['th_open', 'td_open']) {
  markdown.renderer.rules[rule] = (tokens, index, options, _env, renderer) => {
    const token = tokens[index];
    const style = token.attrIndex('style');
    if (style >= 0) token.attrs[style] = ['class', 'markdown-' + token.attrs[style][1].split(':')[1]];
    return renderer.renderToken(tokens, index, options);
  };
}

export function renderMarkdown(container, text) {
  const fragment = document.createElement('template');
  fragment.innerHTML = markdown.render(text);

  for (const link of fragment.content.querySelectorAll('a')) {
    const href = link.getAttribute('href');
    if (/^https?:\/\//i.test(href)) {
      link.target = '_blank';
      link.rel = 'noopener noreferrer';
    } else {
      link.replaceWith(...link.childNodes);
    }
  }

  for (const pre of fragment.content.querySelectorAll('pre')) {
    const block = document.createElement('div');
    block.className = 'code-block';
    const code = pre.querySelector('code');
    const langClass = code && [...code.classList].find(name => name.startsWith('language-'));
    const lang = langClass ? langClass.slice('language-'.length) : '코드';
    const header = document.createElement('div');
    header.className = 'code-block-header';
    const label = document.createElement('span');
    label.className = 'code-lang';
    label.textContent = lang;
    const copyButton = document.createElement('button');
    copyButton.type = 'button';
    copyButton.className = 'code-copy quiet-button';
    copyButton.textContent = '복사';
    let timer;
    copyButton.addEventListener('click', async () => {
      const source = code ? code.textContent : pre.textContent;
      if (!await copyText(source)) return;
      copyButton.textContent = '복사됨 ✓';
      copyButton.classList.add('copied');
      clearTimeout(timer);
      timer = setTimeout(() => {
        copyButton.textContent = '복사';
        copyButton.classList.remove('copied');
      }, 1500);
    });
    header.append(label, copyButton);
    pre.replaceWith(block);
    block.append(header, pre);
  }

  for (const fileSpan of fragment.content.querySelectorAll('.markdown-file[title]')) {
    const fullPath = fileSpan.getAttribute('title') || '';
    if (!fullPath) continue;
    const label = fileSpan.textContent.trim();
    const suffix = fileRefSuffix(fullPath, label);
    if (suffix) {
      const hint = document.createElement('span');
      hint.className = 'markdown-file-path';
      hint.textContent = ` · ${suffix}`;
      fileSpan.append(hint);
    }
    fileSpan.setAttribute('role', 'button');
    fileSpan.tabIndex = 0;
    fileSpan.setAttribute('aria-label', `${label || fullPath} 경로 복사: ${fullPath}`);
    let timer;
    const triggerCopy = async () => {
      if (!await copyText(fullPath)) return;
      fileSpan.classList.add('copied');
      clearTimeout(timer);
      timer = setTimeout(() => fileSpan.classList.remove('copied'), 1500);
    };
    fileSpan.addEventListener('click', () => {
      if (!String(getSelection?.() || '')) triggerCopy();
    });
    fileSpan.addEventListener('keydown', event => {
      if (event.key !== 'Enter' && event.key !== ' ') return;
      event.preventDefault();
      triggerCopy();
    });
  }

  // 코드 칩·파일 참조(파일 경로 등)는 '/', '-', '.', '_' 뒤에서만 줄이 바뀌도록 그 자리에 <wbr>을 넣습니다(5차 A).
  // 복사는 원문(data-copy)을 쓰고, <wbr>은 글자가 아니라서 화면에서 골라 복사해도 원문과 같습니다.
  for (const chip of fragment.content.querySelectorAll(':is(code, .markdown-file):not(pre code)')) {
    const walker = document.createTreeWalker(chip, NodeFilter.SHOW_TEXT);
    const texts = [];
    for (let text = walker.nextNode(); text; text = walker.nextNode()) texts.push(text);
    for (const text of texts) {
      const parts = pathBreakParts(text.data);
      if (parts.length < 2) continue;
      text.replaceWith(...parts.flatMap((part, index) => (index ? [document.createElement('wbr'), part] : [part])));
    }
  }

  for (const table of fragment.content.querySelectorAll('table')) {
    const wrapper = document.createElement('div');
    wrapper.className = 'markdown-table';
    table.replaceWith(wrapper);
    wrapper.append(table);
  }

  container.replaceChildren(fragment.content);
}
