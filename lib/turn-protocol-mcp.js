// 턴의 구조화 상태 보고(판단 결정·작업 결과·방 상태 보드)를 텍스트 태그 파싱(HABLYU_*) 대신
// 안전한 MCP 도구 호출로 수집하는 서비스입니다. (t3code OrchestratorMcpService 패턴)
import { randomBytes } from 'node:crypto';
import { fileURLToPath } from 'node:url';
import { readJsonBody, replyJson } from './mcp-http.js';
import { normalizeBrief } from './room-brief.js';
import { verificationFields, normalizeReason, permissionCapabilities, resultReasonConflict } from './collab-protocol.js';

export const protocolServer = 'quorum';
export const protocolTools = Object.freeze([
  'quorum_submit_decision',
  'quorum_report_result',
  'quorum_update_brief',
  'quorum_save_memory',
  'quorum_session_mail',
  'quorum_request_permission',
]);
// 한 턴에서 띄울 수 있는 권한 요청 카드 수입니다. 같은 요청을 되풀이해 사용자를 귀찮게 하지 않게 막습니다.
export const permissionRequestLimit = 3;
export const protocolClaudeTool = name => `mcp__${protocolServer}__${name}`;

const scriptPath = fileURLToPath(new URL('./quorum-mcp.js', import.meta.url));
const protoError = (status, message) => Object.assign(Error(message), { status });
const validMemoryCategories = new Set(['decision', 'fact', 'constraint', 'preference', 'status']);
const secretMemoryPattern = /\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9_]{10,}\b|\bsk-[A-Za-z0-9_-]{12,}\b|\bAKIA[0-9A-Z]{16}\b|BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY/u;

export function createTurnProtocolService({ endpoint }) {
  const sessions = new Map();

  function open({ tools = [], validateDecision, onAction, onMail, onSaveMemory, onRequestPermission } = {}) {
    const requestable = typeof onRequestPermission === 'function';
    // 권한 요청은 서버가 승인 카드를 띄울 수 있는 턴에서만 엽니다.
    const allowed = [...new Set(tools.filter(name => protocolTools.includes(name) && (name !== 'quorum_session_mail' || typeof onMail === 'function') && (name !== 'quorum_request_permission' || requestable)))];
    const token = randomBytes(32).toString('base64url');
    const state = { decision: null, result: null, brief: null, memories: [], permissions: [] };
    const session = {
      token,
      tools: new Set(allowed), onMail,
      validateDecision: typeof validateDecision === 'function' ? validateDecision : null,
      onAction: typeof onAction === 'function' ? onAction : null,
      onSaveMemory: typeof onSaveMemory === 'function' ? onSaveMemory : null,
      onRequestPermission: requestable ? onRequestPermission : null,
      pendingPermission: false,
      state,
    };
    sessions.set(token, session);
    return {
      token,
      tools: allowed,
      mcp: {
        command: process.execPath,
        args: [scriptPath],
        script: scriptPath,
        env: {
          QUORUM_PROTOCOL_URL: endpoint(),
          QUORUM_PROTOCOL_TOKEN: token,
          QUORUM_PROTOCOL_TOOLS: allowed.join(','),
        },
      },
      snapshot() {
        return {
          decision: state.decision,
          result: state.result,
          brief: state.brief,
          permissions: state.permissions.map(item => ({ ...item })),
        };
      },
      hasReport() {
        return Boolean(state.decision || state.result || state.brief);
      },
      fallbackText() {
        return state.decision?.message || state.result?.visible || '';
      },
      async close() {
        if (sessions.get(token) !== session) return;
        sessions.delete(token);
      },
    };
  }

  async function handle(req, res) {
    try {
      if (req.headers.origin || req.headers['sec-fetch-site']) {
        throw protoError(403, '이 주소는 Quorum 도구만 사용할 수 있습니다.');
      }
      if (req.method !== 'POST') {
        throw protoError(405, '지원하지 않는 요청입니다.');
      }
      const token = /^Bearer ([\w-]{20,100})$/u.exec(req.headers.authorization || '')?.[1];
      const session = token && sessions.get(token);
      if (!session) throw protoError(401, '프로토콜 보고 권한이 없거나 만료되었습니다.');

      const raw = await readJsonBody(req, 64000, protoError);
      const tool = typeof raw?.tool === 'string' ? raw.tool : '';
      if (!session.tools.has(tool)) {
        throw protoError(403, '현재 턴에서 허용되지 않은 프로토콜 도구입니다.');
      }
      const args = raw?.args && typeof raw.args === 'object' && !Array.isArray(raw.args) ? raw.args : {};

      if (tool === 'quorum_session_mail') {
        const text = await session.onMail(args);
        session.onAction?.({tool, detail: '세션 메시지 · ' + String(args.action).slice(0,12)});
        return replyJson(res, 200, {ok:true, text});
      }

      if (tool === 'quorum_submit_decision') {
        let decision = args;
        if (session.validateDecision) {
          const checked = session.validateDecision(args);
          if (!checked?.ok) {
            const detail = checked?.detail || checked?.reason || '유효하지 않은 판단 형식';
            throw protoError(400, `판단 결정이 규칙에 맞지 않습니다(${detail}). 허용된 action과 필드를 확인해 다시 제출하세요.`);
          }
          decision = checked.decision;
        }
        session.state.decision = decision;
        const brief = normalizeBrief(args.brief);
        if (brief) session.state.brief = brief;
        session.onAction?.({ tool, detail: String(decision?.action || 'decision').slice(0, 80) });
        return replyJson(res, 200, { ok: true, text: `판단(${decision?.action || 'ok'})이 등록되었습니다.` });
      }

      if (tool === 'quorum_report_result') {
        const status = args.status;
        if (status !== 'done' && status !== 'blocked') {
          throw protoError(400, 'status는 "done" 또는 "blocked"여야 합니다.');
        }
        const visible = typeof args.message === 'string' ? args.message.trim() : '';
        if (resultReasonConflict(status, args.reason)) {
          // 다른 채널의 완료 보고로 충돌을 덮지 않습니다. 이 도구로 정정할 수 있습니다.
          session.state.result = { status: 'unverified', visible, conflict: true };
          throw protoError(400, 'status가 "done"이면 reason은 "none"이어야 합니다. 차단된 작업은 "blocked"로 보고하세요.');
        }
        session.state.result = { status, visible, reason: normalizeReason(status, args.reason), ...verificationFields(args) };
        const brief = normalizeBrief(args.brief);
        if (brief) session.state.brief = brief;
        session.onAction?.({ tool, detail: status });
        return replyJson(res, 200, { ok: true, text: `작업 결과(${status})가 등록되었습니다.` });
      }

      if (tool === 'quorum_request_permission') {
        const capability = args.capability;
        if (!permissionCapabilities.includes(capability)) {
          throw protoError(400, `capability는 ${permissionCapabilities.join(', ')} 중 하나여야 합니다.`);
        }
        const why = typeof args.why === 'string' ? args.why.replace(/\s+/gu, ' ').trim() : '';
        if (why.length < 2 || why.length > 300) throw protoError(400, 'why에는 필요한 이유를 2자 이상 300자 이하 한 문장으로 적으세요.');
        if (session.pendingPermission) throw protoError(409, '앞서 보낸 권한 요청에 대한 답을 기다리는 중입니다.');
        if (session.state.permissions.length >= permissionRequestLimit) {
          throw protoError(429, '이 턴에서 보낼 수 있는 권한 요청을 모두 썼습니다. 지금까지 한 일을 보고하고 턴을 마치세요.');
        }
        session.pendingPermission = true;
        let outcome;
        try {
          outcome = await session.onRequestPermission({ capability, why });
        } finally {
          session.pendingPermission = false;
        }
        session.state.permissions.push({ capability, decision: outcome?.decision || 'denied' });
        return replyJson(res, 200, { ok: true, decision: outcome?.decision || 'denied', text: outcome?.text || '사용자가 허용하지 않았습니다.' });
      }

      if (tool === 'quorum_update_brief') {
        const brief = normalizeBrief(args);
        if (!brief) {
          throw protoError(400, '업데이트할 상태 보드 항목(goal, done, next, blocked 중 하나 이상)을 입력하세요.');
        }
        session.state.brief = brief;
        session.onAction?.({ tool, detail: brief.goal || '상태 보드 갱신' });
        return replyJson(res, 200, { ok: true, text: '방 상태 보드가 업데이트되었습니다.' });
      }

      if (tool === 'quorum_save_memory') {
        const rawNote = typeof args.note === 'string' ? args.note.replace(/\s+/gu, ' ').trim() : '';
        if (rawNote.length < 2 || rawNote.length > 280) {
          throw protoError(400, '공유할 메모리 내용은 2자 이상 280자 이하로 입력하세요.');
        }
        if (secretMemoryPattern.test(rawNote)) {
          throw protoError(400, '보안상 토큰이나 비밀키가 포함된 내용은 저장할 수 없습니다.');
        }
        const category = validMemoryCategories.has(args.category) ? args.category : 'fact';
        session.state.memories.push({ note: rawNote, category });
        await session.onSaveMemory?.({ note: rawNote, category });
        session.onAction?.({ tool, detail: rawNote.slice(0, 80) });
        return replyJson(res, 200, { ok: true, text: '공용 세션 메모리에 저장했습니다(안티·클로·코덱 공유).' });
      }

      throw protoError(400, '알 수 없는 프로토콜 도구입니다.');
    } catch (error) {
      replyJson(res, error.status || 400, { ok: false, error: error.message || '요청을 처리하지 못했습니다.' });
    }
  }

  return { open, handle };
}
