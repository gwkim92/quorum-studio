# Phase 4 공용 기준

네 단계가 함께 쓰는 이름·값·규칙이다. 이 파일은 총괄 세션만 고친다. 단계 담당 세션은 읽기만 하고, 바꿔야 할 것이 있으면 최종 보고에 적는다.

## 근거

실제 방 3개(사용자 메시지 20건, 에이전트 메시지 53건)와 라이브 화면에서 확인한 문제다.

- 사용자 메시지 20건 중 7건이 "내가 뭐시켰지?", "결론이 뭐야?", "다시 해봐" 같은 상태 확인·재시도였다.
- 실패 메시지에 원인 구분과 재시도 버튼이 없다.
- 사이드바는 `진행 중`·`계획 대기`만 표시한다. 답변 대기와 실패는 보이지 않는다.
- `[이름](file:///…)` 링크가 원문 그대로 보인다(53건 중 9건). `**"…"**가`처럼 닫는 `**` 앞이 문장부호이고 뒤가 한글이면 굵게 처리되지 않는다(4건).
- 2133px 화면에서 대화 폭은 724px 고정이고 Diff는 약 340px 패널에 들어간다.

## 단계와 파일 범위

| 단계 | 내용 | 주로 고치는 파일 |
| --- | --- | --- |
| 1 | 읽기 품질 버그 | `public/markdown.js`, `public/app.js`(검색 결과·실행 상세), `public/styles.css`, `server.js`(외부 진입) |
| 2 | 방 상태 보드 | `lib/collaboration.js`, `server.js`(`roomSummary`), `public/index.html`, `public/app.js`, `public/styles.css` |
| 3 | 막힘 복구 | `lib/providers.js`, `lib/collaboration.js`, `server.js`, `public/*` |
| 4 | 논의 소음 줄이기 | `lib/collaboration.js`, `server.js`, `public/*` |

단계는 순서대로 한 번에 하나씩 진행한다. 각 단계는 앞 단계가 `main`에 합쳐진 뒤 그 위에서 시작한다.

## 모든 단계의 규칙

- 새 의존성을 추가하지 않는다. Node 22 이상, ESM, 빌드 단계 없음.
- CSP를 지킨다. 인라인 `<script>`, 인라인 `style=""`, `setAttribute('style', …)`를 쓰지 않는다. 스타일은 클래스로 준다.
- DOM은 기존 `node()`·`button()`·`statusText()` 도우미로 만든다. 사용자·에이전트 텍스트를 `innerHTML`에 넣지 않는다.
- `.data/` 아래의 라이브 데이터, 백업, provider session ID를 읽거나 고치지 않는다. 예외는 아래 "미리보기"의 읽기 전용 복사 한 가지다.
- 저장 형식은 뒤로 호환한다. 새 필드는 모두 선택 항목이고, 기존 `rooms.json`은 변환 없이 그대로 열려야 한다. 기존 필드의 형식을 바꾸지 않는다.
- 추가 모델 호출을 만들지 않는다. 새 정보가 필요하면 기존 턴의 구조화 출력에 선택 필드를 더한다.
- 화면 문구는 한국어, `~합니다`체, 다음 행동이 드러나게 쓴다. 기존 화면의 용어(진행자, 참여자, 작업, 논의, 협업)를 그대로 쓴다.
- 색·간격·글자 크기는 `public/styles.css`의 기존 토큰(`--…` 변수)을 쓴다. 새 색 값을 직접 넣지 않는다. 다크·라이트 두 테마에서 모두 확인한다.
- 커밋 메시지와 작성자 정보에 AI 관련 문구를 넣지 않는다. `git config`를 바꾸지 않는다. 푸시하지 않는다.

## 새 이름

### 1단계

- 파일 참조: 기존 `.markdown-file` span을 쓴다. `file://` 링크, `</절대 경로>` 링크, `/절대경로` 링크가 모두 같은 모양이 된다. 이동 가능한 `<a href="file:…">`는 만들지 않는다.
- 순수 텍스트 처리 함수는 DOM 없이 테스트할 수 있게 `public/markdown-text.js`에 둔다. 테스트는 `test/markdown-text.test.js`.
- 검색 결과 강조: `<mark class="search-hit">`.
- 외부 진입: `GET /` 최상위 문서 이동(`Sec-Fetch-Mode: navigate`, `Sec-Fetch-Dest: document`)만 cross-site여도 앱 화면을 내려준다. `/api/*`와 `POST`의 출처 검사는 그대로 둔다.

### 2단계

- `room.brief` (선택): `{ goal: string, done: string[], next: string[], blocked: string[], updatedAt: ISO 문자열, runId: string }`. 문자열은 각 200자 이하, 배열은 각 5개 이하. 서버가 길이를 자른다.
- `room.brief.goalAuto` (선택): 서버가 대화에서 추정해 넣은 `goal`이면 `true`. 모델이 `goal`을 내면 그 값으로 바꾸고 이 표시를 지운다. 추정 후보는 멘션을 뺀 12자 이상인 요청만 쓴다(`lib/room-brief.js`의 `goalMinLength`).
- 방 상태 관련 순수 함수는 `lib/room-brief.js`에 둔다. 테스트는 `test/room-brief.test.js`.
- `roomSummary(room).attention` (선택): `'approval' | 'reply' | 'failed'` 중 하나. 우선순위는 `approval` > `reply` > `failed`. 진행 중·계획 대기 표시는 기존 방식 그대로 두고, 진행 중일 때는 `approval`만 함께 표시한다.
- 화면: 채팅 상단 `#room-brief` 섹션(클래스 `room-brief`). 사이드바 배지 클래스 `room-attention is-approval|is-reply|is-failed`.
- 배지 문구: `승인 필요`, `답변 대기`, `실패`.
- 보드 항목 이름: `시킨 일`, `끝난 것`, `다음 할 일`, `막힌 것`.

### 3단계

- `entry.failure` (선택): `{ kind: 'timeout' | 'approval' | 'connection' | 'session' | 'empty' | 'stopped' | 'unknown', retryable: boolean }`. `entry.error`와 기존 오류 문구는 지금처럼 유지한다. 예전 메시지에는 이 필드가 없고, 그때는 지금처럼 그린다.
  - `timeout` 제한 시간 초과, `approval` 도구·앱 승인을 받지 못함, `connection` CLI 실행·로그인·한도·네트워크 문제, `session` 저장된 세션을 이어가지 못함, `empty` 빈 응답, `stopped` 사용자가 중단, `unknown` 그 밖.
  - `retryable`은 실패 시 `true`로 두고, 다시 시도를 시작하면 그 메시지의 값을 `false`로 바꾼다.
  - 하위 작업을 만든 실행의 공용 채팅 실패는 `retryable: false`다(통째로 다시 돌리면 하위 작업이 겹친다). 그 경우는 `retry-task`를 쓴다.
  - 앱 재시작으로 끊긴 응답은 `kind: 'stopped'`로 남기고 같은 규칙으로 다시 시도할 수 있다.
- `POST /api/rooms/:id/retry-message` `{ messageId }`: 공용 채팅에서 실패한 에이전트 메시지가 속한 요청을 같은 실행 방식·같은 대상·같은 세션으로 다시 진행한다. 사용자 메시지를 새로 만들지 않는다. 실행 중이거나, 그 메시지 뒤에 새 사용자 메시지가 있거나, `retryable`이 아니면 409로 거절한다. 하위 작업 대화의 실패는 기존 `retry-task`를 쓴다.
- `entry.questionOptions` (선택): `string[][]`. `entry.questions[i]`의 빠른 답변 후보, 질문당 3개 이하, 각 40자 이하. 서버가 자른다. `entry.questions`는 문자열 배열 그대로 둔다. 후보를 누르면 입력창에 답을 채우고, 보내는 것은 사용자가 한다(바로 보내지 않는다).
- MCP 승인 기억: 서버 메모리에만 둔다(재시작하면 사라지고 `rooms.json`에 쓰지 않는다). 키는 방·에이전트·서버·도구가 모두 같을 때만 일치한다. 도구는 provider가 준 실제 도구 이름(`toolId`)으로만 구분한다. 표시용 제목으로 대체하지 않으며, `toolId`가 없는 요청은 기억할 수 없다(`rememberable`이 없으면 버튼을 숨긴다). 컴퓨터 사용(`cua_repl`, 앱 승인)은 기억하지 않고 `이 방에서 계속 허용` 버튼도 보이지 않는다.
  - `POST /api/rooms/:id/mcp-permission` `{ id, allow, remember? }`: `allow: true`와 함께 `remember: true`를 보내면 기억한다.
  - 클라이언트로 보내는 방 데이터에 `mcpAllowed: [{ agent, server, tool }]`를 붙인다(저장하지 않는다).
  - `POST /api/rooms/:id/mcp-allowed` `{ agent, server, tool }`: 기억한 승인 하나를 해제한다. 방을 지우면 그 방의 기억도 지운다.
  - 기억으로 자동 허용한 호출은 그 턴의 진행 기록에 남긴다.
  - 팀 패널에서 목록을 보고 해제할 수 있어야 한다.
- 버튼 문구: `다시 시도`, `이번만 허용`, `이 방에서 계속 허용`, `거절`.

### 4단계

- `entry.runId` (선택): 실행 중 새로 만드는 메시지(사용자·에이전트·시스템)에 그 실행의 id를 남긴다. 없는 예전 메시지는 지금처럼 그린다.
- `entry.opinion` (선택): 진행자 결론 앞에 접을 수 있는 참여자 의견 메시지면 `true`. 두 가지가 있다.
  - 논의·협업 모드에서 진행자에게만 전달하던 의견 턴의 결과. 예전에는 화면에 남지 않았고, 이제 턴이 끝난 뒤 공용 채팅에 남긴다. `entry.relayed: true`가 함께 붙고 다음 턴의 직전 대화 문맥에서는 뺀다. 진행 중 글은 공개하지 않는다. 실패한 의견은 남기되 `retryable: false`, 사용자가 중단한 의견은 남기지 않는다.
  - 계획·작업 모드에서 여러 명을 불렀을 때의 첫 의견(`propose`). 처음부터 공개되고 문맥에도 그대로 들어간다.
- `entry.coordinator`는 담당 배정(`assign`) 메시지에도 붙는다.
- 참여자 의견 접기: 공용 채팅에서 같은 `runId`의 진행자 결론(마지막 의견 뒤에 있는, 오류 없는 마지막 `coordinator` 메시지)이 있으면 그 실행의 `opinion` 메시지를 결론 앞의 `<details class="message-opinions">` 안에 모은다. 판단은 `public/feed-groups.js`의 순수 함수가 한다(테스트 `test/feed-groups.test.js`).
  - 요약 문구는 `참여자 의견 N건`. 실패가 있으면 `· 실패 M건`, 이어서 참여자 이름을 덧붙인다.
  - 결론을 쓰는 중에는 펼쳐 두고, 결론이 다 쓰이면 기본으로 접는다(작업 모드는 배정이 끝날 때 접힌다). 사용자가 직접 펼치거나 접은 상태는 그 화면에서 유지한다(저장하지 않는다).
  - 결론 없이 끝난 실행, 하위 작업 결과 메시지, `runId`가 없는 예전 메시지는 접지 않는다.
  - 통합 검색에서 메시지로 이동할 때 대상이 접힌 묶음 안이면 펼친 뒤 이동한다.
- 프로젝트 폴더 나중에 붙이기: `room.workspace`가 비어 있고 데모가 아니며 실행 중이 아닌 방에만 허용한다. 이미 폴더가 있는 방은 지금처럼 첫 메시지 뒤에는 바꿀 수 없다.
  - 붙일 때 그때까지의 `room.sessions`를 지우지 않고 `room.previousSessions`(선택, 배열)에 `{ at, workspace: '', sessions }`로 옮긴 뒤 `room.sessions`를 비운다. 방 메시지와 `room.brief`는 그대로 둔다.
  - 화면에서 "에이전트가 새 세션으로 시작합니다"를 미리 알리고 확인을 받는다. 확인 전에는 저장하지 않는다.
  - 서버는 `settings` 요청에 `confirmNewSessions: true`가 있어야 저장한다. 없으면 409, 불리언이 아니면 400. 붙일 때 `room.contexts`도 비운다.

## 미리보기

담당 세션은 자기 작업 사본에서 별도 포트로 띄워 화면을 확인한다. 라이브(`127.0.0.1:4387`)는 건드리지 않는다.

```sh
PREVIEW_DATA="$(mktemp -d)"
cp "/path/to/quorum-studio/.data/rooms.json" "$PREVIEW_DATA/rooms.json"
env -u HABLYU_DATA_DIR QUORUM_DATA_DIR="$PREVIEW_DATA" PORT=4391 \
  CLAUDE_BIN=/nonexistent/claude CODEX_BIN=/nonexistent/codex AGY_BIN=/nonexistent/agy \
  node server.js
```

- 세 `*_BIN`을 없는 경로로 두는 것은 필수다. 미리보기에서 실제 방에 메시지를 보내도 실제 CLI 세션이 호출되지 않게 막는다.
- 실행 흐름은 모델 호출이 없는 `협업 예시` 방과 테스트의 가짜 provider로 확인한다.
- 확인이 끝나면 미리보기 프로세스를 끈다.

## 완료 기준 (단계마다)

1. `env -u HABLYU_DATA_DIR QUORUM_DATA_DIR="$(mktemp -d)" PORT=0 npm test`가 전부 통과하고, 단계에서 추가한 동작마다 테스트가 있다. 기존 60개는 지우거나 약하게 바꾸지 않는다.
2. 미리보기에서 바뀐 화면을 1440px과 2133px 폭, 다크·라이트 두 테마로 스크린샷을 찍어 확인한다. 레이아웃을 건드렸으면 390px 폭도 확인한다.
3. 브라우저 콘솔에 새 오류와 CSP 위반이 없다.
4. 작업 사본의 자기 브랜치에 커밋한다. `main`에 합치는 것과 라이브 재시작은 총괄 세션이 한다.
5. 최종 보고에 바꾼 파일, 테스트 수, 확인한 화면, 확인하지 못한 것, 이 기준에서 벗어난 선택과 이유를 적는다.

검토에서 같은 문제를 세 번 고쳐도 나아지지 않으면 멈추고 남은 문제를 보고한다.

## 작업 사본 기록

| 단계 | 경로 | 브랜치 | 기준 커밋 | 담당 세션 | 정리 조건 |
| --- | --- | --- | --- | --- | --- |
| 기준 | `/path/to/quorum-studio` | `main` | `bbcb6e6` | 총괄 | 정리하지 않음(라이브 서비스가 이 폴더를 직접 읽음) |
| 1 | `.claude/worktrees/p4-step1-reading-60f010` | `feature/p4-step1-reading-60f010`(2026-12-11 삭제) | `d33625e` | 1단계 세션(앱 관리) | `3eeed62`가 `main`에 합쳐짐. 2026-12-03 사용자 확인 뒤 앱 도구로 세션 보관. 폴더는 앱이 새 세션용으로 남겨 둔 상태(브랜치에서 분리됨)이며 앱이 재사용하거나 스스로 정리한다. 브랜치는 남김 |
| 1(중복) | `.claude/worktrees/agent-a90adf97acd9ff3f5` | `worktree-agent-a90adf97acd9ff3f5` | `d33625e` | 중단한 하위 에이전트 | 커밋하지 않은 중복 작업(수정 9개, 새 파일 2개)이 남아 있어 보존. 2026-12-03 사용자가 정리 대상에서 제외 |
| 2 | `.claude/worktrees/agent-a0ab3930fbf77f6f9` | `worktree-agent-a0ab3930fbf77f6f9`(2026-12-11 삭제) | `8a04ada` | 2단계 하위 에이전트 | `08039ff`가 `main`에 합쳐짐. 2026-12-03 사용자 확인 뒤 `git worktree remove`로 정리. 브랜치는 남김 |
| 3 | `.claude/worktrees/agent-a67375c57f3390a7e` | `worktree-agent-a67375c57f3390a7e`(2026-12-11 삭제) | `3dbc4c6` | 3단계 하위 에이전트 | `fac66a1`이 `main`에 합쳐짐. 2026-12-03 사용자 확인 뒤 `git worktree remove`로 정리. 브랜치는 남김 |
| 4 | `.claude/worktrees/agent-adb56a1e84c5ad337` | `worktree-agent-adb56a1e84c5ad337`(2026-12-11 삭제) | `88af879` | 4단계 하위 에이전트 | `9293b7f`가 `main`에 합쳐짐. 2026-12-03 사용자 확인 뒤 `git worktree remove`로 정리. 브랜치는 남김 |
| 마무리 | `.claude/worktrees/agent-ac80d3445e2132db3` | `worktree-agent-ac80d3445e2132db3`(2026-12-11 삭제) | `81d6b9c` | 마무리 수정 하위 에이전트 | `cffaeb0`이 `main`에 합쳐짐. 2026-12-03 사용자 확인 뒤 `git worktree remove`로 정리. 브랜치는 남김 |
| 화면 마감 1차 | `.claude/worktrees/agent-abf2d17b1b9722197` | `worktree-agent-abf2d17b1b9722197`(2026-12-11 삭제) | `85eb6b4` | Phase 5 1차 하위 에이전트 | `334cd52`가 `main`에 합쳐짐. 2026-12-03 사용자 확인 뒤 `git worktree remove`로 정리. 브랜치는 남김 |
| 화면 마감 2차 | `.claude/worktrees/agent-a5d00f6450473063b` | `worktree-agent-a5d00f6450473063b`(2026-12-11 삭제) | `334cd52` | Phase 5 2차 하위 에이전트 | `092e32b`가 `main`에 합쳐짐. 2026-12-03 사용자 확인 뒤 `git worktree remove`로 정리. 브랜치는 남김 |
| 화면 마감 3차 | `.claude/worktrees/agent-a86e6e1377ce551fa` | `worktree-agent-a86e6e1377ce551fa`(2026-12-11 삭제) | `3b0bc7c` | Phase 5 3차 하위 에이전트 | `1e36f92`가 `main`에 합쳐짐. 2026-12-03 사용자 확인 뒤 `git worktree remove`로 정리. 브랜치는 남김 |
| 화면 마감 4차 A | `.claude/worktrees/p4-step1-reading-60f010` (앱이 남겨 둔 폴더를 다시 씀) | `feature/p5-a-message-59c5f2`(2026-12-11 삭제) | `3f0a4ac` | 4차 A 세션(앱 관리) | `0496172`이 `main`에 합쳐짐. 2026-12-03 사용자 확인 뒤 앱 도구로 세션 보관. 폴더는 앱이 새 세션용으로 남겨 둔 상태(브랜치에서 분리됨)이며 앱이 재사용하거나 스스로 정리한다. 브랜치는 남김 |
| 화면 마감 4차 B | `.claude/worktrees/p5-b-header-674ea3` | `feature/p5-b-header-674ea3`(2026-12-11 삭제) | `3f0a4ac` | 4차 B 세션(앱 관리) | `ffba8b7`가 `main`에 합쳐짐. 2026-12-03 사용자 확인 뒤 앱 도구로 세션 보관. 폴더는 앱이 새 세션용으로 남겨 둔 상태(브랜치에서 분리됨)이며 앱이 재사용하거나 스스로 정리한다. 브랜치는 남김 |
| 화면 마감 4차 C | `.claude/worktrees/p5-c-panel-3a57c5` | `feature/p5-c-panel-3a57c5`(2026-12-11 삭제) | `3f0a4ac` | 4차 C 세션(앱 관리) | `0496172`이 `main`에 합쳐짐. 2026-12-03 사용자 확인 뒤 앱 도구로 세션 보관. 폴더는 앱이 새 세션용으로 남겨 둔 상태(브랜치에서 분리됨)이며 앱이 재사용하거나 스스로 정리한다. 브랜치는 남김 |
| 화면 마감 4차 D | `.claude/worktrees/p5-d-composer-71d708` | `feature/p5-d-composer-71d708`(2026-12-11 삭제) | `3f0a4ac` | 4차 D 세션(앱 관리) | `e1f391e`이 `main`에 합쳐짐. 2026-12-03 사용자 확인 뒤 앱 도구로 세션 보관. 폴더는 앱이 새 세션용으로 남겨 둔 상태(브랜치에서 분리됨)이며 앱이 재사용하거나 스스로 정리한다. 브랜치는 남김 |
| 화면 마감 5차 A | `.claude/worktrees/p6-accounts-1710ba` (앱이 남겨 둔 폴더를 다시 씀) | `feature/p5r5-a-message-9de520`(2026-12-11 삭제) | `72edc21` | 5차 A 세션(앱 관리) | `6ddf671`가 `main`에 합쳐짐(`7ba6e0d`). 2026-12-03 사용자 확인 뒤 앱 도구로 세션 보관. 폴더는 앱이 새 세션용으로 남겨 둔 상태(브랜치에서 분리됨)이며 앱이 재사용하거나 스스로 정리한다. 브랜치는 남김 |
| 화면 마감 5차 B | `.claude/worktrees/p5-d-composer-71d708` (앱이 남겨 둔 폴더를 다시 씀) | `feature/p5r5-b-header-2b2cf9`(2026-12-11 삭제) | `72edc21` | 5차 B 세션(앱 관리) | `eebf8fe`가 `main`에 합쳐짐(`7ba6e0d`). 2026-12-03 사용자 확인 뒤 앱 도구로 세션 보관. 폴더는 앱이 새 세션용으로 남겨 둔 상태(브랜치에서 분리됨)이며 앱이 재사용하거나 스스로 정리한다. 브랜치는 남김 |
| 화면 마감 5차 C | `.claude/worktrees/p5-c-panel-3a57c5` (앱이 남겨 둔 폴더를 다시 씀) | `feature/p5r5-c-panel-7e082c`(2026-12-11 삭제) | `72edc21` | 5차 C 세션(앱 관리) | `951dc41`가 `main`에 합쳐짐(`7ba6e0d`). 2026-12-03 사용자 확인 뒤 앱 도구로 세션 보관. 폴더는 앱이 새 세션용으로 남겨 둔 상태(브랜치에서 분리됨)이며 앱이 재사용하거나 스스로 정리한다. 브랜치는 남김 |
| 화면 마감 5차 D(통합) | `.claude/worktrees/p5r5-d-composer-e6d941` | `feature/p5r5-d-composer-e6d941`(2026-12-11 삭제) | `72edc21` | 5차 D 세션(앱 관리) | 통합본 `7ba6e0d`를 `main`에 합침. 2026-12-03 사용자 확인 뒤 앱 도구로 세션 보관. 폴더는 앱이 새 세션용으로 남겨 둔 상태(브랜치에서 분리됨)이며 앱이 재사용하거나 스스로 정리한다. 브랜치는 남김 |
| 안티그래비티 프런트 작업 | `.claude/worktrees/anti-frontend` | `feature/anti-frontend` | `72edc21`(5차 기준 문서 커밋). 풀 리뉴얼 `bf5328d`를 `main`에 넘긴 뒤 `main`에 `37b8cc2`, `5649d6e`가 더 들어갔으므로 다음 작업 전에 `git merge main`이 필요 | 사용자가 안티그래비티로 직접 진행(총괄이 `git worktree add`로 만듦) | 사용자가 작업을 끝내고 `main` 반영 여부를 정한 뒤, 커밋하지 않은 파일이 없을 때 사용자 확인을 받아 `git worktree remove`로 정리. 복구는 브랜치 `feature/anti-frontend`로 한다 |
| 앱 설치·상단 바 수정 | `.claude/worktrees/p5r5-d-composer-e6d941` (앱이 남겨 둔 폴더를 다시 씀) | `feature/pwa-manifest-84ff18`(2026-12-11 삭제) | `bf5328d` | 매니페스트 세션(앱 관리) | `37b8cc2`, `5649d6e`가 `main`에 합쳐짐. 2026-12-03 사용자 확인 뒤 앱 도구로 세션 보관. 폴더는 앱이 새 세션용으로 남겨 둔 상태(브랜치에서 분리됨)이며 앱이 재사용하거나 스스로 정리한다. 브랜치는 남김 |
| 자동 방식 | `.claude/worktrees/p5r5-d-composer-e6d941` (앱이 남겨 둔 폴더를 다시 씀) | `feature/auto-mode-353a49`(2026-12-11 삭제) | `e3c47eb` | 자동 모드 세션(앱 관리) | `54d880b`, `2dce00e`가 `main`에 합쳐짐. 2026-12-03 사용자 확인 뒤 앱 도구로 세션 보관. 폴더는 앱이 새 세션용으로 남겨 둔 상태(브랜치에서 분리됨)이며 앱이 재사용하거나 스스로 정리한다. 브랜치는 남김 |
| 자동 방식 2(진행자 판단) | `.claude/worktrees/p5r5-d-composer-e6d941` (앱이 남겨 둔 폴더를 다시 씀) | `feature/auto-coordinator-bc3c4e`(2026-12-11 삭제) | `b04b5fc` | 진행자 판단 세션(앱 관리) | `3ff30d8`, `e257de9`, `db40db9`가 `main`에 합쳐짐(`9f94737`). 2026-12-03 사용자 확인 뒤 앱 도구로 세션 보관. 폴더는 앱이 새 세션용으로 남겨 둔 상태(브랜치에서 분리됨)이며 앱이 재사용하거나 스스로 정리한다. 브랜치는 남김 |
| 작업 진행 표시 | `.claude/worktrees/p5r5-d-composer-e6d941` (앱이 남겨 둔 폴더를 다시 씀) | `feature/live-progress-3fc4f2`(2026-12-11 삭제) | `7bfe7a7` | 진행 표시 세션(앱 관리) | `2ba0a8f`, `723aad4`(`992ba90`), `27e5ab6`(`c784a7c`), `7206dc0`(`b8b4e7b`), `627fdc9`(`81d208a`)가 `main`에 합쳐짐(2026-12-03). 사용자 확인 뒤 앱 도구로 세션을 보관함(2026-12-03). 폴더는 앱이 다음 세션용으로 남겨 둠(브랜치 없이 분리된 상태). 브랜치 `feature/live-progress-3fc4f2`(`627fdc9`)는 남김 |
| 화면 캡처 도구 | `.claude/worktrees/p5r5-d-composer-e6d941` (앱이 남겨 둔 폴더를 다시 씀) | `feature/screen-capture-fb0c0d`(2026-12-11 삭제) | `376152a` | 화면 캡처 세션(앱 관리) | `4744b4f`, `112d056`, `c478192`가 `main`에 합쳐짐(`bd9792c`, 2026-12-04, 재시작함). 사용자 확인 뒤 앱 도구로 세션을 보관함(2026-12-04). 폴더는 앱이 다음 세션용으로 남겨 둠. 브랜치 `feature/screen-capture-fb0c0d`(`c478192`)는 남김 |
| 작업 중 컴퓨터 사용 | `.claude/worktrees/p5r5-d-composer-e6d941` | `feature/computer-use-work-8f3894`(2026-12-11 삭제) | `2344ce8` | 컴퓨터 사용 세션(앱 관리) | `b52c077`가 `main`에 합쳐짐(`30ef02b`, 2026-12-04, 재시작함). 남은 작업 없음. 사용자 확인 뒤 앱 도구로 세션을 보관한다. 브랜치는 남긴다 |
| 계정 전환 | `.claude/worktrees/p6-accounts-1710ba` | `feature/p6-accounts-1710ba`(2026-12-11 삭제) | `e1f391e` | 계정 전환 세션(앱 관리) | `3d05554`가 `main`에 합쳐짐. 2026-12-03 사용자 확인 뒤 앱 도구로 세션 보관. 폴더는 앱이 새 세션용으로 남겨 둔 상태(브랜치에서 분리됨)이며 앱이 재사용하거나 스스로 정리한다. 브랜치는 남김 |

### 2026-12-11 정리

- 2026-12-04 뒤 저장소 기록 전체가 다시 쓰여(작성자 통일) 커밋 해시가 모두 바뀌었다. 이 문서와 `docs/phase5-polish.md`에 적힌 옛 해시를 새 `main`의 해시로 바꿨다. 대응은 작성 시각과 제목으로 했고, 제목이 바뀐 문서 커밋 19개는 작성 시각으로 맞췄다(옛 커밋 134개 모두 대응).
- 옛 브랜치 23개를 지웠다. 지우기 전에 각 브랜치 끝 커밋과 파일 내용(tree)이 똑같은 커밋이 원격에 올라간 `main`에 있음을 하나씩 확인했다(브랜치→같은 내용의 `main` 커밋): `feature/auto-coordinator-bc3c4e`→`db40db9`, `feature/auto-mode-353a49`→`2dce00e`, `feature/computer-use-work-8f3894`→`b52c077`, `feature/live-progress-3fc4f2`→`81d208a`, `feature/p4-step1-reading-60f010`→`3eeed62`, `feature/p5-a-message-59c5f2`→`0496172`, `feature/p5-b-header-674ea3`→`ffba8b7`, `feature/p5-c-panel-3a57c5`→`0496172`, `feature/p5-d-composer-71d708`→`e1f391e`, `feature/p5r5-a-message-9de520`→`6ddf671`, `feature/p5r5-b-header-2b2cf9`→`eebf8fe`, `feature/p5r5-c-panel-7e082c`→`951dc41`, `feature/p5r5-d-composer-e6d941`→`7ba6e0d`, `feature/p6-accounts-1710ba`→`3d05554`, `feature/pwa-manifest-84ff18`→`5649d6e`, `feature/screen-capture-fb0c0d`→`c478192`, `worktree-agent-a0ab3930fbf77f6f9`→`08039ff`, `worktree-agent-a5d00f6450473063b`→`092e32b`, `worktree-agent-a67375c57f3390a7e`→`fac66a1`, `worktree-agent-a86e6e1377ce551fa`→`1e36f92`, `worktree-agent-abf2d17b1b9722197`→`334cd52`, `worktree-agent-ac80d3445e2132db3`→`cffaeb0`, `worktree-agent-adb56a1e84c5ad337`→`9293b7f`.
- 같은 날 사용자 확인 뒤 남은 것도 정리했다.
  - 브랜치 `feature/anti-frontend`(`c269fda`, 내용은 `main`의 `fd93e1e`와 같음)와 `worktree-agent-a90adf97acd9ff3f5`(`ee8efa4`, 내용은 `d33625e`와 같음)를 지웠다.
  - 작업 사본 `agent-a90adf97acd9ff3f5`, `anti-frontend`, `p5-c-panel-3a57c5`, `p5-d-composer-71d708`을 `git worktree remove`로 지웠다. 폴더가 이미 없던 사본 기록 3개(`p6-accounts-1710ba`, `p4-step1-reading-60f010`, `p5-b-header-674ea3`)는 `git worktree prune`으로 치웠다.
  - `agent-a90adf97acd9ff3f5`에 커밋하지 않은 변경(파일 11개, 12-03에 중단한 하위 에이전트의 1단계 중복 작업)은 지우기 전에 `git stash`로 남겼다(`stash@{0}`). 1단계 결과는 이미 `3eeed62`로 합쳐져 있다.
- 마지막으로 사용자 확인 뒤 컴퓨터 사용 세션을 앱 도구로 보관하고, 남은 작업 사본 `.claude/worktrees/p5r5-d-composer-e6d941`(커밋하지 않은 변경 없음)을 `git worktree remove`로 지웠다. 이제 작업 사본은 기준 폴더 하나, 브랜치는 `main` 하나다.

## 진행 기록

- 1단계: `3eeed62`를 `main`에 합치고 라이브를 재시작했다. 테스트 72/72.
- 2단계로 넘기는 작은 손질: 통합 검색의 "실행 · 변경 파일" 결과 제목(`.run-search-result-title`)은 아직 300자 요청문이 굵은 글씨 덩어리로 나온다. 메시지 조각처럼 보통 굵기 3줄로 줄인다.
- 2단계: `5387cef`, `08039ff`를 `main`에 합치고 라이브를 재시작했다. 테스트 87/87. 빈 임시 데이터의 새 방에서 코덱·클로·안티 진행자에게 한 건씩 실제로 보내 `brief`가 저장되는 것을 확인했다. 기존 방은 다음 실행부터 보드가 채워진다.
- 2단계에서 확인하지 못한 것: 실제 `승인 필요` 배지 흐름, 재시작으로 끊긴 실행이 보드에 반영되는지.
- 3단계: `e44ae8b`, `fac66a1`을 `main`에 합치고 라이브를 재시작했다. 테스트 105/105. 미리보기에서 빠른 답변 채움, 연결 실패 안내와 `다시 시도`를 다크·라이트로 확인했다. 승인 카드와 `계속 허용한 도구` 목록은 MCP 요청만 보내는 가짜 CLI로 확인했다(모델 호출 없음).
- 3단계에서 확인하지 못한 것: 실제 CLI의 MCP 승인 요청으로 `계속 허용`이 동작하는지, 컴퓨터 사용 승인 카드, `timeout`·`session`·`approval` 실패의 실제 화면, 실제 모델이 `questionOptions`를 내는 품질.
- 4단계: `18ee595`, `9293b7f`를 `main`에 합치고 라이브를 재시작했다. 테스트 123/123. 미리보기에서 논의 모드와 작업 모드의 의견 접힘을 다크·라이트로 확인했고, 빈 임시 데이터에서 실제 CLI로 세 명을 부른 논의 한 건이 의견 2건과 결론을 남기는 것을 확인했다.
- 4단계에서 알게 된 것: 계획을 세울 때 소음으로 본 "길게 쌓이는 참여자 의견"은 예전 버전이 남긴 메시지였다. 지금 논의 모드는 의견을 화면에 내지 않으므로, 이 단계는 숨겨져 있던 의견을 접어서 볼 수 있게 하고 계획·작업 모드의 첫 의견을 접는 것으로 범위를 바꿨다.
- 4단계에서 확인하지 못한 것: 실제 세션이 있는 방에 폴더를 붙였을 때의 화면 흐름(테스트로만 확인), 실제 CLI의 계획·작업 모드 접힘.
- 마무리 수정: `cffaeb0`을 `main`에 합치고 라이브를 재시작했다. 테스트 130/130. 4단계 뒤 남았던 작은 문제 여섯 건을 고쳤다.
  - 탭 제목은 `public/page-title.js`의 `pageTitle()`로 지금 방 기준으로 매번 계산한다. 라이브에서 방 네 개를 차례로 바꿔 제목이 따라오는 것을 확인했다.
  - 의견 묶음이 붙은 결론에서는 `의견을 보탠 참여자` 줄을 숨긴다. `opinionGroups`의 묶음에 결론 위치 `conclusion`(없으면 -1)이 추가됐다(화면 계산용, 저장하지 않음).
  - `entry.unparsed` (선택, `true`): 진행자 메시지(`coordinator`)의 형식을 읽지 못했을 때 서버가 남긴다. 화면은 이 메시지를 결론으로 보지 않아 앞의 의견을 접지 않는다. 표시가 없는 예전 메시지는 그대로 접힌다.
  - 상태 보드 `next`에서 공백·문장부호·끝의 물음표만 다른 줄은 하나로 본다. 진행자 안내에 "답을 기다리는 질문은 앱이 넣으니 다시 적지 말라"를 더했다.
  - 620px 이하에서 설정 창 버튼 높이를 44px로 맞췄다. `README.md`에 Phase 4 기능을 적었다.
- 마무리 수정에서 확인하지 못한 것: 실제 CLI가 형식에 맞지 않는 배정을 냈을 때 `unparsed`가 붙는 흐름(가짜 공급자 테스트로만 확인), 실제 모델이 새 안내를 따라 `next`에 질문을 다시 적지 않는지, 실행 도중 방을 바꿀 때의 탭 제목.
- 화면 독립 평가(스크린샷 12장, 2026-12-03): 상용 에이전트 앱 수준에 "근접", 약 6.5/10. 차이가 큰 곳은 입력 영역의 무게, 떠 있는 상태 보드와 대화의 겹침, 좁고 빽빽한 오른쪽 패널, 같은 실패 상태의 반복 표시, 작은 부가 글자와 모바일 터치 영역이다. 수치는 눈대중 추정이며 아직 고치지 않았다.
