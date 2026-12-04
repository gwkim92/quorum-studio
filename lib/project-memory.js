// 프로젝트 지침·스킬 자동 로드 및 대화 컨텍스트 압축(Compaction) 유틸리티입니다.
import { lstat, readdir, readFile, realpath } from 'node:fs/promises';
import { isAbsolute, join, relative, sep } from 'node:path';

const instructionCandidates = ['AGENTS.md', 'CLAUDE.md', '.quorum/rules.md', '.quorum/memory.md'];
const skillRoots = ['.quorum/skills', '.agents/skills'];
const maxFileChars = 2500;
const maxSkillChars = 2200;
const maxPromptChars = 5500;
const maxCompactedChars = 2400;

function inFolder(folder, target) {
  const rel = relative(folder, target);
  return rel !== '..' && !rel.startsWith('..' + sep) && !isAbsolute(rel);
}

async function readSafeText(project, relPath, limit) {
  const target = join(project, relPath);
  if (!inFolder(project, target)) return null;
  try {
    const info = await lstat(target);
    if (!info.isFile() && !info.isSymbolicLink()) return null;
    const real = await realpath(target);
    if (!inFolder(project, real)) return null;
    const realInfo = await lstat(real);
    if (!realInfo.isFile() || realInfo.size > 256 * 1024) return null;
    const base = relPath.split('/').at(-1) || '';
    if (/^\.env(?:\.|$)/iu.test(base)) return null;
    const raw = (await readFile(real, 'utf8')).trim();
    if (!raw) return null;
    return raw.length > limit ? raw.slice(0, limit - 1) + '…' : raw;
  } catch {
    return null;
  }
}

function parseFrontmatter(markdown) {
  const match = /^---\r?\n([\s\S]*?)\r?\n---\r?\n?([\s\S]*)$/u.exec(markdown);
  if (!match) return { meta: {}, body: markdown.trim() };
  const meta = {};
  for (const line of match[1].split(/\r?\n/u)) {
    const kv = /^([a-zA-Z0-9_-]+):\s*(.+?)\s*$/u.exec(line);
    if (!kv) continue;
    meta[kv[1].toLowerCase()] = kv[2].replace(/^['"]|['"]$/gu, '').trim();
  }
  return { meta, body: match[2].trim() };
}

function matchesSkill(requestText, skillName) {
  if (!requestText || !skillName) return false;
  const escaped = skillName.replace(/[.*+?^${}()|[\]\\]/gu, '\\$&');
  return new RegExp(`(?:^|[\\s(\\[])[$\\/]${escaped}(?=$|[\\s.,:;!?\\])])`, 'iu').test(requestText)
    || new RegExp(`(?:^|[^\\p{L}\\p{N}_-])${escaped}(?=$|[^\\p{L}\\p{N}_-])`, 'iu').test(requestText);
}

export async function loadProjectContext(workspace, requestText = '') {
  if (!workspace) return { files: [], skills: [], activeSkills: [], promptText: '' };
  let project;
  try {
    project = await realpath(workspace);
  } catch {
    return { files: [], skills: [], activeSkills: [], promptText: '' };
  }

  const files = [];
  for (const relPath of instructionCandidates) {
    const content = await readSafeText(project, relPath, maxFileChars);
    if (content) files.push({ path: relPath, content });
  }

  const skills = [];
  const activeSkills = [];
  const seenSkills = new Set();

  for (const rootRel of skillRoots) {
    const rootDir = join(project, rootRel);
    if (!inFolder(project, rootDir)) continue;
    const entries = await readdir(rootDir, { withFileTypes: true }).catch(() => []);
    for (const entry of entries) {
      if (skills.length >= 20) break;
      if (!entry.isDirectory()) continue;
      const skillRel = `${rootRel}/${entry.name}/SKILL.md`;
      const raw = await readSafeText(project, skillRel, maxSkillChars * 2);
      if (!raw) continue;
      const { meta, body } = parseFrontmatter(raw);
      const name = meta.name || entry.name;
      if (!name || seenSkills.has(name.toLowerCase())) continue;
      seenSkills.add(name.toLowerCase());
      const description = (meta.description || '').slice(0, 180);
      skills.push({ name, description, source: skillRel });
      if (activeSkills.length < 2 && body && matchesSkill(requestText, name)) {
        const clipped = body.length > maxSkillChars ? body.slice(0, maxSkillChars - 1) + '…' : body;
        activeSkills.push({ name, source: skillRel, content: clipped });
      }
    }
  }

  const parts = [];
  if (files.length) {
    parts.push('프로젝트 지침 파일 (현재 작업 규칙 참고):');
    for (const file of files) {
      parts.push(`[${file.path}]\n${file.content}`);
    }
  }
  if (skills.length) {
    parts.push('사용 가능한 프로젝트 스킬: ' + skills.map(s => `$${s.name}${s.description ? ` (${s.description})` : ''}`).join(', '));
  }
  for (const skill of activeSkills) {
    parts.push(`[활성 스킬: ${skill.name} (${skill.source})]\n${skill.content}`);
  }
  let promptText = parts.join('\n\n');
  if (promptText.length > maxPromptChars) promptText = promptText.slice(0, maxPromptChars - 1) + '…';
  return { files, skills, activeSkills, promptText };
}

const cleanOneLine = (value, max = 140) => {
  const s = typeof value === 'string' ? value.replace(/\s+/gu, ' ').trim() : '';
  return s.length > max ? s.slice(0, max - 1) + '…' : s;
};

export function compactRoomContext(room, { keepRecent = 12 } = {}) {
  const messages = Array.isArray(room?.messages) ? room.messages : [];
  if (messages.length <= keepRecent) return room?.compactedMemory || null;

  const older = messages.slice(0, messages.length - keepRecent);
  const userGoals = [];
  const decisions = [];
  const blockers = [];
  for (const msg of older) {
    if (!msg || typeof msg.text !== 'string' || !msg.text.trim()) continue;
    if (msg.author === 'user') userGoals.push(cleanOneLine(msg.text, 120));
    else if (msg.coordinator && !msg.error) decisions.push(cleanOneLine(msg.text, 140));
    else if (msg.error) blockers.push(cleanOneLine(msg.text, 120));
  }

  const changedFiles = [];
  for (const run of room?.history || []) {
    for (const item of run?.changes?.files || []) {
      if (item?.path) changedFiles.push(item.path);
    }
  }

  const sections = [];
  if (room?.brief?.goal) sections.push(`핵심 목표: ${cleanOneLine(room.brief.goal, 180)}`);
  if (userGoals.length) {
    sections.push('이전 사용자 요청:\n' + [...new Set(userGoals)].slice(-5).map(x => `- ${x}`).join('\n'));
  }
  if (decisions.length) {
    sections.push('이전 진행자 결론:\n' + [...new Set(decisions)].slice(-4).map(x => `- ${x}`).join('\n'));
  }
  if (changedFiles.length) {
    sections.push('누적 변경 파일: ' + [...new Set(changedFiles)].slice(-12).join(', '));
  }
  if (blockers.length) {
    sections.push('이전 오류/주의:\n' + [...new Set(blockers)].slice(-3).map(x => `- ${x}`).join('\n'));
  }

  let summary = sections.join('\n\n') || `이전 대화 ${older.length}건 요약`;
  if (summary.length > maxCompactedChars) summary = summary.slice(0, maxCompactedChars - 1) + '…';
  const compacted = {
    summary,
    coveredCount: older.length,
    updatedAt: new Date().toISOString(),
  };
  if (room) room.compactedMemory = compacted;
  return compacted;
}

export function shouldAutoCompact(room, { keepRecent = 12 } = {}) {
  if (!room || room.demo) return false;
  const total = Array.isArray(room.messages) ? room.messages.length : 0;
  const covered = room.compactedMemory?.coveredCount || 0;
  const uncovered = total - covered;
  if (total >= 24 && uncovered >= keepRecent + 12) return true;
  if (total > keepRecent + 6 && uncovered > keepRecent) {
    const contexts = Object.values(room.contexts || {});
    const highUsage = contexts.some(ctx => ctx?.window > 0 && ctx.used / ctx.window >= 0.75);
    if (highUsage) return true;
  }
  return false;
}
