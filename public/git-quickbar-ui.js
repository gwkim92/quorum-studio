// 상단 바의 브랜치 단추와 Git 메뉴입니다. 상태를 읽는 곳은 app.js의 fetchGitInfo 하나이고, 여기서는 그 결과를 그립니다.

const wait = ms => new Promise(resolve => setTimeout(resolve, ms));

// 한 번 못 읽으면 잠깐 뒤 다시 읽습니다. 끝내 못 읽으면 마지막 상태를 지키고 읽지 못했다는 표시(unread)만 더합니다.
export async function readGitInfo(read, last, { pause = 1200 } = {}) {
  try { return await read(); } catch {}
  await wait(pause);
  try { return await read(); } catch { return { ...last, unread: true }; }
}

// 여기서 푸시하고 PR을 만들 수 없는 까닭입니다. 만들 수 있으면 빈 글자입니다. main과 master는 서버도 거절합니다.
export function pushBlocker({ branch = '', defaultBranch, hasRemote, ghAvailable } = {}) {
  if (!branch || branch === 'HEAD') return '브랜치에 있지 않아 푸시할 수 없습니다. 브랜치를 만든 뒤 다시 여세요.';
  if (!hasRemote) return '원격 저장소(origin)가 없어 푸시할 수 없습니다.';
  if (['main', 'master', defaultBranch].includes(branch)) return branch + '에는 바로 푸시하지 않습니다. 새 브랜치에서 작업하면 여기서 푸시하고 PR을 만들 수 있습니다.';
  if (!ghAvailable) return 'GitHub CLI(gh)를 찾지 못해 PR을 만들 수 없습니다. 설치한 뒤 다시 여세요.';
  return '';
}

const count = (label, list) => (list?.length ? [label + ' ' + list.length] : []);
function changeText(flow) {
  const changed = [...count('커밋 대기', flow.staged), ...count('수정', flow.unstaged), ...count('새 파일', flow.untracked), ...(flow.skippedSensitive ? ['따로 확인할 파일 ' + flow.skippedSensitive] : [])];
  return [...(changed.length ? changed : ['바뀐 파일 없음']), ...(flow.aheadCount ? ['푸시하지 않은 커밋 ' + flow.aheadCount] : [])].join(' · ');
}

export function createGitQuickbarController({
  $, node, button, svgIcon, api, route, getRoom, getGitInfo,
  onCommit, onOpenChanges, onPullRequest, onStartReview, onRefresh,
}) {
  const pill = $('git-branch-pill');
  const pop = $('git-quickbar-popover');
  let workflow = null;
  let failed = false;
  let roomId = '';

  const item = (className, label, action) => button(className, label, () => {
    pop.hidePopover?.();
    action?.();
  });

  function menuParts() {
    if (failed) {
      return [node('p', 'field-hint', 'Git 상태를 읽지 못했습니다.'), button('secondary', '다시 읽기', () => { onRefresh?.(); refreshWorkflow(); })];
    }
    if (!workflow) return [node('p', 'field-hint', 'Git 상태를 읽는 중입니다…')];
    if (!workflow.isGit) return [node('p', 'field-hint', '이 프로젝트는 Git 저장소가 아닙니다.')];
    const head = node('div', 'git-quickbar-head');
    head.append(node('strong', 'git-quickbar-branch', workflow.branch || 'HEAD'));
    const actions = node('div', 'git-quickbar-actions');
    const blocker = pushBlocker(workflow);
    if (workflow.hasChanges || workflow.skippedSensitive) {
      actions.append(
        item('primary', '커밋', onCommit),
        item('quiet-button', '변경 보기', onOpenChanges),
        item('quiet-button', '변경 내용 검토 (/review)', onStartReview),
      );
    }
    if (!blocker) actions.append(item('quiet-button', '푸시하고 PR 만들기', onPullRequest));
    const parts = [head, node('p', 'git-quickbar-counts', changeText(workflow)), actions];
    if (blocker) parts.push(node('p', 'git-quickbar-note', blocker));
    return parts;
  }

  // 새로 읽은 뒤 다시 그려도 키보드 초점은 같은 단추에 남습니다.
  function renderMenu() {
    const focused = pop.contains(document.activeElement) ? document.activeElement.textContent : '';
    pop.replaceChildren(...menuParts());
    if (focused) [...pop.querySelectorAll('button')].find(control => control.textContent === focused)?.focus();
  }

  async function refreshWorkflow() {
    const room = getRoom();
    if (!room?.workspace || room.demo) return;
    renderMenu();
    let next = null;
    try { next = await api(route(room.id) + '/git-workflow'); } catch {}
    if (getRoom()?.id !== room.id) return;
    workflow = next || workflow;
    failed = !next;
    renderMenu();
  }

  pop.addEventListener('toggle', event => {
    if (event.newState === 'open') refreshWorkflow();
  });

  function sync() {
    const room = getRoom();
    const info = getGitInfo();
    if (room?.id !== roomId) {
      workflow = null;
      failed = false;
      roomId = room?.id || '';
    }
    pill.hidden = Boolean(!room || room.demo || !(info?.unread || (info?.isGit && info.branch)));
    if (pill.hidden) {
      if (pop.matches(':popover-open')) pop.hidePopover();
      return;
    }
    // 커밋하기 전에 확인할 파일(leftOut)도 바뀐 파일입니다. 변경 보기의 제목과 같은 수를 적습니다.
    const dirty = Number(info.dirtyCount ?? info.changedCount ?? 0) + Number(info.skippedSensitive ?? 0);
    const branch = info.branch || 'Git';
    const signature = JSON.stringify([branch, dirty, info.unread]);
    if (pill.dataset.signature === signature) return;
    pill.dataset.signature = signature;
    pill.title = info.unread ? 'Git 상태를 읽지 못했습니다. 눌러서 다시 읽으세요.' : branch + (dirty ? ' · 바뀐 파일 ' + dirty + '개' : ' · 바뀐 파일 없음');
    pill.setAttribute('aria-label', 'Git 메뉴: ' + pill.title);
    pill.replaceChildren(svgIcon('branch'), node('span', 'git-branch-name', branch));
    if (dirty) pill.append(node('span', 'git-dirty-badge', '±' + dirty));
    // 좁은 화면에서는 같은 메뉴를 더 보기 목록의 이 줄로 엽니다.
    $('open-git-mobile')?.replaceChildren('Git', node('small', '', branch + (dirty ? ' ±' + dirty : '')));
  }

  return { sync, refreshWorkflow };
}
