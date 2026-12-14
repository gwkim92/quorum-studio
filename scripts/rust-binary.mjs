import { execFileSync } from 'node:child_process';
import { fileURLToPath } from 'node:url';

// Use Cargo's actual artifact, including with a custom CARGO_TARGET_DIR.
function artifact(name) {
  const output = execFileSync('cargo', [
    'build', '--locked', '-p', name, '--message-format=json-render-diagnostics',
  ], { cwd: fileURLToPath(new URL('../', import.meta.url)), encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] });
  const target = output.trim().split('\n').map(line => JSON.parse(line))
    .find(row => row.reason === 'compiler-artifact' && row.target.name.replaceAll('_', '-') === name);
  if (!target) throw Error('missing Rust build ' + name);
  return target;
}

export function rustBinary(name) {
  const { executable } = artifact(name);
  if (!executable) throw Error('missing Rust executable ' + name);
  return executable;
}

export function rustLibrary(name) {
  const target = artifact(name);
  const path = target.filenames.find(file => /\.(dylib|so)$/u.test(file));
  if (!path || !target.target.kind.includes('cdylib')) throw Error('missing Rust library ' + name);
  return path;
}
