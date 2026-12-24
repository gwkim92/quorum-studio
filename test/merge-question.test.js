import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { runInNewContext } from 'node:vm';

const app = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8');
function part(head, end) {
  const from = app.indexOf(head);
  assert.notEqual(from, -1, head);
  return app.slice(from, app.indexOf(end, from) + end.length);
}

// 작업 세션 창의 병합 단추를 누르고, 물은 말과 서버에 보낸 것을 돌려준다.
async function press(undecided, answer) {
  const asked = [], sent = [];
  const status = { canMerge: true, worktreeBranch: 'quorum/t1', aheadCount: 2, mainBranch: 'main', undecided };
  let click;
  runInNewContext(part('function agreeToMerge(', '\n}\n') + part("$('task-worktree-merge')?.addEventListener(", '\n});'), {
    $: () => ({ addEventListener: (_, act) => { click = act; } }),
    window: { confirm: text => { asked.push(text); return answer; } },
    api: async (path, body) => { if (body) sent.push(JSON.parse(JSON.stringify(body))); return status; },
    studioPage: false, room: { id: 'r1' }, sessionTaskId: 't1', taskById: () => ({ id: 't1', worktree: '/copies/t1' }),
    route: () => '/api/rooms/r1', running: () => false, sending: false,
    fetchGitInfo: async () => {}, render() {}, takeRoom() {}, statusText() {},
  });
  await click();
  return { asked, sent };
}

test('새 숨김 파일은 병합을 묻는 창에서 이름을 보고 동의해야 커밋한다', async () => {
  const paths = Array.from({ length: 32 }, (_, i) => `.tool${i + 1}`);
  const undecided = paths.map(path => ({ path, reason: 'unfamiliar' }));
  const no = await press(undecided, false);
  assert.deepEqual([no.asked.length, no.sent], [1, []]);
  assert.match(no.asked[0], /quorum\/t1 브랜치\(2개 커밋\)를 main에 병합[^]*함께 커밋합니다\.\n\.tool1\n[^]*\.tool30\n외 2개$/u);
  const yes = await press(undecided, true);
  assert.deepEqual(yes.sent, [{ worktree: '/copies/t1', cleanup: true, commitFiles: paths }]);
  // 호스트가 알리지 않은 파일은 묻지도 보내지도 않는다.
  const plain = await press(undefined, true);
  assert.match(plain.asked[0], /병합하고 작업 사본을 정리할까요\?$/u);
  assert.deepEqual(plain.sent, [{ worktree: '/copies/t1', cleanup: true }]);
});

test('작업 사본을 병합하는 요청은 모두 사용자가 동의한 파일 이름을 함께 보낸다', () => {
  const requests = [...app.matchAll(/'\/worktree-merge', \{([^}]*)\}/gu)].map(found => found[1].trim());
  assert.ok(requests.length >= 2, '요청을 찾지 못했다');
  for (const request of requests) assert.match(request, /, \.\.\.agreed$/u);
});
