import { link, readFile, unlink, writeFile } from 'node:fs/promises';
import { randomUUID } from 'node:crypto';

const owner = process.pid + ':' + randomUUID();
let held = false;

export async function lock(file) {
  const temporary = file + '.' + owner;
  await writeFile(temporary, owner, { flag: 'wx', mode: 0o600 });
  try {
    for (let attempt = 0; attempt < 3; attempt++) {
      try {
        await link(temporary, file);
        held = true;
        return;
      } catch (error) {
        if (error.code !== 'EEXIST') throw error;
      }
      let current;
      try { current = await readFile(file, 'utf8'); } catch (error) {
        if (error.code === 'ENOENT') continue;
        throw error;
      }
      const pid = Number(current.split(':')[0]);
      if (!Number.isSafeInteger(pid) || pid <= 0) throw Error('채팅 데이터 잠금을 확인할 수 없습니다.');
      try {
        process.kill(pid, 0);
      } catch (error) {
        if (error.code === 'ESRCH') {
          if (await readFile(file, 'utf8').catch(() => '') === current) await unlink(file).catch(() => {});
          continue;
        }
        throw error;
      }
      throw Error('이 채팅 데이터로 실행 중인 합류가 있습니다.');
    }
    throw Error('채팅 데이터를 열 수 없습니다.');
  } finally {
    await unlink(temporary).catch(() => {});
  }
}

export async function release(file) {
  if (held && await readFile(file, 'utf8').catch(() => '') === owner) await unlink(file).catch(() => {});
  held = false;
}
