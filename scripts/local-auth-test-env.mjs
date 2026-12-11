// npm test가 모든 테스트 파일 앞에 불러오는 준비 코드입니다(package.json의 --import).
// 테스트가 띄우는 server.js는 이 프로세스의 환경을 물려받아 같은 임시 토큰(QUORUM_LOCAL_TOKEN)을 받아들이고,
// 이 프로세스의 fetch는 로컬 /api/ 요청에 그 토큰을 붙입니다. 인증 없는 요청을 시험할 때는 globalThis.quorumRawFetch를 씁니다.
// 화면 인증 저장 폴더도 임시 폴더로 돌려서 실제 사용자 폴더에 쓰지 않고, 맥 대화상자도 띄우지 않습니다.
import { randomBytes } from 'node:crypto';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

if (!process.env.QUORUM_LOCAL_TOKEN) process.env.QUORUM_LOCAL_TOKEN = 'test-' + randomBytes(24).toString('hex');
if (!process.env.QUORUM_AUTH_DIR) {
  const dir = mkdtempSync(join(tmpdir(), 'quorum-auth-test-'));
  process.env.QUORUM_AUTH_DIR = dir;
  process.on('exit', () => {
    try { rmSync(dir, { recursive: true, force: true }); } catch {}
  });
}
process.env.QUORUM_LOCAL_AUTH_DIALOG = '0';

const rawFetch = globalThis.fetch;
const localApi = /^http:\/\/(?:127\.0\.0\.1|localhost):\d+\/api\//u;

globalThis.quorumRawFetch = rawFetch;
globalThis.fetch = function fetchWithLocalAuth(input, init) {
  const target = typeof input === 'string' ? input : input instanceof URL ? input.href : input?.url || '';
  if (!localApi.test(target)) return rawFetch(input, init);
  const headers = new Headers(init?.headers || (input instanceof Request ? input.headers : undefined));
  if (!headers.has('x-quorum-auth')) headers.set('x-quorum-auth', process.env.QUORUM_LOCAL_TOKEN);
  return rawFetch(input, { ...(init || {}), headers });
};
