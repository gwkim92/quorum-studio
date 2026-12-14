import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { createInterface } from 'node:readline';
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { tmpdir } from 'node:os';
import { rustBinary } from './rust-binary.mjs';
export const binary = rustBinary('quorum-native');

export async function nativeServer(t, dir, flags = []) {
  const child = spawn(binary, ['run', join(dir, 'data'), join(dir, 'project'), ...flags], {
    cwd: dir, env: { HOME: dir, PATH: dir }, stdio: ['ignore','pipe','pipe'],
  });
  const exited = once(child, 'exit');
  const close = async () => { if (child.exitCode === null && !child.signalCode) child.kill(); await exited; };
  t.after(close);
  const [url] = await once(createInterface({input: child.stdout}), 'line', { signal: AbortSignal.timeout(5000) });
  const {origin, hash} = new URL(url);
  const api = async (path, body, status = 200) => {
    const res = await fetch(origin + '/api/' + path, {
      method: body ? 'POST' : 'GET', headers: {'x-quorum-auth': hash.slice(1), 'content-type':'application/json'},
      body: body ? JSON.stringify(body) : undefined,
    });
    const value = await res.json();
    assert.equal(res.status, status, value.error);
    return value;
  };
  async function until(predicate) {
    for (let i = 0; i < 150; i++) {
      const room = (await api('state')).rooms[0];
      if (predicate(room)) return room;
      await new Promise(resolve => setTimeout(resolve, 40));
    }
    assert.fail('native run did not reach expected state');
  }
  return { child, close, api, until, origin, headers: { "x-quorum-auth":hash.slice(1) } };
}

export function workspace(t) {
  const dir = mkdtempSync(join(tmpdir(), 'quorum-agents-'));
  t.after(() => rmSync(dir,{recursive:true,force:true}));
  mkdirSync(join(dir, 'project'));
  writeFileSync(join(dir,'project','.fixture'), 'normal');
  for (const [agent,command] of [['codex','codex'],['claude','claude'],['anti','agy']]) {
    const source = readFileSync(new URL('./fixtures/provider-cli.mjs', import.meta.url),'utf8')
      .replace('#!/usr/bin/env node', '#!' + process.execPath)
      .replace("const provider = basename(file, '.mjs');", "const provider = '" + agent + "';");
    writeFileSync(join(dir,command),source,{mode:0o700});
  }
  return dir;
}
