# Quorum Studio — AI Agent Technical Guide

This document is structured for AI coding agents (`Antigravity`, `Claude Code`, `Codex`) working on or inspecting **Quorum Studio** (`gwkim92/quorum-studio`).

---

## 1. System Overview & Tech Stack

- **Runtime**: Node.js `>= 22` (ESM `"type": "module"`), single npm runtime dependency (`markdown-it`), built-in `node --test` runner.
- **Frontend**: Zero-build vanilla ES modules under `public/` enforcing strict CSP (`default-src 'self'; script-src 'self'; style-src 'self'`).
- **Providers**: Invokes locally authenticated CLIs rather than direct API keys:
  - Antigravity: `agy acp`
  - Claude Code: `claude -p`
  - Codex: `codex app-server`
- **Bind Address**: Strict loopback (`127.0.0.1` / `localhost`, default port `4387`); external access uses explicitly paired tunnels (`lib/remote-access.js`).

---

## 2. Module Map (`lib/` & Root)

| Path | Responsibility |
| --- | --- |
| `server.js` | HTTP/SSE server, `/api/rooms/*`, `/api/doctor`, git/diff/terminal endpoints, shutdown recovery |
| `lib/collaboration.js` | Core room lifecycle: `decide`, `executeTasks` (2-wave `implement`→`verify`), `runTeam`, `discuss`, `runAutoReview`, `steer` |
| `lib/collab-decision.js` | Coordinator prompt (`decisionInstructions`), schema validation (`checkDecision`), solo-monopoly detector (`recentSoloStreak`) |
| `lib/collab-protocol.js` | Strict `outputSchema` definitions, tag parsers, `unwrapProtocolJson`, `sanitizeVisibleReply`, `cleanTasks` |
| `lib/collab-consensus.js` / `lib/consensus.js` | 3-stage Consensus v2 (Draft → Shuffled Blind Critique → Weighted Tally) + SHA-256 hash chain |
| `lib/ship-pipeline.js` / `lib/collab-autopilot.js` | `/ship` autopilot & `/heal-ci` GitHub Actions log diagnostics |
| `lib/providers.js` / `lib/provider-wire.js` | Subprocess & JSON-RPC (`codex app-server`, `agy acp`) transport, session reuse, Codex `developerInstructions` & thread archive |
| `lib/turn-policy.js` | Central per-turn policy resolver (writable vs read-only, shell/daemon/browser/computer/protocol MCP tool gating) |
| `lib/quorum-mcp.js` | Standalone stdio MCP bridge (`quorum`) wired into every CLI turn |
| `lib/turn-protocol-mcp.js` | Per-turn authenticated MCP handlers for `quorum_submit_decision`, `quorum_report_result`, `quorum_update_brief` |
| `lib/browser-control.js` | Per-room headed Chrome pool (`dataDir/browser-profiles/<roomId>`), CDP input, independent `window.__quorumCursor`, no focus stealing |
| `lib/screen-capture.js` / `lib/computer-use.js` | Headless `localhost` screenshots (`quorum_screenshot`) and legacy macOS `CGEvent` fallback (`computer-use-helper.swift`) |
| `lib/project-changes.js` | Git snapshots (`maxFiles = 160` with tracked-only fallback when untracked files exceed limit), `gitRangeChanges`, `gitFileDiff` |
| `lib/git-checkpoints.js` / `lib/git-workflow.js` | Non-destructive rollback checkpoints, isolated parallel Git worktrees, branch merge, PR creation |
| `lib/project-memory.js` | Discovers `AGENTS.md`, `CLAUDE.md`, `.quorum/rules.md`, `.quorum/memory.md`, skills & `/commands` |
| `lib/verify-loop.js` / `lib/reputation.js` | Auto-verify + self-heal cross-model escalation and `model.id` reputation ledger |
| `lib/store.js` / `lib/sqlite-store.js` | Atomic `rooms.json` persistence, SHA-256 backups, crash recovery |

---

## 3. Execution Lifecycles

### 3.1 Auto Coordinator (`mode: "auto"`)
1. `lib/auto-mode.js` (`usesCoordinator`) checks fast deterministic overrides (`@single-agent`, explicit `taskId`, `team` reply wait). Otherwise calls `decide()`.
2. `decide()` injects `recentSoloStreak(room.history, enabled)` + available actions + room settings into `decisionInstructions()`.
3. Selected `action` transitions seamlessly into `answer`, `consult`, `consensus`, `work`, `team`, `plan`, `approve`, `resume`, or `ask`.

### 3.2 Two-Wave Task Execution (`implement` → `verify`)
1. Each task carries `phase: "implement" | "verify"` (`cleanTasks` omits default `"implement"` for clean storage and preserves `"verify"`).
2. **Wave 1 (`implement`)**:
   - When `room.parallelWorktrees` is enabled, `implementItems.length > 1`, and a separate `verify` wave handles browser verification (`verifyItems.length > 0`), `implement` tasks automatically run concurrently in isolated Git worktrees without redundant Chrome attachment, then commit & auto-merge back into `workspace`.
3. **Wave 2 (`verify`)**:
   - Starts **after** Wave 1 merges complete, receives `앞서 끝난 작업 결과` in prompt, and executes sequentially in the main `workspace` with dedicated Chrome (`computerUse: true`).

### 3.3 Auto Cross-Review (`autoReview: true`)
- Runs via `runAutoReview(writerAgents)` after `work`, `team`, and writable `resume` / direct-task turns.
- Resilient to two real-world cases:
  1. Direct git commits (`HEAD` moves past `baseline.head`): `resolveChanges` falls back to `gitRangeChanges(workspace, baseHead)` and passes `baseRef` to `gitFileDiff`.
  2. Large untracked directories (e.g. >160 QA screenshots): `snapshotProject` retains `head` and tracked modifications (`untrackedOmitted: true`) rather than failing with `too-many`.

### 3.4 Lightweight `runTeam()` & Visible Opinions
- Skips redundant initial `inspect` turn when a recent non-error message already observed via `computerUse`.
- Peer `opinion` turns are grouped ahead of coordinator conclusions (`public/feed-groups.js` `opinionGroups`), with a collapsed one-line summary (`opinionPreview`) rendered via strict-CSP DOM text nodes.

---

## 4. Browser Automation & Computer Use

- `room.computerUse` is a persistent per-room boolean (`true` forces dedicated browser access across tasks/resumes; `false` strips it).
- When `browser.mcp` is active, `lib/turn-policy.js` routes `computerUse` through `lib/browser-control.js`:
  - Launches one persistent headed Chrome window per room using `dataDir/browser-profiles/<roomId>`.
  - Reuses the room tab without calling `Page.bringToFront` so host mouse/window focus is preserved.
  - Draws an independent DOM virtual cursor (`window.__quorumCursor`) on CDP mouse/click/scroll actions.
  - Closes automatically when `room.computerUse` is disabled (`closeRoom(roomId)`) or room is deleted.

---

## 5. Development, Testing & Verification Checklist

1. **Syntax verification**:
   ```sh
   node --check server.js lib/*.js public/*.js scripts/*.js scripts/*.mjs
   ```
2. **Unit & Integration Tests**:
   ```sh
   env -u QUORUM_DATA_DIR -u HABLYU_DATA_DIR npm test
   ```
   *(Unsetting `QUORUM_DATA_DIR` prevents overriding per-test `HABLYU_DATA_DIR` temp dirs during parallel `node --test` execution.)*
3. **Live CLI Smoke Test**:
   ```sh
   npm run smoke:live
   ```
   Verifies real Codex & Claude CLI turns, MCP protocol tools, session reuse, and Codex sidebar thread archiving against the running server on `127.0.0.1:4387`.
4. **Safe Restart of Local LaunchAgent (`com.woody.hablyu`)**:
   - When a restart is needed: any change to `server.js`, `lib/*` **or `public/index.html`**. The server reads `index.html` once at start (`versionedIndexHtml` in `lib/http-assets.js`) while other `public/*` files are served from disk, so merging an `index.html` change without restarting leaves the live page with old markup and new scripts.
   - Check `GET http://127.0.0.1:4387/api/version` first: confirm `runningRooms` is `0` (no auth needed).
   - Restart: `launchctl kickstart -k "gui/$(id -u)/com.woody.hablyu"`.
   - Verify health: `curl -H "x-quorum-auth: $(node scripts/cli.js local-token)" http://127.0.0.1:4387/api/doctor` (`summary.fail === 0`). Without the header every other `/api/*` route answers `401`. `local-token` makes a new 24-hour token on each run (the latest five stay valid); the server keeps no token file, and tokens left by older versions are removed at the next start.
   - Remote devices: a paired remote device needs an Allow on this Mac's screen (kept 12 hours per device, in memory only) before it can run room terminal commands, turn on full access / test shell / computer use, set a verify command, register or enable MCP servers, approve a project `.mcp.json`, or approve command and capability cards (`lib/remote-step-up.js`). If the dialog cannot be shown the request is refused.
   - External browser: a browser that may open external sites runs only through a per-browser local connection filter (`lib/egress-proxy.js`) that resolves each name once and connects only to the public IP it checked; it does not use the system proxy. A browser process is either external or local for its whole life, and switching relaunches it. A local browser uses the same filter fixed to local mode (localhost dev servers only, never the Quorum port).
   - Custom remote address: the reverse proxy must pass the original Host and add `X-Forwarded-For`; enabling sends one check request to `/.well-known/quorum-proxy-check/<nonce>` and refuses to enable when the request arrives looking like a direct local request. Requests with proxy headers or HTTP/1.0 are never treated as local.
