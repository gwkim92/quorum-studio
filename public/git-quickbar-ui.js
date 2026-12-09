// Interactive header branch pill + Git quickbar popover (strict CSP safe).

export function createGitQuickbarController({
  $,
  node,
  button,
  svgIcon,
  api,
  route,
  getRoom,
  getGitInfo,
  onOpenChanges,
  onOpenGitPanel,
  onOpenTerminal,
  onStartReview,
}) {
  const pill = $('git-branch-pill');
  const pop = $('git-quickbar-popover');
  let loading = false;
  let lastWorkflow = null;
  let lastRoomId = '';

  function hidePopover() {
    if (pop?.matches?.(':popover-open')) pop.hidePopover();
  }

  function renderPopover() {
    if (!pop) return;
    const room = getRoom?.();
    const gitInfo = getGitInfo?.();
    if (!room || room.demo || !gitInfo?.isGit) {
      pop.replaceChildren(node('p', 'field-hint', 'Git 저장소 방에서 빠른 Git 작업을 열 수 있습니다.'));
      return;
    }
    const branch = lastWorkflow?.branch || gitInfo.branch || 'HEAD';
    const stagedCount = lastWorkflow?.staged?.length ?? gitInfo?.stagedCount ?? 0;
    const unstagedCount = lastWorkflow?.unstaged?.length ?? gitInfo?.unstagedCount ?? 0;
    const untrackedCount = lastWorkflow?.untracked?.length ?? gitInfo?.untrackedCount ?? 0;

    const head = node('div', 'git-quickbar-head');
    head.append(node('strong', 'git-quickbar-branch', branch));
    if (loading) head.append(node('span', 'field-hint', '새로고침 중…'));

    const counts = node('div', 'git-quickbar-counts');
    counts.append(
      node('span', 'git-quickbar-stat', `Staged ${stagedCount}`),
      node('span', 'git-quickbar-stat', `Modified ${unstagedCount}`),
      node('span', 'git-quickbar-stat', `Untracked ${untrackedCount}`),
    );

    const actions = node('div', 'git-quickbar-actions');
    actions.append(
      button('quiet-button git-quickbar-btn', '변경 파일 · Diff 보기', () => {
        hidePopover();
        onOpenChanges?.();
      }),
      button('quiet-button git-quickbar-btn', '커밋 · PR 패널', () => {
        hidePopover();
        onOpenGitPanel?.();
      }),
      button('quiet-button git-quickbar-btn', '하단 터미널 (⌘J)', () => {
        hidePopover();
        onOpenTerminal?.();
      }),
      button('primary git-quickbar-btn', '3-AI 코드 리뷰 (/review)', () => {
        hidePopover();
        onStartReview?.();
      }),
    );

    const children = [head, counts, actions];
    const worktrees = Array.isArray(gitInfo.worktrees) ? gitInfo.worktrees : [];
    if (worktrees.length) {
      const wt = node('div', 'git-quickbar-worktrees');
      wt.append(node('p', 'field-hint', `활성 작업 사본(Worktree) ${worktrees.length}개`));
      children.push(wt);
    }
    pop.replaceChildren(...children);
  }

  async function refreshWorkflow() {
    const room = getRoom?.();
    if (!room || room.demo || !room.workspace) return;
    loading = true;
    renderPopover();
    try {
      const res = await api(route(room.id) + '/git-workflow');
      if (getRoom?.()?.id === room.id) {
        lastWorkflow = res;
        lastRoomId = room.id;
      }
    } catch {}
    finally {
      loading = false;
      renderPopover();
    }
  }

  if (pop) {
    pop.addEventListener('toggle', event => {
      if (event.newState === 'open') refreshWorkflow();
    });
  }

  function sync() {
    if (!pill) return;
    const room = getRoom?.();
    const gitInfo = getGitInfo?.();
    if (room?.id !== lastRoomId) {
      lastWorkflow = null;
      lastRoomId = room?.id || '';
    }
    const visible = Boolean(!room?.demo && gitInfo?.isGit && gitInfo.branch);
    pill.hidden = !visible;
    if (!visible) {
      pill.dataset.branch = '';
      hidePopover();
      return;
    }
    const dirty = Number(gitInfo.dirtyCount ?? gitInfo.changedCount ?? 0);
    const sig = `${gitInfo.branch}:${dirty}`;
    if (pill.dataset.branch !== sig) {
      pill.dataset.branch = sig;
      const nodes = [svgIcon('branch'), node('span', 'git-branch-name', gitInfo.branch)];
      if (dirty > 0) nodes.push(node('span', 'git-dirty-badge', `±${dirty}`));
      pill.replaceChildren(...nodes);
    }
  }

  return {
    sync,
    refreshWorkflow,
  };
}
