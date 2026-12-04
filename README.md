<p align="center">
  <img src="docs/assets/logo.png" alt="Quorum Studio Logo" width="128" height="128" />
</p>

<h1 align="center">Quorum Studio</h1>

<p align="center">
  <strong>Antigravity · Claude Code · Codex</strong>를 하나의 로컬 워크스페이스에서 함께 지휘하는 멀티에이전트 협업 스튜디오
</p>

<p align="center">
  <code>v0.3.0</code> · Node.js ≥ 22 ESM · Zero-Build Frontend · Strict CSP · Local-First
</p>

---

## 주요 기능

- **3개 AI 에이전트 실시간 협업**
  - **Antigravity (`agy acp`)**, **Claude Code (`claude -p`)**, **Codex (`codex app-server`)** 를 한 채팅방에 모아 논의·배정·실행을 오케스트레이션합니다.
  - `@멘션`으로 특정 에이전트만 호출하거나, 진행자가 여러 참여자의 의견을 모아 결론과 실행 계획을 정리합니다.
- **자동 모드 (Auto Coordinator)**
  - 메시지를 보낼 때마다 모드를 고를 필요 없이, 진행자가 요청 의도와 방 상태를 보고 `직접 답변(answer)` / `의견 조회(consult)` / `바로 작업(work)` / `팀 협업(team)` / `계획 제안(plan)` / `세션 이어가기(resume)` / `질문(ask)` 중 최적의 흐름을 고릅니다.
- **macOS 네이티브 Computer Use (전 에이전트 지원)**
  - 코덱·클로·안티 **세 에이전트 모두** Quorum 자체 macOS 네이티브 엔진(`CoreGraphics` + `screencapture` + Swift `CGEvent` 헬퍼)을 통해 실제 Mac 화면을 보고 클릭·드래그·한국어/영문 타이핑·단축키·스크롤·앱 전환을 수행할 수 있습니다.
  - 민감한 앱(Keychain Access·암호)과 Quorum 자체 포트는 차단되며, 제어할 앱이 바뀔 때마다 채팅 카드에서 **사용자 승인**을 받은 뒤 동작합니다.
- **로컬 웹 화면 캡처 (`quorum_screenshot`)**
  - 에이전트가 수정한 `localhost` 개발 서버를 데스크톱·모바일 해상도·전체 페이지로 즉시 캡처하고, 대화 안에 썸네일과 확대 모달로 표시합니다.
- **하위 작업 세션 · Git Worktree · Diff 검사**
  - 작업마다 독립된 CLI 세션을 유지하며 실행 전후 Git 변경 파일과 라인 단위 Diff를 오른쪽 패널·스플릿 화면에서 바로 확인할 수 있습니다.
- **방 상태 보드 & `⌘K` 커맨드 팔레트**
  - 진행자가 `시킨 일 · 끝난 것 · 다음 할 일 · 막힌 것`을 자동 요약하며, `⌘K`로 모든 방·실행 이력·변경 파일·메시지를 즉시 검색할 수 있습니다.
- **다중 계정 프로필 & 로컬 데이터 복구**
  - Claude(`CLAUDE_CONFIG_DIR`)·Codex(`CODEX_HOME`) 계정을 프로필별로 나누어 전환하고 사용량을 조회합니다.
  - 모든 대화와 세션 ID는 SHA-256 체크섬 검증 및 원자적 쓰기(`rooms.json`) + 자동 백업 회전으로 보호됩니다.
- **PWA 설치형 웹 앱 & Strict CSP**
  - 빌드 과정 없이 바닐라 ESM으로 동작하며 Chrome **앱으로 설치** 및 Safari **Dock에 추가**를 지원합니다.

---

## 요구 사항

- **Node.js `>= 22`**
- 아래 CLI 중 하나 이상 설치 및 로그인:
  - Claude Code (`claude auth login`)
  - Codex (`codex login`)
  - Antigravity (`agy acp --login`)
- *(선택)* macOS **네이티브 Computer Use** 사용 시:
  - macOS + Xcode Command Line Tools (`swiftc`)
  - 서버를 실행하는 바이너리(예: `/opt/homebrew/bin/node` 또는 터미널 앱)에 macOS **시스템 설정 → 개인정보 보호 및 보안**의 **손쉬운 사용** 및 **화면 및 시스템 오디오 녹음** 권한 허용

---

## 빠른 시작

```sh
git clone https://github.com/gwkim92/quorum-studio.git
cd quorum-studio
npm ci
npm start
```

브라우저에서 **`http://127.0.0.1:4387`** 을 엽니다. (보안상 로컬 루프백 주소 `127.0.0.1` / `localhost` 요청만 허용합니다.)

---

## 환경 변수

| 변수명 | 기본값 | 설명 |
| --- | --- | --- |
| `PORT` | `4387` | Quorum HTTP 서버 포트 |
| `QUORUM_DATA_DIR` | `./.data` | 방 데이터(`rooms.json`), 백업, 첨부, 캡처 저장 폴더 (`HABLYU_DATA_DIR` 호환) |
| `QUORUM_TURN_TIMEOUT` | `7200000` (2시간) | 에이전트 턴 최대 실행 시간(ms) (`HABLYU_TURN_TIMEOUT` 호환) |
| `CLAUDE_BIN` | `claude` | Claude Code CLI 실행 경로 |
| `CODEX_BIN` | `codex` | Codex CLI 실행 경로 |
| `AGY_BIN` | `agy` | Antigravity CLI 실행 경로 |
| `QUORUM_CHROME_BIN` | macOS Chrome | `quorum_screenshot`에 사용할 Chrome 바이너리 경로 |

---

## 프로젝트 구조

```text
server.js                      # HTTP/SSE 서버, 정적 파일, API 및 캡처/컴퓨터 라우팅
lib/
  collaboration.js             # 자동 진행자(auto), 논의·팀·계획·작업 오케스트레이션
  computer-use.js              # macOS 네이티브 Computer Use 서비스·검증·좌표 변환
  computer-use-helper.swift    # Swift CGEvent / CoreGraphics 네이티브 입력·리사이즈 CLI
  quorum-mcp.js                # 3개 CLI 공통 stdio MCP 브리지
  screen-capture.js            # 로컬 웹 headless Chrome 캡처 서비스 (quorum_screenshot)
  providers.js                 # Antigravity · Claude Code · Codex 어댑터 및 격리 설정
  provider-activity.js         # 실시간 활동 상태 및 도구 타임라인 추출
  accounts.js / usage.js       # 다중 계정 프로필 및 사용량 파싱
  store.js                     # 원자적 JSON 저장, SHA-256 체크섬 백업 및 자동 복구
  project-changes.js           # Git 상태·Worktree·Diff 비교
public/
  index.html                   # Strict CSP 앱 셸 & PWA 매니페스트 링크
  app.js                       # 제로 빌드 UI 컨트롤러, SSE 스트림, 패널/스플릿 뷰
  markdown.js / markdown-text.js # 마크다운·코드 복사·파일 참조 칩·하이라이트
  styles.css                   # 다크/라이트 테마 토큰 및 반응형 스타일
scripts/
  data.js                      # 백업 무결성 검증 및 복원 CLI
  make-icons.js                # PWA 아이콘 생성 유틸리티
test/                          # Node 내장 테스트 스위트 (`npm test`)
```

---

## 데이터 검증 및 복구 CLI

```sh
# 백업 JSON 체크섬 검증
node scripts/data.js verify /path/to/backup.json

# 빈 데이터 폴더로 안전 복원 후 별도 포트로 확인
node scripts/data.js restore /path/to/backup.json /path/to/restored-data
QUORUM_DATA_DIR=/path/to/restored-data PORT=4389 npm start
```

---

## 테스트 및 버전 관리

```sh
# 전체 단위·통합 테스트 실행 (기존 라이브 데이터와 격리해 실행 권장)
D=$(mktemp -d)
env -u HABLYU_DATA_DIR QUORUM_DATA_DIR="$D" PORT=0 npm test
rm -rf "$D"
```

변경 이력은 [CHANGELOG.md](CHANGELOG.md)에서 관리합니다.
