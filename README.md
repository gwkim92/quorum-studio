<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/quorum-logo-horizontal-dark.png" />
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/quorum-logo-horizontal-light.png" />
    <img src="docs/assets/quorum-logo-horizontal-light.png" alt="Quorum Studio Logo" width="340" />
  </picture>
</p>

<p align="center">
  <strong>Three AI Agents. One Consensus.</strong><br />
  A local <strong>3-AI Consensus &amp; Verification Engine</strong> built on your existing <strong>Antigravity · Claude Code · Codex</strong> CLI subscriptions — no pay-per-token API wrappers.
</p>

<p align="center">
  <code>v0.4.0</code> · Subscription-CLI Native · 3-Stage Quorum Protocol · Zero-Build Frontend · Strict CSP
</p>

<p align="center">
  <a href="https://github.com/gwkim92/quorum-studio/actions/workflows/ci.yml"><img src="https://github.com/gwkim92/quorum-studio/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="MIT License" /></a>
</p>

---

## Key Features

- **[Ask another session](docs/project-overview.md#세션-메시지로-협의하기)** — In two sessions using the same project folder on your Mac, ask “디자인 방에 검토가 끝났는지 물어봐” or open **세션 메시지**. A direct question can start a read-only reply using the receiving session's model. The reply appears in the original chat, even if it arrives later. Work requests require separate approval.

- **Attach documents in chat** — In the main room composer, choose **이미지·문서 첨부**, paste files, or drop them into the draft. Attach up to four documents and images together, each up to 6 MiB. Download the original from its message. See [supported formats and extraction limits](docs/rust-migration.md#설치형-호스트에서-문서-첨부하기).
- **Review files in chat** — Open project images and play or download videos linked in agent replies. Use **협의 보기** to inspect a session's request, reply and shared files. If a session reply fails, use **다시 요청** in that conversation to preserve its original scope.

- **Cross-session dependencies** — Open **프로젝트 현황 → 세션 연결** to require upstream sessions to finish before work begins. Quorum checks recorded output hashes at launch, flags stale dependencies and can block concurrent work on matching declared output paths. Start manually or use **후속 작업 예약** on this Mac to approve one request or a complete local plan in advance. Choose whether to accept current results or wait for new ones. Pending reservations require approval again after a server restart.

- **[Project overview and handoff](docs/project-overview.md)** — Open **프로젝트 현황** in the sidebar to share a goal, decisions and completion criteria across sessions in one folder. Review each agent's progress, compare recorded outputs with the primary folder and export a versioned JSON handoff. **인수인계 가져오기** compares that file against another workspace and creates a pending plan for local review. **남은 단계 재배정** lets you transfer unfinished work to another agent or start a fresh CLI session after a model change.

- **Consensus v2 Protocol (`consensus` Mode, Verdict Card & SHA-256 Decision Chain)**
  - Moves beyond noisy multi-AI group chats: every quorum run enforces **(1) Blind Independent Drafts** → **(2) Anonymized & Shuffled Cross-Critique with Designated Skeptic & Binding Vote (`approve` / `concern` / `block`)** → **(3) Weighted Quorum Tally & Synthesis** (`Fast-Path 1R` on risk-free unanimous approvals excluding `redteam`, `Weighted Quorum`, `Conditional`, or `Deadlock`).
  - **Dynamic `model.id` Reputation & Calibration**: Tracks each observed model identifier (`model.id`, never hardcoded by vendor) across real outcomes—verification passes/failures, escalations, adopted critiques (`adoptedCritiqueAgents`), rollbacks, and human overrides—with high-confidence error calibration (1.5×), domain scores, decay, telemetry, and reset controls (`0.50`–`2.00` weights).
  - **SHA-256 Decision Hash Chain, Ledger UI & Stale Re-Run**: Every verdict and HITL sign-off (`adopt` / `adopt_with_work` / `reject` with `favoredAgents` & reason) is appended to a tamper-evident SHA-256 chain (`#seq`, `prevHash`, `gitHead`, `diffHash`) viewable in the **의사결정 해시 원장 (Decision Ledger)** dialog with stale one-click re-run and ADR Markdown / JSON export.
- **Built-In Verification Presets & Autopilot Commands (`/review`, `/arch`, `/redteam`, `/consensus`, `/ship`, `/heal-ci`)**
  - **Code · Diff Review (`/review`)**: Attaches your uncommitted Git diff, or inspect branch ranges (`/review main..HEAD`), commits, and GitHub PRs (`/review #42`) for 3-model security, bug, and regression cross-verification.
  - **Architecture Verification (`/arch`)**: Stress-tests scalability, failure modes, and operational complexity into an actionable ADR decision.
  - **Spec / PRD Red-Team (`/redteam`)**: Aggressively attacks ambiguities, hidden assumptions, and failure scenarios before implementation.
  - **One-Click Autopilot (`/ship`)**: Chains **implement → cross-model review (`SHIP_VERDICT PASS/FIX`) → auto-fix → auto-verify** and records a persistent `ship` artifact in one run.
  - **CI repair** uses `/heal-ci` to check the current branch and commit across workflows and verify repairs locally. Request a push with `/heal-ci --push` as the first option. Only the initial repair step can use this grant, with full access and a matching remote, branch and commit.
  - Scheduled jobs, generated plans and CI repairs without push authorization keep file editing and local checks within the workspace. Direct work mode retains the room's configured permissions. Use a trusted project because verification can run its build scripts.
- **Zero-Friction Remote Access (QR Pairing + Cloudflare / Tailscale)**
  - One-click QR pairing for mobile browsers/PWAs with auto-installed `cloudflared`, optional custom-domain Named Tunnel, DNS & HTTPS edge readiness verification before exposing the QR, Cloudflare `429` smart backoff, and 180-day signed device sessions.
- **Unified 3-Agent MCP Registry (`공용 MCP`) & Per-Room GitHub (`gh`) Accounts**
  - Manage stdio/HTTP MCP servers once with automatic local CLI discovery, masked secret storage, and unified injection across Antigravity, Claude Code, and Codex.
  - In **공용 MCP**, use **연결 검사** on this Mac to launch an enabled stdio server or contact a Streamable HTTP endpoint. Quorum checks initialization and the tool catalog. The result shows the time of the check. CLI login indicators and adapter support do not establish that an individual agent has called a tool. Legacy SSE and configurations requiring workspace expansion need separate checks.
  - For Blender on macOS, install [Blender](https://www.blender.org/download/) in Applications and use Python 3.10 or later. Close Blender and run `node scripts/setup-blender-mcp.mjs` from this checkout. The script installs [MCP for Blender](https://github.com/ahujasid/mcp-for-blender) in `.tools/blender-mcp` and preserves any existing add-on. Enable **MCP for Blender** in Blender preferences and start its server on loopback. Select **Blender → 바로 추가 → 연결 검사**. The preset opts out of telemetry and enables the MCP safe mode. The add-on accepts local commands while running. Stop its server when unused. Quorum checks the add-on version and reads scene metadata without returning object names to the UI.
  - With the local Blender preset enabled, writable turns on macOS get a room-specific `blender` command. Background builds such as `blender -b --factory-startup --disable-autoexec -P model.py` publish a 3D preview at render start and after saving. For intermediate geometry, call `bpy.context.view_layer.update()` followed by `getattr(bpy, "quorum_preview", lambda: None)()`. Direct calls to the original Blender executable omit the hook. Use `QUORUM_BLENDER_PREVIEW=0` to skip batch checks.
  - Rotate and zoom in the separate **Quorum** scene. Refreshes replace its contents, so edit the original model in your own window. Reopen the latest preview from **공용 MCP → blender → 3D 미리보기 열기**. The latest scene stays in `~/Library/Caches/Quorum Studio/Blender/<room-id>/preview.blend` until removed. The preview can reference external assets and is not a backup.
  - The Unity preset detects `~/.unity/bin/unity`, groups tools and excludes destructive annotations. Open the exact project in Unity to expose Editor tools. A successful CLI probe alone does not prove Editor availability.
  - Bind a specific authenticated GitHub (`gh`) account per room (in-memory `GH_TOKEN` injection with automatic secret scrubbing) and toggle **기본 권한 / 전체 권한** straight from the composer toolbar.
- **Real-Time Alerts, Voice Input, Canvas Screenshot Compare & Rule Learning**
  - macOS native notifications (`osascript`), Web Audio chimes, and mobile in-app toasts on approvals, questions, completions, and failures; unified 1-click Settings Hub tabs across Connection/MCP/Remote/Storage dialogs; Korean Web Speech voice input (`음성으로 입력`); zero-CSP `<canvas>` Before/After screenshot slider + click-to-pin coordinate injection; and one-click rule saving (`규칙 기억` → `.quorum/rules.md`).
- **Zero-API-Tax Subscription CLI Integration**
  - Connects directly to your existing **Antigravity (`agy acp`)**, **Claude Code (`claude -p`)**, and **Codex (`codex app-server`)** local CLIs—including multi-account profile switching and real-time quota monitoring.
  - Mention individual agents with `@` to consult directly, or let the coordinator synthesize consensus or divide parallel work.
- **One session for questions, changes and verification**
  - Open a session and describe the result you want. Questions stay read-only. For a change, Quorum chooses available agents and plans longer work in the same thread, even when only one agent is connected.
  - Use `/plan` to review a plan before execution or `/discuss` for a read-only response. These shortcuts apply to just one message.
  - Changes requested in ordinary chat get a final check. If you configured a verification command, Quorum runs it. Otherwise an agent must report what it checked and what it observed. Missing evidence leaves the work unverified. A failed check can trigger a repair and another check.
  - **계획 보기** opens the current plan in the Tasks tab. Select a previous plan or all session tasks in the dropdown. Each step links to unfinished prerequisites.
  - **자동 배정** uses observations from the last 30 days in the current room. For each agent, model ID and role, it scores the most recent 30 matching attempts using success (60 points), median successful duration (15), reported context use (10) and remaining quota (15). Quota and CLI availability use cached connection checks up to five minutes old. Context tokens are a usage proxy, not a billing measure. Missing observations receive neutral defaults. An explicit mention, selected plan, or retry keeps its assignment. Disable performance-based routing in room settings. The Tasks panel shows the evidence used.
  - A blocked step holds dependent work while independent steps can continue. **남은 단계 이어서 실행** resumes unfinished steps across restarts.
  - Enable parallel Git worktrees to run independent implementation steps with different owners concurrently. Quorum applies the changes in plan order, preserves conflicting copies for inspection, and falls back to sequential execution when it cannot isolate the work. Retries run sequentially.
  - **에이전트 세부 계획** displays checklist events from Codex, Claude Code and Antigravity when available. The provider checklist is separate from the workflow completion count.
  - The activity panel shows work, model waits, approval requests, delayed responses (90 seconds) and prolonged silence (four minutes). Approval waits are excluded. A fresh signal clears the warning.
  - A silent initial connection gets one retry after four minutes. Quorum avoids replaying work after output or tool activity, during approvals, or after a user stop.
  - The standalone Rust host requires a structured post-edit verdict with one status and observation for each required step. A configured verification command must also succeed in the current run. See the [Rust host guide](docs/rust-migration.md).
  - On the Node host, planned verification steps require a concrete observation and an explicit `VERIFY_VERDICT PASS` in the result message. Missing or contradictory evidence keeps dependent steps waiting, including on retry. This validates the agent report. Use `verifyCommand` for an independent executable check.
  - A scoped repair invalidates prior checks downstream of its writer. Repairs from a failed command or cross-review refresh all completed verification steps in the plan. Completed implementation steps are retained.
  - A verification step can report `VERIFY_VERDICT FIX` to request one scoped repair and a fresh check. A configured verification command adds a final step. If it fails, resume the plan to retry that check.
  - With automatic memory enabled, Quorum stores up to eight local handoffs per room and supplies recent milestones and saved notes to other sessions with the same workspace path.
  - **프로젝트 장기 기록** keeps up to 160 local entries per room with decisions, failure categories, completed steps and verified output sizes. Quorum retrieves up to eight relevant entries from rooms with the same workspace path, prioritizing request matches and recency. The Tasks panel lists up to 30 recent records. Turning off automatic memory excludes a room from new journal writes and shared retrieval. Existing records stay on disk.
  - **필수 결과물** accepts up to 16 project-relative file paths, one per line. In planned work Quorum checks them after the configured command and at the end of the run. Missing files, empty files, symbolic links, invalid JSON or JSON larger than 16 MiB fail validation. Other formats receive a size and SHA-256 check. Use a command for functional checks. A failed automatic gate permits at most two repair attempts. Retrying retains the original file list.
  - **단계 복구** keeps completed plan steps across interruptions. After a restart, choose **남은 단계 이어서 실행** to continue. Quorum does not replay writes on startup. A failed or stopped sequential step can offer **이 단계의 변경만 되돌리기** on the local Mac. Check the listed files before confirming. The reverse patch includes new files and preserves the current index. This is separate from the run-wide Git checkpoint.
  - Step rollback needs a Git repository root, unchanged HEAD and index, matching post-step files and an intact pair of snapshots. It skips ignored and sensitive paths, including .env files and Quorum memory. Temporary Git indexes write local tree and blob objects, including eligible untracked files. Large or ambiguous changes, an abrupt crash without a final snapshot, and pending worktree integration can disable file rollback. It cannot undo external actions.
  - Assignments without step IDs retain the two-wave execution path for parallel implementation in isolated worktrees followed by verification.
- **Persistent Room Computer Use (Per-Room Dedicated Chrome + Independent Virtual Mouse)**
  - Toggle Computer Use per room (`room.computerUse`) to keep a dedicated, persistent headed Chrome window open per room (`quorum_browser_*` with `dataDir/browser-profiles/<roomId>` and an independent `window.__quorumCursor` overlay) — **without stealing your OS mouse cursor or active window focus**.
  - Headless `quorum_screenshot` captures remain available for quick `localhost` layout snapshots, with native macOS `CGEvent` fallback (`CoreGraphics` + `screencapture` + Swift helper) when non-browser OS automation is configured.
  - Sensitive apps (such as Keychain Access and Passwords) and Quorum's own local port are blocked, read-only screen/app checks never block behind pending approval prompts, and every external origin or OS app switch requires explicit user approval.
- **Interactive Local & External Browser Verification (`quorum_browser_*`, `quorum_screenshot`)**
  - Capture desktop, mobile, or full-page screenshots of your `localhost` dev server via isolated headless Chrome and inspect thumbnails and zoomed previews right in the conversation.
  - Drive live UI flows directly against `localhost` (or approval-gated public `https://` sites with SSRF/private-IP blocking) via `quorum_browser_open`, `quorum_browser_click`, `quorum_browser_type`, `quorum_browser_inspect`, and `quorum_browser_eval`, with console, page, and network error capture.
- **Unified Command Execution, Background Daemons, Protocol MCP & Cross-Model Verify Loop (`quorum_run_command`, `quorum_daemon_*`, `quorum_*`)**
  - Standardized safe dotfile inspection, workspace command execution (`quorum_run_command` with 5-minute idle / 15-minute activity-extending sliding timeout, `32 KiB` head+tail log retention, and `tool_timeout_sec=960`), run-scoped dev server management (`quorum_daemon_*`), and structured turn-protocol reporting (`quorum_submit_decision`, `quorum_report_result`, `quorum_update_brief`) backed by a unified output sanitizer (`unwrapProtocolJson`, `sanitizeVisibleReply`).
  - Configure `verifyCommand` for automatic verify-and-self-heal loops with **cross-model escalation** (handing off to a peer agent on repeated verify failures), `.quorum/hooks.json` (`postEdit`, `preVerify`, `postRun`) hooks, and automatic peer diff cross-review (`autoReview`, tracking working-tree edits, direct git commits, and repos with large untracked directories).
- **Parallel Worktree Swarm, Mid-Turn Steering & Git Checkpoints**
  - Enable `parallelWorktrees` to run multi-agent tasks concurrently in isolated Git worktrees with conflict-checked auto-merge back to your main branch.
  - Inject real-time steering instructions (`#steer` / `POST /api/rooms/:id/steer`, with automatic follow-up execution on single-turn runs), snapshot non-destructive Git checkpoints for one-click rollback (`POST /api/rooms/:id/rollback`), and merge/clean up or commit/create GitHub PRs directly from the studio.
- **Project Memory, Skills, Custom Slash Commands, Compaction & Room Artifacts**
  - Automatically discovers `AGENTS.md`, `CLAUDE.md`, `.quorum/rules.md`, `.quorum/memory.md`, `.quorum/skills/*/SKILL.md` (`.agents/skills`), and custom `.quorum/commands/*.md` slash commands (`/cmd` composer autocomplete & `$ARGUMENTS` expansion), paired with LLM-assisted room context compaction (`메모리 저장` to `.quorum/memory.md`) and persistent plan/verify/review/summary artifacts.
- **Workspace Code Explorer, Symbol Search, Git Workflow & Diagnostics (`코드` Tab)**
  - Browse workspace directories and line-numbered source files safely inside the Inspector (with one-click **Ask** / **Fix** prefill into the composer), jump to JS/TS/Python/Go/Rust/Swift symbols or text matches, stage/commit/open PRs safely, monitor live daemon logs, and run `tsc --noEmit` / `node --check` diagnostics.
- **Task Sub-Sessions, Git Worktrees & Line-Level Diffs**
  - Keep isolated CLI sessions per task while tracking modified files and reviewing line-numbered diffs in the side inspector or split view.
- **Room Status Board & `⌘K` Command Palette**
  - Automatically summarizes each room's goal, completed steps, next actions, and blockers, with instant `⌘K` (`Ctrl+K`) search across sessions, their states, changed files, commits, messages, and commands.
- **Multi-Account Profiles & Crash-Safe Storage**
  - Register, switch, and monitor separate account profiles for Claude (`CLAUDE_CONFIG_DIR`) and Codex (`CODEX_HOME`).
  - Room state and CLI session IDs are protected by atomic `rooms.json` writes, SHA-256 checksums, and automatic rotating backups.
- **Installable PWA & Strict CSP**
  - Built with zero-build vanilla ES modules (`default-src 'self'; script-src 'self'; style-src 'self'`) and installable via Chrome **Install App** or Safari **Add to Dock**.

---

## Requirements

- **Git** and **Node.js `>= 22`** with npm.
- An account with access to at least one agent provider when you are ready to run a session. You can install and sign in to the agent CLIs after starting Quorum.
- *(Optional)* For **Native macOS Computer Use**:
  - macOS with Xcode Command Line Tools (`swiftc`)
  - **Accessibility** and **Screen & System Audio Recording** permissions granted in **System Settings → Privacy & Security** to the host runtime binary (e.g. `/opt/homebrew/bin/node` or your terminal app)

---

## Quick Start

```sh
git clone https://github.com/gwkim92/quorum-studio.git
cd quorum-studio
npm ci
npm start
```

1. Open [Quorum Studio](http://127.0.0.1:4387/) in a browser on the same machine. On the first visit, follow the prompt to pair the browser with Quorum. If Quorum cannot display the code, open another terminal in the checkout, run `node scripts/cli.js connect-code`, and enter the displayed code in Quorum.
2. Open **Agent Connections · Usage** (에이전트 연결 · 사용량). Click **Install CLI** for any missing agent. Quorum runs the provider's official installer on macOS and Linux (ARM64 and x64). Use the installation guide shown in the app if the install button is unavailable.
3. Choose the agent's sign-in button and complete the provider's browser prompts. Paste any authorization code from Google or Claude into Quorum. For Codex device-code sign-in, enter the code shown by Quorum on the ChatGPT sign-in page.
4. Create a session and choose a connected agent as its coordinator. The connection screen shows installation, sign-in, and launch status separately.

To open Quorum in its own window, use Chrome's **Install App** or Safari's **Add to Dock** on macOS. Keep `npm start` running while you use the browser or installed web app.

---

## Documentation for AI Agents & Contributors

This repository ships machine-friendly entrypoints so **Antigravity**, **Claude Code**, **Codex**, and automated tools can locate modules, rules, and test commands immediately:

- [**`AGENTS.md`**](AGENTS.md) — Concise repository rules, critical invariants (strict CSP, Codex strict schemas, test env), and core entrypoints (auto-loaded into agent context).
- [**`CLAUDE.md`**](CLAUDE.md) — Entry pointer for Claude Code sessions.
- [**`docs/agent-guide.md`**](docs/agent-guide.md) — Detailed technical map of execution lifecycles (2-wave `implement`→`verify`, `autoReview`, MCP turn protocol, per-room headed Chrome, session hygiene, and safe server restarts).
- [**`llms.txt`**](llms.txt) — Standard LLM discovery manifest indexing project docs and primary source entrypoints.

---

## Environment Variables

| Variable | Default | Description |
| --- | --- | --- |
| `PORT` | `4387` | HTTP server port |
| `QUORUM_DATA_DIR` | `./.data` | Data directory for `rooms.json`, backups, attachments, and captures (`HABLYU_DATA_DIR` fallback supported) |
| `QUORUM_TURN_TIMEOUT` | `7200000` (2h) | Max execution timeout per agent turn in milliseconds (`HABLYU_TURN_TIMEOUT` fallback supported) |
| `CLAUDE_BIN` | `claude` | Path to the Claude Code CLI binary |
| `CODEX_BIN` | `codex` | Path to the Codex CLI binary |
| `AGY_BIN` | `agy` | Path to the Antigravity CLI binary |
| `QUORUM_CHROME_BIN` | macOS Chrome | Custom Chrome/Chromium binary path for `quorum_screenshot` |
| `QUORUM_NO_OS_NOTIFY` | `0` | Set to `1` to disable native macOS `osascript` notifications |

---

## Project Structure

```text
server.js                      # HTTP/SSE server, static routes, API & capture/computer endpoints
lib/
  collaboration.js             # Multi-agent room runtime, 2-wave tasks, consensus, Ship/CI-heal & coordinator
  consensus.js                 # 3-stage Quorum consensus protocol, presets, schemas & deterministic tally
  ship-pipeline.js             # /ship autopilot & /heal-ci GitHub Actions log recovery pipeline
  collab-protocol.js           # Strict JSON schemas, tags, prompt serialization & output sanitizers
  collab-decision.js           # Auto coordinator routing, solo-streak detection & computer-use assignment
  turn-policy.js               # Per-turn policy resolver (read/write gating, MCP server & browser permissions)
  turn-protocol-mcp.js         # Structured turn-protocol MCP service (submit_decision, report_result, brief)
  quorum-mcp.js                # Shared stdio MCP bridge for Antigravity, Claude Code & Codex
  browser-control.js           # Per-room persistent headed Chrome & independent virtual cursor (quorum_browser_*)
  screen-capture.js            # Localhost headless Chrome capture service (quorum_screenshot)
  computer-use.js              # Native macOS Computer Use fallback service, validation & scaling
  computer-use-helper.swift    # Swift CGEvent / CoreGraphics native input & resize CLI
  notify.js                    # macOS native osascript notification manager & persisted preferences
  remote-access.js             # Cloudflare / Tailscale / ngrok remote tunnel, pairing & signed sessions
  qr-svg.js                    # Dependency-free QR code SVG generator for remote pairing
  gh-accounts.js               # Per-room GitHub CLI (`gh`) account discovery & masked token injection
  workflow-routing.js          # Per-model and per-role routing history and scoring
  project-board.js             # Shared project criteria, session overview and read-only comparison
  project-recovery.js          # Pending steps, candidate selection and checked reassignment
  project-transfer.js          # Handoff comparison, pending local plan and approval checks
  project-coordination.js      # Session dependencies, input validation and output conflicts
  project-followups.js         # Local one-shot approvals for dependent sessions
  output-checks.js             # Required project files and digest validation
  step-recovery.js             # Guarded single-step reverse patch
  mcp-health.js                # Local presets and on-demand MCP diagnostics
  mcp-registry.js              # Unified 3-agent MCP server registry, local discovery & CLI injection
  mcp-http.js                  # Shared HTTP/path validation helpers
  command-policy.js            # Unified safe dotfile/shell policy & activity-aware quorum_run_command
  daemon-service.js            # Background dev server & daemon manager (quorum_daemon_*)
  git-checkpoints.js           # Non-destructive Git checkpoints, rollback & worktree merge
  git-workflow.js              # Safe Git status, draft, commit & GitHub PR creation (`gh`)
  project-memory.js            # Project rules/instructions (AGENTS.md/CLAUDE.md), skills, commands & compaction
  project-hooks.js             # Safe allowlisted .quorum/hooks.json (postEdit/preVerify/postRun) runner
  artifacts.js                 # Room-level persistent plan/verify/review/summary/consensus/ship/ci-heal artifacts
  reputation.js                # Dynamic model.id reputation ledger & weighted quorum multipliers
  code-intel.js                # Workspace tree browser, symbol search & diagnostics runner
  verify-loop.js               # Auto verify/self-heal loop & peer cross-review helpers
  providers.js                 # Antigravity, Claude Code & Codex CLI adapters + session hygiene
  provider-activity.js         # Live status & tool timeline extraction
  accounts.js / usage.js       # Multi-account profile management & quota parsing
  store.js                     # Atomic JSON persistence, SHA-256 backups & auto recovery
  project-changes.js           # Git status (tracked fallback >160 untracked), range diffs & inspection
public/
  index.html                   # Strict CSP app shell, Settings Hub tabs & PWA manifest links
  app.js                       # Zero-build UI controller, SSE updates, toasts & inspector/split views
  feed-groups.js               # Opinion grouping, one-line collapsed preview & retry grouping helpers
  quorum-ui.js                 # Verdict card renderer, Decision Ledger & Reputation telemetry modals
  composer-extras.js           # Document and image attachments, image comparison, click-to-pin & @mentions
  voice-ui.js                  # Browser & mobile Korean Web Speech (STT) input controller
  mcp-ui.js                    # Shared 3-agent MCP server registry dialog & local CLI discovery UI
  remote-ui.js                 # Remote QR pairing, named Cloudflare domain & device session UI
  code-ui.js                   # Code explorer, symbol search, diagnostics & daemon panel
  terminal-drawer-ui.js        # Scoped workspace terminal drawer UI
  search-ui.js                 # ⌘K command palette search controller
  storage-ui.js                # Storage health banner & backup manager controller
  quota-ui.js                  # Context/token summary, quota panels, Web Audio chimes & notifications
  markdown.js / markdown-text.js # Markdown rendering, code copy, file chips & highlights
  styles.css                   # Dark/light theme tokens, mobile safe-area & responsive layout
scripts/
  cli.js                       # Unified `quorum` CLI (start, doctor, review, consensus, data)
  data.js                      # Backup verification & restore CLI
  doctor.js                    # Local environment & provider CLI diagnostic (`npm run doctor`)
  smoke-live.mjs               # Live real-CLI smoke test (`npm run smoke:live`)
  make-icons.js                # PWA icon generator utility
docs/
  agent-guide.md               # Agent-optimized architecture, protocol & workflow reference
test/                          # Node built-in test suite (`npm test`)
```

---

## Data Verification & Recovery CLI

```sh
# Verify backup JSON integrity and SHA-256 checksum
node scripts/data.js verify /path/to/backup.json

# Safely restore into an empty directory and inspect on a separate port
node scripts/data.js restore /path/to/backup.json /path/to/restored-data
QUORUM_DATA_DIR=/path/to/restored-data PORT=4389 npm start

# Check local Node, Git, Chrome, SwiftC & AI CLI provider health
npm run doctor
npm run doctor -- --json

# Run headless 3-AI consensus / code review from the terminal or CI gate
node scripts/cli.js review main..HEAD --json
node scripts/cli.js consensus --preset=arch "Should we split auth into a separate service?"
```

---

## Testing & Changelog

The [Rust workspace](docs/rust-migration.md) targets macOS and Linux and requires
Rust 1.86+ and a C compiler for bundled SQLite. The default app and Node suite
still use Node alone. The optional `npm run dev:rust` server uses Rust for
loopback HTTP, public assets, SSE, CLI execution, workflow decisions and storage.
Node handles authentication and application routes over a private Unix socket.
This server can use real accounts and write to the selected project.

Run `npm run rust:space` to inspect the default debug and release directories
of registered Git worktrees. The [Cargo development profile](https://doc.rust-lang.org/cargo/reference/profiles.html#dev)
keeps line information and disables incremental compilation for builds and tests.
For an interactive debugging session, use `CARGO_PROFILE_DEV_DEBUG=2 cargo build`.

`npm run build:rust` and the `npm run test:rust` commands check free space
before and after execution and decline to start below 2 GiB. In linked worktrees
the test commands share a fresh temporary Cargo target for the run and remove
it on success or failure. The primary checkout keeps its cache. An explicit
`CARGO_TARGET_DIR` or a custom target path in Cargo configuration stays under
your control. Direct Cargo commands use the profile without the npm checks.

When a checkout is idle, inspect `cargo clean --profile dev --target-dir target --dry-run -v`
before removing its debug artifacts. Omit `--dry-run -v` only after confirming
the paths are disposable. Keep release binaries, review records and data
directories separate from the debug cache.

Keep live data, exports and backups outside the repository. The example paths
below are ignored by Git. In a checkout, `npm run check` also flags files
tracked despite the project's ignore rules. Check the staged diff and Git
author email before publishing. Ignore rules do not change commit history.

For read-only session browsing, backup and recovery, the [standalone Rust
tool](crates/quorum-native) runs without Node.js. Install it with
`cargo install --locked --path crates/quorum-native` and run
`quorum-native serve ./rooms.json` on a snapshot or backup. Open the private
URL printed in your terminal. For a standalone chat workspace, use
`quorum-native run ./native-data ./project` with a new data directory and an
existing, separate project folder. The [native development build](docs/rust-migration.md)
reuses the standard sidebar, search, Markdown, composer and inspector layout.
Open additional projects from the sidebar on macOS, or pass one
`--project ./second` argument per extra folder at launch. Use disjoint folders.
The first project keeps its original store. Each additional project has
its own sessions, media, permissions and running jobs. The app includes session editing,
automatic planning, sequenced CLI turns, cancellation, retry, image and
video attachments, inter-session requests, Git inspection, per-file undo and redo, and local Blender
and Unity MCP diagnostics. Use `quorum-native bundle ./native-data/native-rooms.json ./export`
to copy a snapshot with its referenced media into a new folder.
Select the agent indicators in the sidebar to install missing CLIs and sign in. Installation
runs the provider's current installer after confirmation and can change home
and shell settings. Create named Codex and Claude profiles to separate CLI
configurations. Antigravity uses the default account. Retries keep the original
selection. Removing a profile preserves its CLI files.

Create a session with a preferred coordinator, or type directly in the composer.
Use **⌘K / Ctrl+K** to find sessions, conversations, changed files, commits made
with Quorum, and commands. A commit is found by the first four characters of its
hash or by words of its message, a session also by its state, such as `실패` or
`작업 중`. Paired devices search without commits.

| Keys | Mac | Windows, Linux |
| --- | --- | --- |
| Search | `⌘K` | `Ctrl+K` |
| Terminal | `⌘J` | `Ctrl+J` |
| Show the changes of the last result | `⌥⌘G` | `Ctrl+Alt+G` |
| New session | none | `Ctrl+Alt+N` |
| Next session that needs you | none | `Ctrl+Alt+↓` |
| Go to the message box when nothing is open | `Esc` | `Esc` |

Chrome on a Mac already uses `⌥⌘N` and `⌥⌘↓`, so those two have no key there.

The inspector shows task results, Git diffs, tracked source text, session media
and the team roster.
Model and token totals depend on what each CLI reports. Run `npm ci` before
building to include Markdown support. Cargo-only builds use plain text instead.
Run `npm run test:rust:ui` with Chrome available to exercise the interface.

The native composer defaults to **자동 배정**. A longer, multi-part or edit
request can trigger a plan and a separate review. Independent read steps can
overlap across providers. Mention multiple agents to set their order explicitly.
Open **읽기 전용** and select **이번 요청 편집 허용** to grant edits for one request. The additional Git checkbox
runs the request in its own worktree and authorizes a local commit and merge
after review. This requires a clean Git root on a branch. Conflicts retain the
worktree. Retry with the same permissions to resume. No changes are pushed.

In a full-access local room, ask for deployment in the composer without
switching modes. A separate read-only call checks the current user's words
before any local planning. For an external action the coordinator resolves
the target from the conversation or asks for missing details. The host
assigns the original request to one executor. Reviewers and automatic retries
do not inherit that permission. [Delivery and GitHub scope](docs/rust-migration.md)
describe the checks for publishing and merging.

On edit-enabled projects, **⌘J / Ctrl+J** opens a noninteractive shell drawer.
Commands run as your local user. Open **프리뷰 → 개발 서버** to preview a
loopback server in an isolated frame. **설정 → 예약 작업 · 자동 배정** lets you
inspect routing history, change automatic assignment and set read-only Codex
or Claude schedules. Keep the project open for schedules to run. Missed
runs are skipped on restart.

Use **MCP → 사용자 MCP** to register trusted local stdio programs or
credential-free Streamable HTTP servers. Remote URLs require HTTPS.
Diagnostics launch the selected program or contact the service. Keep secrets
out of arguments and URLs. **리모트** shares a session using Tailscale Serve
or, after explicit confirmation, a public Cloudflare or ngrok tunnel.
A device needs a pairing code. Optional questions use the host's default
CLI accounts and can consume quota. Only one tunnel may run at a time.

Check installed CLI accounts with `npm run smoke:rust -- --accounts`.
The optional `npm run smoke:rust -- --live` also sends a short request to each
connected provider in its own empty project. It can consume real quota.
See the [standalone guide](docs/rust-migration.md) for limits and test coverage.

For a persistent Rust-backed installation, build with `npm run build:rust`
and launch with `npm run start:rust`. This uses the regular port, data
directory and login scope. Follow the [release checklist](docs/project-release.md)
before switching servers. Only one server can own a data directory at a time.

With `npm run dev:rust`, data starts in a fresh temporary directory. Use the printed
`--resume` command to reopen a development session or `npm run dev:rust -- --restore ./backup.json`
to restore a backup into a new temporary directory. For offline backup checks
and restores, pass `--rust` before `verify` or `restore` in `node scripts/data.js`.

```sh
# Syntax check all server, library, frontend & script modules
npm run check

# Run the full unit and integration test suite (unset data-dir overrides)
env -u QUORUM_DATA_DIR -u HABLYU_DATA_DIR npm test

# Test Rust HTTP and SSE, simulated CLIs, workflows, crash recovery and backups
env -u QUORUM_DATA_DIR -u HABLYU_DATA_DIR npm run test:rust

# Verify a clean source candidate with isolated local data and simulated providers
npm run verify:release

# Run live Codex + Claude CLI smoke verification against running server
npm run smoke:live
```

For the release checklist, backup and rollback steps see [Project release verification](docs/project-release.md).

See [CHANGELOG.md](CHANGELOG.md), [AGENTS.md](AGENTS.md), and [docs/agent-guide.md](docs/agent-guide.md) for release notes and agent onboarding.
