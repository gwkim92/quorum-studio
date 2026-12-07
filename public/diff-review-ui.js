// Inline diff review comments + test-file filter (strict CSP safe).

export function isTestFilePath(filePath) {
  return /(\.(test|spec)\.[^./\\]+$|[\\/]__tests__[\\/]|^tests?[\\/])/iu.test(String(filePath || ''));
}

export function formatDiffReviewPrompt(comments) {
  const list = Array.isArray(comments) ? comments.filter(c => c && c.path && c.note) : [];
  if (!list.length) return '';
  const lines = list.map((c, idx) => {
    const loc = `${c.path}${c.lineNo ? ':' + c.lineNo : ''}`;
    const snippet = c.code ? ` — \`${String(c.code).trim().slice(0, 80)}\`` : '';
    return `${idx + 1}. \`${loc}\`${snippet}\n   리뷰 코멘트: ${String(c.note).trim()}`;
  });
  return `아래 Diff 리뷰 코멘트 ${list.length}건을 반영해 수정하고 검증해 주세요:\n\n${lines.join('\n')}`;
}

export function createDiffReviewController({ $, node, button, getRoomId, onApplyPrompt }) {
  const byRoom = new Map();
  let hideTests = false;

  function listFor(roomId = getRoomId?.()) {
    if (!roomId) return [];
    let list = byRoom.get(roomId);
    if (!list) {
      list = [];
      byRoom.set(roomId, list);
    }
    return list;
  }

  function renderReviewBar(roomId = getRoomId?.()) {
    const bar = $('diff-review-bar');
    if (!bar) return;
    const list = listFor(roomId);
    bar.hidden = list.length === 0;
    if (!list.length) {
      bar.replaceChildren();
      return;
    }
    const applyBtn = button('primary diff-review-send', `에이전트에게 수정 요청 (${list.length})`, () => {
      const prompt = formatDiffReviewPrompt(list);
      if (prompt) onApplyPrompt?.(prompt);
    });
    const clearBtn = button('quiet-button', '코멘트 비우기', () => {
      clearRoom(roomId);
    });
    bar.replaceChildren(
      node('span', 'diff-review-count', `Diff 인라인 리뷰 ${list.length}건 준비됨`),
      applyBtn,
      clearBtn,
    );
  }

  function addComment(roomId, { path, lineNo, kind, code, note }) {
    const cleanNote = String(note || '').trim();
    if (!roomId || !path || !cleanNote) return null;
    const item = {
      id: `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`,
      path,
      lineNo: lineNo || null,
      kind: kind || '',
      code: String(code || '').slice(0, 160),
      note: cleanNote.slice(0, 400),
    };
    listFor(roomId).push(item);
    renderReviewBar(roomId);
    return item;
  }

  function removeComment(roomId, commentId) {
    const list = listFor(roomId);
    const idx = list.findIndex(item => item.id === commentId);
    if (idx >= 0) list.splice(idx, 1);
    renderReviewBar(roomId);
  }

  function clearRoom(roomId = getRoomId?.()) {
    listFor(roomId).length = 0;
    renderReviewBar(roomId);
  }

  return {
    addComment,
    removeComment,
    clearRoom,
    getComments: (roomId, filePath) => listFor(roomId).filter(item => !filePath || item.path === filePath),
    renderReviewBar,
    isHidingTests: () => hideTests,
    toggleHideTests() {
      hideTests = !hideTests;
      return hideTests;
    },
  };
}
