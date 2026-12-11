// Orca-inspired Environment Doctor checking local Node, Git, gh CLI, provider binaries/auth, storage, and workspace readiness.
import { execFile } from 'node:child_process';
import { constants as fsConstants } from 'node:fs';
import { access, realpath } from 'node:fs/promises';
import { promisify } from 'node:util';

const execFileAsync = promisify(execFile);

async function defaultExecCommand(bin, args, timeout = 4500) {
  return execFileAsync(bin, args, { timeout, encoding: 'utf8' });
}

export async function runEnvironmentDoctor({
  providers = null,
  workspace = '',
  dataDir = '',
  execCommand = defaultExecCommand,
} = {}) {
  const checks = [];

  const nodeMajor = Number(process.versions.node.split('.')[0] || 0);
  checks.push({
    id: 'node',
    label: 'Node.js 런타임',
    status: nodeMajor >= 20 ? 'pass' : 'warn',
    detail: `${process.version} (${process.platform} ${process.arch})`,
    ...(nodeMajor < 20 ? { fixHint: 'Node.js 20 이상(22 권장)으로 업그레이드하세요.' } : {}),
  });

  try {
    const { stdout } = await execCommand('git', ['--version'], 4000);
    checks.push({
      id: 'git',
      label: 'Git CLI',
      status: 'pass',
      detail: String(stdout || '').trim(),
    });
  } catch {
    checks.push({
      id: 'git',
      label: 'Git CLI',
      status: 'fail',
      detail: 'git 명령을 찾을 수 없습니다.',
      fixHint: 'Xcode Command Line Tools 또는 Git을 설치하세요.',
    });
  }

  try {
    const { stdout, stderr } = await execCommand('gh', ['auth', 'status'], 4500);
    const combined = (stdout || '') + '\n' + (stderr || '');
    const accountMatch = /Logged in to [^\s]+ account ([^\s(]+)/iu.exec(combined);
    const loggedIn = /Logged in to/iu.test(combined);
    checks.push({
      id: 'gh',
      label: 'GitHub CLI (gh)',
      status: loggedIn ? 'pass' : 'warn',
      detail: loggedIn ? (accountMatch ? `로그인됨 (${accountMatch[1]})` : '로그인됨') : '인증되지 않음',
      ...(!loggedIn ? { fixHint: '`gh auth login`으로 GitHub 계정을 연결하세요.' } : {}),
    });
  } catch (error) {
    const combined = String((error?.stdout || '') + (error?.stderr || '')).trim();
    checks.push({
      id: 'gh',
      label: 'GitHub CLI (gh)',
      status: 'warn',
      detail: combined ? combined.split(/\r?\n/u)[0].slice(0, 120) : 'gh CLI 미설치 또는 미로그인',
      fixHint: 'PR/이슈 자동화가 필요하면 `brew install gh && gh auth login`을 실행하세요.',
    });
  }

  if (providers && typeof providers.connections === 'function') {
    const conns = await providers.connections().catch(() => []);
    for (const c of conns) {
      const ok = Boolean(c.installed && c.loggedIn && !c.connectionIssue);
      const status = ok ? 'pass' : 'warn';
      const detail = c.connectionIssue ? 'CLI 실행 실패' : !c.installed ? 'CLI 미설치' : [
        c.version || '설치됨', c.loggedIn === true ? '연결 정상' : c.loggedIn === false ? '로그인 필요' : '로그인 확인 필요',
      ].join(' · ');
      checks.push({
        id: `provider-${c.id}`,
        label: `${c.name} (${c.product || c.id})`,
        status,
        detail,
        ...(!ok ? { fixHint: '연결 설정에서 CLI 설치/로그인 상태를 확인하세요.' } : {}),
      });
    }
  }

  if (dataDir) {
    try {
      await access(dataDir, fsConstants.R_OK | fsConstants.W_OK);
      checks.push({
        id: 'storage',
        label: '데이터 저장소 권한',
        status: 'pass',
        detail: dataDir,
      });
    } catch {
      checks.push({
        id: 'storage',
        label: '데이터 저장소 권한',
        status: 'fail',
        detail: `쓰기 불가: ${dataDir}`,
        fixHint: '데이터 폴더의 읽기/쓰기 권한을 확인하세요.',
      });
    }
  }

  if (workspace) {
    const real = await realpath(workspace).catch(() => '');
    if (!real) {
      checks.push({
        id: 'workspace',
        label: '현재 방 프로젝트 폴더',
        status: 'fail',
        detail: `존재하지 않는 경로: ${workspace}`,
        fixHint: '방 설정에서 유효한 프로젝트 폴더를 다시 지정하세요.',
      });
    } else {
      let isGitRepo = false;
      try {
        await execCommand('git', ['-C', real, 'rev-parse', '--is-inside-work-tree'], 3000);
        isGitRepo = true;
      } catch {}
      checks.push({
        id: 'workspace',
        label: '현재 방 프로젝트 폴더',
        status: isGitRepo ? 'pass' : 'warn',
        detail: isGitRepo ? `${real} (Git 저장소)` : `${real} (일반 폴더 — Diff/Worktree 비활성)`,
        ...(!isGitRepo ? { fixHint: 'Diff 리뷰·Worktree 병렬 실행이 필요하면 `git init`으로 초기화하세요.' } : {}),
      });
    }
  }

  const summary = { pass: 0, warn: 0, fail: 0 };
  for (const item of checks) {
    summary[item.status] = (summary[item.status] || 0) + 1;
  }

  return {
    ok: summary.fail === 0,
    checkedAt: new Date().toISOString(),
    summary,
    checks,
  };
}
