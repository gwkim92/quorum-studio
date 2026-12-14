import { lstat, mkdtemp, readFile, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { basename, isAbsolute, join } from 'node:path';
import { createRustProvider } from '../lib/providers.js';
import { createRustWorkflow } from '../lib/rust-workflow.js';
import { createRustStorage } from '../lib/rust-storage.js';
import { rustBinary, rustLibrary } from './rust-binary.mjs';

// Resume accepts only an ID created here. Never treat an argument as a path
// to a live room store, even when the parent process supplied its own paths.
async function developmentFolder(id) {
  const marker = '.quorum-rust-dev-v1';
  if (!id) {
    const dir = await mkdtemp(join(tmpdir(), 'quorum-rust-dev-'));
    await writeFile(join(dir, marker), basename(dir), { flag: 'wx', mode: 0o600 });
    return dir;
  }
  if (!/^quorum-rust-dev-[a-zA-Z0-9]{6}$/u.test(id)) throw Error('Invalid development ID');
  const dir = join(tmpdir(), id);
  for (const name of ['', marker, 'data', 'auth']) {
    const stat = await lstat(join(dir, name)).catch(error => {
      if (name === 'auth' && error.code === 'ENOENT') return null;
      throw error;
    });
    if (stat && (stat.uid !== process.getuid() || (stat.mode & 0o022) ||
        !(name === marker ? stat.isFile() : stat.isDirectory()))) throw Error('Unsafe development folder');
  }
  if (await readFile(join(dir, marker), 'utf8') !== id) throw Error('Unknown development folder');
  return dir;
}

// Tests build artifacts before isolating their HOME.
export async function prepareRustDev(args = []) {
  const paths = [...args];
  const [mode, value] = ['--restore', '--resume'].includes(paths[0]) ? paths.splice(0, 2) : [];
  if ((mode && !value) || (paths.length && paths.length !== 4)) throw Error('Invalid Rust development options');
  const [executable = rustBinary('quorum-runtime'), library = rustLibrary('quorum-workflow'),
    storageLibrary = rustLibrary('quorum-storage'), httpExecutable = rustBinary('quorum-http')] = paths;
  if (!isAbsolute(httpExecutable)) throw Error('Invalid HTTP executable');
  const provider = createRustProvider(executable);
  const workflow = createRustWorkflow(library);
  const storage = createRustStorage(storageLibrary);
  const base = await developmentFolder(mode === '--resume' ? value : undefined);
  if (mode === '--restore') storage.restoreBackupToDirectory(value, join(base, 'data'));
  Object.assign(process.env, {
    PORT: '0',
    QUORUM_DATA_DIR: join(base, 'data'),
    QUORUM_AUTH_DIR: join(base, 'auth'),
    QUORUM_NO_AUTOMATIONS: '1',
    QUORUM_NO_KEEP_AWAKE: '1',
    QUORUM_NO_OS_NOTIFY: '1',
  });
  console.error('Quorum Rust development data', base);
  console.error('Resume with npm run dev:rust -- --resume', basename(base));
  return { toolRuntime: executable, provider, workflow, openStore: storage.openStore, createAuthPolicy: storage.createAuthPolicy, httpExecutable };
}
