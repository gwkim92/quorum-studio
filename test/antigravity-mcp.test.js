import assert from 'node:assert/strict';
import { mkdir, mkdtemp, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import test from 'node:test';
import { antigravityMcpServers } from '../lib/antigravity-mcp.js';

test('Antigravity layers personal and project MCP entries and preserves native transport fields', async t => {
  const root = await mkdtemp(join(tmpdir(), 'hablyu-mcp-'));
  t.after(() => rm(root, { recursive: true, force: true }));
  const repo = join(root, 'repo');
  const cwd = join(repo, 'src');
  const user = join(root, 'global.json');
  const fixture = async (path, mcpServers) => {
    await mkdir(dirname(path), { recursive: true });
    await writeFile(path, JSON.stringify({ mcpServers }));
  };
  await mkdir(join(repo, '.git'), { recursive: true });
  await fixture(user, {
    personal: { url: 'https://example.invalid/mcp', headers: { Header: 'fixture' } },
    shared: { command: 'global-command' },
    hidden: { command: 'global-hidden' },
  });
  await fixture(join(repo, '.agents/mcp_config.json'), {
    shared: { command: 'workspace-command', args: ['a'], env: { FLAG: 'ok' } },
    hidden: { disabled: true },
  });
  await fixture(join(cwd, '.agent/mcp_config.json'), {
    stream: { type: 'sse', serverUrl: 'http://127.0.0.1:9000/events' },
  });
  assert.deepEqual(await antigravityMcpServers(cwd, { sse: false }, user), [
    { type: 'http', name: 'personal', url: 'https://example.invalid/mcp', headers: [{ name: 'Header', value: 'fixture' }] },
    { name: 'shared', command: 'workspace-command', args: ['a'], env: [{ name: 'FLAG', value: 'ok' }] },
  ]);
  assert.equal((await antigravityMcpServers(cwd, {}, user)).at(-1).type, 'sse');
});
