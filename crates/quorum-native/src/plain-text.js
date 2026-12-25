// Cargo-only builds without npm dependencies retain the same safe text view.
export function renderMarkdown(container, text) {
  container.classList.add('native-plain');
  container.textContent = text;
}
export async function copyText(text) {
  try { await navigator.clipboard.writeText(text); return true; }
  catch { return false; }
}

// The plain view has no wide tables, so only the row of settings tabs would
// show a faded edge.
export function watchWide() {}

import { authUrl } from './api-client.js';
export function videoPlayer(url, name) {
  const video = document.createElement('video');
  video.controls = true;
  video.playsInline = true;
  video.preload = 'metadata';
  video.className = 'reply-player';
  video.setAttribute('aria-label', name + ' 재생');
  video.src = authUrl(url);
  return video;
}
