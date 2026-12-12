import assert from 'node:assert/strict';
import { randomUUID } from 'node:crypto';
import { fileURLToPath } from 'node:url';
import { join } from 'node:path';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { promisify } from 'node:util';
import { execFile } from 'node:child_process';
import test from 'node:test';
import { blenderPreview, openBlenderPreview } from '../lib/blender-preview.js';
import { localMcpPresets } from '../lib/mcp-health.js';

const root = fileURLToPath(new URL('../', import.meta.url));
const preset = localMcpPresets(root).find(p => p.name === 'blender');
const config = { roomId: randomUUID(), writable: true, installed: true, servers: [preset] };

test('Blender preview uses a distinct room and the local preset for each writable turn', () => {
  const first = blenderPreview(config);
  const second = blenderPreview({ ...config, roomId: randomUUID() });
  assert.notEqual(first.roomId, second.roomId);
  assert.ok(first.instruction.includes(first.roomId));
  assert.ok(!second.instruction.includes(first.roomId));
  assert.ok(first.instruction.includes('quorum_preview'));
  assert.equal(first.bin, join(root, 'scripts/blender-bin'));
});

test('read-only, missing, disabled, remote and unrelated servers cannot start a viewer', async () => {
  for (const overrides of [
    { writable: false }, { installed: false }, { roomId: '../other' }, { servers: [] },
    { servers: [{ ...preset, enabled: false }] }, { servers: [{ ...preset, transport: 'http' }] },
    { servers: [{ ...preset, command: '/custom/tool' }] },
  ]) assert.equal(blenderPreview({ ...config, ...overrides }), null);
  assert.equal(await openBlenderPreview('../other'), null);
  assert.equal(await openBlenderPreview(randomUUID()), null);
});

test('background wrapper preserves arguments and skips interactive, inspection and opt-out runs', { skip: process.platform === 'win32' }, async t => {
  const dir = await mkdtemp(join(tmpdir(), 'preview wrapper '));
  t.after(() => rm(dir, { recursive: true, force: true }));
  const src = await readFile(join(root, 'scripts/blender-bin/blender'), 'utf8');
  const stub = join(dir, 'blender');
  await writeFile(stub, src.replace('exe=/Applications/Blender.app/Contents/MacOS/Blender', 'exe=/bin/echo'), { mode: 0o755 });
  const run = async (args, extra = {}) => (await promisify(execFile)(stub, args, {
    env: { PATH: '/bin:/usr/bin', QUORUM_BLENDER_ROOM: config.roomId, ...extra },
  })).stdout.trim();
  assert.match(await run(['-b', '-P', 'a b.py']), /^-P .*blender-preview\.py -b -P a b\.py$/u);
  assert.equal(await run(['--background', '--version']), '--background --version');
  assert.equal(await run(['-P', 'test.py', '--', '-b']), '-P test.py -- -b');
  assert.equal(await run(['-b', '-P', 'a.py'], { QUORUM_BLENDER_PREVIEW: '0' }), '-b -P a.py');
});
