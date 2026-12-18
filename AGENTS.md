# AGENTS.md — Quorum Studio

Quorum Studio (`quorum-studio` / 합류) is a local-first Node.js (`>= 22`, zero-build frontend) multi-agent workspace that orchestrates **Antigravity (`agy`)**, **Claude Code (`claude`)**, and **Codex (`codex`)** CLI subscriptions on `http://127.0.0.1:4387`.

Deep technical guide: read [docs/agent-guide.md](docs/agent-guide.md). Index manifest: [llms.txt](llms.txt).

## Essential Commands

```sh
npm start                                                  # Start HTTP/SSE server on 127.0.0.1:4387
env -u QUORUM_DATA_DIR -u HABLYU_DATA_DIR npm test        # Run full test suite (required unset env)
npm run check
npm run doctor                                             # Check Node, Git, gh, Chrome, CLIs
npm run smoke:live                                         # Live Codex + Claude CLI e2e verification
```

## Core Architecture Entrypoints

- `server.js`: HTTP/SSE server, `/api/*` room/git/terminal/browser routes, LaunchAgent runtime.
- `lib/collaboration.js`: Room engine (`decide`, 2-wave `executeTasks`, `runTeam`, `discuss`, `runAutoReview`).
- `lib/collab-decision.js`: Auto-coordinator prompt, `checkDecision`, `recentSoloStreak`.
- `lib/collab-protocol.js`: Strict JSON schemas, tag/JSON sanitizers (`sanitizeVisibleReply`, `unwrapProtocolJson`).
- `lib/providers.js` + `lib/turn-policy.js`: CLI adapters (`agy`, `claude`, `codex`), session reuse, MCP gating.
- `lib/browser-control.js` + `lib/quorum-mcp.js`: Per-room headed Chrome (`quorum_browser_*`), virtual cursor, MCP bridge.
- `lib/project-changes.js`: Git snapshots (tracked fallback when untracked > 160), diffs, `gitRangeChanges`.
- `public/app.js` + `public/*.js`: Zero-build ES module UI.

## Non-Negotiable Invariants

1. **Strict CSP (`public/*.js`)**: Zero `innerHTML` and zero `.style.` occurrences (even in comments).
2. **UI Tokens (`public/styles.css`)**: Font size `>= 12px`; use theme tokens (e.g. `var(--muted)`).
3. **Strict Codex Output Schemas**: Every property in `outputSchema` must be listed in `required` with `additionalProperties: false`.
4. **Test Env**: Always unset `QUORUM_DATA_DIR` / `HABLYU_DATA_DIR` on `npm test`.
5. **Live Service**: Never restart `com.woody.hablyu` while `GET /api/version` reports `runningRooms > 0`.
6. **Local API Auth**: Every local `/api/*` request except `/api/version` and `/api/local-auth/*` needs the `x-quorum-auth` header (`node scripts/cli.js local-token` creates a new terminal token valid for 24 hours; only hashes are stored, and it works at once without a restart. Run it in your own shell: it refuses to run inside a process the Quorum server started. If the code dialog cannot appear, `node scripts/cli.js connect-code` prints a one-time code for the browser window). Screen code must call the server through `api()` / `authUrl()` in `public/api-client.js`, never raw `fetch('/api/...')`. A single test file that starts `server.js` needs `--import ./scripts/local-auth-test-env.mjs` (already included in `npm test`).
7. **Design for every installation**. Derive behavior from the current project's declared requirements, granted capabilities and observed results. Avoid assumptions about a particular user, language, repository, machine or service. Exercise new automation in portable fixtures, including missing prerequisites and restricted access. Preserve completed work and make any remaining blocker actionable.

### Existing macOS Rust LaunchAgent

For an existing `com.woody.hablyu` Rust installation, follow the macOS update section in `docs/rust-migration.md`. Run `python3 scripts/install-native-host-macos.py` after building both release binaries. Keep the installed Quorum Host app intact across engine updates so the user’s macOS privacy choices remain associated with the same app. Preserve its launch settings and session data.
