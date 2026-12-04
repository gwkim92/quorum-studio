# Changelog

All notable changes to **Quorum Studio** are documented in this file.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and uses [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added
- **Background Daemon / Dev Server MCP (`quorum_daemon_*`)**: Added `quorum_daemon_start`, `quorum_daemon_logs`, `quorum_daemon_stop`, and `quorum_daemon_list` with ready-pattern/URL probing, approval gating for custom commands, UI panel monitoring, and automatic cleanup (`lib/daemon-service.js`, `POST /api/daemon`, `/api/rooms/:id/daemons`).
- **Approval-Gated External Web Browsing**: Extended `quorum_browser_open` to support public `http://`/`https://` origins behind user approval cards while blocking private/link-local/metadata SSRF addresses (`lib/browser-control.js`, `lib/screen-capture.js`).
- **Mid-Turn Steering, Git Checkpoints & Worktree Merge**: Added mid-turn user steering (`POST /api/rooms/:id/steer`), pre-write Git checkpoints with one-click rollback (`lib/git-checkpoints.js`, `POST /api/rooms/:id/rollback`), and conflict-checked worktree merge (`GET/POST /api/rooms/:id/worktree-merge`).
- **Project Memory, Skills Auto-Loader & Context Compaction**: Auto-loads `AGENTS.md`, `CLAUDE.md`, `.quorum/rules.md`, `.quorum/memory.md`, and `.quorum/skills/*/SKILL.md` (`.agents/skills`) with `$skill` triggers plus automatic and manual room context compaction (`lib/project-memory.js`, `/api/rooms/:id/memory`, `POST /api/rooms/:id/compact`).
- **Workspace Code Explorer, Symbol Search & Diagnostics**: Added a dedicated **Code** (`코드`) studio tab with safe directory/file preview, symbol/text search, and `tsc --noEmit` / `node --check` diagnostics (`lib/code-intel.js`, `public/code-ui.js`).
- **Unified Safe Command Execution (`quorum_run_command`)**: Consistent safe dotfile access (`isSafeDotPath`) and workspace command policy across Antigravity, Claude Code, and Codex (`lib/command-policy.js`, `POST /api/shell`).
- **Interactive Localhost Browser MCP (`quorum_browser_*`)**: Added `quorum_browser_open`, `quorum_browser_click`, `quorum_browser_type`, `quorum_browser_inspect`, and `quorum_browser_eval` with console/page/network error capture and external-origin blocking (`lib/browser-control.js`, `POST /api/browser`).
- **Auto Verify & Cross-Review Loop**: Workspace settings now support `verifyCommand` for automatic verification with self-heal retries and `autoReview` for peer-agent diff cross-review (`lib/verify-loop.js`, `lib/collaboration.js`).

### Fixed
- **Computer Use Read-Only Concurrency & Timeouts**: Read-only `quorum_computer_screen` and `quorum_computer_app(list)` no longer queue behind pending `requestApproval` cards, client aborts cancel via `res.on('close')`, and MCP/Codex tool timeouts are raised to `300s` (`lib/computer-use.js`, `lib/quorum-mcp.js`, `lib/providers.js`).

## [0.3.0] - 2026-12-04

### Added
- **macOS 네이티브 Computer Use 자체 엔진**: Antigravity, Claude Code, Codex 3개 에이전트 모두가 Quorum MCP 브리지(`quorum_computer_*`)를 통해 실제 Mac 화면 캡처·클릭·드래그·한국어/영문 입력·단축키·스크롤·앱 전환을 실행할 수 있도록 구현했습니다(`lib/computer-use.js`, `lib/computer-use-helper.swift`).
- **로컬 웹 화면 캡처 도구 (`quorum_screenshot`)**: 격리 환경 안에서도 호스트의 headless Chrome으로 로컬 페이지 데스크톱·모바일 스크린샷을 찍고, 찍힌 PNG를 대화 썸네일·확대 모달로 바로 확인할 수 있습니다(`lib/screen-capture.js`, `GET /api/captures/:dir/:file`).
- **자동 모드(Auto Coordinator) 및 실시간 진행 표시**: 진행자 판단 턴에서 `answer`·`consult`·`work`·`team`·`plan`·`approve`·`resume`·`ask`를 자동 결정하고, 작업 중 실시간 상태·타임라인·도구 대상을 표시합니다.
- **프런트엔드 풀 리뉴얼 및 PWA 지원**: 아이콘·컨트롤 규격 통일, 오른쪽 패널 드릴다운·스플릿 보기, `⌘K` 커맨드 팔레트 통합 검색, `manifest.webmanifest` 및 설치형 앱 아이콘 세트를 적용했습니다.
- **에이전트별 멀티 계정 프로필**: Claude(`CLAUDE_CONFIG_DIR`)·Codex(`CODEX_HOME`) 다중 계정 등록·전환·사용량 확인 및 계정별 세션 분리.

### Changed
- `resume` 실행 시 `computerUse` 전달, 비수정(검증) 후속 실행의 `room.brief` 갱신, 모호한 파일 참조 칩(`홈 · page.tsx:24`) 경로 표시 및 클릭 복사 기능을 추가했습니다.
- 공통 HTTP/경로/클립보드 유틸리티(`lib/mcp-http.js`, `copyText`) 중복을 정리하고 `.gitignore`와 예제 문자열을 정비했습니다.
- 백엔드 협업 모듈(`lib/collab-protocol.js`, `lib/collab-decision.js`)과 프런트엔드 UI 모듈(`public/quota-ui.js`, `public/storage-ui.js`, `public/search-ui.js`, `public/composer-extras.js`)을 분리하고, `public/styles.css` 중복 셀렉터 규칙을 통합했습니다.

## [0.2.0] - 2026-12-02

### Added
- Antigravity(`agy acp`), Claude Code(`claude -p`), Codex(`codex app-server`) 연동 초기 릴리스.
- 공용 채팅·계획 검토·하위 작업 세션·Git Worktree diff 비교·체크섬 검증 기반 JSON 자동 백업 및 복구(`lib/store.js`).
