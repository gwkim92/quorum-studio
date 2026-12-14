// Cargo-only builds without npm dependencies retain the same safe text view.
export function renderMarkdown(container, text) {
  container.classList.add('native-plain');
  container.textContent = text;
}
export async function copyText(text) {
  try { await navigator.clipboard.writeText(text); return true; }
  catch { return false; }
}
