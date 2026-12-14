# Rust 전환 1~5차 개발

1차는 응답 재생과 저장 형식 호환성, 2차는 세 에이전트의 CLI 실행과 세션 연결, 3차는 작업 배정·계획 실행·검증·복구 판단을 다룬다. 4차에서는 개발 서버의 세션 기록, SQLite 갱신, 백업과 복원을 Rust로 옮겼다. 5차에서는 Rust가 브라우저와 CLI의 HTTP 연결을 받고 정적 파일과 실시간 이벤트를 전송한다. 일반 앱과 `npm start`, 기존 Node.js 테스트는 계속 Rust 없이 실행된다.

## 검사 방법

macOS 또는 Linux의 별도 개발 사본에서 Node.js 22 이상과 Rust 1.86 이상을 사용한다. 함께 제공되는 SQLite를 빌드하려면 C 컴파일러가 필요하다. 아래 검사는 실행 중인 서버와 실제 에이전트에 연결하지 않는다. 처음 빌드할 때는 Cargo가 잠금 파일에 명시된 의존성을 내려받는다.

```sh
npm ci
env -u QUORUM_DATA_DIR -u HABLYU_DATA_DIR npm run test:rust
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
```

`npm run test:rust`는 Rust 단위·통합 테스트, [기존 JavaScript 구현과의 비교](../scripts/rust-compat.mjs), [모의 CLI 실행 검사](../scripts/rust-provider-checks.mjs), [작업 엔진 비교](../scripts/rust-workflow-parity.mjs), [저장소 호환성](../scripts/rust-storage-compat.mjs), [강제 종료와 복구](../scripts/rust-storage-checks.mjs), 세션 시나리오를 검사한다. HTTP 검사에서는 모의 Codex가 계획을 세우고, 모의 Claude가 임시 파일을 쓰고, 모의 Antigravity가 내용을 다시 읽고 검증한다. 이후 개발용 세션을 다시 열고 백업을 새 폴더에 복원해 결과를 확인한다.

`env -u QUORUM_DATA_DIR -u HABLYU_DATA_DIR npm run test:rust:sessions`로 기존 [자동 작업](../test/session-autonomy.test.js)과 [실행·복구](../test/workflow-engine.test.js) 시나리오만 Rust 작업 엔진과 저장소를 함께 사용해 재실행할 수도 있다. 이때 쓰는 `QUORUM_TEST_RUST_WORKFLOW`는 테스트 코드에서만 읽는다. 일반 앱 회귀 검사는 `env -u QUORUM_DATA_DIR -u HABLYU_DATA_DIR npm test`로 별도 실행한다.

| 구성 요소 | 검사하는 동작 | 비교 기준 |
| --- | --- | --- |
| [quorum-wire](../crates/quorum-wire/src/lib.rs) | Codex, Claude Code, Antigravity 응답의 본문, 모델, 사용량, 이벤트 수와 Claude 최종 결과 | [기존 응답 처리](../lib/provider-wire.js)와 [테스트 기록](../test/fixtures/replay) |
| [quorum-store](../crates/quorum-store/src/lib.rs) | v1 저장 파일과 백업의 구조, 버전, SHA-256, 직렬화 | [기존 저장·복원 코드](../lib/store.js) |
| [quorum-compat](../crates/quorum-compat/src/main.rs) | 표준 입력을 받아 결과를 JSON으로 출력하는 개발 도구 | 입력 오류 시 종료 코드 1, 원문을 제외한 오류 메시지 |
| [quorum-runtime](../crates/quorum-runtime/src/main.rs) | CLI 실행과 정리, 세션 열기와 재개, 표준 입출력 중계 | [기존 실행기](../lib/providers.js)와 [모의 CLI](../scripts/fixtures/provider-cli.mjs) |
| [quorum-workflow](../crates/quorum-workflow/src/lib.rs) | 담당자, 실행 순서와 대기 조건, 검증 및 복구 판단 | [작업 실행](../lib/workflow-execution.js), [담당자 배정](../lib/workflow-routing.js), [복구](../lib/project-recovery.js) |
| [quorum-storage](../crates/quorum-storage/src/lib.rs) | 세션 저장, SQLite 갱신과 이벤트 재생, 중단된 응답 복구, 백업 검증과 복원 | [파일 저장소](../lib/store.js), [SQLite 저장소](../lib/sqlite-store.js) |
| [quorum-http](../crates/quorum-http/src/main.rs) | 로컬 HTTP 연결, 정적 파일 제공, 요청 전달, SSE 전송, 종료 처리 | [서버](../server.js), [HTTP 통합 검사](../scripts/rust-http-checks.mjs) |

## 설치판 실행

설치판은 Node.js와 함께 실행할 네 개의 Rust 빌드 결과를 `target/release`에 둔다. 소스와 같은 버전으로 빌드한다. 설치판 실행 명령은 Cargo를 호출하지 않는다.

```sh
npm run build:rust
npm run start:rust
```

`node server.js --rust-app`은 기존 `PORT`(기본 4387), 데이터 경로, 인증 설정과 예약 실행 설정을 유지한다. 별도 배포 폴더를 사용할 때는 `QUORUM_DATA_DIR`을 기존 데이터의 절대 경로로 지정한다. 경로가 달라지면 인증 범위도 달라진다. 같은 데이터로 서버 두 개를 열지 않는다. 먼저 [배포와 복구 절차](project-release.md)에 따라 작업 상태와 백업을 확인하고 기존 서버를 종료한다. 실행 파일이나 라이브러리를 불러올 수 없으면 시작을 중단한다.

기존 `npm start`는 Node.js로 실행된다. [설치판 검사](../scripts/rust-installed-checks.mjs)는 별도의 포트와 임시 저장소를 사용해 재시작 후 주소와 세션이 유지되는지 점검한다.

## 개발 서버

`npm run dev:rust`는 [개발용 설정](../scripts/rust-dev.mjs)으로 Rust HTTP 서버, 실행기, 작업 엔진, 저장소를 빌드하고 `127.0.0.1`의 임의 포트에 서버를 연다. 기본값은 새 임시 폴더다. 기존 데이터와 인증 폴더 경로는 무시한다. 예약 실행, 시스템 알림, 잠자기 방지 기능은 꺼진다.

터미널에 주소, 저장 위치와 재개 명령이 표시된다. 이전 개발 서버를 종료한 뒤 같은 사용자와 임시 폴더 환경에서 출력된 명령을 실행한다. `--resume`은 해당 개발 서버가 만든 폴더의 ID만 받는다. 운영체제가 임시 폴더를 지울 수 있으므로 보관할 기록은 별도로 백업한다. `--restore`는 백업을 새 임시 폴더에 복원한 뒤 서버를 연다.

```sh
# 표시된 개발 ID 또는 백업 사본의 경로를 사용한다.
npm run dev:rust -- --resume quorum-rust-dev-Ab12Cd
npm run dev:rust -- --restore ./backup.json
```

**개발 서버에서 보낸 요청은 설치된 CLI와 계정을 실제로 사용하며, 권한에 따라 선택한 프로젝트에 파일을 쓸 수 있다.** 별도 프로젝트 사본에서만 시험한다. 실제 계정 로그인, 유료 호출, 외부 MCP 연동은 모의 테스트 범위에 포함되지 않는다.

## 5차 HTTP 연결과 실시간 이벤트

[실행 코드](../lib/rust-http.js)가 Rust 서버를 별도 프로세스로 시작한다. 브라우저와 MCP가 사용하는 TCP 포트는 Rust가 하나만 연다. Node.js는 임시 폴더 안의 전용 Unix 소켓에서 요청을 받는다. 프로세스 사이의 인증값은 시작할 때 표준 입력으로 전달한다. 앱의 데이터 잠금과 초기화가 끝나야 HTTP 요청을 처리한다.

- **화면과 정적 파일**은 시작할 때 [공개 경로 목록](../server.js)에서 읽어 둔다. 로컬 GET 요청이 정확히 일치하면 Rust가 버전이 붙은 HTML, 스크립트, 스타일과 아이콘을 직접 보낸다. 개발 중 이 파일들을 수정했다면 개발 서버를 다시 시작해 반영한다.
- **API와 원격 접속**은 Node.js가 기존 로그인, 페어링, 작업 권한과 MCP 토큰을 검사한다. Rust는 원래 Host, Origin, 프록시 헤더와 HTTP 버전을 보존한다. 본문은 최대 9 MiB이며 각 API의 더 작은 한도도 유지된다. 첨부 파일과 영상 응답은 요청한 범위와 상태 코드를 유지한 채 나눠 보낸다.
- **실시간 이벤트**는 Node.js가 구독 대상과 `Last-Event-ID`에 따른 재생 범위를 정하고, [Rust](../crates/quorum-http/src/events.rs)가 SSE 형식으로 변환해 보낸다. 대기 중에는 20초마다 연결 확인 이벤트를 보낸다. 브라우저 연결이 끊기면 대응하는 내부 연결도 닫는다.
- **종료와 오류** 처리 시에는 호스트가 강제로 종료돼도 표준 입력이 닫히면 Rust가 포트를 반납한다. Rust 프로세스가 예기치 않게 종료되면 개발 서버도 정리한다. 내부 연결이 실패한 요청은 중복 실행을 막기 위해 자동으로 다시 보내지 않는다.

개발 서버 응답의 `x-quorum-transport: rust`는 Rust를 거친 요청을, `x-quorum-asset: rust`는 Rust가 직접 제공한 정적 파일을 표시한다. 이 표시는 인증에 사용하지 않는다.

아래 명령은 [HTTP 통합 검사](../scripts/rust-http-checks.mjs)만 실행한다. 임시 계정과 모의 원격 기기로 인증·페어링 해제, 실시간 변경·재연결, 첨부 이미지와 영상 구간 요청, 연결 종료를 확인한다. 외부 터널은 열지 않는다.

```sh
env -u QUORUM_DATA_DIR -u HABLYU_DATA_DIR node --test scripts/rust-http-checks.mjs
```

## 4차 저장과 복구

[Node.js 연결 코드](../lib/rust-storage.js)가 메모리의 세션 객체, 저장 상태 알림과 자동 백업 시점을 관리한다. [Rust 저장소](../crates/quorum-storage/src/bridge.rs)가 파일과 데이터베이스를 읽고 쓴다.

- **전체 저장**은 기존 v1 형식의 `rooms.json`을 기준으로 한다. 같은 폴더에서 임시 파일을 동기화한 뒤 원자적으로 교체한다. 저장이 실패하면 마지막으로 저장에 성공한 내용만 백업으로 내보낸다.
- **응답 수신 중**에는 SQLite의 WAL 모드로 변경된 세션을 기록한다. 재연결 시 재생할 이벤트는 세션별로 최근 200개까지 보관한다. SQLite를 열 수 없으면 JSON 파일로 저장을 계속한다.
- **강제 종료 후**에는 기본 기록과 SQLite 기록의 체크섬을 확인한다. 같은 세션과 실행에 속하고 기존 응답 뒤에 이어지는 본문만 복구한다. 권한, 작업 지시, 완료 여부는 SQLite에서 가져오지 않는다. 진행 중이던 작업은 중단으로 표시하고 완료한 단계와 재개 지점을 보존한다. 서버를 다시 열어도 작업을 자동으로 재전송하지 않는다.
- **자동 백업**은 전체 저장 시 한 시간 간격으로 시도한다. 내용이 같은 백업은 재사용하고, 새 백업은 SHA-256을 다시 확인한 뒤 최근 세 개를 남긴다. 손상된 백업을 포함한 저장 한도는 128 MiB다. 기본 파일이 손상되면 원본을 보존하고 가장 최근의 유효한 백업으로 복구한다. 지원하지 않는 버전은 덮어쓰지 않는다.

서버를 실행하지 않고도 백업 사본을 검증하거나 복원할 수 있다. 복원 대상은 새 폴더 또는 비어 있는 폴더여야 하며, 복원 중에는 `server.lock`으로 동시 쓰기를 막는다. 아래 명령에서 `--rust`를 생략하면 기존 Node.js 구현을 사용한다.

```sh
node scripts/data.js --rust verify ./backup.json
node scripts/data.js --rust restore ./backup.json ./restored-data
```

## 3차 작업 엔진

[Node.js 연결 코드](../lib/rust-workflow.js)는 Cargo가 만든 동적 라이브러리를 Node-API로 한 번 읽는다. 요청마다 계획과 실행 상태에서 필요한 값만 골라 `workflowV1`에 전달한다. 한 요청의 JSON 크기는 최대 8 MiB다. 대화 내용, 작업 지시문, 명령 문자열, 계정 인증값과 프로젝트 경로는 작업 엔진에 보내지 않는다. 개발 서버가 엔진을 불러오지 못하면 시작을 중단한다.

1. **담당자 배정**에서 연결·로그인·잔여량을 확인하고 같은 모델과 역할의 최근 30일 표본을 최대 30건 사용한다. 검증 단계가 먼저 적혀 있어도 선행 작업의 실제 담당자를 먼저 정한다. 가능한 경우 다른 참여자에게 검증을 맡기고 원래 표시 순서를 유지한다.
2. **실행 계획**에서 누락된 의존 관계와 순환을 거부하고, 필요한 최종 검증을 추가한다. 재개할 때는 완료한 단계와 별도 명령 검사를 작업 대기열에서 제외한다. 독립된 구현 단계 중 담당자가 다른 작업만 병렬 실행 대상으로 선택한다. 선행 작업이 막히면 해당 작업에 의존하는 단계가 기다린다.
3. **검증과 수정**에서 Node.js가 보고서의 판정 줄과 근거, 실패·생략 표현을 추출한다. Rust는 이 정보를 바탕으로 통과 여부를 정하고, 결함이 있으면 선행 구현 범위 안에서 수정 담당자와 재검증 대상을 고른다. 검증 명령이 실패하면 기본 두 번까지 수정을 시도하고 취소 시 중단한다.
4. **복구**에서는 저장된 단계를 기준으로 재개 위치와 담당자 후보를 정한다. 완료 단계와 명령 검사는 재배정할 수 없다. 작업 폴더가 섞였거나 미반영 변경이 남은 경우, 필수 검증 명령이 사라진 경우에는 재개를 보류한다. Node.js는 미리보기 승인 키와 권한을 확인하고 변경을 적용한다. 시작에 실패하면 원래 작업 목록을 복원한다.

Rust 작업 엔진은 상태를 저장하지 않는다. Node.js가 CLI 호출, Git 작업 사본 생성과 통합, 권한 확인, 명령 실행, 파일 검사, 화면 갱신을 조율하고 개발 서버에서는 Rust 저장소에 기록을 맡긴다. 이전 개발 기록은 `--resume`을 지정했을 때만 다시 연다.

## 2차 실행과 취소

- Node.js는 계정과 실행 파일 선택, 로그인·상태 확인, 권한 판단, MCP 설정, 응답 해석, 저장 시점, 시간 제한과 재시도 정책을 담당한다. [개발용 실행기](../lib/rust-process.js)는 신뢰하는 빌드의 절대 경로로만 선택한다. 세션 메시지나 프로젝트 설정으로 실행기를 바꿀 수 없다.
- 첫 JSONL 메시지에 프로토콜 버전 1, 에이전트 종류, CLI 절대 경로, 인수와 선택적 세션 ID를 담는다. 이후에는 RPC 메시지 또는 Claude 프롬프트 한 건을 보낸다. Claude의 입력만 닫고 취소용 호스트 연결은 유지한다. 로컬 서버 토큰과 저장 경로는 CLI 환경에 전달하지 않는다.
- Rust는 입력 한 줄을 32 MiB로 제한하고 양방향 대기열에 각각 최대 8건을 둔다. 표준 오류는 마지막 2,500자까지만 호스트에 돌려준다. 호스트 연결이 닫히거나 종료 신호가 오면 해당 CLI의 독립된 Unix 프로세스 그룹에 종료를 요청하고 1.2초가 지나도 남은 프로세스를 강제 종료한다.

### 세션 재개와 중복 실행 방지

- Rust가 `quorum/openSession`을 Codex 스레드 시작·재개 또는 Antigravity의 지원 기능에 맞는 ACP 요청으로 변환한다. 보관된 Codex 스레드는 보관 해제 후 한 번만 다시 연다. Claude는 시작할 때 검증한 ID를 `--resume`으로 전달한다.
- Codex와 Antigravity는 기존 세션이 열리기 전에 응답 없이 연결이 끊기면 같은 ID로 한 번 재연결한다. 만료된 세션의 재개가 거절되면 응답이 나오기 전에 한 번만 새로 시작한다. 요청이 전달된 뒤 연결이 끊기면 작업을 자동 재전송하지 않는다.
- 계정, 작업 폴더, 권한, 실행기 설정이 다른 연결은 분리한다. 일회성 MCP 토큰을 쓴 연결은 재사용하지 않는다. 대기 중인 연결의 이전 콜백을 분리하고 다른 세션 ID가 붙은 알림과 권한 요청을 차단한다.

## 기록 하나를 재생하기

```sh
cargo run --locked -q -p quorum-compat -- replay codex codex-thread-1 < test/fixtures/replay/codex-turn.jsonl
cargo run --locked -q -p quorum-compat -- replay claude < test/fixtures/replay/claude-turn.jsonl
cargo run --locked -q -p quorum-compat -- replay anti < test/fixtures/replay/anti-turn.jsonl
```

한 번에 한 턴의 UTF-8 JSONL을 입력한다. Codex는 지정한 스레드의 본문과 사용량만 반영하고 전체 입력의 이벤트 수를 센다. Claude의 `text`는 실시간 본문이며, 스트림이 없으면 일반 결과 문자열을 쓴다. 별도 `finalResult`는 최종 구조화 응답이 있으면 그 값을 보존한다. 응답 재생 결과에는 대화 내용이 포함될 수 있으므로 공유할 때는 공개 가능한 샘플을 사용한다.

## 저장 형식 검증

비교 테스트는 임시 폴더에 유니코드 메시지와 중단된 작업이 있는 세션을 만든다. Node가 만든 `rooms.json`과 백업을 Rust에서 검증하고, 다시 출력한 JSON이 원문과 바이트 단위로 일치하는지 확인한다. 기존 복원 코드로 새 임시 폴더에 열어 완료·권한 대기·선행 작업 대기 상태를 대조한다. 테스트가 끝나면 해당 폴더를 제거한다.

개별 검사에는 `quorum-compat store` 또는 `quorum-compat backup`의 표준 입력으로 테스트 사본을 전달한다. 기본 출력에는 세션 수만 포함된다. `--emit-json`은 모든 세션 내용을 출력하므로 자동 비교 전용으로 사용한다. 원본 파일에 출력을 덮어쓰지 않는다.

- 기존 체크섬은 JavaScript의 JSON 직렬화 결과로 계산된다. 숫자 모양의 키 순서, 일반 키의 삽입 순서, 부동소수점 표기를 모두 유지한다.
- `quorum-compat`는 재생 기록 8 MiB, 저장 데이터 128 MiB까지 읽고 v1 형식과 RFC 3339 백업 날짜를 검사한다. 개발 서버의 `quorum-storage`는 버전이 없는 예전 `rooms.json`도 검증한 뒤 v1으로 저장한다.

새 공급자 동작을 추가할 때는 개인정보와 계정 정보를 제거한 최소 기록으로 기존 처리기와 Rust 재생 결과를 먼저 비교한다. 같은 세션에서 양쪽 실행기를 동시에 호출하거나 같은 데이터 폴더에 쓰지 않는다.
