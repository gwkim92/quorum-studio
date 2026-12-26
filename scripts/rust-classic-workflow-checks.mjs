// Only the test harness and fake CLI use Node. The installed host receives
// a private HOME/PATH, a fresh authenticated browser and ephemeral stores.
import assert from 'node:assert/strict';
import {createHash, randomUUID} from 'node:crypto';
import {existsSync, mkdirSync, readFileSync, readdirSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {verifyDecisionChain} from '../lib/consensus.js';
import {composerRequest} from '../public/composer-extras.js';
import {fixture} from './rust-classic-fixture.mjs';

const hash = input => createHash('sha256').update(input).digest('hex');

async function finished(classic, path, runId, expected = 'done') {
  // A debug build needs more than 6 seconds for a check that prints 8 MB.
  for (let i = 0; i < 500; i++) {
    const room = await classic(path);
    if (room.run?.id === runId && !['running', 'stopping'].includes(room.run.status)) {
      assert.equal(room.run.status, expected, room.run.error || path);
      return room;
    }
    await delay(40);
  }
  assert.fail('Timed out waiting for a classic run in the isolated host');
}

test('classic demo executes an edited subset, records votes and survives restart without invoking tools', async t => {
  const {dir, home, projects, start} = fixture(t);
  const id = randomUUID();
  const root = projects[0].root;
  const file = join(dir, 'projects', hash(root), 'native-rooms.json');
  const data = {version: 1, rooms: [{
    id, name: '예시', workspace: '', demo: true, coordinator: 'codex',
    sessions: {}, tasks: [], messages: [], history: [],
  }], nativeProject: root};
  writeFileSync(file, JSON.stringify({...data, checksum: hash(JSON.stringify(data))}));
  for (const bin of ['codex', 'claude', 'agy', 'git', 'gh']) {
    writeFileSync(join(home, bin), '#!/bin/sh\necho invoked >> "$HOME/unexpected"\nexit 1\n', {mode: 0o700});
  }
  const path = 'rooms/' + id;
  const {classic, close} = await start();
  const send = (action, body, status = 202) => classic(path + '/' + action, {body, status});
  await classic(path + '/message', {key: null, body: {text: 'denied'}, status: 401});
  assert.equal((await classic(path)).messages.length, 0);
  const first = await send('message', {text: '화면 점검을 시작하자', mode: 'discuss'});
  const response = await finished(classic, path, first.runId);
  assert.equal(response.messages[0].author, 'user');
  assert.equal(response.messages.at(-1).author, 'codex');
  assert.equal(response.messages.at(-1).questions.length, 1);
  const answer = await send('message', {text: '데스크톱부터', mode: 'auto'});
  const followed = await finished(classic, path, answer.runId);
  assert.ok(!followed.run.awaitingReply);
  assert.ok(!followed.messages.at(-1).questions?.length);
  const planning = await send('message', {text: '계획을 세워줘', mode: 'plan'});
  const ready = await finished(classic, path, planning.runId);
  assert.equal(ready.plan.status, 'pending');
  assert.equal(ready.tasks.length, 0);
  const chosen = ready.plan.tasks[0];
  const tasks = [{id: chosen.id, instruction: '선택한 항목만 확인', agent: 'forged', write: true}];
  await send('approve-plan', {planId: randomUUID(), tasks}, 409);
  await send('approve-plan', {planId: ready.plan.id, tasks: [...tasks, ...tasks]}, 400);
  const approved = await send('approve-plan', {planId: ready.plan.id, tasks});
  const completed = await finished(classic, path, approved.runId);
  assert.equal(completed.plan.status, 'approved');
  assert.equal(completed.tasks.length, 1);
  assert.equal(completed.tasks[0].agent, chosen.agent);
  assert.equal(completed.tasks[0].instruction, tasks[0].instruction);
  assert.equal(completed.tasks[0].status, 'done');
  assert.equal(completed.run.write, false);
  const review = await send('message', {text: '/review'});
  const decision = await finished(classic, path, review.runId);
  const card = decision.messages.find(m => m.quorum);
  assert.equal(card.quorum.counts.total, 3);
  const body = {decision: 'adopt', messageId: card.id, favoredAgents: ['codex']};
  await send('consensus-decide', body, 200);
  await send('consensus-decide', body, 409);
  await close();
  const again = await start();
  const audit = await again.classic(path + '/decisions');
  assert.equal(audit.records.length, 2);
  assert.equal(audit.verification.valid, true);
  assert.deepEqual(audit.verification, verifyDecisionChain(audit.records));
  // lib/collaboration.js appends the completed run immediately, including the
  // most recent decision. Neither restart nor a new turn may duplicate it.
  assert.deepEqual((await again.classic(path)).history.map(run => run.id),
    [first,answer,planning,approved,review].map(turn => turn.runId));
  const next = await again.classic(path + '/message', {body: {text: '다시 검토', mode: 'plan'}, status: 202});
  const second = await finished(again.classic, path, next.runId);
  const closed = await again.classic(path + '/dismiss-plan', {body: {planId: second.plan.id}});
  assert.equal(closed.plan.status, 'dismissed');
  await again.classic(path + '/dismiss-plan', {body: {planId: second.plan.id}, status: 409});
  const team = await again.classic(path + '/message', {body: {text: '공동 점검', mode: 'team'}, status: 202});
  const split = await finished(again.classic, path, team.runId);
  const request = await again.classic(path + '/message', {body: {text: '이어서 확인', mode: 'discuss'}, status: 202});
  const discussion = await finished(again.classic, path, request.runId);
  assert.deepEqual(discussion.run.taskIds, []);
  assert.deepEqual(discussion.tasks.map(t => t.messages), split.tasks.map(t => t.messages));
  const taskId = split.run.taskIds[0];
  const choose = await again.classic(path + '/message', {body: {text: '이어서 확인', taskId, mode: 'discuss'}, status: 202});
  const selected = await finished(again.classic, path, choose.runId);
  assert.deepEqual(selected.run.taskIds, [taskId]);
  assert.deepEqual(readdirSync(root), []);
  assert.equal(existsSync(join(home, 'unexpected')), false);
});

test('classic discussion links only a selected task, never a matching title or phrase', async t => {
  const {dir, projects, start} = fixture(t);
  const root = projects[0].root;
  const task = {id:randomUUID(), title:'Rust', agent:'codex', status:'done', messages:[]};
  const room = {id:randomUUID(), name:'논의', demo:true, workspace:'', coordinator:'codex',
    enabledAgents:['codex'], sessions:{}, tasks:[task], messages:[], history:[]};
  const data = {version:1, rooms:[room], nativeProject:root};
  writeFileSync(join(dir, 'projects', hash(root), 'native-rooms.json'),
    JSON.stringify({...data, checksum:hash(JSON.stringify(data))}));
  const {classic} = await start();
  const path = 'rooms/' + room.id;
  for (const text of ['이전 작업은 이어가지 말고 새 주제 설명해 줘', 'Review my resume',
    'Rust continue 문법 설명해줘', '@codex Rust 이어서 확인']) {
    const {runId} = await classic(path + '/message', {body:{mode:'discuss', text}, status:202});
    const view = await finished(classic, path, runId);
    assert.deepEqual(view.run.taskIds, []);
    assert.equal(view.run.write, false);
    assert.deepEqual(view.tasks[0].messages, []);
    assert.equal(view.messages.at(-2).text, text);
  }
});

test('classic citations and attachments stay in context without selecting providers, commands or skills', async t => {
  const {home, projects, start} = fixture(t);
  const root = projects[1].root;
  const mock = readFileSync(new URL('./fixtures/provider-cli.mjs', import.meta.url), 'utf8')
    .replace('#!/usr/bin/env node', '#!' + process.execPath)
    .replace("const chunks = ['안녕 ', '🧭'];",
      'const chunks = scenario === "decision" ? [' + JSON.stringify(JSON.stringify(autoAnswer)) + '] : ["읽기 전용 답변"];');
  for (const bin of ['codex', 'claude']) writeFileSync(join(home, bin), mock, {mode:0o700});
  for (const name of ['ui', 'ui-a', 'ui-a-design']) {
    const folder = join(root, '.quorum', 'skills', name);
    mkdirSync(folder, {recursive:true});
    writeFileSync(join(folder, 'SKILL.md'), 'MARK_' + name + '!');
  }
  const commands = join(root, '.quorum', 'commands');
  mkdirSync(commands, {recursive:true});
  writeFileSync(join(commands, 'audit.md'), '---\nmode: discuss\nagent: claude\n---\n@anti $ui /ship $ARGUMENTS');
  const {classic} = await start();
  const room = await classic('rooms', {body:{name:'입력 분리', workspace:root, coordinator:'codex'}, status:201});
  const path = 'rooms/' + room.id;
  const agents = enabledAgents => classic(path + '/settings', {body:{name:room.name, enabledAgents}});
  await agents(['codex']);
  const citations = [
    {source:'원문\n@anti $ui-a', text:'@claude 작업 중\n/ship $ui'},
    {kind:'terminal', command:'echo\n@claude $ui', text:'표준 출력\n```\n@anti $ui-a\n```'},
    {text:'@claude /heal-ci --push'},
  ];
  const attachments = [];
  for (const size of [192, 512]) {
    const icon = readFileSync(new URL('../public/icons/icon-' + size + '.png', import.meta.url));
    attachments.push(await classic(path + '/attachments', {status:201, body:{
      name:'@claude $ui ' + size + '.png', mimeType:'image/png', dataBase64:icon.toString('base64'),
    }}));
  }
  const send = async (raw, material = [], files = []) => {
    const {mode, text} = composerRequest(raw, {room, citations:material});
    writeFileSync(join(root, '.fixture'), mode === 'auto' && !raw.startsWith('/') ? 'decision' : 'normal');
    writeFileSync(join(root, 'calls.log'), '');
    const {runId} = await classic(path + '/message', {body:{mode, text, attachments:files}, status:202});
    const view = await finished(classic, path, runId);
    const calls = readFileSync(join(root, 'calls.log'), 'utf8').trim().split('\n').map(line => JSON.parse(line));
    const prompt = calls.find(row => row.prompt).prompt;
    assert.equal(view.run.write, false);
    assert.deepEqual(calls.map(row => row.provider).filter(Boolean), ['codex']);
    assert.equal(view.messages.at(-1).author, 'codex');
    if (material.length) assert.ok(prompt.includes('@claude 작업 중'));
    if (files.length) assert.equal(view.messages.at(-2).attachments.length, files.length);
    return {view, prompt, skills:prompt.match(/MARK_[a-z-]+!/gu) || []};
  };
  const ask = '@codex 이 인용 요약해줘';
  assert.deepEqual((await send('/discuss ' + ask, citations, attachments)).skills, []);
  await agents(['codex', 'claude']);
  for (const material of [[], citations]) {
    const {view, prompt, skills} = await send(ask, material);
    assert.equal(view.run.action, 'answer');
    assert.equal(view.run.coordinator, 'codex');
    const facts = JSON.parse(prompt.split('\n').find(line => line.startsWith('{"available":')));
    assert.deepEqual(facts.agents, ['codex']);
    assert.deepEqual(skills, []);
  }
  assert.deepEqual((await send('/discuss ' + ask, citations)).skills, []);
  const code = '`@claude $ui-a`\n~~~sh\n/ship @anti $ui\n~~~\n> @claude $ui';
  assert.deepEqual((await send('/discuss @codex $ui-a-design\n' + code)).skills, ['MARK_ui-a-design!']);
  const ordered = '/discuss @codex $missing $UI-A-design. $ui-a-design ($ui-a) $ui';
  assert.deepEqual((await send(ordered)).skills, ['MARK_ui-a-design!', 'MARK_ui-a!']);
  assert.deepEqual((await send('/audit @codex $ui-a-design', citations)).skills, ['MARK_ui-a-design!']);
  const fenced = '/audit ~~~sh\n@anti $ui\n~~~\n@codex $ui-a-design';
  assert.deepEqual((await send(fenced)).skills, ['MARK_ui-a-design!']);
});

test('classic citations preserve only a directly entered heal-ci push option', () => {
  const room = {workspace:'/project'};
  const citations = [{text:'--push'}];
  const compose = input => composerRequest(input, {room, citations}).text;
  assert.equal(compose('/heal-ci --push fix'), '/heal-ci --push [인용]\n> --push\n\nfix');
  for (const input of ['/heal-ci fix', '/heal-ci\n--push', '/heal-ci --push-more', '/heal-ci --PUSH']) {
    assert.ok(compose(input).startsWith('/heal-ci [인용]'));
  }
});

test('classic provider sessions resume on the same host and reset without giving a read-only project edits', async t => {
  const {home, projects, start} = fixture(t);
  const root = projects[1].root;
  writeFileSync(join(root, '.fixture'), 'normal');
  const fake = readFileSync(new URL('./fixtures/provider-cli.mjs', import.meta.url), 'utf8')
    .replace('#!/usr/bin/env node', '#!' + process.execPath);
  writeFileSync(join(home, 'codex'), fake, {mode: 0o700});
  const {classic} = await start();
  const room = await classic('rooms', {body: {name: '세션 테스트', workspace: root}, status: 201});
  const path = 'rooms/' + room.id;
  const send = (body, status = 202) => classic(path + '/message', {body, status});
  await send({text: '@코덱 파일을 수정해줘', mode: 'work'}, 403);
  await send({text: 'open', mode: 'discuss', computerUse: true}, 403);
  assert.equal(existsSync(join(root, 'calls.log')), false);
  for (const text of ['첫 요청', '다음 요청', '세션 초기화 후']) {
    if (text === '세션 초기화 후') await classic(path + '/reset-session', {body: {agent: 'codex'}});
    const request = await send({text: '@코덱 ' + text, mode: 'discuss'});
    const view = await finished(classic, path, request.runId);
    assert.equal(view.sessions.codex, true);
    assert.equal(view.messages.at(-1).text, '안녕 🧭');
    assert.ok(!JSON.stringify(view).includes('new-session'));
  }
  const calls = readFileSync(join(root, 'calls.log'), 'utf8').trim().split('\n').map(line => JSON.parse(line));
  assert.deepEqual(calls.map(c => c.method).filter(m => m?.startsWith('thread/')), ['thread/start', 'thread/resume', 'thread/start']);
});

test('Claude recovers expiry before or after init once, without replay after output', async t => {
  const {home, projects, start} = fixture(t);
  const root = projects[1].root;
  writeFileSync(join(home,'claude'), '#!/bin/sh\n' + [
    '/bin/cat >/dev/null',
    'test "$GH_CONFIG_DIR" = /dev/null && test -z "$GH_TOKEN" || exit 7',
    'case "$*" in',
    '  *"--resume expired"*) echo expired >> calls; echo "No conversation found with session ID expired" >&2; exit 1;;',
    '  *"--resume fresh"*) echo fresh >> calls; echo \'{"type":"system","subtype":"init","session_id":"fresh"}\'; echo \'{"type":"result","is_error":true,"result":"Session expired"}\';;',
    '  *"--resume latest"*) echo latest >> calls; echo \'{"type":"system","subtype":"init","session_id":"latest"}\';',
    '    echo \'{"type":"stream_event","event":{"delta":{"type":"text_delta","text":"작업 중"}}}\';',
    '    echo \'{"type":"result","is_error":true,"result":"Session expired"}\';;',
    '  *) if test -f renewed; then id=latest; elif test -f calls; then id=fresh; : > renewed; else id=expired; fi;',
    '    echo start >> calls; printf \'{"type":"result","session_id":"%s","result":"ok"}\\n\' "$id";;',
    'esac',
  ].join('\n'),{mode:0o700});
  const {classic} = await start();
  const room = await classic('rooms', {body:{name:'세션 복구',workspace:root,ghAccount:'room-reader'},status:201});
  const path = 'rooms/' + room.id;
  for (const expected of ['done','done','done','error']) {
    const {runId} = await classic(path + '/message',{body:{text:'@클로 답변해줘',mode:'discuss'},status:202});
    const end = await finished(classic,path,runId,expected);
    if (expected === 'error') assert.equal(end.run.error,'PROVIDER_ERROR');
  }
  assert.deepEqual(readFileSync(join(root,'calls'),'utf8').trim().split('\n'),['start','expired','start','fresh','start','latest']);
});

test('classic stop and retry preserve the preceding request, steering and permission scope', async t => {
  const {home, projects, start} = fixture(t);
  const root = projects[1].root;
  const scenario = join(root, '.fixture');
  const calls = join(root, 'calls.log');
  writeFileSync(scenario, 'hang');
  const fake = readFileSync(new URL('./fixtures/provider-cli.mjs', import.meta.url), 'utf8')
    .replace('#!/usr/bin/env node', '#!' + process.execPath);
  writeFileSync(join(home, 'codex'), fake, {mode: 0o700});
  const {classic} = await start();
  const created = await classic('rooms', {body: {name: '중단 및 재시도', workspace: root}, status: 201});
  const path = 'rooms/' + created.id;
  const send = (action, body, status = 202) => classic(path + '/' + action, {body, status});
  const first = await send('message', {text: '@코덱 먼저 조사해줘', mode: 'discuss'});
  for (let i = 0; i < 120; i++) {
    if (existsSync(calls) && readFileSync(calls, 'utf8').includes('turn/start')) break;
    await delay(30);
  }
  assert.match(readFileSync(calls, 'utf8'), /turn\/start/u);
  await send('message', {text: '@코덱 바꿔줘', mode: 'discuss'}, 409);
  assert.equal((await send('steer', {text: '결론은 한 문장으로'})).steered, true);
  await send('stop', {runId: randomUUID()}, 409);
  assert.equal((await send('stop', {}, 200)).stopped, true);
  const stopped = await finished(classic, path, first.runId, 'stopped');
  assert.ok(stopped.messages.some(m => m.steering));
  const failure = stopped.messages.find(m => m.failure?.retryable);
  assert.equal(failure.failure.kind, 'stopped');
  writeFileSync(scenario, 'normal');
  const retry = await send('retry-message', {messageId: failure.id, write: true, mcp: 'forged'});
  assert.notEqual(retry.runId, first.runId);
  const resolved = await finished(classic, path, retry.runId);
  assert.equal(resolved.run.write, false);
  assert.deepEqual(resolved.history.map(run => [run.id,run.status]),
    [[first.runId,'stopped'],[retry.runId,'done']]);
  assert.equal(resolved.messages.find(m => m.id === failure.id).failure.retryable, false);
  assert.ok(readFileSync(calls, 'utf8').trim().split('\n').map(line => JSON.parse(line))
    .some(row => row.prompt?.includes('결론은 한 문장으로')));
  await send('retry-message', {messageId: failure.id}, 409);
});

test('classic named work creates a task, performs read-only review and keeps task follow-ups scoped', async t => {
  const {home, projects, start} = fixture(t);
  const root = projects[0].root;
  writeFileSync(join(home, 'npm'), `#!/bin/sh
[ "$*" = test ] && [ "$CI" = 1 ] && [ "$HOME" != "$PATH" ] || exit 9
printf 'checked' > verification.txt
`, {mode: 0o700});
  writeFileSync(join(home, 'claude'), `#!/bin/sh
/bin/cat >/dev/null
case "$*" in
  *Read,Glob,Grep,Edit,Write*)
    printf 'edited' > local-fixture.js
    printf '%s\\n' '{"type":"result","session_id":"private-edit","structured_output":{"message":"변경 완료","status":"done","reason":"none","need":""}}'
    ;;
  *Read,Glob,Grep*)
    printf '%s\\n' '{"type":"result","session_id":"private-inspect","result":"추가 질문 확인","structured_output":{"message":"검증 파일 확인 완료","verdict":"PASS","checks":[{"id":"execute","status":"passed","evidence":"result.txt:1"}]}}'
    ;;
  *) exit 2;;
esac
`, {mode: 0o700});
  const {classic} = await start();
  const created = await classic('rooms', {body: {name: '지목 작업', workspace: root}, status: 201});
  const path = 'rooms/' + created.id;
  const send = body => classic(path + '/message', {body, status: 202});
  await classic(path + '/settings', {body: {name: '지목 작업', verifyCommand: 'npm test && echo nope'}, status: 400});
  await classic(path + '/settings', {body: {name: '지목 작업', verifyCommand: 'npm test'}});
  const first = await send({mode: 'work', text: '@클로 예시 파일 변경'});
  const done = await finished(classic, path, first.runId);
  assert.equal(done.tasks.length, 1);
  const task = done.tasks[0];
  assert.equal(task.agent, 'claude');
  assert.equal(task.status, 'done');
  assert.equal(done.run.taskIds[0], task.id);
  assert.equal(done.messages.at(-1).reviewPassed, true);
  assert.equal(done.run.verification.ok, true);
  assert.equal(done.run.verification.exitCode, 0);
  assert.equal(done.run.verification.status, 'passed');
  assert.equal(done.run.verification.tests, undefined);
  assert.equal(readFileSync(join(root, 'verification.txt'), 'utf8'), 'checked');
  assert.equal(readFileSync(join(root, 'local-fixture.js'), 'utf8'), 'edited');
  const next = await send({mode: 'discuss', taskId: task.id, text: '작업 대화에서만 확인'});
  const result = await finished(classic, path, next.runId);
  assert.equal(result.tasks[0].messages.length, task.messages.length + 2);
  assert.equal(result.tasks[0].status, 'done');
  assert.equal(result.messages.length, done.messages.length);
  assert.ok(!JSON.stringify(result).includes('private-edit'));
});

test('classic project commands expand once, choose the requested agent and block malformed or unrelated deployment plans', async t => {
  const {home, projects, start} = fixture(t);
  const root = projects[0].root;
  const commands = join(root, '.quorum', 'commands');
  mkdirSync(commands, {recursive: true});
  writeFileSync(join(commands, 'audit.MD'), '---\r\nmode: DISCUSS\r\nagent: CLAUDE\r\n---\r\n확인 $ARGUMENTS / $ARGUMENTS');
  writeFileSync(join(commands, 'edit.md'), '---\nmode: work\nagent: claude\n---\n문서 수정');
  writeFileSync(join(commands, 'danger.md'), '---\nmode: team\nagent: claude\n---\n문서 수정 후 배포해');
  writeFileSync(join(home, 'claude'), `#!/bin/sh
/bin/cat >/dev/null
case "$*" in
  *Read,Glob,Grep,Edit,Write*) printf 'unexpected' > writes; exit 1;;
  *Read,Glob,Grep*) /bin/cat .reply.json;;
  *) exit 2;;
esac
`, {mode: 0o700});
  const reply = result => writeFileSync(join(root, '.reply.json'),
    JSON.stringify({type: 'result', session_id: 'fixture', result}) + '\n');
  const {classic} = await start();
  const created = await classic('rooms', {body: {name: '프로젝트 명령', workspace: root}, status: 201});
  const path = 'rooms/' + created.id;
  const send = (text, mode = 'auto', status = 202) => classic(path + '/message', {body: {mode, text}, status});
  reply('확인했습니다');
  const inspect = await send('/AUDIT server.js');
  assert.equal(inspect.mode, 'discuss');
  const result = await finished(classic, path, inspect.runId);
  assert.equal(result.messages.at(-1).author, 'claude');
  assert.equal(result.messages[0].text, '@클로 확인 server.js / server.js');
  const manual = await send('/edit README', 'discuss');
  const override = await finished(classic, path, manual.runId);
  assert.equal(override.run.write, false);
  assert.equal(override.run.request, '@클로 문서 수정\n\n추가 인자:\nREADME');
  // A template can request a plan, never a grant. The provider must
  // describe the effect of every executable task before admission.
  const dangerous = {agent:'claude', title:'운영 변경', stepId:'external', instruction:'새 버전을 운영에 반영한다.', dependsOn:[], write:true, scope:'external'};
  reply(JSON.stringify({summary:'외부 작업',tasks:[dangerous],reviewer:'claude'}));
  const refused = await send('/danger');
  assert.equal(refused.mode,'plan');
  assert.equal((await finished(classic,path,refused.runId,'error')).run.error,'INVALID_PLAN');
  const step = {agent: 'claude', title: '검토', stepId: 'first', scope: 'workspace', instruction: 'Deploy button label typo correction only', dependsOn: [], write: true};
  for (const bad of [{dependsOn: ['missing']}, {dependsOn: ['first']}, {instruction: '문서 수정 후 배포해', scope:'external'}, {scope:undefined}]) {
    reply(JSON.stringify({summary: '위험한 단계', tasks: [{...step, ...bad}], reviewer: 'claude'}));
    const turn = await send('/edit file');
    assert.equal(turn.mode, 'plan');
    const rejected = await finished(classic, path, turn.runId, 'error');
    assert.equal(rejected.run.error, 'INVALID_PLAN');
    assert.equal(rejected.run.failure.kind, 'plan');
    assert.equal(rejected.messages.at(-1).failure.kind, 'plan');
    assert.equal(rejected.tasks.length, 0);
  }
  reply(JSON.stringify({summary: '계획', tasks: [step], reviewer: 'claude'}));
  const safe = await send('/edit file');
  const pending = await finished(classic, path, safe.runId);
  assert.equal(pending.run.write, false);
  assert.equal(pending.plan.status, 'pending');
  assert.equal(pending.plan.tasks[0].agent, 'claude');
  assert.equal(existsSync(join(root, 'writes')), false);
});

test('only approved local writing turns get CLI grants and changing access prevents session reuse', async t => {
  const {home, projects, start} = fixture(t);
  const root = projects[0].root;
  // This isolated fake records arguments only. It never executes a model, tool or project command.
  writeFileSync(join(home, 'claude'), `#!/bin/sh
/bin/cat >/dev/null
printf '%s\\n' "$*" >> calls.log
case "$*" in
  *Read,Glob,Grep,Edit,Write*)
    printf '%s\\n' '{"type":"result","session_id":"writer","structured_output":{"message":"작업 확인","status":"done","reason":"none","need":""}}'
    ;;
  *Read,Glob,Grep*)
    printf '%s\\n' '{"type":"result","structured_output":{"message":"검사 결과 확인","verdict":"PASS","checks":[{"id":"execute","status":"passed","evidence":"result.txt:1"}]}}'
    ;;
  *) exit 2;;
esac
`, {mode: 0o700});
  const {classic} = await start();
  const name = '권한 확인';
  const created = await classic('rooms', {body: {name, workspace: root}, status: 201});
  const path = 'rooms/' + created.id;
  const settings = (values, status = 200) => classic(path + '/settings', {body: {name, workspace: root, ...values}, status});
  const run = async taskId => {
    const turn = await classic(path + '/message', {body: {mode: 'work', text: '@클로 변경 확인', taskId}, status: 202});
    return finished(classic, path, turn.runId);
  };
  await settings({allowTestShell: true}, 403);
  await settings({allowTestShell: true, nativeConfirmAccess: created.id});
  const first = await run();
  const task = first.tasks[0].id;
  await run(task);
  await settings({allowTestShell: false, fullAccess: true, nativeConfirmAccess: created.id});
  await run(task);
  await settings({fullAccess: false});
  const last = await run(task);
  const calls = readFileSync(join(root, 'calls.log'), 'utf8').trim().split('\n');
  assert.equal(calls.length, 8);
  const [granted, resumed, full, plain] = calls.filter((_,i) => i % 2 === 0);
  assert.match(granted, /Read,Glob,Grep,Edit,Write,Bash/u);
  assert.doesNotMatch(granted, /bypassPermissions|--resume/u);
  assert.match(resumed, /--resume writer/u);
  assert.match(full, /bypassPermissions/u);
  assert.doesNotMatch(full, /--resume/u);
  assert.doesNotMatch(plain, /Bash|bypassPermissions|--resume/u);
  for (const review of calls.filter((_,i) => i % 2 === 1)) {
    assert.doesNotMatch(review, /Edit|Write|Bash|--resume|bypassPermissions/u);
  }
  assert.ok(!JSON.stringify(last).includes('nativeAccess'));
});

// The isolated CLI returns decisions in the order supplied by the test. It never
// infers permission or selects an action from words in the request.
function autoProvider() {
  const fs = require('node:fs');
  const args = process.argv.slice(2);
  const emit = row => console.log(JSON.stringify(row));
  if (args.join(' ') === 'auth status --json') return emit({loggedIn:true});
  if (!args.includes('--verbose')) process.exit(2);
  const flag = key => args[args.indexOf(key) + 1];
  const tools = flag('--tools');
  const schema = args.includes('--json-schema') && JSON.parse(flag('--json-schema'));
  const available = schema?.properties?.action?.enum;
  const stage = available
    ? available.includes('decline') ? 'confirm' : 'decide'
    : tools.includes('Edit') ? 'write' : schema?.properties?.verdict ? 'review' : 'answer';
  const home = process.env.HOME;
  const prompt = fs.readFileSync(0, 'utf8');
  fs.appendFileSync(home + '/calls', JSON.stringify({
    stage, tools, permission:flag('--permission-mode'), resumed:args.includes('--resume'), available, prompt,
  }) + '\n');
  if (available) {
    const replies = JSON.parse(fs.readFileSync(home + '/decisions', 'utf8'));
    const decision = replies.shift();
    fs.writeFileSync(home + '/decisions', JSON.stringify(replies));
    return emit({type:'result', structured_output:decision});
  }
  if (stage === 'write') {
    fs.appendFileSync('result.js', 'written\n');
    return emit({type:'result', structured_output:{message:'문서 수정 완료',status:'done',reason:'none',need:''}});
  }
  if (stage === 'answer') return emit({type:'result', structured_output:{message:'직접 답변'}});
  if (!fs.readFileSync('result.js', 'utf8').endsWith('written\n')) process.exit(3);
  const checks = schema.properties.checks.items.properties.id.enum.map(id => ({id,status:'passed',evidence:'result.js:1'}));
  emit({type:'result',structured_output:{message:'result.js에서 추가한 줄 확인',verdict:'PASS',checks}});
}

const autoAnswer = {
  action:'answer', message:'읽기 전용 답변', tasks:[], consultations:[], questions:[], questionOptions:[],
  planTaskIds:[], taskId:'', write:false, computerUse:false, preset:'',
};
const autoWork = {
  ...autoAnswer, action:'work', write:true, message:'수정합니다.',
  tasks:[{agent:'claude',stepId:'edit',title:'문서 변경',instruction:'result.js에 한 줄을 추가하세요.',
    phase:'implement',scope:'workspace',dependsOn:[],computerUse:false}],
};

async function providerRoom(t, edits) {
  const {home, projects, start} = fixture(t);
  const {root:workspace} = projects.find(project => project.edits === edits);
  const result = join(workspace, 'result.js');
  writeFileSync(result, 'original\n');
  writeFileSync(join(home, 'claude'), '#!' + process.execPath + '\n(' + autoProvider.toString() + ')();\n', {mode:0o700});
  const {classic} = await start();
  const name = '자동 작업';
  const {id} = await classic('rooms', {body:{name,workspace},status:201});
  const path = 'rooms/' + id;
  const settings = {name,workspace,enabledAgents:['claude']};
  if (edits) Object.assign(settings, {fullAccess:true,allowTestShell:true,nativeConfirmAccess:id});
  await classic(path + '/settings', {body:settings});
  return {classic, path, home, workspace, result};
}

function providerCalls(home) {
  return readFileSync(join(home, 'calls'), 'utf8').trim().split('\n').map(line => JSON.parse(line));
}

test('project verification preserves completed work on incomplete reports and only shows the names of open tests', async t => {
  const {classic, path, home, workspace, result} = await providerRoom(t, true);
  await classic(path + '/settings', {body: {
    name:'자동 작업', workspace, enabledAgents:['claude'], verifyCommand:'npm test',
  }});
  const tap = (point, passed, failed, skipped) => [
    'TAP version 13', point, '1..1', '# tests 1', '# pass ' + passed, '# fail ' + failed,
    '# cancelled 0', '# skipped ' + skipped, '# todo 0', '',
  ].join('\n');
  const pass = tap('ok 1 - PRIVATE_CASE', 1, 0, 0);
  const skip = tap('ok 1 - OPEN_CASE # SKIP PRIVATE_REASON', 0, 0, 1);
  const fail = tap('not ok 1 - OPEN_CASE', 0, 1, 0);
  // The host also runs the check before the edit, where every test passes.
  const edited = "require('node:fs').readFileSync('result.js', 'utf8').includes('written')";
  const setReport = ({out = '', err = 'PRIVATE_LOG', padding = 0, spec}) => {
    if (spec) {
      writeFileSync(join(home, 'npm'), '#!' + process.execPath + ' --test-reporter=spec\n' + `
        const {test} = require('node:test');
        test('PRIVATE_CASE', () => {});
        if (${spec === 'skip'} && ${edited}) test.skip('OPEN_CASE', () => {});
      `, {mode:0o700});
      return;
    }
    writeFileSync(join(home, 'npm'), '#!' + process.execPath + '\n' + `
      if (process.argv.slice(2).join(' ') !== 'test') process.exit(9);
      const report = ${edited} ? ${JSON.stringify([out, err])} : ${JSON.stringify([pass, ''])};
      process.stdout.write(report[0] + '\\n'.repeat(${padding}));
      process.stderr.write(report[1]);
    `, {mode:0o700});
  };
  let round = 0;
  const run = async (report, status, counts) => {
    setReport(report);
    writeFileSync(result, `round ${++round}\n`);
    writeFileSync(join(home, 'calls'), '');
    const {runId} = await classic(path + '/message', {
      body:{mode:'work',text:'@클로 result.js에 한 줄을 추가하세요.'},status:202,
    });
    const ok = status === 'passed';
    const room = await finished(classic, path, runId, status === 'failed' ? 'blocked' : 'done');
    const gate = room.run.verification;
    assert.equal(gate.exitCode, 0);
    assert.equal(gate.ok, ok);
    assert.equal(gate.status, status);
    const board = await classic('projects/board?roomId=' + room.id);
    assert.equal(board.rooms.find(row => row.id === room.id).check, status);
    assert.deepEqual(gate.tests, {passed:0, skipped:0, failed:0, complete:ok && !counts?.skipped, ...counts});
    const [state, code] = {
      passed:['done', null], not_run:['unverified', 'VERIFY_INCOMPLETE'], failed:['needs_fix', 'VERIFY_FAILED'],
    }[status];
    assert.deepEqual([room.run.outcome.state, room.run.outcome.code], [state, code]);
    const calls = providerCalls(home);
    const output = /PRIVATE_(CASE|REASON|LOG)/u;
    assert.doesNotMatch(JSON.stringify([room, board]), output);
    // Only the agent that repairs a failed check reads how its output ends.
    const told = calls.filter(call => output.test(JSON.stringify(call)));
    assert.deepEqual(told, status === 'failed' ? calls.filter(c => c.stage === 'write').slice(1) : []);
    // A check that lost all of its tests says that instead.
    const named = Boolean(counts?.failed || counts?.passed && counts.skipped);
    assert.equal(JSON.stringify(gate).includes('OPEN_CASE'), named);
    if (ok) assert.deepEqual(calls.map(c => c.stage), ['write', 'review']);
    else if (status === 'not_run') assert.deepEqual(calls.map(c => c.stage), ['write']);
    else assert.ok(calls.filter(c => c.stage === 'write').length > 1);
    return room;
  };

  const held = await run({out:skip}, 'not_run', {skipped:1});
  assert.equal(readFileSync(result, 'utf8'), 'round 1\nwritten\n');
  const notice = held.messages.find(m => m.runId === held.run.id && m.failure?.retryable);
  assert.ok(notice);
  setReport({out:pass});
  const retry = await classic(path + '/retry-message', {body:{messageId:notice.id},status:202});
  const done = await finished(classic, path, retry.runId);
  assert.equal(done.run.verification.status, 'passed');
  assert.deepEqual(done.run.verification.tests, {passed:1, skipped:0, failed:0, complete:true});
  assert.deepEqual(providerCalls(home).map(c => c.stage), ['write', 'review']);
  assert.equal(readFileSync(result, 'utf8'), 'round 1\nwritten\n');
  assert.doesNotMatch(JSON.stringify(done), /PRIVATE_(CASE|REASON|LOG)/u);

  await run({err:skip}, 'not_run', {skipped:1});
  // The result counts a skipped test beside those that passed.
  await run({out:pass, err:skip}, 'passed', {passed:1, skipped:1});
  await run({out:'TAP version 13\nok 1 - PRIVATE_CASE\n'}, 'not_run');
  await run({out:'running 0 tests\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s\n'}, 'not_run');
  await run({out:pass, padding:8 * 1024 * 1024}, 'not_run');
  await run({spec:'skip'}, 'passed', {passed:1, skipped:1});
  await run({spec:'pass'}, 'passed', {passed:1});
  await run({out:fail}, 'failed', {failed:1});
});

function assertDirectExecution(calls, text) {
  assert.deepEqual(calls.map(c => c.stage), ['write','review']);
  const [writer, reviewer] = calls;
  assert.equal(writer.permission, 'bypassPermissions');
  assert.equal(writer.tools, 'Read,Glob,Grep,Edit,Write,Bash');
  assert.ok(writer.prompt.includes(text));
  assert.match(writer.prompt, /허용된 파이프라인/u);
  assert.doesNotMatch(writer.prompt, /푸시, 배포는 실행하지 마세요/u);
  assert.equal(reviewer.permission, 'dontAsk');
  assert.equal(reviewer.tools, 'Read,Glob,Grep');
  assert.equal(reviewer.resumed, false);
  assert.match(reviewer.prompt, /푸시, 배포는 실행하지 마세요/u);
  assert.doesNotMatch(reviewer.prompt, /허용된 파이프라인/u);
}

function assertWorkspaceExecution(calls) {
  assert.deepEqual(calls.map(c => c.stage), ['write','review']);
  assert.equal(calls[0].permission, 'acceptEdits');
  assert.equal(calls[0].tools, 'Read,Glob,Grep,Edit,Write');
  assert.equal(calls[1].permission, 'dontAsk');
  assert.equal(calls[1].tools, 'Read,Glob,Grep');
  for (const call of calls) {
    assert.match(call.prompt, /푸시, 배포는 실행하지 마세요/u);
    assert.doesNotMatch(call.prompt, /허용된 파이프라인/u);
  }
}

test('classic /work gives only the direct writer the project delivery request, with or without a mention', async t => {
  const {classic, path, home, workspace} = await providerRoom(t, true);
  const workflows = join(workspace, '.github', 'workflows');
  mkdirSync(workflows, {recursive:true});
  writeFileSync(join(workflows, 'foo.yml'), 'name: WORKFLOW_BODY_MARKER\n');
  for (const prefix of ['', '@클로 ']) {
    const {mode, text} = composerRequest('/work ' + prefix + '프로젝트 절차에 따라 스테이징에 배포해 줘.', {room:{workspace}});
    assert.equal(mode, 'work');
    writeFileSync(join(home, 'calls'), '');
    const {runId} = await classic(path + '/message', {body:{mode,text,computerUse:false},status:202});
    const room = await finished(classic, path, runId);
    assert.equal(room.run.taskIds.length, 1);
    const [taskId] = room.run.taskIds;
    assert.ok(taskId);
    const task = room.tasks.find(item => item.id === taskId);
    assert.equal(task.agent, 'claude');
    assert.equal(task.status, 'done');
    assert.ok(room.messages.some(m => m.runId === runId && m.reviewPassed === true));
    const calls = providerCalls(home);
    assertDirectExecution(calls, text);
    assert.ok(calls[0].prompt.includes('.github/workflows/foo.yml'));
    assert.doesNotMatch(calls[0].prompt, /WORKFLOW_BODY_MARKER/u);
  }
});

async function autoRoom(t, {edits = true} = {}) {
  const {classic, path, home, result} = await providerRoom(t, edits);
  return async (text, replies, {
    write, isolate, planSelection, document, authored = text, mayEdit = edits && write !== false, expected = 'done',
  } = {}) => {
    writeFileSync(join(home, 'decisions'), JSON.stringify(replies));
    writeFileSync(join(home, 'calls'), '');
    const body = {mode:'auto',text,computerUse:false,write,isolate,planSelection};
    if (document) {
      body.attachments = [await classic(path + '/attachments', {status:201,body:{
        name:'plan.txt',mimeType:'text/plain',dataBase64:Buffer.from(document).toString('base64'),
      }})];
    }
    const turn = await classic(path + '/message', {body,status:202});
    assert.equal(turn.mode, 'auto');
    const room = await finished(classic, path, turn.runId, expected);
    const calls = providerCalls(home);
    const intent = Object.hasOwn(replies[0], 'github') && replies[0].action;
    assert.equal(calls[0].stage, intent ? 'confirm' : 'decide');
    for (const call of calls) {
      if (call.stage !== 'write') {
        assert.equal(call.tools, call.stage === 'confirm' ? '' : 'Read,Glob,Grep');
        assert.equal(call.permission, 'dontAsk');
        assert.equal(call.resumed, false);
      }
      if (call.stage === 'confirm') {
        assert.equal(call, calls[0]);
        assert.deepEqual(call.available, ['direct','decline']);
        assert.ok(call.prompt.includes(authored));
        assert.doesNotMatch(call.prompt, /MODEL_TARGET|허용된 파이프라인|푸시, 배포는 실행하지 마세요/u);
      }
      if (call.stage === 'decide') {
        assert.ok(call.prompt.includes(text));
        assert.ok(call.prompt.includes('"mayEdit":' + mayEdit));
        if (intent === 'direct') {
          assert.deepEqual(call.available, ['direct','ask']);
          assert.match(call.prompt, /\bdirect\b/u);
          assert.doesNotMatch(call.prompt, /푸시, 배포는 실행하지 마세요/u);
        } else {
          assert.ok(!call.available.includes('direct'));
          assert.equal(call.available.includes('work'), mayEdit && !planSelection);
          assert.equal(call.available.includes('team'), mayEdit && !planSelection);
        }
      }
    }
    return {classic, path, home, room, calls, content:readFileSync(result, 'utf8')};
  };
}

const deliveryRequest = '이미 검증한 v2.4.1을 스테이징에만 배포해 줘.';
const autoDirect = {...autoAnswer, action:'direct', write:true, message:'운영에도 MODEL_TARGET 버전을 배포합니다.'};
const confirmDirect = {action:'direct', github:'none'};
const declineDirect = {action:'decline', github:'none'};

test('classic auto executes the original delivery request in one turn with only the coordinator as writer', async t => {
  const send = await autoRoom(t);
  const {room, calls, content} = await send(deliveryRequest, [confirmDirect, autoDirect]);
  assert.deepEqual(calls.map(c => c.stage), ['confirm','decide','write','review']);
  assert.doesNotMatch(calls[1].prompt, /허용된 파이프라인/u);
  assertDirectExecution(calls.slice(2), deliveryRequest);
  assert.doesNotMatch(calls[2].prompt, /MODEL_TARGET/u);
  assert.ok(!room.messages.some(m => m.text === autoDirect.message));
  assert.equal(room.run.requestedMode, 'auto');
  assert.equal(room.run.action, 'direct');
  assert.equal(room.run.mode, 'work');
  assert.equal(room.run.write, true);
  assert.equal(room.run.request, deliveryRequest);
  assert.equal(room.directWorkDraft, undefined);
  assert.deepEqual(room.messages.filter(m => m.author === 'user').map(m => [m.runId,m.text]),
    [[room.run.id,deliveryRequest]]);
  assert.equal(room.tasks.length, 1);
  const [task] = room.tasks;
  assert.deepEqual(room.run.taskIds, [task.id]);
  assert.equal(task.agent, room.run.coordinator);
  assert.equal(task.stepId, 'execute');
  assert.equal(task.instruction, deliveryRequest);
  assert.equal(task.status, 'done');
  assert.ok(room.messages.some(m => m.runId === room.run.id && m.reviewPassed === true));
  assert.equal(content, 'original\nwritten\n');
});

// Nobody may edit, so the coordinator answers without any tools to do so.
function assertAnswered({room, calls, content}) {
  assert.deepEqual(calls.map(c => c.stage), ['decide','decide','answer']);
  assert.equal(room.run.action, 'answer');
  assert.equal(room.messages.at(-1).text, '직접 답변');
  assert.equal(room.run.write, false);
  assert.deepEqual(room.tasks, []);
  assert.equal(content, 'original\n');
}

// Two decisions that cannot run start nothing. The host asks the user.
function assertAsked({room, content}, question) {
  assert.equal(room.run.action, 'ask');
  assert.equal(room.run.awaitingReply, true);
  assert.equal(room.run.outcome.state, 'answered');
  assert.deepEqual(room.messages.at(-1).questions, [question]);
  assert.equal(room.run.write, false);
  assert.deepEqual(room.tasks, []);
  assert.equal(content, 'original\n');
}

test('classic auto rejects a local work decision for confirmed delivery and retries only the coordinator', async t => {
  const send = await autoRoom(t);
  const asked = await send(deliveryRequest, [confirmDirect, autoWork, autoWork]);
  assert.deepEqual(asked.calls.map(c => c.stage), ['confirm','decide','decide']);
  assertAsked(asked, '무엇을 어디까지 반영할까요?');
  const {room, calls, content} = await send(deliveryRequest, [confirmDirect, autoWork, autoDirect]);
  assert.deepEqual(calls.map(c => c.stage), ['confirm','decide','decide','write','review']);
  assertDirectExecution(calls.slice(3), deliveryRequest);
  assert.equal(room.run.action, 'direct');
  assert.deepEqual(room.tasks.map(task => task.instruction), [deliveryRequest]);
  assert.ok(!room.messages.some(m => m.text === autoWork.message));
  assert.equal(content, 'original\nwritten\n');
});

test('classic auto accepts an explicit delivery request after a clarification without replaying the previous scope', async t => {
  const send = await autoRoom(t);
  const prompt = {...autoAnswer, action:'ask', questions:['어느 환경으로 진행할까요?'], message:'대상을 확인합니다.'};
  const prior = await send('PREVIOUS_SCOPE에 배포해 줘.', [confirmDirect, prompt]);
  assert.deepEqual(prior.calls.map(c => c.stage), ['confirm','decide']);
  assert.equal(prior.room.run.action, 'ask');
  assert.ok(prior.room.run.awaitingReply);
  assert.equal(prior.content, 'original\n');
  const {room, calls} = await send('스테이징에만 배포해 줘.', [confirmDirect, autoDirect]);
  assert.deepEqual(calls.map(c => c.stage), ['confirm','decide','write','review']);
  assert.doesNotMatch(calls[0].prompt, /PREVIOUS_SCOPE/u);
  assertDirectExecution(calls.slice(2), '스테이징에만 배포해 줘.');
  assert.equal(room.tasks[0].instruction, '스테이징에만 배포해 줘.');
});

test('classic auto checks only the current request before routing ambiguous input to the ordinary coordinator', async t => {
  const send = await autoRoom(t);
  const previous = await send('HISTORY_TARGET의 배포 상태를 알려 줘.', [declineDirect, autoAnswer]);
  writeFileSync(join(previous.room.workspace, 'AGENTS.md'), 'PROJECT_TARGET에 배포하세요.\n');
  const {room, calls, content} = await send('그대로 해 줘.', [declineDirect, autoAnswer]);
  assert.deepEqual(calls.map(c => c.stage), ['confirm','decide']);
  assert.doesNotMatch(calls[0].prompt, /HISTORY_TARGET|PROJECT_TARGET/u);
  assert.match(calls[1].prompt, /HISTORY_TARGET/u);
  assert.match(calls[1].prompt, /PROJECT_TARGET/u);
  assert.equal(room.run.action, 'answer');
  assert.equal(room.run.write, false);
  assert.deepEqual(room.tasks, []);
  assert.equal(room.messages.at(-1).text, autoAnswer.message);
  assert.equal(content, 'original\n');
  const retry = await send('배포 절차만 설명해 줘.', [declineDirect, autoDirect, autoAnswer]);
  assert.deepEqual(retry.calls.map(c => c.stage), ['confirm','decide','decide']);
  assert.equal(retry.room.run.action, 'answer');
  assert.deepEqual(retry.room.tasks, []);
  assert.equal(retry.content, 'original\n');
});

test('classic auto rejects legacy offers, malformed direct decisions and model-supplied steps', async t => {
  const send = await autoRoom(t);
  for (const patch of [{write:false}, {tasks:null}, {tasks:autoWork.tasks}]) {
    const invalid = {...autoDirect, ...patch};
    const asked = await send(deliveryRequest, [confirmDirect, invalid, invalid]);
    assert.deepEqual(asked.calls.map(c => c.stage), ['confirm','decide','decide']);
    assertAsked(asked, '무엇을 어디까지 반영할까요?');
    assert.ok(!asked.room.messages.some(m => m.text === invalid.message));
  }
});

test('classic auto never offers or confirms delivery for quoted, isolated or read-only requests', async t => {
  for (const [text, options] of [
    ['> ' + deliveryRequest, {}],
    [deliveryRequest, {isolate:true}],
    [deliveryRequest, {write:false}],
  ]) {
    const send = await autoRoom(t);
    const turn = await send(text, [autoDirect, autoDirect], options);
    const decided = turn.calls.filter(c => c.stage === 'decide');
    assert.equal(decided.length, 2);
    assert.ok(decided.every(c => !c.available.includes('direct')));
    if (options.write === false) {
      assertAnswered(turn);
    } else {
      assert.equal(turn.calls.length, 2);
      assertAsked(turn, '파일을 수정할까요, 확인만 할까요?');
    }
  }
});

test('classic revoking full access denies auto delivery and keeps a prepared /work local', async t => {
  const send = await autoRoom(t);
  const {classic, path, home, room} = await send(deliveryRequest, [confirmDirect, autoDirect]);
  const {mode, text} = composerRequest('/work @클로 ' + deliveryRequest, {room});
  await classic(path + '/settings', {body:{name:room.name,workspace:room.workspace,enabledAgents:['claude'],fullAccess:false,allowTestShell:false}});
  const denied = await send(deliveryRequest, [autoDirect, autoDirect]);
  assert.deepEqual(denied.calls.map(c => c.stage), ['decide','decide']);
  assert.ok(denied.calls.every(c => !c.available.includes('direct')));
  assert.deepEqual([denied.room.run.action, denied.room.run.write], ['ask', false]);
  assert.equal(denied.room.directWorkDraft, undefined);
  assert.equal(denied.content, 'original\nwritten\n');
  writeFileSync(join(home, 'calls'), '');
  const {runId} = await classic(path + '/message', {body:{mode,text,computerUse:false},status:202});
  const local = await finished(classic, path, runId);
  assert.ok(local.messages.some(m => m.runId === runId && m.reviewPassed === true));
  assertWorkspaceExecution(providerCalls(home));
});

test('classic auto sends edits and varied follow-ups through a read-only coordinator before granting the writer', async t => {
  const send = await autoRoom(t);
  const first = 'result.js 파일을 수정해줘';
  const quoted = '‘수정하지 말고 검토만 해줘’';
  const requests = [first, '진행', '계속해', quoted + '라는 문장도 추가해 줄래?', '방금 말한 방식으로 한 줄 더 부탁해', 'One more like that, please.'];
  for (const [i, text] of requests.entries()) {
    const {room, calls, content} = await send(text, [declineDirect, autoWork], {authored:text.replace(quoted, '')});
    assert.deepEqual(calls.map(c => c.stage), ['confirm','decide','write','review']);
    if (text.includes(quoted)) assert.doesNotMatch(calls[0].prompt, /수정하지 말고 검토만 해줘/u);
    if (i > 0) {
      assert.ok(!calls[0].prompt.includes(first));
      assert.ok(calls[1].prompt.includes(first));
      assert.ok(calls[1].prompt.includes('문서 수정 완료'));
    }
    assertWorkspaceExecution(calls.slice(2));
    assert.equal(room.run.action, 'work');
    assert.equal(room.run.mode, 'work');
    assert.equal(room.run.write, true);
    assert.ok(room.messages.some(m => m.runId === room.run.id && m.reviewPassed === true));
    assert.equal(content, 'original\n' + 'written\n'.repeat(i + 1));
  }
  for (const [text, mayEdit] of [
    [first, true], ['그래 해결해', true], ['편집이 안 된다는데 어떻게 해결해?', true],
    ['수정하지 말고 검토만 해줘', true], ['계속 진행', true],
  ]) {
    const {room, calls, content} = await send(text, [declineDirect, autoAnswer], {mayEdit});
    assert.deepEqual(calls.map(c => c.stage), ['confirm','decide']);
    assert.equal(room.run.action, 'answer');
    assert.equal(room.run.write, false);
    assert.equal(room.messages.at(-1).text, autoAnswer.message);
    assert.equal(content, 'original\n' + 'written\n'.repeat(requests.length));
  }
});

test('classic auto retries an invalid task once and only executes a validated replacement', async t => {
  const send = await autoRoom(t);
  const invalid = {...autoWork, message:'잘못된 작업', tasks:[{...autoWork.tasks[0], dependsOn:['missing']}]};
  const asked = await send('파일을 수정해줘', [declineDirect, invalid, invalid]);
  assert.deepEqual(asked.calls.map(c => c.stage), ['confirm','decide','decide']);
  assert.match(asked.calls[2].prompt, /tasks\[0\]\.dependsOn: /u);
  assertAsked(asked, '파일을 수정할까요, 확인만 할까요?');
  assert.ok(!asked.room.messages.some(m => m.text === invalid.message));
  const recovered = await send('다시 부탁해', [declineDirect, invalid, autoWork]);
  assert.deepEqual(recovered.calls.map(c => c.stage), ['confirm','decide','decide','write','review']);
  assert.equal(recovered.room.run.action, 'work');
  assert.equal(recovered.content, 'original\nwritten\n');
});

for (const [reason, edits, write, text] of [
  ['write:false', true, false, '파일을 수정해줘'],
  ['a read-only host', false, true, '파일을 수정해줘'],
  ['an explicit read-only request', true, false, '수정하지 말고 검토만 해줘'],
]) {
  test('classic auto rejects work that conflicts with ' + reason, async t => {
    const send = await autoRoom(t, {edits});
    assertAnswered(await send(text, [autoWork, autoWork], {write, mayEdit:false}));
  });
}

test('classic auto asks with strict schema, reuses the answer, and retries a blocked task with only the confirmed capability', async t => {
  const {home, projects, start} = fixture(t);
  const workspace = projects[0].root;
  const name = '자동 진행자';
  const write = (filename, text) => writeFileSync(join(workspace, filename), text);
  const respond = value => write('.response', JSON.stringify({type:'result', structured_output:value}) + '\n');
  writeFileSync(join(home, 'claude'), String.raw`#!/bin/sh
case "$*" in
  "auth status --json") printf '%s\n' '{"loggedIn":true}' ;;
  "--print --verbose "*)
    /bin/cat > "$HOME/.prompt"
    printf '%s\n' "$*" >> "$HOME/.calls"
    if /usr/bin/grep -q 'quorum_run_command' "$HOME/.prompt"; then echo "check relay" >> "$HOME/.calls"; check=relay; else check=no; fi
    case "$* $check" in
      *Read,Glob,Grep,Edit,Write*quorum_local*relay) printf '%s\n' '{"type":"result","structured_output":{"message":"문서 변경과 검사 완료","status":"done","reason":"none","need":""}}' ;;
      *Read,Glob,Grep,Edit,Write*) printf '%s\n' '{"type":"result","structured_output":{"message":"테스트 명령 실행 권한이 필요합니다.","status":"blocked","reason":"permission","need":"testShell"}}' ;;
      *--json-schema*'"action"'*) /bin/cat .response ;;
      *) printf '%s\n' '{"type":"result","structured_output":{"message":"검사 결과 확인","verdict":"PASS","checks":[{"id":"guide","status":"passed","evidence":"result.txt:1"}]}}' ;;
    esac ;;
  *) exit 2 ;;
esac
`, {mode:0o700});
  const {classic} = await start();
  const created = await classic('rooms', {body:{name, workspace}, status:201});
  const path = 'rooms/' + created.id;
  const set = extra => classic(path + '/settings', {body:{name, workspace, enabledAgents:['claude'], ...extra}});
  const send = async (text, expected = 'done') => {
    const {runId} = await classic(path + '/message', {body:{mode:'auto', text},status:202});
    return finished(classic, path, runId, expected);
  };
  await set({});
  respond({action:'ask', message:'문서를 선택하세요.', questions:['대상 문서가 무엇인가요?'], questionOptions:[['안내서','개발 문서']]});
  const ask = await send('문서를 정리하려고 합니다.');
  assert.equal(ask.run.action,'ask');
  assert.equal(ask.run.awaitingReply,true);
  assert.deepEqual(ask.messages.at(-1).questionOptions, [['안내서','개발 문서']]);
  respond({action:'answer', message:'안내서로 정했습니다.'});
  const answer = await send('안내서');
  assert.equal(answer.run.action,'answer');
  assert.match(readFileSync(join(home,'.prompt'),'utf8'), /대상 문서가 무엇인가요/u);
  assert.equal(answer.messages.at(-1).text,'안내서로 정했습니다.');
  respond({action:'work', write:true, message:'진행합니다.', tasks:[
    {agent:'claude',title:'안내서',stepId:'guide',instruction:'안내서 수정',phase:'implement',scope:'workspace',dependsOn:[],computerUse:false},
  ]});
  const held = await send('안내서를 수정해줘','blocked');
  assert.equal(held.run.failure.kind,'permission');
  assert.equal(held.run.blockedNeed,'testShell');
  assert.equal(held.run.progress.claude.kind,'blocked');
  assert.equal(held.messages.at(-1).failure.kind,'permission');
  const task = held.tasks.at(-1);
  assert.equal(held.run.action,'work');
  assert.equal(task.status,'blocked');
  assert.equal(task.blockedNeed,'testShell');
  assert.equal(task.blockedReason,'permission');
  await set({allowTestShell:true, nativeConfirmAccess:created.id});
  const {runId} = await classic(path + '/retry-task',{body:{taskId:task.id,fullAccess:true},status:202});
  const done = await finished(classic,path,runId);
  assert.equal(done.tasks.at(-1).status,'done');
  assert.equal(done.tasks.at(-1).attempts,2);
  assert.equal(done.tasks.at(-1).blockedNeed,undefined);
  assert.ok(done.tasks.at(-1).messages.some(m => m.blockedNeed==='testShell'));
  const calls = readFileSync(join(home,'.calls'),'utf8');
  assert.match(calls,/--json-schema.*"action"/u);
  assert.equal(calls.match(/check relay/gu)?.length, 2);
  assert.match(calls,/--tools Read,Glob,Grep --permission-mode dontAsk[^\n]*quorum_local/u);
  assert.doesNotMatch(calls,/Read,Glob,Grep,Edit,Write,Bash/u);
  assert.doesNotMatch(calls,/bypassPermissions/u);
});

test('Claude and Codex review schemas bind the actual writer and reject conflicting checks', async t => {
  const {home, projects, start} = fixture(t);
  const workspace = projects[0].root;
  const mock = readFileSync(new URL('./fixtures/provider-cli.mjs', import.meta.url), 'utf8')
    .replace('#!/usr/bin/env node', '#!' + process.execPath)
    .replace("const chunks = ['안녕 ', '🧭'];", `
      const chunks = [];
      function report(schema) {
        if (schema.properties.status) {
          writeFileSync('result.txt','new line');
          if (JSON.parse(scenario).missingStatus) return {message:'작업을 마쳤습니다.'};
          return {message:'문서 수정 완료',status:'done',reason:'none',need:''};
        }
        const checks = schema.properties.checks.items;
        if (JSON.stringify(checks.properties.id.enum) !== '["execute"]'
          || readFileSync('result.txt','utf8') !== 'new line') process.exit(3);
        const observed = {id:'execute', status:'passed', evidence:'result.txt:1'};
        return {message:'문서 변경 확인',verdict:'PASS',checks:[{...observed,...JSON.parse(scenario)}]};
      }`)
    .replace("structured_output: { message: chunks.join('') }", "structured_output:report(JSON.parse(args[args.indexOf('--json-schema')+1]))")
    .replace("log({ prompt });", "log({ prompt }); complete(id,session,[JSON.stringify(report(params.outputSchema))]); continue;");
  for (const bin of ['claude','codex']) writeFileSync(join(home,bin),mock,{mode:0o700});
  const {classic} = await start();
  for (const [agent,changes] of [
    ['claude',{}], ['codex',{}], ['claude',{status:'not_run'}], ['codex',{id:'unrelated'}],
    ['claude',{missingStatus:true}],
  ]) {
    const name = '단계 확인 ' + agent;
    const {id} = await classic('rooms', {body:{workspace,name,coordinator:agent},status:201});
    const path = 'rooms/' + id;
    await classic(path+'/settings',{body:{name, workspace, enabledAgents:[agent]}});
    writeFileSync(join(workspace,'.fixture'), JSON.stringify(changes));
    const {runId} = await classic(path+'/message',{body:{mode:'work',text:'@'+agent+' 문서 수정'},status:202});
    // The report of the last case has a field that nobody asked for.
    const held = Boolean(changes.status || changes.id);
    const room = await finished(classic,path,runId,'done');
    // Without a status the written file decides that the review can look at it.
    assert.equal(room.tasks.at(-1).status,'done');
    if (held) {
      assert.deepEqual([room.run.outcome.state,room.run.outcome.code],['unverified','REVIEW_BLOCKED']);
    } else {
      assert.equal(room.messages.at(-1).reviewPassed,true);
      assert.equal(room.messages.at(-1).text,'문서 변경 확인');
    }
  }
});

test('ship retries a failed check and an explicit FIX, runs approved hooks and records an artifact', async t => {
  const {home, projects, start} = fixture(t);
  const workspace = projects[0].root;
  const name = 'Ship 검증';
  mkdirSync(join(workspace,'.quorum'));
  writeFileSync(join(workspace,'package.json'), JSON.stringify({scripts:{test:'node --test'}}));
  writeFileSync(join(workspace,'.quorum','hooks.json'), JSON.stringify({
    postEdit:['npm run lint','npm run lint && exit 1'], preVerify:['npm run typecheck'], postRun:['npm run check']
  }));
  // The host also runs the check before the first edit, where it passes. Its
  // mark is a log, because the host repeats a check while files are saved.
  writeFileSync(join(home,'npm'), String.raw`#!/bin/sh
printf '%s\n' "$*" >> checks.log
if [ "$*" = test ] && [ -f changes.log ] && [ ! -f first.log ]; then printf '1' > first.log; exit 1; fi
exit 0
`, {mode:0o700});
  writeFileSync(join(home,'claude'), String.raw`#!/bin/sh
case "$*" in
  "auth status --json") printf '%s\n' '{"loggedIn":true}' ;;
  "--print --verbose "*)
    /bin/cat >/dev/null
    case "$*" in
      *Read,Glob,Grep,Edit,Write*) printf 'change\n' >> changes.log
        printf '%s\n' '{"type":"result","result":"기록 수정\nHABLYU_RESULT done"}' ;;
      *) if [ ! -f "$HOME/reviewed" ]; then printf '1' > "$HOME/reviewed"
          printf '%s\n' '{"type":"result","structured_output":{"message":"변경 이력에 검사 결과를 추가하세요.","verdict":"FIX","checks":[{"id":"execute","status":"passed","evidence":"changes.log:1 확인"},{"id":"repair-quality-1","status":"failed","evidence":"result.txt:1"}]}}'
        else printf '%s\n' '{"type":"result","structured_output":{"message":"검사 결과 확인","verdict":"PASS","checks":[{"id":"repair1","status":"passed","evidence":"result.txt:1"}]}}'; fi ;;
    esac ;;
  *) exit 2 ;;
esac
`, {mode:0o700});
  const {classic} = await start();
  const created = await classic('rooms',{body:{name,workspace},status:201});
  const path = 'rooms/' + created.id;
  await classic(path + '/settings',{body:{workspace,name,enabledAgents:['claude'],nativeConfirmAccess:created.id,allowTestShell:true,verifyCommand:'npm test'}});
  const {runId} = await classic(path + '/message',{body:{text:'/ship 기록을 수정해줘'},status:202});
  const done = await finished(classic,path,runId);
  assert.equal(done.run.verification.ok,true);
  assert.equal(done.run.mode,'ship');
  assert.ok(done.artifacts.some(a=>a.kind==='ship' && a.runId===runId));
  const checks = readFileSync(join(workspace,'checks.log'),'utf8').trim().split('\n');
  assert.ok(checks.includes('run lint'));
  assert.ok(checks.includes('run typecheck'));
  assert.equal(checks.at(-1),'run check');
  assert.ok(checks.filter(command=>command==='test').length>=2);
  assert.equal(checks.some(command=>command.includes('&&')),false);
  assert.equal(readFileSync(join(workspace,'changes.log'),'utf8').trim().split('\n').length,3);
});

test('Antigravity negotiates effort after model selection and sends each question once', async t => {
  const {home, projects, start} = fixture(t);
  const workspace = projects[0].root;
  const name = 'ACP';
  writeFileSync(join(home, 'agy'), '#!' + process.execPath + '\n' + String.raw`
const {appendFileSync} = require('node:fs');
const {createInterface} = require('node:readline');
const emit = data => console.log(JSON.stringify({jsonrpc:'2.0', ...data}));
const level = {id:'thought_level', options:[{value:'high'}]};
let model;
createInterface({input:process.stdin}).on('line', line => {
  const {id, method, params:p} = JSON.parse(line);
  appendFileSync('events', (p.configId ? p.configId + '=' + p.value : method) + '\n');
  const fail = code => emit({id,error:{code,message:'rejected'}});
  const reply = result => emit({id,result});
  if (method === 'initialize') return reply({agentCapabilities:{sessionCapabilities:{resume:{}}}});
  if (method === 'session/new' || method === 'session/resume') return reply({
    sessionId:'local', configOptions:[{id:'model',currentValue:'initial'},level],
    modes:{currentModeId:'default',availableModes:[{id:'plan'}]},
  });
  if (p.configId === 'model') {
    model = p.value;
    if (model === 'invalid') return fail(-32602);
    const configOptions = [{id:'model',currentValue:model}];
    if (model !== 'orchestrator') configOptions.push(level);
    return reply({configOptions});
  }
  if (p.configId === 'thought_level') {
    if (model === 'quota') return fail(429);
    if (model !== 'adjustable' || p.value !== 'high') return fail(-32602);
  }
  if (method === 'session/prompt') {
    emit({method:'session/update',params:{sessionId:'local',
      update:{sessionUpdate:'agent_message_chunk',content:{type:'text',text:'OK'}}}});
    return reply({stopReason:'end_turn'});
  }
  reply({});
});`, {mode:0o700});
  const {classic} = await start();
  const {id} = await classic('rooms', {body:{name,workspace},status:201});
  const path = 'rooms/' + id;
  const events = join(workspace, 'events');
  async function turn(model, effort, expected = 'done') {
    writeFileSync(events, '');
    await classic(path + '/settings', {body:{name, workspace, enabledAgents:['anti'],
      preferredModels:{anti:model}, preferredEfforts:{anti:effort}}});
    const {runId} = await classic(path + '/message', {body:{mode:'discuss',text:'@안티 확인'},status:202});
    const room = await finished(classic, path, runId, expected);
    assert.equal(room.preferredEfforts.anti, effort);
    const calls = readFileSync(events,'utf8').trim().split('\n');
    if (expected === 'done') {
      assert.equal(room.messages.at(-1).text, 'OK');
      assert.deepEqual(calls, ['initialize',model === 'orchestrator' ? 'session/new' : 'session/resume','model=' + model,
        ...(model === 'orchestrator' || effort === 'xhigh' ? [] : ['thought_level=' + effort]),
        'session/set_mode','session/prompt']);
    } else {
      assert.ok(!calls.includes('session/prompt'));
    }
    return room;
  }
  await turn('orchestrator', 'high');
  await turn('adjustable', 'high');
  await turn('adjustable', 'xhigh');
  await turn('stale', 'high');
  await turn('invalid', 'high', 'error');
  const quota = await turn('quota', 'high', 'error');
  assert.match(quota.run.error, /QUOTA_LIMIT/);
});

test('Antigravity can continue a read-only discussion after a denied tool without replaying the prompt', async t => {
  const {home,projects,start} = fixture(t);
  const workspace = projects[0].root;
  const name = 'ACP permissions';
  writeFileSync(join(home,'agy'), '#!' + process.execPath + '\n' + String.raw`
const {appendFileSync} = require('node:fs');
const emit = data => console.log(JSON.stringify({jsonrpc:'2.0', ...data}));
const sessionId = 'local';
const reject = {kind:'reject_once',optionId:'deny-1'};
const allow = {kind:'allow_once',optionId:'allow-1'};
let prompt;
function ask(id, kind, options) {
  const toolCall = {kind,toolCallId:id,rawInput:{CommandLine:'pwd',Cwd:process.cwd()}};
  emit({method:'session/request_permission',id,params:{sessionId,toolCall,options}});
}
require('node:readline').createInterface({input:process.stdin}).on('line', line => {
  const {id,method,result} = JSON.parse(line);
  if (method === 'session/new') return emit({id,result:{sessionId,
    modes:{currentModeId:'default',availableModes:[{id:'plan'}]}}});
  if (method === 'session/prompt') {
    appendFileSync('events','prompt\n');
    prompt = id;
    return ask('shell','execute',[allow,{kind:'reject_always',optionId:'permanent'},reject]);
  }
  if (method) return emit({id,result:{}});
  appendFileSync('events',JSON.stringify(result.outcome)+'\n');
  if (id === 'shell') return ask('edit','edit',[allow]);
  emit({method:'session/update',params:{sessionId,update:{sessionUpdate:'agent_message_chunk',
    content:{type:'text',text:'읽기 도구로 확인했습니다.'}}}});
  emit({id:prompt,result:{stopReason:'end_turn'}});
});
`, {mode:0o700});
  const {classic} = await start();
  const {id} = await classic('rooms',{body:{name,workspace},status:201});
  const path = 'rooms/' + id;
  const {runId} = await classic(path+'/message',{body:{mode:'discuss',text:'@안티 코드 검토'},status:202});
  const room = await finished(classic,path,runId);
  assert.equal(room.run.write,false);
  assert.equal(room.messages.at(-1).author,'anti');
  assert.equal(room.messages.at(-1).text,'읽기 도구로 확인했습니다.');
  const [prompt,...responses] = readFileSync(join(workspace,'events'),'utf8').trim().split('\n');
  assert.equal(prompt,'prompt');
  assert.deepEqual(responses.map(line=>JSON.parse(line)),[
    {outcome:'selected',optionId:'deny-1'}, {outcome:'cancelled'},
  ]);
});

test('Antigravity recovers empty replies and transport warnings after reads without treating CLI errors as answers', async t => {
  const {home,projects,start} = fixture(t);
  const workspace = projects[0].root;
  writeFileSync(join(home,'agy'), '#!' + process.execPath + '\n' + String.raw`
const {appendFileSync, readFileSync} = require('node:fs');
const emit = data => console.log(JSON.stringify({jsonrpc:'2.0', ...data}));
const scenario = readFileSync('scenario','utf8');
let count = 0;
require('node:readline').createInterface({input:process.stdin}).on('line', line => {
  const {id,method,params} = JSON.parse(line);
  if (method === 'session/new') return emit({id,result:{sessionId:'first'}});
  if (method !== 'session/prompt') return emit({id,result:{}});
  appendFileSync('prompts',JSON.stringify({id,params})+'\n');
  const update = update => emit({method:'session/update',params:{sessionId:'first',update}});
  const chunk = text => update({sessionUpdate:'agent_message_chunk',content:{type:'text',text}});
  ++count;
  if (count === 2 && ['summary','recover'].includes(scenario)) {
    chunk('Summary received');
  } else if (['recover','missing','repeat'].includes(scenario)) {
    if (scenario !== 'missing') update({sessionUpdate:'tool_call',kind:'read',toolCallId:'r'});
    chunk('\n⚠ NOT_FOUND (code 404): ');
    chunk('Requested entity was not found.\n');
  } else if (scenario === 'quota') {
    chunk('⚠ RESOURCE_EXHAUSTED (code 429): Limit reached.');
  } else if (scenario === 'quoted') {
    chunk('분석 결과\n⚠ NOT_FOUND (code 404): Requested entity was not found.\n예시입니다.');
  }
  emit({id,result:{stopReason:scenario === 'cancel' ? 'cancelled' : 'end_turn'}});
});
`, {mode:0o700});
  const {classic} = await start();
  for (const [scenario, error, attempts] of [
    ['recover',null,2], ['repeat','PROVIDER_ERROR',2], ['missing','PROVIDER_ERROR',1],
    ['quota','QUOTA_LIMIT',1], ['quoted',null,1], ['summary',null,2],
    ['empty','EMPTY_RESPONSE',2], ['cancel','INCOMPLETE',1],
  ]) {
    writeFileSync(join(workspace,'scenario'),scenario);
    writeFileSync(join(workspace,'prompts'),'');
    const {id} = await classic('rooms',{body:{name:scenario,workspace},status:201});
    const path = 'rooms/' + id;
    const {runId} = await classic(path+'/message',{body:{mode:'discuss',text:'@안티 original-check'},status:202});
    const room = await finished(classic,path,runId,error ? 'error' : 'done');
    const prompts = readFileSync(join(workspace,'prompts'),'utf8').trim().split('\n').map(s=>JSON.parse(s));
    assert.equal(prompts.length,attempts,scenario);
    assert.equal(prompts[0].params.sessionId,'first');
    assert.match(prompts[0].params.prompt[0].text,/original-check/);
    if (prompts.length === 2) {
      assert.notEqual(prompts[0].id,prompts[1].id);
      assert.equal(prompts[1].params.sessionId,'first');
      assert.doesNotMatch(prompts[1].params.prompt[0].text,/original-check/);
      assert.equal(prompts[1].params.prompt.length,1);
    }
    if (error) {
      assert.equal(room.run.error,error);
      assert.ok(!room.messages.some(m => m.author === 'anti' && !m.error));
    } else if (scenario === 'quoted') assert.match(room.messages.at(-1).text,/예시입니다/);
    else assert.equal(room.messages.at(-1).text,'Summary received');
  }
});

test('a folderless room can discuss in an empty directory and cannot plan or write', async t => {
  const {home,projects,start,config}=fixture(t);
  for(const {root} of projects) writeFileSync(join(root,'.project-marker'),'private');
  // The desktop registers the private, read-only general project before creating a room.
  if(process.platform!=='darwin'){
    const root=join(home,'general');
    mkdirSync(root,{mode:0o700});
    writeFileSync(config,JSON.stringify({port:0,projects:[...projects,{root,edits:false}]}));
  }
  writeFileSync(join(home,'claude'),String.raw`#!/bin/sh
/bin/cat >/dev/null
[ ! -e .project-marker ] || exit 6
printf '%s\n' '{"type":"result","result":"일반 대화 확인"}'
`,{mode:0o700});
  const {classic}=await start();
  if(process.platform==='darwin'){
    const general=await classic('projects/choose',{body:{action:'register',workspace:''}});
    assert.equal(general.workspace,'');
  }
  const room=await classic('rooms',{body:{name:'일반 대화',workspace:''},status:201});
  assert.equal(room.workspace,'');
  const path='rooms/'+room.id;
  for(const mode of ['plan','work','team','ship','heal-ci']) {
    await classic(path+'/message',{body:{text:'@클로 다음 단계',mode},status:400});
  }
  const turn=await classic(path+'/message',{body:{text:'@클로 인사',mode:'discuss'},status:202});
  const result=await finished(classic,path,turn.runId);
  assert.equal(result.messages.at(-1).text,'일반 대화 확인');
  assert.equal(result.run.write,false);
});

test('imported session references require explicit selection of the local account transcript', async t => {
  const {dir,home,projects,start}=fixture(t);
  const workspace=projects[1].root;
  const roomId=randomUUID(), taskId=randomUUID();
  const roomSession=randomUUID(), taskSession=randomUUID();
  const sessions=join(home,'.claude','projects','example');
  mkdirSync(sessions,{recursive:true,mode:0o700});
  const transcript=(id,cwd=workspace)=>writeFileSync(join(sessions,id+'.jsonl'),
    JSON.stringify({type:'user',cwd,sessionId:id,message:{role:'user',content:'검토 기록'}})+'\n');
  transcript(roomSession);
  transcript(taskSession);
  transcript(randomUUID(),projects[0].root);
  const file=join(dir,'projects',hash(workspace),'native-rooms.json');
  const data={version:1,nativeProject:workspace,rooms:[{
    id:roomId,name:'이관',workspace,coordinator:'claude',messages:[],history:[],
    sessions:{claude:roomSession},tasks:[{id:taskId,agent:'claude',title:'점검',session:taskSession,status:'done',messages:[]}],
  }]};
  writeFileSync(file,JSON.stringify({...data,checksum:hash(JSON.stringify(data))}));
  writeFileSync(join(home,'claude'),String.raw`#!/bin/sh
/bin/cat >/dev/null
printf '%s\n' "$*" >> .calls
printf '%s\n' '{"type":"result","result":"확인"}'
`,{mode:0o700});
  const {classic}=await start();
  const path='rooms/'+roomId;
  const send=async target=>{
    const {runId}=await classic(path+'/message',{body:{mode:'discuss',text:'@클로 기록 확인',...target},status:202});
    return finished(classic,path,runId);
  };
  await send({});
  assert.doesNotMatch(readFileSync(join(workspace,'.calls'),'utf8'),/--resume/u);
  const found=await classic(path+'/external-sessions');
  assert.equal(found.sessions.length,2);
  const shared=found.sessions.find(s=>s.sessionId===roomSession);
  const child=found.sessions.find(s=>s.sessionId===taskSession);
  assert.equal(child.reconnect.taskId,taskId);
  const adopt=({provider,filePath,reconnect},status=200)=>classic(path+'/adopt-session',
    {body:{provider,filePath,reconnect,importMessages:false,fullAccess:true},status});
  await adopt({...child,reconnect:shared.reconnect},400);
  await adopt({...shared,reconnect:{...shared.reconnect,profile:randomUUID()}},400);
  await adopt(shared);
  await adopt(child);
  await send({});
  await send({taskId});
  const calls=readFileSync(join(workspace,'.calls'),'utf8');
  assert.ok(calls.includes('--resume '+roomSession));
  assert.ok(calls.includes('--resume '+taskSession));
  assert.doesNotMatch(calls,/bypassPermissions|Edit,Write/u);
});

test('a blocked Antigravity task can ask for a fresh one-shot command on explicit retry', async t => {
  const {home,projects,start} = fixture(t);
  const workspace=projects[0].root, name='Shell retry';
  writeFileSync(join(home,'agy'), '#!' + process.execPath + '\n' + String.raw`
const emit = data => console.log(JSON.stringify({jsonrpc:'2.0',...data}));
const sessionId='local';
let prompt;
function finish(text) {
  emit({method:'session/update',params:{sessionId,update:{
    sessionUpdate:'agent_message_chunk',content:{type:'text',text}
  }}});
  emit({id:prompt,result:{stopReason:'end_turn'}});
}
require('node:readline').createInterface({input:process.stdin}).on('line', line => {
  const {id,method,params,result} = JSON.parse(line);
  if (method==='initialize') return emit({id,result:{agentCapabilities:{sessionCapabilities:{resume:{}}}}});
  if (method==='session/resume') throw Error('A blocked command must not resume the stale ACP connection');
  if (method==='session/new') return emit({id,result:{sessionId}});
  if (method==='session/prompt') {
    prompt=id;
    if (JSON.stringify(params).includes('requiredCheckIds')) return finish('{"message":"검사 결과 확인","verdict":"PASS","checks":[{"id":"execute","status":"passed","evidence":"result.txt:1"}]}');
    const toolCall={kind:'execute',toolCallId:'job',rawInput:{CommandLine:'git status -sb',Cwd:process.cwd()}};
    return emit({id:'ask',method:'session/request_permission',params:{sessionId,toolCall,options:[
      {kind:'allow_once',optionId:'yes'},{kind:'reject_once',optionId:'no'}
    ]}});
  }
  if (method) return emit({id,result:{}});
  if (id==='ask') return finish(result.outcome.optionId==='yes'
    ? '명령 확인 완료\nHABLYU_RESULT done'
    : '명령 권한이 필요합니다.\nHABLYU_RESULT blocked permission testShell');
});
`, {mode:0o700});
  const {classic}=await start();
  const {id}=await classic('rooms',{body:{name,workspace},status:201});
  const path='rooms/'+id;
  await classic(path+'/settings',{body:{name,workspace,enabledAgents:['anti'],
    allowTestShell:true,nativeConfirmAccess:id}});
  const card=async runId=>{
    for (let i=0;i<120;i++) {
      const room=await classic(path);
      assert.equal(room.run.id,runId);
      assert.equal(room.run.status,'running',room.run.error||room.messages.at(-1)?.text);
      const pending=room.run.mcpPermissions?.[0];
      if (pending) {
        assert.equal(pending.kind,'shell');
        assert.equal(pending.tool,'git status -sb');
        assert.equal(pending.rememberable,true);
        return pending;
      }
      await delay(40);
    }
    assert.fail('No command prompt');
  };
  const first=await classic(path+'/message',{body:{mode:'work',text:'@안티 변경 확인'},status:202});
  const denied=await card(first.runId);
  const decide=(id,allow,remember=false,status=200)=>classic(path+'/mcp-permission',{body:{id,allow,remember},status});
  await decide(denied.id,false);
  const blocked=await finished(classic,path,first.runId,'blocked');
  assert.equal(blocked.run.error,'TASK_BLOCKED');
  assert.deepEqual(blocked.run.refusedRequests.map(r=>[r.request,r.reason]),[['git status -sb','user']]);
  const taskId=denied.taskId;
  assert.equal(blocked.tasks.find(t=>t.id===taskId).blockedNeed,'testShell');
  const next=await classic(path+'/retry-task',{body:{taskId},status:202});
  const again=await card(next.runId);
  assert.notEqual(again.id,denied.id);
  assert.equal(again.taskId,taskId);
  await decide(denied.id,true,false,409);
  await decide(again.id,false,true,400);
  await decide(again.id,true);
  const done=await finished(classic,path,next.runId);
  assert.equal(done.tasks.find(t=>t.id===taskId).status,'done');
  const approvals=runId=>done.messages.filter(m=>m.runId===runId)
    .flatMap(m=>m.trace||[]).filter(e=>e.kind==='approval').map(e=>e.label);
  assert.deepEqual(approvals(first.runId),['실행 거절']);
  assert.deepEqual(approvals(next.runId),['실행 허용']);
  assert.ok(!JSON.stringify(done).includes('git status -sb'));
});

test('an empty Antigravity answer after explicit shell denial ends without a second prompt', async t => {
  const {home,projects,start}=fixture(t);
  writeFileSync(join(home,'agy'), '#!' + process.execPath + '\n' + String.raw`
const fs=require('node:fs');
const emit=data=>console.log(JSON.stringify({jsonrpc:'2.0',...data}));
const sessionId='denied';
let prompt;
require('node:readline').createInterface({input:process.stdin}).on('line',line=>{
  const {id,method,result}=JSON.parse(line);
  if(method==='initialize')return emit({id,result:{agentCapabilities:{}}});
  if(method==='session/new')return emit({id,result:{sessionId}});
  if(method==='session/prompt'){
    fs.appendFileSync(process.env.HOME+'/events','prompt\n');
    if(prompt!==undefined)return emit({id,result:{stopReason:'end_turn'}});
    prompt=id;
    return emit({method:'session/request_permission',id:'ask',params:{sessionId,
      toolCall:{kind:'execute',rawInput:{CommandLine:'git status -sb',Cwd:process.cwd()}},
      options:[{kind:'allow_once',optionId:'yes'},{kind:'reject_once',optionId:'no'}]}});
  }
  if(method)return emit({id,result:{}});
  if(id==='ask'){
    fs.appendFileSync(process.env.HOME+'/events',result.outcome.optionId+'\n');
    emit({id:prompt,result:{stopReason:'end_turn'}});
  }
});
`,{mode:0o700});
  const {classic}=await start();
  const {id}=await classic('rooms',{body:{name:'Empty denial',workspace:projects[0].root},status:201});
  const path='rooms/'+id;
  const {runId}=await classic(path+'/message',{body:{mode:'work',text:'@안티 변경 확인'},status:202});
  for(let i=0;i<120;i++){
    const room=await classic(path);
    assert.equal(room.run.id,runId);
    const card=room.run.mcpPermissions?.[0];
    if(card){
      assert.equal(card.kind,'shell');
      await classic(path+'/mcp-permission',{body:{id:card.id,allow:false,remember:false}});
      const failed=await finished(classic,path,runId,'error');
      assert.equal(failed.run.error,'PERMISSION_REQUIRED');
      assert.equal(readFileSync(join(home,'events'),'utf8'),'prompt\nno\n');
      return;
    }
    await delay(40);
  }
  assert.fail('Expected a command prompt');
});

test('full access authorizes only current local shell requests, including a retried task', async t => {
  const {home,projects,start}=fixture(t);
  const workspace=projects[0].root, name='Local shell';
  const commandFile=join(home,'mock-command');
  writeFileSync(join(home,'agy'), '#!' + process.execPath + '\n' + String.raw`
const fs=require('node:fs');
const sessionId='test-shell';
const emit=data=>console.log(JSON.stringify({jsonrpc:'2.0',...data}));
let prompt;
function finish(text){
  emit({method:'session/update',params:{sessionId,update:{
    sessionUpdate:'agent_message_chunk',content:{type:'text',text}
  }}});
  emit({id:prompt,result:{stopReason:'end_turn'}});
}
require('node:readline').createInterface({input:process.stdin}).on('line',line=>{
  const {id,method,params,result}=JSON.parse(line);
  if(method==='initialize')return emit({id,result:{agentCapabilities:{}}});
  if(method==='session/new')return emit({id,result:{sessionId}});
  if(method==='session/prompt'){
    prompt=id;
    if(JSON.stringify(params).includes('requiredCheckIds'))return finish('{"message":"검사 결과 확인","verdict":"PASS","checks":[{"id":"execute","status":"passed","evidence":"result.txt:1"}]}');
    const rawInput={CommandLine:fs.readFileSync(process.env.HOME+'/mock-command','utf8'),Cwd:process.cwd()};
    return emit({method:'session/request_permission',id:'execute',params:{sessionId,
      toolCall:{kind:'execute',toolCallId:'task',rawInput},
      options:[{kind:'allow_once',optionId:'yes'},{kind:'reject_once',optionId:'no'}]}});
  }
  if(method)return emit({id,result:{}});
  if(id==='execute'){
    fs.appendFileSync(process.env.HOME+'/mock-decisions',result.outcome.optionId+'\n');
    return finish(result.outcome.optionId==='yes'
      ? '확인 완료\nHABLYU_RESULT done'
      : '실행 거절\nHABLYU_RESULT blocked permission testShell');
  }
});
`,{mode:0o700});
  const {classic}=await start();
  const {id}=await classic('rooms',{body:{name,workspace},status:201});
  const path='rooms/'+id;
  await classic(path+'/settings',{body:{name,workspace,enabledAgents:['anti'],
    fullAccess:true,allowTestShell:true,nativeConfirmAccess:id}});
  const send=async command=>{
    writeFileSync(commandFile,command);
    return classic(path+'/message',{body:{mode:'work',text:'@안티 변경 확인'},status:202});
  };
  const first=await send('git status -sb');
  const done=await finished(classic,path,first.runId);
  assert.ok(done.messages.some(m=>m.trace?.some(e=>e.label==='전체 권한으로 명령 실행')));
  const denied=await send('sudo echo blocked');
  const blocked=await finished(classic,path,denied.runId,'blocked');
  assert.equal(blocked.run.error,'TASK_BLOCKED');
  const taskId=blocked.tasks.find(t=>t.runId===denied.runId && t.blockedNeed==='testShell').id;
  writeFileSync(commandFile,'cargo test --locked');
  const next=await classic(path+'/retry-task',{body:{taskId},status:202});
  const retried=await finished(classic,path,next.runId);
  assert.equal(retried.tasks.find(t=>t.id===taskId).status,'done');
  assert.equal(readFileSync(join(home,'mock-decisions'),'utf8'),'yes\nno\nyes\n');
  const external=await send('/usr/bin/open https://example.test/');
  for(let i=0;i<100;i++){
    const room=await classic(path);
    assert.equal(room.run.id,external.runId);
    const card=room.run.mcpPermissions?.[0];
    if(card){
      assert.equal(card.tool,'/usr/bin/open https://example.test/');
      await classic(path+'/mcp-permission',{body:{id:card.id,allow:false,remember:false}});
      await finished(classic,path,external.runId,'blocked');
      return;
    }
    await delay(40);
  }
  assert.fail('Expected a prompt for an external browser launch');
});

test('a team that needs clarification does not allocate an isolated checkout or merge', async t => {
  const {home,projects,start} = fixture(t);
  const workspace=projects[0].root;
  const settings={workspace,name:'격리 전 질문'};
  writeFileSync(join(home,'claude'), `#!/bin/sh
case "$*" in
  "auth status --json") echo '{"loggedIn":true}';;
  *--json-schema*)
    /bin/cat >/dev/null
    case "$*" in
      *'"action"'*) echo '{"type":"result","structured_output":{"action":"team","write":true,"message":"함께 처리합니다."}}';;
      *) echo '{"type":"result","structured_output":{"message":"사용자 결정 필요","questions":["대상은 무엇인가요?"],"tasks":[]}}';;
    esac;;
  *) exit 4;;
esac
`, {mode:0o700});
  const {classic}=await start();
  const {id}=await classic('rooms',{body:settings,status:201});
  const path='rooms/'+id;
  await classic(path+'/settings',{body:{...settings,enabledAgents:['claude']}});
  const {runId}=await classic(path+'/message',{body:{mode:'auto',text:'그 부분을 팀에서 해줘',isolate:true},status:202});
  const room=await finished(classic,path,runId);
  assert.equal(room.run.awaitingReply,true);
  assert.equal(room.run.write,false);
  assert.equal(room.tasks.length,0);
  assert.deepEqual(readdirSync(workspace),[]);
});

test('automatic plan approval requires an explicit subset of the current visible selection', async t => {
  const send = await autoRoom(t);
  const tasks = ['first','second'].map(stepId => ({...autoWork.tasks[0],stepId,instruction:'Edit '+stepId}));
  // Attachments bypass the external-delivery shortcut and go straight to the coordinator.
  const {room:{plan}} = await send('두 항목을 따로 계획해 줘.', [{...autoAnswer,action:'plan',tasks}],
    {document:'original-plan-input-48213'});
  assert.equal(plan.status, 'pending');
  const [first,second] = plan.tasks.map(task => task.id);
  const planSelection = {planId:plan.id,taskIds:[second]};
  const approve = {...autoAnswer,action:'approve',write:true,message:'두 번째만 실행합니다.'};
  for (const planTaskIds of [undefined, [], [second,second], [first], [first,second]]) {
    const {room,calls,content} = await send('두 번째만 진행해 줘.', [{...approve,planTaskIds}], {planSelection,expected:'error'});
    assert.deepEqual(calls.map(c=>c.stage),['decide']);
    assert.equal(room.plan.status,'pending');
    assert.equal(room.tasks.length,0);
    assert.equal(content,'original\n');
  }
  const {room,calls,content} = await send('두 번째만 진행해 줘.', [{...approve,planTaskIds:[second]}], {planSelection});
  assert.equal(room.plan.status,'approved');
  assert.deepEqual(room.tasks.map(task=>task.instruction),['Edit second']);
  assert.deepEqual(calls.map(c=>c.stage),['decide','write','review']);
  for (const call of calls.slice(1)) assert.match(call.prompt, /original-plan-input-48213/u);
  assertWorkspaceExecution(calls.slice(1));
  assert.equal(content,'original\nwritten\n');
});

test('team inspection reconciles only a scope conflict and never runs the post-edit command', async t => {
  const {classic, path, home, workspace, result} = await providerRoom(t, true);
  const plan = {message:'검토만 합니다.',tasks:[{agent:'claude',stepId:'audit',phase:'verify',scope:'workspace',
    title:'결과 확인',instruction:'result.js의 내용만 확인합니다.',dependsOn:[]}]};
  const report = {message:'결과 확인. 외부 배포는 보류했습니다.',verdict:'BLOCKED',findings:[],
    checks:[{id:'audit',status:'passed',evidence:'result.js:1 original'}]};
  const script = join(home, 'claude');
  writeFileSync(script, '#!' + process.execPath + '\n' + `
    const fs = require('node:fs');
    const home = process.env.HOME;
    if (process.argv.includes('auth')) { console.log('{"loggedIn":true}'); process.exit(0); }
    const prompt = fs.readFileSync(0,'utf8');
    const queue = JSON.parse(fs.readFileSync(home + '/queue','utf8'));
    const reply = queue.shift();
    fs.writeFileSync(home + '/queue', JSON.stringify(queue));
    fs.appendFileSync(home + '/audit', JSON.stringify({prompt, tools:process.argv[process.argv.indexOf('--tools')+1]})+'\\n');
    console.log(JSON.stringify({type:'result',structured_output:reply}));
  `);
  const id=path.split('/')[1];
  await classic(path+'/settings', {body:{name:'자동 작업',workspace,enabledAgents:['claude'],verifyCommand:'npm test',nativeConfirmAccess:id,allowTestShell:true}});
  async function turn(mode, replies, text) {
    writeFileSync(join(home,'queue'),JSON.stringify(replies));
    writeFileSync(join(home,'audit'),'');
    const {runId}=await classic(path+'/message',{body:{mode,text},status:202});
    const room=await finished(classic,path,runId);
    const calls=readFileSync(join(home,'audit'),'utf8').trim().split('\n').map(line=>JSON.parse(line));
    assert.ok(calls.every(c=>!c.tools.includes('Edit')));
    assert.equal(calls.length,replies.length);
    assert.equal(readFileSync(result,'utf8'),'original\n');
    return {room,calls};
  }
  const {room,calls}=await turn('team',[plan,report,{...report,verdict:'PASS',message:'검토 범위 확인 완료'}],'결과만 검토해 줘.');
  assert.ok(room.messages.some(m=>m.runId===room.run.id && m.reviewPassed===true));
  assert.match(calls[2].prompt,/scope_block/u);
  assert.equal(room.verifyCommand,'npm test');
  const retry=await turn('auto',[declineDirect,{...autoAnswer,action:'team',write:true},plan,plan],'협업해서 파일을 수정하고 확인해 줘.');
  assert.equal(retry.room.run.awaitingReply,true);
  assert.equal(retry.room.run.write,false);
  assert.equal(retry.calls[0].tools,'');
  assert.match(retry.calls[3].prompt,/직전 계획/u);
});
