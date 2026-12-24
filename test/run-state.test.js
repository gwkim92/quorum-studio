import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync } from 'node:fs';
import { join } from 'node:path';
import { PAGE_CAUSES, RUN_ACTIONS, RUN_CAUSES, RUN_STATES, needsUser, runStateKey, sessionStateKey, stageText, stateInfo } from '../public/run-state.js';

test('실행 단계 값은 화면에 영어로 나오지 않는다', () => {
  assert.equal(stageText('work'), '작업 중');
  assert.equal(stageText('decide'), '할 일 정하는 중');
  assert.equal(stageText('완료 · 일부 확인 필요'), '완료 · 일부 확인 필요');
  assert.equal(stageText('something-new'), '진행 중');
  assert.equal(stageText('something-new', { ended: true }), '');
  assert.equal(stageText(''), '');
});

test('Rust 호스트가 쓰는 단계 값에는 모두 이름이 있다', () => {
  const root = new URL('../crates/quorum-native/src/studio', import.meta.url).pathname;
  const files = readdirSync(decodeURIComponent(root), { recursive: true }).filter(file => file.endsWith('.rs'));
  const missing = new Set();
  for (const file of files) {
    const source = readFileSync(join(decodeURIComponent(root), file), 'utf8');
    for (const match of source.matchAll(/\["stage"\] = json!\("([^"]+)"\)|\bstage\(shared, \w+, "([^"]+)"\)/gu)) {
      const id = match[1] || match[2];
      if (stageText(id) === '진행 중') missing.add(id);
    }
  }
  assert.deepEqual([...missing], []);
});

test('상태는 한 규칙으로 정하고 예전 기록도 읽는다', () => {
  assert.equal(runStateKey({ status: 'done' }), 'done');
  assert.equal(runStateKey({ status: 'done', outcome: { state: 'unverified' } }), 'unverified');
  assert.equal(runStateKey({ status: 'error', outcome: { state: '모르는 값' } }), 'failed');
  assert.equal(runStateKey({ status: 'running', stage: 'queued' }), 'queued');
  assert.equal(runStateKey({ status: 'running' }, { approval: true }), 'approval');
  assert.equal(sessionStateKey({ status: 'error', attention: null }), 'failed');
  assert.equal(sessionStateKey({ status: 'done', openRun: { status: 'error', outcome: { state: 'needs_fix' } } }), 'needs_fix');
  assert.equal(sessionStateKey({ status: 'running', openRun: { status: 'error' } }), 'running');
  assert.equal(needsUser('unverified'), true);
  assert.equal(needsUser('done'), false);
});

// 새 호스트도 예전에 저장한 실행은 결과 없이 '완료'라고만 알려 줍니다. 카드는 '고칠 것 있음'인데 상단 바는 '완료'였습니다.
test('열린 세션의 상태는 결과가 없는 예전 실행에서도 카드와 같은 말을 한다', () => {
  const old = extra => ({ id: 'r', state: 'done', run: { id: 'a', status: 'done', ...extra } });
  for (const run of [{ verification: { ok: false } }, { verification: { status: 'not_run' } }, { quality: { ok: false } }, {}]) assert.equal(sessionStateKey(old(run)), runStateKey(old(run).run), JSON.stringify(run));
  assert.equal(sessionStateKey(old({ verification: { ok: false } })), 'needs_fix');
  assert.equal(sessionStateKey(old({ verification: { ok: false }, outcome: { state: 'done' } })), 'done', '결과를 보내는 실행은 호스트의 말을 따른다');
  assert.equal(sessionStateKey({ ...old({}), state: 'reply' }), 'reply');
  assert.equal(sessionStateKey({ ...old({ verification: { ok: false } }), state: 'accepted' }), 'accepted');
});

// 화면만 쓰는 까닭을 같은 표에 두면 호스트의 이름과 견주는 검사(outcome/tests.rs)가 어긋납니다.
test('까닭의 표에는 호스트가 보내는 이름만 있다', () => {
  const host = readFileSync(new URL('../crates/quorum-native/src/studio/classic/workflow/outcome.rs', import.meta.url), 'utf8');
  const names = /const CAUSES: \[&str; \d+\] = \[([^\]]+)\]/u.exec(host)[1].match(/[a-z_]+/gu);
  assert.deepEqual(Object.keys(RUN_CAUSES).sort(), names.sort());
  assert.ok(Object.keys(PAGE_CAUSES).every(key => !Object.hasOwn(RUN_CAUSES, key)));
});

test('이름표에는 빈 말과 오류 코드가 없다', () => {
  for (const [key, value] of Object.entries(RUN_STATES)) if (key !== 'idle') assert.match(value.word, /[가-힣]/u, key);
  for (const [key, value] of Object.entries({ ...RUN_CAUSES, ...PAGE_CAUSES })) {
    assert.match(value.title, /[가-힣]/u, key);
    assert.doesNotMatch(value.title + value.next, /[A-Z]{3,}_/u, key);
  }
  for (const [key, value] of Object.entries(RUN_ACTIONS)) assert.match(value.label, /[가-힣]/u, key);
  assert.equal(stateInfo('없는 값'), RUN_STATES.idle);
});
