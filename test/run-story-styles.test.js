// 실행 이야기의 모양 가운데 숫자로 정한 것: 글자 대비, 줄바꿈, 휴대폰에서 대화에 남기는 자리, 누르는 자리.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8').replace(/\/\*[\s\S]*?\*\//gu, '');
const story = css.slice(css.indexOf('\n.state-mark {'));
// 고른 이름의 규칙을 모두 모읍니다. 뒤에 온 값이 앞의 값을 덮습니다.
function style(source, selector) {
  const found = {};
  for (const [, names, body] of source.matchAll(/([^{}]+)\{([^{}]*)\}/gu)) {
    if (!names.split(/,(?![^(]*\))/u).some(name => name.trim() === selector)) continue;
    for (const line of body.split(';')) { const at = line.indexOf(':'); if (at > 0) found[line.slice(0, at).trim()] = line.slice(at + 1).trim(); }
  }
  return found;
}
// 휴대폰 폭의 규칙만 모읍니다.
const phone = [...css.matchAll(/@media \(max-width: 620px\) \{\n([\s\S]*?)\n\}\n/gu)].map(([, body]) => body).join('\n');

const tokens = start => { const from = css.indexOf(start), block = css.slice(from, css.indexOf('\n}', from)); return name => new RegExp(`--${name}:\\s*([^;]+);`, 'u').exec(block)[1].trim(); };
const rgb = value => (value.startsWith('#') ? [1, 3, 5].map(at => parseInt(value.slice(at, at + 2), 16)) : value.match(/[\d.]+/gu).map(Number));
const over = (top, below, share = top[3] ?? 1) => below.map((value, at) => top[at] * share + value * (1 - share));
const light = color => { const [r, g, b] = color.map(value => { const v = value / 255; return v <= .03928 ? v / 12.92 : ((v + .055) / 1.055) ** 2.4; }); return .2126 * r + .7152 * g + .0722 * b; };
const contrast = (a, b) => { const [low, high] = [light(a), light(b)].sort((x, y) => x - y); return (high + .05) / (low + .05); };

// 라이트 테마에서 중단 4.1:1, 입력창 아래의 '실패' 4.46:1이었습니다.
test('빨강 글자는 두 테마 모두 놓이는 바탕에서 4.5:1을 넘는다', () => {
  for (const theme of [':root {', ':root[data-theme="dark"] {']) {
    const token = tokens(theme);
    const ink = value => { const mixed = /^color-mix\(in srgb, var\(--red\) (\d+)%, var\(--ink\)\)$/u.exec(value); return mixed ? over(rgb(token('red')), rgb(token('ink')), mixed[1] / 100) : rgb(token(/^var\(--([a-z-]+)\)$/u.exec(value)[1])); };
    for (const [selector, grounds, wash] of [
      ['.secondary.stop:not(:disabled)', ['paper', 'surface', 'surface-2'], true],
      ['.status-line.error', ['paper', 'surface', 'surface-2']], ['.status-line .status-failure', ['paper', 'surface', 'surface-2']],
      ['.state-mark[data-tone="danger"]', ['paper', 'surface', 'surface-2', 'sidebar-bg']], ['.system-message.error', ['paper'], true],
    ]) {
      const { color } = style(css, selector);
      assert.ok(color, selector + '에 글자색이 있어야 한다');
      for (const ground of grounds) {
        const below = wash ? over(rgb(token('red-wash')), rgb(token(ground))) : rgb(token(ground));
        assert.ok(contrast(ink(color), below) >= 4.5, `${theme} ${selector} on ${ground}: ${contrast(ink(color), below).toFixed(2)}`);
      }
    }
  }
});

// 투명도로 흐리면 초점이 남은 버튼의 글자를 읽기 어렵고, 바탕에 따라 대비가 달라집니다.
test('일하는 동안 잠긴 버튼의 글자도 두 테마에서 4.5:1을 넘는다', () => {
  const { color, background, opacity = '1' } = style(story, ':is(.run-card-actions, .changes-actions, .file-picker, .automation-actions, .mcp-permission > .mcp-permission-actions) button[aria-disabled="true"]:is(*, :hover)');
  assert.equal(opacity, '1');
  for (const theme of [':root {', ':root[data-theme="dark"] {']) {
    const token = tokens(theme), value = name => rgb(token(/^var\(--([a-z-]+)\)$/u.exec(name)[1]));
    for (const ground of ['paper', 'surface']) {
      const share = contrast(value(color), over(value(background), rgb(token(ground))));
      assert.ok(share >= 4.5, `${theme} ${ground}: ${share.toFixed(2)}`);
    }
  }
});

// 기본 동작은 34px, 옆의 다른 버튼은 28px이었습니다(휴대폰에서는 44px과 40px).
test('카드 안에 나란히 선 버튼은 높이가 같다', () => {
  const wide = [...css.matchAll(/@media \(min-width: 621px\) \{\n([\s\S]*?)\n\}\n/gu)].map(([, body]) => body).join('\n');
  const row = style(wide, ':is(.run-card-actions, .inline-plan-actions, .task-recovery-actions):has(> :is(.primary, .secondary)) > button');
  assert.equal(row['min-height'], 'var(--field-h)', '눈금의 버튼 높이를 쓴다');
  const size = name => parseFloat(tokens(':root {')(/^var\(--([a-z\d-]+)\)$/u.exec(name)[1]));
  const text = parseFloat(style(story, '.run-card')['line-height']);
  assert.ok(text + 2 * size(row['padding-block']) + 2 <= size(row['min-height']), '글과 여백이 그 높이를 넘지 않아야 버튼마다 달라지지 않는다');
  // 휴대폰에서는 기본 버튼이 한 줄을 다 쓰고 나머지는 그 아래에 한 줄에 둘씩 섭니다.
  const each = style(phone, '.run-card > .run-card-actions > button');
  // 44px은 손가락과 좁은 창의 규칙 하나가 정합니다(test/touch-sizes.test.js).
  assert.deepEqual([each.flex, each['min-width'], each['min-height']], ['1 1 calc(50% - var(--space-4))', 'max-content', undefined]);
  assert.equal(style(phone, '.run-card > .run-card-actions > .primary')['flex-basis'], '100%');
});

// 브라우저가 그리는 막대는 통과가 하나도 없어도 다 찬 것처럼 진했습니다.
test('검토 막대는 빈 자리와 채운 자리의 색이 다르다', () => {
  assert.equal(style(css, '.review-head progress').appearance, 'none');
  const bar = part => style(css, `:is(.execution-progress progress, .review-head progress, .pb-progress)::${part}`).background;
  assert.deepEqual([bar('-webkit-progress-bar'), bar('-webkit-progress-value')], ['transparent', 'var(--accent)'], '빈 자리의 색은 한 겹만 칠한다');
  assert.equal(style(css, '.review-head progress').background, 'var(--line-strong)');
});

test('휴대폰의 맨 아래로는 오른쪽의 44px 화살표이고, 이름은 화면 읽기 프로그램에 남는다', () => {
  const jump = style(phone, '.chat-jump-latest');
  assert.deepEqual([jump.width, jump.height, jump.right, jump.left, jump.transform], ['var(--touch-h)', 'var(--touch-h)', '14px', 'auto', 'none']);
  const name = style(phone, '.chat-jump-latest > span');
  assert.deepEqual([name['clip-path'], name.display], ['inset(50%)', undefined]);
});

test('찾아간 메시지는 요청 막대와 떠 있는 알림 아래에 놓인다', () => {
  assert.equal(style(css.slice(0, css.indexOf('@media (max-width: 620px)')), '.conversation-stage > .conversation-scroll')['scroll-padding-top'], 'calc(var(--brief-h) + 16px)');
  assert.ok(parseFloat(style(phone, '.app-toast-place:has(> .app-toast:not([hidden])) ~ .conversation-stage > .conversation-scroll')['scroll-padding-top']) >= 80, '두 줄짜리 알림이 떠 있는 동안');
  assert.doesNotMatch(phone, /\n\s*\.conversation-stage > \.conversation-scroll \{/u, '알림이 없으면 휴대폰에서도 막대 아래 16px이다');
  assert.equal(style(css, ':is(.show-inspector, .show-rooms) .app-toast-place').visibility, 'hidden', '덮은 목록 위로 나오지 않는다');
  const top = parseFloat(style(phone, '.conversation-inner').padding) + parseFloat(style(phone, '.messages:not(:empty)')['padding-top']) + parseFloat(style(css, '.day-divider').margin);
  assert.equal(top, 32, '휴대폰에서도 날짜 위는 32px이다');
  assert.deepEqual([...css.matchAll(/\.app-toast[^{}]*~[^{}]*\{([^}]*)\}/gu)].map(match => match[1].trim()), ['scroll-padding-top: 80px;'], '알림이 뜨고 사라질 때 대화를 밀지 않는다');
});

test('결과 카드의 파일 줄에서 바뀐 줄 수는 긴 경로 옆에서도 꺾이지 않는다', () => {
  const { flex, 'white-space': wrap } = style(story, '.run-card .diff-stat');
  assert.deepEqual([flex, wrap], ['none', 'nowrap']);
});

test('휴대폰에서는 실행 중 표시줄이 대화에 자리를 더 남긴다', () => {
  const strip = style(phone, '.run-strip');
  assert.equal(strip['min-height'], '56px');
  assert.equal(strip['padding-block'], '6px');
  assert.equal(strip['margin-bottom'], 'var(--space-1)');
});

test('표시줄의 계획 보기는 글자만 한 줄이어도 누르는 자리가 24px 이상이다', () => {
  const rail = style(story, '.workflow-rail');
  assert.ok(parseFloat(rail['min-height']) >= 24, rail['min-height']);
  assert.equal(rail['margin-block'], '-2px', '표시줄의 높이는 그대로 둔다');
});

// 작은 글자를 큰 글자의 밑줄에 맞추면 줄이 20px에서 21px로 늘어, 'N초 전'이 나타나고 사라질 때마다 대화가 1px씩 움직였습니다.
test('활동 옆에 시간이 붙어도 표시줄의 높이는 그대로다', () => {
  const age = style(story, '.run-doing-age'), silent = style(story, '.run-doing[data-tone] > .run-doing-age');
  assert.equal(style(story, '.run-doing')['align-items'], 'baseline');
  assert.deepEqual([age['font-size'], age['line-height']], ['var(--font-xs)', '16px']);
  assert.deepEqual([silent['font-size'], silent['line-height']], ['inherit', 'inherit'], '응답이 없다는 문장은 옆 글자와 같은 크기로 줄을 바꾼다');
});

// 좁은 화면에서 두 줄이 되는 안내가 '없으 / 면'처럼 꺾였습니다.
test('표시줄의 안내는 낱말 사이에서 줄이 바뀐다', () => {
  assert.equal(style(story, '.run-strip-doings')['word-break'], 'keep-all');
});

// 검사 명령이 여럿이거나 길면 카드가 높이 제한(휴대폰 340px)을 넘어, 허용 버튼이 화면 밖으로 밀렸습니다.
// 400%로 확대한 작은 창만 다릅니다. 거기서 버튼이 자리를 지키면 명령이 가려져, 읽지 못한 명령에 답하게 됩니다.
test('승인 요청 카드가 길어도 거절과 허용 버튼은 늘 보이고, 명령을 가릴 만큼 작은 창에서만 카드와 함께 구른다', () => {
  const buttons = '.mcp-permission > .mcp-permission-actions', media = /@media ([^{]+?) \{\n([\s\S]*?)\n\}/gu;
  const actions = style(story.replace(media, ''), buttons);
  assert.deepEqual([actions.position, actions.bottom, actions.background], ['sticky', '0', 'var(--surface)']);
  assert.deepEqual([...css.matchAll(media)].filter(([, , body]) => style(body, buttons).position).map(([, when, body]) => [when, style(body, buttons).position]), [['(max-width: 620px) and (max-height: 300px)', 'static']]);
});

// 요청 카드의 규칙이 파일 뒤쪽으로 오면서, 이름을 하나씩만 쓴 프로젝트 MCP 카드의 규칙을 덮었습니다. 서버 목록과 버튼이 카드 밖으로 밀려 승인도 거절도 할 수 없었습니다.
test('프로젝트 MCP 승인 카드의 모양은 요청 카드의 규칙에 밀리지 않는다', () => {
  // 넓은 화면에서 이 이름들만으로 적은 규칙 가운데 이기는 값입니다. 이름이 많은 쪽이, 같으면 뒤에 온 쪽이 이깁니다.
  const won = (...names) => {
    const found = {};
    for (const [, selectors, body] of css.replace(/@media[^{]*\{\n[\s\S]*?\n\}\n/gu, '').matchAll(/([^{}]+)\{([^{}]*)\}/gu)) {
      const weight = Math.max(0, ...selectors.split(',').map(one => one.trim()).filter(one => /^(?:\.[\w-]+)+$/u.test(one)).map(one => one.slice(1).split('.')).filter(list => list.every(name => names.includes(name))).map(list => list.length));
      if (!weight) continue;
      for (const line of body.split(';')) {
        const at = line.indexOf(':'), key = line.slice(0, at).trim();
        if (at > 0 && weight >= (found[key]?.weight || 0)) found[key] = { weight, value: line.slice(at + 1).trim() };
      }
    }
    return key => found[key]?.value;
  };
  const area = won('mcp-permissions', 'room-mcp-permissions', 'project-mcp-approval');
  assert.deepEqual([area('display'), area('overflow')], ['flex', 'hidden'], '목록만 카드 안에서 내려간다');
  const card = won('mcp-permission', 'project-mcp-card');
  assert.deepEqual(['flex-direction', 'flex-wrap', 'align-items', 'padding'].map(card), ['column', 'nowrap', 'stretch', '0']);
});
