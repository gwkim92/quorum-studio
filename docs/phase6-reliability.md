# Phase 6: 맡긴 일을 끝까지 해내기

이 문서는 총괄 세션만 고친다. 하위 세션은 읽기만 하고, 여기 적힌 이름과 값을 그대로 쓴다.

## 왜 하는가 (2026-12-11 실패 분석)

라이브 방 7개의 실행 66건(12/2~12/11)을 읽었다.

| 기간 | 실행 | 완료 | 완료율 |
| --- | --- | --- | --- |
| `287d18a`(12/8 17:12) 이전 | 46 | 24 | 52% |
| 그 이후 | 20 | 17 | 85% |

완료하지 못한 25건의 원인:

| 원인 | 건수 | 상태 |
| --- | --- | --- |
| 권한·도구가 꺼져 있거나 동작하지 않아서 못 함 | 12 | 남아 있음 |
| 연결 끊김·사용량 한도·시간 초과 | 6 | 한도는 수정됨. 나머지는 원인 분류가 없음 |
| 일은 끝냈는데 `blocked`로 보고 | 4 | `287d18a` 이후 재발 없음 |
| 다른 에이전트의 미커밋 변경과 충돌 | 1 | `782f83e`에서 수정 |
| 사용자가 곧바로 중단 | 1 | - |
| 정당한 막힘(실기기 없음) | 1 | 고칠 것 없음 |

권한·도구 12건 가운데 적어도 5번은 사용자가 다음 메시지에서 설정(컴퓨터 사용, 테스트 셸, 전체 권한, 전용 Chrome 로그인)을 켜고 같은 일을 다시 시켰다. 실패 메시지 39건 중 26건은 `failure.kind`가 없다. 구현 작업 하나가 `done`이 아니면 검증 작업을 모두 취소해서, 실행 3건에서 시작도 못 한 작업이 6개 나왔다.

## 목표와 종료 조건

- 권한이 필요해 막힌 작업이 사용자가 같은 일을 다시 지시하지 않아도 이어진다.
- 새로 생기는 `blocked` 결과와 오류 메시지에는 모두 이유가 붙는다.
- 완료율과 원인별 건수를 앱에서 볼 수 있다.
- 같은 문제를 세 번 고쳐도 나아지지 않으면 멈추고 보고한다.

## 공용 규칙 (두 세션이 함께 쓰는 이름)

### 1. 결과의 이유 `reason`

`resultSchema`(`lib/collab-protocol.js`)와 `quorum_report_result`에 `reason`을 더한다. Codex 엄격 스키마 규칙에 따라 `required`에 넣는다.

| 값 | 뜻 |
| --- | --- |
| `none` | `status`가 `done`일 때 |
| `permission` | 방 설정이나 승인이 없어서 진행하지 못함(셸, 전체 권한, 컴퓨터 사용, 작업 폴더 밖 파일) |
| `external` | 사용자나 바깥 조건이 필요함(로그인, 실기기, 외부 계정, 디스크 공간) |
| `tool` | 권한은 있는데 도구가 실패함(시간 초과, 데몬 기동 실패, 브라우저 연결 실패) |
| `conflict` | 다른 에이전트나 사용자의 변경과 충돌 |
| `other` | 위에 해당하지 않음 |

저장 위치:

- 작업: `task.blockedReason` (`blocked`일 때만 둔다. `done`이 되면 지운다.)
- 실행 기록: `history[].taskResults[]`의 각 항목에 `reason` (`blocked`일 때만).
- 메시지: `message.taskStatus === 'blocked'`인 메시지에 `message.blockedReason`.
- `reason`이 없는 옛 기록은 "분류 없음"으로 읽는다. 옛 기록을 고쳐 쓰지 않는다.
- 구조화된 출력이 없을 때의 마지막 줄은 `HABLYU_RESULT blocked <reason>`을 받아들이고, 이유가 없으면 `other`로 둔다. 이 줄은 지금처럼 화면에 보이지 않게 지운다.

### 2. 오류 메시지의 `failure.kind`

오류로 끝난 메시지에는 항상 `failure.kind`를 둔다. 쓰는 값: `connection`, `timeout`, `quota`, `empty`, `stopped`, `session`, `approval`, `unknown`. `unknown`은 정말 가릴 수 없을 때만 쓴다. 지금 `failure` 없이 `error: true`만 남기는 경로를 찾아 값을 붙인다.

### 3. 실행 중 권한 요청 `quorum_request_permission`

에이전트가 권한이 없어 막혔을 때 `blocked`로 끝내기 전에 부르는 MCP 도구다.

- 입력: `capability`(`testShell` | `fullAccess` | `computerUse` | `userAction`), `why`(한 문장).
- `userAction`은 사용자가 직접 해야 하는 일(전용 Chrome 로그인 등)이다. 카드에 `why`를 보여 주고 "했어요" / "건너뛰기"를 받는다.
- 나머지는 승인 카드에 "이번 실행만 허용" / "이 방에서 계속 허용" / "거절"을 둔다. "계속 허용"만 방 설정을 바꾼다.
- 승인은 지금 있는 승인 카드와 같은 길(`requestApproval`)로 받는다. 자동 승인은 없다. 데모 방에서는 요청하지 못한다.
- 승인된 뒤 사용자가 같은 일을 다시 지시할 필요가 없어야 한다. 턴 도중 정책을 바꿀 수 없는 공급자는 같은 세션을 새 정책으로 한 번 이어서 실행해도 된다.
- 거절되거나 응답이 없으면 `status: blocked`, `reason: permission`으로 끝낸다.
- 이 도구는 `fullAccess`가 허용하는 범위 자체를 넓히지 않는다. 지금 방 설정을 사용자가 손으로 켠 것과 같은 효과만 낸다.

### 4. 검증 단계 취소 조건

구현 작업이 `done`이 아닐 때:

- `blocked`인데 그 작업이 파일을 바꿨으면 검증 작업을 진행하고, 검증 지시에 "구현 작업이 다음 이유로 일부만 끝남"을 넣는다.
- 바뀐 파일이 없거나 `error`·`stopped`이면 지금처럼 검증을 보류한다. 보류 안내 문구에 이유를 함께 적는다.

### 5. 완료율 계산 `GET /api/metrics`

`lib/run-metrics.js`의 순수 함수가 방 목록에서 계산한다. 데모 방은 뺀다.

- `byDay[]`: 날짜(로컬 시간), 실행 수, `done`·`partial`·`stopped`·`error` 수.
- `causes[]`: 완료하지 못한 작업을 `reason`(없으면 `unclassified`)과 `failure.kind`로 묶은 건수.
- `byAction[]`: 실행 방식별 건수와 걸린 시간 중앙값(분).
- `byAgent[]`: 에이전트별 참여 실행 수, 작업 상태별 수.
- `retries`: 완료하지 못한 실행 바로 다음에 같은 방에서 `resume`이 온 횟수.
- 기간은 `?days=`로 받고 기본 14일이다. 메시지 본문이나 요청문은 응답에 넣지 않는다.

## 작업 나누기

| 세션 | 맡은 일 | 주로 고치는 파일 | 미리보기 포트 |
| --- | --- | --- | --- |
| A 권한 요청·막힘 이유 | 규칙 1~4 | `lib/collab-protocol.js`, `lib/turn-protocol-mcp.js`, `lib/quorum-mcp.js`, `lib/collaboration.js`, `lib/providers.js`, `lib/turn-policy.js`, 승인 카드 화면 | 4397 |
| B 완료율 화면 | 규칙 5 | 새 `lib/run-metrics.js`, 새 `public/metrics-ui.js`, `public/diagnostics-ui.js`, `server.js`의 경로 한 곳 | 4398 |

두 세션이 함께 건드리는 `server.js`, `public/app.js`, `public/styles.css`, `public/index.html`은 필요한 곳만 좁게 고친다. B는 A가 만드는 `reason`이 아직 없어도 동작해야 한다.

## 작업 사본 기록

| 세션 | 경로 | 브랜치 | 기준 커밋 | 담당 세션 | 정리 조건 |
| --- | --- | --- | --- | --- | --- |
| A 권한 요청·막힘 이유 | `.claude/worktrees/p6-permission-request-8b977f` | `feature/p6-permission-request-8b977f` | `bd60d77` | perm-request-2(앱 관리) | `main`에 합친 뒤 사용자 확인을 받고 앱 도구로 세션 보관 |
| B 완료율 화면 | `.claude/worktrees/p6-run-metrics-41d6f8` | `feature/p6-run-metrics-41d6f8` | `bd60d77` | run-metrics-2(앱 관리) | `main`에 합친 뒤 사용자 확인을 받고 앱 도구로 세션 보관 |

## 진행 기록

- 2026-12-11: 실패 분석을 마치고 이 문서를 만들었다.
- 2026-12-11: 두 세션의 첫 시작은 디스크 여유 부족(4.7GB, 앱 요구 5.4GB)으로 실패했다. 실패한 세션에는 작업 사본도 브랜치도 없었다. 사용자 지시로 쓰지 않는 캐시(Go 모듈·빌드, npx, bun, Gradle, cargo 레지스트리, gh, opencode, Homebrew, Antigravity·Unity·UnityHub·hardhat 캐시)를 지워 약 2.6GB를 확보한 뒤 다시 시작했다.
- 2026-12-11: 읽기 전용 보안 점검이 끝났다(치명 2, 높음 3, 중간 4, 낮음 4). 치명 1은 로컬 `/api/*` 무인증과 샌드박스의 localhost 허용, 치명 2는 `.mcp.json` 무승인 실행이다. 세션 A에는 승인을 바꾸는 새 HTTP 쓰기 경로를 만들지 말라고 지시했다. 수정 세션은 아직 시작하지 않았다.
