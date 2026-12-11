// 페어링된 원격 기기의 단계 인증입니다. 터미널 명령 실행, 전체 권한·테스트 명령·컴퓨터 사용 켜기, 명령 실행 승인, MCP 서버 등록·수정처럼
// 이 Mac에서 명령이 실행되거나 화면이 조작될 수 있는 요청은
// 이 Mac 화면의 확인 창에서 [허용]을 받은 기기만 할 수 있습니다. 허용은 기기마다 일정 시간(기본 12시간)만 유지하고 메모리에만 둡니다(앱을 다시 시작하면 다시 묻습니다).
// 확인 창을 띄우지 못하면 거절합니다. 확인 창은 presenter로 바꿔 끼울 수 있어서, 시험에서는 실제 화면에 띄우지 않습니다.
import { spawn as nodeSpawn } from 'node:child_process';

export const STEP_UP_TTL_MS = 12 * 60 * 60 * 1000;
const DENY_COOLDOWN_MS = 60 * 1000;
const DIALOG_SECONDS = 90;

export const stepUpActions = Object.freeze({
  terminal: '터미널 명령 실행',
  fullAccess: '전체 권한 켜기',
  mcpServers: 'MCP 서버 등록·수정',
  projectMcp: '프로젝트 MCP 서버 승인',
  testShell: '테스트 명령 허용',
  computerUse: '컴퓨터 사용 켜기',
  verifyCommand: '검증 명령 설정',
  commandApproval: '에이전트 명령 실행 승인',
});

function cleanName(value) {
  return String(value || '').replace(/[\u0000-\u001f\u007f"\\]/gu, ' ').replace(/\s+/gu, ' ').trim().slice(0, 60) || '이름 없는 기기';
}

// 맥 화면에 허용/거부 확인 창을 띄웁니다. 스크립트는 표준 입력으로 넘깁니다. 결과는 'allow' | 'deny' | null(띄우지 못함)입니다.
export function macApprovalPresenter({ spawn = nodeSpawn, platform = process.platform, env = process.env, seconds = DIALOG_SECONDS } = {}) {
  if (platform !== 'darwin' || env.QUORUM_LOCAL_AUTH_DIALOG === '0' || env.QUORUM_REMOTE_STEP_UP_DIALOG === '0') return null;
  return ({ deviceName, action, hours }) => {
    const message = `Quorum 원격 기기 확인\\n\\n“${cleanName(deviceName)}” 기기가 ${cleanName(action)}을(를) 요청했습니다.\\n\\n허용하면 이 기기는 ${hours}시간 동안 이 Mac에서 명령을 실행하거나 화면을 조작하게 하는 요청(터미널, 전체 권한, 컴퓨터 사용, MCP 서버 변경 등)을 할 수 있습니다.\\n직접 요청하지 않았다면 [거부]를 누르세요.`;
    const script = `display dialog "${message}" with title "Quorum Studio" buttons {"거부", "허용"} default button "거부" cancel button "거부" with icon caution giving up after ${seconds}\n`;
    let child;
    try {
      child = spawn('osascript', ['-'], { stdio: ['pipe', 'pipe', 'ignore'] });
    } catch {
      return Promise.resolve(null);
    }
    return new Promise(resolve => {
      let out = '';
      let settled = false;
      const settle = value => { if (!settled) { settled = true; resolve(value); } };
      child.stdout?.setEncoding?.('utf8');
      child.stdout?.on('data', chunk => { out += chunk; });
      child.on('error', () => settle(null));
      // [거부](cancel button)는 오류 코드 1로 끝납니다. 시간이 지나 닫히면 gave up:true입니다.
      child.on('exit', code => {
        if (code === 0) settle(/button returned:허용/u.test(out) && !/gave up:true/u.test(out) ? 'allow' : 'deny');
        else if (code === 1) settle('deny');
        else settle(null);
      });
      child.stdin.on('error', () => {});
      child.stdin.end(script);
    });
  };
}

export function createRemoteStepUp({ presenter = macApprovalPresenter(), now = () => Date.now(), ttlMs = STEP_UP_TTL_MS, cooldownMs = DENY_COOLDOWN_MS } = {}) {
  const allowedUntil = new Map();
  const deniedAt = new Map();
  let queue = Promise.resolve();
  const inflight = new Map();

  function isAllowed(deviceId) {
    const until = allowedUntil.get(deviceId);
    if (until && until > now()) return true;
    if (until) allowedUntil.delete(deviceId);
    return false;
  }

  // 결과: { ok: true } 또는 { ok: false, reason: 'denied' | 'unavailable' | 'cooldown' }
  async function request(device, actionKey) {
    const id = String(device?.id || '');
    if (!id) return { ok: false, reason: 'unavailable' };
    if (isAllowed(id)) return { ok: true };
    const last = deniedAt.get(id);
    if (last && now() - last < cooldownMs) return { ok: false, reason: 'cooldown' };
    if (!presenter) return { ok: false, reason: 'unavailable' };
    if (inflight.has(id)) return inflight.get(id);
    const action = stepUpActions[actionKey] || stepUpActions.terminal;
    // 확인 창은 한 번에 하나만 띄웁니다.
    const run = queue.then(async () => {
      if (isAllowed(id)) return { ok: true };
      const answer = await Promise.resolve(presenter({ deviceName: device.name, action, hours: Math.round(ttlMs / 3600000) })).catch(() => null);
      if (answer === 'allow') {
        allowedUntil.set(id, now() + ttlMs);
        deniedAt.delete(id);
        return { ok: true };
      }
      if (answer === 'deny') {
        deniedAt.set(id, now());
        return { ok: false, reason: 'denied' };
      }
      return { ok: false, reason: 'unavailable' };
    });
    queue = run.catch(() => {});
    inflight.set(id, run);
    try { return await run; } finally { inflight.delete(id); }
  }

  function revoke(deviceId) {
    allowedUntil.delete(deviceId);
  }

  return { isAllowed, request, revoke };
}

// 원격 화면에 보일 거절 문구입니다. 까닭과 다음에 할 일을 함께 적습니다.
export function stepUpMessage(reason) {
  if (reason === 'denied') return '이 Mac 화면의 확인 창에서 허용하지 않아 실행하지 않았습니다. 다시 요청하면 확인 창이 다시 뜹니다.';
  if (reason === 'cooldown') return '방금 이 Mac에서 거부한 요청입니다. 1분 뒤에 다시 시도하세요.';
  return '이 Mac 화면에 확인 창을 띄우지 못해 실행하지 않았습니다. 원격 기기에서 이 Mac의 명령 실행이나 화면 조작으로 이어지는 요청(터미널, 전체 권한, 컴퓨터 사용, MCP 서버 변경 등)을 하려면 Mac 화면에서 허용해야 합니다. Mac에서 직접 실행하세요.';
}
