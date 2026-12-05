#!/usr/bin/env node
import { execFile } from 'node:child_process';
import { tmpdir } from 'node:os';
import { promisify } from 'node:util';
import { connections } from '../lib/providers.js';
import { findChrome } from '../lib/screen-capture.js';

const run = promisify(execFile);

async function probeCommand(cmd, args = ['--version']) {
  try {
    const { stdout, stderr } = await run(cmd, args, { timeout: 5000 });
    const raw = String(stdout || stderr || '').trim().split(/\r?\n/)[0] || '';
    return { ok: true, version: raw };
  } catch (err) {
    return { ok: false, version: '', error: err?.code === 'ENOENT' ? 'not found' : (err?.message || 'failed') };
  }
}

export async function runDoctor() {
  const nodeMajor = Number.parseInt(process.versions.node.split('.')[0], 10);
  const nodeOk = Number.isFinite(nodeMajor) && nodeMajor >= 20;

  const [git, gh, swiftc, chromePath, providerStates] = await Promise.all([
    probeCommand('git', ['--version']),
    probeCommand('gh', ['--version']),
    process.platform === 'darwin'
      ? probeCommand('swiftc', ['--version'])
      : Promise.resolve({ ok: false, version: '', skipped: true }),
    findChrome(process.env.QUORUM_CHROME_BIN).catch(() => null),
    connections(tmpdir(), false).catch(() => []),
  ]);

  const providers = providerStates.map(p => ({
    id: p.id,
    name: p.name,
    product: p.product,
    installed: Boolean(p.installed),
    loggedIn: p.loggedIn === undefined ? null : p.loggedIn,
    version: p.version || '',
  }));

  const installedCount = providers.filter(p => p.installed).length;
  const loggedInCount = providers.filter(p => p.loggedIn === true).length;

  const checks = {
    node: { ok: nodeOk, version: process.version, required: '>=20' },
    git,
    gh,
    chrome: { ok: Boolean(chromePath), path: chromePath || '' },
    swiftc,
  };

  const healthy = nodeOk && git.ok && installedCount > 0;
  return {
    ok: healthy,
    platform: process.platform,
    arch: process.arch,
    checks,
    providers,
    summary: {
      installedProviders: installedCount,
      loggedInProviders: loggedInCount,
      totalProviders: providers.length,
    },
  };
}

function printHumanReport(report) {
  const badge = ok => (ok ? 'OK  ' : 'MISS');
  console.log('Quorum Doctor Report');
  console.log('====================');
  console.log(`[${badge(report.checks.node.ok)}] Node.js   ${report.checks.node.version} (required ${report.checks.node.required})`);
  console.log(`[${badge(report.checks.git.ok)}] Git       ${report.checks.git.version || report.checks.git.error}`);
  console.log(`[${badge(report.checks.gh.ok)}] GitHub    ${report.checks.gh.version || report.checks.gh.error}`);
  console.log(`[${badge(report.checks.chrome.ok)}] Chrome    ${report.checks.chrome.path || 'not found (QUORUM_CHROME_BIN optional)'}`);
  if (report.platform === 'darwin') {
    console.log(`[${badge(report.checks.swiftc.ok)}] SwiftC    ${report.checks.swiftc.version || report.checks.swiftc.error}`);
  }
  console.log('\nAI CLI Providers:');
  for (const p of report.providers) {
    const state = !p.installed ? 'not installed' : p.loggedIn === true ? 'logged in' : p.loggedIn === false ? 'login required' : 'installed';
    console.log(`- ${p.id.padEnd(7)} (${p.product}): ${state}${p.version ? ` · ${p.version}` : ''}`);
  }
  console.log(`\nSummary: ${report.summary.installedProviders}/${report.summary.totalProviders} providers installed, ${report.summary.loggedInProviders} authenticated.`);
}

const isMain = process.argv[1] && import.meta.url.endsWith(process.argv[1].replace(/^.*\//, 'scripts/'));
if (isMain || process.argv[1]?.endsWith('/doctor.js')) {
  const wantJson = process.argv.includes('--json');
  const strict = process.argv.includes('--strict');
  const report = await runDoctor();
  if (wantJson) {
    console.log(JSON.stringify(report, null, 2));
  } else {
    printHumanReport(report);
  }
  if (strict && !report.ok) process.exitCode = 1;
}
