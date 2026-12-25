# Changelog

All notable changes to **Quorum Studio** are documented in this file.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and uses [Semantic Versioning](https://semver.org/).

## [0.4.0] - 2026-12-05

### Added
- **Consensus v2 Protocol (`lib/consensus.js`, `lib/reputation.js`, `public/quorum-ui.js`)**:
  - 3-stage Blind Independent Drafts → Anonymized & Shuffled Round 2 Cross-Critique (`Designated Skeptic`) → Weighted Quorum Verdict, with **1-round unanimous Fast-Path** (excluding `redteam`) and explicit `adoptedCritiqueAgents` attribution.
  - **Dynamic `model.id` Reputation & Calibration**: Tracks observed `model.id` scores across `verifyPass`, `escalationFix`, `critiqueAdopted`, `humanAdopted`, `verifyFail`, `humanRejected`, and `rollback`, applying confidence calibration (1.5× penalty on high-confidence mistakes), per-domain weighting, 30-day grace + 90-day half-life decay, telemetry, and reset (`GET/POST /api/reputation/reset`).
  - **SHA-256 Decision Hash Chain & Stale Detection**: Records `#seq`, `prevHash`, `contentHash`, `gitHead`, and `diffHash` on every verdict and human decision (`GET /api/rooms/:id/decisions`, `POST /api/rooms/:id/consensus-decide`) with full Decision Ledger UI, `favoredAgents` / 사유 selection, stale 1-click re-run, and ADR/JSON export.
- **Expanded `/review` & Worktree Hydration**: `/review` accepts `main..HEAD` branch ranges, commit SHAs, or `#<pr>` GitHub PR diffs (`gitReviewDiff`), while parallel worktrees symlink `node_modules`/`.venv`/`venv` and preserve configured repository Git author identity (`lib/git-checkpoints.js`, `lib/project-changes.js`).
- **Headless CLI, Doctor & CI**: Added `quorum` CLI (`scripts/cli.js`: `start`, `doctor`, `review`, `consensus`, `data`), `npm run doctor`, MIT `LICENSE`, and GitHub Actions CI (`.github/workflows/ci.yml`).

## [Unreleased]

### Added
- **Session messages** — Ask questions across sessions in one project, approve work requests, follow the direction of each call and receive replies in the originating chat. Retry failed calls inside their original conversation.
- **Image and video previews** — Save copies of linked project media with each run. Open images, play videos, seek and download from chat. Existing replies can recover media when their original files and run records are available.
- **Project overview and handoff** — Sessions in one workspace share versioned goals, decisions and acceptance criteria. Review recorded output hashes, reassign unfinished steps, and import a portable handoff as a local plan for approval.
- **Dependent sessions** — Require verified inputs, protect shared output paths, and approve a single follow-up request or local plan. Waiting jobs require renewed approval after a restart.
- **Release verification** — `npm run verify:release` checks each module and runs the suite with temporary data. The project integration test covers reassignment, two dependent runs, handoff and restart.
- **Parallel Git Worktree Swarm & Cross-Model Escalation**: Added `parallelWorktrees` workspace setting to execute multi-task runs concurrently in isolated Git worktrees with conflict-checked auto-merge (`lib/git-checkpoints.js`, `lib/collaboration.js`), plus automatic peer-model escalation on repeated verify failures (`pickEscalationAgent`).
- **Project Hooks & Room Artifacts**: Added allowlisted `.quorum/hooks.json` `postEdit` hook execution (`lib/project-hooks.js`), persistent plan/verify/review/summary artifacts (`lib/artifacts.js`, `GET /api/rooms/:id/artifacts`, `POST /api/rooms/:id/artifacts/delete`), one-click **Ask/Fix** composer prefill from the **Code** tab, and live `room-daemons` SSE log streaming.
- **Background Daemon / Dev Server MCP (`quorum_daemon_*`)**: Added `quorum_daemon_start`, `quorum_daemon_logs`, `quorum_daemon_stop`, and `quorum_daemon_list` with ready-pattern/URL probing, approval gating for custom commands, UI panel monitoring, and automatic cleanup (`lib/daemon-service.js`, `POST /api/daemon`, `/api/rooms/:id/daemons`).
- **Approval-Gated External Web Browsing**: Extended `quorum_browser_open` to support public `http://`/`https://` origins behind user approval cards while strictly isolating external pages from loopback/private-IP SSRF targets (`shouldAllowBrowserRequest`, `lib/browser-control.js`, `lib/screen-capture.js`).
- **Mid-Turn Steering, Git Checkpoints & Worktree Merge**: Added mid-turn user steering with automatic single-turn follow-up and chat badges (`POST /api/rooms/:id/steer`), pre-write Git checkpoints with pruning, deletion restoration, and one-click rollback (`lib/git-checkpoints.js`, `POST /api/rooms/:id/rollback`), and conflict-checked worktree merge (`GET/POST /api/rooms/:id/worktree-merge`).

### Changed
- **Deletions with full access** — This is a question before the deletions that can be recognized, not a wall. A program or a script that deletes files by itself is not seen, and neither is a name that a program puts together only when it runs. An agent with full access deletes or moves files without a card only if the command has a closed, simple form and every place in it lies in the project or in a temporary folder. `rm`, `rmdir`, `unlink`, `mv`, `git rm`, `git mv`, `git clean` and `find -delete` have such a form. What follows the last deletion runs as before (`rm -rf dist && npm run build`), and a commit message, the text of a pull request, a search or a file written in the command itself is no deletion because it mentions one. Every other command with a sign of a deletion or a move waits for a card each time. So does one with a variable of one letter (`D=dist; rm -rf $D`), or with more than 300 commands, 1,000 places, 50 patterns or 8 stars in a pattern.
- **Cards with the permission for tests** — Claude Code with only the permission for tests now also shows a card for a deletion or a move that is not simple or leaves the project. It used to carry out or refuse such a command by itself. A command that only mentions a deletion is refused at once, as before.
- **One reason instead of a row of refused commands** — If Claude Code cannot reach the host, also when it loses the connection in the middle of a run, or the settings of a computer keep Codex from asking, the run ends at once and says what to do. Commands of Codex that only search, read or list never end a run.

### Fixed
- **Text typed in parts** — A deletion that Codex types into a running program in several requests is judged as the whole line.
- **Requests of an unknown Codex conversation** — Such a request is declined and recorded. It no longer ends the run.
- **Full-Repository Symbol Search & Diagnostics**: Raised file enumeration limits in `lib/code-intel.js` (`listProjectFiles(..., { limit: 400 })`) so projects with more than 15 files are indexed and checked completely.
- **Non-Overlapping Daemon URL Probing & Ref Pruning**: Replaced interval-based daemon URL checks with sequential `setTimeout` polling and pruned older `refs/quorum/checkpoints/*` refs automatically.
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
