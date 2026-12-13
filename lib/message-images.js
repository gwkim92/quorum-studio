import { constants } from 'node:fs';
import { randomUUID } from 'node:crypto';
import { link, mkdir, open, realpath, rm, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import MarkdownIt from 'markdown-it/browser';
import { agentIds } from './agents.js';
import { imageMimeFromExt, validImageBuffer, videoMime } from './http-assets.js';
import { isRegisteredWorktree } from './project-changes.js';
import { configureMarkdown, projectMediaFile, projectMediaPath, videoExtension } from '../public/markdown-text.js';

const markdown = configureMarkdown(new MarkdownIt({ html: false, breaks: true }));
const maxCount = 32;
const maxBytes = 32 * 1024 * 1024;
const maxVideoBytes = 128 * 1024 * 1024;

function references(room, run) {
  const images = new Set(), videos = new Set();
  const messages = [room.messages, ...(room.tasks || []).filter(t => run.taskIds?.includes(t.id)).map(t => t.messages)];
  for (const group of messages) for (const entry of group || []) {
    if (entry.runId !== run.id || entry.pending || !agentIds.includes(entry.author) || !entry.text?.includes('[')) continue;
    for (const block of markdown.parse(entry.text, {})) for (const token of block.children || []) {
      const path = projectMediaPath(token.type === 'image' ? token.attrGet('src') :
        token.type === 'link_open' ? token.attrGet('href') : '');
      if (!path) continue;
      const paths = videoExtension.test(path) ? videos : images;
      if (paths.size < maxCount) paths.add(path);
    }
  }
  return new Set([...images,...videos]);
}

async function load(root, path, remaining) {
  const file = join(root, path);
  if (await realpath(file) !== file) return;
  const handle = await open(file, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
  try {
    const stat = await handle.stat();
    const { size, nlink } = stat;
    if (!stat.isFile() || nlink !== 1 || size < 12 || size > Math.min(remaining, 6 * 1024 * 1024)) return;
    const buf = Buffer.alloc(size);
    const { bytesRead } = await handle.read(buf, 0, size, 0);
    const mime = imageMimeFromExt[path.split('.').at(-1).toLowerCase()];
    if (bytesRead === size && validImageBuffer(buf, mime)) return buf;
  } finally { await handle.close(); }
}

// Stream videos to a private file and publish only a complete snapshot.
async function copyVideo(workspace, path, target, remaining) {
  const source = join(workspace,path);
  if (await realpath(source) !== source) return 0;
  const input = await open(source,constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
  const temp = target + '.' + randomUUID();
  let output;
  try {
    const stat = await input.stat();
    if (!stat.isFile() || stat.nlink !== 1 || stat.size < 16 || stat.size > Math.min(maxVideoBytes,remaining)) return 0;
    const sample = Buffer.alloc(Math.min(128,stat.size));
    await input.read(sample,0,sample.length,0);
    if (!videoMime(path,sample)) return 0;
    output = await open(temp,'wx',0o600);
    let bytes = 0;
    for await (const chunk of input.createReadStream({autoClose:false,start:0,end:stat.size-1})) {
      bytes += chunk.length;
      await output.writeFile(chunk);
    }
    const after = await input.stat();
    if (bytes !== stat.size || after.mtimeMs !== stat.mtimeMs || after.ctimeMs !== stat.ctimeMs || await realpath(source) !== source) return 0;
    await link(temp,target).catch(error => { if (error.code !== 'EEXIST') throw error; });
    return bytes;
  } finally {
    await input.close();
    if (output) { await output.close(); await rm(temp,{force:true}); }
  }
}

export async function openVideo(root, room, file) {
  if (!/^[a-f0-9]{36}\.(?:mp4|m4v|mov|webm)$/iu.test(file)) return;
  const path = join(await realpath(root),room.id,file);
  if (await realpath(path) !== path) return;
  const handle = await open(path,constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK);
  try {
    const stat = await handle.stat();
    if (stat.isFile() && stat.size <= maxVideoBytes) {
      const sample = Buffer.alloc(Math.min(128,stat.size));
      await handle.read(sample,0,sample.length,0);
      const mime = videoMime(file,sample);
      if (mime) return {handle,mime,size:stat.size};
    }
  } catch (error) { await handle.close(); throw error; }
  await handle.close();
}

// Copy only real media outputs mentioned in this room's completed replies.
// The existing authenticated attachment endpoint serves immutable snapshots.
export async function archiveMessageImages(attachmentsRoot, room, run, workspace, onlyPath) {
  if (!run?.id || room.demo || !room.workspace || !workspace || !/^[a-z0-9-]+$/iu.test(room.id)) return [];
  const paths = references(room, run);
  if (!paths.size || await realpath(workspace) !== workspace) return [];
  if (workspace !== room.workspace && !await isRegisteredWorktree(room.workspace, workspace)) return [];
  const root = await realpath(attachmentsRoot);
  const dir = join(root, room.id);
  await mkdir(dir, { recursive: true, mode: 0o700 });
  if (await realpath(dir) !== dir) return [];
  const saved = [];
  let remaining = maxBytes, videoBudget = 256 * 1024 * 1024;
  for (const path of paths) {
    if (onlyPath && path !== onlyPath) continue;
    const file = await projectMediaFile(room.id, run.id, path);
    if (videoExtension.test(path)) {
      const size = await copyVideo(workspace,path,join(dir,file),videoBudget).catch(() => 0);
      if (size) { saved.push({path,file}); videoBudget -= size; }
      continue;
    }
    const buffer = await load(workspace, path, remaining).catch(() => null);
    if (!buffer) continue;
    try {
      await writeFile(join(dir, file), buffer, { flag: 'wx', mode: 0o600 });
    } catch (error) {
      if (error.code !== 'EEXIST') throw error;
    }
    saved.push({ path, file });
    remaining -= buffer.length;
  }
  return saved;
}

// Backfill only a reference actually present in a completed agent message.
// The client supplies a run and a digest, never a filesystem path.
export async function recoverMessageImage(attachmentsRoot, room, runId, file) {
  if (!runId || !/^[a-f0-9]{36}\.(png|jpe?g|gif|webp|mp4|mov|m4v|webm)$/iu.test(file)) return false;
  const run = [room.run, ...(room.history || [])].find(item => item?.id === runId);
  if (!run || room.demo || !room.workspace) return false;
  const paths = references(room,run);
  for (const path of paths) {
    if (await projectMediaFile(room.id,run.id,path) !== file) continue;
    const workspace = run.worktree || room.workspace;
    return (await archiveMessageImages(attachmentsRoot,room,run,workspace,path)).length > 0;
  }
  return false;
}
