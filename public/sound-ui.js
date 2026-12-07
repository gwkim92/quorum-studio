// Synthesized Web Audio chimes for run completion and approval prompts (zero external audio assets).

export function createSoundController({ storageKey = 'quorum:sound-chime' } = {}) {
  let enabled = true;
  try {
    const saved = localStorage.getItem(storageKey);
    if (saved === '0') enabled = false;
  } catch {}

  let ctx = null;
  function getCtx() {
    if (!enabled) return null;
    const AudioCtx = typeof window !== 'undefined' && (window.AudioContext || window.webkitAudioContext);
    if (!AudioCtx) return null;
    if (!ctx) ctx = new AudioCtx();
    if (ctx.state === 'suspended') ctx.resume?.().catch(() => {});
    return ctx;
  }

  function tone(ac, freq, startOffset, durationSec) {
    const now = ac.currentTime + startOffset;
    const osc = ac.createOscillator();
    const gain = ac.createGain();
    osc.type = 'sine';
    osc.frequency.setValueAtTime(freq, now);
    gain.gain.setValueAtTime(0.0001, now);
    gain.gain.exponentialRampToValueAtTime(0.035, now + 0.015);
    gain.gain.exponentialRampToValueAtTime(0.0001, now + durationSec);
    osc.connect(gain);
    gain.connect(ac.destination);
    osc.start(now);
    osc.stop(now + durationSec + 0.01);
  }

  function playCompletion() {
    try {
      const ac = getCtx();
      if (!ac) return;
      tone(ac, 523.25, 0, 0.11); // C5
      tone(ac, 659.25, 0.08, 0.15); // E5
    } catch {}
  }

  function playAttention() {
    try {
      const ac = getCtx();
      if (!ac) return;
      tone(ac, 440, 0, 0.1); // A4
      tone(ac, 440, 0.12, 0.12);
    } catch {}
  }

  function setEnabled(next) {
    enabled = Boolean(next);
    try { localStorage.setItem(storageKey, enabled ? '1' : '0'); } catch {}
    return enabled;
  }

  return {
    isEnabled: () => enabled,
    setEnabled,
    toggle: () => setEnabled(!enabled),
    playCompletion,
    playAttention,
  };
}
