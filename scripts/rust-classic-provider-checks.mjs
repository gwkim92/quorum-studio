// Exercise the installed host with the fixture's private HOME, projects and
// PATH. Only the mock providers below can receive prompts or status probes.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {readFileSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';

async function providers(t) {
  const {dir, home, projects, start} = fixture(t);
  const mock = (name, script) => writeFileSync(join(home, name), '#!/bin/sh\n' + script, {mode:0o700});
  mock('agy', String.raw`
    case "$*" in
      models) printf 'WARNING:  Could not retrieve models\n';;
      *) exit 1;;
    esac`);
  mock('codex', String.raw`
    case "$*" in
      "login status") printf '%s\n' 'Logged in using ChatGPT' 'Optional integration not logged in' >&2; exit 0;;
      "app-server "*) ;;
      *) exit 1;;
    esac
    while IFS= read -r row; do
      case "$row" in
        *'"method":"initialize"'*) echo '{"id":1,"result":{}}';;
        *'"method":"initialized"'*) ;;
        *'"method":"config/read"'*) echo '{"id":2,"result":{"config":{"model":"codex-demo"}}}';;
        *'"method":"model/list"'*) echo '{"id":3,"result":{"data":[{"id":"codex-demo","supportedReasoningEfforts":[{"reasoningEffort":"high"}]}]}}';;
        *'"method":"account/read"'*) echo '{"id":4,"result":{"account":null}}';;
        *'"method":"thread/start"'*) echo '{"id":2,"result":{"thread":{"id":"thread"},"model":"codex-demo"}}';;
        *'"method":"turn/start"'*)
          printf '%s\n' "$row" >> "$HOME/turns"
          echo '{"method":"item/agentMessage/delta","params":{"threadId":"thread","delta":"done"}}'
          echo '{"method":"turn/completed","params":{"threadId":"thread","turn":{"status":"completed"}}}';;
        *) exit 1;;
      esac
    done`);
  mock('claude', String.raw`
    case "$*" in
      "auth status --json") echo '{"loggedIn":true}';;
      "--print --input-format stream-json "*)
        IFS= read -r first || exit 1
        echo init >> "$HOME/discovery"
        if [ -n "$CLAUDE_CONFIG_DIR" ]; then
          echo '{"type":"control_response","response":{"request_id":"1","subtype":"success","response":{"models":[{"value":"sonnet","supportedEffortLevels":["max"]}]}}}'
        else
          echo '{"type":"control_response","response":{"request_id":"1","subtype":"success","response":{"models":[{"value":"default","resolvedModel":"claude-demo"},{"value":"sonnet","resolvedModel":"claude-demo","supportsEffort":false},{"value":"demo@v1","supportedEffortLevels":["medium"]},{"value":"demo+v2","supportedEffortLevels":[]}]}}}'
        fi
        IFS= read -r second || exit 0
        echo usage >> "$HOME/discovery"
        echo '{"type":"control_response","response":{"request_id":"2","subtype":"success","response":{}}}';;
      "--print --verbose "*)
        /bin/cat >/dev/null
        printf '%s\n' "$*" >> "$HOME/turns"
        echo 'API Error: 429 Too Many Requests' >&2
        # The host stops this program at the first failure row, so take the file away before that.
        if /bin/mv "$HOME/first" "$HOME/spent" 2>/dev/null; then /bin/cat "$HOME/spent"
        else /bin/cat "$HOME/answer"; fi;;
      *) exit 1;;
    esac`);
  const {classic} = await start();
  const name = 'Providers', workspace = projects[1].root;
  const lines = file => readFileSync(join(home, file), 'utf8').trim().split('\n');
  let calls = 0;
  async function send(agent, model, effort, answer = {result:'ok'}, expected = 'done') {
    writeFileSync(join(home, 'answer'), JSON.stringify({type:'result', ...answer}) + '\n');
    const room = await classic('rooms', {body:{name, workspace}, status:201});
    const path = 'rooms/' + room.id;
    await classic(path + '/settings', {body:{name, workspace, enabledAgents:[agent],
      preferredModels:{[agent]:model}, preferredEfforts:{[agent]:effort}, autoResumeOnLimit:false}});
    await classic(path + '/message', {body:{text:'문서 확인', mode:'discuss'}, status:202});
    for (let i = 0; i < 120; i++) {
      const record = await classic(path);
      if (['done','error'].includes(record.run?.status)) {
        assert.equal(record.run.error || record.run.status, expected);
        const turns = lines('turns');
        assert.equal(turns.length, ++calls);
        return turns.at(-1);
      }
      await delay(25);
    }
    assert.fail('No provider turn result');
  }
  const stored = id => {
    const store = createHash('sha256').update(workspace).digest('hex');
    const {rooms} = JSON.parse(readFileSync(join(dir, 'projects', store, 'native-rooms.json'), 'utf8'));
    return rooms.find(room => room.id === id).nativeRun;
  };
  return {send, classic, lines, home, workspace, stored};
}

test('status warnings, discovered model IDs and per-profile efforts survive room dispatch', async t => {
  const {send, classic, lines} = await providers(t);
  const [anti, claude, codex] = await classic('connections?details=yes&refresh=yes');
  assert.equal(anti.loggedIn, null);
  assert.equal(anti.availableModels, undefined);
  assert.equal(codex.loggedIn, true);
  assert.deepEqual(claude.availableModels.map(m => m.id), ['claude-demo','demo@v1','demo+v2']);
  assert.equal(claude.availableModels[0].supportsEffort, false);
  assert.doesNotMatch(await send('claude', 'sonnet', 'max'), /--effort/);
  assert.doesNotMatch(await send('claude', '', 'max'), /--effort/);
  assert.match(await send('claude', 'demo@v1', 'medium'), /--model demo@v1 --effort medium/);
  const flags = await send('claude', 'demo+v2', 'max');
  assert.match(flags, /--model demo\+v2/);
  assert.doesNotMatch(flags, /--effort/);
  assert.equal(JSON.parse(await send('codex', 'codex-demo', 'max')).params.effort, undefined);
  assert.equal(JSON.parse(await send('codex', '', 'high')).params.effort, 'high');
  assert.deepEqual(lines('discovery'), ['init','usage']);
  const {profile} = await classic('accounts/claude/profiles', {body:{name:'Team'},status:201});
  await classic('accounts/claude/activate', {body:{profileId:profile.id}});
  assert.match(await send('claude', 'sonnet', 'max'), /--effort max/);
  assert.deepEqual(lines('discovery'), ['init','usage','init']);
});

test('direct dispatch checks model support and ignores stale stderr after a typed failure', async t => {
  const {send, lines} = await providers(t);
  assert.doesNotMatch(await send('claude', 'demo@v1', 'high'), /--effort/);
  assert.deepEqual(lines('discovery'), ['init']);
  for (const [failure, expected] of [
    [{result:'connect ECONNREFUSED 127.0.0.1:1429'}, 'PROVIDER_ERROR'],
    [{result:'Request failed: disk quota exceeded'}, 'PROVIDER_ERROR'],
    [{api_error_status:401,error:'authentication_failed',result:'Invalid API key, unable to check quota'}, 'LOGIN_REQUIRED'],
  ]) {
    await send('claude', 'sonnet', '', {is_error:true,...failure}, expected);
  }
  await send('claude', 'sonnet', '', {is_error:true,api_error_status:429}, 'QUOTA_LIMIT');
});

test('a briefly overloaded provider is asked again and a lasting failure keeps its words', async t => {
  const {classic, lines, home, workspace, stored} = await providers(t);
  const rows = (file, ...list) => writeFileSync(join(home, file), list.map(row => JSON.stringify(row) + '\n').join(''));
  const room = await classic('rooms', {body:{name:'Busy', workspace}, status:201});
  const path = 'rooms/' + room.id;
  async function ask(status) {
    await classic(path + '/message', {body:{text:'@클로 문서 확인', mode:'discuss'}, status:202});
    let view;
    for (const end = Date.now() + 40000; Date.now() < end; await delay(50)) {
      view = await classic(path);
      if (view.run?.status === status) return view;
      assert.notEqual(view.run?.status, status === 'done' ? 'error' : 'done');
    }
    assert.fail('No provider turn result: ' + JSON.stringify(view.run));
  }

  rows('first', {type:'result', is_error:true, api_error_status:529, result:'API Error: 529 Overloaded'});
  rows('answer', {type:'result', result:'확인했습니다.'});
  const answered = await ask('done');
  assert.equal(answered.messages.at(-1).text, '확인했습니다.');
  assert.deepEqual(answered.messages.at(-1).trace.map(row => [row.kind, row.label]), [['waiting','다시 시도']]);
  assert.equal(lines('turns').length, 2);

  // The CLI has already waited for a minute by itself, so the host does not.
  rows('answer',
    {type:'system', subtype:'api_retry', attempt:9, retry_delay_ms:60000, error_status:null, error:'server_error'},
    {type:'assistant', error:'server_error', message:{content:[{type:'text', text:'API Error: Unable to connect to API (ENOTFOUND)'}]}});
  const failed = await ask('error');
  assert.equal(failed.run.error, 'OFFLINE');
  assert.match(failed.messages.at(-1).text, /인터넷 연결을 확인/);
  assert.equal(lines('turns').length, 3);
  assert.equal(stored(room.id).steps.at(-1).errorDetail, 'API Error: Unable to connect to API (ENOTFOUND)');
});
