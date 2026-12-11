// 프로젝트 훅(.quorum/hooks.json) 로더 및 안전 실행기입니다.
// 허용(allow) 등급으로 분류된 검증·포맷 명령만 자동 실행하고, 차단·승인 필요 명령은 건너뜁니다.
import { lstat, readFile, realpath } from 'node:fs/promises';
import { isAbsolute, join, relative, sep } from 'node:path';
import { classifyCommand, confirmWorkspacePaths, runShellCommand } from './command-policy.js';

const hookEvents = ['postEdit', 'preVerify', 'postRun'];
const maxFileBytes = 16 * 1024;
const maxCommandsPerEvent = 3;

function inFolder(folder, target) {
  const rel = relative(folder, target);
  return rel !== '..' && !rel.startsWith('..' + sep) && !isAbsolute(rel);
}

export async function loadProjectHooks(workspace) {
  const hooks = { postEdit: [], preVerify: [], postRun: [] };
  if (!workspace) return hooks;
  let project;
  try {
    project = await realpath(workspace);
  } catch {
    return hooks;
  }
  const hookPath = join(project, '.quorum', 'hooks.json');
  if (!inFolder(project, hookPath)) return hooks;
  let real;
  try {
    const st = await lstat(hookPath);
    if (!st.isFile() && !st.isSymbolicLink()) return hooks;
    real = await realpath(hookPath);
    if (!inFolder(project, real)) return hooks;
    const realStat = await lstat(real);
    if (!realStat.isFile() || realStat.size > maxFileBytes) return hooks;
    const parsed = JSON.parse(await readFile(real, 'utf8'));
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return hooks;
    for (const ev of hookEvents) {
      if (!Array.isArray(parsed[ev])) continue;
      hooks[ev] = parsed[ev]
        .filter(item => typeof item === 'string' && item.trim() && item.trim().length <= 300)
        .map(item => item.trim())
        .slice(0, maxCommandsPerEvent);
    }
  } catch {
    return { postEdit: [], preVerify: [], postRun: [] };
  }
  return hooks;
}

export async function runProjectHooks(workspace, event, { signal, runCommand = runShellCommand } = {}) {
  if (!hookEvents.includes(event)) return { event, ran: [], skipped: [] };
  const hooks = await loadProjectHooks(workspace);
  const list = hooks[event] || [];
  if (!list.length) return { event, ran: [], skipped: [] };

  const ran = [];
  const skipped = [];
  for (const command of list) {
    if (signal?.aborted) break;
    const verdict = classifyCommand(command, { cwd: workspace });
    if (verdict.decision !== 'allow') {
      skipped.push({ command, reason: verdict.reason || '안전 허용 목록에 없는 훅 명령은 건너뛰었습니다.' });
      continue;
    }
    if (!(await confirmWorkspacePaths(command, workspace))) {
      skipped.push({ command, reason: '프로젝트 밖을 가리키는 경로가 있는 훅 명령은 건너뛰었습니다.' });
      continue;
    }
    const res = await runCommand(command, { cwd: workspace, signal, timeoutMs: 60000 });
    ran.push({
      command,
      ok: Boolean(res.ok),
      exitCode: res.exitCode ?? 1,
      output: String(res.output || '').slice(0, 1500),
    });
  }
  return { event, ran, skipped };
}
