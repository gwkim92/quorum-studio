import { execFile } from 'node:child_process';
import { realpath } from 'node:fs/promises';
import { resolve } from 'node:path';
import { promisify } from 'node:util';
import { withinPath } from './mcp-http.js';

const exec = promisify(execFile);

export async function resolveGitRoot(dir) {
  if (!dir) return '';
  try {
    const { stdout } = await exec('git', ['rev-parse', '--show-toplevel'], { cwd: dir, timeout: 3000 });
    const trimmed = String(stdout || '').trim();
    if (trimmed) return await realpath(trimmed).catch(() => resolve(trimmed));
  } catch {}
  return await realpath(dir).catch(() => resolve(dir));
}

// Guards shared Git checkouts (including subdirectories) against concurrent mutating
// Git operations across rooms (inspired by T3 Code's sharedCheckoutGuard.ts).
export async function findBusyCheckoutRooms({ targetDir, activeRuns = [], ignoreRoomId = '' } = {}) {
  if (!targetDir || !Array.isArray(activeRuns) || !activeRuns.length) return [];
  const targetRoot = await resolveGitRoot(targetDir);
  if (!targetRoot) return [];

  const candidates = activeRuns.filter(r => !r?.demo && r?.writable !== false && r?.roomId !== ignoreRoomId && r?.workspace);
  const conflicts = [];
  for (const run of candidates) {
    const runRoot = await resolveGitRoot(run.workspace);
    if (!runRoot) continue;
    if (runRoot === targetRoot || withinPath(targetRoot, runRoot) || withinPath(runRoot, targetRoot)) {
      conflicts.push({
        roomId: run.roomId,
        roomName: run.roomName || run.roomId,
        workspace: run.workspace,
      });
    }
  }
  return conflicts;
}

export async function assertCheckoutIdle({ targetDir, activeRuns = [], operation = 'git', ignoreRoomId = '' } = {}) {
  const conflicts = await findBusyCheckoutRooms({ targetDir, activeRuns, ignoreRoomId });
  if (!conflicts.length) return;
  const names = conflicts.map(item => `'${item.roomName}'`).join(', ');
  const msg = `${names} 방에서 같은 Git 체크아웃을 사용 중인 실행이 있어 ${operation} 작업을 진행할 수 없습니다. 실행이 끝난 뒤 다시 시도하세요.`;
  throw Object.assign(Error(msg), {
    status: 409,
    code: 'CHECKOUT_BUSY',
    conflicts,
  });
}
