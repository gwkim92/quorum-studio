// The host fixture has an empty executable search path and a private HOME.
// A locally installed, explicitly pinned browser module requires no Node CLI.
import assert from 'node:assert/strict';
import {createHash} from 'node:crypto';
import {mkdtempSync,readFileSync,realpathSync,rmSync,symlinkSync,unlinkSync,writeFileSync} from 'node:fs';
import {tmpdir} from 'node:os';
import {join} from 'node:path';
import test from 'node:test';
import {fixture} from './rust-classic-fixture.mjs';

const sha=value=>createHash('sha256').update(value).digest('hex');
const installed=readFileSync(new URL(import.meta.resolve('markdown-it/browser')),'utf8');

test('the verified Markdown asset is frozen until restart and shares the host cache key',async t=>{
  const root=realpathSync(mkdtempSync(join(tmpdir(),'quorum-renderer-')));
  t.after(()=>rmSync(root,{recursive:true,force:true}));
  const path=join(root,'markdown-it.mjs');
  const approved=installed+'\n// verified release fixture\n';
  writeFileSync(path,approved,{mode:0o600});
  const f=fixture(t,{env:{QUORUM_MARKDOWN_IT_PATH:path,QUORUM_MARKDOWN_IT_SHA256:sha(approved)}});
  async function get(host,resource){
    const response=await fetch(new URL(resource,host.address));
    assert.equal(response.status,200,resource);
    assert.equal(response.headers.get('cache-control'),'no-store');
    return response.text();
  }
  const host=await f.start();
  const first=(await host.request('version',{key:null})).version;
  const html=await get(host,'/');
  assert.match(first,/^[a-f0-9]{12}$/);
  for(const name of ['app.js','styles.css']){
    assert.ok(html.includes('/'+name+'?v='+first));
    await get(host,'/'+name+'?v='+first);
  }
  for(const route of ['/classic/markdown-it.js','/markdown-it.js']){
    assert.equal(sha(await get(host,route)),sha(approved));
  }
  assert.equal(await get(host,'/classic/markdown.js'),readFileSync(new URL('../public/markdown.js',import.meta.url),'utf8'));
  writeFileSync(path,approved+'// unapproved change');
  assert.equal(sha(await get(host,'/classic/markdown-it.js')),sha(approved));
  await host.close();
  const changed=await f.start();
  const next=(await changed.request('version',{key:null})).version;
  assert.notEqual(first,next);
  assert.ok((await get(changed,'/')).includes('/app.js?v='+next));
  assert.equal(sha(await get(changed,'/classic/markdown-it.js')),sha(installed));
  await changed.close();
  unlinkSync(path);
  writeFileSync(join(root,'other'),approved,{mode:0o600});
  symlinkSync(join(root,'other'),path);
  const linked=await f.start();
  assert.equal((await linked.request('version',{key:null})).version,next);
  assert.equal(sha(await get(linked,'/classic/markdown-it.js')),sha(installed));
});
