# 에이전트 계정 프로필

에이전트(안티·클로·코덱)마다 계정을 여러 개 등록해 두고 앱 안에서 바꿔 쓰는 기능의 설계 기록이다.
앱은 비밀번호·토큰을 입력받거나 저장하지 않는다. 계정은 CLI의 **설정 폴더**로 나누고, 로그인은 사용자가 터미널에서 직접 한다.

## 1. 조사 근거 (2026-12-03, 이 컴퓨터에 설치된 버전)

| 에이전트 | CLI 버전 | 설정 폴더 변수 | 계정 분리 | 이번 지원 |
|---|---|---|---|---|
| 클로 | Claude Code 2.1.327 | `CLAUDE_CONFIG_DIR` | 폴더마다 로그인·세션 기록이 따로 유지됨 | 지원 |
| 코덱 | codex-cli 0.171.0-alpha.13.2 | `CODEX_HOME` | 폴더마다 설정·인증·세션이 따로 유지됨 | 지원 |
| 안티 | agy 1.5.22 | 없음 | 확인되지 않음 | 미지원 |

### 클로 (Claude Code)

- 공식 문서 `https://code.claude.com/docs/en/env-vars`: `CLAUDE_CONFIG_DIR`는 기본 `~/.claude` 대신 설정 폴더를 바꾸며, 설정·세션 기록·플러그인이 그 아래에 저장된다.
- 공식 문서 `https://code.claude.com/docs/en/iam`의 "Log in with multiple accounts": 계정마다 설정 폴더를 따로 주라고 안내하고, 폴더마다 설정·세션 기록·claude.ai 로그인 또는 API 키가 따로 있다고 적는다.
- 같은 문서의 "Credential management": macOS에서는 자격 증명을 키체인에 두며, `CLAUDE_CONFIG_DIR`를 지정하면 키체인 항목도 그 폴더에 묶인다. 예외로 API 키 없는 Console 로그인은 설정 폴더 밖에 저장돼 폴더로 나뉘지 않는다.
- 설치된 실행 파일(`~/.local/share/claude/versions/2.1.327`)의 문자열에서도 확인했다. 키체인 서비스 이름을 만드는 함수가 `CLAUDE_CONFIG_DIR`가 있으면 이름 끝에 `-` + 폴더 경로 SHA-256 앞 8자리를 붙인다(`Claude Code…-credentials-xxxxxxxx`). 없으면 붙이지 않는다. 즉 기본 계정의 키체인 항목과 겹치지 않는다.
- 세션 기록: `https://code.claude.com/docs/en/sessions` — `<설정 폴더>/projects/<작업 폴더>/<세션 ID>.jsonl`. 따라서 다른 설정 폴더에서는 기존 세션 ID로 이어가기(`--resume`)가 실패한다.
- 실측(읽기 전용): 빈 임시 폴더를 `CLAUDE_CONFIG_DIR`로 주고 `claude auth status --json`을 실행하면 `"loggedIn": false`, `"authMethod": "none"`이 나오고 `configDirectory`·`projectsDirectory`가 그 폴더를 가리킨다. 폴더에는 `.claude.json`, `backups/`만 생겼다.
- 로그인: 문서상 브라우저 창을 열고, 경우에 따라 터미널에 코드를 붙여 넣으라고 한다. 즉 터미널이 필요하므로 앱 안 `로그인 시작` 버튼은 만들지 않는다.

### 코덱 (Codex CLI)

- 공식 문서 `https://learn.chatgpt.com/docs/config-file/environment-variables`(구 developers.openai.com/codex): `CODEX_HOME`은 설정·인증·로그·세션을 포함한 Codex 상태의 루트이며 기본 `~/.codex`, 지정하면 폴더가 이미 있어야 한다.
- 공식 문서 `https://learn.chatgpt.com/docs/auth`: 자격 증명은 `CODEX_HOME`의 `auth.json` 또는 OS 자격 증명 저장소에 둔다(`cli_auth_credentials_store` = file | keyring | auto | ephemeral). 기본값은 문서에서 확정하지 못했다. keyring 모드에서 항목 이름이 폴더별로 나뉘는지도 문서로는 확인하지 못했다(아래 "알려진 한계").
- 세션: 같은 문서가 세션을 `CODEX_HOME` 아래에 둔다고 적는다. 따라서 다른 `CODEX_HOME`에서는 기존 스레드 ID로 `thread/resume`가 실패한다.
- 실측(읽기 전용): 빈 임시 폴더를 `CODEX_HOME`으로 주고 `codex login status`를 실행하면 `Not logged in`(종료 코드 1). 폴더에는 `tmp/`만 생겼다.
- 로그인: `codex login`은 브라우저 흐름이 기본이고, `--device-auth`(베타)가 있다. 앱 안 버튼은 만들지 않는다.

### 안티 (Antigravity CLI `agy`)

- `agy --help`(1.5.22)에 설정 폴더·프로필 옵션이 없다. 플래그는 `--add-dir`, `--model`, `--settings`(그 세션에만 쓰는 설정 값) 등뿐이다.
- 공식 문서 `https://antigravity.google/docs/cli/reference`: 설정 위치는 `~/.gemini/antigravity-cli/settings.json` 하나이고 바꾸는 방법이 없다. 환경 변수는 `GEMINI_API_KEY`, `AGY_ADC_AUTH` 등 인증 방식 변수뿐이다.
- `https://antigravity.google/docs/install?tab=cli`: 로그인 토큰을 OS 키링에 둔다. 키링 항목을 폴더별로 나누는 방법은 문서에 없다.
- 실행 파일 문자열에서도 `~/.gemini/…` 고정 경로만 보였고 설정 폴더 환경 변수는 찾지 못했다.
- 결론: `HOME`을 바꾸는 우회는 git·키체인·다른 도구까지 흔들 수 있어 쓰지 않는다. 화면에 "이 CLI는 계정 전환을 지원하지 않습니다"와 이유를 보인다.

## 2. 데이터 형식

### `accounts.json` (데이터 폴더, `rooms.json`과 별도)

```json
{
  "version": 1,
  "agents": {
    "claude": {
      "active": "k3f9a1c2",
      "profiles": [
        { "id": "k3f9a1c2", "name": "회사", "dir": "/…/accounts/claude/k3f9a1c2", "managed": true, "createdAt": "2026-12-03T…Z" }
      ]
    },
    "codex": { "active": "default", "profiles": [] }
  }
}
```

- `기본` 프로필(id `default`)은 파일에 쓰지 않는다. 지금 쓰는 설정 그대로이며 환경 변수를 더하지 않는다.
- `managed: true`는 앱이 `accounts/<agent>/<id>/`에 만든 폴더, `false`는 사용자가 지정한 기존 폴더다.
- 이메일·토큰은 저장하지 않는다. 계정 표시는 그때그때 CLI 상태 명령에서 읽는다.
- 쓰기: 임시 파일 → fsync → rename(`rooms.json`과 같은 원자적 쓰기).
- 읽기: 파일이 없으면 기본만 있는 상태. JSON이 깨졌거나 형식이 틀리면 원본을 `accounts-broken-<시각>.json`으로 옮겨 보존하고 기본만 있는 상태로 시작한다. 개별 항목이 틀리면 그 항목만 버린다. `active`가 없는 프로필을 가리키면 `default`로 본다. 서버는 죽지 않는다.
- 안티 항목은 읽어도 무시한다(미지원).

### 세션 ID 보관 (`rooms.json`, 덧붙이는 필드만)

기존 필드의 뜻은 바꾸지 않는다. **기존 필드 = `기본` 프로필의 세션**이다. 다른 프로필의 세션은 새 필드에 둔다.

| 위치 | `기본` 프로필 (기존) | 다른 프로필 (추가) |
|---|---|---|
| 방 공용 세션 | `room.sessions[agent]` | `room.accountSessions[agent][profileId]` |
| 작업 사본 협업 | `room.run.team.sessions[agent]` | `room.run.team.accountSessions[agent][profileId]` |
| 하위 작업 | `task.session` | `task.accountSessions[profileId]` |

- 프로필 개념이 없던 방은 그대로 읽히고, 그 세션은 `기본` 프로필의 것으로 쓰인다.
- 이전 버전 앱으로 되돌려도 기존 필드는 `기본` 프로필의 세션 그대로라 뜻이 어긋나지 않는다(새 필드는 무시된다).
- 계정을 바꿔도 어떤 세션 ID도 지우거나 덮어쓰지 않는다. 바뀐 프로필의 칸이 비어 있으면 그 계정에서 새 세션으로 시작하고, 원래 프로필로 돌아오면 원래 칸의 세션 ID로 이어간다.
- 새 세션에 대화 맥락을 넘기는 방식은 기존 흐름 그대로다. 하위 작업은 세션이 없으면 최근 대화를 프롬프트에 넣는다. 저장된 세션 ID가 그 계정에서 이어지지 않으면 기존 `세션 없음` 처리(`onSessionReset` 후 한 번 새 세션)가 **그 프로필의 칸만** 비운다.
- `세션 초기화`(사용자가 누름)는 그 에이전트의 모든 프로필 칸을 비운다. 초기화는 "이 대화를 새로 시작"이라는 뜻이라 계정을 바꿔 돌아왔을 때 옛 세션이 살아나지 않게 했다.
- 폴더를 나중에 붙일 때(`previousSessions`로 옮기는 흐름) `accountSessions`도 같은 기록 항목에 옮겨 보관하고 비운다.

## 3. 환경 변수 적용 지점

`lib/providers.js`의 모든 CLI 실행은 에이전트별 환경을 받는다.

- 활성 프로필이 `기본`이 아니면: 클로 `CLAUDE_CONFIG_DIR=<dir>`, 코덱 `CODEX_HOME=<dir>`를 더한다.
- 적용되는 실행: 버전 확인, 로그인 상태(`claude auth status --json`, `codex login status`), 계정·사용량 조회(Claude `get_usage`, Codex `account/read`·`account/rateLimits/read`·`config/read`), 코덱 컴퓨터 사용 확인(`codex mcp get`), 실제 턴(`claude -p`, `codex app-server`).
- 다른 에이전트의 실행에는 섞이지 않는다. 에이전트마다 따로 만든 환경 객체를 쓰고 공용 `env`는 바꾸지 않는다.
- 실행 중 턴은 시작할 때 잡은 프로필로 끝까지 간다.

## 4. API

모두 기존 변경 API와 같은 Origin 검사·JSON 본문(48KB 제한)·입력 검증을 거친다.

| 요청 | 본문 | 결과 |
|---|---|---|
| `GET /api/accounts` | — | 에이전트별 `supported`, `reason`, `active`, `profiles` |
| `POST /api/accounts/<agent>/profiles` | `{ name, dir? }` | 201, 추가된 프로필. `dir`이 없으면 앱이 폴더를 만든다 |
| `POST /api/accounts/<agent>/profiles/<id>/rename` | `{ name }` | 200 |
| `POST /api/accounts/<agent>/profiles/<id>/delete` | `{}` | 200, 목록에서만 빼고 폴더 경로를 돌려준다 |

변경 응답에는 바뀐 뒤의 전체 목록(`accounts`)이 함께 온다.
| `POST /api/accounts/<agent>/activate` | `{ profileId }` | 200 |

- 이름: 앞뒤 공백 제거 후 1~32자, 제어 문자 금지, 같은 에이전트 안에서 대소문자 무시 중복 금지, `기본` 금지.
- 경로(`dir`): 1~1024자, 제어 문자 금지, `~/`만 펼침, 절대 경로, 실제 경로(`realpath`)로 바꿔 존재·폴더 확인. 홈 폴더 아래(홈 자체 제외)여야 한다. 기본 설정 폴더(`~/.claude`, `~/.codex`)와 그 안, 앱 폴더, 데이터 폴더(앱이 만든 `accounts/` 제외), 다른 프로필이 쓰는 폴더는 거부한다.
- `default`는 이름 변경·삭제 불가(400). 활성 프로필은 삭제 불가(409).
- 그 에이전트가 어느 방에서든 실행 중이면 전환·삭제는 409와 이유를 돌려준다. 추가·이름 변경은 실행 중에도 허용한다(실행 환경을 바꾸지 않음). 실행 중 판단: 진행 중인 실행의 참여자 목록에 있거나, 진행 중인 방의 하위 작업이 그 에이전트로 대기·실행 중일 때.
- 안티에 대한 변경 요청은 400("이 CLI는 계정 전환을 지원하지 않습니다").
- `GET /api/connections`의 에이전트 항목에 `profile`(활성 `{ id, name }`), `profiles`(`{ id, name, dir, managed, loginCommand, loggedIn? }`), `accountSwitch`(`{ supported, reason? , overrides? }`)를 덧붙인다. 비활성 프로필의 `loggedIn`은 `details=yes`일 때만 확인한다. `loggedIn`이 `true`·`false`면 확인 결과, `null`이면 확인을 시도했지만 실패, 필드가 없으면 아직 확인 전이다. `GET /api/accounts`의 에이전트 항목에도 `overrides`가 있다. 변경 API가 성공하면 연결 캐시를 비운다.

## 5. 화면

`에이전트 연결 · 사용량` 창의 에이전트 칸마다 `계정` 영역을 둔다.

- 지금 프로필 이름과 계정(이메일 등)을 보인다.
- `계정 바꾸기·관리` 펼침 안에 프로필 목록. 프로필마다 `이 계정 쓰기`(전환) 버튼 — 화살표 키로 선택만 옮겨도 전환되는 라디오 대신 명시적인 버튼을 썼다. 로그인 안 된 프로필을 고르면 바로 바꾸지 않고 로그인 명령·복사 버튼·`상태 다시 확인`·`그래도 전환`을 먼저 보인다.
- 전환 후 한 번: "기존 대화는 이 계정에서 새 세션으로 이어집니다. 원래 계정으로 돌아오면 이전 세션을 다시 씁니다."
- `계정 추가`(이름, 선택 사항 폴더 경로), 프로필마다 `이름 바꾸기`·`삭제`. 삭제 후 폴더 경로를 안내한다. 추가 양식에 "앱이 만드는 새 폴더는 비어 있어 기본 계정의 개인 설정·MCP 서버·플러그인이 따라오지 않습니다."를 보인다.
- 로그인 상태 표시: 확인 전이거나 확인 중이면 `확인 중`, 확인을 시도했는데 실패했으면 `로그인 확인 못 함`, CLI가 없으면 `CLI 설치 필요`.
- 기본이 아닌 계정은 로그인됨이 확인된 경우만 빼고 처음부터(추가 직후 포함) 로그인 명령·`명령 복사`·`상태 다시 확인`을 보인다. 기본 계정은 로그인 필요가 확인됐을 때만 보인다.

### 로그인보다 앞서는 인증 변수 경고

앱 프로세스에 아래 변수가 비어 있지 않게 설정돼 있으면 그 에이전트의 계정 칸에 "환경 변수 ○○가 설정돼 있어 계정을 바꿔도 같은 로그인을 씁니다."를 보인다. API에는 변수 **이름만** 넣고 값은 넣지 않는다. 변수를 지우거나 덮어쓰지 않는다.

| 에이전트 | 경고하는 변수 | 근거 |
|---|---|---|
| 클로 | `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_API_KEY`, `CLAUDE_CODE_OAUTH_TOKEN` | `https://code.claude.com/docs/en/iam` "Authentication precedence": 세 변수 모두 `/login` 구독 로그인보다 앞선다. `ANTHROPIC_API_KEY`는 `-p`에서 항상 쓰인다(env-vars 문서도 같음). |
| 코덱 | 없음 | `https://learn.chatgpt.com/docs/config-file/environment-variables`: `CODEX_API_KEY`는 exec·review·SDK·원격 exec-server용으로만 적혀 있고 앱이 쓰는 app-server는 해당하지 않으며, 저장된 로그인과의 우선순위도 적혀 있지 않다. `OPENAI_API_KEY`는 Codex 환경 변수로 나오지 않고 `codex login --with-api-key`로 넣는 예로만 나온다. 확인되지 않아 경고하지 않는다. |

클로 문서의 우선순위 1위인 클라우드 공급자 변수(`CLAUDE_CODE_USE_BEDROCK` 등)와 `apiKeyHelper` 설정은 이번 경고에 넣지 않았다(인증 값 변수가 아니고 설정 파일에도 있을 수 있음).
- 전환 직후 연결 정보를 새로 읽어 상단 바·로스터를 새 계정 기준으로 다시 그린다.
- 로스터·작업 화면의 `세션 초기화` 버튼은 어느 프로필에든 세션이 있으면 보인다(초기화가 모든 프로필 칸을 비우므로).
- 변경 API가 돌려준 프로필 목록을 바로 반영하고, 계정을 바꿨으면 새 연결 정보를 받을 때까지 이전 계정의 이메일·사용량을 숨긴다.

## 6. 알려진 한계

- 새 프로필 폴더는 비어 있다. 개인 지침(CLAUDE.md 등), MCP·플러그인·스킬, Codex `config.toml`(기본 모델, 컴퓨터 사용 MCP 설정)은 옮겨지지 않는다. 필요하면 사용자가 직접 복사한다(인증 파일은 복사하지 말 것).
- 앱 프로세스 환경의 인증 변수는 설정 폴더보다 우선해 모든 프로필이 같은 인증을 쓸 수 있다. 앱은 이를 지우지 않고, 문서로 확인된 클로 변수만 화면에 경고한다(5절). 코덱은 우선순위가 문서로 확인되지 않아 경고하지 않는다.
- Claude의 API 키 없는 Console 로그인은 설정 폴더로 나뉘지 않는다(공식 문서).
- Codex를 `cli_auth_credentials_store = "keyring"`으로 쓰는 경우 항목이 폴더별로 나뉘는지 문서로 확인하지 못했다. 기본(파일) 저장에서는 `auth.json`이 폴더별로 따로 있다.
- 방의 문맥 사용량 표시(`room.contexts`)는 프로필별로 나누지 않는다. 전환 직후에는 이전 계정 세션의 값이 보일 수 있고, 다음 턴에서 갱신된다.
- 안티는 지원하지 않는다.
- 실제 두 번째 계정으로 로그인해 전환·이어가기를 끝까지 확인하지는 않았다(사용자 계정 필요). 가짜 CLI로 환경 변수 전달과 세션 보존만 시험했다.

## 7. 선택 사항 제안 (이번에 구현하지 않음)

- `로그인 시작` 버튼: Claude는 브라우저 + 터미널 붙여 넣기, Codex는 브라우저 또는 `--device-auth`가 필요해 TTY 없이 끝난다고 문서로 확인되지 않았다. 확인되면 Codex `--device-auth` 코드 표시 방식부터 검토한다.
