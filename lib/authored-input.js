// Match the native host's direct_input. Retain the full original text for
// display and model context. Only this projection may influence routing.
const quoteEnds = new Map([['"', '"'], ["'", "'"], ['“', '”'], ['‘', '’'], ['「', '」'], ['『', '』']]);

export function directInput(text) {
  let out = '';
  let block, span, quote;
  for (const line of text.split(/\r\n?|\n/u)) {
    const trimmed = line.trimStart();
    const fence = /^(?:`{3,}|~{3,})/u.exec(trimmed)?.[0];
    if (block) {
      if (fence?.startsWith(block) && !trimmed.slice(fence.length).trim()) block = undefined;
      continue;
    }
    if (!span && !quote) {
      if (trimmed.startsWith('>') || /^(?: {4}|\t)/u.test(line)) continue;
      // A project command may put its template before a citation header.
      const header = line.search(/\[(?:인용(?:\]| · )|터미널 출력: )/u);
      if (header >= 0) {
        out += line.slice(0, header) + '\n';
        continue;
      }
      if (fence && (fence[0] === '~' || !trimmed.slice(fence.length).includes('`'))) {
        block = fence;
        continue;
      }
    }
    for (let i = 0; i < line.length; i++) {
      const ch = line[i];
      if (!quote && ch === '`') {
        const start = i;
        while (line[i + 1] === ch) i++;
        const width = i - start + 1;
        if (!span) {
          span = width;
          out += ' ';
        } else if (span === width) span = undefined;
        continue;
      }
      if (span) continue;
      if (ch === '\\' && i + 1 < line.length) {
        if (!quote) out += ch + line[i + 1];
        i++;
      } else if (quote) {
        if (ch === quote) quote = undefined;
      } else if (quoteEnds.has(ch) && !(ch === "'" && /[\p{L}\p{N}]/u.test(line[i - 1] || ''))) {
        // Keep evidence of a quoted title for the legacy ambiguity check.
        quote = quoteEnds.get(ch);
        out += ch + '…' + quote;
      } else {
        out += ch;
      }
    }
    out += '\n';
  }
  return out.trim();
}
