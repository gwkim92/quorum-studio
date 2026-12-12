// Explicit local setup only. This never edits a CLI profile or a Quorum registry.
import { execFileSync } from 'node:child_process';
import { existsSync, mkdirSync, readdirSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const app = '/Applications/Blender.app/Contents';
const root = fileURLToPath(new URL('../.tools/blender-mcp/', import.meta.url));
const run = (command, args) => execFileSync(command, args, { stdio: 'inherit' });

function setup() {
  if (process.platform !== 'darwin' || !existsSync(join(app, 'MacOS/Blender'))) throw Error('Mac의 응용 프로그램 폴더에 Blender를 먼저 설치하세요.');
  const version = readdirSync(join(app, 'Resources')).find(dir => /^\d+\.\d+$/u.test(dir));
  if (!version) throw Error('Blender 버전을 확인하지 못했습니다.');
  const dest = join(homedir(), 'Library/Application Support/Blender', version, 'scripts/addons');
  const python = process.env.PYTHON || 'python3';
  run(python, ['-c', 'import sys; sys.exit(0 if sys.version_info >= (3,10) else "Python 3.10 이상이 필요합니다.")']);
  run(python, ['-m', 'venv', root]);
  run(join(root, 'bin/python'), ['-m', 'pip', 'install', 'mcp-for-blender==2.5.2']);
  mkdirSync(dest, { recursive: true });
  if (existsSync(join(dest, 'blender_mcp.py'))) {
    console.log('기존 Blender 애드온은 유지했습니다.');
  } else {
    run(join(root, 'bin/mcp-for-blender'), ['install-addon', '--addons-dir', dest]);
  }
  console.log('Blender 설정의 애드온에서 MCP for Blender를 켜고 Start MCP Server를 확인하세요. 쿠우룸의 공용 MCP에서 Blender를 추가하세요.');
}
try { setup(); } catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
