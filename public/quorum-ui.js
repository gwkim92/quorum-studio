// 합의 결과 카드, 결정 기록 창, 모델별 결과 창입니다.
// 서버가 만든 이름표 대신 투표 결과에서 말을 정합니다. 그래서 예전 기록도 지금과 같은 말로 보입니다.
const kindNames = { general: '합의', review: '변경 내용 검토', architecture: '설계 검토', redteam: '기획서 검토' };
const voteNames = { approve: '찬성', concern: '조건부', block: '반대' };
const confidenceNames = { high: '확신 높음', medium: '확신 보통', low: '확신 낮음' };
const decisionNames = { adopt: '채택', adopt_with_work: '조건을 반영해 작업', reject: '기각' };
const eventNames = {
  verifyPass: '테스트 통과', verifyFail: '테스트 실패', escalationFix: '이어받아 고침', critiqueAdopted: '반대 의견 반영',
  humanAdopted: '내가 채택', humanRejected: '내가 기각', rollback: '되돌림',
};

const kindText = preset => kindNames[preset] || kindNames.general;
// '합의함 합의'처럼 겹치지 않도록, 검토를 요청한 합의에만 종류를 붙입니다.
const reviewKind = preset => (preset && preset !== 'general' ? kindText(preset) : '');

// 투표하지 못한 에이전트가 있으면 받은 표가 모두 찬성이어도 만장일치가 아닙니다.
export function verdictText({ status, counts = {}, missing }) {
  if (status === 'reached') return counts.approve === counts.total && !missing?.length ? '만장일치' : '합의함';
  if (status === 'conditional') return counts.block ? '조건부 합의 · 반대 있음' : '조건부 합의';
  return '합의 못 함';
}

const recordText = record => (record.type === 'human-decision'
  ? '내 결정: ' + (decisionNames[record.humanDecision?.decision] || '기록함') : verdictText(record));
const numbered = items => items.map((item, index) => `${index + 1}. ${item}`).join('\n');
const shortCommit = head => String(head || '').slice(0, 7);

function isStale(record, room, now) {
  if (!record?.gitHead || !now?.isGit || !room?.workspace || room.demo) return false;
  return Boolean((now.head && now.head !== record.gitHead) || (record.diffHash && now.diffHash && now.diffHash !== record.diffHash));
}

// 합의를 시작한 내 요청입니다. 합의 기록에는 앞부분만 남으므로 대화에서 원문을 찾습니다.
// 다른 세션이나 에이전트가 전한 글은 내 요청이 아니므로 찾지 않습니다.
function ownRequest({ requestText, runId }, messages = []) {
  const ofRun = messages.filter(item => runId && item.runId === runId);
  const own = ofRun.find(item => item.author === 'user' && !item.relayed && !item.steering);
  // 원문 앞의 명령어는 합의 종류로 따로 보내므로 뺍니다.
  if (own) return own.text.slice(Math.max(0, own.text.indexOf(requestText || '')));
  const retried = ofRun.find(item => item.retryOf && item.retryOf !== runId);
  return retried ? ownRequest({ requestText, runId: retried.retryOf }, messages) : '';
}

export function createQuorumController(deps) {
  const {
    $, node, button, statusText, api, route, copyText, people,
    getRoom, setRoom, onRoomUpdated, onReputationUpdated,
    onPrefillWork, onRerunConsensus, onComposerError,
  } = deps;

  const nameOf = vote => people[vote.agent]?.name || vote.name || vote.agent;
  const voteLine = vote => `${nameOf(vote)}: ${voteNames[vote.vote] || vote.vote} · ${vote.summary || ''}`;
  const modelLine = vote => `${nameOf(vote)} ${vote.modelId || ''} ×${Number(vote.weight ?? 1).toFixed(2)}`.replace(/\s+/gu, ' ');

  function decisionText({ decision, favoredAgents = [], note }) {
    const names = favoredAgents.map(id => people[id]?.name || id).join(', ');
    return ['내 결정: ' + (decisionNames[decision] || decision), names && '도움이 된 의견: ' + names, note].filter(Boolean).join(' · ');
  }

  function decisionMarkdown(q, conclusion, at) {
    const section = (title, lines) => (lines?.length ? [`## ${title}`, ...lines].join('\n') : '');
    return [
      `# ${kindText(q.preset)} · ${verdictText(q)}`,
      [at && '- 일시: ' + at, q.seq && `- 기록 ${q.seq}번 (sha256:${q.contentHash || ''})`, q.gitHead && '- 커밋: ' + q.gitHead].filter(Boolean).join('\n'),
      section('투표', [...(q.votes || []).map(voteLine), ...(q.missing || []).map(agent => nameOf({ agent }) + ': 투표하지 못함')].map(line => '- ' + line)),
      section('결론', [conclusion].filter(Boolean)),
      section('할 일', q.actionItems?.map((item, index) => `${index + 1}. ${item}`)),
      section('남은 쟁점', q.openConflicts?.map(item => '- ' + item)),
      section('내 결정', q.humanDecision && [decisionText(q.humanDecision).replace('내 결정: ', '- ')]),
    ].filter(Boolean).join('\n\n');
  }

  function copyButton(label, text) {
    const copy = button('quiet-button', label, async () => {
      statusText(copy, (await copyText(text())) ? '복사됨' : '복사 못 함');
      setTimeout(() => statusText(copy, label), 1500);
    });
    return copy;
  }

  function voteList({ votes = [], missing }) {
    const list = node('ul', 'quorum-votes');
    const add = (vote, kind, ...words) => {
      const row = node('li', 'quorum-vote' + kind), head = node('div', 'quorum-vote-head');
      const mark = node('span', 'tiny-mark ' + vote.agent, people[vote.agent]?.mark || '·');
      mark.setAttribute('aria-hidden', 'true');
      head.append(mark, node('strong', '', nameOf(vote)), ...words);
      row.append(head);
      if (vote.summary) row.append(node('p', '', vote.summary));
      list.append(row);
    };
    for (const vote of votes) {
      add(vote, ' is-' + (voteNames[vote.vote] ? vote.vote : 'concern'), node('span', 'quorum-vote-word', voteNames[vote.vote] || vote.vote),
        node('span', 'field-hint', [confidenceNames[vote.confidence], vote.isSkeptic && '반론 담당'].filter(Boolean).join(' · ')));
    }
    for (const agent of missing || []) add({ agent }, '', node('span', 'field-hint', '투표하지 못함'));
    return list;
  }

  function listBox(title, tag, items = []) {
    if (!items.length) return null;
    const box = node('div', 'quorum-list'), list = node(tag);
    list.append(...items.map(item => node('li', '', item)));
    box.append(node('strong', '', title), list);
    return box;
  }

  function staleNote(q, room) {
    const box = node('div', 'quorum-stale'), text = ownRequest(q, room.messages);
    box.append(node('span', '', `합의한 뒤 코드가 바뀌었습니다(합의한 커밋 ${shortCommit(q.gitHead)}).`));
    if (text) {
      const rerun = button('secondary', '지금 코드로 다시 합의', () => onRerunConsensus({ preset: q.preset || 'general', text }));
      rerun.dataset.idleOnly = 'true';
      box.append(rerun);
    }
    return box;
  }

  function agentPicks(votes) {
    const picks = node('div', 'quorum-picks');
    picks.append(node('span', 'field-hint', '도움이 된 의견 (선택)'));
    for (const vote of votes) {
      const label = node('label', 'checkbox-field'), check = node('input');
      check.type = 'checkbox';
      check.value = vote.agent;
      check.dataset.idleOnly = 'true';
      label.append(check, nameOf(vote));
      picks.append(label);
    }
    return picks;
  }

  function decisionBar(q, entry, room) {
    const bar = node('div', 'quorum-decide');
    bar.setAttribute('role', 'group');
    bar.setAttribute('aria-label', '내 결정');
    const note = node('input', 'quorum-note');
    note.type = 'text';
    note.placeholder = '이유 (선택)';
    note.maxLength = 300;
    note.setAttribute('aria-label', '결정한 이유 (선택)');
    const controls = [note];
    const decide = async (decision, done) => {
      for (const control of controls) control.disabled = true;
      try {
        const favoredAgents = [...bar.querySelectorAll('.checkbox-field input')].filter(check => check.checked).map(check => check.value);
        const text = note.value.trim();
        const res = await api(route(room.id) + '/consensus-decide', {
          messageId: entry.id, decision, ...(favoredAgents.length ? { favoredAgents } : {}), ...(text ? { note: text } : {}),
        });
        if (res.room) setRoom(res.room);
        if (Array.isArray(res.reputation)) onReputationUpdated?.(res.reputation);
        onRoomUpdated?.();
        done?.();
      } catch (error) {
        for (const control of controls) control.disabled = false;
        onComposerError?.(error.message);
      }
    };
    const startWork = () => {
      if (!room.workspace) return;
      const items = [...(q.actionItems || []), ...(q.conditions || []), ...(q.openConflicts || [])].filter(Boolean);
      onPrefillWork?.('아래 조건을 반영해 구현하고 테스트해 주세요:\n' + (items.length ? numbered(items) : q.conclusion || entry.text || ''));
    };
    controls.push(button('secondary', '채택', () => decide('adopt')),
      button('secondary', '조건을 반영해 작업', () => decide('adopt_with_work', startWork)),
      button('quiet-button', '기각', () => decide('reject')));
    if (!room.workspace) controls[2].title = '프로젝트 폴더를 지정하면 바로 작업으로 넘길 수 있습니다';
    for (const control of controls) control.dataset.idleOnly = 'true';
    const row = node('div', 'quorum-decide-row');
    row.append(...controls);
    bar.append(node('strong', '', '내 결정'), ...((q.votes || []).length > 1 ? [agentPicks(q.votes)] : []), row);
    return bar;
  }

  function saveToMemory(q, entry, room) {
    const save = button('quiet-button', '기억 파일에 저장', async () => {
      const heading = `${kindText(q.preset)} · ${verdictText(q)}`;
      save.disabled = true;
      try {
        await api(route(room.id) + '/memory', { heading, content: [
          `[${heading}] 찬성 ${q.counts?.approve ?? 0}/${q.counts?.total ?? 0}`,
          q.conclusion || entry.text,
          q.actionItems?.length && '할 일:\n' + q.actionItems.map(item => '- ' + item).join('\n'),
        ].filter(Boolean).join('\n\n') });
        onRoomUpdated?.({ refreshMemory: true });
        statusText(save, '저장됨');
      } catch (error) {
        save.disabled = false;
        onComposerError?.(error.message);
      }
    });
    return save;
  }

  // 기록 번호, 커밋, 해시, 모델별 비중은 확인할 때만 필요하므로 펼쳤을 때 보입니다.
  function moreDetails(q, conclusion) {
    const more = node('details', 'quorum-more');
    const lines = [
      [q.seq && `기록 ${q.seq}번`, q.gitHead && '커밋 ' + shortCommit(q.gitHead)].filter(Boolean).join(' · '),
      q.weights?.totalWeight > 0 && `가중 찬성 ${q.weights.approvePercent ?? 0}% (기준 67%) · ${(q.votes || []).map(modelLine).join(' · ')}`,
    ].filter(Boolean);
    more.append(node('summary', 'disclosure', '자세히'), ...lines.map(line => node('p', 'field-hint', line)));
    if (q.contentHash) more.append(node('code', 'quorum-hash', 'sha256:' + q.contentHash));
    more.append(copyButton('JSON 복사', () => JSON.stringify({ ...q, conclusion }, null, 2)));
    return more;
  }

  function cardFoot(q, entry, room) {
    const foot = node('div', 'quorum-foot');
    const conclusion = q.conclusion || entry.text || '';
    if (room.workspace && q.actionItems?.length) {
      foot.append(button('secondary', '결론대로 작업 요청', () => onPrefillWork?.('합의한 항목을 순서대로 구현하고 테스트해 주세요:\n' + numbered(q.actionItems))));
    }
    foot.append(copyButton('결정 복사', () => decisionMarkdown(q, conclusion, entry.at)), button('quiet-button', '결정 기록', () => openDecisionLedger(room)));
    if (room.workspace) foot.append(saveToMemory(q, entry, room));
    foot.append(moreDetails(q, conclusion));
    return foot;
  }

  function verdictHead(q) {
    const head = node('div', 'quorum-head'), { approve = 0, concern = 0, block = 0 } = q.counts || {};
    head.append(node('strong', 'quorum-verdict', verdictText(q)), node('span', '', reviewKind(q.preset)),
      node('span', 'quorum-tally', `찬성 ${approve} · 조건부 ${concern} · 반대 ${block}` + (q.missing?.length ? ' · 투표 못 함 ' + q.missing.length : '')));
    return head;
  }

  function renderVerdictCard(card, entry, { room, gitInfo, isBusy }) {
    const q = entry.pending ? null : entry.quorum;
    const stale = isStale(q, room, gitInfo);
    const key = q ? JSON.stringify([q, stale, room.workspace]) : '';
    if (card.dataset.quorum !== key) {
      card.dataset.quorum = key;
      card.hidden = !q;
      card.replaceChildren(...(q ? [
        verdictHead(q), stale && staleNote(q, room), voteList(q),
        listBox('남은 쟁점과 조건', 'ul', [...new Set([...(q.openConflicts || []), ...(q.conditions || [])])].slice(0, 10)),
        listBox('할 일', 'ol', q.actionItems),
        q.humanDecision ? node('p', 'quorum-decided', decisionText(q.humanDecision)) : !room.demo && decisionBar(q, entry, room),
        !room.demo && cardFoot(q, entry, room),
      ].filter(Boolean) : []));
      if (q) card.dataset.verdict = q.status;
    }
    // 실행이 시작되거나 끝날 때 카드를 다시 그리면 적던 이유가 사라지므로 버튼만 잠급니다.
    for (const control of card.querySelectorAll('[data-idle-only]')) control.disabled = isBusy;
  }

  function openDialog(id) {
    const dialog = $(id);
    if (dialog.open) return;
    dialog.showModal();
    dialog.focus({ preventScroll: true });
  }

  function recordRow(record, room, now) {
    const row = node('li'), details = node('details', 'record'), summary = node('summary', 'disclosure');
    const brief = node('div'), head = node('div', 'record-head');
    head.append(node('strong', '', recordText(record)), node('span', '', reviewKind(record.preset)),
      node('span', 'field-hint', new Date(record.createdAt).toLocaleString('ko-KR', { dateStyle: 'medium', timeStyle: 'short' })));
    if (isStale(record, room, now)) head.append(node('span', 'field-hint', '그 뒤 코드가 바뀜'));
    brief.append(head);
    if (record.conclusion) brief.append(node('p', 'record-preview', record.conclusion));
    summary.append(brief);
    const body = node('div', 'record-body');
    if (record.conclusion) body.append(node('p', '', record.conclusion));
    if (record.votes?.length) body.append(voteList(record.votes));
    body.append(...[listBox('할 일', 'ol', record.actionItems)].filter(Boolean));
    if (record.humanDecision) body.append(node('p', 'quorum-decided', decisionText(record.humanDecision)));
    const foot = node('div', 'quorum-foot');
    foot.append(copyButton('결정 복사', () => decisionMarkdown(record, record.conclusion, record.createdAt)),
      node('code', 'quorum-hash', [`${record.seq}번`, record.gitHead && '커밋 ' + shortCommit(record.gitHead), 'sha256:' + (record.contentHash || '')].filter(Boolean).join(' · ')));
    body.append(foot);
    details.append(summary, body);
    row.append(details);
    return row;
  }

  async function openDecisionLedger(room = getRoom()) {
    if (!room) return;
    openDialog('decisions-dialog');
    const status = $('decisions-chain-status'), list = $('decisions-list'), copyAll = $('decisions-copy-all');
    const say = (text, broken = false) => {
      status.className = broken ? 'form-error' : 'field-hint';
      statusText(status, text);
    };
    say('기록을 확인하는 중입니다…');
    list.replaceChildren();
    copyAll.hidden = true;
    try {
      const { records = [], verification = { valid: true, length: 0 }, currentFingerprint } = await api(route(room.id) + '/decisions');
      if (!verification.valid) say(`${(verification.brokenAt ?? 0) + 1}번 기록부터 저장할 때와 내용이 다릅니다.`, true);
      else say(records.length ? `기록 ${verification.length}건 · 저장한 뒤 바뀐 내용이 없습니다.`
        : '아직 결정 기록이 없습니다. 합의를 요청하면 결론과 내 결정이 여기에 남습니다.');
      copyAll.hidden = !records.length;
      copyAll.onclick = async () => {
        const done = await copyText(records.map(record => decisionMarkdown(record, record.conclusion, record.createdAt)).join('\n\n---\n\n'));
        statusText(copyAll, done ? '복사됨' : '복사 못 함');
        setTimeout(() => statusText(copyAll, '모두 복사'), 1500);
      };
      list.replaceChildren(...records.toReversed().map(record => recordRow(record, room, currentFingerprint)));
    } catch (error) {
      say(error.message || '결정 기록을 불러오지 못했습니다.', true);
    }
  }

  function modelRow(model, reset) {
    const row = node('li', 'model-result'), head = node('div', 'record-head');
    const clear = button('quiet-button', '초기화', () => reset({ modelId: model.modelId }, clear));
    clear.setAttribute('aria-label', model.modelId + ' 결과 초기화');
    head.append(node('strong', '', model.modelId), node('span', 'field-hint', `가중치 ×${Number(model.weight ?? 1).toFixed(2)} · 점수 ${model.score ?? 0}`), clear);
    const events = Object.entries(eventNames).filter(([key]) => model.events?.[key]).map(([key, name]) => `${name} ${model.events[key]}`);
    const areas = Object.entries(model.domains || {}).map(([key, value]) => `${key === 'work' ? '작업' : kindNames[key] || key} ${value}`);
    row.append(head, node('p', 'field-hint', [...events, areas.length && '분야별 점수: ' + areas.join(', ')].filter(Boolean).join(' · ')));
    return row;
  }

  async function openReputationDialog() {
    openDialog('reputation-dialog');
    const status = $('reputation-status'), list = $('reputation-list'), totals = $('reputation-telemetry'), resetAll = $('reputation-reset-all');
    statusText(status, '모델별 결과를 불러오는 중입니다…');
    totals.replaceChildren();
    list.replaceChildren();
    async function reset(body, control) {
      control.disabled = true;
      try {
        await api('/api/reputation/reset', body);
        await load();
      } catch (error) {
        control.disabled = false;
        statusText(status, error.message);
      }
    }
    async function load() {
      const { models = [], telemetry: sums = {} } = await api('/api/reputation');
      onReputationUpdated?.(models);
      const counts = [['합의함', sums.reachedCount], ['합의 못 함', sums.deadlockCount], ['첫 의견에서 만장일치', sums.fastPathCount], ['내가 정한 결정', sums.humanOverrides]];
      statusText(totals, sums.totalDecisions ? [`합의 ${sums.totalDecisions}번`, ...counts.filter(([, count]) => count).map(([name, count]) => `${name} ${count}`)].join(' · ') : '');
      statusText(status, models.length ? '가중치는 합의할 때 그 모델의 의견을 반영하는 비중입니다. ×0.50부터 ×2.00까지 바뀝니다.'
        : '아직 모델별 결과가 없습니다. 합의하거나 테스트를 실행하면 모델마다 쌓입니다.');
      resetAll.hidden = !models.length;
      resetAll.disabled = false;
      list.replaceChildren(...models.map(model => modelRow(model, reset)));
    }
    resetAll.onclick = () => { if (window.confirm('모든 모델의 점수를 처음 값(×1.00)으로 되돌릴까요?')) reset({}, resetAll); };
    try {
      await load();
    } catch (error) {
      statusText(status, error.message || '모델별 결과를 불러오지 못했습니다.');
    }
  }

  return { renderVerdictCard, openDecisionLedger, openReputationDialog };
}
