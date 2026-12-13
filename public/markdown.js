import MarkdownIt from './markdown-it.js';
import { configureMarkdown, pathBreakParts } from './markdown-text.js';
import { authUrl } from './api-client.js';
import { fileRefSuffix, projectMediaFile, projectMediaPath, videoExtension } from './markdown-text.js';
import { createCopyIconButton } from './uistacks-ui.js';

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

markdown.renderer.rules.image = (tokens, index, options, env, renderer) => {
  const token = tokens[index];
  const label = markdown.utils.escapeHtml(renderer.renderInlineAsText(token.children, options, env));
  const path = projectMediaPath(token.attrGet('src'));
  if (!path || !env.images) return label;
  const i = env.images.push(path) - 1;
  return '<span data-inline-image="' + i + '">' + label + '</span>';
};

export function videoPlayer(url, name) {
  const video = document.createElement('video');
  video.controls = true;
  video.playsInline = true;
  video.preload = 'metadata';
  video.className = 'reply-player';
  video.setAttribute('aria-label',name + ' 재생');
  video.addEventListener('error', () => {
    const error = document.createElement('span');
    error.className = 'reply-video-error';
    error.textContent = '영상을 재생할 수 없습니다. 원본 파일과 코덱을 확인하세요.';
    video.replaceWith(error);
  }, { once:true });
  video.src = authUrl(url);
  return video;
}

async function mediaUrl(context,path) {
  const file = await projectMediaFile(context.roomId,context.runId,path);
  return '/api/rooms/' + encodeURIComponent(context.roomId) + '/attachments/' + file + '?runId=' + encodeURIComponent(context.runId);
}

function videoCard(placeholder, path, context) {
  const name = placeholder.textContent.trim() || path.split('/').at(-1);
  const card = document.createElement('span');
  card.className = 'reply-video';
  const title = document.createElement('strong');
  title.textContent = name;
  const download = document.createElement('a');
  download.textContent = '다운로드';
  download.download = path.split('/').at(-1);
  download.setAttribute('aria-label', name + ' 다운로드');
  card.append(title,download);
  placeholder.replaceWith(card);
  mediaUrl(context,path).then(url => {
    download.href = authUrl(url);
    card.append(videoPlayer(url,name));
  }).catch(() => { download.replaceWith('미리보기 없음'); });
}

function mediaPreview(placeholder, path, context, inline) {
  if (videoExtension.test(path)) {
    for (const sibling of [placeholder.previousSibling,placeholder.nextSibling]) {
      if (sibling?.nodeType === Node.TEXT_NODE && /^\s*[·|•]\s*$/u.test(sibling.textContent)) sibling.remove();
    }
    videoCard(placeholder,path,context);
    return;
  }
  const name = placeholder.textContent.trim() || path.split('/').at(-1);
  const btn = document.createElement('button');
  btn.type = 'button';
  btn.className = inline ? 'reply-image' : 'reply-image-link';
  btn.setAttribute('aria-label', name + ' 크게 보기');
  btn.textContent = name;
  btn.disabled = true;
  placeholder.replaceWith(btn);
  function unavailable() {
    btn.disabled = true;
    btn.className = 'reply-image-missing';
    btn.textContent = name + ' · 미리보기 없음';
    btn.title = path;
    btn.setAttribute('aria-label', btn.textContent);
  }
  mediaUrl(context,path).then(url => {
    btn.addEventListener('click', () => context.open(url, name));
    if (!inline) { btn.disabled = false; return; }
    const img = document.createElement('img');
    img.alt = name;
    img.loading = 'eager';
    img.decoding = 'async';
    img.addEventListener('error', () => {
      if (img.dataset.retry) { unavailable(); return; }
      img.dataset.retry = '1';
      img.src = authUrl(url + '&retry=1');
    });
    img.addEventListener('load', () => { btn.disabled = false; });
    btn.replaceChildren(img);
    img.src = authUrl(url);
  }).catch(unavailable);
}

for (const rule of ['th_open', 'td_open']) {
  markdown.renderer.rules[rule] = (tokens, index, options, _env, renderer) => {
    const token = tokens[index];
    const style = token.attrIndex('style');
    if (style >= 0) token.attrs[style] = ['class', 'markdown-' + token.attrs[style][1].split(':')[1]];
    return renderer.renderToken(tokens, index, options);
  };
}

export function renderMarkdown(container, text, context) {
  const images = context ? [] : null;
  const fragment = document.createRange().createContextualFragment(markdown.render(text, { images }));

  for (const link of fragment.querySelectorAll('a')) {
    const href = link.getAttribute('href');
    const path = context && projectMediaPath(href);
    if (path && !link.querySelector('[data-inline-image]')) {
      mediaPreview(link, path, context, false);
    } else if (!link.querySelector('[data-inline-image]') && /^https?:\/\//i.test(href)) {
      link.target = '_blank';
      link.rel = 'noopener noreferrer';
    } else {
      link.replaceWith(...link.childNodes);
    }
  }

  for (const marker of fragment.querySelectorAll('[data-inline-image]')) {
    mediaPreview(marker, images[Number(marker.dataset.inlineImage)], context, true);
  }

  for (const pre of fragment.querySelectorAll('pre')) {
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
    const copyButton = createCopyIconButton({
      getText: () => (code ? code.textContent : pre.textContent),
      copyFn: copyText,
    });
    copyButton.className = 'code-copy quiet-button';
    copyButton.classList.add('us-copy-btn');
    header.append(label, copyButton);
    pre.replaceWith(block);
    block.append(header, pre);
  }

  for (const fileSpan of fragment.querySelectorAll('.markdown-file[title]')) {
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
  for (const chip of fragment.querySelectorAll(':is(code, .markdown-file):not(pre code)')) {
    const walker = document.createTreeWalker(chip, NodeFilter.SHOW_TEXT);
    const texts = [];
    for (let text = walker.nextNode(); text; text = walker.nextNode()) texts.push(text);
    for (const text of texts) {
      const parts = pathBreakParts(text.data);
      if (parts.length < 2) continue;
      text.replaceWith(...parts.flatMap((part, index) => (index ? [document.createElement('wbr'), part] : [part])));
    }
  }

  for (const table of fragment.querySelectorAll('table')) {
    const wrapper = document.createElement('div');
    wrapper.className = 'markdown-table';
    table.replaceWith(wrapper);
    wrapper.append(table);
  }

  container.replaceChildren(fragment);
}
