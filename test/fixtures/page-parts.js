// 변경 보기와 커밋을 다루는 테스트가 함께 쓰는 조각입니다.
import { readFileSync } from 'node:fs';
import { changeTotal, commitCounts, commitLine, commitRows } from '../../public/diff-review-ui.js';
import { node } from './mini-dom.js';

const html = readFileSync(new URL('../../public/index.html', import.meta.url), 'utf8');

// index.html에서 요소 하나를 그대로 옮겨 와 이름이 어긋나면 바로 드러나게 합니다.
export function fromPage(id) {
  const root = node('div');
  let at = root;
  const start = html.lastIndexOf('<', html.indexOf(`id="${id}"`));
  for (const [tag, close, name, attributes, text] of html.slice(start).matchAll(/<(\/?)([a-z][\w-]*)((?:\s[^<>]*)?)>|([^<]+)/giu)) {
    if (!name) { if (tag.trim()) at.append(text.trim()); continue; }
    if (close) at = at.parentElement;
    else {
      const element = node(name);
      for (const [, key, value = ''] of attributes.matchAll(/([\w-]+)(?:="([^"]*)")?/gu)) { element.setAttribute(key, value); if (key === 'hidden') element.hidden = true; }
      at.append(element);
      if (!attributes.endsWith('/')) at = element;
    }
    if (at === root) return root.firstElementChild;
  }
  throw Error(id);
}

// app.js가 코드 탭과 브랜치 메뉴에 넘기는 세는 함수의 자리입니다. 실행 기록이 없는 세션에서는 이것과 같습니다.
export function countChanges(status) {
  const counts = commitCounts(commitRows(status));
  const total = changeTotal(status);
  return { counts, total, some: total > counts.secret + counts.blocked, line: commitLine({ total, ...counts }) };
}
