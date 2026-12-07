export function createQuorumController(deps) {
  const {
    $, node, button, statusText, api, route, copyText, people,
    getRoom, setRoom, onRoomUpdated, onReputationUpdated,
    onPrefillWork, onRerunConsensus, onComposerError,
  } = deps;

  const voteLabels = { approve: '찬성', concern: '조건부', block: '반대' };
  const confLabels = { high: '확신 높음', medium: '보통', low: '유보' };
  const hitlLabels = { adopt: '사용자 채택', adopt_with_work: '조건 반영 보완 실행', reject: '기각' };

  function isRecordStale(rec, currentRoom, fp) {
    if (!rec || currentRoom?.demo || !currentRoom?.workspace || !fp?.isGit || !rec.gitHead) return false;
    if (fp.head && fp.head !== rec.gitHead) return true;
    if (rec.diffHash && fp.diffHash && fp.diffHash !== rec.diffHash) return true;
    return false;
  }

  function formatAdrMarkdown(q, fallbackText = '', decidedAt = '') {
    const adrLines = [
      `# [${q.presetLabel || '정족수 합의'}] ${q.statusLabel || '판정'}`,
      '',
      `- 일시: ${q.decidedAt || decidedAt || ''}`,
      q.seq ? `- Decision Record: #${q.seq} (sha256:${q.contentHash || ''})` : '',
      q.gitHead ? `- Git HEAD: ${q.gitHead}${q.diffHash ? ` (diff ${q.diffHash.slice(0, 12)})` : ''}` : '',
      '',
      '## 투표 요약',
      ...(q.votes || []).map(v => `- ${people[v.agent]?.name || v.name || v.agent} [${v.modelId || v.agent} · ×${Number(v.weight ?? 1).toFixed(2)}${v.isSkeptic ? ' · Skeptic' : ''}]: ${voteLabels[v.vote] || v.vote} — ${v.summary || ''}`),
      '',
      '## 결론',
      q.conclusion || fallbackText || '',
      ...(q.actionItems?.length ? ['', '## 실행 항목', ...q.actionItems.map((it, idx) => `${idx + 1}. ${it}`)] : []),
      ...(q.openConflicts?.length ? ['', '## 남은 쟁점', ...q.openConflicts.map(it => `- ${it}`)] : []),
    ];
    if (q.humanDecision) {
      const favNames = (q.humanDecision.favoredAgents || []).map(id => people[id]?.name || id).join(', ');
      adrLines.push(
        '',
        '## 사용자 최종 의결',
        `- ${hitlLabels[q.humanDecision.decision] || q.humanDecision.decision}${favNames ? ` [채택: ${favNames}]` : ''}${q.humanDecision.note ? ` — ${q.humanDecision.note}` : ''}`,
      );
    }
    return adrLines.filter(line => line !== '').join('\n');
  }

  function renderVerdictCard(quorumEl, entry, { room, gitInfo, isBusy }) {
    if (!quorumEl) return;
    const q = !entry.pending ? entry.quorum : null;
    const stale = isRecordStale(q, room, gitInfo);
    const qKey = q ? JSON.stringify([q, stale, isBusy]) : '';
    if (quorumEl.dataset.quorum === qKey) return;
    quorumEl.dataset.quorum = qKey;
    quorumEl.hidden = !q;
    quorumEl.classList.remove('is-reached', 'is-conditional', 'is-deadlock');
    if (!q) {
      quorumEl.replaceChildren();
      return;
    }

    const qHead = node('div', 'quorum-card-head');
    const statusClass = q.status === 'reached' ? 'is-reached' : q.status === 'deadlock' ? 'is-deadlock' : 'is-conditional';
    quorumEl.classList.add(statusClass);
    qHead.append(
      node('span', 'quorum-preset-pill', q.presetLabel || '정족수 합의'),
      node('span', 'quorum-status-pill ' + statusClass, q.statusLabel || '판정'),
    );
    if (q.fastPath) qHead.append(node('span', 'quorum-fastpath-pill', 'Fast-Path 1R'));
    const w = q.weights;
    const tallyText = w && w.totalWeight > 0
      ? `가중 찬성 ${w.approveWeight}/${w.totalWeight} (${w.approvePercent ?? 0}% · 찬성 ${q.counts?.approve ?? 0} · 조건부 ${q.counts?.concern ?? 0} · 반대 ${q.counts?.block ?? 0})`
      : `찬성 ${q.counts?.approve ?? 0} · 조건부 ${q.counts?.concern ?? 0} · 반대 ${q.counts?.block ?? 0} (기준 ${q.threshold ?? 0}/${q.counts?.total ?? 0})`;
    qHead.append(node('span', 'quorum-tally', tallyText));

    const parts = [qHead];
    if (w && w.totalWeight > 0) {
      const pct = Math.max(0, Math.min(100, Number(w.approvePercent ?? 0)));
      const meterRow = node('div', 'quorum-meter-row');
      const meter = node('meter', 'quorum-meter ' + statusClass);
      meter.min = 0;
      meter.max = 100;
      meter.low = 66;
      meter.high = 67;
      meter.optimum = 100;
      meter.value = pct;
      meter.setAttribute('aria-label', `가중 정족수 비율 ${pct}%`);
      meterRow.append(meter, node('span', 'quorum-meter-text', `가중 찬성 ${pct}% · 정족수 기준 67%`));
      parts.push(meterRow);
    }
    if (q.contentHash || q.gitHead) {
      const hashRow = node('div', 'quorum-hash-row');
      if (q.contentHash) {
        const hashText = q.seq ? `#${q.seq} · sha256:${q.contentHash.slice(0, 12)}` : `sha256:${q.contentHash.slice(0, 12)}`;
        const hashPill = node('span', 'quorum-hash-pill', hashText);
        hashPill.title = `Decision Hash: ${q.contentHash}${q.prevHash ? `\nPrev Hash: ${q.prevHash}` : ''}`;
        hashRow.append(hashPill);
      }
      if (q.gitHead) {
        const gitPill = node('span', 'quorum-git-chip', `HEAD ${q.gitHead.slice(0, 7)}`);
        gitPill.title = `Git HEAD: ${q.gitHead}${q.diffHash ? `\nDiff: ${q.diffHash.slice(0, 12)}` : ''}`;
        hashRow.append(gitPill);
      }
      parts.push(hashRow);
    }

    if (stale) {
      const staleBox = node('div', 'quorum-stale');
      staleBox.append(node('span', 'quorum-stale-text', `코드베이스가 합의 시점(${q.gitHead.slice(0, 7)}) 이후 변경되었습니다. 최신 상태 기준으로 재검증을 권장합니다.`));
      if (q.requestText && typeof onRerunConsensus === 'function') {
        const rerunBtn = button('secondary quorum-stale-rerun', '최신 코드로 재합의', () => {
          onRerunConsensus({ preset: q.preset || 'general', text: q.requestText });
        });
        rerunBtn.disabled = isBusy;
        staleBox.append(rerunBtn);
      }
      parts.push(staleBox);
    }

    const votesUl = node('ul', 'quorum-votes');
    for (const v of q.votes || []) {
      const vLi = node('li', 'quorum-vote-row');
      const who = node('span', 'quorum-vote-agent');
      const mark = node('span', 'tiny-mark ' + v.agent, people[v.agent]?.mark || '·');
      mark.setAttribute('aria-hidden', 'true');
      who.append(mark, node('strong', '', people[v.agent]?.name || v.name || v.agent));
      if (v.isSkeptic) who.append(node('span', 'quorum-skeptic-pill', 'Skeptic'));
      if (v.modelId || v.weight !== undefined) {
        who.append(node('span', 'quorum-weight-chip', `${v.modelId || v.agent} · ×${Number(v.weight ?? 1).toFixed(2)}`));
      }
      const pillClass = v.vote === 'approve' ? 'is-approve' : v.vote === 'block' ? 'is-block' : 'is-concern';
      vLi.append(
        who,
        node('span', 'quorum-vote-pill ' + pillClass, voteLabels[v.vote] || v.vote),
        node('span', 'quorum-vote-conf', confLabels[v.confidence] || v.confidence),
        node('span', 'quorum-vote-summary', v.summary || ''),
      );
      votesUl.append(vLi);
    }
    parts.push(votesUl);

    const conflictItems = [...(q.openConflicts || []), ...(q.conditions || [])];
    if (conflictItems.length) {
      const confBox = node('div', 'quorum-conflicts');
      confBox.append(node('strong', '', '남은 쟁점 · 보완 조건'));
      const cUl = node('ul');
      for (const c of [...new Set(conflictItems)].slice(0, 10)) cUl.append(node('li', '', c));
      confBox.append(cUl);
      parts.push(confBox);
    }
    if (q.actionItems?.length) {
      const actBox = node('div', 'quorum-actions-box');
      actBox.append(node('strong', '', '합의된 실행 항목'));
      const aOl = node('ol', 'quorum-actions-list');
      for (const a of q.actionItems) aOl.append(node('li', '', a));
      actBox.append(aOl);
      parts.push(actBox);
    }

    if (q.humanDecision) {
      const hd = q.humanDecision;
      const favNames = (hd.favoredAgents || []).map(id => people[id]?.name || id).join(', ');
      parts.push(node('div', 'quorum-hitl-badge', `최종 의결: ${hitlLabels[hd.decision] || hd.decision}${favNames ? ` · 채택: ${favNames}` : ''}${hd.note ? ` · ${hd.note}` : ''}`));
    } else if (!room.demo) {
      const hitlBar = node('div', 'quorum-hitl-bar');
      hitlBar.append(node('span', 'quorum-hitl-label', '사용자 의결'));

      const selectedAgents = new Set();
      if ((q.votes || []).length > 1) {
        const pickWrap = node('div', 'quorum-hitl-picks-wrap');
        pickWrap.append(node('span', 'quorum-hitl-sublabel', '평판 반영 대상 (선택)'));
        const pickRow = node('div', 'quorum-hitl-picks');
        for (const v of q.votes || []) {
          const chip = button('quorum-hitl-pick', people[v.agent]?.name || v.name || v.agent, () => {
            if (selectedAgents.has(v.agent)) {
              selectedAgents.delete(v.agent);
              chip.classList.remove('is-selected');
              chip.setAttribute('aria-pressed', 'false');
            } else {
              selectedAgents.add(v.agent);
              chip.classList.add('is-selected');
              chip.setAttribute('aria-pressed', 'true');
            }
          });
          chip.setAttribute('aria-pressed', 'false');
          chip.disabled = isBusy;
          pickRow.append(chip);
        }
        pickWrap.append(pickRow);
        hitlBar.append(pickWrap);
      }

      const noteInput = document.createElement('input');
      noteInput.type = 'text';
      noteInput.className = 'quorum-hitl-note';
      noteInput.placeholder = '의결 사유 (선택)';
      noteInput.maxLength = 300;
      noteInput.disabled = isBusy;

      const decideButtons = [];
      const sendDecision = async (decision, onDone) => {
        for (const b of decideButtons) b.disabled = true;
        noteInput.disabled = true;
        try {
          const favoredAgents = [...selectedAgents];
          const noteVal = noteInput.value.trim();
          const res = await api(route(room.id) + '/consensus-decide', {
            messageId: entry.id,
            decision,
            ...(favoredAgents.length ? { favoredAgents } : {}),
            ...(noteVal ? { note: noteVal } : {}),
          });
          if (res.room) setRoom(res.room);
          if (Array.isArray(res.reputation)) onReputationUpdated?.(res.reputation);
          onRoomUpdated?.();
          onDone?.();
        } catch (err) {
          for (const b of decideButtons) b.disabled = isBusy;
          noteInput.disabled = isBusy;
          onComposerError?.(err.message);
        }
      };

      const adoptBtn = button('secondary', '사용자 채택', () => sendDecision('adopt'));
      const workBtn = button('secondary', '조건 반영 작업', () => sendDecision('adopt_with_work', () => {
        if (!room.workspace) return;
        const items = [...(q.actionItems || []), ...(q.conditions || []), ...(q.openConflicts || [])].filter(Boolean);
        const prompt = '사용자 의결(조건 반영)에 따라 다음 항목을 구현하고 검증하세요:\n' +
          (items.length ? items.map((it, idx) => `${idx + 1}. ${it}`).join('\n') : (q.conclusion || entry.text || ''));
        onPrefillWork?.(prompt);
      }));
      if (!room.workspace) workBtn.title = '프로젝트 폴더를 지정하면 바로 작업으로 넘길 수 있습니다';
      const rejectBtn = button('quiet-button', '기각', () => sendDecision('reject'));
      decideButtons.push(adoptBtn, workBtn, rejectBtn);
      for (const b of decideButtons) b.disabled = isBusy;
      const actionRow = node('div', 'quorum-hitl-actions');
      actionRow.append(noteInput, adoptBtn, workBtn, rejectBtn);
      hitlBar.append(actionRow);
      parts.push(hitlBar);
    }

    if (!room.demo) {
      const foot = node('div', 'quorum-card-foot');
      if (room.workspace && q.actionItems?.length) {
        foot.append(button('secondary', '결론대로 작업 요청', () => {
          onPrefillWork?.('합의된 다음 실행 항목을 순서대로 구현하고 검증하세요:\n' + q.actionItems.map((it, idx) => `${idx + 1}. ${it}`).join('\n'));
        }));
      }
      const adrBtn = button('quiet-button', 'ADR 복사', async () => {
        const ok = await copyText(formatAdrMarkdown(q, entry.text || '', entry.at || ''));
        statusText(adrBtn, ok ? '복사됨' : '복사 못 함');
        setTimeout(() => statusText(adrBtn, 'ADR 복사'), 1500);
      });
      const jsonBtn = button('quiet-button', 'JSON 복사', async () => {
        const payload = JSON.stringify({ ...q, conclusion: q.conclusion || entry.text || '' }, null, 2);
        const ok = await copyText(payload);
        statusText(jsonBtn, ok ? '복사됨' : '복사 못 함');
        setTimeout(() => statusText(jsonBtn, 'JSON 복사'), 1500);
      });
      const ledgerBtn = button('quiet-button', '의사결정 원장', () => openDecisionLedger(room));
      foot.append(adrBtn, jsonBtn, ledgerBtn);
      if (room.workspace) {
        const saveMemBtn = button('quiet-button', '메모리에 저장', async () => {
          saveMemBtn.disabled = true;
          try {
            const memBody = [
              `[${q.presetLabel} · ${q.statusLabel}] 가중 찬성 ${w?.approveWeight ?? q.counts?.approve}/${w?.totalWeight ?? q.counts?.total}`,
              q.conclusion || entry.text,
              q.actionItems?.length ? '실행 항목:\n' + q.actionItems.map(x => `- ${x}`).join('\n') : '',
            ].filter(Boolean).join('\n\n');
            await api(route(room.id) + '/memory', { content: memBody, heading: `${q.presetLabel} · ${q.statusLabel}` });
            onRoomUpdated?.({ refreshMemory: true });
            statusText(saveMemBtn, '저장됨');
          } catch {
            saveMemBtn.disabled = false;
          }
        });
        foot.append(saveMemBtn);
      }
      parts.push(foot);
    }
    quorumEl.replaceChildren(...parts);
  }

  async function openDecisionLedger(targetRoom = getRoom()) {
    const dialog = $('decisions-dialog');
    if (!dialog || !targetRoom) return;
    if (!dialog.open) {
      dialog.showModal();
      dialog.focus({ preventScroll: true });
    }
    const statusEl = $('decisions-chain-status');
    const metaEl = $('decisions-chain-meta');
    const listEl = $('decisions-list');
    const copyAllBtn = $('decisions-copy-all');
    statusText(statusEl, '의사결정 해시 체인을 검증하는 중입니다…');
    metaEl.replaceChildren();
    listEl.replaceChildren();
    if (copyAllBtn) copyAllBtn.disabled = true;

    try {
      const data = await api(route(targetRoom.id) + '/decisions');
      const { records = [], verification = { valid: true, length: 0 }, currentFingerprint = {} } = data || {};
      statusEl.className = 'tag ' + (verification.valid ? 'is-valid' : 'is-tampered');
      statusText(statusEl, verification.valid
        ? `SHA-256 해시 체인 검증됨 (${verification.length}건)`
        : `체인 무결성 오류 (#${(verification.brokenAt ?? 0) + 1})`);

      if (currentFingerprint?.isGit) {
        metaEl.append(
          node('span', 'quorum-git-chip', `현재 HEAD ${String(currentFingerprint.head || '').slice(0, 7)}`),
          node('span', 'quorum-hash-pill', `diff ${String(currentFingerprint.diffHash || '').slice(0, 12)}`),
        );
      }
      if (!records.length) {
        listEl.append(node('li', 'field-hint', '아직 기록된 정족수 의사결정 이력이 없습니다.'));
        return;
      }

      if (copyAllBtn) {
        copyAllBtn.disabled = false;
        copyAllBtn.onclick = async () => {
          const md = records.map(r => formatAdrMarkdown(r, r.conclusion, r.createdAt)).join('\n\n---\n\n');
          const ok = await copyText(md);
          statusText(copyAllBtn, ok ? '복사됨' : '복사 못 함');
          setTimeout(() => statusText(copyAllBtn, '전체 ADR 복사'), 1500);
        };
      }

      const items = [...records].reverse().map(rec => {
        const li = node('li', 'ledger-item');
        const details = node('details', 'ledger-details');
        const summary = node('summary', 'ledger-summary');
        const top = node('div', 'ledger-item-head');
        const stale = isRecordStale(rec, targetRoom, currentFingerprint);
        top.append(
          node('span', 'quorum-hash-pill', `#${rec.seq} · sha256:${String(rec.contentHash || '').slice(0, 12)}`),
          node('span', 'quorum-preset-pill', rec.type === 'human-decision' ? '사용자 의결' : (rec.preset || 'general')),
          node('span', 'quorum-status-pill ' + (rec.status === 'reached' ? 'is-reached' : rec.status === 'deadlock' ? 'is-deadlock' : 'is-conditional'), rec.statusLabel || rec.status),
        );
        if (rec.fastPath) top.append(node('span', 'quorum-fastpath-pill', 'Fast-Path'));
        if (stale) top.append(node('span', 'quorum-stale-chip', 'Stale'));
        if (rec.gitHead) top.append(node('span', 'quorum-git-chip', `HEAD ${rec.gitHead.slice(0, 7)}`));
        summary.append(top);
        if (rec.conclusion) summary.append(node('p', 'ledger-conclusion ledger-summary-preview', rec.conclusion));

        const body = node('div', 'ledger-body');
        if (rec.conclusion) body.append(node('p', 'ledger-conclusion', rec.conclusion));
        if ((rec.votes || []).length) {
          const vList = node('ul', 'ledger-votes');
          for (const v of rec.votes) {
            vList.append(node('li', '', `${people[v.agent]?.name || v.name || v.agent} [${v.modelId || v.agent} · ×${Number(v.weight ?? 1).toFixed(2)}]: ${voteLabels[v.vote] || v.vote} — ${v.summary || ''}`));
          }
          body.append(vList);
        }
        if (rec.actionItems?.length) {
          const actList = node('ol', 'quorum-actions-list');
          for (const a of rec.actionItems) actList.append(node('li', '', a));
          body.append(actList);
        }
        if (rec.humanDecision) {
          const hd = rec.humanDecision;
          const favNames = (hd.favoredAgents || []).map(id => people[id]?.name || id).join(', ');
          body.append(node('p', 'ledger-human', `의결: ${hitlLabels[hd.decision] || hd.decision}${favNames ? ` · 채택: ${favNames}` : ''}${hd.note ? ` — ${hd.note}` : ''}`));
        }
        const footMeta = node('div', 'ledger-hashes');
        footMeta.append(
          node('span', 'ledger-hash-full', `Hash: ${rec.contentHash || ''} · Prev: ${rec.prevHash || ''}`),
          button('quiet-button', 'ADR 복사', async e => {
            const btnEl = e.currentTarget;
            const ok = await copyText(formatAdrMarkdown(rec, rec.conclusion, rec.createdAt));
            statusText(btnEl, ok ? '복사됨' : '복사 못 함');
            setTimeout(() => statusText(btnEl, 'ADR 복사'), 1500);
          }),
        );
        body.append(footMeta);
        details.append(summary, body);
        li.append(details);
        return li;
      });
      listEl.replaceChildren(...items);
    } catch (err) {
      statusEl.className = 'tag is-tampered';
      statusText(statusEl, err.message || '의사결정 원장을 불러오지 못했습니다.');
    }
  }

  async function openReputationDialog() {
    const dialog = $('reputation-dialog');
    if (!dialog) return;
    if (!dialog.open) {
      dialog.showModal();
      dialog.focus({ preventScroll: true });
    }
    const telemetryEl = $('reputation-telemetry');
    const listEl = $('reputation-list');
    const resetAllBtn = $('reputation-reset-all');
    const statusEl = $('reputation-status');
    statusText(statusEl, '모델 평판 데이터를 불러오는 중입니다…');
    telemetryEl.replaceChildren();
    listEl.replaceChildren();

    async function load() {
      try {
        const data = await api('/api/reputation');
        const models = Array.isArray(data?.models) ? data.models : [];
        const t = data?.telemetry || {};
        onReputationUpdated?.(models);

        const cards = [
          ['누적 판정', `${t.totalDecisions ?? 0}건`],
          ['Fast-Path 절감률', `${t.fastPathRate ?? 0}% (${t.fastPathCount ?? 0}건)`],
          ['정족수 도달 / 교착', `${t.reachedCount ?? 0} / ${t.deadlockCount ?? 0}`],
          ['사용자 최종 의결', `${t.humanOverrides ?? 0}건`],
        ].map(([label, val]) => {
          const card = node('div', 'telemetry-stat');
          card.append(node('span', 'telemetry-label', label), node('strong', 'telemetry-value', val));
          return card;
        });
        telemetryEl.replaceChildren(...cards);

        if (resetAllBtn) {
          resetAllBtn.disabled = !models.length;
          resetAllBtn.onclick = async () => {
            if (!window.confirm('모든 모델의 평판 점수를 초기 상태(×1.00)로 되돌릴까요?')) return;
            resetAllBtn.disabled = true;
            try {
              await api('/api/reputation/reset', {});
              await load();
              statusText(statusEl, '전체 모델 평판을 초기화했습니다.');
            } catch (err) {
              resetAllBtn.disabled = false;
              statusText(statusEl, err.message);
            }
          };
        }

        if (!models.length) {
          listEl.append(node('li', 'field-hint', '아직 기록된 모델 평판 이력이 없습니다. 합의나 자동 검증을 실행하면 model.id 단위로 축적됩니다.'));
          statusText(statusEl, '');
          return;
        }

        statusText(statusEl, `관측된 모델 ${models.length}개 (기준 가중치 ×0.50 ~ ×2.00)`);
        listEl.replaceChildren(...models.map(m => {
          const li = node('li', 'reputation-item');
          const head = node('div', 'reputation-item-head');
          head.append(
            node('strong', 'reputation-model-id', m.modelId),
            node('span', 'quorum-weight-chip', `×${Number(m.weight ?? 1).toFixed(2)} (점수 ${m.score ?? 0})`),
          );
          const resetBtn = button('quiet-button', '초기화', async () => {
            resetBtn.disabled = true;
            try {
              await api('/api/reputation/reset', { modelId: m.modelId });
              await load();
            } catch (err) {
              resetBtn.disabled = false;
              statusText(statusEl, err.message);
            }
          });
          head.append(resetBtn);
          li.append(head);

          const ev = m.events || {};
          const domainText = Object.entries(m.domains || {})
            .map(([k, v]) => `${k}:${v}`)
            .join(' · ');
          li.append(node('div', 'reputation-meta',
            `검증 통과 ${ev.verifyPass || 0} · 실패 ${ev.verifyFail || 0} · 에스컬레이션 ${ev.escalationFix || 0} · 반박 채택 ${ev.critiqueAdopted || 0} · 사용자 채택 ${ev.humanAdopted || 0} · 기각 ${ev.humanRejected || 0} · 롤백 ${ev.rollback || 0}` +
            (domainText ? ` | 영역별(${domainText})` : ''),
          ));
          return li;
        }));
      } catch (err) {
        statusText(statusEl, err.message || '모델 평판을 불러오지 못했습니다.');
      }
    }

    await load();
  }

  return {
    renderVerdictCard,
    openDecisionLedger,
    openReputationDialog,
    formatAdrMarkdown,
  };
}
