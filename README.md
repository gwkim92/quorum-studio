<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/quorum-logo-horizontal-dark.png" />
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/quorum-logo-horizontal-light.png" />
    <img src="docs/assets/quorum-logo-horizontal-light.png" alt="Quorum Studio Logo" width="340" />
  </picture>
</p>

<p align="center">
  <strong>Three AI Agents. One Consensus.</strong><br />
  A local multi-agent workspace to orchestrate <strong>Antigravity · Claude Code · Codex</strong> from a single studio.
</p>

<p align="center">
  <code>v0.3.0</code> · Node.js ≥ 22 ESM · Zero-Build Frontend · Strict CSP · Local-First
</p>

---

## Key Features

- **3-Agent Real-Time Collaboration**
  - Bring **Antigravity (`agy acp`)**, **Claude Code (`claude -p`)**, and **Codex (`codex app-server`)** together in one room to discuss, delegate, and execute tasks.
  - Mention individual agents with `@` to consult directly, or let the coordinator synthesize opinions into an actionable plan.
- **Auto Coordinator Mode**
  - Instead of manually picking a mode on every turn, the coordinator analyzes your request and room context to choose `answer`, `consult`, `work`, `team`, `plan`, `resume`, or `ask`.
- **Native macOS Computer Use (All Three Agents)**
  - Every agent—Antigravity, Claude Code, and Codex—can inspect the live Mac screen and perform clicks, drags, English/Korean text input, keyboard shortcuts, scrolling, and app switching through Quorum's native macOS engine (`CoreGraphics` + `screencapture` + Swift `CGEvent` helper).
  - Sensitive apps (such as Keychain Access and Passwords) and Quorum's own local port are blocked, read-only screen/app checks never block behind pending approval prompts, and every target app change requires **explicit user approval** in the chat feed (`300s` MCP/Codex tool timeout).
- **Interactive Localhost Browser & Screenshot Capture (`quorum_browser_*`, `quorum_screenshot`)**
  - Capture desktop, mobile, or full-page screenshots of your `localhost` dev server via isolated headless Chrome and inspect thumbnails and zoomed previews right in the conversation.
  - Drive live UI flows directly against `localhost` with `quorum_browser_open`, `quorum_browser_click`, `quorum_browser_type`, `quorum_browser_inspect`, and `quorum_browser_eval`, complete with console, page, and network error capture plus external-origin blocking.
- **Unified Safe Command Execution & Verify / Cross-Review Loop (`quorum_run_command`)**
  - Standardized safe dotfile inspection and workspace command execution (`quorum_run_command`) across Antigravity, Claude Code, and Codex with allowlisted checks and approval gates for custom commands.
  - Configure an optional workspace verification command (`verifyCommand`) for automatic verify-and-self-heal retries and enable automatic diff cross-review (`autoReview`) by a peer agent.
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
  collaboration.js             # Multi-agent room runtime, task execution, and coordinator loop
  collab-protocol.js           # Structured JSON schemas, tags, prompt serialization & parsers
  collab-decision.js           # Auto coordinator routing, demo mode & computer-use assignment
  computer-use.js              # Native macOS Computer Use service, validation & scaling
  computer-use-helper.swift    # Swift CGEvent / CoreGraphics native input & resize CLI
  quorum-mcp.js                # Shared stdio MCP bridge for all three agent CLIs
  mcp-http.js                  # Shared HTTP/path validation helpers
  screen-capture.js            # Localhost headless Chrome capture service (quorum_screenshot)
  browser-control.js           # Interactive localhost browser MCP service (quorum_browser_*)
  command-policy.js            # Unified safe dotfile/shell policy & quorum_run_command service
  verify-loop.js               # Auto verify/self-heal loop & peer cross-review helpers
  providers.js                 # Antigravity, Claude Code & Codex CLI adapters
  provider-activity.js         # Live status & tool timeline extraction
  accounts.js / usage.js       # Multi-account profile management & quota parsing
  store.js                     # Atomic JSON persistence, SHA-256 backups & auto recovery
  project-changes.js           # Git status, worktree & diff inspection
public/
  index.html                   # Strict CSP app shell & PWA manifest links
  app.js                       # Zero-build UI controller, SSE updates & inspector/split views
  composer-extras.js           # Image attachments preview/upload & @mention autocomplete
  search-ui.js                 # ⌘K command palette search controller
  storage-ui.js                # Storage health banner & backup manager controller
  quota-ui.js                  # Context/token summary, quota panels & desktop notifications
  markdown.js / markdown-text.js # Markdown rendering, code copy, file chips & highlights
  styles.css                   # Dark/light theme tokens & responsive layout
scripts/
  data.js                      # Backup verification & restore CLI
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
```

---

## Testing & Changelog

```sh
# Run the full unit and integration test suite
npm test
```

See [CHANGELOG.md](CHANGELOG.md) for release notes.
