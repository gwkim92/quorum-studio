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
- **Built-In Verification Presets & Slash Commands (`/review`, `/arch`, `/redteam`, `/consensus`)**
  - **Code · Diff Review (`/review`)**: Attaches your uncommitted Git diff, or inspect branch ranges (`/review main..HEAD`), commits, and GitHub PRs (`/review #42`) for 3-model security, bug, and regression cross-verification.
  - **Architecture Verification (`/arch`)**: Stress-tests scalability, failure modes, and operational complexity into an actionable ADR decision.
  - **Spec / PRD Red-Team (`/redteam`)**: Aggressively attacks ambiguities, hidden assumptions, and failure scenarios before implementation.
- **Zero-API-Tax Subscription CLI Integration**
  - Connects directly to your existing **Antigravity (`agy acp`)**, **Claude Code (`claude -p`)**, and **Codex (`codex app-server`)** local CLIs—including multi-account profile switching and real-time quota monitoring.
  - Mention individual agents with `@` to consult directly, or let the coordinator synthesize consensus or divide parallel work.
- **Auto Coordinator Mode**
  - Instead of manually picking a mode on every turn, the coordinator analyzes your request and room context to choose `answer`, `consult`, `work`, `team`, `plan`, `resume`, or `ask`.
- **Native macOS Computer Use (All Three Agents)**
  - Every agent—Antigravity, Claude Code, and Codex—can inspect the live Mac screen and perform clicks, drags, English/Korean text input, keyboard shortcuts, scrolling, and app switching through Quorum's native macOS engine (`CoreGraphics` + `screencapture` + Swift `CGEvent` helper).
  - Sensitive apps (such as Keychain Access and Passwords) and Quorum's own local port are blocked, read-only screen/app checks never block behind pending approval prompts, and every target app change requires **explicit user approval** in the chat feed (`300s` MCP/Codex tool timeout).
- **Interactive Local & External Browser Verification (`quorum_browser_*`, `quorum_screenshot`)**
  - Capture desktop, mobile, or full-page screenshots of your `localhost` dev server via isolated headless Chrome and inspect thumbnails and zoomed previews right in the conversation.
  - Drive live UI flows directly against `localhost` (or approval-gated public `https://` sites with SSRF/private-IP blocking) via `quorum_browser_open`, `quorum_browser_click`, `quorum_browser_type`, `quorum_browser_inspect`, and `quorum_browser_eval`, with console, page, and network error capture.
- **Unified Command Execution, Background Daemons & Cross-Model Verify Loop (`quorum_run_command`, `quorum_daemon_*`)**
  - Standardized safe dotfile inspection, workspace command execution (`quorum_run_command`), and run-scoped dev server management (`quorum_daemon_start`, `quorum_daemon_logs`, `quorum_daemon_stop`, `quorum_daemon_list`) with live SSE log streaming and automatic cleanup.
  - Configure `verifyCommand` for automatic verify-and-self-heal loops with **cross-model escalation** (handing off to a peer agent on repeated verify failures), `.quorum/hooks.json` (`postEdit`, `preVerify`, `postRun`) hooks, and automatic peer diff cross-review (`autoReview`).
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

- **Node.js `>= 22`**
- At least one installed and authenticated agent CLI:
  - Claude Code (`claude auth login`)
  - Codex (`codex login`)
  - Antigravity (`agy acp --login`)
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

Open **`http://127.0.0.1:4387`** in your browser. *(For security, the server binds strictly to loopback addresses `127.0.0.1` / `localhost`.)*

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

---

## Project Structure

```text
server.js                      # HTTP/SSE server, static routes, API & capture/computer endpoints
lib/
  collaboration.js             # Multi-agent room runtime, consensus loop, task execution & coordinator
  consensus.js                 # 3-stage Quorum consensus protocol, presets, schemas & deterministic tally
  collab-protocol.js           # Structured JSON schemas, tags, prompt serialization & parsers
  collab-decision.js           # Auto coordinator routing, demo mode & computer-use assignment
  computer-use.js              # Native macOS Computer Use service, validation & scaling
  computer-use-helper.swift    # Swift CGEvent / CoreGraphics native input & resize CLI
  quorum-mcp.js                # Shared stdio MCP bridge for all three agent CLIs
  mcp-http.js                  # Shared HTTP/path validation helpers
  screen-capture.js            # Localhost headless Chrome capture service (quorum_screenshot)
  browser-control.js           # Interactive local & external browser MCP service (quorum_browser_*)
  command-policy.js            # Unified safe dotfile/shell policy & quorum_run_command service
  daemon-service.js            # Background dev server & daemon manager (quorum_daemon_*)
  git-checkpoints.js           # Non-destructive Git checkpoints, rollback & worktree merge
  git-workflow.js              # Safe Git status, draft, commit & GitHub PR creation (`gh`)
  project-memory.js            # Project instructions, skills, slash commands, LLM compaction & `.quorum/memory.md`
  project-hooks.js             # Safe allowlisted .quorum/hooks.json (postEdit/preVerify/postRun) runner
  artifacts.js                 # Room-level persistent plan/verify/review/summary/consensus artifacts
  consensus.js                 # Consensus v2 protocol (Fast-Path, Skeptic, Weighted Quorum, SHA-256 Decision Chain)
  reputation.js                # Dynamic model.id reputation ledger & weighted quorum multipliers
  code-intel.js                # Workspace tree browser, symbol search & diagnostics runner
  verify-loop.js               # Auto verify/self-heal loop & peer cross-review helpers
  providers.js                 # Antigravity, Claude Code & Codex CLI adapters
  provider-activity.js         # Live status & tool timeline extraction
  accounts.js / usage.js       # Multi-account profile management & quota parsing
  store.js                     # Atomic JSON persistence, SHA-256 backups & auto recovery
  project-changes.js           # Git status, worktree & diff inspection
public/
  index.html                   # Strict CSP app shell & PWA manifest links
  app.js                       # Zero-build UI controller, SSE updates & inspector/split views
  quorum-ui.js                 # Verdict card renderer, Decision Ledger & Reputation telemetry modals
  composer-extras.js           # Image attachments preview/upload & @mention autocomplete
  code-ui.js                   # Code explorer, symbol search, diagnostics & daemon panel
  search-ui.js                 # ⌘K command palette search controller
  storage-ui.js                # Storage health banner & backup manager controller
  quota-ui.js                  # Context/token summary, quota panels & desktop notifications
  markdown.js / markdown-text.js # Markdown rendering, code copy, file chips & highlights
  styles.css                   # Dark/light theme tokens & responsive layout
scripts/
  cli.js                       # Unified `quorum` CLI (start, doctor, review, consensus, data)
  data.js                      # Backup verification & restore CLI
  doctor.js                    # Local environment & provider CLI diagnostic (`npm run doctor`)
  make-icons.js                # PWA icon generator utility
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
# Run the full unit and integration test suite
npm test
```

See [CHANGELOG.md](CHANGELOG.md) for release notes.
