// 3사 구독 결제일·만료일 추적 저장소 및 D-day 계산 순수 함수 모음입니다.
import { existsSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { agentIds } from './agents.js';
import { atomicWrite } from './store.js';

const version = 1;
const noteLimit = 80;
const keyPattern = /^(anti|claude|codex):[a-z0-9-]{1,40}$/u;
const datePattern = /^(\d{4})-(\d{2})-(\d{2})$/u;
const isRecord = value => Boolean(value) && typeof value === 'object' && !Array.isArray(value);
const failure = (status, message) => Object.assign(Error(message), { status });

export const billingPortalUrls = {
  anti: 'https://one.google.com/settings',
  claude: 'https://claude.ai/settings/billing',
  codex: 'https://chatgpt.com/#settings/Subscription',
};

function daysInMonth(year, monthIndex) {
  return new Date(Date.UTC(year, monthIndex + 1, 0)).getUTCDate();
}

function localDayParts(now = new Date()) {
  const year = now.getFullYear();
  const month = now.getMonth();
  const day = now.getDate();
  return { year, month, day, utcDayMs: Date.UTC(year, month, day) };
}

function parseYmd(dateStr) {
  const m = datePattern.exec(String(dateStr || '').trim());
  if (!m) return null;
  const year = Number(m[1]);
  const month = Number(m[2]) - 1;
  const day = Number(m[3]);
  if (month < 0 || month > 11 || day < 1 || day > daysInMonth(year, month)) return null;
  return { year, month, day, utcDayMs: Date.UTC(year, month, day) };
}

function formatYmd(year, monthIndex, day) {
  return `${String(year).padStart(4, '0')}-${String(monthIndex + 1).padStart(2, '0')}-${String(day).padStart(2, '0')}`;
}

export function computeBillingCountdown(entry, now = new Date()) {
  if (!isRecord(entry)) return null;
  const today = localDayParts(now);
  let targetUtc;
  let nextDate;

  if (entry.mode === 'monthly') {
    const dom = Number(entry.dayOfMonth);
    if (!Number.isInteger(dom) || dom < 1 || dom > 31) return null;
    let year = today.year;
    let month = today.month;
    let day = Math.min(dom, daysInMonth(year, month));
    targetUtc = Date.UTC(year, month, day);
    if (targetUtc < today.utcDayMs) {
      month += 1;
      if (month > 11) { month = 0; year += 1; }
      day = Math.min(dom, daysInMonth(year, month));
      targetUtc = Date.UTC(year, month, day);
    }
    nextDate = formatYmd(year, month, day);
  } else if (entry.mode === 'date') {
    const parsed = parseYmd(entry.date);
    if (!parsed) return null;
    targetUtc = parsed.utcDayMs;
    nextDate = formatYmd(parsed.year, parsed.month, parsed.day);
  } else {
    return null;
  }

  const daysLeft = Math.round((targetUtc - today.utcDayMs) / 86400000);
  return {
    nextDate,
    daysLeft,
    expired: daysLeft < 0,
    urgent: daysLeft <= 3,
  };
}

function cleanEntry(raw) {
  if (!isRecord(raw)) return null;
  const note = typeof raw.note === 'string'
    ? raw.note.replace(/[\u0000-\u001f\u007f]/gu, ' ').trim().slice(0, noteLimit)
    : '';
  const updatedAt = typeof raw.updatedAt === 'string' && raw.updatedAt.length <= 40 ? raw.updatedAt : undefined;
  if (raw.mode === 'monthly') {
    const dayOfMonth = Number(raw.dayOfMonth);
    if (!Number.isInteger(dayOfMonth) || dayOfMonth < 1 || dayOfMonth > 31) return null;
    return { mode: 'monthly', dayOfMonth, ...(note && { note }), ...(updatedAt && { updatedAt }) };
  }
  if (raw.mode === 'date') {
    const parsed = parseYmd(raw.date);
    if (!parsed) return null;
    return {
      mode: 'date',
      date: formatYmd(parsed.year, parsed.month, parsed.day),
      ...(note && { note }),
      ...(updatedAt && { updatedAt }),
    };
  }
  return null;
}

export function openBillingStore(dataDir) {
  const file = dataDir ? join(dataDir, 'billing.json') : '';
  let entries = {};

  if (file && existsSync(file)) {
    try {
      const parsed = JSON.parse(readFileSync(file, 'utf8'));
      if (isRecord(parsed) && isRecord(parsed.entries)) {
        for (const [key, val] of Object.entries(parsed.entries)) {
          if (!keyPattern.test(key)) continue;
          const cleaned = cleanEntry(val);
          if (cleaned) entries[key] = cleaned;
        }
      }
    } catch {
      entries = {};
    }
  }

  function persist(nextEntries) {
    if (file) {
      atomicWrite(file, JSON.stringify({ version, entries: nextEntries }, null, 2) + '\n');
    }
    entries = nextEntries;
  }

  function list() {
    return {
      entries: structuredClone(entries),
      portals: { ...billingPortalUrls },
    };
  }

  function set(agent, profileId = 'default', payload = {}) {
    if (!agentIds.includes(agent)) throw failure(400, '에이전트를 확인하세요.');
    const cleanProfile = typeof profileId === 'string' && profileId.trim() ? profileId.trim() : 'default';
    const key = `${agent}:${cleanProfile}`;
    if (!keyPattern.test(key)) throw failure(400, '계정 프로필 식별자를 확인하세요.');
    const next = { ...entries };

    if (payload?.clear === true) {
      delete next[key];
      persist(next);
      return list();
    }

    const entry = cleanEntry({ ...payload, updatedAt: new Date().toISOString() });
    if (!entry) {
      throw failure(400, payload?.mode === 'monthly'
        ? '매월 결제일은 1일부터 31일 사이의 정수로 입력하세요.'
        : '유효한 날짜(YYYY-MM-DD)를 입력하세요.');
    }
    next[key] = entry;
    persist(next);
    return list();
  }

  return { file, list, set };
}
