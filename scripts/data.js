import { readBackup, restoreBackupToDirectory } from '../lib/store.js';

const [command, ...args] = process.argv.slice(2);
const [file, targetDir] = args;

try {
  if (command === 'verify' && args.length === 1 && file) {
    const { createdAt, data } = readBackup(file);
    const backupTime = new Date(createdAt).toISOString();
    console.log(`백업 검증 완료. 방 ${data.rooms.length}개, 백업 시각 ${backupTime}`);
  } else if (command === 'restore' && args.length === 2 && file && targetDir) {
    const { rooms } = restoreBackupToDirectory(file, targetDir);
    console.log(`백업 복원 완료. 경로 ${JSON.stringify(targetDir)}, 방 ${rooms}개`);
  } else {
    console.error('명령이나 인자가 올바르지 않습니다.');
    console.error('  node scripts/data.js verify <backup.json>');
    console.error('  node scripts/data.js restore <backup.json> <empty-directory>');
    process.exitCode = 1;
  }
} catch {
  console.error('백업 작업에 실패했습니다. 백업 파일과 입력 경로를 확인해 주세요.');
  process.exitCode = 1;
}
