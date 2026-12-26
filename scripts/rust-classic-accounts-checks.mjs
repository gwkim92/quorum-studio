// The installed host sees only a temporary HOME and PATH. Each mock uses
// shell builtins so no provider program, credential store or network is used.
import assert from 'node:assert/strict';
import {createHash, randomBytes, randomUUID} from 'node:crypto';
import {existsSync, mkdirSync, mkdtempSync, readFileSync, readlinkSync, rmSync, symlinkSync, writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import test from 'node:test';
import {setTimeout as delay} from 'node:timers/promises';
import {fixture} from './rust-classic-fixture.mjs';

const save=(file,value)=>writeFileSync(file,JSON.stringify(value),{mode:0o600});
const find=(rows,id)=>rows.find(row=>row.id===id);

function mock(home,name,script){
  writeFileSync(join(home,name),'#!/bin/sh\n'+
    // The allowance of agy is asked after its models and has its own limit.
    `if [ -f "$HOME/slow-${name}" ]; then [ "$2" != "/usage" ] || exit 99; exec /bin/sleep 20; fi\n`+
    'if [ "$1" = "--version" ]; then printf "%s\\n" "fixture 1.2.3"; exit 0; fi\n'+
    script+'\nexit 99\n',{mode:0o700});
}

function mockProviders(home){
  mock(home,'agy',String.raw`
    case "$*" in
      models) printf 'gemini-demo\tDemo\n'; exit 0;;
      "--print /usage --output-format json --print-timeout 8s")
        printf '%s\n' '{"status":"SUCCESS","response":"Gemini Models\tWeekly Limit Remaining\t75%"}'
        exit 0;;
    esac
  `);
  mock(home,'gh',String.raw`
    if [ "$*" = "auth status" ]; then
      printf '%s\n' 'github.com' '  Logged in to github.com account example-test (keyring)' '  - Active account: true' '  - Token: private-fixture'
      exit 0
    fi
  `);
  mock(home,'claude',String.raw`
    case "$*" in
      "auth status --json")
        if [ -z "$CLAUDE_CONFIG_DIR" ]; then
          printf '%s\n' '{"loggedIn":true,"planTier":"max","email":"default@example.org","token":"private-fixture"}'
        elif [ -f "$CLAUDE_CONFIG_DIR/verified" ]; then
          printf '%s\n' '{"loggedIn":true,"planTier":"pro","email":"named@example.org"}'
        else
          printf '%s\n' '{"loggedIn":false}'
          exit 1
        fi
        exit 0;;
      "auth login")
        [ -n "$CLAUDE_CONFIG_DIR" ] || exit 99
        printf '%s\n' 'https://claude.ai.invalid/oauth/authorize?state=private-fixture' 'https://claude.ai/oauth/authorize?state=test'
        IFS= read -r code || exit 99
        [ "$code" = "testing-1234" ] || exit 99
        printf 'ok' > "$CLAUDE_CONFIG_DIR/verified"
        exit 0;;
      "--print --input-format stream-json "*)
        IFS= read -r init || exit 99
        printf '%s\n' '{"type":"control_response","response":{"request_id":"1","subtype":"success","response":{"models":[{"value":"demo"}]}}}'
        IFS= read -r usage || exit 99
        printf '%s\n' '{"type":"control_response","response":{"request_id":"2","subtype":"success","response":{"rate_limits_available":true,"rate_limits":{"five_hour":{"utilization":32}}}}}'
        exit 0;;
    esac
  `);
  mock(home,'codex',String.raw`
    case "$*" in
      "login status")
        if [ -f "$HOME/codex-offline" ]; then
          printf '%s\n' 'Not logged in' >&2
          exit 1
        fi
        printf '%s\n' 'Logged in using ChatGPT' >&2
        exit 0;;
      "app-server --listen stdio://"*)
        if [ -f "$HOME/slow-server" ]; then exec /bin/sleep 20; fi
        while IFS= read -r row; do
          case "$row" in
            *'"method":"initialize"'*) printf '%s\n' '{"id":1,"result":{}}';;
            *'"method":"initialized"'*) ;;
            *'"method":"config/read"'*) printf '%s\n' '{"id":2,"result":{"config":{"model":"demo","private":"private-fixture"}}}';;
            *'"method":"model/list"'*) printf '%s\n' '{"id":3,"result":{"data":[{"id":"demo","isDefault":true}]}}';;
            *'"method":"account/read"'*) printf '%s\n' '{"id":4,"result":{"account":{"type":"chatgpt","planType":"plus","token":"private-fixture"}}}';;
            *'"method":"account/rateLimits/read"'*) printf '%s\n' '{"id":5,"result":{"rateLimits":{"primary":{"windowDurationMins":300,"usedPercent":87}}}}';;
            *) exit 99;;
          esac
        done
        exit 0;;
    esac
  `);
}

test('classic account endpoints require a browser grant and blank settings never imply a login',async t=>{
  const {start,home}=fixture(t);
  const {classic}=await start();
  for(const path of ['accounts','connections','billing','gh/accounts']){
    const denied=await classic(path,{key:null,status:401});
    assert.equal(denied.localAuthRequired,true);
  }
  await classic('accounts/claude/profiles',{body:{name:'unused'},key:null,status:401});
  const settings=await classic('accounts');
  assert.equal(settings.anti.supported,false);
  assert.deepEqual(settings.anti.profiles,[]);
  for(const [provider,command] of [['codex','codex login'],['claude','claude auth login']]){
    assert.equal(settings[provider].active,'default');
    assert.equal(settings[provider].profiles.length,1);
    assert.equal(settings[provider].profiles[0].loginCommand,command);
    assert.equal(settings[provider].profiles[0].active,true);
  }
  const rows=await classic('connections?refresh=yes');
  assert.deepEqual(rows.map(r=>r.id),['anti','claude','codex']);
  for(const row of rows){
    assert.equal(row.installed,false);
    assert.equal(row.loggedIn,false);
    assert.equal(row.version,'');
    assert.equal(row.installAvailable,true);
  }
  assert.deepEqual(await classic('gh/accounts'),{available:false,accounts:[]});
  assert.deepEqual((await classic('billing')).entries,{});
  assert.equal(existsSync(join(home,'.quorum-native','profiles','profiles.json')),false);
});

// The network and the installer are both scripts in temporary folders.
test('a newer Claude Code is offered with the details and one request installs exactly that version',async t=>{
  const tools=mkdtempSync(join(tmpdir(),'quorum-update-'));
  t.after(()=>rmSync(tools,{recursive:true,force:true}));
  const curl=join(tools,'curl');
  writeFileSync(curl,`#!/bin/sh\nprintf 'x' >> '${tools}/asked'\nprintf '2.1.10\\n'\n`,{mode:0o700});
  const {home,start}=fixture(t,{env:{QUORUM_TEST_CURL:curl}});
  const versions=join(home,'.local/share/claude/versions'), link=join(home,'.local/bin/claude');
  mkdirSync(versions,{recursive:true});
  mkdirSync(join(home,'.local/bin'));
  writeFileSync(join(versions,'2.1.9'),String.raw`#!/bin/sh
    V="$HOME/.local/share/claude/versions"
    if [ "$1" = "--version" ]; then echo "2.1.9 (Claude Code)"; exit 0; fi
    [ "$1" = "install" ] || exit 99
    echo "$*" >> "$HOME/installed"
    printf '#!/bin/sh
[ "$1" = "--version" ] || exit 99
echo "%s (Claude Code)"
' "$2" > "$V/$2"
    /bin/chmod 700 "$V/$2"
    /bin/ln -sfn "$V/$2" "$HOME/.local/bin/claude"
    [ ! -f "$HOME/broken" ]
  `,{mode:0o700});
  symlinkSync(join(versions,'2.1.9'),link);
  const asked=()=>existsSync(join(tools,'asked'))?readFileSync(join(tools,'asked'),'utf8').length:0;
  const {classic}=await start();
  const row=async query=>find(await classic('connections'+query),'claude');
  const plain=await row('?refresh=yes');
  assert.deepEqual([plain.version,plain.update,asked()],['2.1.9',undefined,0]);
  await classic('accounts/claude/update',{body:{},status:409});
  assert.deepEqual((await row('?details=yes')).update,{version:'2.1.10'});
  assert.deepEqual((await row('')).update,{version:'2.1.10'});
  await classic('accounts/claude/update',{body:{},key:null,status:401});
  for(const [path,body] of [['claude',{version:'9.9.9'}],['codex',{}],['anti',{}]]) {
    await classic(`accounts/${path}/update`,{body,status:400});
  }
  assert.equal(existsSync(join(home,'installed')),false);
  writeFileSync(join(home,'broken'),'');
  const failed=await classic('accounts/claude/update',{body:{},status:400});
  assert.equal(failed.code,'UPDATE_FAILED');
  assert.equal(readlinkSync(link),join(versions,'2.1.9'));
  const still=await row('?details=yes&refresh=yes');
  assert.deepEqual([still.version,still.update],['2.1.9',{version:'2.1.10'}]);
  rmSync(join(home,'broken'));
  assert.deepEqual(await classic('accounts/claude/update',{body:{}}),{ok:true,agent:'claude',version:'2.1.10'});
  assert.equal(readFileSync(join(home,'installed'),'utf8'),'install 2.1.10\ninstall 2.1.10\n');
  // Read again without a wish for it: what was kept about the old program is gone.
  const done=await row('');
  assert.deepEqual([done.version,done.update],['2.1.10',undefined]);
  await classic('accounts/claude/update',{body:{},status:409});
  assert.equal(asked(),1);
});

test('connection strip uses actual CLI states and detail requests expose only selected fields',async t=>{
  const {home,start}=fixture(t);
  mockProviders(home);
  const {classic}=await start();
  const rows=await classic('connections');
  assert.equal(rows.length,3);
  for(const row of rows){
    assert.equal(row.installed,true);
    assert.equal(row.loggedIn,true);
    assert.equal(row.version,'1.2.3');
    assert.equal(row.connectionIssue,undefined);
    assert.equal(row.quota,undefined);
    assert.equal(row.account,undefined);
  }
  const details=await classic('connections?details=yes');
  assert.deepEqual(details.map(r=>r.quota[0].remaining),[75,68,13]);
  assert.equal(find(details,'anti').availableModels[0].id,'gemini-demo');
  assert.equal(find(details,'claude').profiles[0].email,'default@example.org');
  assert.equal(find(details,'codex').account.plan,'plus');
  assert.equal(find(details,'codex').defaultModel.id,'demo');
  assert.doesNotMatch(JSON.stringify(details),/private-fixture/);
  assert.deepEqual(await classic('gh/accounts'),{available:true,accounts:[{host:'github.com',account:'example-test',active:true}]});
  writeFileSync(join(home,'codex-offline'),'test');
  const refreshed=await classic('connections?details=yes&agent=codex&refresh=yes');
  assert.deepEqual(refreshed.map(r=>r.loggedIn),[true,true,false]);
  assert.equal(find(refreshed,'codex').account,undefined);
  assert.equal(find(refreshed,'codex').quota,undefined);
});

// Every program answers later than the 8 seconds that a check waits. The
// hosts wait side by side.
test('a check that runs out of time shows the last known state and is asked again without a refresh',async t=>{
  const slow=(home,names,on)=>names.forEach(name=>{
    const flag=join(home,'slow-'+name);
    if(on)writeFileSync(flag,'');else rmSync(flag);
  });
  const patience=30_000, query='connections?details=yes';
  async function known(){
    const {home,start}=fixture(t);
    mockProviders(home);
    const {classic}=await start();
    const good=await classic(query,{patience});
    const names=['agy','claude','codex'];
    slow(home,names,true);
    const late=await classic(query+'&refresh=yes',{patience});
    for(const [i,row] of late.entries()){
      assert.deepEqual([row.late,row.loggedIn,row.connectionIssue,row.quota],[true,true,undefined,undefined],row.id);
      for(const field of ['version','account','defaultModel','availableModels'])assert.deepEqual(row[field],good[i][field],row.id+' '+field);
    }
    assert.equal(find(late,'claude').profiles[0].email,'default@example.org');
    assert.deepEqual(await classic(query),late);
    slow(home,names,false);
    await delay(5100);
    assert.deepEqual(await classic(query,{patience}),good);
  }
  async function unknown(){
    const {home,start}=fixture(t);
    mockProviders(home);
    const {classic}=await start();
    const names=['agy','claude','server'];
    slow(home,names,true);
    const late=await classic(query,{patience});
    assert.deepEqual(late.map(row=>[row.late,row.loggedIn,row.connectionIssue]),
      [[true,null,undefined],[true,null,undefined],[true,true,'codex-start']]);
    for(const row of late)assert.equal(row.account?.email,undefined);
    slow(home,names,false);
    await delay(5100);
    const rows=await classic(query,{patience});
    assert.deepEqual(rows.map(row=>[row.late,row.loggedIn,row.quota.length>0]),Array(3).fill([undefined,true,true]));
  }
  // A decision of the host sees that nothing answered, whatever was known.
  async function decided(){
    const {home,start}=fixture(t);
    mockProviders(home);
    const {classic}=await start();
    const good=await classic('connections',{patience});
    assert.deepEqual(good.map(row=>row.loggedIn),[true,true,true]);
    slow(home,['agy','claude','codex'],true);
    const {checks}=await classic('doctor',{patience});
    assert.deepEqual(checks.slice(-3),good.map(({id})=>({label:id,status:'warn',detail:'확인이 늦어지고 있습니다.'})));
  }
  await Promise.all([known(),unknown(),decided()]);
});

async function poll(classic,body,done){
  for(let n=0;n<60;n++){
    const result=await classic('accounts/claude/login/status',{body});
    if(done(result))return result;
    await delay(25);
  }
  assert.fail('mock login did not reach expected state');
}

test('classic profile selection, isolated login, persistence and non-destructive removal',async t=>{
  const {home,start,auth,device}=fixture(t);
  mockProviders(home);
  const id=randomUUID(),secret=randomBytes(32).toString('base64url');
  const tokenHash=createHash('sha256').update(secret).digest('hex');
  const second='qa1.'+id+'.'+secret;
  save(auth,{version:1,devices:[device,{kind:'browser',id,tokenHash}]});
  const {classic,close}=await start();
  const created=await classic('accounts/claude/profiles',{body:{name:'Team'},status:201});
  const {id:profileId,dir}=created.profile;
  assert.equal(created.accounts.claude.active,'default');
  assert.equal(dir,join(home,'private host','profiles',profileId));
  assert.equal(created.profile.managed,true);
  const profile='accounts/claude/profiles/'+profileId;
  await classic('accounts/claude/profiles',{body:{name:'team'},status:409});
  await classic('accounts/codex/activate',{body:{profileId},status:404});
  const before=find(await classic('connections?details=yes'),'claude');
  assert.equal(find(before.profiles,profileId).loggedIn,false);
  const job=await classic('accounts/claude/login',{body:{profileId}});
  const body={profileId,sessionId:job.sessionId};
  assert.equal(job.status,'pending');
  await classic('accounts/claude/login/status',{body,key:second,status:409});
  const ready=await poll(classic,body,row=>row.acceptsCode);
  assert.equal(ready.url,'https://claude.ai/oauth/authorize?state=test');
  const accepted=await classic('accounts/claude/login/code',{body:{...body,code:'testing-1234'}});
  assert.equal(accepted.url,'');
  assert.equal(accepted.submitted,true);
  await poll(classic,body,row=>row.status==='done');
  await classic(profile+'/rename',{body:{name:'Studio'}});
  const selected=await classic('accounts/claude/activate',{body:{profileId}});
  assert.equal(selected.accounts.claude.active,profileId);
  assert.equal(selected.profile.name,'Studio');
  await classic(profile+'/delete',{body:{},status:409});
  await close();
  const {classic:resumed}=await start();
  const active=find(await resumed('connections?details=yes'),'claude');
  assert.deepEqual(active.profile,{id:profileId,name:'Studio'});
  assert.equal(active.account.email,'named@example.org');
  assert.equal(find(active.profiles,'default').email,'default@example.org');
  await resumed('accounts/claude/activate',{body:{profileId:'default'}});
  const removed=await resumed(profile+'/delete',{body:{}});
  assert.equal(removed.removed.dir,dir);
  assert.equal(removed.accounts.claude.profiles.length,1);
  assert.equal(readFileSync(join(dir,'verified'),'utf8'),'ok');
});

test('classic account form can attach an existing private config and refuses host and project paths',async t=>{
  const {home,dir,projects,start}=fixture(t);
  const existing=join(home,'legacy','.data','accounts','codex','f00d0111');
  mkdirSync(existing,{recursive:true,mode:0o700});
  const overlap=join(projects[0].root,'.data','accounts','codex','f00d0111');
  mkdirSync(overlap,{recursive:true,mode:0o700});
  const {classic}=await start();
  const path='accounts/codex/profiles';
  for(const protectedPath of [dir,projects[0].root,overlap]){
    const refused=await classic(path,{body:{name:'Blocked',dir:protectedPath},status:400});
    assert.equal(refused.code,'PROFILE_DIR');
  }
  const {profile}=await classic(path,{body:{name:'Existing',dir:existing},status:201});
  assert.equal(profile.dir,existing);
  assert.equal(profile.managed,false);
  assert.equal(profile.loginCommand,"CODEX_HOME='"+existing+"' codex login");
  await classic(path+'/'+profile.id+'/delete',{body:{}});
  assert.equal(existsSync(existing),true);
});

test('classic billing reads explicitly imported v1 metadata and updates one profile at a time',async t=>{
  const {dir,start}=fixture(t);
  const file=join(dir,'billing.json');
  const previous={mode:'monthly',dayOfMonth:31,note:'example'};
  save(file,{version:1,entries:{'codex:default':previous}});
  const {classic}=await start();
  const original=await classic('billing');
  assert.deepEqual(original.entries['codex:default'],previous);
  assert.match(original.portals.codex,/^https:\/\/chatgpt\.com\//);
  const body={agent:'claude',profileId:'default',mode:'date',date:'2028-02-29'};
  await classic('billing',{body:{...body,date:'2027-02-29'},status:400});
  const saved=await classic('billing',{body});
  assert.deepEqual(saved.entries['codex:default'],previous);
  assert.equal(saved.entries['claude:default'].date,body.date);
  const cleared=await classic('billing',{body:{agent:'claude',clear:true}});
  assert.deepEqual(cleared.entries,original.entries);
  assert.deepEqual(JSON.parse(readFileSync(file,'utf8')).entries,original.entries);
});

test('classic macOS notifications require a new enable gesture and preserve the language preference',async t=>{
  const {dir,start,token}=fixture(t,{env:{QUORUM_NO_OS_NOTIFY:'1'}});
  const file=join(dir,'preferences.json');
  const legacy={osNotify:true,locale:'en'};
  save(file,legacy);
  const {classic,address}=await start();
  const path='preferences/notify';
  await classic(path,{key:null,status:401});
  const pending={osNotify:true,nativeNotifyConsent:false,supported:false};
  assert.deepEqual(await classic(path),pending);
  assert.deepEqual(JSON.parse(readFileSync(file,'utf8')),legacy);
  await classic('preferences/locale',{body:{locale:'auto'}});
  assert.deepEqual(await classic(path),pending);
  await classic(path,{body:{osNotify:'true',nativeNotifyConsent:true},status:400});
  assert.deepEqual(await classic(path,{body:{osNotify:true,nativeNotifyConsent:'yes'}}),pending);

  // Exercise the same client path as the bell. Only the ephemeral host is reachable.
  const fetchLocal=globalThis.fetch;
  t.mock.method(globalThis,'fetch',async (path,options)=>{
    const url=new URL(path,address);
    assert.equal(url.origin,new URL(address).origin);
    return fetchLocal(url,options);
  });
  const {api,startNativeSession}=await import('../public/api-client.js?notification-fixture');
  assert.equal(await startNativeSession(token),true);
  assert.deepEqual(await api('/api/'+path,{osNotify:true}),pending);
  const consent={nativeNotifyConsent:true,nativeNotifyLocale:'ko'};
  const enabled=await api('/api/'+path,{osNotify:true},consent);
  assert.deepEqual(enabled,{...pending,nativeNotifyConsent:true});
  assert.deepEqual(JSON.parse(readFileSync(file,'utf8')),{osNotify:true,locale:'auto',...consent});
  await classic('preferences/locale',{body:{locale:'en'}});
  assert.deepEqual(await classic(path),enabled);
  assert.deepEqual(await api('/api/'+path,{osNotify:false},consent),{...pending,osNotify:false});
  assert.equal((await classic('preferences/locale')).locale,'en');
});
