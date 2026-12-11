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

- **Consensus v2 Protocol (`consensus` Mode, Verdict Card & SHA-256 Decision Chain)**
  - Moves beyond noisy multi-AI group chats: every quorum run enforces **(1) Blind Independent Drafts** → **(2) Anonymized & Shuffled Cross-Critique with Designated Skeptic & Binding Vote (`approve` / `concern` / `block`)** → **(3) Weighted Quorum Tally & Synthesis** (`Fast-Path 1R` on risk-free unanimous approvals excluding `redteam`, `Weighted Quorum`, `Conditional`, or `Deadlock`).
  - **Dynamic `model.id` Reputation & Calibration**: Tracks each observed model identifier (`model.id`, never hardcoded by vendor) across real outcomes—verification passes/failures, escalations, adopted critiques (`adoptedCritiqueAgents`), rollbacks, and human overrides—with high-confidence error calibration (1.5×), domain scores, decay, telemetry, and reset controls (`0.50`–`2.00` weights).
  - **SHA-256 Decision Hash Chain, Ledger UI & Stale Re-Run**: Every verdict and HITL sign-off (`adopt` / `adopt_with_work` / `reject` with `favoredAgents` & reason) is appended to a tamper-evident SHA-256 chain (`#seq`, `prevHash`, `gitHead`, `diffHash`) viewable in the **의사결정 해시 원장 (Decision Ledger)** dialog with stale one-click re-run and ADR Markdown / JSON export.
- **Built-In Verification Presets & Autopilot Commands (`/review`, `/arch`, `/redteam`, `/consensus`, `/ship`, `/heal-ci`)**
  - **Code · Diff Review (`/review`)**: Attaches your uncommitted Git diff, or inspect branch ranges (`/review main..HEAD`), commits, and GitHub PRs (`/review #42`) for 3-model security, bug, and regression cross-verification.
  - **Architecture Verification (`/arch`)**: Stress-tests scalability, failure modes, and operational complexity into an actionable ADR decision.
  - **Spec / PRD Red-Team (`/redteam`)**: Aggressively attacks ambiguities, hidden assumptions, and failure scenarios before implementation.
  - **One-Click Autopilot (`/ship`)**: Chains **implement → cross-model review (`SHIP_VERDICT PASS/FIX`) → auto-fix → auto-verify** and records a persistent `ship` artifact in one run.
  - **CI Failure Auto-Heal (`/heal-ci`)**: Fetches the latest failed GitHub Actions log for the current branch using the room's configured `ghAccount`, diagnoses root cause, applies the fix, and verifies locally (`ci-heal` artifact).
- **Zero-Friction Remote Access (QR Pairing + Cloudflare / Tailscale)**
  - One-click QR pairing for mobile browsers/PWAs with auto-installed `cloudflared`, optional custom-domain Named Tunnel, DNS & HTTPS edge readiness verification before exposing the QR, Cloudflare `429` smart backoff, and 180-day signed device sessions.
- **Unified 3-Agent MCP Registry (`공용 MCP`) & Per-Room GitHub (`gh`) Accounts**
  - Manage stdio/HTTP MCP servers once with automatic local CLI discovery, masked secret storage, and unified injection across Antigravity, Claude Code, and Codex.
  - Bind a specific authenticated GitHub (`gh`) account per room (in-memory `GH_TOKEN` injection with automatic secret scrubbing) and toggle **기본 권한 / 전체 권한** straight from the composer toolbar.
- **Real-Time Alerts, Voice Input, Canvas Screenshot Compare & Rule Learning**
  - macOS native notifications (`osascript`), Web Audio chimes, and mobile in-app toasts on approvals, questions, completions, and failures; unified 1-click Settings Hub tabs across Connection/MCP/Remote/Storage dialogs; Korean Web Speech voice input (`음성으로 입력`); zero-CSP `<canvas>` Before/After screenshot slider + click-to-pin coordinate injection; and one-click rule saving (`규칙 기억` → `.quorum/rules.md`).
- **Zero-API-Tax Subscription CLI Integration**
  - Connects directly to your existing **Antigravity (`agy acp`)**, **Claude Code (`claude -p`)**, and **Codex (`codex app-server`)** local CLIs—including multi-account profile switching and real-time quota monitoring.
  - Mention individual agents with `@` to consult directly, or let the coordinator synthesize consensus or divide parallel work.
- **Auto Coordinator & Anti-Monopoly Routing**
  - Instead of manually picking a mode on every turn, the coordinator analyzes your request, room settings, and `recentSoloStreak` to choose `answer`, `consult`, `consensus`, `work`, `team`, `plan`, `approve`, `resume`, or `ask`.
  - Complex tasks automatically split across **Two-Wave Execution** (`phase: "implement"` concurrent worktrees with auto-merge → `phase: "verify"` sequential main-workspace verification), while collapsed peer discussion previews surface each agent's key takeaway inline.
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
  - Automatically summarizes each room's goal, completed steps, next actions, and blockers, with instant `⌘K` search across rooms, runs, changed files, and messages.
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
  composer-extras.js           # Image upload, canvas Before/After compare slider, click-to-pin & @mentions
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

```sh
# Syntax check all server, library, frontend & script modules
node --check server.js lib/*.js public/*.js scripts/*.js scripts/*.mjs

# Run the full unit and integration test suite (unset data-dir overrides)
env -u QUORUM_DATA_DIR -u HABLYU_DATA_DIR npm test

# Run live Codex + Claude CLI smoke verification against running server
npm run smoke:live
```

See [CHANGELOG.md](CHANGELOG.md), [AGENTS.md](AGENTS.md), and [docs/agent-guide.md](docs/agent-guide.md) for release notes and agent onboarding.
