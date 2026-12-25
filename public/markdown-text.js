// DOM 없이 쓰는 텍스트 처리 함수입니다. 브라우저(markdown.js, app.js)와 서버·테스트가 함께 씁니다.

// 한글(음절·자모·호환 자모), 한자, 가나.
const CJK_RANGES = [
  [0x1100, 0x11ff], [0x3040, 0x30ff], [0x3130, 0x318f], [0x31f0, 0x31ff],
  [0x3400, 0x4dbf], [0x4e00, 0x9fff], [0xa960, 0xa97f], [0xac00, 0xd7af],
  [0xd7b0, 0xd7ff], [0xf900, 0xfaff], [0xff66, 0xff9f],
];

export function isCjkCode(code) {
  return CJK_RANGES.some(([start, end]) => code >= start && code <= end);
}

const LINE_HASH = /^#L(\d+)(?:C\d+)?(?:-L?(\d+)(?:C\d+)?)?$/u;

function decode(value) {
  try { return decodeURIComponent(value); } catch { return value; }
}

// 파일을 가리키는 링크 주소면 { path, line, title }을, 아니면 null을 돌려줍니다.
// file:///경로#L1-L2, /절대/경로:12, </공백 있는 경로>(markdown-it이 퍼센트 인코딩한 값)를 받습니다.
export function fileReference(href) {
  if (typeof href !== 'string') return null;
  const raw = href.trim();
  let rest;
  if (/^file:/iu.test(raw)) {
    rest = raw.slice(5).replace(/^\/\/(?:localhost)?(?=\/)/iu, '');
    if (rest.startsWith('//')) rest = rest.slice(1);
  } else if (/^\/(?!\/)/u.test(raw)) {
    rest = raw;
  } else {
    return null;
  }
  const hashAt = rest.indexOf('#');
  const hash = hashAt >= 0 ? rest.slice(hashAt) : '';
  const path = decode(hashAt >= 0 ? rest.slice(0, hashAt) : rest);
  const lines = LINE_HASH.exec(hash);
  const line = lines ? lines[1] + (lines[2] && lines[2] !== lines[1] ? '-' + lines[2] : '') : '';
  return { path, line, title: line ? path + ':' + line : path };
}

// 이만큼(칸)까지는 한 덩어리로 두는 코드입니다. 휴대폰의 한 줄에도 통째로 들어갑니다. 한글과 한자는 두 칸입니다.
const shortCode = 24;
const isShort = code => code.length <= shortCode && [...code].reduce((sum, letter) => sum + (isCjkCode(letter.codePointAt(0)) ? 2 : 1), 0) <= shortCode;

// markdown-it 인스턴스에 파일 링크와 CJK 강조, 짧은 코드의 규칙을 더합니다.
export function configureMarkdown(md) {
  const { escapeHtml, isMdAsciiPunct, isPunctChar, isWhiteSpace } = md.utils;

  // `npm test` 같은 짧은 코드는 띄어 쓴 곳에서 두 줄로 갈라지지 않습니다(styles.css의 is-short). 긴 코드는 줄이 바뀝니다.
  md.renderer.rules.code_inline = (tokens, index) => '<code' + (isShort(tokens[index].content) ? ' class="is-short"' : '') + '>' + escapeHtml(tokens[index].content) + '</code>';

  // file: 주소는 링크로 인정하되 아래 렌더러에서 이동할 수 없는 span으로만 그립니다.
  // javascript:·vbscript:·data: 판정은 markdown-it 기본 규칙을 그대로 씁니다.
  const validateLink = md.validateLink;
  md.validateLink = url => /^file:\//iu.test(url.trim()) || validateLink(url);

  const renderToken = (tokens, index, options, _env, self) => self.renderToken(tokens, index, options);
  const linkOpen = md.renderer.rules.link_open || renderToken;
  const linkClose = md.renderer.rules.link_close || renderToken;
  md.renderer.rules.link_open = (tokens, index, options, env, self) => {
    const href = tokens[index].attrGet('href') || '';
    const reference = fileReference(href) || (/^file:/iu.test(href) ? { title: decode(href) } : null);
    if (!reference) return linkOpen(tokens, index, options, env, self);
    for (let at = index + 1; at < tokens.length; at++) {
      if (tokens[at].type !== 'link_close') continue;
      tokens[at].meta = { ...tokens[at].meta, fileReference: true };
      break;
    }
    return '<span class="markdown-file" title="' + escapeHtml(reference.title) + '">';
  };
  md.renderer.rules.link_close = (tokens, index, options, env, self) => (
    tokens[index].meta?.fileReference ? '</span>' : linkClose(tokens, index, options, env, self)
  );

  // CommonMark는 `**"인용"**가`처럼 닫는 ** 앞이 문장부호이고 뒤가 글자면 강조로 닫지 않습니다.
  // 띄어쓰기 없이 조사가 붙는 한국어·중국어·일본어에서는 * 구분자 바로 옆의 CJK 글자를
  // 공백처럼 취급해 강조가 열리고 닫히게 합니다. 밑줄(_)과 그 밖의 경우는 기본 규칙 그대로입니다.
  const isPunct = code => isMdAsciiPunct(code) || isPunctChar(String.fromCharCode(code));
  md.inline.State = class extends md.inline.State {
    scanDelims(start, canSplitWord) {
      const marker = this.src.charCodeAt(start);
      if (marker !== 0x2a) return super.scanDelims(start, canSplitWord);
      const lastChar = start > 0 ? this.src.charCodeAt(start - 1) : 0x20;
      let pos = start;
      while (pos < this.posMax && this.src.charCodeAt(pos) === marker) pos++;
      const nextChar = pos < this.posMax ? this.src.charCodeAt(pos) : 0x20;
      const lastPunct = isPunct(lastChar);
      const nextPunct = isPunct(nextChar);
      const lastSpace = isWhiteSpace(lastChar);
      const nextSpace = isWhiteSpace(nextChar);
      const leftFlanking = !nextSpace && (!nextPunct || lastSpace || lastPunct || isCjkCode(lastChar));
      const rightFlanking = !lastSpace && (!lastPunct || nextSpace || nextPunct || isCjkCode(nextChar));
      return { can_open: leftFlanking, can_close: rightFlanking, length: pos - start };
    }
  };
  return md;
}

const LINK = /!?\[([^\]\n]*)\]\((?:<[^>\n]*>|(?:[^()\s]|\([^()\s]*\))*)(?:\s+"[^"\n]*")?\)/gu;

// 마크다운 기호를 걷어낸 한 줄 텍스트를 돌려줍니다. 검색 결과 조각에 씁니다.
export function plainText(markdown) {
  const lines = String(markdown ?? '').split(/\r?\n/u);
  const out = [];
  for (let line of lines) {
    if (/^\s*(?:```|~~~)/u.test(line)) continue;
    if (/^\s*(?:[-*_]\s*){3,}$/u.test(line)) continue;
    if (/^\s*\|?\s*:?-{2,}:?\s*(?:\|\s*:?-{2,}:?\s*)*\|?\s*$/u.test(line)) continue;
    line = line
      .replace(/^\s{0,3}#{1,6}\s+/u, '')
      .replace(/^\s*(?:>\s?)+/u, '')
      .replace(/^\s*(?:[-*+]|\d+[.)])\s+(?:\[[ xX]\]\s+)?/u, '')
      .replace(/^\s*\|(.*)\|\s*$/u, '$1')
      .replace(/\s\|\s/gu, ' · ');
    out.push(line);
  }
  return out.join(' ')
    .replace(LINK, '$1')
    .replace(/(`+)([^`]*?)\1/gu, '$2')
    .replace(/\*\*(?=\S)(.+?)\*\*/gu, '$1')
    .replace(/(^|[^\p{L}\p{N}_])__(?=\S)(.+?)__(?![\p{L}\p{N}_])/gu, '$1$2')
    .replace(/~~(?=\S)(.+?)~~/gu, '$1')
    .replace(/(^|[^A-Za-z0-9_*])\*(?=[^\s*])([^*]*?[^\s*])?\*(?![A-Za-z0-9_*])/gu, (_, before, inner = '') => before + inner)
    .replace(/\s+/gu, ' ')
    .trim();
}

// 서버 검색과 같은 기준(NFC, 공백 하나, 소문자)으로 검색어를 맞춥니다.
export function foldQuery(value) {
  return String(value ?? '').normalize('NFC').replace(/\s+/gu, ' ').trim().toLowerCase();
}

// text를 검색어와 일치한 부분과 나머지로 나눠 [{ text, hit }]로 돌려줍니다.
// 비교는 NFC·소문자로 하고, 돌려주는 조각은 NFC로 맞춘 원문입니다.
export function highlightParts(text, query) {
  const source = String(text ?? '').normalize('NFC');
  const needle = foldQuery(query);
  if (!source || !needle) return source ? [{ text: source, hit: false }] : [];
  let folded = '';
  const starts = [];
  let offset = 0;
  for (const char of source) {
    const lower = char === '\t' || char === '\n' || char === '\r' ? ' ' : char.toLowerCase();
    for (let i = 0; i < lower.length; i++) starts.push(offset);
    folded += lower;
    offset += char.length;
  }
  starts.push(source.length);
  const parts = [];
  let done = 0;
  let from = 0;
  while (from <= folded.length - needle.length) {
    const at = folded.indexOf(needle, from);
    if (at < 0) break;
    const start = starts[at];
    const end = starts[at + needle.length];
    if (start > done) parts.push({ text: source.slice(done, start), hit: false });
    parts.push({ text: source.slice(start, end), hit: true });
    done = end;
    from = at + needle.length;
  }
  if (done < source.length) parts.push({ text: source.slice(done), hit: false });
  return parts;
}

// 일치한 위치가 보이도록 text를 size 글자 안으로 자릅니다. 앞뒤를 자르면 …를 붙입니다.
export function snippetAround(text, query, size = 300) {
  const chars = Array.from(String(text ?? ''));
  if (chars.length <= size) return chars.join('');
  const needle = foldQuery(query);
  let folded = '';
  const owner = [];
  chars.forEach((char, index) => {
    const lower = char.toLowerCase();
    for (let i = 0; i < lower.length; i++) owner.push(index);
    folded += lower;
  });
  const found = needle ? folded.indexOf(needle) : -1;
  const at = found >= 0 ? owner[found] : 0;
  let start = Math.max(0, at - Math.floor(size / 4));
  start = Math.min(start, chars.length - (size - 1));
  let budget = size - (start > 0 ? 1 : 0);
  if (start + budget < chars.length) budget -= 1;
  const end = start + budget;
  return (start > 0 ? '…' : '') + chars.slice(start, end).join('') + (end < chars.length ? '…' : '');
}

// 코드 칩(파일 경로 등)을 줄바꿈해도 되는 자리에서 나눈 조각들을 돌려줍니다(5차 A).
// '/', '-', '.', '_' 바로 뒤가 줄바꿈 자리이고, 화면은 조각 사이에 <wbr>을 넣어 글자 중간에서 끊기지 않게 합니다.
// 구분자가 맨 끝에 있으면 뒤에 빈 조각을 만들지 않습니다. 조각을 이으면 원문과 같습니다.
const PATH_BREAK = /[/._-]/u;
export function pathBreakParts(text) {
  const source = String(text ?? '');
  const parts = [];
  let start = 0;
  for (let at = 0; at < source.length - 1; at++) {
    if (!PATH_BREAK.test(source[at]) || PATH_BREAK.test(source[at + 1])) continue;
    parts.push(source.slice(start, at + 1));
    start = at + 1;
  }
  if (start < source.length || !parts.length) parts.push(source.slice(start));
  return parts;
}

// 모호한 파일 링크 레이블('[홈](.../page.tsx:24)') 뒤에 붙일 짧은 파일명/경로를 돌려줍니다.
export function fileRefSuffix(title, label) {
  const full = String(title ?? '').trim().replace(/\/+$/u, '');
  const text = String(label ?? '').trim();
  if (!full || !text || /[/.:]/u.test(text)) return '';
  const segments = full.split('/').filter(Boolean);
  const base = segments.at(-1) || '';
  if (!base) return '';
  const match = /^(.+?)(:\d+(?:-\d+)?)$/u.exec(base);
  const file = match ? match[1] : base;
  const line = match ? match[2] : '';
  if (file.toLowerCase() === text.toLowerCase()) return line;
  if (/^(?:page|layout|route|index|mod|main)\.[^.]+$/iu.test(file) && segments.length >= 2) {
    const parent = segments.at(-2);
    if (parent && !parent.startsWith('(') && parent.length <= 32) return `${parent}/${base}`;
  }
  return base;
}

// Resolve only project-relative media references. A message never
// supplies a network address, an absolute file path or an attachment name.
export const videoExtension = /\.(?:mp4|m4v|webm|mov)$/iu;
export function projectMediaPath(href) {
  if (!href || typeof href !== 'string' || href.length > 2048) return '';
  let path;
  try { path = decodeURIComponent(href).replace(/^\.\//u, ''); } catch { return ''; }
  if (path.length > 512 || /[\x00-\x1f\x7f\\:?#]/u.test(path) || (!/\.(?:png|jpe?g|gif|webp)$/iu.test(path) && !videoExtension.test(path))) return '';
  if (path.split('/').some(p => !p || p.startsWith('.') || p === 'node_modules')) return '';
  return path;
}

// Identical in the browser and Node. Multiple copies of a task reply share
// the snapshot from that run, including after its Git worktree is removed.
export async function projectMediaFile(roomId, runId, path) {
  const bytes = new TextEncoder().encode(JSON.stringify([videoExtension.test(path) ? 'video-v1' : 'image-v1', roomId, runId, path]));
  const hash = new Uint8Array(await crypto.subtle.digest('SHA-256', bytes));
  const hex = Array.from(hash.slice(0, 18), n => n.toString(16).padStart(2, '0')).join('');
  return hex + path.slice(path.lastIndexOf('.')).toLowerCase();
}
