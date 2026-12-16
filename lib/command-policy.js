// 통합 안전 명령 실행 정책·실행기(quorum_run_command)와 dotfile 안전 화이트리스트입니다.
// 세 에이전트(Claude·Codex·Antigravity)가 빌드·테스트·검증 명령을 공통 정책 아래 실행하도록 합니다.
import { commandStatus } from './check-result.js';
import { randomBytes } from 'node:crypto';
import { nativeTools, runNativeShell } from './tool-runtime.js';
import { spawn } from 'node:child_process';
import { readdir, realpath } from 'node:fs/promises';
import { dirname, isAbsolute, join, relative, resolve as resolvePath, sep } from 'node:path';
import { fileURLToPath } from 'node:url';
import { maskSecret } from './gh-accounts.js';
import { readJsonBody, replyJson } from './mcp-http.js';

export const shellServer = 'quorum';
export const shellTool = 'quorum_run_command';
export const shellClaudeTool = `mcp__${shellServer}__${shellTool}`;
// Match the native runner's bounded report buffer. Only a verdict and the
// smaller redacted display excerpt leave the command runner.
const reportLimit = 2 * 1024 * 1024;
export const shellLimits = Object.freeze({
  perTurn: 40,
  timeoutMs: 300000,
  maxTimeoutMs: 900000,
  maxOutputBytes: 32768,
});
export const shellInstruction = [
  `빌드·테스트·타입체크·린트 등 검증 명령과 호스트 Git/GitHub 작업(git branch/add/commit/push, gh run/pr)은 Quorum MCP 도구 ${shellTool}(서버 ${shellServer})을 사용해 실행할 수 있습니다.`,
  '특히 에이전트 샌드박스가 .git/ 쓰기나 SSH/네트워크를 막을 경우에도 quorum_run_command를 사용하세요. 프로젝트 안 경로만 쓰는 조회·테스트 명령은 바로 실행되고, 그 밖의 명령은 사용자 승인 후(전체 권한 모드에서는 자동 승인) 실행됩니다.',
  '알려진 위험 명령 일부는 막지만 모든 위험 명령을 막지는 못하며, 전체 권한 모드에서는 프로젝트 밖 접근도 막지 않습니다.',
  '비공개 GitHub 저장소 조회 시 gh가 404를 반환하면 로그인 없는 headless 브라우저로 우회하지 말고, gh auth status로 다른 로그인 계정을 확인한 뒤 GH_TOKEN="$(gh auth token -u <계정>)" gh ... 형태로 조회하세요(토큰 값은 절대 출력 금지).',
].join(' ');

export const readOnlyShellInstruction = [
  `읽기 전용(질문·판단) 턴에서도 조회 목적의 명령(gh run/pr/workflow/release/repo/api, git status/log/diff/show/ls-remote, GET curl 등)은 Quorum MCP 도구 ${shellTool}(서버 ${shellServer})으로 바로 실행해 직접 확인할 수 있습니다.`,
  '자체 샌드박스가 외부 네트워크나 gh 실행을 막을 때는 quorum_run_command로 실행하세요. 파일 수정·push·배포 실행 등 변경 명령은 읽기 전용 턴에서 차단됩니다.',
].join(' ');

const scriptPath = fileURLToPath(new URL('./quorum-mcp.js', import.meta.url));
const shellError = (status, message) => Object.assign(Error(message), { status });

const safeDotRoots = new Set([
  '.gitignore',
  '.gitattributes',
  '.editorconfig',
  '.nvmrc',
  '.node-version',
  '.npmrc',
  '.env.example',
  '.env.sample',
  '.prettierignore',
  '.eslintignore',
]);

export function isSafeDotPath(relPath) {
  if (typeof relPath !== 'string' || !relPath) return false;
  const parts = relPath.split(/[\\/]+/u).filter(Boolean);
  if (!parts.length) return false;
  const first = parts[0];
  // 비밀키·Git 내부·에이전트/클라우드 자격 폴더는 무조건 차단합니다.
  if (['.git', '.aws', '.ssh', '.claude', '.codex', '.gnupg'].includes(first)) return false;
  if (first === '.env' || (first.startsWith('.env.') && first !== '.env.example' && first !== '.env.sample')) return false;
  if (first === '.github') return true;
  if (first === '.vscode') {
    return parts.length === 2 && ['settings.json', 'extensions.json'].includes(parts[1]);
  }
  if (parts.length === 1) {
    if (safeDotRoots.has(first)) return true;
    if (/^\.(?:eslint|prettier|stylelint|babelrc)/u.test(first)) return true;
  }
  return !parts.some(part => part.startsWith('.'));
}

// 실행 전에 늘 막는 명령입니다. 전체 권한에서도 적용하지만, 문자열 검사라 우회될 수 있는 보조 장치입니다.
// 따옴표·역슬래시를 뺀 형태에도 한 번 더 적용합니다.
const blockedPatterns = [
  /\b(?:sudo|su|doas)\b/u,
  /\b(?:mkfs(?:\.\w+)?|fdisk|diskutil\s+erase|shutdown|reboot|halt|poweroff)\b/u,
  /\bdd\s+if=/u,
  /\brm\s+-[^\s]*r[^\s]*f[^\s]*\s+(?:\/|~|\$HOME|\.\.)(?:\s|$|\/)/u,
  // 재귀 삭제의 대상이 루트·홈·사용자 폴더·상위 폴더인 경우입니다(플래그 순서·분리 표기 포함).
  /\brm\s+(?:-\S+\s+)*-\S*[rR]\S*\s+(?:-\S+\s+)*(?:(?:\/|~|\$\{?HOME\}?|\.\.)(?:\s|$|\/)|\/(?:Users|home)\/[^/\s]+\/?(?:\s|$))/u,
  /\bchmod\s+(?:-R\s+)?777\s+(?:\/|~|\$HOME)/u,
  /\b(?:curl|wget)\b[^|]*\|\s*(?:sh|bash|zsh)\b/u,
  /<\(\s*(?:curl|wget)\b/u,
  /(?:~|\$\{?HOME\}?)\/\.(?:ssh|aws|gnupg|npmrc|netrc)/u,
  /\bsecurity\s+(?:find-|dump-keychain|export\b|unlock-keychain|delete-)/u,
  /(?:^|\s)(?:cat|head|tail|less|more|sed|awk|grep|rg|bat|strings|base64|xxd)\s+(?:[^\n]*[\s/])?\.env(?!(?:\.example|\.sample)(?:\s|$))(?:\.[^\s/]+)?(?:\s|$)/iu,
  /<\s*(?:[^\s]*\/)?\.env(?!(?:\.example|\.sample)(?:\s|$))(?:\.[^\s/]+)?(?:\s|$)/iu,
  /\bgit\s+push\b[^\n]*?(?:--force\b|\s-f\b)/u,
  /\bgit\s+push\b[^\n]*\s\+[^\s]/u,
  /\bgit\s+reset\s+--hard\s+origin/u,
  // 화면 인증·승인 기록이 있는 보호 폴더와, 터미널 토큰·연결 코드를 만드는 명령입니다. 사람이 자기 터미널에서만 씁니다.
  /Application(?:\\?\s|%20)Support\/Quorum(?:\\?\s|%20)Studio/iu,
  /\.local\/state\/quorum-studio/iu,
  /(?:cli\.js|\bquorum)["']?\s+(?:local-token|connect-code)\b/u,
];

// ---------------------------------------------------------------------------
// 자동 허용(allow) 판정: 명령마다 허용하는 옵션과 인자 형태만 통과시킵니다. 목록에 없는 옵션이 하나라도 있으면 승인을 묻습니다.
// 경로 인자는 '~'·'..'·변수·.env·비밀 폴더를 거부하고, 절대 경로는 작업 폴더 안일 때만 받습니다.
// 실제 위치(링크를 따라간 위치)는 실행 직전에 confirmWorkspacePaths로 다시 확인합니다.

// 출력 합치기와 /dev/null 버리기는 그대로 허용합니다.
const harmlessRedirect = /(?:^|\s)(?:[12&]?>\s*\/dev\/null|2>&1)(?=\s|$)/gu;

// 따옴표 밖의 &&로 나눕니다. 그 밖의 연결·리디렉션(;, |, &, `, <, >, 줄바꿈)이 따옴표 밖에 있으면 null입니다.
// pipes가 true면 파이프(|)도 구간 경계로 봅니다(읽기 전용 판정용).
function splitCommand(command, { pipes = false } = {}) {
  const segments = [];
  let current = '';
  let quote = '';
  for (let i = 0; i < command.length; i += 1) {
    const ch = command[i];
    if (quote) {
      if (ch === '\\' && quote === '"' && i + 1 < command.length) { current += ch + command[i + 1]; i += 1; continue; }
      if (ch === quote) quote = '';
      current += ch;
      continue;
    }
    if (ch === '\'' || ch === '"') { quote = ch; current += ch; continue; }
    if (ch === '\\' && i + 1 < command.length) { current += ch + command[i + 1]; i += 1; continue; }
    if (ch === '&' && command[i + 1] === '&') { segments.push(current.trim()); current = ''; i += 1; continue; }
    if (ch === '|' && pipes && command[i + 1] !== '|') { segments.push(current.trim()); current = ''; continue; }
    if (';|&`<>\n\r'.includes(ch)) return null;
    current += ch;
  }
  if (quote) return null;
  segments.push(current.trim());
  return segments.every(Boolean) ? segments : null;
}

// 구간 하나를 셸 단어로 나눕니다. 셸 확장(변수·명령 치환·중괄호·괄호·앞쪽 ~)이 있으면 null입니다.
// glob: 따옴표 밖 *가 있음, risky: 따옴표 밖 ?나 [가 있음(어떤 파일과 맞을지 미리 알 수 없음).
function shellWords(segment) {
  const words = [];
  let cur = null;
  const word = () => (cur ||= { text: '', glob: false, risky: false });
  for (let i = 0; i < segment.length;) {
    const ch = segment[i];
    if (/\s/u.test(ch)) { if (cur) words.push(cur); cur = null; i += 1; continue; }
    if (ch === '\'') {
      const end = segment.indexOf('\'', i + 1);
      if (end < 0) return null;
      word().text += segment.slice(i + 1, end);
      i = end + 1;
      continue;
    }
    if (ch === '"') {
      let j = i + 1;
      let out = '';
      while (j < segment.length && segment[j] !== '"') {
        if (segment[j] === '\\' && '"\\$`'.includes(segment[j + 1] || '')) { out += segment[j + 1]; j += 2; continue; }
        if (segment[j] === '$' || segment[j] === '`') return null;
        out += segment[j];
        j += 1;
      }
      if (j >= segment.length) return null;
      word().text += out;
      i = j + 1;
      continue;
    }
    if (ch === '\\') {
      if (i + 1 >= segment.length) return null;
      word().text += segment[i + 1];
      i += 2;
      continue;
    }
    if ('$`(){}<>;|&!'.includes(ch)) return null;
    if (ch === '~' && !cur) return null;
    if (ch === '*') word().glob = true;
    if (ch === '?' || ch === '[') word().risky = true;
    word().text += ch;
    i += 1;
  }
  if (cur) words.push(cur);
  return words;
}

// 대소문자를 구분하지 않습니다(macOS 기본 파일 시스템은 대소문자를 구분하지 않음).
const secretPathPart = /^(?:\.env(?!\.(?:example|sample)$).*|\.git|\.ssh|\.aws|\.gnupg|\.claude|\.codex|\.netrc|\.npmrc)$/iu;

function insidePath(root, target) {
  const rel = relative(root, target);
  return rel === '' || (!rel.startsWith('..') && !isAbsolute(rel));
}

// 경로 인자 하나를 확인하고, 실행 직전 확인용으로 ctx.paths에 담습니다. *는 마지막 이름 부분에서만 받습니다.
function pathOk(word, ctx) {
  const text = word.text;
  if (!text || text.length > 1000 || word.risky || text.includes('$') || text.startsWith('~')) return false;
  const parts = text.split('/');
  if (parts.some(part => part === '..' || secretPathPart.test(part))) return false;
  // *는 마지막 이름 부분에서만 받고, 점으로 시작하는 글롭(sh에서 '.'·'..'·숨김 파일과 맞음)은 받지 않습니다.
  if (word.glob && (parts.slice(0, -1).some(part => part.includes('*')) || parts.at(-1).startsWith('.'))) return false;
  if (isAbsolute(text) && (!ctx.cwd || !insidePath(ctx.cwd, resolvePath(text.replace(/\*/gu, 'x'))))) return false;
  const pattern = word.glob ? parts.at(-1) : '';
  const fixed = word.glob ? parts.slice(0, -1).join('/') || (isAbsolute(text) ? '/' : '.') : text;
  ctx.paths.push({ path: fixed, base: ctx.dir, pattern });
  return true;
}
const allPaths = (items, ctx) => items.every(item => pathOk(item, ctx));

// 옵션 정의로 인자를 나눕니다. 정의에 없는 옵션이 있으면 null입니다.
// short: 값 없는 한 글자 옵션, shortValue: 값을 받는 한 글자 옵션 → 값 검사, long: 값 없는 긴 옵션,
// longValue: 값을 받는 긴 옵션 → 값 검사, numeric: -20 같은 숫자 옵션 허용.
function parseOptions(words, spec, ctx) {
  const positionals = [];
  const seen = new Set();
  for (let i = 0; i < words.length; i += 1) {
    const w = words[i];
    const text = w.text;
    if (text === '--') { positionals.push(...words.slice(i + 1)); break; }
    if (text.startsWith('--')) {
      const eq = text.indexOf('=');
      const name = eq < 0 ? text.slice(2) : text.slice(2, eq);
      if (spec.long?.has(name) && eq < 0) { seen.add(name); continue; }
      const check = spec.longValue && Object.hasOwn(spec.longValue, name) ? spec.longValue[name] : null;
      if (!check) return null;
      let value;
      if (eq >= 0) value = { ...w, text: text.slice(eq + 1) };
      else { value = words[i + 1]; i += 1; }
      if (!value || !check(value, ctx)) return null;
      seen.add(name);
      continue;
    }
    if (text.startsWith('-') && text.length > 1) {
      if (spec.numeric && /^-\d+$/u.test(text)) continue;
      for (let k = 1; k < text.length; k += 1) {
        const flag = text[k];
        if (spec.short?.includes(flag)) { seen.add(flag); continue; }
        const check = spec.shortValue && Object.hasOwn(spec.shortValue, flag) ? spec.shortValue[flag] : null;
        if (!check) return null;
        let value;
        if (k + 1 < text.length) value = { ...w, text: text.slice(k + 1) };
        else { value = words[i + 1]; i += 1; }
        if (!value || !check(value, ctx)) return null;
        seen.add(flag);
        break;
      }
      continue;
    }
    positionals.push(w);
  }
  return { positionals, seen };
}

const num = value => /^[+-]?\d+[kKmMgG]?$/u.test(value.text);
const anyValue = () => true;
const nameValue = value => /^[\w.,:@+=-]+$/u.test(value.text);
const httpUrl = value => /^https?:\/\/\S+$/iu.test(value.text);
const getMethod = value => /^(?:GET|HEAD)$/iu.test(value.text);
const notFromFile = value => !value.text.startsWith('@');
const filesCommand = spec => (args, ctx) => {
  const parsed = parseOptions(args, spec, ctx);
  return Boolean(parsed) && allPaths(parsed.positionals, ctx);
};

// 테스트·빌드 실행기에 넘기는 인자입니다. 다음 옵션은 받지 않습니다(승인을 묻습니다).
// - 코드를 불러오거나 다른 실행 파일·셸·설정을 고르는 옵션(설정 파일·설정 값 덮어쓰기·플러그인 포함)
// - 출력·임시·캐시 폴더나 작업 기준 폴더를 고르는 옵션(지우거나 덮어쓸 수 있음)
// - 끝나지 않는 감시·화면 옵션(감시 끄기 --watch=false는 받음)
// 옵션 값과 위치 인자는 모두 경로 규칙으로 확인하고, '='·공백·따옴표가 든 값은 받지 않습니다(설정 값처럼 해석될 수 있음).
const execOptionNames = new Set([
  'exec', 'toolexec', 'import', 'require', 'r', 'loader', 'experimental-loader', 'eval', 'e', 'print', 'inspect', 'inspect-brk',
  'config', 'c', 'p', 'plugin', 'plugins', 'pre', 'pre-glob', 'shell', 'script-shell', 'node-options', 'override-ini', 'o', 'rcfile',
  'setupFiles', 'setupFilesAfterEnv', 'globalSetup', 'globalTeardown', 'resolve-plugins-relative-to', 'rulesdir', 'ignore-path',
  'userconfig', 'globalconfig', 'Z', 'overlay', 'modfile', 'pkgdir', 'ldflags', 'gcflags', 'asmflags',
  'basetemp', 'cache-dir', 'cacheDirectory', 'cache-location', 'rootdir', 'rootDir', 'root', 'cwd', 'dir', 'C', 'prefix', 'confcutdir',
  'test-reporter-destination', 'reporter-destination', 'output', 'output-file', 'outputFile', 'out', 'outDir', 'out-dir', 'outdir', 'outFile',
  'declarationDir', 'tsBuildInfoFile', 'generateTrace', 'target-dir', 'artifact-dir', 'manifest-path', 'coverageDirectory',
  'coverage.reportsDirectory', 'junitxml', 'junit-xml', 'html', 'log-file', 'result-log', 'cov-report', 'coverprofile', 'cpuprofile',
  'memprofile', 'blockprofile', 'mutexprofile', 'trace', 'outputdir', 'project', 'projects',
  'reportsDirectory', 'format', 'f', 'parser', 'resolver', 'customProviderModule', 'workspace',
  'watch', 'w', 'ui', 'open', 'api',
]);
// 옵션 이름은 대소문자·'-'·'_'·'.'을 무시하고 비교합니다(outDir·out-dir·out_dir·OUTDIR을 같게 봄).
const optionKey = name => name.toLowerCase().replace(/[-_.]/gu, '');
const deniedOptionKeys = new Set([...execOptionNames].map(optionKey));
const plainValue = text => !/[=\s'"]/u.test(text);
// longDash: go처럼 한 줄표 옵션도 긴 이름(-run, -count)으로 쓰는 도구입니다.
function runnerArgs(words, ctx, { longDash = false } = {}) {
  for (const w of words) {
    const text = w.text;
    if (w.risky || text.includes('$')) return false;
    if (text === '--') continue;
    const option = /^(--?)([A-Za-z][\w.-]*)(?:=(.*))?$/u.exec(text);
    if (option) {
      const [, dashes, name, value] = option;
      if (name === 'watch' && value === 'false') continue;
      // go는 -test.이름 형태도 같은 옵션입니다.
      const bare = longDash ? name.replace(/^test\./u, '') : name;
      // 점으로 나눈 이름(--coverage.reportsDirectory)은 전체와 각 부분을 모두 확인합니다.
      if ([bare, ...bare.split('.')].some(part => deniedOptionKeys.has(optionKey(part)))) return false;
      // 한 줄표 옵션은 여러 글자를 묶어 쓸 수 있으므로(-xc) 글자마다 확인합니다.
      if (dashes === '-' && !longDash && [...name].some(ch => deniedOptionKeys.has(optionKey(ch)))) return false;
      if (value !== undefined && (!plainValue(value) || !pathOk({ ...w, text: value || '.' }, ctx))) return false;
      continue;
    }
    if (text.startsWith('-') && !/^-\d+$/u.test(text)) return false;
    if (!plainValue(text) || !pathOk(w, ctx)) return false;
  }
  return true;
}

const lsSpec = { short: 'aAbBcCdeFfghiklmnopqrRsStTuUvwx1@%G', longValue: { color: nameValue } };
const catSpec = { short: 'benstuv' };
const headSpec = { short: 'qv', shortValue: { n: num, c: num }, numeric: true, longValue: { lines: num, bytes: num } };
const wcSpec = { short: 'clmwL' };
const statSpec = { short: 'LlnqrsxF', shortValue: { f: anyValue, t: anyValue } };
const fileSpec = { short: 'bhiIkLNz' };
const rgSpec = {
  short: 'iSswnNlcFvxoHIqUP0',
  shortValue: { t: nameValue, T: nameValue, g: anyValue, A: num, B: num, C: num, m: num, e: anyValue, r: anyValue, M: num, j: num, E: nameValue, d: num },
  long: new Set(['ignore-case', 'smart-case', 'case-sensitive', 'word-regexp', 'line-number', 'no-line-number', 'files-with-matches',
    'files-without-match', 'count', 'count-matches', 'fixed-strings', 'invert-match', 'line-regexp', 'files', 'only-matching', 'json',
    'vimgrep', 'no-heading', 'heading', 'with-filename', 'no-filename', 'column', 'no-column', 'trim', 'stats', 'multiline', 'pcre2',
    'no-messages', 'quiet', 'type-list', 'passthru', 'byte-offset', 'null', 'crlf', 'no-config', 'max-columns-preview', 'include-zero',
    'text', 'binary']),
  longValue: { type: nameValue, 'type-not': nameValue, glob: anyValue, iglob: anyValue, 'max-count': num, 'max-depth': num, 'max-columns': num,
    'after-context': num, 'before-context': num, context: num, regexp: anyValue, replace: anyValue, sort: nameValue, sortr: nameValue,
    color: nameValue, colors: anyValue, threads: num, 'max-filesize': nameValue, encoding: nameValue, engine: nameValue, 'context-separator': anyValue },
};
const grepSpec = {
  short: 'rinlcvwxEFGHhoqsLabIU',
  shortValue: { e: anyValue, A: num, B: num, C: num, m: num },
  long: new Set(['recursive', 'ignore-case', 'line-number', 'files-with-matches', 'files-without-match', 'count', 'invert-match',
    'word-regexp', 'line-regexp', 'extended-regexp', 'fixed-strings', 'basic-regexp', 'with-filename', 'no-filename', 'only-matching',
    'quiet', 'silent', 'null', 'text', 'binary', 'no-messages']),
  longValue: { include: anyValue, exclude: anyValue, 'exclude-dir': anyValue, 'include-dir': anyValue, color: nameValue, colour: nameValue,
    'max-count': num, context: num, 'after-context': num, 'before-context': num, regexp: anyValue },
};

// 첫 위치 인자가 검색어인 명령(rg·grep)입니다. -e나 --files가 있으면 위치 인자는 모두 경로입니다.
const searchCommand = spec => (args, ctx) => {
  const parsed = parseOptions(args, spec, ctx);
  if (!parsed) return false;
  const { positionals, seen } = parsed;
  const patternGiven = seen.has('e') || seen.has('regexp') || seen.has('files') || seen.has('type-list');
  if (!patternGiven && !positionals.length) return false;
  return allPaths(patternGiven ? positionals : positionals.slice(1), ctx);
};

// git은 조회용 하위 명령만 받습니다. 전역 옵션(-C, -c, --git-dir 등)은 하위 명령 앞에 오므로 받지 않습니다.
// 파일 쓰기·외부 실행·저장소 밖 비교·파일 읽기로 이어지는 옵션을 거르고, 절대 경로·'~'·'..'로 시작하는 인자는 받지 않습니다.
const gitDeniedOptions = new Set(['output', 'no-index', 'ext-diff', 'textconv', 'exec', 'upload-pack', 'receive-pack', 'config', 'git-dir',
  'work-tree', 'open-files-in-pager', 'contents', 'output-directory', 'ignore-revs-file', 'orderfile', 'O', 'o']);
const gitAllowSubcommands = new Set(['status', 'diff', 'log', 'show', 'rev-parse', 'ls-files', 'blame', 'branch']);
const gitReadOnlySubcommands = new Set(['ls-remote', 'describe', 'shortlog', 'tag']);
const gitListOptions = {
  branch: new Set(['a', 'r', 'v', 'vv', 'l', 'list', 'all', 'remotes', 'verbose', 'show-current', 'merged', 'no-merged', 'contains',
    'no-contains', 'sort', 'format', 'column', 'no-column', 'color', 'no-color', 'points-at', 'ignore-case', 'abbrev', 'no-abbrev']),
  tag: new Set(['l', 'list', 'n', 'sort', 'contains', 'no-contains', 'merged', 'no-merged', 'points-at', 'format', 'ignore-case']),
};
const gitArg = text => !(isAbsolute(text) || text.startsWith('~') || text.includes('$') || text.split('/').some(part => part === '..'));

function gitCommand(args, ctx, { readOnly }) {
  const sub = args[0]?.text;
  if (!sub || !(gitAllowSubcommands.has(sub) || (readOnly && gitReadOnlySubcommands.has(sub)))) return false;
  const listOnly = gitListOptions[sub];
  let afterDash = false;
  let listing = false;
  const names = [];
  for (const w of args.slice(1)) {
    const text = w.text;
    if (text === '--') { afterDash = true; continue; }
    if (!afterDash && text.startsWith('-') && text.length > 1) {
      const option = /^(--?)([A-Za-z][\w-]*)(?:=(.*))?$/u.exec(text);
      if (!option) {
        if (/^-\d+$/u.test(text)) continue;
        return false;
      }
      const [, dashes, name, value] = option;
      const key = dashes === '-' ? name[0] : name;
      if (gitDeniedOptions.has(key) || (sub === 'blame' && key === 'S')) return false;
      if (listOnly && !(dashes === '-' ? [...name].every(ch => listOnly.has(ch)) || listOnly.has(name) : listOnly.has(name))) return false;
      if (['l', 'list'].includes(key)) listing = true;
      if (value !== undefined && !gitArg(value)) return false;
      continue;
    }
    if (w.risky && !afterDash) return false;
    if (afterDash ? !pathOk(w, ctx) : !gitArg(text)) return false;
    if (!afterDash) names.push(w);
  }
  // branch·tag에 이름을 주면 만들기가 되므로, 목록 옵션(-l/--list)과 함께일 때만 받습니다.
  if (listOnly && names.length && !listing) return false;
  // 리비전과 경로를 구분할 수 없으므로 모두 실제 위치를 확인합니다(없는 이름은 상위 폴더로 확인).
  for (const w of names) ctx.paths.push({ path: w.text.replace(/[*?[].*$/u, '') || '.', base: ctx.dir, pattern: '' });
  return true;
}

// 조회용 gh 명령입니다. gh auth status는 토큰을 보여 주는 옵션을 받지 않습니다.
function ghCommand(args, ctx, { readOnly }) {
  const [group, action] = [args[0]?.text, args[1]?.text];
  if (group === 'auth') {
    if (action !== 'status') return false;
    const parsed = parseOptions(args.slice(2), { short: 'a', long: new Set(['active']), shortValue: { h: nameValue }, longValue: { hostname: nameValue } }, ctx);
    return Boolean(parsed) && !parsed.positionals.length;
  }
  const groups = readOnly ? ['run', 'pr', 'issue', 'workflow', 'release', 'repo'] : ['run', 'pr', 'issue', 'workflow'];
  if (!groups.includes(group) || !['list', 'view', 'status', 'checks', 'watch'].includes(action)) return false;
  return args.slice(2).every(w => !w.risky && !/^--?(?:web|w)$/u.test(w.text) && !/^-[A-Za-z]*w/u.test(w.text.startsWith('--') ? '' : w.text));
}

// gh api는 GET 조회만 읽기 전용으로 봅니다. 본문·필드·입력 파일·메서드 바꾸기는 받지 않습니다.
const ghApiSpec = {
  short: 'i', shortValue: { q: anyValue, t: anyValue, X: getMethod, H: value => /^accept\s*:/iu.test(value.text), p: nameValue },
  long: new Set(['paginate', 'include', 'silent', 'verbose', 'slurp']),
  longValue: { jq: anyValue, template: anyValue, method: getMethod, header: value => /^accept\s*:/iu.test(value.text), hostname: nameValue,
    cache: nameValue, preview: nameValue },
};
function ghApi(args, ctx) {
  const parsed = parseOptions(args, ghApiSpec, ctx);
  if (!parsed || parsed.positionals.length !== 1) return false;
  const endpoint = parsed.positionals[0].text;
  return endpoint !== 'graphql' && !endpoint.startsWith('-') && !/\s/u.test(endpoint);
}

// curl은 http(s) GET·HEAD 조회만 읽기 전용으로 봅니다. 본문 보내기·파일 쓰기·설정 파일·파일에서 값 읽기는 받지 않습니다.
const curlSpec = {
  short: 'sSLIivfkGg#',
  shortValue: { H: notFromFile, A: anyValue, m: num, X: getMethod, e: anyValue, u: anyValue, w: notFromFile,
    o: value => value.text === '/dev/null' },
  long: new Set(['silent', 'show-error', 'location', 'head', 'include', 'verbose', 'fail', 'fail-with-body', 'insecure', 'compressed', 'get',
    'globoff', 'no-progress-meter', 'http1.1', 'http2', 'ipv4', 'ipv6', 'no-buffer']),
  longValue: { header: notFromFile, 'user-agent': anyValue, 'max-time': num, 'connect-timeout': num, request: getMethod, url: httpUrl,
    referer: anyValue, retry: num, 'retry-delay': num, 'max-redirs': num, user: anyValue, 'write-out': notFromFile,
    output: value => value.text === '/dev/null' },
};
function curlCommand(args, ctx) {
  const parsed = parseOptions(args, curlSpec, ctx);
  return Boolean(parsed) && parsed.positionals.every(httpUrl);
}

// 읽기 전용 턴에서만 쓰는 조회 도구입니다(파일을 쓰거나 명령을 실행하는 형태는 받지 않습니다).
function sedCommand(args, ctx) {
  if (args[0]?.text !== '-n' || !args[1]) return false;
  if (!/^(?:(?:\d+|\$)(?:,(?:\d+|\$))?|\/[^/]*\/(?:,\/[^/]*\/)?)p$/u.test(args[1].text)) return false;
  return allPaths(args.slice(2), ctx);
}
function awkCommand(args, ctx) {
  const parsed = parseOptions(args, { shortValue: { F: anyValue, v: value => /^[A-Za-z_]\w*=/u.test(value.text) } }, ctx);
  if (!parsed || !parsed.positionals.length) return false;
  if (/system|getline|[|>]|close|fflush|ENVIRON|PROCINFO/u.test(parsed.positionals[0].text)) return false;
  return allPaths(parsed.positionals.slice(1), ctx);
}
function jqCommand(args, ctx) {
  const parsed = parseOptions(args, {
    short: 'rcsSejnaC',
    long: new Set(['raw-output', 'compact-output', 'slurp', 'sort-keys', 'exit-status', 'join-output', 'null-input', 'ascii-output', 'color-output',
      'monochrome-output', 'tab']),
    longValue: { indent: num },
  }, ctx);
  if (!parsed) return false;
  const [filter, ...files] = parsed.positionals;
  return !filter || (!/\b(?:env|input_filename)\b|\$ENV/u.test(filter.text) && allPaths(files, ctx));
}

const packageScripts = /^(?:test|build|lint|typecheck|check|format:check)(?::[\w-]+)?$/u;
const packageLocation = { npm: ['--prefix', '-w', '--workspace'], pnpm: ['--filter', '-C', '--dir'], yarn: ['--cwd'], bun: [] };
function packageRunner(args, ctx, tool) {
  let i = 0;
  // 앞쪽 위치 옵션(npm --prefix·-w, pnpm --filter·-C·--dir, yarn --cwd)은 작업 폴더 안 상대 경로나 패키지 이름만 받습니다.
  while (i < args.length && args[i].text.startsWith('-')) {
    const inline = /^(--[\w-]+)=(.+)$/u.exec(args[i].text);
    const name = inline ? inline[1] : args[i].text;
    const value = inline ? { ...args[i], text: inline[2] } : args[i + 1];
    if (!packageLocation[tool].includes(name) || !value) return false;
    const byName = ['--filter', '-w', '--workspace'].includes(name);
    if (byName ? !/^[\w.@/*-]+$/u.test(value.text) || value.text.split('/').includes('..') : (isAbsolute(value.text) || !pathOk(value, ctx))) return false;
    i += inline ? 1 : 2;
  }
  const verb = args[i]?.text;
  let rest;
  if (verb === 'test' || (tool !== 'npm' && ['build', 'lint', 'typecheck', 'check'].includes(verb))) rest = args.slice(i + 1);
  else if (verb === 'run' && packageScripts.test(args[i + 1]?.text || '')) rest = args.slice(i + 2);
  else if (tool === 'pnpm' && verb === 'exec' && ['vitest', 'jest', 'tsc', 'eslint', 'next'].includes(args[i + 1]?.text)) rest = args.slice(i + 2);
  else return false;
  return runnerArgs(rest, ctx);
}

// tier 'allow': 승인 없이 실행합니다. 'readOnly': 읽기 전용 턴에서 조회로 인정만 합니다(실행 전에는 승인을 묻습니다).
// readOnlyCheck: 읽기 전용 판정에서 allow보다 넓게 인정하는 형태입니다.
const commandSpecs = {
  ls: { tier: 'allow', check: filesCommand(lsSpec) },
  pwd: { tier: 'allow', check: args => args.every(w => /^-[LP]$/u.test(w.text)) },
  cat: { tier: 'allow', check: filesCommand(catSpec) },
  head: { tier: 'allow', check: filesCommand(headSpec) },
  tail: { tier: 'allow', check: filesCommand(headSpec) },
  wc: { tier: 'allow', check: filesCommand(wcSpec) },
  rg: { tier: 'allow', check: searchCommand(rgSpec) },
  grep: { tier: 'allow', check: searchCommand(grepSpec) },
  git: {
    tier: 'allow',
    check: (args, ctx) => gitCommand(args, ctx, { readOnly: false }),
    readOnlyCheck: (args, ctx) => gitCommand(args, ctx, { readOnly: true }),
  },
  gh: {
    tier: 'allow',
    check: (args, ctx) => ghCommand(args, ctx, { readOnly: false }),
    readOnlyCheck: (args, ctx) => (args[0]?.text === 'api' ? ghApi(args.slice(1), ctx) : ghCommand(args, ctx, { readOnly: true })),
  },
  which: { tier: 'allow', check: args => args.length > 0 && args.every(w => /^[\w.+][\w.+-]*$/u.test(w.text)) },
  lsof: { tier: 'allow', check: args => args.length > 0 && args.every(w => /^-[A-Za-z0-9:]+$/u.test(w.text)) },
  stat: { tier: 'allow', check: filesCommand(statSpec) },
  file: { tier: 'allow', check: filesCommand(fileSpec) },
  date: { tier: 'allow', check: args => args.every(w => /^(?:-u|\+[^\s]*)$/u.test(w.text)) },
  uname: { tier: 'allow', check: args => args.every(w => /^-[amnprsv]+$/u.test(w.text)) },
  cd: {
    tier: 'allow',
    check: (args, ctx) => {
      if (args.length !== 1 || args[0].glob || isAbsolute(args[0].text) || !pathOk(args[0], ctx)) return false;
      ctx.dir = join(ctx.dir, args[0].text);
      return true;
    },
  },
  // 테스트·빌드 실행기입니다. 프로젝트에 정의된 테스트·빌드 코드를 실행하는 것은 의도된 동작입니다.
  npm: { tier: 'run', check: (args, ctx) => packageRunner(args, ctx, 'npm') },
  pnpm: { tier: 'run', check: (args, ctx) => packageRunner(args, ctx, 'pnpm') },
  yarn: { tier: 'run', check: (args, ctx) => packageRunner(args, ctx, 'yarn') },
  bun: { tier: 'run', check: (args, ctx) => packageRunner(args, ctx, 'bun') },
  npx: {
    tier: 'run',
    check: (args, ctx) => {
      const tool = args[0]?.text;
      if (tool === 'prettier') return args[1]?.text === '--check' && runnerArgs(args.slice(2), ctx);
      return ['vitest', 'jest', 'tsc', 'eslint'].includes(tool) && runnerArgs(args.slice(1), ctx);
    },
  },
  node: {
    tier: 'run',
    check: (args, ctx) => {
      const mode = args[0]?.text;
      if (mode === '--check') return args.length > 1 && allPaths(args.slice(1), ctx);
      if (mode !== '--test') return false;
      return args.slice(1).every(w => (w.text.startsWith('-')
        ? /^--(?:test-(?!reporter-destination)[\w-]+|experimental-test-coverage)(?:=[^/~$]*)?$/u.test(w.text)
        : pathOk(w, ctx)));
    },
  },
  pytest: { tier: 'run', check: (args, ctx) => runnerArgs(args, ctx) },
  go: { tier: 'run', check: (args, ctx) => ['test', 'build', 'vet'].includes(args[0]?.text) && runnerArgs(args.slice(1), ctx, { longDash: true }) },
  cargo: { tier: 'run', check: (args, ctx) => ['test', 'check', 'build'].includes(args[0]?.text) && runnerArgs(args.slice(1), ctx) },
  jq: { tier: 'readOnly', check: jqCommand },
  sort: { tier: 'readOnly', check: filesCommand({ short: 'bdfginrRuVhsMc', shortValue: { k: anyValue, t: anyValue } }) },
  uniq: {
    tier: 'readOnly',
    check: (args, ctx) => {
      const parsed = parseOptions(args, { short: 'cdiu', shortValue: { f: num, s: num } }, ctx);
      return Boolean(parsed) && parsed.positionals.length <= 1 && allPaths(parsed.positionals, ctx);
    },
  },
  cut: { tier: 'readOnly', check: filesCommand({ short: 'nsw', shortValue: { b: anyValue, c: anyValue, d: anyValue, f: anyValue } }) },
  tr: { tier: 'readOnly', check: args => args.length <= 3 && args.every(w => !w.risky && !w.glob) },
  sed: { tier: 'readOnly', check: sedCommand },
  awk: { tier: 'readOnly', check: awkCommand },
  curl: { tier: 'readOnly', check: curlCommand },
};

// 구간 하나를 판정합니다. 결과: 'allow' | 'run'(테스트·빌드 실행기) | 'readOnly' | ''(해당 없음). 앞에 붙인 환경 변수(FOO=1 명령)는 받지 않습니다.
function analyzeSegment(segment, ctx) {
  const words = shellWords(segment);
  if (!words?.length) return '';
  const [head, ...args] = words;
  if (head.glob || head.risky || /[/=]/u.test(head.text) || !Object.hasOwn(commandSpecs, head.text)) return '';
  if (ctx.workspaceOnly && head.text === 'gh') return '';
  const spec = commandSpecs[head.text];
  const attempt = check => {
    const local = { ...ctx, paths: [] };
    if (!check(args, local)) return false;
    ctx.dir = local.dir;
    ctx.paths.push(...local.paths);
    return true;
  };
  // 'run'(테스트·빌드 실행기)은 승인 없이 실행하지만 프로젝트 코드를 실행하므로 읽기 전용으로는 보지 않습니다.
  if ((spec.tier === 'allow' || spec.tier === 'run') && attempt(spec.check)) return spec.tier;
  const readCheck = spec.readOnlyCheck || (spec.tier === 'readOnly' ? spec.check : null);
  return readCheck && attempt(readCheck) ? 'readOnly' : '';
}

function analyzeCommand(command, { cwd = '', pipes = false, workspaceOnly = false } = {}) {
  const segments = splitCommand(command.replace(harmlessRedirect, ' ').trim(), { pipes });
  if (!segments) return null;
  const root = cwd ? resolvePath(cwd) : '';
  const ctx = { cwd: root, dir: root || '.', paths: [], workspaceOnly };
  return { tiers: segments.map(segment => analyzeSegment(segment, ctx)), paths: ctx.paths };
}

// 따옴표 밖 공백을 하나로 줄인 전체 명령입니다.
export function normalizeCommand(command) {
  let out = '';
  let quote = '';
  let space = false;
  for (const ch of String(command || '').trim()) {
    if (!quote && /\s/u.test(ch)) { space = true; continue; }
    if (space) { out += ' '; space = false; }
    if (quote) { if (ch === quote) quote = ''; } else if (ch === '\'' || ch === '"') quote = ch;
    out += ch;
  }
  return out;
}

// 계속 허용할 수 있는 단일 명령인지 봅니다. 연결(&&, ||, ;)·파이프·치환·리디렉션·백그라운드·줄바꿈이 있으면 아닙니다.
export function isSingleCommand(command) {
  const text = String(command || '').trim();
  if (!text || text.length > 1000 || /\$\(|`|<\(|>\(/u.test(text)) return false;
  return splitCommand(text.replace(harmlessRedirect, ' ').trim())?.length === 1;
}

// "이 방에서 계속 허용"의 키입니다. 단일 명령일 때만 만들며, 정규화한 전체 명령 문자열을 씁니다.
// 접두어는 명령 실행(run)과 백그라운드 서버(bg)를 나눕니다. 예전 형식(cmd:·daemon:, 앞 두 단어)과는 겹치지 않습니다.
export function commandApprovalId(command, prefix = 'run') {
  return isSingleCommand(command) ? `${prefix}:${normalizeCommand(command)}` : undefined;
}

function approveVerdict(command) {
  const toolId = commandApprovalId(command);
  return toolId ? { decision: 'approve', toolId } : { decision: 'approve' };
}

// cwd를 넘기면 그 폴더 안의 절대 경로도 자동 허용 후보가 됩니다. 실제 위치는 confirmWorkspacePaths로 확인합니다.
export function classifyCommand(command, { full = false, cwd = '', workspaceOnly = false } = {}) {
  if (typeof command !== 'string') return { decision: 'block', reason: '실행할 명령을 문자열로 입력하세요.' };
  const trimmed = command.trim();
  const maxLen = full ? 8000 : 1000;
  if (!trimmed || trimmed.length > maxLen) {
    return { decision: 'block', reason: `명령 길이는 1자 이상 ${maxLen.toLocaleString('en-US')}자 이하로 입력하세요.` };
  }
  if (/\0/u.test(trimmed)) {
    return { decision: 'block', reason: '제어 문자가 포함된 명령은 허용하지 않습니다.' };
  }
  if (!full && /[\r\n]/u.test(trimmed)) {
    return { decision: 'block', reason: '여러 줄 또는 제어 문자가 포함된 명령은 허용하지 않습니다.' };
  }
  const plain = trimmed.replace(/['"\\]/gu, '');
  if (blockedPatterns.some(pattern => pattern.test(trimmed) || pattern.test(plain))) {
    return { decision: 'block', reason: '보안상 파괴적이거나 민감한 정보에 접근하는 명령은 차단되었습니다.' };
  }
  const analyzed = /[\r\n]/u.test(trimmed) ? null : analyzeCommand(trimmed, { cwd, workspaceOnly });
  if (analyzed?.tiers.every(tier => tier === 'allow' || tier === 'run')) return { decision: 'allow', category: 'safe' };
  if (workspaceOnly) return { decision: 'block', reason: '이 실행에서는 작업 폴더 안의 조회와 로컬 검증 명령만 사용할 수 있습니다.' };
  return approveVerdict(trimmed);
}

export function isReadOnlyCommand(command, { cwd = '' } = {}) {
  if (typeof command !== 'string' || classifyCommand(command, { cwd }).decision === 'block') return false;
  const analyzed = analyzeCommand(command.trim(), { cwd, pipes: true });
  return Boolean(analyzed?.tiers.length && analyzed.tiers.every(tier => tier === 'allow' || tier === 'readOnly'));
}

const globRegex = pattern => new RegExp(`^${pattern.split('*').map(part => part.replace(/[.+^${}()|[\]\\?]/gu, '\\$&')).join('[^/]*')}$`, 'u');

async function realInside(root, target) {
  let probe = target;
  for (;;) {
    const real = await realpath(probe).catch(() => '');
    // 실제 위치가 작업 폴더 안이어도, 작업 폴더 아래 비밀 폴더·파일(링크로 이름을 바꾼 경우 포함)이면 거부합니다.
    if (real) return insidePath(root, real) && !relative(root, real).split(sep).some(part => secretPathPart.test(part));
    const parent = dirname(probe);
    if (parent === probe) return false;
    probe = parent;
  }
}

// 자동 허용 명령을 실행하기 직전에 부릅니다. 경로 인자의 실제 위치(링크를 따라간 위치)가 작업 폴더 안인지 확인합니다.
// 없는 경로는 가장 가까운 상위 폴더로, *는 그 폴더에서 맞는 항목마다 확인합니다.
export async function confirmWorkspacePaths(command, cwd) {
  if (!cwd) return false;
  const root = await realpath(cwd).catch(() => '');
  if (!root) return false;
  const analyzed = analyzeCommand(String(command || '').trim(), { cwd: root, pipes: true });
  if (!analyzed) return false;
  for (const { path, base, pattern } of analyzed.paths) {
    const target = resolvePath(base, path);
    if (!(await realInside(root, target))) return false;
    if (!pattern) continue;
    const matcher = globRegex(pattern);
    const names = await readdir(target).catch(() => []);
    for (const name of names) {
      if (name.startsWith('.') || !matcher.test(name)) continue;
      if (secretPathPart.test(name) || !(await realInside(root, join(target, name)))) return false;
    }
  }
  return true;
}

// 자식 프로세스에 넘기지 않는 Quorum 내부 값(도구 토큰·주소)을 지운 환경 변수입니다. 셸 실행과 백그라운드 서버가 같이 씁니다.
export function scrubbedEnv(base = process.env, workspaceOnly = false) {
  const env = { ...base };
  for (const key of Object.keys(env)) {
    if (key.startsWith('QUORUM_') && (key.endsWith('_TOKEN') || key.endsWith('_URL'))) delete env[key];
  }
  if (workspaceOnly) {
    delete env.GH_TOKEN;
    delete env.GITHUB_TOKEN;
    delete env.GH_ENTERPRISE_TOKEN;
    delete env.GITHUB_ENTERPRISE_TOKEN;
    delete env.SSH_AUTH_SOCK;
    env.GH_CONFIG_DIR = '/dev/null';
    env.GH_PROMPT_DISABLED = '1';
    env.GIT_TERMINAL_PROMPT = '0';
  }
  return env;
}

function sanitizedEnv(extraEnv = {}, workspaceOnly = false) {
  const env = { ...process.env };
  if (extraEnv && typeof extraEnv === 'object') {
    for (const [key, value] of Object.entries(extraEnv)) {
      if (typeof value === 'string' && value && !/[\r\n\0]/u.test(value)) env[key] = value;
    }
  }
  env.NO_COLOR = '1';
  env.CI = '1';
  return scrubbedEnv(env, workspaceOnly);
}

export function runShellCommand(command, {
  cwd, signal, timeoutMs = shellLimits.timeoutMs, maxTimeoutMs, maxOutputBytes = shellLimits.maxOutputBytes, env, secrets, onOutput, workspaceOnly = false,
} = {}) {
  const startedAt = Date.now();
  return new Promise(resolve => {
    const controller = nativeTools() ? new AbortController() : null;
    const child = controller ? null : spawn('/bin/sh', ['-lc', command], {
      cwd,
      env: sanitizedEnv(env, workspaceOnly),
      stdio: ['ignore', 'pipe', 'pipe'],
      detached: true,
    });
    const headLimit = Math.floor(maxOutputBytes * 0.25);
    const tailLimit = maxOutputBytes - headLimit;
    const headChunks = [];
    let headBytes = 0;
    const tailChunks = [];
    let tailBytes = 0;
    let totalBytes = 0;
    let reportChunks = [];
    let timedOut = false;
    let timeoutReason = '';
    let aborted = false;
    let settled = false;

    const killGroup = () => {
      if (controller) return controller.abort();
      if (!child.pid) return;
      try { process.kill(-child.pid, 'SIGKILL'); } catch {}
    };

    const hardCapMs = typeof maxTimeoutMs === 'number' && maxTimeoutMs > timeoutMs ? maxTimeoutMs : timeoutMs;
    const useSliding = hardCapMs > timeoutMs;
    let idleTimer;
    let hardTimer;
    let lastResetAt = startedAt;
    const resetThrottleMs = timeoutMs < 1000 ? 0 : 500;

    const armIdleTimer = () => {
      clearTimeout(idleTimer);
      idleTimer = setTimeout(() => {
        timedOut = true;
        timeoutReason = useSliding ? 'idle' : '';
        killGroup();
      }, timeoutMs);
      idleTimer.unref?.();
    };
    armIdleTimer();
    if (useSliding) {
      hardTimer = setTimeout(() => {
        timedOut = true;
        timeoutReason = 'hard';
        killGroup();
      }, hardCapMs);
      hardTimer.unref?.();
    }

    const append = chunk => {
      const now = Date.now();
      if (useSliding && !settled && now - lastResetAt >= resetThrottleMs) {
        lastResetAt = now;
        armIdleTimer();
      }
      onOutput?.();
      totalBytes += chunk.length;
      if (totalBytes <= reportLimit) reportChunks.push(chunk);
      else reportChunks = null;
      if (headBytes < headLimit) {
        const room = headLimit - headBytes;
        const slice = chunk.length > room ? chunk.subarray(0, room) : chunk;
        headChunks.push(slice);
        headBytes += slice.length;
        chunk = chunk.length > room ? chunk.subarray(room) : null;
      }
      if (!chunk || !chunk.length) return;
      if (chunk.length >= tailLimit) {
        tailChunks.length = 0;
        tailChunks.push(chunk.subarray(chunk.length - tailLimit));
        tailBytes = tailLimit;
        return;
      }
      tailChunks.push(chunk);
      tailBytes += chunk.length;
      while (tailBytes > tailLimit && tailChunks.length) {
        const excess = tailBytes - tailLimit;
        const first = tailChunks[0];
        if (first.length <= excess) {
          tailChunks.shift();
          tailBytes -= first.length;
        } else {
          tailChunks[0] = first.subarray(excess);
          tailBytes -= excess;
        }
      }
    };
    child?.stdout.on('data', append);
    child?.stderr.on('data', append);

    const onAbort = () => {
      aborted = true;
      killGroup();
    };
    if (signal?.aborted) onAbort();
    signal?.addEventListener('abort', onAbort, { once: true });

    const finish = code => {
      if (settled) return;
      settled = true;
      clearTimeout(idleTimer);
      clearTimeout(hardTimer);
      signal?.removeEventListener('abort', onAbort);
      const truncated = totalBytes > maxOutputBytes;
      const ok = code === 0 && !timedOut && !aborted;
      const exitCode = typeof code === 'number' ? code : 1;
      const reportStatus = truncated && reportChunks ? commandStatus({
        ok, exitCode, timedOut, aborted, output: Buffer.concat(reportChunks).toString('utf8'),
      }, command) : undefined;
      // Decode the intact stream once so a multibyte character split at the
      // head/tail boundary is not damaged before masking.
      const excerpt = truncated
        ? Buffer.concat(headChunks).toString('utf8') + `\n... (중간 출력 생략, 상한 ${Math.round(maxOutputBytes / 1024)}KiB) ...\n` + Buffer.concat(tailChunks).toString('utf8')
        : Buffer.concat([...headChunks, ...tailChunks]).toString('utf8');
      const output = maskSecret(excerpt.trimEnd(), secrets);
      resolve({
        ok,
        exitCode,
        timedOut,
        ...(truncated && { truncated: true, reportStatus: reportStatus ?? 'not_run' }),
        ...(timeoutReason && { timeoutReason }),
        aborted,
        durationMs: Date.now() - startedAt,
        output,
      });
    };

    if (controller) {
      runNativeShell(command, { cwd, env: sanitizedEnv(env, workspaceOnly), signal: controller.signal }, append)
        .then(finish, () => {
          if (!aborted && !timedOut) append(Buffer.from('명령 실행 실패'));
          finish(1);
        });
      return;
    }
    child.on('error', err => {
      append(Buffer.from(String(err.message || '명령 실행 실패'), 'utf8'));
      finish(1);
    });
    // The shell can exit before its final stdout/stderr chunks arrive.
    // Bound the wait for descendants that inherited either pipe.
    let drainTimer;
    child.once('exit', () => {
      if (settled) return;
      drainTimer = setTimeout(() => {
        child.stdout.destroy();
        child.stderr.destroy();
      }, 1000);
      drainTimer.unref();
    });
    child.once('close', code => {
      clearTimeout(drainTimer);
      finish(code);
    });
  });
}

function abortable(promise, signal) {
  if (!signal) return promise;
  if (signal.aborted) return Promise.reject(shellError(499, '명령 실행 요청이 취소되었습니다.'));
  return new Promise((resolve, reject) => {
    const onAbort = () => reject(shellError(499, '명령 실행 요청이 취소되었습니다.'));
    signal.addEventListener('abort', onAbort, { once: true });
    promise.then(resolve, reject).finally(() => signal.removeEventListener('abort', onAbort));
  });
}

export function createShellService({ endpoint, blockedPorts = () => [], runner = runShellCommand, limits = {} }) {
  const settings = { ...shellLimits, ...limits };
  const sessions = new Map();

  async function open({ cwd, label = 'turn', env, secrets, readOnly = false, fullAccess = false, workspaceOnly = false, onAction, onCommandResult, requestApproval } = {}) {
    const resolvedCwd = cwd ? await realpath(cwd).catch(() => cwd) : '';
    const token = randomBytes(32).toString('base64url');
    const controller = new AbortController();
    const session = {
      token, cwd: resolvedCwd, label, env, secrets, readOnly: Boolean(readOnly), fullAccess: Boolean(fullAccess && !workspaceOnly), workspaceOnly, count: 0, controller,
      pendingApprovals: new Map(), onAction, onCommandResult, requestApproval,
    };
    sessions.set(token, session);
    return {
      token,
      mcp: {
        command: process.execPath, args: [scriptPath], script: scriptPath,
        env: { QUORUM_SHELL_URL: endpoint(), QUORUM_SHELL_TOKEN: token },
      },
      async close() {
        if (sessions.get(token) !== session) return;
        sessions.delete(token);
        controller.abort();
      },
    };
  }

  async function handle(req, res) {
    try {
      if (req.headers.origin || req.headers['sec-fetch-site']) throw shellError(403, '이 주소는 Quorum 도구만 사용할 수 있습니다.');
      if (req.method !== 'POST') throw shellError(405, '지원하지 않는 요청입니다.');
      const token = /^Bearer ([\w-]{20,100})$/u.exec(req.headers.authorization || '')?.[1];
      const session = token && sessions.get(token);
      if (!session) throw shellError(401, '명령 실행 권한이 없거나 만료되었습니다.');

      // Even denied, cancelled and still-running commands must remain visible to a verifier.
      const commandKey = Symbol();
      let completed = false;
      let command;
      session.onCommandResult?.(null, commandKey);
      const reqCtrl = new AbortController();
      const onResClose = () => { if (!res.writableEnded) reqCtrl.abort(); };
      res.on('close', onResClose);
      const combinedSignal = AbortSignal.any([session.controller.signal, reqCtrl.signal]);

      try {
        const raw = await readJsonBody(req, 32000, shellError);
        command = typeof raw.command === 'string' ? raw.command.trim() : '';
        let verdict = classifyCommand(command, { full: !session.readOnly && session.fullAccess, cwd: session.cwd, workspaceOnly: session.workspaceOnly });
        if (verdict.decision === 'block') throw shellError(403, verdict.reason);

        // Quorum 자체 서버 포트로 요청을 보내는 명령도 막습니다(주소 표기와 상관없이 ':포트'를 봅니다). 문자열 검사라 보조 장치입니다.
        for (const port of blockedPorts()) {
          if (Number.isInteger(port) && port > 0 && new RegExp(`:\\s*${port}(?!\\d)`, 'u').test(command)) {
            throw shellError(403, 'Quorum 앱 포트로 접근하는 명령은 허용하지 않습니다.');
          }
        }

        // 자동 허용 명령도 경로 인자의 실제 위치가 프로젝트 밖이면 승인을 묻습니다.
        // 이때는 이번만 허용할 수 있습니다(승인 기억 키 없음).
        if (verdict.decision === 'allow' && !(await confirmWorkspacePaths(command, session.cwd))) verdict = { decision: 'approve', onceReason: 'outside' };

        if (session.readOnly && !isReadOnlyCommand(command, { cwd: session.cwd })) {
          throw shellError(403, '읽기 전용(질문·판단) 턴에서는 조회 명령만 실행할 수 있습니다. 수정·푸시·배포 실행은 작업(work) 단계에서 진행하세요.');
        }

        if (session.count >= settings.perTurn) {
          throw shellError(429, `한 턴에 명령 실행은 ${settings.perTurn}회까지 실행할 수 있습니다.`);
        }
        session.count += 1;

        const maxTimeoutMs = Math.max(settings.timeoutMs, settings.maxTimeoutMs ?? settings.timeoutMs);
        const timeoutMs = Number.isInteger(raw.timeoutMs)
          ? Math.max(1000, Math.min(maxTimeoutMs, raw.timeoutMs))
          : settings.timeoutMs;

        if (verdict.decision === 'approve') {
          // 같은 승인 카드를 함께 기다리는 것은 명령 문자열이 똑같을 때뿐입니다.
          const key = command;
          let pending = session.pendingApprovals.get(key);
          if (!pending) {
            const p = Promise.resolve(
              session.requestApproval?.({
                kind: 'shell', server: '명령 실행', tool: command,
                ...(verdict.onceReason ? { onceReason: verdict.onceReason } : { toolId: verdict.toolId }),
              }, combinedSignal),
            ).finally(() => {
              if (session.pendingApprovals.get(key)?.promise === p) session.pendingApprovals.delete(key);
            });
            pending = { promise: p };
            session.pendingApprovals.set(key, pending);
          }
          const ok = await abortable(pending.promise, combinedSignal);
          if (!ok) throw shellError(403, `사용자가 명령 실행을 거절했습니다: ${command}`);
        }

        if (!session.cwd) throw shellError(400, '프로젝트 폴더가 지정되지 않아 명령을 실행할 수 없습니다.');
        const detail = command.slice(0, 80);
        session.onAction?.({ tool: shellTool, detail });
        let lastHeartbeatAt = Date.now();
        const result = await runner(command, {
          cwd: session.cwd,
          signal: combinedSignal,
          timeoutMs,
          maxTimeoutMs,
          maxOutputBytes: settings.maxOutputBytes,
          onOutput() {
            const now = Date.now();
            if (now - lastHeartbeatAt >= 5000) {
              lastHeartbeatAt = now;
              session.onAction?.({ tool: shellTool, detail });
            }
          },
          ...(session.workspaceOnly && { workspaceOnly: true }),
          ...(session.env && { env: session.env }),
          ...(session.secrets && { secrets: session.secrets }),
        });

        completed = true;
        session.onCommandResult?.(result, commandKey, command, session.cwd);
        const summary = result.ok
          ? `명령 완료 (exit 0 · ${result.durationMs}ms)`
          : result.timedOut
            ? `시간 초과 (${Math.round((result.timeoutReason === 'hard' ? maxTimeoutMs : timeoutMs) / 1000)}초${result.timeoutReason === 'idle' ? ' 무응답' : ''})`
            : `명령 실패 (exit ${result.exitCode} · ${result.durationMs}ms)`;
        const text = result.output ? `${summary}\n\n${result.output}` : summary;
        replyJson(res, 200, {
          ok: result.ok,
          exitCode: result.exitCode,
          timedOut: result.timedOut,
          durationMs: result.durationMs,
          text,
          remaining: settings.perTurn - session.count,
        });
      } finally {
        if (!completed) session.onCommandResult?.({ executed: false }, commandKey, command, session.cwd);
        res.off('close', onResClose);
      }
    } catch (error) {
      if (error?.status) return replyJson(res, error.status, { error: error.message });
      replyJson(res, 500, { error: '명령 실행 요청을 처리하지 못했습니다.' });
    }
  }

  return { open, handle, active: () => sessions.size };
}
