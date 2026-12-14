// Use only binaries packaged next to the installed server. Never run Cargo
// on startup or redirect the user's storage and authentication directories.
import { accessSync, constants } from 'node:fs';
import { join } from 'node:path';
import { createRustProvider } from './providers.js';
import { createRustStorage } from './rust-storage.js';
import { createRustWorkflow } from './rust-workflow.js';

export function installedApp(root) {
  const dir = join(root, 'target', 'release');
  const ext = process.platform === 'darwin' ? '.dylib' : '.so';
  const runtime = join(dir, 'quorum-runtime');
  const httpExecutable = join(dir, 'quorum-http');
  accessSync(runtime, constants.X_OK);
  accessSync(httpExecutable, constants.X_OK);
  const storage = createRustStorage(join(dir, 'libquorum_storage' + ext));
  return {
    toolRuntime: runtime, provider: createRustProvider(runtime),
    workflow: createRustWorkflow(join(dir, 'libquorum_workflow' + ext)),
    openStore: storage.openStore, createAuthPolicy: storage.createAuthPolicy,
    httpExecutable,
  };
}
