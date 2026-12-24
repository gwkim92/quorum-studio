import { permissionNames } from './ui-format.js';

export function connectRecovery({ $, node, openModal, api, selectRoom, afterSave, label, canOpen }) {
  const recovery = $('project-recovery');
  const resume = $('pr-resume');
  const set = (id, text) => { $(id).textContent = text; };
  let viewing, submitting = false, version = 0;
  const reasons = { dependency: '앞 작업을 기다림', external: '외부 조건 확인', project: '프로젝트 점검 필요', conflict: '작업 사본 충돌',
    tool: '도구 실행 실패', permission: '권한 필요', other: '확인 필요' };

  function showSteps(preview) {
    const info = $('pr-summary');
    const list = $('pr-steps');
    const permissions = [preview.fullAccess && 'fullAccess', preview.allowTestShell && 'testShell', preview.computerUse && 'computerUse'].filter(Boolean).map(id => permissionNames[id]);
    info.replaceChildren(node('strong', '', viewing.room.name + ' · ' + preview.goal),
      node('p', 'field-hint', preview.workspace + ' · 기준 v' + preview.revision),
      node('p', '', '끝낸 작업은 그대로 둡니다. 남은 작업은 앞 작업이 끝나는 대로 시작합니다. 에이전트를 바꾼 작업은 새 CLI 세션으로 시작합니다.'));
    if (permissions.length) info.append(node('p', 'pb-alert', '세션 권한 · ' + permissions.join(', ')));
    if (preview.verifyCommand) info.append(node('p', 'field-hint', '테스트 · ' + preview.verifyCommand));
    if (preview.outputs.length) info.append(node('p', 'field-hint', '필수 결과물 · ' + preview.outputs.join(', ')));
    if (preview.steps.some(s => s.stale)) info.append(node('p', 'pb-alert', '이전 기준으로 진행한 작업이 있습니다. 지금 기준에 맞는지 확인하세요.'));
    const team = preview.team.map(a => a.name + ' · ' + (a.reason || (a.connected ? '연결됨' : '연결 미확인')));
    info.append(node('p', 'field-hint', team.join(' / ')));
    const choices = [];
    const owners = new Map(preview.steps.map(step => [step.id, step.agent]));
    const checks = [];
    list.replaceChildren();
    for (const [i, step] of preview.steps.entries()) {
      const box = node('section', 'pb-card');
      const owner = preview.team.find(a => a.id === step.agent)?.name || step.agent;
      const role = step.gate ? '테스트' : step.phase === 'verify' ? '검토' : '작업';
      box.append(node('strong', '', (i + 1) + '. ' + step.title),
        node('p', 'field-hint', [role, label(step.status), !step.gate && owner, step.model, step.stale && '이전 기준 v' + step.revision].filter(Boolean).join(' · ')));
      if (step.waiting.length) box.append(node('p', 'field-hint', '앞 작업을 기다림 · ' + step.waiting.join(', ')));
      else if (step.reason) box.append(node('p', 'pb-alert', reasons[step.reason] || '확인 필요'));
      if (!step.fixed) {
        if (step.instruction && step.instruction !== step.title) {
          const details = node('details', 'pb-steps');
          details.append(node('summary', '', '원래 지시 보기'), node('p', '', step.instruction));
          box.append(details);
        }
        const row = node('div', 'pb-tools');
        const select = node('select');
        select.setAttribute('aria-label', step.title + ' 맡을 에이전트');
        for (const a of preview.team.filter(person => !person.reason)) {
          const option = node('option', '', [a.name, a.model, !a.connected && '연결 미확인'].filter(Boolean).join(' · '));
          option.value = a.id;
          option.selected = step.suggested === a.id;
          select.append(option);
        }
        const fresh = node('input');
        fresh.type = 'checkbox';
        const freshLabel = node('label');
        freshLabel.append(fresh, ' 새 세션');
        const hint = node('p', 'field-hint');
        if (step.phase === 'verify' && step.requires.length) {
          const warning = node('p', 'pb-alert');
          checks.push(() => {
            const same = step.requires.some(id => owners.get(id) === select.value);
            warning.textContent = same ? '작업한 에이전트가 검토도 맡습니다. 따로 확인받으려면 다른 에이전트를 고르세요.' : '';
          });
          box.append(warning);
        }
        select.onchange = () => {
          owners.set(step.id, select.value);
          for (const update of checks) update();
          const member = preview.team.find(a => a.id === select.value);
          const transfer = member?.id !== step.agent;
          const changed = Boolean(step.model && member?.model && step.model !== member.model);
          fresh.checked = transfer || changed;
          fresh.disabled = transfer;
          hint.textContent = [member?.id === step.suggested && step.basis !== '선행 작업과 분리 검증' && step.basis, changed && '모델이 바뀜'].filter(Boolean).join(' · ');
        };
        select.onchange();
        row.append(select, freshLabel);
        box.append(row, hint);
        choices.push(() => ({ id: step.id, agent: select.value, fresh: fresh.checked }));
      }
      list.append(box);
    }
    const unavailable = choices.some(read => !read().agent);
    set('pr-error', unavailable ? '배정할 수 있는 에이전트가 없습니다. 세션 참여 설정과 연결 상태를 확인하세요.' : '');
    resume.disabled = unavailable;
    viewing.submit = () => ({ key: preview.key, assignments: choices.map(read => read()) });
  }

  async function review(room, plan, refresh = false) {
    if (submitting || !canOpen()) return;
    const ticket = ++version;
    viewing = { room, plan };
    resume.disabled = true;
    set('pr-summary', '남은 작업과 에이전트를 확인하는 중…');
    set('pr-steps', '');
    set('pr-error', '');
    openModal(recovery);
    try {
      const preview = await api('/api/projects/recovery', { roomId: room.id, workflowId: plan.id, refresh });
      if (ticket === version && recovery.open) showSteps(preview);
    } catch (error) {
      if (ticket === version) { set('pr-summary', room.name + ' · ' + plan.title); set('pr-error', error.message); }
    }
  }
  $('pr-reload').onclick = () => review(viewing.room, viewing.plan, true);
  recovery.addEventListener('close', () => { version++; });
  resume.onclick = async () => {
    if (submitting || !viewing.submit) return;
    const { room, plan, submit } = viewing;
    const ticket = ++version;
    submitting = resume.disabled = $('pr-reload').disabled = true;
    try {
      await api('/api/projects/resume', { roomId: room.id, workflowId: plan.id, ...submit() });
      if (ticket !== version) return;
      recovery.close();
      afterSave();
      selectRoom(room.id);
    } catch (error) {
      if (ticket === version) set('pr-error', error.message + ' 다시 확인한 뒤 이어서 진행하세요.');
    } finally { submitting = $('pr-reload').disabled = false; }
  };
  return review;
}

// The button is a summary only. Grants, checks and resume eligibility come
// from the authenticated host, never from chat text or stored UI preferences.
const accessLabels = { host: 'Mac에서 직접 실행', workspace: '프로젝트 안에서 실행', readOnly: '읽기 전용', unavailable: '사용 불가' };
const checkLabels = { pass: '통과', missing: '누락', warning: '주의', unknown: '미확인' };
const products = { codex: 'Codex', claude: 'Claude Code', anti: 'Antigravity' };
export function preflightSummary(info) {
  const issues = info.checks.filter(check => check.status !== 'pass');
  const required = issues.filter(check => check.required);
  const flags = [info.alwaysHost && 'Mac에서 직접 실행 항상 허용', info.watching && '자동 재개 대기',
    required.length ? '필수 ' + required.length + '건 확인' : issues.length && '확인 ' + issues.length + '건'];
  return {
    text: ['실행 환경', ...flags].filter(Boolean).join(' · '),
    warning: required.length > 0,
    detail: info.agents.map(agent => (products[agent.id] || agent.id) + ' · ' + (accessLabels[agent.access] || '미확인')).join('\n'),
  };
}

function scope(room) {
  if (!room?.id || !room.workspace || room.demo || room.nativePreflightAvailable === false) return '';
  const steps = Object.entries(room.run?.progress || {}).map(([agent, step]) => [agent, step?.taskId]);
  return JSON.stringify([room.id, room.workspace, room.run?.id, room.run?.status, room.run?.mode,
    room.nativeEditable, room.enabledAgents, room.fullAccess, room.allowTestShell, room.computerUse, room.webSearch, steps]);
}

export function connectPreflight({ $, node, button, api, route, openModal, getRoom, busy, accepted, enabled, onGrant, onSettings }) {
  const trigger = $('open-preflight');
  const dialog = $('preflight-dialog');
  const results = $('preflight-results');
  const state = $('preflight-state');
  const error = $('preflight-error');
  const refresh = $('preflight-refresh');
  let current = '', sequence = 0, loading = false, selectedTask = '', timer, alwaysHost = false;
  const key = () => enabled ? scope(getRoom()) : '';
  function available() { return Boolean(key()); }

  function show(info, room, ticket) {
    const summary = preflightSummary(info);
    trigger.textContent = summary.text;
    trigger.classList.toggle('needs-check', summary.warning);
    trigger.title = summary.detail;
    if (alwaysHost !== Boolean(info.alwaysHost)) {
      alwaysHost = Boolean(info.alwaysHost);
      onGrant?.();
    }
    state.textContent = info.watching ? '조건이 충족되면 남은 작업을 자동으로 재개합니다.' : '';
    if (!dialog.open) return;

    const section = (title, css = '') => {
      const el = node('section', css);
      el.append(node('h3', '', title));
      results.append(el);
      return el;
    };
    const line = (box, name, status, detail, flag) => {
      const item = node('div', 'preflight-line');
      item.append(node('strong', '', name), node('span', flag ? 'preflight-alert' : '', status));
      if (detail) item.append(node('p', 'field-hint', detail));
      box.append(item);
    };
    const action = (label, run, primary = false) => {
      const btn = button(primary ? 'primary' : 'secondary', label, () => {
        if (ticket === sequence && current === key() && !busy() && !loading && dialog.open) return run();
      });
      btn.disabled = busy();
      return btn;
    };
    const watching = info.watching === true;
    const settings = { confirmRoom: room.id, workspace: room.workspace };
    const eligible = info.runId && !info.alwaysHost && !watching ? (room.tasks || []).filter(t =>
      t.canRetryHost === true && (!selectedTask || t.id === selectedTask)) : [];
    for (const retry of eligible) {
      const prompt = section('이 작업만 Mac에서 직접 실행', 'preflight-prompt');
      const body = node('details', 'preflight-grant');
      body.open = Boolean(selectedTask);
      const provider = (products[retry.agent] || retry.agent) + ' · ' + retry.title;
      const scope = retry.agent === 'anti' ? 'Antigravity가 명령 도구로' : '이 에이전트가';
      body.append(node('summary', '', provider),
        node('p', '', '이번 한 번만 ' + scope + ' 샌드박스 밖에서 명령을 실행합니다. Unity·Blender·시뮬레이터 외에도 이 Mac의 파일, 네트워크, 셸에 전체 접근할 수 있습니다. 세션 설정은 바뀌지 않으며, macOS가 따로 승인을 요청할 수 있습니다.'),
        action('한 번 허용하고 이어서 진행', () => update({
          taskId: retry.id, runId: info.runId, workspace: info.workspace, nativeConfirmHost: room.id,
        }, true), true));
      prompt.append(body);
    }
    if (watching || info.canWatch || (info.watchReason && room.run?.status === 'blocked')) {
      const watch = section('남은 작업 자동 재개');
      const until = Date.parse(info.watchUntil);
      if (watching && Number.isFinite(until)) watch.append(node('p', '', new Date(until).toLocaleString() + '까지 대기합니다.'));
      if (info.watchReason) watch.append(node('p', 'field-hint', info.watchReason));
      if (watching || info.canWatch) {
        watch.append(node('p', '', 'Quorum이 켜져 있는 동안 최대 1시간까지 프로젝트 조건을 점검합니다. 조건이 충족되면 끝낸 작업은 그대로 두고 남은 작업을 한 번 재개합니다.'),
          action(watching ? '자동 재개 취소' : '조건 충족 시 한 번 재개', () => update({ runId: info.runId, watch: !watching })));
      }
    }
    const agents = section(['running', 'stopping'].includes(room.run?.status) ? '에이전트별 실행 권한' : '자동 작업에서 에이전트별 권한');
    for (const agent of info.agents) {
      const access = accessLabels[agent.access] || '미확인';
      const shell = agent.testShell && agent.access === 'workspace' ? ' · ' + permissionNames.testShell + ' 허용' : '';
      line(agents, products[agent.id] || agent.id, access + shell, agent.detail, agent.access === 'unavailable');
      if (['pending', 'approved', 'rejected'].includes(agent.projectSettings)) {
        agents.append(action('프로젝트의 Claude 설정 보기', () => { dialog.close(); onSettings(); }));
      }
    }
    if (!info.agents.length) agents.append(node('p', 'field-hint', '쓸 수 있는 에이전트가 없습니다.'));
    if (info.mcp) line(agents, 'MCP 서버', info.mcp.connected ? '연결' : '연결 안 함', info.mcp.detail);
    if (info.canSetHost || info.alwaysHost) {
      const grant = section(info.alwaysHost ? 'Mac에서 직접 실행 · 이 세션에서 항상 허용 중' : 'Mac에서 직접 실행');
      const risk = node('p', '', '현재 폴더와 이 세션에서 해제할 때까지 직접 지시, 자동 작업, 재시도에 적용합니다. Codex와 Claude Code는 샌드박스 밖에서 실행됩니다. 두 에이전트와 Antigravity의 명령 도구가 이 Mac의 파일, 네트워크, 셸에 전체 접근할 수 있습니다. 작업 사본·공유·원격·예약 실행과 다른 세션의 요청에는 적용하지 않습니다. GitHub 권한은 그대로입니다.');
      if (watching) grant.append(node('p', 'preflight-alert', '이 권한을 변경하면 자동 재개 대기가 취소됩니다.'));
      if (info.alwaysHost) {
        grant.append(risk);
        if (info.canSetHost) grant.append(action('항상 허용 해제', () => update({ ...settings, alwaysHost: false })));
        else grant.append(node('p', 'field-hint', '진행 중인 작업이 끝나면 권한을 변경할 수 있습니다.'));
      } else {
        const details = node('details', 'preflight-grant');
        details.append(node('summary', '', '이 세션에서 항상 허용'), risk,
          action('항상 허용 확정', () => update({ ...settings, alwaysHost: true })));
        grant.append(details);
      }
    }
    const checks = section('프로젝트 점검');
    if (!info.checks.length) checks.append(node('p', 'field-hint', '등록된 점검 항목이 없습니다.'));
    for (const check of info.checks) {
      const status = (check.required ? '필수 · ' : '') + (checkLabels[check.status] || '미확인');
      line(checks, check.label, status, check.detail, check.status !== 'pass');
    }
  }

  // Discard out-of-order replies, including a switch away and back to the same room.
  async function update(body, retry = false) {
    if (!available()) return;
    const room = getRoom();
    const ticket = ++sequence;
    clearTimeout(timer);
    current = key();
    loading = refresh.disabled = true;
    results.replaceChildren();
    error.textContent = '';
    state.textContent = body ? '요청 처리 중…' : '점검 중…';
    const same = () => ticket === sequence && current === key();
    const path = route(room.id) + '/preflight';
    try {
      if (body) {
        const result = await api(retry ? route(room.id) + '/retry-task' : path, body);
        if (!same()) return;
        if (retry) {
          dialog.close();
          accepted(room.id, result.runId);
          return;
        }
      }
      const info = await api(path);
      if (!same()) return;
      // Imported histories can have an archived run id but no local run.
      if (info.workspace !== room.workspace || (info.runId && info.runId !== room.run?.id)) {
        throw Error('실행 또는 프로젝트가 변경됐습니다. 다시 점검하세요.');
      }
      if (info.watching && Date.parse(info.watchUntil) > Date.now()) {
        timer = setTimeout(() => { if (same()) update(); }, Date.parse(info.watchUntil) - Date.now() + 1000);
      }
      show(info, room, ticket);
    } catch (err) {
      if (!same()) return;
      trigger.textContent = '실행 환경 · 확인 필요';
      trigger.classList.add('needs-check');
      trigger.title = err.message;
      state.textContent = '';
      error.textContent = err.message;
    } finally {
      if (ticket === sequence) loading = refresh.disabled = false;
    }
  }
  function sync() {
    const next = key();
    if (current === next) return;
    clearTimeout(timer);
    sequence++;
    selectedTask = '';
    if (dialog.open) dialog.close();
    current = next;
    alwaysHost = false;
    trigger.hidden = !next;
    trigger.classList.remove('needs-check');
    trigger.title = '';
    trigger.textContent = '실행 환경';
    if (next) return update();
  }
  function open(taskId = '') {
    if (!available()) return;
    const room = getRoom();
    selectedTask = taskId;
    $('preflight-workspace').textContent = room.name + ' · ' + room.workspace;
    openModal(dialog);
    if (!loading) return update();
  }
  trigger.onclick = () => open();
  refresh.onclick = () => update();
  return { sync, open, available, refresh: () => update(), alwaysHost: () => alwaysHost && current === key() };
}
