// 되돌릴 수 없거나, 프로그램을 실행하거나, 밖으로 나가거나, 권한을 넓히는 일은 사용자가 확인한 뒤에만 서버에 보내는지 확인한다.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { api, startNativeSession } from '../public/api-client.js';
import { createCodeController } from '../public/code-ui.js';
import { createMcpController } from '../public/mcp-ui.js';
import { createRemoteController } from '../public/remote-ui.js';
import { fakeDocument, runPart } from './fixtures/dom.js';
import { countChanges } from './fixtures/page-parts.js';

const read = name => readFileSync(new URL('../public/' + name, import.meta.url), 'utf8');
const app = read('app.js');
// 이 화면은 서버가 따로 내려주는 묶음을 불러와서 Node가 그대로 읽지 못합니다. 불러오는 줄만 빼고 돌립니다.
const connectSessionMail = Function(read('session-mail.js').replace(/^import .*$/gmu, '').replace('export function', 'function') + '\nreturn connectSessionMail;')();
const cut = (head, end) => { const from = app.indexOf(head); assert.notEqual(from, -1, head); return app.slice(from, app.indexOf(end, from) + end.length); };
const settle = () => new Promise(resolve => setImmediate(resolve));

// 물음에 answer로 답하고, 물은 말과 서버에 보낸 것(본문이 있는 요청)을 모읍니다.
function page(t, answer, reads = {}) {
  const doc = fakeDocument(), asked = [], sent = [];
  const confirm = text => { asked.push(text); return answer; };
  Object.assign(globalThis, { document: doc, window: { quorumNativeClassic: true, confirm }, confirm });
  t.after(() => { for (const name of ['document', 'window', 'confirm']) delete globalThis[name]; });
  const $ = id => {
    if (!doc.getElementById(id)) doc.body.append(doc.element('button', { id }));
    return doc.getElementById(id);
  };
  const request = async (path, body) => {
    if (body) sent.push([path, body]);
    return reads[path] || {};
  };
  const press = (id, text, row = '') => {
    const found = $(id).querySelectorAll('button').find(item => item.textContent === text && (!row || item.closest('li')?.textContent.includes(row)));
    assert.ok(found, id + ' ' + row + ' ' + text);
    found.click();
    return settle();
  };
  const parts = { $, node: doc.node, button: doc.button, openModal: dialog => { dialog.open = true; }, togglePanel() {}, getRoom: () => ({ id: 'r1', name: '결제 오류', workspace: '/work/shop' }), statusText: (item, text) => { if (item) item.textContent = text; }, api: request };
  return { doc, $, asked, sent, press, parts, api: request, scope: { $, document: doc, window: globalThis.window, confirm, api: request, sending: false, studioPage: false, running: () => false, route: (id = 'r1') => '/api/rooms/' + id, room: { id: 'r1', name: '결제 오류', workspace: '/work/shop' }, rooms: [] } };
}

test('터미널 명령은 그대로 보여 주고 물은 뒤에만 실행한다', async t => {
  const calls = [];
  const fetched = globalThis.fetch;
  globalThis.fetch = async (path, options) => { calls.push([path, options.body && JSON.parse(options.body)]); return { ok: true, status: 200, json: async () => ({ authenticated: true, ticket: 'ticket' }) }; };
  t.after(() => { globalThis.fetch = fetched; delete globalThis.confirm; });
  assert.equal(await startNativeSession('test'), true);
  calls.length = 0;
  const asked = [];
  globalThis.confirm = text => { asked.push(text); return asked.length > 1; };
  await assert.rejects(api('/api/rooms/r1/terminal', { command: 'npm test && rm -r out' }), { code: 'CANCELLED' });
  assert.deepEqual(calls, [], '취소한 명령은 보내지 않는다');
  await api('/api/rooms/r1/terminal', { command: 'npm test && rm -r out' });
  assert.deepEqual(calls, [['/api/rooms/r1/terminal', { command: 'npm test && rm -r out', confirmed: true }]]);
  assert.match(asked[0], /npm test && rm -r out$/u, '실행할 명령을 줄이지 않고 보여 준다');
});

test('권한은 물은 뒤에만 넓히고, 거절하면 다른 설정도 보내지 않으며, 줄일 때는 묻지 않는다', async t => {
  // 팀 탭·권한 메뉴의 스위치와 세션 설정 창이 저장하는 두 길입니다.
  for (const [save, change] of [['saveRoomSettings', {}], ['saveSettingsForm', { name: '새 이름' }]]) {
    const run = async (answer, access, room = {}) => {
      const view = page(t, answer);
      Object.assign(view.scope, { nativeAccessLocked: () => false, nativeBrowserAvailable: () => true, nativeFullHint: '프로젝트 밖의 파일과 네트워크', nativeBrowserHint: '전용 Chrome' });
      Object.assign(view.scope.room, room);
      view.scope.confirmNativeAccess = runPart(cut('function confirmNativeAccess(', '\n}\n'), view.scope);
      await runPart(cut('async function ' + save + '(', '\n}\n'), view.scope)({ ...change, ...access }, view.$('save'));
      return { asked: view.asked, sent: view.sent.map(([, body]) => body) };
    };
    for (const [key, said] of [['fullAccess', /프로젝트 밖의 파일/u], ['allowTestShell', /빌드와 테스트를 실행/u], ['computerUse', /전용 Chrome/u]]) {
      const no = await run(false, { [key]: true });
      assert.deepEqual([no.asked.length, no.sent], [1, []], save + ' ' + key);
      assert.match(no.asked[0], said);
      assert.match(no.asked[0], /‘결제 오류’ 세션/u, '어느 세션인지 적는다');
      const [yes] = (await run(true, { [key]: true })).sent;
      assert.deepEqual([yes[key], yes.nativeConfirmAccess, yes.workspace], [true, 'r1', '/work/shop'], save + ' ' + key);
      const off = await run(false, { [key]: false }, { [key]: true });
      assert.deepEqual([off.asked, off.sent.length, off.sent[0][key], off.sent[0].nativeConfirmAccess], [[], 1, false, undefined], save + ' ' + key + ' 끄기');
    }
  }
});

test('세션과 작업 사본을 지우거나 합치고 CLI 세션을 비우는 일은 물은 뒤에만 한다', async t => {
  const copy = '/api/rooms/r1/worktree-merge?worktree=%2Fcopies%2Ft1';
  const reads = { [copy]: { canMerge: true, worktreeBranch: 'quorum/t1', aheadCount: 2, mainBranch: 'main' } };
  const cases = [
    ["$('delete-room').onclick = ", '\n};', view => view.$('delete-room').onclick(), /'결제 오류' 세션과 대화 기록을 삭제/u, ['/api/rooms/r1/delete', {}]],
    ['async function resetSession(', '\n}\n', (view, reset) => reset({ agent: 'claude' }), /클로의 CLI 세션을 초기화/u, ['/api/rooms/r1/reset-session', { agent: 'claude' }]],
    ['async function resetSession(', '\n}\n', (view, reset) => reset({ taskId: 't1' }), /이 작업의 CLI 세션을 초기화/u, ['/api/rooms/r1/reset-session', { taskId: 't1' }]],
    ["$('task-worktree-merge')?.addEventListener(", '\n});', view => view.$('task-worktree-merge').click(), /quorum\/t1 브랜치\(2개 커밋\)를 main에 병합/u, ['/api/rooms/r1/worktree-merge', { worktree: '/copies/t1', cleanup: true }]],
    ["$('task-worktree-remove')?.addEventListener(", '\n});', view => view.$('task-worktree-remove').click(), /병합하지 않은 작업 사본 폴더를 삭제/u, ['/api/rooms/r1/worktree-remove', { worktree: '/copies/t1' }]],
  ];
  for (const [head, end, act, question, request] of cases) for (const answer of [false, true]) {
    const view = page(t, answer, reads);
    Object.assign(view.scope, { people: { claude: { name: '클로' } }, sessionTaskId: 't1', taskById: () => ({ id: 't1', worktree: '/copies/t1' }) });
    view.scope.agreeToMerge = runPart(cut('function agreeToMerge(', '\n}\n'), view.scope);
    await act(view, runPart(cut(head, end), view.scope));
    await settle();
    assert.equal(view.asked.length, 1, head);
    assert.match(view.asked[0], question);
    assert.deepEqual(view.sent, answer ? [request] : [], head + answer);
  }
});

test('원격에 푸시하고 PR을 만드는 일과 프로젝트에 설치된 도구를 실행하는 일은 물은 뒤에만 한다', async t => {
  for (const answer of [false, true]) {
    const compiler = { path: 'node_modules/typescript/lib/tsc.js', hash: 'h1' }, tool = { ok: true, tool: 'TypeScript', checkedFiles: 3, diagnostics: [] };
    const view = page(t, answer);
    const code = createCodeController({
      $: view.$, node: view.doc.node, button: view.doc.button, statusText: (item, text) => { item.textContent = text; }, route: id => '/api/rooms/' + id,
      getRoom: () => ({ ...view.scope.room, nativeEditable: true, history: [] }), isRunning: () => false, isSending: () => false, countChanges,
      api: async (path, body) => { await view.api(path, body); return body?.probeProject ? { compiler } : path.endsWith('/diagnostics') ? tool : path.includes('git-workflow') ? { isGit: true, branch: 'feature/cart', files: [] } : { url: 'https://example.com/pr/1' }; },
    });
    code.bind();
    view.$('code-git-pr-title').value = '할인 계산 수정';
    view.$('code-git-pr-btn').click();
    await settle();
    assert.match(view.asked[0], /origin\)에 푸시하고 PR ‘할인 계산 수정’/u);
    assert.deepEqual(view.sent.splice(0), answer ? [['/api/rooms/r1/git-pr', { title: '할인 계산 수정', body: '' }]] : []);
    view.$('code-diag-btn').click();
    await settle();
    assert.match(view.asked[1], /node_modules\/typescript\/lib\/tsc\.js/u);
    assert.deepEqual(view.sent.map(([, body]) => body), [{ probeProject: true }, answer ? { projectCompiler: compiler, confirmed: true } : {}], '거절하면 문법만 확인한다');
  }
});

test('MCP는 연결하거나 등록하거나 지우기 전에 무엇을 실행하는지 보여 주고 물으며, 끄거나 빼는 일은 바로 한다', async t => {
  const servers = [
    { name: 'context7', key: 'k1', transport: 'stdio', command: '/bin/npx', args: ['-y', 'context7'], env: { TOKEN: '••••••••' }, enabled: true },
    { name: 'docs', key: 'k2', transport: 'http', url: 'https://docs.example/mcp', enabled: false },
    { name: 'blender', key: 'k3', transport: 'stdio', command: '/bin/blender', enabled: true, builtin: true, preview: true, fingerprint: 'f3' },
  ];
  const shared = { status: 'approved', hash: 'h1', projectHash: null, choiceHash: 'c1', selectedKeys: ['k3'], fingerprints: { k3: 'f3' }, servers: [{ name: 'team', transport: 'http', url: 'https://team.example/mcp' }] };
  const list = 'mcp-server-list', own = '/api/mcp/servers';
  const cases = [
    [list, '연결 확인', 'context7', /"\/bin\/npx" "-y" "context7"/u, own + '/context7/probe'],
    [list, '이 세션에서 사용', 'context7', /‘결제 오류’의 편집 작업에.*"\/bin\/npx" "-y" "context7"/su, '/api/rooms/r1/project-mcp'],
    [list, '이 세션에서 사용', '승인한 프로젝트 MCP', /team · https:\/\/team\.example\/mcp/u, '/api/rooms/r1/project-mcp'],
    [list, '3D 미리보기 열기', 'blender', /Blender 창에서 열까요/u, '/api/mcp/blender/preview'],
    [list, '켜기', 'docs', /https:\/\/docs\.example\/mcp/u, own + '/docs/toggle'],
    [list, '삭제', 'context7', /‘context7’ MCP를 삭제할까요\? 저장한 비밀 값도/u, own + '/context7/delete'],
    [list, '삭제', 'docs', /‘docs’ MCP를 삭제할까요\? 삭제하면/u, own + '/docs/delete'],
    ['mcp-presets-list', '바로 추가', '', /https:\/\/search\.example\/mcp/u, own],
    ['mcp-discover-list', '불러오기', '', /memo · "\/bin\/memo"/u, '/api/mcp/import'],
    [list, '선택 모두 해제', '', /선택을 모두 해제할까요/u, '/api/rooms/r1/project-mcp', { selectedKeys: ['gone'] }],
    [list, '끄기', 'context7', null, own + '/context7/toggle'],
    [list, '세션에서 해제', 'blender', null, '/api/rooms/r1/project-mcp'],
  ];
  for (const [box, text, row, question, path, choice] of cases) for (const answer of [false, true]) {
    const view = page(t, answer, {
      [own]: { servers, presets: [{ name: 'search', transport: 'http', url: 'https://search.example/mcp' }] }, '/api/rooms/r1/project-mcp': { ...shared, ...choice },
      '/api/mcp/discover': { servers: [{ name: 'memo', source: 'claude', transport: 'stdio', command: '/bin/memo', fingerprint: 'f9' }] },
    });
    const mcp = createMcpController(view.parts);
    await mcp.refreshMcp();
    if (box === 'mcp-discover-list') view.$('mcp-discover-btn').click();
    await settle();
    await view.press(box, text, row);
    assert.equal(view.asked.length, question ? 1 : 0, text + ' ' + row);
    if (question) assert.match(view.asked[0], question);
    assert.deepEqual(view.sent.map(([sentTo]) => sentTo), answer || !question ? [path] : [], text + ' ' + row + ' ' + answer);
  }
});

test('원격 접속은 켜는 물음마다 답해야 켜지고, 하나라도 거절하면 아무것도 보내지 않는다', async t => {
  const open = async (t, answers, state, set = () => {}) => {
    const view = page(t, true, { '/api/remote/status?roomId=r1': { devices: [], providers: { cloudflared: { installed: false }, tailscale: { installed: true } }, ...state } });
    globalThis.window.confirm = text => { view.asked.push(text); return answers[view.asked.length - 1] ?? false; };
    const dialog = view.doc.element('dialog');
    view.doc.body.append(dialog);
    dialog.append(view.$('remote-dialog'));
    const remote = createRemoteController({ ...view.parts, runDate: String, copyText() {} });
    await remote.refreshRemote();
    set(view);
    return view;
  };
  const toggles = view => view.doc.querySelectorAll('label').find(item => item.textContent.includes('자동으로 연결')).querySelector('input');
  const online = view => { view.$('remote-provider').value = 'cloudflared'; toggles(view).checked = true; };
  const asks = [/인터넷에 공개됩니다.*‘결제 오류’의 대화와 첨부 파일을 한 기기에 공유합니다/su, /앱을 재시작하거나 연결이 끊기면 인터넷에.*다시 열까요/u, /Homebrew로 cloudflared를 설치/u];
  for (let yes = 0; yes < asks.length; yes += 1) {
    const view = await open(t, Array(yes).fill(true), {}, online);
    view.$('remote-toggle-btn').click();
    await settle();
    assert.equal(view.asked.length, yes + 1);
    assert.match(view.asked[yes], asks[yes]);
    assert.deepEqual(view.sent, [], yes + 1 + '번째 물음을 거절');
  }
  const view = await open(t, [true, true, true], {}, online);
  view.$('remote-toggle-btn').click();
  await settle();
  const [path, body] = view.sent[0];
  assert.equal(path, '/api/remote/enable');
  assert.deepEqual([body.roomId, body.confirmed, body.publicConfirmed, Boolean(body.ask), body.autoRestore, body.installCloudflared], ['r1', true, true, false, true, true]);
  // 켜 둔 것을 거두는 일도 물은 뒤에 한다.
  const devices = [{ id: 'd1', name: '전화', lastSeen: 0 }];
  for (const [state, act, question, sentTo] of [
    [{ enabled: true, devices, pendingCodes: 1 }, view => view.doc.querySelectorAll('button').find(item => item.textContent === '미사용 코드 모두 폐기').click(), /사용하지 않은 모든 연결 코드를 폐기/u, '/api/remote/codes/revoke'],
    [{ devices, hasCloudflaredToken: true }, view => view.$('remote-cf-clear-token').click(), /Cloudflare 토큰을 삭제/u, '/api/remote/clear-token'],
    [{ enabled: true, devices }, view => view.$('remote-revoke-all').click(), /모든 원격 기기의 연결을 해제/u, '/api/remote/devices/revoke'],
  ]) for (const answer of [false, true]) {
    const view = await open(t, [answer], state);
    act(view);
    await settle();
    assert.equal(view.asked.length, 1);
    assert.match(view.asked[0], question);
    assert.deepEqual(view.sent.map(([to]) => to), answer ? [sentTo] : []);
  }
});

test('세션 메시지는 다른 세션을 실행하거나 자동으로 답하게 하거나 대화를 끝내기 전에 묻는다', async t => {
  const sessions = [{ id: 'r1', name: '결제 오류' }, { id: 'r2', name: '환불', status: 'done', fullAccess: true }];
  const posts = [{ id: 'p1', from: 'r1', kind: 'task', text: '환불을 고쳐 주세요', at: 0, files: [] }];
  const box = { id: 'r1', name: '결제 오류', sessions, canArm: true, suggestions: [], latestTree: '', threads: [{ id: 't1', rev: 3, state: 'waiting', turn: 'r2', parties: ['r1', 'r2'], posts }] };
  for (const [act, question, sent] of [
    [view => view.press('mail-actions', '수락하고 작업 실행'), /^환불 세션에서 실행할까요\?\n.*파일이 변경될 수 있습니다\. 이 세션은 전체 권한을 사용합니다\./su, ['/api/rooms/r2/mail', { action: 'run', id: 't1', rev: 3, mode: 'work' }]],
    [view => view.press('mail-head', '대화 끝내기'), /이 대화를 끝낼까요/u, ['/api/rooms/r1/mail', { action: 'close', id: 't1', rev: 3 }]],
    [view => { view.$('mail-from').value = 'r2'; view.$('mail-arm').click(); return settle(); }, /환불 에이전트의 다음 새 질문에 자동으로 답할까요\?.*사용량/u, ['/api/rooms/r1/mail', { action: 'arm', from: 'r2' }]],
  ]) for (const answer of [false, true]) {
    const view = page(t, answer, { '/api/rooms/r1/mail': box, '/api/rooms/r2/mail': box });
    view.$('session-mail').append(view.doc.element('div', { className: 'mail-grid' }));
    connectSessionMail({ ...view.parts, authUrl: String, openImage() {}, selectRoom() {}, getRooms: () => sessions, onFeed() {} });
    view.$('open-session-mail').click();
    await settle();
    view.$('mail-list').querySelector('button').click();
    await act(view);
    assert.equal(view.asked.length, 1);
    assert.match(view.asked[0], question);
    assert.deepEqual(view.sent, answer ? [sent] : []);
  }
});
