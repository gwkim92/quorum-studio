// Opt-in real-clock test, run with node --test scripts/rust-silent-recovery-checks.mjs.
// Each temporary project uses an offline CLI double. No provider account is read.
import assert from 'node:assert/strict';
import {execFileSync} from 'node:child_process';
import {existsSync, readFileSync, symlinkSync, writeFileSync} from 'node:fs';
import {join} from 'node:path';
import {test} from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';

async function silent(t, change) {
  const {home, projects, start} = fixture(t);
  const workspace = projects[0].root;
  const binary = execFileSync('/bin/sh', ['-c','command -v git'], {encoding:'utf8'}).trim();
  const git = (...args) => execFileSync(binary,args,{
    cwd: workspace, timeout:5000,
    env:{HOME:home,PATH:home,GIT_CONFIG_NOSYSTEM:'1',GIT_ALLOW_PROTOCOL:'',GIT_TERMINAL_PROMPT:'0'},
  });
  symlinkSync(binary, join(home, 'fixture-git'));
  // Git is invoked with a clean environment by the checkpoint code.
  writeFileSync(join(home, 'git'), '#!/bin/sh\nexec "${0%/*}/fixture-git" "$@"\n', {mode:0o700});
  git('init','-q','--initial-branch=fiture/local');
  writeFileSync(join(workspace, '.gitignore'), 'dist/\n');
  git('add','--','.gitignore');
  git('-c','user.name=Test','-c','user.email=local@example.invalid','commit','-qm','Initial fixture');
  execFileSync(join(home,'git'), ['rev-parse','--verify','HEAD'], {
    cwd:workspace,env:{GIT_CONFIG_NOSYSTEM:'1',GIT_CONFIG_GLOBAL:'/dev/null'},timeout:5000,
  });
  if (change) writeFileSync(join(home,'change'), '1');
  writeFileSync(join(home, 'claude'), String.raw`#!/bin/sh
case "$*" in
  "--version") echo "fixture 1.0.0" ;;
  "auth status --json") echo '{"loggedIn":true,"planTier":"max"}' ;;
  *Read,Glob,Grep,Edit,Write*)
    /bin/cat > "$HOME/prompt"
    echo "attempt" >> "$HOME/attempts"
    if [ ! -f "$HOME/first" ]; then
      /bin/cp "$HOME/prompt" "$HOME/first"
      if [ -f "$HOME/change" ]; then echo 'modified/' >> .gitignore; fi
      exec /bin/sleep 300
    fi
    echo "edit" >> output.txt
    printf '%s\n' '{"type":"result","session_id":"work","structured_output":{"message":"변경 완료","status":"done","reason":"none","need":""}}'
    ;;
  *Read,Glob,Grep*)
    /bin/cat >/dev/null
    printf '%s\n' '{"type":"result","session_id":"review","structured_output":{"message":"검사 결과 확인","verdict":"PASS","checks":[{"id":"execute","status":"passed","evidence":"result.txt:1"}]}}'
    ;;
  *) exit 2;;
esac
`, {mode:0o700});
  const {classic} = await start();
  const room = await classic('rooms',{body:{name:'무응답 확인',workspace},status:201});
  const path = 'rooms/' + room.id;
  const {runId} = await classic(path + '/message',{body:{text:'@클로 예시 파일 변경',mode:'work'},status:202});
  const started = Date.now();
  let delayed = false, result;
  while (Date.now() - started < 280000) {
    await delay(1000);
    result = await classic(path);
    assert.equal(result.run.id, runId);
    if (!delayed && result.run.progress?.claude?.health === 'delayed') {
      delayed = true;
      t.diagnostic('Delayed after ' + Math.round((Date.now()-started)/1000) + ' seconds');
    }
    if (['error','done','stopped'].includes(result.run.status)) break;
    if (Date.now()-started > 15000) assert.ok(existsSync(join(home,'first')));
  }
  t.diagnostic('Final status ' + result.run.status + ' after ' + Math.round((Date.now()-started)/1000) + ' seconds');
  assert.equal(result.run.status, change?'error':'done', result.run.error);
  assert.equal(readFileSync(join(home,'attempts'),'utf8'), 'attempt\n'.repeat(change?1:2));
  assert.equal(result.messages.filter(m=>m.author==='user').length,1);
  assert.equal(result.tasks[0].recoveries ?? 0,change?0:1);
  if (change) {
    assert.equal(readFileSync(join(workspace,'.gitignore'),'utf8'),'dist/\nmodified/\n');
    assert.ok(!existsSync(join(workspace,'output.txt')));
  } else {
    assert.match(readFileSync(join(home,'prompt'),'utf8'),/이미 한 작업/u);
    assert.equal(readFileSync(join(workspace,'output.txt'),'utf8'),'edit\n');
    assert.equal(result.messages.filter(m=>m.text?.includes('같은 단계에서 한 번 다시 연결')).length,1);
  }
  assert.ok(delayed);
}

test('real-time silent workflow recovery', {concurrency:true,timeout:295000}, async t=>{
  await Promise.all([
    t.test('the same agent resumes the silent step exactly once',sub=>silent(sub,false)),
    t.test('changing a hidden file suppresses replay',sub=>silent(sub,true)),
  ]);
});
