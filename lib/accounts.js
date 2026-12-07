// 에이전트별 계정 프로필입니다. 계정은 CLI 설정 폴더로 나누고, 앱은 토큰·이메일을 저장하지 않습니다.
// 설계 기록: docs/account-profiles.md
import { randomBytes } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, realpathSync, renameSync, rmdirSync, statSync } from 'node:fs';
import { homedir } from 'node:os';
import { isAbsolute, join, resolve } from 'node:path';
import { atomicWrite } from './store.js';
import { withinPath as within } from './mcp-http.js';

export const defaultProfileId = 'default';
export const defaultProfileName = '기본';
const fileVersion = 1;
const nameLimit = 32;
const pathLimit = 1024;
const idPattern = /^[a-z0-9][a-z0-9-]{0,39}$/u;
const controlCharacters = /[\u0000-\u001f\u007f]/u;
// 홈 폴더 바로 아래의 민감한 폴더는 설정 폴더로 쓰지 않습니다.
const protectedHomeFolders = ['.ssh', '.gnupg', '.aws', '.kube', '.docker', 'Library'];

export const accountSupport = {
  claude: { supported: true, variable: 'CLAUDE_CONFIG_DIR', defaultDir: '.claude', login: 'claude auth login', status: 'claude auth status' },
  codex: { supported: true, variable: 'CODEX_HOME', defaultDir: '.codex', login: 'codex login', status: 'codex login status' },
  anti: {
    supported: false,
    reason: 'Antigravity CLI(agy)에는 설정 폴더나 프로필을 바꾸는 옵션이 없어 계정을 나눠 둘 수 없습니다.',
  },
};
const supportedIds = Object.keys(accountSupport).filter(id => accountSupport[id].supported);

// 설치된 CLI 문서에서 저장된 로그인보다 먼저 쓰인다고 확인된 인증 변수입니다(값은 읽지 않고 이름만 알립니다).
// Claude Code: https://code.claude.com/docs/en/iam "Authentication precedence" — ANTHROPIC_AUTH_TOKEN, ANTHROPIC_API_KEY
//   (-p에서는 항상 사용), CLAUDE_CODE_OAUTH_TOKEN 모두 /login 구독 로그인보다 앞섭니다.
// Codex: CODEX_API_KEY는 exec·SDK용으로만 문서에 있고(app-server 아님), OPENAI_API_KEY는 자동으로 읽는다는 문서가 없어 넣지 않습니다.
export const overridingVariables = {
  claude: ['ANTHROPIC_AUTH_TOKEN', 'ANTHROPIC_API_KEY', 'CLAUDE_CODE_OAUTH_TOKEN'],
  codex: [],
};

export function activeOverrides(agent, env = process.env) {
  return (overridingVariables[agent] || []).filter(name => typeof env[name] === 'string' && env[name].trim() !== '');
}

const isRecord = value => value && typeof value === 'object' && !Array.isArray(value);
const failure = (status, message) => Object.assign(Error(message), { status });

function realOrResolved(path) {
  try { return realpathSync(path); }
  catch { return resolve(path); }
}

function cleanName(value) {
  if (typeof value !== 'string') return '';
  const name = value.trim();
  return name && name.length <= nameLimit && !controlCharacters.test(name) ? name : '';
}

function shellQuote(value) {
  return "'" + String(value).replaceAll("'", "'\\''") + "'";
}

export function loginCommand(agent, profile) {
  const support = accountSupport[agent];
  if (!support?.supported) return '';
  if (!profile || profile.id === defaultProfileId) return support.login;
  return support.variable + '=' + shellQuote(profile.dir) + ' ' + support.login;
}

function emptyState() {
  return Object.fromEntries(supportedIds.map(id => [id, { active: defaultProfileId, profiles: [] }]));
}

// 파일에서 읽은 값을 검증합니다. 틀린 항목은 버리고, 전체 형식이 틀리면 예외를 던집니다.
function readState(raw) {
  if (!isRecord(raw) || raw.version !== fileVersion || !isRecord(raw.agents)) throw Error('계정 설정 형식을 확인할 수 없습니다.');
  const state = emptyState();
  for (const agent of supportedIds) {
    const entry = raw.agents[agent];
    if (!isRecord(entry)) continue;
    const ids = new Set();
    const names = new Set([defaultProfileName.toLowerCase()]);
    const dirs = new Set();
    for (const item of Array.isArray(entry.profiles) ? entry.profiles : []) {
      if (!isRecord(item)) continue;
      const name = cleanName(item.name);
      const { id, dir } = item;
      if (typeof id !== 'string' || !idPattern.test(id) || id === defaultProfileId || ids.has(id)) continue;
      if (!name || names.has(name.toLowerCase())) continue;
      if (typeof dir !== 'string' || !isAbsolute(dir) || dir.length > pathLimit || controlCharacters.test(dir) || dirs.has(dir)) continue;
      ids.add(id);
      names.add(name.toLowerCase());
      dirs.add(dir);
      state[agent].profiles.push({
        id, name, dir, managed: item.managed === true,
        ...(typeof item.createdAt === 'string' && item.createdAt.length <= 40 && { createdAt: item.createdAt }),
      });
    }
    if (typeof entry.active === 'string' && ids.has(entry.active)) state[agent].active = entry.active;
  }
  return state;
}

export function openAccounts({ dataDir, appRoot, home = homedir(), env = process.env, onWarning = () => {} }) {
  const file = join(dataDir, 'accounts.json');
  const managedRoot = join(dataDir, 'accounts');
  let state = emptyState();
  let loadProblem = '';

  if (existsSync(file)) {
    try {
      state = readState(JSON.parse(readFileSync(file, 'utf8')));
    } catch {
      // 깨진 파일은 지우지 않고 옆으로 옮겨 보존한 뒤 기본 계정만 있는 상태로 시작합니다.
      const aside = join(dataDir, 'accounts-broken-' + new Date().toISOString().replace(/[:.]/gu, '-') + '.json');
      try { renameSync(file, aside); loadProblem = aside; }
      catch { loadProblem = file; }
      state = emptyState();
      onWarning('계정 설정 파일을 읽지 못해 기본 계정만 사용합니다: ' + loadProblem);
    }
  }

  function persist(next) {
    const agentsData = Object.fromEntries(supportedIds.map(id => [id, {
      active: next[id].active,
      profiles: next[id].profiles.map(({ id: profileId, name, dir, managed, createdAt }) => ({
        id: profileId, name, dir, managed, ...(createdAt && { createdAt }),
      })),
    }]));
    mkdirSync(dataDir, { recursive: true, mode: 0o700 });
    atomicWrite(file, JSON.stringify({ version: fileVersion, agents: agentsData }, null, 2) + '\n');
    state = next;
  }

  const clone = () => structuredClone(state);

  function requireSupported(agent) {
    const support = accountSupport[agent];
    if (!support) throw failure(400, '에이전트를 확인하세요.');
    if (!support.supported) throw failure(400, '이 CLI는 계정 전환을 지원하지 않습니다. ' + support.reason);
    return support;
  }

  function findProfile(agent, id, next = state) {
    if (id === defaultProfileId) return { id: defaultProfileId, name: defaultProfileName, dir: '', managed: false, isDefault: true };
    return next[agent].profiles.find(item => item.id === id);
  }

  function checkName(agent, value, exceptId) {
    const name = cleanName(value);
    if (!name) throw failure(400, `계정 이름을 1자 이상, ${nameLimit}자 이하로 입력하세요.`);
    if (name.toLowerCase() === defaultProfileName.toLowerCase()
      || state[agent].profiles.some(item => item.id !== exceptId && item.name.toLowerCase() === name.toLowerCase())) {
      throw failure(400, '같은 이름의 계정이 있습니다. 다른 이름을 입력하세요.');
    }
    return name;
  }

  // 사용자가 지정한 기존 폴더를 검사합니다. 실제 경로(realpath)로 바꿔 비교합니다.
  function checkDir(input) {
    if (typeof input !== 'string' || !input.trim() || input.length > pathLimit || controlCharacters.test(input)) {
      throw failure(400, '폴더 경로를 확인하세요.');
    }
    const path = input.trim().replace(/^~(?=\/|$)/u, home);
    if (!isAbsolute(path)) throw failure(400, '폴더의 전체 경로를 입력하세요.');
    let actual;
    try {
      actual = realpathSync(path);
      if (!statSync(actual).isDirectory()) throw Error();
    } catch {
      throw failure(400, '폴더를 찾지 못했습니다. 폴더를 먼저 만든 뒤 경로를 입력하세요.');
    }
    const realHome = realOrResolved(home);
    const realData = realOrResolved(dataDir);
    const realManaged = join(realData, 'accounts');
    const managedChild = within(realManaged, actual) && actual !== realManaged;
    if (!managedChild) {
      if (!within(realHome, actual) || actual === realHome) throw failure(400, '홈 폴더 안의 하위 폴더를 지정하세요.');
      if (protectedHomeFolders.some(name => within(join(realHome, name), actual))) throw failure(400, '이 폴더는 계정 설정 폴더로 쓸 수 없습니다.');
      if (appRoot && (within(realOrResolved(appRoot), actual) || within(actual, realOrResolved(appRoot)))) {
        throw failure(400, '앱 폴더는 계정 설정 폴더로 쓸 수 없습니다.');
      }
      if (within(realData, actual) || within(actual, realData)) throw failure(400, '채팅 데이터 폴더는 계정 설정 폴더로 쓸 수 없습니다.');
    }
    for (const id of supportedIds) {
      const base = realOrResolved(join(home, accountSupport[id].defaultDir));
      if (within(base, actual) || within(actual, base)) throw failure(400, '기본 계정이 쓰는 설정 폴더입니다. 새 폴더를 지정하세요.');
    }
    if (supportedIds.some(id => state[id].profiles.some(item => realOrResolved(item.dir) === actual))) {
      throw failure(400, '다른 계정이 이미 쓰는 폴더입니다.');
    }
    return actual;
  }

  function newId(agent) {
    for (;;) {
      const id = randomBytes(4).toString('hex');
      if (/^[a-z0-9]/u.test(id) && !state[agent].profiles.some(item => item.id === id)) return id;
    }
  }

  function add(agent, { name, dir } = {}) {
    requireSupported(agent);
    const cleanedName = checkName(agent, name);
    const id = newId(agent);
    const managed = dir === undefined || dir === null || dir === '';
    const folder = managed ? join(managedRoot, agent, id) : checkDir(dir);
    if (managed) mkdirSync(folder, { recursive: true, mode: 0o700 });
    const next = clone();
    const profile = { id, name: cleanedName, dir: folder, managed, createdAt: new Date().toISOString() };
    next[agent].profiles.push(profile);
    try { persist(next); }
    catch (error) {
      if (managed) { try { rmdirSync(folder); } catch {} }
      throw error;
    }
    return { ...profile };
  }

  function rename(agent, id, name) {
    requireSupported(agent);
    if (id === defaultProfileId) throw failure(400, '기본 계정의 이름은 바꿀 수 없습니다.');
    if (!findProfile(agent, id)) throw failure(404, '계정을 찾을 수 없습니다.');
    const cleanedName = checkName(agent, name, id);
    const next = clone();
    findProfile(agent, id, next).name = cleanedName;
    persist(next);
    return { ...findProfile(agent, id) };
  }

  function remove(agent, id) {
    requireSupported(agent);
    if (id === defaultProfileId) throw failure(400, '기본 계정은 삭제할 수 없습니다.');
    const profile = findProfile(agent, id);
    if (!profile) throw failure(404, '계정을 찾을 수 없습니다.');
    if (state[agent].active === id) throw failure(409, '지금 쓰는 계정은 삭제할 수 없습니다. 다른 계정으로 바꾼 뒤 삭제하세요.');
    const next = clone();
    next[agent].profiles = next[agent].profiles.filter(item => item.id !== id);
    persist(next);
    return { ...profile };
  }

  function activate(agent, id) {
    requireSupported(agent);
    const profile = typeof id === 'string' ? findProfile(agent, id) : undefined;
    if (!profile) throw failure(404, '계정을 찾을 수 없습니다.');
    if (!profile.isDefault) {
      if (profile.managed) mkdirSync(profile.dir, { recursive: true, mode: 0o700 });
      else if (!existsSync(profile.dir)) throw failure(409, '이 계정의 설정 폴더를 찾지 못했습니다: ' + profile.dir);
    }
    if (state[agent].active !== profile.id) {
      const next = clone();
      next[agent].active = profile.id;
      persist(next);
    }
    return { ...profile };
  }

  function profileEnv(agent, profile) {
    const support = accountSupport[agent];
    if (!support?.supported || !profile || profile.isDefault || profile.id === defaultProfileId) return undefined;
    return { [support.variable]: profile.dir };
  }

  // 에이전트 실행에 쓰는 활성 프로필과 더할 환경 변수입니다. 기본 계정이면 env가 없습니다.
  function runtime(agent) {
    if (!accountSupport[agent]?.supported) return { profile: defaultProfileId };
    const profile = findProfile(agent, state[agent].active) || findProfile(agent, defaultProfileId);
    const env = profileEnv(agent, profile);
    return env ? { profile: profile.id, env } : { profile: defaultProfileId };
  }

  function envs() {
    return Object.fromEntries(supportedIds.map(id => [id, runtime(id).env]).filter(([, env]) => env));
  }

  function view(agent) {
    const support = accountSupport[agent];
    if (!support) return null;
    if (!support.supported) return { supported: false, reason: support.reason, active: defaultProfileId, profiles: [] };
    const all = [findProfile(agent, defaultProfileId), ...state[agent].profiles];
    return {
      supported: true,
      overrides: activeOverrides(agent, env),
      active: state[agent].active,
      profiles: all.map(profile => ({
        id: profile.id, name: profile.name, dir: profile.dir, managed: profile.managed,
        default: profile.id === defaultProfileId, active: profile.id === state[agent].active,
        loginCommand: loginCommand(agent, profile),
      })),
      env: all.map(profile => profileEnv(agent, profile)),
    };
  }

  function list() {
    return Object.fromEntries(Object.keys(accountSupport).map(agent => {
      const { env, ...rest } = view(agent);
      return [agent, rest];
    }));
  }

  function envForProfile(agent, id = defaultProfileId) {
    const cleanId = typeof id === 'string' && id.trim() ? id.trim() : defaultProfileId;
    if (!accountSupport[agent]?.supported) return {};
    const profile = findProfile(agent, cleanId);
    if (!profile) throw failure(404, '선택한 계정을 찾을 수 없습니다.');
    return profileEnv(agent, profile) || {};
  }

  return { file, add, rename, remove, activate, runtime, envs, envForProfile, view, list, loadProblem: () => loadProblem };
}
