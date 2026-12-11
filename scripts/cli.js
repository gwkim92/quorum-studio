#!/usr/bin/env node
import { spawn } from 'node:child_process';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createCollaboration } from '../lib/collaboration.js';
import { consensusPresetIds, formatConsensusMarkdown } from '../lib/consensus.js';
import { snapshotProject } from '../lib/project-changes.js';
import { runProvider } from '../lib/providers.js';
import { openStore } from '../lib/store.js';
import { mintCliToken, mintTerminalCode, startedByQuorum } from '../lib/local-auth.js';
import { runDoctor } from './doctor.js';

const rootDir = fileURLToPath(new URL('..', import.meta.url));

export const cliHelpText = [
  'Quorum Studio CLI',
  '',
  'Usage:',
  '  quorum start                                   Start the local Quorum Studio web server',
  '  quorum doctor [--json] [--strict]              Check Node, Git, Chrome, SwiftC & AI CLIs',
  '  quorum review [range|#pr] [--json] [--cwd=DIR] Run headless 3-AI code/diff review consensus',
  '  quorum consensus [--preset=P] [--json] <text>  Run headless 3-AI consensus (presets: general, review, arch, redteam)',
  '  quorum data <verify|restore> ...               Verify or restore Quorum encrypted/checksum backups',
  '  quorum local-token                             Create a local API token for terminal tools (x-quorum-auth header, 24h)',
  '  quorum connect-code                            Show a one-time code to connect a browser window (when no code dialog appears)',
  '  quorum --help                                  Show this help message',
  '',
  'Exit codes for headless consensus / review:',
  '  0 = consensus reached or conditional',
  '  1 = deadlock (consensus blocked) or runtime error',
].join('\n');

function parseFlags(args) {
  const positionals = [];
  let preset = 'general';
  let json = false;
  let strict = false;
  let cwd = '';
  for (let i = 0; i < args.length; i += 1) {
    const arg = args[i];
    if (arg === '--json') json = true;
    else if (arg === '--strict') strict = true;
    else if (arg.startsWith('--preset=')) preset = arg.slice('--preset='.length);
    else if (arg === '--preset' && args[i + 1]) preset = args[++i];
    else if (arg.startsWith('--cwd=')) cwd = arg.slice('--cwd='.length);
    else if (arg === '--cwd' && args[i + 1]) cwd = args[++i];
    else positionals.push(arg);
  }
  return { positionals, preset, json, strict, cwd };
}

function runScriptSubcommand(scriptName, extraArgs) {
  return new Promise(resolveCode => {
    const child = spawn(process.execPath, [join(rootDir, scriptName), ...extraArgs], {
      stdio: 'inherit',
      env: process.env,
    });
    child.on('exit', code => resolveCode(code ?? 1));
    child.on('error', () => resolveCode(1));
  });
}

export async function runCli(argv = process.argv.slice(2), deps = {}) {
  const stdout = deps.stdout || (line => console.log(line));
  const stderr = deps.stderr || (line => console.error(line));
  const cmd = argv[0];
  const rest = argv.slice(1);

  if (!cmd || cmd === '--help' || cmd === '-h' || cmd === 'help') {
    stdout(cliHelpText);
    return { code: 0 };
  }
  if (cmd === 'start') {
    const code = await runScriptSubcommand('server.js', rest);
    return { code };
  }
  if (cmd === 'local-token' || cmd === 'connect-code') {
    // 사람이 터미널에서 직접 실행할 때만 만듭니다. Quorum이 띄운 에이전트·명령 도구 안에서는 거절합니다.
    const guard = (deps.startedByQuorum || startedByQuorum)();
    if (guard.refused) {
      stderr(guard.reason === 'quorum'
        ? 'Refused: this command was started from inside Quorum (an agent turn or its command tool). Run it in your own terminal.'
        : 'Refused: could not check which program started this command. Run it in your own terminal.');
      return { code: 1 };
    }
    const dataDir = resolve(process.env.QUORUM_DATA_DIR || process.env.HABLYU_DATA_DIR || join(rootDir, '.data'));
    if (cmd === 'local-token') {
      stdout(mintCliToken({ dataDir }));
      return { code: 0 };
    }
    const minted = await mintTerminalCode({ dataDir });
    stdout(`Quorum 연결 코드: ${minted.code}`);
    stdout(`Quorum 창에 입력하세요. ${minted.minutes}분 동안 쓸 수 있습니다.`);
    return { code: 0 };
  }
  if (cmd === 'data') {
    const code = await runScriptSubcommand('scripts/data.js', rest);
    return { code };
  }
  if (cmd === 'doctor') {
    const { json, strict } = parseFlags(rest);
    const report = await (deps.runDoctor || runDoctor)();
    if (json) stdout(JSON.stringify(report, null, 2));
    else {
      stdout(`Quorum Doctor: ${report.ok ? 'OK' : 'ISSUES FOUND'} (${report.summary.installedProviders}/${report.summary.totalProviders} CLIs installed)`);
    }
    return { code: strict && !report.ok ? 1 : 0, report };
  }
  if (cmd === 'review' || cmd === 'consensus') {
    const parsed = parseFlags(rest);
    const preset = cmd === 'review' ? 'review' : (consensusPresetIds.includes(parsed.preset) ? parsed.preset : 'general');
    const workspace = resolve(parsed.cwd || deps.workspace || process.cwd());
    const promptText = parsed.positionals.join(' ').trim()
      || (cmd === 'review' ? '변경된 코드의 버그, 보안, 회귀 위험을 검토하세요.' : '');
    if (!promptText) {
      stderr('Usage: quorum consensus [--preset=general|arch|redteam|review] <prompt>');
      return { code: 1 };
    }
    const dataDir = await mkdtemp(join(tmpdir(), 'quorum-cli-'));
    try {
      const store = openStore(dataDir);
      const collab = createCollaboration({
        store,
        emptyWorkspace: dataDir,
        publish: () => {},
        snapshot: snapshotProject,
        provider: deps.provider || runProvider,
      });
      const room = {
        id: 'cli-room',
        name: 'CLI Consensus',
        workspace,
        demo: false,
        coordinator: 'codex',
        enabledAgents: Array.isArray(deps.agents) && deps.agents.length ? deps.agents : ['anti', 'claude', 'codex'],
        notes: '',
        sessions: {},
        tasks: [],
        messages: [],
        run: null,
        history: [],
      };
      store.data.rooms.push(room);
      collab.start(room, { text: promptText, mode: 'consensus', preset });
      while (collab.isActive(room.id)) {
        await new Promise(r => setTimeout(r, 25));
      }
      const verdictMsg = room.messages.findLast(m => m.quorum);
      const quorum = verdictMsg?.quorum || null;
      if (!quorum) {
        stderr('Consensus did not produce a verdict.');
        return { code: 1, quorum: null };
      }
      if (parsed.json) stdout(JSON.stringify(quorum, null, 2));
      else stdout(formatConsensusMarkdown(quorum));
      return { code: quorum.status === 'deadlock' ? 1 : 0, quorum };
    } finally {
      await rm(dataDir, { recursive: true, force: true });
    }
  }

  stderr(`Unknown command: ${cmd}\nRun "quorum --help" for usage.`);
  return { code: 1 };
}

const isMain = process.argv[1] && (
  import.meta.url.endsWith(process.argv[1].replace(/^.*\//, 'scripts/')) ||
  process.argv[1].endsWith('/cli.js') ||
  process.argv[1].endsWith('/quorum')
);
if (isMain) {
  const out = await runCli(process.argv.slice(2));
  process.exitCode = out.code ?? 0;
}
