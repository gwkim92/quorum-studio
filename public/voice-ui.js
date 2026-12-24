// 브라우저·모바일 Web Speech API(STT) 음성 입력 컨트롤러입니다.
export function createVoiceInput({
  $,
  draftEl,
  triggerBtn,
  liveBarEl,
  liveTextEl,
  stopBtn,
  onDraftChange,
  onError,
  closeComposerTools,
} = {}) {
  const SpeechRec = typeof window !== 'undefined'
    ? (window.SpeechRecognition || window.webkitSpeechRecognition)
    : null;
  let recognition = null;
  let active = false;
  let baseDraft = '';
  let committedFinal = '';

  function syncUi(listening, preview = '') {
    if (triggerBtn) {
      triggerBtn.setAttribute('aria-pressed', String(listening));
      triggerBtn.lastElementChild.textContent = listening ? '음성 듣는 중…' : '음성으로 입력';
      triggerBtn.classList.toggle('is-listening', listening);
    }
    if (liveBarEl) liveBarEl.hidden = !listening;
    if (liveTextEl) liveTextEl.textContent = preview || '말씀하시면 실시간으로 입력창에 적힙니다…';
  }

  function stop() {
    if (!active && !recognition) return;
    active = false;
    try { recognition?.stop(); } catch {}
    recognition = null;
    syncUi(false);
  }

  function start() {
    if (!SpeechRec || !draftEl) return;
    if (active) {
      stop();
      return;
    }
    closeComposerTools?.();
    const rec = new SpeechRec();
    rec.lang = 'ko-KR';
    rec.interimResults = true;
    rec.continuous = true;
    baseDraft = draftEl.value;
    committedFinal = '';
    active = true;
    recognition = rec;
    syncUi(true);

    rec.onresult = event => {
      if (!active) return;
      let finals = '';
      let interim = '';
      for (let i = 0; i < event.results.length; i++) {
        const res = event.results[i];
        const transcript = String(res[0]?.transcript || '').trim();
        if (!transcript) continue;
        if (res.isFinal) finals += (finals ? ' ' : '') + transcript;
        else interim += (interim ? ' ' : '') + transcript;
      }
      if (finals && finals !== committedFinal) {
        committedFinal = finals;
        const prefix = baseDraft.trim() ? `${baseDraft.trimEnd()} ` : '';
        draftEl.value = `${prefix}${committedFinal}`.slice(0, 9000);
        onDraftChange?.();
      }
      syncUi(true, interim || committedFinal || '음성을 듣고 있습니다…');
    };

    rec.onerror = event => {
      const code = event?.error || '';
      if (code === 'not-allowed' || code === 'service-not-allowed') {
        onError?.('마이크 권한이 허용되지 않았습니다. 브라우저 설정에서 마이크 권한을 켜 주세요.');
      } else if (code !== 'aborted' && code !== 'no-speech') {
        onError?.('음성 인식 중 오류가 발생했습니다.');
      }
      stop();
    };

    rec.onend = () => {
      if (recognition === rec) {
        active = false;
        recognition = null;
        syncUi(false);
      }
    };

    try {
      rec.start();
    } catch {
      onError?.('음성 인식을 시작하지 못했습니다.');
      stop();
    }
  }

  if (!SpeechRec) {
    if (triggerBtn) triggerBtn.hidden = true;
    return { supported: false, start: () => {}, stop: () => {}, isActive: () => false };
  }

  if (triggerBtn) {
    triggerBtn.hidden = false;
    triggerBtn.addEventListener('click', start);
  }
  stopBtn?.addEventListener('click', stop);
  syncUi(false);

  return {
    supported: true,
    start,
    stop,
    isActive: () => active,
  };
}
