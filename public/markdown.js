import MarkdownIt from './markdown-it.js';

const markdown = new MarkdownIt({ html: false, breaks: true });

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
    } else if (/^\/(?!\/)/.test(href)) {
      const reference = document.createElement('span');
      reference.className = 'markdown-file';
      reference.title = href;
      try { reference.title = decodeURIComponent(href); } catch {}
      reference.append(...link.childNodes);
      link.replaceWith(reference);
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
    copyButton.className = 'code-copy';
    copyButton.textContent = '복사';
    let timer;
    copyButton.addEventListener('click', async () => {
      const source = code ? code.textContent : pre.textContent;
      let copied = false;
      try {
        await navigator.clipboard.writeText(source || '');
        copied = true;
      } catch {
        const area = document.createElement('textarea');
        area.value = source || '';
        area.setAttribute('readonly', '');
        area.className = 'sr-only';
        document.body.append(area);
        area.select();
        try { copied = document.execCommand('copy'); } catch {}
        area.remove();
      }
      if (!copied) return;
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

  for (const table of fragment.content.querySelectorAll('table')) {
    const wrapper = document.createElement('div');
    wrapper.className = 'markdown-table';
    table.replaceWith(wrapper);
    wrapper.append(table);
  }

  container.replaceChildren(fragment.content);
}
