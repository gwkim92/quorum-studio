import test from 'node:test';
import assert from 'node:assert/strict';
import { mkdtemp, symlink, rm, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { rankAgents, routeSteps } from '../lib/workflow-routing.js';
import { checkOutputs, outputPaths } from '../lib/output-checks.js';

test('자동 배정은 사용량과 최신 로그인 상태를 반영하며 정보가 없으면 기존 담당자를 유지한다', () => {
  const pool = ['codex','claude','anti'];
  const plan = [{agent:'codex',stepId:'code'}];
  assert.equal(routeSteps(plan,{},pool).steps[0].agent,'codex');
  const links = [{id:'codex',quota:[{remaining:4}]},{id:'claude',quota:[{remaining:97}]},{id:'anti',loggedIn:false}];
  assert.equal(routeSteps(plan,{},pool,links).steps[0].agent,'claude');
  links[1].quota[0].remaining=0;
  assert.deepEqual(rankAgents({},pool,links,'implement').map(s=>s.agent),['codex']);
  links[1].quota[0].resetAt = '2020-01-01T00:00:00Z';
  assert.equal(rankAgents({},pool,links,'implement').length,2);
});

test('검증 파일은 프로젝트 내부 일반 파일만 허용하고 빈 파일이나 링크를 거부한다', async t => {
  const root = await mkdtemp(join(tmpdir(),'quorum-output-'));
  t.after(()=>rm(root,{recursive:true,force:true}));
  for (const path of ['.env','../file','/tmp/path','.git/HEAD','./one','a/../b']) assert.throws(()=>outputPaths(path));
  await writeFile(join(root,'empty'),'');
  await writeFile(join(root,'one'),'good');
  await symlink(join(root,'one'),join(root,'link'));
  const report = await checkOutputs(root,['one','empty','link','missing']);
  assert.equal(report.ok,false);
  assert.deepEqual(report.files.map(f=>Boolean(f.error)),[false,true,true,true]);
});
