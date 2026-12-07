import { execFile } from 'node:child_process';
import { homedir } from 'node:os';
import { isAbsolute, join } from 'node:path';
import { promisify } from 'node:util';

const execFileAsync = promisify(execFile);
const extraPaths = [
  join(homedir(), '.local', 'bin'),
  '/opt/homebrew/bin',
  '/usr/local/bin',
  '/usr/bin',
  '/bin',
];
const probePath = [...new Set((process.env.PATH || '').split(':').filter(isAbsolute).concat(extraPaths))].join(':');

function probeEnv() {
  const env = { ...process.env, PATH: probePath, NO_COLOR: '1' };
  delete env.GH_TOKEN;
  delete env.GITHUB_TOKEN;
  return env;
}

export function validGhAccount(name) {
  return typeof name === 'string' && /^[A-Za-z0-9](?:[A-Za-z0-9-]{0,37}[A-Za-z0-9])?$/u.test(name);
}

export function parseGhAuthStatus(output) {
  const text = String(output || '');
  const accounts = [];
  const seen = new Set();
  let currentHost = 'github.com';
  let current = null;

  const commitCurrent = () => {
    if (!current || !validGhAccount(current.account)) return;
    const key = `${current.host}:${current.account}`;
    if (seen.has(key)) return;
    seen.add(key);
    accounts.push(current);
    current = null;
  };

  for (const rawLine of text.split(/\r?\n/u)) {
    const line = rawLine.trim();
    if (!line) continue;

    const hostHeader = /^([A-Za-z0-9.-]+)$/u.exec(line);
    if (hostHeader && hostHeader[1].includes('.')) {
      commitCurrent();
      currentHost = hostHeader[1];
      continue;
    }

    const loggedIn = /Logged in to\s+([^\s]+)\s+account\s+([^\s(]+)/iu.exec(line);
    if (loggedIn) {
      commitCurrent();
      currentHost = loggedIn[1];
      current = { account: loggedIn[2], host: currentHost, active: false };
      continue;
    }

    if (current) {
      const activeMatch = /^-\s*Active account:\s*(true|false)/iu.exec(line);
      if (activeMatch) current.active = activeMatch[1].toLowerCase() === 'true';
    }
  }
  commitCurrent();
  return accounts;
}

export async function listGhAccounts({ exec = execFileAsync } = {}) {
  try {
    const { stdout = '', stderr = '' } = await exec('gh', ['auth', 'status'], {
      env: probeEnv(),
      timeout: 5000,
    });
    return { available: true, accounts: parseGhAuthStatus(`${stdout}\n${stderr}`) };
  } catch (error) {
    if (error?.code === 'ENOENT') return { available: false, accounts: [] };
    const combined = `${error?.stdout || ''}\n${error?.stderr || ''}`;
    const accounts = parseGhAuthStatus(combined);
    if (accounts.length || /not logged|no oauth|gh auth login/iu.test(combined)) {
      return { available: true, accounts };
    }
    return { available: false, accounts: [] };
  }
}

export async function resolveGhToken(account, { exec = execFileAsync } = {}) {
  if (!validGhAccount(account)) return '';
  try {
    const { stdout = '' } = await exec('gh', ['auth', 'token', '-u', account], {
      env: probeEnv(),
      timeout: 4000,
    });
    const token = String(stdout).trim();
    if (!token || /[\r\n\0]/u.test(token)) return '';
    return token;
  } catch {
    return '';
  }
}

export function maskSecret(text, secrets) {
  let out = String(text ?? '');
  if (!out || !Array.isArray(secrets) || !secrets.length) return out;
  for (const secret of secrets) {
    if (typeof secret !== 'string' || secret.length < 8) continue;
    if (out.includes(secret)) out = out.split(secret).join('***GH_TOKEN***');
  }
  return out;
}
