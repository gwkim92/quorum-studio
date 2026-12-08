// 턴의 구조화 상태 보고(판단 결정·작업 결과·방 상태 보드)를 텍스트 태그 파싱(HABLYU_*) 대신
// 안전한 MCP 도구 호출로 수집하는 서비스입니다. (t3code OrchestratorMcpService 패턴)
import { randomBytes } from 'node:crypto';
import { fileURLToPath } from 'node:url';
import { readJsonBody, replyJson } from './mcp-http.js';
import { normalizeBrief } from './room-brief.js';

export const protocolServer = 'quorum';
export const protocolTools = Object.freeze([
  'quorum_submit_decision',
  'quorum_report_result',
  'quorum_update_brief',
  'quorum_save_memory',
]);
export const protocolClaudeTool = name => `mcp__${protocolServer}__${name}`;

const scriptPath = fileURLToPath(new URL('./quorum-mcp.js', import.meta.url));
const protoError = (status, message) => Object.assign(Error(message), { status });
const validMemoryCategories = new Set(['decision', 'fact', 'constraint', 'preference', 'status']);
const secretMemoryPattern = /\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9_]{10,}\b|\bsk-[A-Za-z0-9_-]{12,}\b|\bAKIA[0-9A-Z]{16}\b|BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY/u;

export function createTurnProtocolService({ endpoint }) {
  const sessions = new Map();

  function open({ tools = [], validateDecision, onAction, onSaveMemory } = {}) {
    const allowed = [...new Set(tools.filter(name => protocolTools.includes(name)))];
    const token = randomBytes(32).toString('base64url');
    const state = { decision: null, result: null, brief: null, memories: [] };
    const session = {
      token,
      tools: new Set(allowed),
      validateDecision: typeof validateDecision === 'function' ? validateDecision : null,
      onAction: typeof onAction === 'function' ? onAction : null,
      onSaveMemory: typeof onSaveMemory === 'function' ? onSaveMemory : null,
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
        session.state.result = { status, visible };
        const brief = normalizeBrief(args.brief);
        if (brief) session.state.brief = brief;
        session.onAction?.({ tool, detail: status });
        return replyJson(res, 200, { ok: true, text: `작업 결과(${status})가 등록되었습니다.` });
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
