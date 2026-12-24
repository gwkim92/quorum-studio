import test from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';

const root = new URL('../', import.meta.url);
const read = path => readFileSync(new URL(path, root), 'utf8');

test('화면의 스위치와 거절 이유는 테스트 권한을 같은 이름으로 부른다', () => {
  const screens = readdirSync(new URL('public/', root)).filter(name => name.endsWith('.js')).map(name => read('public/' + name)).join('\n');
  const reasons = read('crates/quorum-native/src/studio/classic/integrations/mcp/gate/refusal.rs');
  assert.match(reasons, /테스트·빌드 실행을 허용하거나/u);
  assert.match(screens, /label: '테스트·빌드 실행'/u);
  assert.doesNotMatch(screens, /'셸 허용'|테스트 셸/u);
});

test('권한 요청 카드가 길어도 답하는 버튼은 화면에 남는다', () => {
  const css = read('public/styles.css');
  // 이유와 위치가 붙은 카드는 390px 폭에서 240px쯤입니다.
  assert.match(css, /^\.mcp-permissions \{[^}]*max-height: min\(340px, 44dvh\)/mu);
  assert.match(css, /^\.mcp-permission > \.mcp-permission-actions \{[^}]*position: sticky; bottom: 0;[^}]*background: var\(--surface\)/mu);
});

test('명령에만 여는 접근이 많아도 아래의 명령을 카드 밖으로 밀지 않는다', () => {
  const css = read('public/styles.css');
  assert.match(css, /^\.mcp-access \{[^}]*max-height: min\(212px, 24dvh\);[^}]*overflow: auto; \}/mu);
  assert.match(css, /^ {2}\.mcp-access \{ max-height: min\(150px, 18dvh\); \}/mu);
  assert.match(css, /^ {2}\.mcp-permission:has\(\.mcp-permission-actions > :nth-child\(3\)\) \.mcp-access \{ max-height: 96px; \}/mu, '좁은 화면에서 버튼이 두 줄이면 그만큼 줄인다');
});
