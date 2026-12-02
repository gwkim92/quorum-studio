// 여러 방의 저장된 실행 기록을 읽기 전용으로 검색합니다.
// 방 데이터를 바꾸거나 저장·실행·외부 요청을 하지 않습니다.
import { plainText, snippetAround } from '../public/markdown-text.js';

export const MAX_QUERY = 120;
export const MAX_RESULTS = 30;
export const MAX_REQUEST = 300;
export const MAX_PATHS = 5;
export const MAX_PATH = 200;

const normalize = value => String(value ?? '').normalize('NFC').replace(/\s+/gu, ' ').trim();
const fold = value => normalize(value).toLowerCase();
const clip = (value, size) => {
  const chars = Array.from(value);
  return chars.length > size ? chars.slice(0, size - 1).join('') + '…' : value;
};

export function searchQuery(input) {
  const text = Array.from(normalize(typeof input === 'string' ? input : '')).slice(0, MAX_QUERY).join('').trim();
  return fold(text);
}

function changedPaths(run) {
  const files = run?.changes?.files;
  if (!Array.isArray(files)) return [];
  return files.map(file => (typeof file?.path === 'string' ? file.path : '')).filter(Boolean);
}

const time = value => {
  const at = Date.parse(value);
  return Number.isFinite(at) ? at : 0;
};

export function searchRuns(rooms, input) {
  const query = searchQuery(input);
  if (!query || !Array.isArray(rooms)) return { results: [] };
  const found = [];
  for (const room of rooms) {
    if (!room || typeof room.id !== 'string' || !Array.isArray(room.history)) continue;
    const roomName = typeof room.name === 'string' ? room.name : '';
    const nameMatch = fold(roomName).includes(query);
    for (const run of room.history) {
      if (!run || typeof run.id !== 'string') continue;
      const request = typeof run.request === 'string' ? run.request : '';
      const paths = changedPaths(run).filter(path => fold(path).includes(query));
      if (!nameMatch && !paths.length && !fold(request).includes(query)) continue;
      found.push({
        roomId: room.id,
        roomName,
        runId: run.id,
        request: clip(normalize(request), MAX_REQUEST),
        status: typeof run.status === 'string' ? run.status : '',
        mode: typeof run.mode === 'string' ? run.mode : '',
        startedAt: typeof run.startedAt === 'string' ? run.startedAt : '',
        matchedPaths: paths.slice(0, MAX_PATHS).map(path => clip(path, MAX_PATH)),
      });
    }
  }
  found.sort((a, b) => time(b.startedAt) - time(a.startedAt));
  return { results: found.slice(0, MAX_RESULTS) };
}

export function searchMessages(rooms, input) {
  const query = searchQuery(input);
  if (!query || !Array.isArray(rooms)) return { results: [] };
  const found = [];
  for (const room of rooms) {
    if (!room || typeof room.id !== 'string' || !Array.isArray(room.messages)) continue;
    const roomName = typeof room.name === 'string' ? room.name : '';
    for (const item of room.messages) {
      if (!item || typeof item.id !== 'string' || item.author === 'system' || item.pending || item.error) continue;
      const text = typeof item.text === 'string' ? item.text : '';
      if (!text || !fold(text).includes(query)) continue;
      found.push({
        roomId: room.id,
        roomName,
        messageId: item.id,
        author: typeof item.author === 'string' ? item.author : 'user',
        text: snippetAround(normalize(plainText(text)), query, MAX_REQUEST),
        at: typeof item.at === 'string' ? item.at : '',
      });
    }
  }
  found.sort((a, b) => time(b.at) - time(a.at));
  return { results: found.slice(0, 20) };
}
