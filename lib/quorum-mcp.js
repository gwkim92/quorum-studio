#!/usr/bin/env node
// Quorum MCP stdio 서버(이름 quorum). 에이전트 CLI가 띄우며, Codex 격리 안에서 돌 수도 있습니다.
// 이 프로세스는 브라우저를 띄우지 않고, 턴마다 받은 일회용 토큰으로 Quorum 서버의 /api/capture에 요청만 전달합니다.
// 다른 파일을 불러오지 않습니다(격리 안에서 읽기 권한이 이 파일 하나만 있어도 돌게 합니다).
import { createInterface } from 'node:readline';

const endpoint = process.env.QUORUM_CAPTURE_URL || '';
const token = process.env.QUORUM_CAPTURE_TOKEN || '';
const computerEndpoint = process.env.QUORUM_COMPUTER_URL || '';
const computerToken = process.env.QUORUM_COMPUTER_TOKEN || '';
const browserEndpoint = process.env.QUORUM_BROWSER_URL || '';
const browserToken = process.env.QUORUM_BROWSER_TOKEN || '';
const shellEndpoint = process.env.QUORUM_SHELL_URL || '';
const shellToken = process.env.QUORUM_SHELL_TOKEN || '';
const daemonEndpoint = process.env.QUORUM_DAEMON_URL || '';
const daemonToken = process.env.QUORUM_DAEMON_TOKEN || '';
const protocolEndpoint = process.env.QUORUM_PROTOCOL_URL || '';
const protocolToken = process.env.QUORUM_PROTOCOL_TOKEN || '';
const protocolAllowed = new Set(String(process.env.QUORUM_PROTOCOL_TOOLS || '').split(',').map(s => s.trim()).filter(Boolean));
const versions = ['2025-06-18', '2025-03-26', '2024-11-05'];
const tool = {
  name: 'quorum_screenshot',
  title: '로컬 웹 화면 캡처',
  description: '로컬 웹 페이지(localhost, 127.0.0.1, [::1])를 headless Chrome으로 찍어 PNG 이미지와 저장 경로를 돌려줍니다. '
    + 'Quorum 앱 자신의 화면은 찍지 않으며, 페이지 안에서 로컬 밖으로 나가는 요청은 막힙니다. 클릭·입력·스크립트 실행은 하지 않습니다. 한 턴에 20장까지 찍을 수 있습니다.',
  inputSchema: {
    type: 'object', additionalProperties: false, required: ['url'],
    properties: {
      url: { type: 'string', description: '찍을 주소. 예: http://127.0.0.1:5173/' },
      width: { type: 'integer', minimum: 320, maximum: 2560, default: 1280, description: '화면 너비(px)' },
      height: { type: 'integer', minimum: 320, maximum: 2000, default: 800, description: '화면 높이(px)' },
      fullPage: { type: 'boolean', default: false, description: '페이지 전체 길이를 찍을지 여부' },
      waitMs: { type: 'integer', minimum: 0, maximum: 10000, default: 500, description: '페이지를 연 뒤 기다릴 시간(ms)' },
    },
  },
  annotations: { readOnlyHint: true, openWorldHint: false },
};

const computerToolDefs = [
  {
    name: 'quorum_computer_screen',
    title: 'Mac 화면 캡처',
    description: '현재 Mac 전체 화면을 찍어 리사이즈된 PNG 이미지와 크기를 돌려줍니다. 다른 조작 도구를 쓰기 전에 먼저 화면 좌표를 확인할 때 사용하세요.',
    inputSchema: { type: 'object', additionalProperties: false, properties: {} },
    annotations: { readOnlyHint: true, openWorldHint: true },
  },
  {
    name: 'quorum_computer_click',
    title: '마우스 클릭·이동',
    description: 'quorum_computer_screen 이미지 좌표(x, y)를 클릭하거나 마우스를 이동합니다.',
    inputSchema: {
      type: 'object', additionalProperties: false, required: ['x', 'y'],
      properties: {
        x: { type: 'number', description: '화면 이미지 x 좌표(px)' },
        y: { type: 'number', description: '화면 이미지 y 좌표(px)' },
        button: { type: 'string', enum: ['left', 'right', 'middle'], default: 'left' },
        clicks: { type: 'integer', minimum: 1, maximum: 3, default: 1 },
        modifiers: { type: 'array', items: { type: 'string' }, description: 'command, shift, option, control 등' },
        moveOnly: { type: 'boolean', default: false, description: 'true면 클릭 없이 이동만 합니다' },
        capture: { type: 'boolean', default: true, description: '동작 뒤 화면을 다시 찍어 돌려줄지 여부' },
      },
    },
  },
  {
    name: 'quorum_computer_drag',
    title: '마우스 드래그',
    description: '시작 좌표(fromX, fromY)에서 끝 좌표(toX, toY)까지 마우스로 끌어 이동합니다.',
    inputSchema: {
      type: 'object', additionalProperties: false, required: ['fromX', 'fromY', 'toX', 'toY'],
      properties: {
        fromX: { type: 'number' }, fromY: { type: 'number' },
        toX: { type: 'number' }, toY: { type: 'number' },
        steps: { type: 'integer', minimum: 4, maximum: 40, default: 12 },
        durationMs: { type: 'integer', minimum: 60, maximum: 3000, default: 240 },
        capture: { type: 'boolean', default: true },
      },
    },
  },
  {
    name: 'quorum_computer_type',
    title: '텍스트 입력',
    description: '현재 초점이 있는 입력창에 한국어·영문 텍스트를 입력합니다. submit이 true면 입력 뒤 Enter를 누릅니다.',
    inputSchema: {
      type: 'object', additionalProperties: false, required: ['text'],
      properties: {
        text: { type: 'string', description: '입력할 문자열(최대 4000자)' },
        submit: { type: 'boolean', default: false, description: '입력 후 Return/Enter 입력 여부' },
        capture: { type: 'boolean', default: true },
      },
    },
  },
  {
    name: 'quorum_computer_key',
    title: '단축키·특수 키',
    description: 'Return, Escape, Tab, 방향키 또는 Cmd+C 같은 단축키를 입력합니다.',
    inputSchema: {
      type: 'object', additionalProperties: false, required: ['key'],
      properties: {
        key: { type: 'string', description: '예: return, escape, tab, space, up, down, left, right, a, c, v, l, r' },
        modifiers: { type: 'array', items: { type: 'string' }, description: '예: ["command"], ["command", "shift"]' },
        capture: { type: 'boolean', default: true },
      },
    },
  },
  {
    name: 'quorum_computer_scroll',
    title: '화면 스크롤',
    description: '화면 좌표(x, y) 위치에서 위/아래/좌/우로 스크롤합니다. deltaY가 음수면 아래로 스크롤합니다.',
    inputSchema: {
      type: 'object', additionalProperties: false, required: ['x', 'y'],
      properties: {
        x: { type: 'number' }, y: { type: 'number' },
        deltaX: { type: 'number', default: 0 },
        deltaY: { type: 'number', default: -300 },
        capture: { type: 'boolean', default: true },
      },
    },
  },
  {
    name: 'quorum_computer_app',
    title: '앱 목록·전환·주소 열기',
    description: '실행 중인 앱 목록 조회(list), 앱 앞으로 가져오기(focus), 웹 주소 열기(open)를 실행합니다.',
    inputSchema: {
      type: 'object', additionalProperties: false, required: ['action'],
      properties: {
        action: { type: 'string', enum: ['list', 'focus', 'open'] },
        app: { type: 'string', description: '앱 이름 또는 번들 ID(예: Google Chrome, Safari)' },
        url: { type: 'string', description: 'open일 때 열 http/https 주소' },
        capture: { type: 'boolean', default: true },
      },
    },
  },
  {
    name: 'quorum_computer_wait',
    title: '잠시 기다리기',
    description: '화면 전환이나 로딩이 끝날 때까지 기다린 뒤 화면을 다시 확인합니다.',
    inputSchema: {
      type: 'object', additionalProperties: false,
      properties: {
        waitMs: { type: 'integer', minimum: 0, maximum: 10000, default: 1000 },
        capture: { type: 'boolean', default: true },
      },
    },
  },
];
const computerToolMap = new Map(computerToolDefs.map(item => [item.name, item]));

const browserToolDefs = [
  {
    name: 'quorum_browser_open',
    title: '로컬 웹 열기',
    description: 'localhost/127.0.0.1 웹 페이지를 인터랙티브 브라우저에 열고 화면·콘솔 상태를 돌려줍니다.',
    inputSchema: {
      type: 'object', additionalProperties: false, required: ['url'],
      properties: {
        url: { type: 'string', description: '열 로컬 주소(예: http://127.0.0.1:4001/)' },
        width: { type: 'integer', minimum: 320, maximum: 2560, default: 1280 },
        height: { type: 'integer', minimum: 320, maximum: 2000, default: 800 },
        waitMs: { type: 'integer', minimum: 0, maximum: 10000, default: 400 },
      },
    },
  },
  {
    name: 'quorum_browser_click',
    title: '로컬 웹 요소 클릭',
    description: 'CSS 선택자 또는 화면 좌표(x, y)를 클릭하고 바뀐 화면과 콘솔·네트워크 오류를 확인합니다.',
    inputSchema: {
      type: 'object', additionalProperties: false,
      properties: {
        selector: { type: 'string', description: '클릭할 요소의 CSS 선택자' },
        x: { type: 'number' },
        y: { type: 'number' },
        waitMs: { type: 'integer', minimum: 0, maximum: 10000, default: 400 },
        capture: { type: 'boolean', default: true },
      },
    },
  },
  {
    name: 'quorum_browser_type',
    title: '로컬 웹 입력',
    description: 'CSS 선택자(또는 현재 포커스 요소)에 텍스트를 입력하고 필요 시 Enter로 제출합니다.',
    inputSchema: {
      type: 'object', additionalProperties: false, required: ['text'],
      properties: {
        selector: { type: 'string', description: '입력창 CSS 선택자' },
        text: { type: 'string', description: '입력할 문자열(최대 4000자)' },
        replace: { type: 'boolean', default: true },
        submit: { type: 'boolean', default: false },
        waitMs: { type: 'integer', minimum: 0, maximum: 10000, default: 400 },
        capture: { type: 'boolean', default: true },
      },
    },
  },
  {
    name: 'quorum_browser_inspect',
    title: '로컬 웹 DOM·콘솔 확인',
    description: '현재 열린 페이지의 텍스트·클릭 가능한 요소 좌표·콘솔/네트워크 에러를 조회합니다.',
    inputSchema: {
      type: 'object', additionalProperties: false,
      properties: {
        fullPage: { type: 'boolean', default: false },
        clearErrors: { type: 'boolean', default: false },
        capture: { type: 'boolean', default: true },
      },
    },
  },
  {
    name: 'quorum_browser_eval',
    title: '로컬 웹 스크립트 확인',
    description: '현재 열린 로컬 페이지 컨텍스트에서 짧은 확인용 JavaScript 식을 실행하고 값을 돌려줍니다.',
    inputSchema: {
      type: 'object', additionalProperties: false, required: ['expression'],
      properties: {
        expression: { type: 'string', description: '실행할 JavaScript 식(최대 2000자)' },
      },
    },
  },
];
const browserToolMap = new Map(browserToolDefs.map(item => [item.name, item]));

const shellToolDef = {
  name: 'quorum_run_command',
  title: '워크스페이스 명령 실행',
  description: '프로젝트 폴더에서 테스트·빌드·린트·검증 명령을 실행하고 종료 코드와 출력을 돌려줍니다.',
  inputSchema: {
    type: 'object', additionalProperties: false, required: ['command'],
    properties: {
      command: { type: 'string', description: '실행할 셸 명령(예: npm test, npm run build)' },
      timeoutMs: { type: 'integer', minimum: 1000, maximum: 900000, default: 300000 },
    },
  },
};

const daemonToolDefs = [
  {
    name: 'quorum_daemon_start',
    title: '백그라운드 서버 시작',
    description: '프로젝트 폴더에서 개발 서버·데몬 프로세스를 백그라운드로 실행하고 준비될 때까지 로그를 확인합니다.',
    inputSchema: {
      type: 'object', additionalProperties: false, required: ['name', 'command'],
      properties: {
        name: { type: 'string', description: '서버 식별 이름(예: web, api)' },
        command: { type: 'string', description: '실행할 명령(예: npm run dev)' },
        readyPattern: { type: 'string', description: '로그에서 준비 완료로 볼 문자열(선택)' },
        readyUrl: { type: 'string', description: '응답을 확인할 로컬 URL(선택, 예: http://127.0.0.1:5173/)' },
        waitMs: { type: 'integer', minimum: 0, maximum: 20000, default: 4000 },
      },
    },
  },
  {
    name: 'quorum_daemon_logs',
    title: '백그라운드 서버 로그 조회',
    description: '실행 중이거나 종료된 백그라운드 프로세스의 최근 표준 출력·오류 로그를 가져옵니다.',
    inputSchema: {
      type: 'object', additionalProperties: false, required: ['id'],
      properties: {
        id: { type: 'string', description: 'quorum_daemon_start가 돌려준 프로세스 id' },
        tail: { type: 'integer', minimum: 1, maximum: 200, default: 60 },
      },
    },
  },
  {
    name: 'quorum_daemon_stop',
    title: '백그라운드 서버 종료',
    description: '실행 중인 백그라운드 프로세스를 종료합니다.',
    inputSchema: {
      type: 'object', additionalProperties: false, required: ['id'],
      properties: {
        id: { type: 'string', description: '종료할 프로세스 id' },
      },
    },
  },
  {
    name: 'quorum_daemon_list',
    title: '백그라운드 서버 목록 조회',
    description: '현재 실행 세션에 등록된 백그라운드 프로세스 목록과 상태를 확인합니다.',
    inputSchema: { type: 'object', additionalProperties: false, properties: {} },
  },
];
const daemonToolMap = new Map(daemonToolDefs.map(item => [item.name, item]));

const briefSchemaProp = {
  type: 'object',
  additionalProperties: false,
  properties: {
    goal: { type: 'string' },
    done: { type: 'array', items: { type: 'string' } },
    next: { type: 'array', items: { type: 'string' } },
    blocked: { type: 'array', items: { type: 'string' } },
  },
};

const protocolToolDefs = [
  {
    name: 'quorum_submit_decision',
    title: '진행자 판단 결정 제출',
    description: '자동 모드 판단 턴에서 다음 action과 세부 파라미터를 등록합니다.',
    inputSchema: {
      type: 'object',
      additionalProperties: false,
      required: ['action', 'message'],
      properties: {
        action: { type: 'string', enum: ['answer', 'consult', 'consensus', 'work', 'team', 'plan', 'approve', 'resume', 'ask'] },
        message: { type: 'string', description: '사용자에게 보여 줄 안내 또는 직접 답변' },
        tasks: {
          type: 'array',
          items: {
            type: 'object',
            required: ['agent', 'title', 'instruction'],
            properties: {
              stepId: { type: 'string', description: '계획 안에서 고유한 단계 ID. 한 담당자에게 여러 단계를 맡길 수 있습니다.' },
              agent: { type: 'string', enum: ['anti', 'claude', 'codex'] },
              title: { type: 'string' },
              instruction: { type: 'string' },
              computerUse: { type: 'boolean' },
              phase: { type: 'string', enum: ['implement', 'verify'], description: 'implement(코드·파일 구현) 또는 verify(검증·분석·화면 확인)' },
              dependsOn: { type: 'array', items: { type: 'string' }, description: '먼저 완료해야 할 stepId 목록. 선행 단계가 없으면 빈 배열입니다.' },
            },
          },
        },
        consultations: {
          type: 'array',
          items: { type: 'object', required: ['agent', 'question'], properties: { agent: { type: 'string' }, question: { type: 'string' } } },
        },
        preset: { type: 'string', enum: ['general', 'review', 'architecture', 'redteam'] },
        participants: { type: 'array', items: { type: 'string' } },
        temporaryRoles: {
          type: 'array',
          items: { type: 'object', additionalProperties: false, required: ['agent', 'role'], properties: { agent: { type: 'string' }, role: { type: 'string' } } },
        },
        questions: { type: 'array', items: { type: 'string' } },
        questionOptions: { type: 'array', items: { type: 'array', items: { type: 'string' } } },
        planTaskIds: { type: 'array', items: { type: 'string' } },
        taskId: { type: 'string' },
        write: { type: 'boolean' },
        computerUse: { type: 'boolean' },
        brief: briefSchemaProp,
      },
    },
  },
  {
    name: 'quorum_report_result',
    title: '작업 결과 제출',
    description: '작업 턴 완료 여부(done/blocked)와 요약·상태 보드를 등록합니다. 배정된 로컬 구현·검증을 끝냈다면 외부 서명·실기기·출시 승인 등 범위 밖 조건이 남아도 done으로 보고하세요.',
    inputSchema: {
      type: 'object',
      additionalProperties: false,
      required: ['status', 'reason'],
      properties: {
        status: { type: 'string', enum: ['done', 'blocked'], description: '배정 작업 완료 시 done(남은 외부 조건은 brief.blocked/next에 기재), 작업 자체 진행 불가 시에만 blocked' },
        reason: {
          type: 'string',
          enum: ['none', 'permission', 'external', 'tool', 'conflict', 'other'],
          description: 'done이면 none. blocked면 permission(방 설정·승인 없음), external(로그인·실기기·외부 계정 등 바깥 조건), tool(권한은 있는데 도구 실패), conflict(다른 변경과 충돌), other 중 하나',
        },
        verdict: { type: 'string', enum: ['PASS', 'FIX', 'NOT_RUN'] },
        checks: {
          type: 'array', items: {
            type: 'object', additionalProperties: false, required: ['id', 'status', 'evidence', 'command'],
            properties: {
              id: { type: 'string' },
              status: { type: 'string', enum: ['passed', 'failed', 'not_run'] },
              evidence: { type: 'string' }, command: { type: 'string' },
            },
          },
        },
        message: { type: 'string' },
        brief: briefSchemaProp,
      },
    },
  },
  {
    name: 'quorum_request_permission',
    title: '실행 중 권한 요청',
    description: '권한이 없어 작업이 막혔을 때 blocked로 끝내기 전에 사용자에게 승인 카드를 띄웁니다. testShell(테스트 명령), fullAccess(전체 권한), computerUse(전용 브라우저·컴퓨터 사용)는 승인되면 Quorum이 새 권한으로 같은 세션을 이어 실행합니다. userAction은 사용자가 직접 해야 하는 일(전용 Chrome 로그인 등)을 부탁하고 했는지 기다립니다. 답이 올 때까지 최대 10분 기다립니다.',
    inputSchema: {
      type: 'object',
      additionalProperties: false,
      required: ['capability', 'why'],
      properties: {
        capability: { type: 'string', enum: ['testShell', 'fullAccess', 'computerUse', 'userAction'] },
        why: { type: 'string', description: '왜 필요한지 사용자에게 보여 줄 한 문장(300자 이하)' },
      },
    },
  },
  {
    name: 'quorum_update_brief',
    title: '방 상태 보드 갱신',
    description: '현재 방 상태 보드(goal, done, next, blocked)를 갱신합니다.',
    inputSchema: briefSchemaProp,
  },
  {
    name: 'quorum_session_mail',
    title: '세션 메시지 및 결과물',
    description: 'list로 같은 프로젝트의 세션과 스레드 확인, read는 id로 읽기, wait는 보낸 질문의 답을 최대 15초 대기. send는 새 대화에 to(세션 ID), 기존 대화에 id와 최신 rev를 사용. kind와 text 필수. question은 질문, task는 승인 대기 작업 요청, reply는 회신, result는 파일 전달. 수신 작업 실행 중에는 attach로 회신 파일만 지정 가능. 파일은 상대 경로로 최대 6개.',
    inputSchema: { type: 'object', additionalProperties: false, required: ['action'], properties: {
      action: {type:'string', enum:['list','read','wait','send','attach']}, to:{type:'string'}, id:{type:'string'}, rev:{type:'string'},
      kind:{type:'string',enum:['message','question','task','reply','result']}, text:{type:'string'},
      paths:{type:'array',items:{type:'string'}},
    } },
  },
  {
    name: 'quorum_save_memory',
    title: '공용 세션 메모리 저장',
    description: '세션의 핵심 결정·제약·선호·발견을 공용 메모리에 기록해 안티·클로·코덱 전체와 공유합니다.',
    inputSchema: {
      type: 'object',
      additionalProperties: false,
      required: ['note'],
      properties: {
        note: { type: 'string', description: '공유할 핵심 내용 (1~280자, 토큰·비밀키 금지)' },
        category: { type: 'string', enum: ['decision', 'fact', 'constraint', 'preference', 'status'] },
      },
    },
  },
];
const protocolToolMap = new Map(protocolToolDefs.map(item => [item.name, item]));

function write(message) {
  process.stdout.write(JSON.stringify({ jsonrpc: '2.0', ...message }) + '\n');
}

const textResult = (text, isError = false) => ({ content: [{ type: 'text', text }], ...(isError && { isError: true }) });

async function screenshot(args) {
  if (!endpoint || !token) return textResult('Quorum 밖에서 실행되어 화면을 찍을 수 없습니다. Quorum이 연 턴 안에서 사용하세요.', true);
  const input = {};
  for (const key of ['url', 'width', 'height', 'fullPage', 'waitMs']) if (args?.[key] !== undefined) input[key] = args[key];
  let response;
  try {
    response = await fetch(endpoint, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: 'Bearer ' + token },
      body: JSON.stringify(input),
      signal: AbortSignal.timeout(300000),
    });
  } catch (error) {
    return textResult('Quorum 서버에 연결하지 못했습니다: ' + (error.cause?.code || error.message), true);
  }
  const value = await response.json().catch(() => null);
  if (!response.ok || !value?.data) return textResult(value?.error || `화면을 찍지 못했습니다(HTTP ${response.status}).`, true);
  const lines = [
    `화면을 찍었습니다: ${value.width}×${value.height} PNG`,
    `저장 경로: ${value.path}`,
    `주소: ${value.finalUrl}`,
    value.truncated ? '페이지가 길어 위쪽 10000px까지만 찍었습니다.' : '',
    value.blocked?.length ? `막은 요청 ${value.blocked.length}건: ${value.blocked.slice(0, 5).join(', ')}` : '',
    `이 턴에 남은 캡처: ${value.remaining}장`,
  ].filter(Boolean);
  return { content: [{ type: 'text', text: lines.join('\n') }, { type: 'image', data: value.data, mimeType: value.mimeType || 'image/png' }] };
}

async function computerAction(name, args) {
  if (!computerEndpoint || !computerToken) {
    return textResult('Quorum 밖에서 실행되어 컴퓨터 사용을 쓸 수 없습니다. Quorum이 연 턴 안에서 사용하세요.', true);
  }
  let response;
  try {
    response = await fetch(computerEndpoint, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: 'Bearer ' + computerToken },
      body: JSON.stringify({ tool: name, args: args || {} }),
      signal: AbortSignal.timeout(300000),
    });
  } catch (error) {
    return textResult('Quorum 서버에 연결하지 못했습니다: ' + (error.cause?.code || error.message), true);
  }
  const value = await response.json().catch(() => null);
  if (!response.ok || !value?.text) {
    return textResult(value?.error || `컴퓨터 사용 요청을 실행하지 못했습니다(HTTP ${response.status}).`, true);
  }
  const content = [{ type: 'text', text: value.text }];
  if (value.data) content.push({ type: 'image', data: value.data, mimeType: value.mimeType || 'image/png' });
  return { content };
}

async function browserAction(name, args) {
  if (!browserEndpoint || !browserToken) {
    return textResult('Quorum 밖에서 실행되어 브라우저 도구를 쓸 수 없습니다. Quorum이 연 턴 안에서 사용하세요.', true);
  }
  let response;
  try {
    response = await fetch(browserEndpoint, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: 'Bearer ' + browserToken },
      body: JSON.stringify({ tool: name, args: args || {} }),
      signal: AbortSignal.timeout(120000),
    });
  } catch (error) {
    return textResult('Quorum 서버에 연결하지 못했습니다: ' + (error.cause?.code || error.message), true);
  }
  const value = await response.json().catch(() => null);
  if (!response.ok || !value?.text) {
    return textResult(value?.error || `브라우저 요청을 실행하지 못했습니다(HTTP ${response.status}).`, true);
  }
  const content = [{ type: 'text', text: value.text }];
  if (value.data) content.push({ type: 'image', data: value.data, mimeType: value.mimeType || 'image/png' });
  return { content };
}

async function shellAction(args) {
  if (!shellEndpoint || !shellToken) {
    return textResult('Quorum 밖에서 실행되어 명령을 실행할 수 없습니다. Quorum이 연 턴 안에서 사용하세요.', true);
  }
  let response;
  try {
    response = await fetch(shellEndpoint, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: 'Bearer ' + shellToken },
      body: JSON.stringify({ command: args?.command || '', ...(args?.timeoutMs !== undefined && { timeoutMs: args.timeoutMs }) }),
      signal: AbortSignal.timeout(920000),
    });
  } catch (error) {
    return textResult('Quorum 서버에 연결하지 못했습니다: ' + (error.cause?.code || error.message), true);
  }
  const value = await response.json().catch(() => null);
  if (!response.ok || !value?.text) {
    return textResult(value?.error || `명령을 실행하지 못했습니다(HTTP ${response.status}).`, true);
  }
  return textResult(value.text, !value.ok);
}

async function daemonAction(name, args) {
  if (!daemonEndpoint || !daemonToken) {
    return textResult('Quorum 밖에서 실행되어 백그라운드 서버 도구를 쓸 수 없습니다. Quorum이 연 턴 안에서 사용하세요.', true);
  }
  let response;
  try {
    response = await fetch(daemonEndpoint, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: 'Bearer ' + daemonToken },
      body: JSON.stringify({ tool: name, args: args || {} }),
      signal: AbortSignal.timeout(300000),
    });
  } catch (error) {
    return textResult('Quorum 서버에 연결하지 못했습니다: ' + (error.cause?.code || error.message), true);
  }
  const value = await response.json().catch(() => null);
  if (!response.ok || !value?.text) {
    return textResult(value?.error || `백그라운드 서버 요청을 실행하지 못했습니다(HTTP ${response.status}).`, true);
  }
  return textResult(value.text);
}

async function protocolAction(name, args) {
  if (!protocolEndpoint || !protocolToken) {
    return textResult('Quorum 밖에서 실행되어 프로토콜 도구를 쓸 수 없습니다. Quorum이 연 턴 안에서 사용하세요.', true);
  }
  let response;
  try {
    response = await fetch(protocolEndpoint, {
      method: 'POST',
      headers: { 'content-type': 'application/json', authorization: 'Bearer ' + protocolToken },
      body: JSON.stringify({ tool: name, args: args || {} }),
      // 권한 요청은 사용자가 카드에 답할 때까지(서버 쪽 최대 10분) 기다립니다.
      signal: AbortSignal.timeout(name === 'quorum_request_permission' ? 660000 : 30000),
    });
  } catch (error) {
    return textResult('Quorum 서버에 연결하지 못했습니다: ' + (error.cause?.code || error.message), true);
  }
  const value = await response.json().catch(() => null);
  if (!response.ok || !value?.text) {
    return textResult(value?.error || `프로토콜 등록에 실패했습니다(HTTP ${response.status}).`, true);
  }
  return textResult(value.text);
}

async function handle(message) {
  const { id, method, params } = message;
  if (method === 'initialize') {
    const requested = params?.protocolVersion;
    return {
      protocolVersion: versions.includes(requested) ? requested : versions[0],
      capabilities: { tools: { listChanged: false } },
      serverInfo: { name: 'quorum', title: 'Quorum', version: '0.3.0' },
    };
  }
  if (method === 'ping') return {};
  if (method === 'tools/list') {
    const hasCapture = Boolean(endpoint && token);
    const hasComputer = Boolean(computerEndpoint && computerToken);
    const hasBrowser = Boolean(browserEndpoint && browserToken);
    const hasShell = Boolean(shellEndpoint && shellToken);
    const hasDaemon = Boolean(daemonEndpoint && daemonToken);
    const activeProtocolDefs = protocolEndpoint && protocolToken
      ? protocolToolDefs.filter(def => protocolAllowed.has(def.name))
      : [];
    const hasProtocol = activeProtocolDefs.length > 0;
    const tools = [
      ...(hasCapture || (!hasComputer && !hasBrowser && !hasShell && !hasDaemon && !hasProtocol) ? [tool] : []),
      ...(hasBrowser ? browserToolDefs : []),
      ...(hasShell ? [shellToolDef] : []),
      ...(hasDaemon ? daemonToolDefs : []),
      ...(hasComputer ? computerToolDefs : []),
      ...activeProtocolDefs,
    ];
    return { tools };
  }
  if (method === 'tools/call') {
    if (params?.name === tool.name) return screenshot(params.arguments || {});
    if (browserToolMap.has(params?.name)) return browserAction(params.name, params.arguments || {});
    if (params?.name === shellToolDef.name) return shellAction(params.arguments || {});
    if (daemonToolMap.has(params?.name)) return daemonAction(params.name, params.arguments || {});
    if (computerToolMap.has(params?.name)) return computerAction(params.name, params.arguments || {});
    if (protocolToolMap.has(params?.name)) return protocolAction(params.name, params.arguments || {});
    throw Object.assign(Error('Unknown tool: ' + params?.name), { code: -32602 });
  }
  if (id === undefined) return undefined;
  throw Object.assign(Error('Method not found: ' + method), { code: -32601 });
}

let pending = 0;
let ended = false;
const lines = createInterface({ input: process.stdin });
lines.on('line', line => {
  let message;
  try { message = JSON.parse(line); } catch { return write({ id: null, error: { code: -32700, message: 'Parse error' } }); }
  if (!message || typeof message !== 'object' || !message.method) return;
  pending++;
  Promise.resolve().then(() => handle(message)).then(
    result => { if (message.id !== undefined) write({ id: message.id, result }); },
    error => { if (message.id !== undefined) write({ id: message.id, error: { code: error.code || -32603, message: error.message } }); },
  ).finally(() => {
    pending--;
    if (ended && !pending) process.exit(0);
  });
});
lines.on('close', () => {
  ended = true;
  if (!pending) process.exit(0);
});
