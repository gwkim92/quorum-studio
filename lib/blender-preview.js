import { existsSync } from 'node:fs';
import { stat } from 'node:fs/promises';
import { spawn } from 'node:child_process';
import { once } from 'node:events';
import { homedir } from 'node:os';
import { fileURLToPath } from 'node:url';
import { join } from 'node:path';

const root = fileURLToPath(new URL('../', import.meta.url));
const executable = '/Applications/Blender.app/Contents/MacOS/Blender';
const bin = join(root, 'scripts', 'blender-bin');
const validRoom = id => typeof id === 'string' && /^[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}$/u.test(id);
const quote = arg => "'" + arg.replaceAll("'", "'\\''") + "'";

export function blenderPreview({ roomId, writable, servers, installed = existsSync(executable) }) {
  if (!writable || !installed || !validRoom(roomId)) return null;
  if (!servers.some(s => s.name === 'blender' && s.enabled !== false && s.transport === 'stdio'
      && s.command === join(root, '.tools', 'blender-mcp', 'bin', 'mcp-for-blender'))) return null;
  const command = 'QUORUM_BLENDER_ROOM=' + roomId + ' ' + quote(join(bin, 'blender'));
  return {
    roomId, bin,
    instruction: '\nBlender 모델을 만들거나 수정할 때는 이 방의 전용 3D 미리보기 창에 진행 과정을 표시하세요. ' +
      '사용자의 기존 장면은 유지하세요. 백그라운드 조형·렌더 명령에서 Blender 실행 파일 대신 다음 명령을 사용하세요. ' +
      command + ' -b --factory-startup --disable-autoexec -P <작업 스크립트>\n' +
      '렌더 시작과 저장 후에 자동으로 갱신됩니다. 긴 작업은 주요 조형 단계마다 bpy.context.view_layer.update() 후 ' +
      'getattr(bpy, "quorum_preview", lambda: None)()를 호출하세요. 단순 검사·일괄 변환은 QUORUM_BLENDER_PREVIEW=0으로 생략하고 ' +
      '대표 모델을 보여 주세요. 사용자 지시가 우선이며 프로젝트 파일에 방 ID나 로컬 경로를 저장하지 마세요.',
  };
}

// Launch only the bundled viewer, never a client-provided file or command.
export async function openBlenderPreview(roomId) {
  if (!validRoom(roomId)) return null;
  const folder = join(homedir(), 'Library', 'Caches', 'Quorum Studio', 'Blender', roomId);
  const snapshot = await stat(join(folder, 'preview.blend')).catch(() => null);
  if (!snapshot?.isFile()) return null;
  const viewer = spawn(executable, ['--factory-startup', '--disable-autoexec', '--python',
    join(root, 'scripts', 'blender-preview.py'), '--', 'quorum-viewer'], {
    detached: true, stdio: 'ignore', cwd: folder,
    env: { HOME: homedir(), PATH: '/usr/bin:/bin', QUORUM_BLENDER_ROOM: roomId },
  });
  await once(viewer, 'spawn');
  viewer.unref();
  return { updatedAt: snapshot.mtime.toISOString() };
}
