// 화면 마감 3차(H1·C1·B1·T1·D1·S1)의 배치 규칙: 순수 함수와 CSS·HTML 구조를 DOM 없이 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { shortPath } from '../public/layout-rules.js';

const css = readFileSync(new URL('../public/styles.css', import.meta.url), 'utf8');
const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
const rule = (source, selector) => {
  const at = source.indexOf(selector + ' {');
  assert.notEqual(at, -1, selector + ' 규칙이 있어야 한다');
  return source.slice(at, source.indexOf('}', at));
};
const block = (source, head) => {
  const at = source.indexOf(head);
  assert.notEqual(at, -1, head + ' 묶음이 있어야 한다');
  return source.slice(at, source.indexOf('\n}\n', at));
};

test('H1: 상단 바 폴더는 마지막 두 단계만 보이고, 줄였으면 앞에 …/를 붙인다', () => {
  assert.equal(shortPath('/Users/me/projects/checkout/web'), '…/checkout/web');
  assert.equal(shortPath('/tmp/work-a'), '/tmp/work-a', '두 단계 이하면 그대로');
  assert.equal(shortPath('work-a'), 'work-a');
  assert.equal(shortPath('/a/b/c/'), '…/b/c', '끝의 / 는 단계로 세지 않는다');
  assert.equal(shortPath(''), '');
  assert.equal(shortPath(undefined), '');
  assert.match(app, /\$\('workspace-detail'\)\.textContent = room\.workspace && !room\.demo \? shortPath\(room\.workspace\) : detail;/);
  assert.match(app, /\$\('workspace-detail'\)\.title = room\.workspace \|\| '';/, '전체 경로는 title로 본다');
});

test('H1: 모델 정보가 없으면 모델 기록 없음 같은 자리 표시 문구를 화면·화면 읽기 설명 어디에도 두지 않는다', () => {
  assert.doesNotMatch(app, /['"`]모델 기록 없음['"`]/);
  assert.doesNotMatch(html, /모델 기록 없음/);
  assert.match(app, /if \(!model\?\.id\) return room\?\.demo \? '모델 호출 없음' : '';/);
  assert.match(app, /model\.hidden = !item\.model\?\.id;/, '메시지 머리줄의 모델 칸은 모델이 있을 때만 보인다');
  assert.match(app, /\$\('split-task-model'\)\.hidden = !modelText\(task\.model\);/);
  assert.match(app, /\$\('task-dialog-model'\)\.hidden = !modelText\(task\.model\);/);
});

test('H1: 퍼센트 칩은 컨텍스트 사용률임을 화면 읽기 프로그램과 title로 알린다', () => {
  assert.match(app, /badge\.append\(node\('span', 'sr-only', '컨텍스트 사용 '\)/);
  assert.match(app, /badge\.title = '컨텍스트 사용률 · ' \+ ctx\.title;/);
});

test('H1: 에이전트 줄과 진행자 선택은 상단 바 안에 있고, 좁은 상단 바에서는 한 줄로 내려간다', () => {
  const header = html.slice(html.indexOf('<header class="workspace-header">'), html.indexOf('</header>'));
  for (const id of ['room-title', 'workspace-detail', 'telemetry-bar', 'room-models', 'room-coordinator-select']) assert.match(header, new RegExp('id="' + id + '"'));
  const title = header.slice(header.indexOf('<div class="title-line">'), header.indexOf('</div>', header.indexOf('<div class="title-line">')));
  assert.match(title, /id="workspace-detail"/, '넓은 상단 바에서는 폴더가 제목 줄에 붙는다');
  assert.match(rule(css, '.workspace-header'), /container: workspace-head \/ inline-size;/);
  assert.match(rule(css, '.workspace-head'), /grid-template-areas: "menu title coord actions" "team team team team";/);
  assert.match(css, /\.telemetry-bar \{ display: contents; \}/);
  const narrowHead = block(css, '@container workspace-head (max-width: 699px)');
  assert.match(narrowHead, /\.workspace-detail \{ flex-basis: 100%; \}/);
  assert.match(narrowHead, /\.telemetry-bar \{ grid-area: team; display: flex;/);
  assert.match(rule(css, '.room-models'), /flex-wrap: nowrap;/, '에이전트 줄은 줄바꿈하지 않는다');
  const tiny = block(css, '@container workspace-head (max-width: 519px)');
  assert.match(tiny, /\.room-model-id \{ position: absolute; width: 1px; height: 1px; overflow: hidden; clip-path: inset\(50%\); \}/, '아주 좁으면 모델 이름은 화면 읽기 프로그램에만 남긴다');
});
