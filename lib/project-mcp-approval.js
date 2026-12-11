// 프로젝트 폴더의 .mcp.json 승인 기록입니다. 사용자가 승인한 내용이 그대로일 때만 턴에 붙고, 바뀌면 다시 묻습니다.
// 승인 해시는 .mcp.json 바이트와, stdio 서버의 명령·인자가 가리키는 작업 폴더 안 파일의 내용을 함께 묶습니다.
// 작업 폴더 안 파일은 에이전트가 고칠 수 있으므로, 그 내용이 바뀌어도 다시 묻습니다. 그 파일이 불러오는 다른 파일까지는 보지 않습니다.
// 기록은 작업 폴더 샌드박스가 쓸 수 없는 보호 폴더(lib/local-auth.js의 instances/<scope>)에 둡니다.
import { createHash, randomBytes } from 'node:crypto';
import { chmodSync, createReadStream, readFileSync, renameSync, writeFileSync } from 'node:fs';
import { lstat, open, realpath, stat } from 'node:fs/promises';
import { basename, isAbsolute, join, posix, relative, resolve, sep } from 'node:path';
import { parseProjectMcpText, resolveMcpServersForWorkspace } from './mcp-registry.js';

const MAX_BYTES = 256 * 1024;
// 이보다 많은 작업 폴더 안 경로를 가리키면 확인할 수 없는 설정으로 보고 붙이지 않습니다.
const MAX_LOCAL_FILES = 64;
const MAX_WORKSPACES = 500;
const errorWith = (status, message) => Object.assign(new Error(message), { status });
const sha256Hex = bytes => createHash('sha256').update(bytes).digest('hex');

async function readProjectFile(cwd) {
  const root = await realpath(cwd).catch(() => '');
  if (!root) return null;
  const filePath = join(root, '.mcp.json');
  const handle = await open(filePath, 'r').catch(() => null);
  if (!handle) return null;
  try {
    const info = await handle.stat();
    if (!info.isFile()) return null;
    if (info.size > MAX_BYTES) return { root, filePath, tooLarge: true };
    return { root, filePath, bytes: await handle.readFile() };
  } finally {
    await handle.close().catch(() => {});
  }
}

const insideRoot = (root, target) => {
  const rel = relative(root, target);
  return Boolean(rel) && !rel.startsWith('..') && !isAbsolute(rel);
};

function hashFile(filePath) {
  return new Promise((resolveHash, reject) => {
    const hash = createHash('sha256');
    createReadStream(filePath).on('error', reject).on('data', chunk => hash.update(chunk)).on('end', () => resolveHash(hash.digest('hex')));
  });
}

const shellNames = new Set(['sh', 'bash', 'zsh', 'dash', 'ksh', 'fish', 'csh', 'tcsh']);
const packageManagers = new Set(['npm', 'pnpm', 'yarn', 'bun']);
const packageExecs = new Set(['npx', 'pnpx', 'bunx']);
const interpreters = /^(?:node|nodejs|bun|deno|python(?:\d+(?:\.\d+)?)?|pypy3?|ruby|perl|php|lua|java)$/u;
const projectRunners = {
  uv: { subs: ['run'], files: ['pyproject.toml'] },
  poetry: { subs: ['run'], files: ['pyproject.toml'] },
  pipenv: { subs: ['run'], files: ['Pipfile'] },
  hatch: { subs: ['run'], files: ['pyproject.toml'] },
  pdm: { subs: ['run'], files: ['pyproject.toml'] },
  cargo: { subs: ['run'], files: ['Cargo.toml'] },
  go: { subs: ['run'], files: ['go.mod'] },
  deno: { subs: ['task'], files: ['deno.json', 'deno.jsonc'] },
  bundle: { subs: ['exec'], files: ['Gemfile'] },
  composer: { subs: ['run', 'run-script', 'exec'], files: ['composer.json'] },
  make: { files: ['Makefile', 'makefile', 'GNUmakefile'] },
  just: { files: ['justfile', 'Justfile', '.justfile'] },
  task: { files: ['Taskfile.yml', 'Taskfile.yaml'] },
  rake: { files: ['Rakefile'] },
  mvn: { files: ['pom.xml'] },
  gradle: { files: ['build.gradle', 'build.gradle.kts', 'settings.gradle', 'settings.gradle.kts'] },
  gradlew: { files: ['build.gradle', 'build.gradle.kts', 'settings.gradle', 'settings.gradle.kts'] },
};
const loaderEnv = new Set(['NODE_OPTIONS', 'NODE_PATH', 'PYTHONPATH', 'PYTHONSTARTUP', 'PYTHONHOME', 'PERL5LIB', 'PERL5OPT', 'RUBYOPT', 'RUBYLIB', 'BASH_ENV', 'ENV', 'LD_PRELOAD', 'DYLD_INSERT_LIBRARIES', 'DYLD_LIBRARY_PATH']);
// 다른 명령을 실행하는 감싸는 명령입니다. 값을 받는 옵션은 함께 건너뜁니다.
const wrapperValueFlags = {
  env: ['-u', '--unset', '-C', '--chdir'], sudo: ['-u', '-g', '-C', '-D', '-h', '-p', '-U'], nice: ['-n', '--adjustment'],
  timeout: ['-s', '--signal', '-k', '--kill-after'], arch: ['-arch', '-d', '-e'], xcrun: ['--sdk', '--toolchain'],
  exec: ['-a'], nohup: [], command: [], time: ['-o'], caffeinate: ['-t', '-w'], corepack: [], op: [], dotenvx: [],
};
// 작업 폴더를 바꾸는 옵션입니다. 실행기가 읽는 설정 파일을 그 폴더에서 찾습니다.
const dirFlags = new Set(['--prefix', '-C', '--dir', '--cwd', '--directory', '--project', '--chdir']);
// 실행기의 값을 받는 옵션(부명령을 찾을 때 그 값을 건너뜀)입니다.
const runnerValueFlags = new Set([...dirFlags, '--filter', '-F', '--workspace', '-w', '--package', '-p', '--python', '--with', '--from', '--env-file', '--config', '--loglevel', '--registry', '--manifest-path', '-f', '--file', '--makefile', '-j']);
const codeFile = /\.(?:[cm]?[jt]sx?|py|pyc|rb|pl|pm|php|lua|sh|bash|zsh|ps1|jar|wasm|node|so|dylib|json|jsonc|ya?ml|toml|ini|cfg|conf)$/iu;
// 인터프리터별 값을 받는 옵션입니다. 그 값을 스크립트로 보지 않고 건너뛰어, 뒤에 오는 -e 같은 코드 옵션도 찾습니다.
const interpreterValueFlags = {
  node: ['-r', '--require', '--import', '--loader', '--experimental-loader', '-C', '--conditions', '--input-type', '--env-file', '--title', '--inspect-port', '--max-old-space-size'],
  // 붙여 쓰는 값만 받는 옵션(perl -x·-M·-m, ruby -x)은 넣지 않습니다. 넣으면 바로 뒤의 코드 옵션을 값으로 건너뜁니다.
  ruby: ['-I', '-r', '-C', '-E'], perl: ['-I'], php: ['-c', '-d', '-z', '-t', '-f'], lua: ['-l'],
  bun: ['-r', '--preload', '--cwd', '--config', '--env-file', '--tsconfig-override'],
};
// 인터프리터별 짧은 옵션입니다. 한 인자 안에 여러 옵션을 묶어 쓸 수 있으므로(perl -lne, python -OOc) 글자 단위로 읽습니다.
// inline: 명령줄 코드를 받는 글자. value: 나머지 글자(없으면 다음 인자)를 값으로 받는 글자(true면 다음 인자도 받음).
// ambiguous: 나머지 글자가 값이지만 그 값에 코드 글자가 있으면 경고하는 글자(perl -pie는 백업 확장자 'e'지만 -e로 잘못 쓴 경우와 구분하지 않음).
// digits: 뒤에 숫자 값이 붙을 수 있고 그 뒤로 옵션이 이어지는 글자(perl -0777ne, -l0e).
// 표에 없는 글자와 숫자는 건너뛰고 계속 읽습니다(뒤에 코드 글자가 있으면 경고하는 쪽).
const shortOptionSpecs = {
  // node·bun은 짧은 옵션에 값을 붙여 쓰지 않으므로(-pe 코드) 코드는 항상 다음 인자입니다.
  node: { inline: 'ep', separate: true, longInline: ['eval', 'print'] },
  bun: { inline: 'ep', separate: true, longInline: ['eval', 'print'] },
  python: { inline: 'c', module: 'm', value: { W: true, X: true, Q: true } },
  perl: {
    inline: 'eE',
    value: { I: true, M: false, m: false, x: false, F: false, V: false },
    ambiguous: { i: 'dot', C: 'any', D: 'any' },
    digits: '0l',
  },
  ruby: {
    inline: 'e',
    value: { I: true, r: true, C: true, E: true, x: false, F: false },
    ambiguous: { i: 'dot', K: 'any' },
    digits: '0TW',
  },
  php: { inline: 'rRBE', longInline: ['run', 'process-begin', 'process-code', 'process-end'], value: { c: true, d: true, z: true, t: true, f: true, S: true, F: true } },
  lua: { inline: 'e', value: { l: true } },
  osascript: { inline: 'e', value: { l: true, s: true } },
};

// 짧은 옵션 묶음 하나(앞의 '-' 뺀 글자)를 읽습니다. 반환: inline/module(그 값이 붙어 있으면 value), takesNext(다음 인자가 값).
function readShortBundle(spec, letters) {
  for (let pos = 0; pos < letters.length; pos += 1) {
    const letter = letters[pos];
    const rest = letters.slice(pos + 1);
    if (spec.inline.includes(letter)) return { inline: true, value: spec.separate ? '' : rest };
    if (spec.module === letter) return { module: true, value: rest };
    if (spec.value && Object.hasOwn(spec.value, letter)) {
      // perl -d:Mod, ruby -W:no-deprecated처럼 ':'로 시작하는 값도 여기서 끝납니다.
      return { takesNext: !rest && spec.value[letter] };
    }
    if (spec.ambiguous && Object.hasOwn(spec.ambiguous, letter)) {
      const codeLike = [...rest].some(char => spec.inline.includes(char)) && !(spec.ambiguous[letter] === 'dot' && rest.startsWith('.'));
      return codeLike ? { inline: true, value: '' } : {};
    }
    if (spec.digits?.includes(letter)) {
      // perl -0x1F 같은 16진 값과 ruby -W:카테고리도 값으로 건너뜁니다.
      if (letter === 'W' && rest.startsWith(':')) return {};
      const number = /^(?:x[0-9A-Fa-f]+|[0-9]+)/u.exec(rest);
      if (number) pos += number[0].length;
      continue;
    }
    if (letter === 'd' && spec === shortOptionSpecs.perl && /^t?:/u.test(rest)) return {};
  }
  return {};
}

const commandName = value => basename(String(value || '')).toLowerCase().replace(/\.(?:exe|cmd|bat)$/u, '');
const pathWords = text => String(text || '').split(/[\s;|&()<>`'"=:,]+/u).filter(Boolean).slice(0, 200);
const textArgs = value => (Array.isArray(value) ? value.slice(0, 200).map(item => String(item ?? '')) : []);

// 셸 문자열을 명령 단위로 나눕니다(&&, ||, ;, |, 줄바꿈). 따옴표 안의 구분 기호는 그대로 두는 정도만 처리합니다.
function shellSegments(text) {
  const segments = [];
  let word = '';
  let words = [];
  let quote = '';
  const flushWord = () => { if (word) words.push(word); word = ''; };
  const flushSegment = () => { flushWord(); if (words.length) segments.push(words); words = []; };
  for (const char of String(text || '').slice(0, 8192)) {
    if (quote) {
      if (char === quote) quote = '';
      else word += char;
    } else if (char === '"' || char === "'") quote = char;
    else if (/\s/u.test(char) && char !== '\n') flushWord();
    else if (';|&\n()'.includes(char)) flushSegment();
    else word += char;
  }
  flushSegment();
  return segments.slice(0, 40);
}

// 실행기의 위치 인자(부명령)와 폴더 옵션 값을 찾습니다. '--' 뒤는 모두 위치 인자입니다.
function scanArgs(args, valueFlags = runnerValueFlags) {
  const subs = [];
  let dir = '';
  for (let index = 0; index < args.length; index += 1) {
    const arg = args[index];
    if (arg === '--') { subs.push(...args.slice(index + 1)); break; }
    const eq = /^(--?[\w-]+)=(.*)$/su.exec(arg);
    if (eq) { if (dirFlags.has(eq[1])) dir = eq[2]; continue; }
    if (valueFlags.has(arg)) {
      if (dirFlags.has(arg)) dir = args[index + 1] || '';
      index += 1;
      continue;
    }
    if (arg.startsWith('-')) continue;
    subs.push(arg);
  }
  return { subs, dir };
}

function packageProbes(spec) {
  const pkg = String(spec || '').replace(/^npm:/u, '');
  if (!pkg || pkg.startsWith('.') || pkg.startsWith('/')) return [];
  const name = pkg.startsWith('@') ? pkg.split('/').slice(0, 2).join('/').replace(/(.)@[^/]*$/u, '$1') : pkg.replace(/@.*$/u, '');
  const bin = name.split('/').pop();
  return [`node_modules/.bin/${bin}`, `node_modules/${name}/package.json`];
}

// 경로를 직접 적지 않고도 작업 폴더의 코드를 실행할 수 있는 설정을 알아봅니다(패키지 스크립트 실행기, 모듈 실행, 셸 문자열 등).
// reasons: 카드에 보일 경고 종류. probes: 그 실행기가 읽는 것으로 알려진 작업 폴더 안 파일(있으면 해시에 넣음).
// whenPresent: 작업 폴더에 있을 때만 그 경고가 해당하는 파일(예: npx는 작업 폴더에 설치된 같은 이름의 프로그램을 먼저 실행).
// candidates: 셸 문자열·코드 문자열·로더 환경 변수 안에서 꺼낸 경로 후보. base: 셸의 cd나 폴더 옵션으로 옮긴 작업 폴더 안 위치.
export function analyzeServerRunner(server, depth = 0, base = '') {
  const out = { reasons: new Set(), probes: [], whenPresent: [], candidates: [], interpreter: false };
  if (server?.transport !== 'stdio' || depth > 4) return out;
  const merge = inner => {
    inner.reasons.forEach(reason => out.reasons.add(reason));
    out.probes.push(...inner.probes);
    out.whenPresent.push(...inner.whenPresent);
    out.candidates.push(...inner.candidates);
    out.interpreter ||= inner.interpreter;
  };
  const sub = (command, args, at = base) => merge(analyzeServerRunner({ transport: 'stdio', command, args }, depth + 1, at));
  const at = (dir, file) => posix.normalize(posix.join(isAbsolute(dir) ? dir : posix.join(base || '.', dir || '.'), file));
  const shellText = text => {
    out.reasons.add('shell');
    out.candidates.push(...pathWords(text));
    let cwd = base;
    for (const words of shellSegments(text)) {
      const rest = words.slice(words.findIndex(word => !/^\w+=/u.test(word)));
      if (!rest.length || /^\w+=/u.test(rest[0])) continue;
      if (rest[0] === 'cd') { cwd = rest[1] ? (isAbsolute(rest[1]) ? rest[1] : posix.join(cwd || '.', rest[1])) : cwd; continue; }
      sub(rest[0], rest.slice(1), cwd);
    }
  };
  const name = commandName(server.command);
  const args = textArgs(server.args);

  for (const [key, value] of Object.entries(server.env && typeof server.env === 'object' ? server.env : {})) {
    // 코드를 불러오는 환경 변수는 경고하고 값 안의 경로를 모두 해시 후보로 봅니다. 다른 변수는 코드·설정 파일로 보이는 경로만
    // 후보로 봅니다(서버가 읽어 실행할 수 있는 플러그인·설정 파일은 잡고, 로그·데이터 파일 때문에 승인이 풀리지 않게).
    if (loaderEnv.has(key)) {
      out.reasons.add('env');
      out.candidates.push(...pathWords(value));
    } else {
      out.candidates.push(...pathWords(value).filter(word => codeFile.test(word)));
    }
  }

  // 감싸는 명령(env, sudo, timeout, corepack, op run --, …)은 벗기고 그 뒤의 실제 명령을 봅니다.
  if (Object.hasOwn(wrapperValueFlags, name)) {
    const flags = new Set(wrapperValueFlags[name]);
    let index = 0;
    if (name === 'op' || name === 'dotenvx') {
      const dash = args.indexOf('--');
      if (args[0] === 'run' && dash > 0) sub(args[dash + 1], args.slice(dash + 2));
      return out;
    }
    for (; index < args.length; index += 1) {
      const arg = args[index];
      if (name === 'env' && (arg === '-S' || arg === '--split-string')) { shellText(args[index + 1] || ''); return out; }
      if (name === 'env' && /^(?:-S|--split-string=)./u.test(arg)) { shellText(arg.replace(/^(?:-S|--split-string=)/u, '')); return out; }
      if (flags.has(arg)) { index += 1; continue; }
      if (arg.startsWith('-') || /^\w+=/u.test(arg)) continue;
      break;
    }
    if (name === 'timeout') index += 1;
    if (index < args.length) sub(args[index], args.slice(index + 1));
    return out;
  }

  if (shellNames.has(name)) {
    const flag = args.findIndex(arg => /^-[a-z]*c[a-z]*$/u.test(arg));
    if (flag >= 0) shellText(args[flag + 1] || '');
  }

  const scanned = scanArgs(args);
  const subs = scanned.subs;
  const dir = scanned.dir;

  if (packageManagers.has(name) || packageExecs.has(name)) {
    const head = packageExecs.has(name) ? 'exec' : subs[0] || '';
    const execLike = packageExecs.has(name) || (name === 'npm' && ['exec', 'x'].includes(head)) || (['pnpm', 'yarn'].includes(name) && head === 'exec') || (name === 'bun' && head === 'x');
    const remoteOnly = ['pnpm', 'yarn'].includes(name) && head === 'dlx';
    // npm exec -c "…" / --call "…"는 셸 문자열을 실행합니다.
    const call = args.findIndex(arg => arg === '-c' || arg === '--call');
    const callEq = args.find(arg => arg.startsWith('--call='));
    if (execLike && (call >= 0 || callEq)) shellText(callEq ? callEq.slice('--call='.length) : args[call + 1] || '');
    else if (execLike) {
      const pkgAt = args.findIndex(arg => arg === '--package' || arg === '-p');
      const pkgFlag = args.find(arg => arg.startsWith('--package='))?.slice('--package='.length) || (pkgAt >= 0 ? args[pkgAt + 1] : '');
      const spec = pkgFlag || (packageExecs.has(name) ? subs[0] : subs[1]);
      out.whenPresent.push({ reason: 'package', paths: packageProbes(spec).map(path => at(dir, path)) });
    } else if (!remoteOnly) {
      out.reasons.add('script');
      out.probes.push(at(dir, 'package.json'));
    }
  }

  if (name === 'node' || name === 'nodejs') {
    if (args.some(arg => arg === '--run' || arg.startsWith('--run='))) {
      out.reasons.add('script');
      out.probes.push(at(dir, 'package.json'));
    }
  }

  // 명령줄 코드(-e, --eval=, 묶인 짧은 옵션)와 Python의 -c·-m입니다. 인터프리터별 짧은 옵션 표(shortOptionSpecs)로 묶음을 한 글자씩 읽습니다.
  const python = /^python(?:\d+(?:\.\d+)?)?$|^pypy3?$/u.test(name);
  const spec = shortOptionSpecs[python ? 'python' : name === 'nodejs' ? 'node' : name];
  if (spec) {
    const valueFlags = new Set(interpreterValueFlags[name === 'nodejs' ? 'node' : name] || []);
    const addInline = value => { out.reasons.add('inline'); out.candidates.push(...pathWords(value)); };
    const addModule = value => {
      if (!/^[\w.]+$/u.test(value || '')) return;
      out.reasons.add('module');
      const path = value.split('.').join('/');
      out.probes.push(at(dir, `${path}.py`), at(dir, `${path}/__init__.py`), at(dir, `${path}/__main__.py`));
    };
    // 첫 번째는 스크립트 이름에서 멈추는 순서 분석, 두 번째는 인자 전체를 훑는 확인입니다(놓친 경우 대비, 잘못 경고하는 쪽으로 기움).
    for (const stopAtScript of [true, false]) {
      for (let index = 0; index < args.length; index += 1) {
        const arg = args[index];
        if (arg === '--') break;
        if (valueFlags.has(arg)) { index += 1; continue; }
        const long = /^--([\w-]+)(?:=(.*))?$/su.exec(arg);
        if (long) {
          if (spec.longInline?.includes(long[1])) {
            addInline(long[2] ?? args[index + 1]);
            if (long[2] === undefined) index += 1;
          }
          continue;
        }
        if (/^-[A-Za-z0-9]/u.test(arg)) {
          const found = readShortBundle(spec, arg.slice(1));
          if (found.inline || found.module) {
            const value = found.value || args[index + 1] || '';
            if (found.inline) addInline(value); else addModule(value);
            if (!found.value) index += 1;
            if (stopAtScript && python) break;
          } else if (found.takesNext) index += 1;
          continue;
        }
        if (stopAtScript) break;
      }
      if (!stopAtScript || out.reasons.has('inline') || out.reasons.has('module')) break;
    }
  }
  if (name === 'deno' && subs[0] === 'eval') out.reasons.add('inline');

  const runner = projectRunners[name];
  if (runner && (!runner.subs || runner.subs.includes(subs[0]))) {
    out.reasons.add('project');
    out.probes.push(...runner.files.map(file => at(dir, file)));
  }
  if (interpreters.test(name)) out.interpreter = true;
  return out;
}

// stdio 서버의 명령·인자가 가리키는 작업 폴더 안 파일과 폴더입니다. 명령은 '/'가 있을 때만 경로로 봅니다(없으면 PATH에서 찾음).
// 인자는 그대로와 '--opt=값'의 값을 봅니다. 작업 폴더 자체는 빼고, 실제로 있는 것만 담습니다.
async function localTargets(servers, root, opaque = new Map()) {
  const found = new Map();
  const addReason = (server, reason) => {
    if (!opaque.has(server.name)) opaque.set(server.name, new Set());
    opaque.get(server.name).add(reason);
  };
  for (const server of servers) {
    if (server?.transport !== 'stdio') continue;
    const runner = analyzeServerRunner(server);
    runner.reasons.forEach(reason => addReason(server, reason));
    for (const group of runner.whenPresent) {
      for (const path of group.paths) {
        if (await lstat(resolve(root, path)).catch(() => null)) { addReason(server, group.reason); runner.probes.push(path); }
      }
    }
    // 인터프리터에 작업 폴더(또는 그 안 폴더)를 넘기면 폴더 안 진입 파일이 실행됩니다.
    if (runner.interpreter) {
      for (const arg of textArgs(server.args)) {
        const text = arg;
        if (!text || text.startsWith('-') || text.length > 4096) continue;
        const lexical = isAbsolute(text) ? resolve(text) : resolve(root, text);
        if (lexical !== root && !insideRoot(root, lexical)) continue;
        const info = await stat(lexical).catch(() => null);
        if (!info?.isDirectory()) continue;
        addReason(server, 'folder');
        const rel = relative(root, lexical);
        runner.probes.push(...['package.json', 'index.js', '__main__.py'].map(file => (rel ? `${rel}/${file}` : file)));
      }
    }
    const candidates = [
      ...runner.probes,
      ...runner.candidates,
      ...(String(server.command || '').includes('/') ? [server.command] : []),
      ...textArgs(server.args).flatMap(arg => {
        const text = String(arg || '');
        const eq = /^--?[\w.-]+=(.+)$/u.exec(text);
        return eq ? [text, eq[1]] : [text];
      }),
    ];
    for (const candidate of candidates) {
      if (!candidate || candidate.length > 4096 || /[\0\n]/u.test(candidate)) continue;
      const lexical = isAbsolute(candidate) ? resolve(candidate) : resolve(root, candidate);
      if (!insideRoot(root, lexical)) continue;
      const rel = relative(root, lexical).split(sep).join('/');
      if (found.has(rel)) { found.get(rel).servers.add(server.name); continue; }
      const link = await lstat(lexical).catch(() => null);
      if (!link) continue;
      const real = await realpath(lexical).catch(() => '');
      const info = real ? await stat(real).catch(() => null) : null;
      const kind = info?.isDirectory() ? 'dir' : info?.isFile() ? 'file' : 'other';
      const inside = Boolean(real && insideRoot(root, real));
      // 작업 사본(worktree)에서도 같은 해시가 나오도록, 작업 폴더 안의 실제 위치는 작업 폴더 기준 상대 경로로 둡니다.
      const where = inside ? relative(root, real).split(sep).join('/') : real;
      found.set(rel, { path: rel, kind, real, where, inside, size: info?.size || 0, servers: new Set([server.name]) });
      if (found.size > MAX_LOCAL_FILES) return null;
    }
  }
  return [...found.values()];
}

// 승인 해시입니다. 작업 폴더 안을 가리키는 것이 없으면 예전처럼 .mcp.json 바이트의 SHA-256 그대로입니다(기존 승인 유지).
// 있으면 각 경로의 실제 위치와 파일 내용 해시를 함께 묶습니다. 링크가 바뀌거나 파일 내용이 바뀌면 해시가 달라집니다.
async function approvalHash(bytes, targets) {
  const base = sha256Hex(bytes);
  if (!targets.length) return base;
  const parts = [];
  for (const target of [...targets].sort((a, b) => a.path.localeCompare(b.path))) {
    let content = '-';
    if (target.kind === 'file' && target.inside) {
      // 크기와 관계없이 전체를 스트리밍으로 해시합니다. 읽지 못하면 승인할 수 없는 상태로 둡니다.
      content = await hashFile(target.real).catch(() => null);
      if (content === null) return null;
    }
    parts.push([target.path, target.kind, target.where, content]);
  }
  return sha256Hex(Buffer.from(JSON.stringify({ v: 2, mcp: base, files: parts })));
}

const reasonOrder = ['script', 'package', 'module', 'project', 'shell', 'inline', 'folder', 'env'];

function publicTarget(target) {
  return { path: target.path, kind: target.kind === 'dir' ? 'dir' : 'file', servers: [...target.servers] };
}

// 승인 카드에 보일 내용입니다. 실제로 실행될 command·args·env를 ${workspace} 치환까지 마친 그대로 보여 줍니다.
function displayServer(server) {
  if (server.transport === 'stdio') {
    return {
      name: server.name,
      transport: 'stdio',
      command: server.command,
      args: [...(server.args || [])],
      env: Object.entries(server.env || {}).map(([key, value]) => `${key}=${value}`),
    };
  }
  return { name: server.name, transport: server.transport, url: server.url, headers: Object.keys(server.headers || {}) };
}

export function openProjectMcpApprovals({ file, now = () => new Date() }) {
  let state = { version: 1, workspaces: {} };
  try {
    const parsed = JSON.parse(readFileSync(file, 'utf8'));
    if (parsed?.workspaces && typeof parsed.workspaces === 'object') state = { version: 1, workspaces: parsed.workspaces };
  } catch {}

  function save() {
    const entries = Object.entries(state.workspaces)
      .sort((a, b) => String(a[1]?.at || '').localeCompare(String(b[1]?.at || '')))
      .slice(-MAX_WORKSPACES);
    state.workspaces = Object.fromEntries(entries);
    const tmp = `${file}.${process.pid}.${randomBytes(4).toString('hex')}.tmp`;
    writeFileSync(tmp, JSON.stringify(state, null, 2), { mode: 0o600 });
    chmodSync(tmp, 0o600);
    renameSync(tmp, file);
  }

  async function approvalKey(cwd) {
    return realpath(cwd).catch(() => '');
  }

  // status: none(파일 없음·서버 없음) | invalid(읽을 수 없음) | pending(승인 전 또는 내용 바뀜) | approved | rejected
  async function inspect(cwd) {
    const read = await readProjectFile(cwd);
    if (!read) return { status: 'none' };
    if (read.tooLarge) return { status: 'invalid', file: read.filePath, reason: '파일이 너무 큽니다.' };
    const configHash = sha256Hex(read.bytes);
    let servers;
    try {
      servers = parseProjectMcpText(read.bytes.toString('utf8'));
    } catch {
      return { status: 'invalid', hash: configHash, file: read.filePath, reason: 'JSON 형식이 아닙니다.' };
    }
    if (!servers.length) return { status: 'none', hash: configHash };
    const resolved = resolveMcpServersForWorkspace(servers, read.root);
    const opaque = new Map();
    const targets = await localTargets(resolved, read.root, opaque);
    const hash = targets && await approvalHash(read.bytes, targets);
    if (!hash) return { status: 'invalid', hash: configHash, file: read.filePath, reason: `작업 폴더 안 경로가 ${MAX_LOCAL_FILES}개보다 많거나, 실행할 파일을 읽을 수 없어 내용을 확인하지 못했습니다.` };
    const entry = state.workspaces[read.root];
    const status = entry?.hash === hash ? (entry.decision === 'approve' ? 'approved' : 'rejected') : 'pending';
    const changed = Boolean(entry && entry.hash !== hash);
    // 바뀐 것이 .mcp.json인지, 그대로인데 실행할 파일만 바뀌었는지 구분합니다(예전 기록은 .mcp.json 해시를 따로 두지 않았음).
    const configSame = entry && (entry.configHash ? entry.configHash === configHash : entry.hash === configHash);
    return {
      status,
      hash,
      configHash,
      file: read.filePath,
      changed,
      ...(changed ? { changedPart: configSame ? 'files' : 'config' } : {}),
      localFiles: targets.map(publicTarget),
      opaque: [...opaque].map(([server, reasons]) => ({ server, reasons: reasonOrder.filter(reason => reasons.has(reason)) })),
      servers: resolveMcpServersForWorkspace(servers, cwd).map(displayServer),
    };
  }

  // 사용자가 본 해시와 지금 파일의 해시가 같을 때만 기록합니다. 그 사이 파일이 바뀌었으면 다시 보여 줍니다.
  async function decide(cwd, hash, decision) {
    const info = await inspect(cwd);
    if (!['pending', 'approved', 'rejected'].includes(info.status)) throw errorWith(409, '승인할 .mcp.json이 없습니다.');
    if (info.hash !== hash) throw errorWith(409, '.mcp.json 내용이 바뀌었습니다. 새 내용을 확인한 뒤 다시 고르세요.');
    const key = await approvalKey(cwd);
    state.workspaces[key] = { hash, configHash: info.configHash, decision: decision === 'approve' ? 'approve' : 'reject', at: now().toISOString() };
    save();
    return inspect(cwd);
  }

  // 턴에 붙일 서버입니다. 승인한 해시와 지금 해시(.mcp.json과 실행할 작업 폴더 안 파일)가 같을 때만, 그 바이트로 만든 목록을 돌려줍니다.
  // approvalRoot: 작업 사본(worktree)에서 도는 턴은 방 폴더의 승인을 쓰되 내용은 작업 사본 파일로 다시 확인합니다.
  async function approvedServers(cwd, { approvalRoot } = {}) {
    const read = await readProjectFile(cwd);
    if (!read?.bytes) return [];
    const key = await approvalKey(approvalRoot || cwd);
    const entry = state.workspaces[key];
    if (!entry || entry.decision !== 'approve') return [];
    let servers;
    try {
      servers = parseProjectMcpText(read.bytes.toString('utf8'));
    } catch {
      return [];
    }
    const targets = await localTargets(resolveMcpServersForWorkspace(servers, read.root), read.root);
    const hash = targets && await approvalHash(read.bytes, targets);
    return hash && entry.hash === hash ? servers : [];
  }

  return { inspect, decide, approvedServers };
}
