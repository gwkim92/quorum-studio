# Quorum Studio — AI Agent Technical Guide

This document is structured for AI coding agents (`Antigravity`, `Claude Code`, `Codex`) working on or inspecting **Quorum Studio** (`gwkim92/quorum-studio`).

---

## 1. System Overview & Tech Stack

- **Runtime**: Node.js `>= 22` (ESM `"type": "module"`), single npm runtime dependency (`markdown-it`), built-in `node --test` runner.
- **Rust development** uses a separate [Cargo workspace](rust-migration.md). Run `env -u QUORUM_DATA_DIR -u HABLYU_DATA_DIR npm run test:rust` to check recordings, HTTP and SSE, simulated CLIs, workflows, crash recovery and backup compatibility. The opt-in `npm run dev:rust` server loads the Rust HTTP listener, CLI worker, workflow engine and storage backend with isolated temporary data. It can use installed accounts and modify the selected project.
- **Frontend**: Zero-build vanilla ES modules under `public/` enforcing strict CSP (`default-src 'self'; script-src 'self'; style-src 'self'`).
- **Providers**: Invokes locally authenticated CLIs rather than direct API keys:
  - Antigravity: `agy acp`
  - Claude Code: `claude -p`
  - Codex: `codex app-server`
- **Bind Address**: Strict loopback (`127.0.0.1` / `localhost`, default port `4387`); external access uses explicitly paired tunnels (`lib/remote-access.js`).

---

### Automatic verification in the native host

Each review covers the host's exact requirement IDs. Report a structured status of `passed`, `failed` or `not_run` for each ID. Supply a nonempty explanation in `evidence`. An empty one costs one question, unless the host has its own result for the check. The explanation is for the reader. Its language, historical failures, quotations and conditional statements have no effect on the result.

- Use `basis: "inspection"` for a direct observation about the source or an artifact. An inspection cannot clear an outstanding command or the project's configured verification gate.
- Use `basis: "command"` for an executed check. Pass the matching `checkId` to `quorum_run_command`. Test runs with a single requirement can select it automatically. A pass needs the returned `verification.complete` and a fresh `verification.id` cited in `verificationId`. Leave the ID empty when there is no receipt. An ID belongs to this review, command, working directory and source version. It proves every check with the same command. A file digest is checked again against the file before acceptance.
- Use `not_run` when the check could not run or the report was incomplete. Supply the exact project command in `recheckCommand` if known, otherwise an empty string. Do the same for a `failed` check with `basis: "command"`: without its command the host cannot compare it with a result from before the edit. For an approved linked test, also set `recheckCwd` to the absolute repository root. Use an empty string for the primary checkout. This declaration cannot grant permission or execute a command. The host asks once about any slip in the report and names every problem. One of them is a `not_run` item with an ID that is not in the list. If the answer repeats it, the run ends as `unverified` with its words and its command. A check that is still missing then counts as `not_run`. Completed work is retained. An observed failure or a concrete finding can still trigger an authorized repair, with outstanding checks carried forward to the next review.

During a local review with full access, use `quorum_run_command` with the exact approved linked root in `cwd` for a test. A test can execute repository code, so a read-only link or test-shell grant alone does not enable linked tests. The host checks live access before invoking a test and again before accepting its evidence. Recheck each outstanding combination of requirement, root and command. A passing run elsewhere cannot replace it.

### Targeted corrections and repair progress

During a correction, submit the full review and run only the checks listed in `checkIds`. Keep the other verdicts and evidence unchanged. Each entry in `pending` groups historical `expectations` for one check, root and command. Run that command once per required environment. Use the managed runner for supplemental tests when it identifies skipped cases. A fresh failure of the requested command can support a `FIX` verdict. A denied request cannot.

Within one correction, an identical request for a completed named test can return `reused: true` with the original verification ID and no process output. The host checks the source stamp and current grant. Requests for a disposable database always run separately.

Automatic reviews normally allow up to three repairs. Further repairs require a host-observed failure to pass on a changed revision with matching test identities, command, repository and environment. Every unresolved suite must remain comparable, with no new failures or skips. Completed suites can drop out of the comparison. Tests that failed before the run do not count here, so the same defect after a repair ends the loop as it does beside green tests. Repeated failures can stop the loop earlier. The plan limit includes all repair steps. This comparison never changes access or replaces a required project check. Only what the host measured before the first edit of the same run can excuse a failure: the same named tests failed then, and no other one fails now. The result names them. Every check of the report has a `failedBefore` list with the exact names of such tests, empty for anything else, and the field `onlyFailedBefore`. That is `true` only if the check failed for no other reason than these tests. Anything else that failed or could not be confirmed makes it `false`. The host drops a failed check only if this field is `true`, its basis is `command`, it measured each of these names as failed before the run, and it sees no other failure after it. Without the field the check stays failed, as with `false`: the host asks once for each check in a run, also across its repairs, and then takes it for a defect. Nobody reads the prose for that, and a finding is always a defect. The card notes what the reviewer said about a check that the host dropped, unless something with the same words is open. A result with nothing but old failures answers an item only if the item names the very same call in the same folder: the same text, or two calls of one script with nothing behind it (`npm test`, `npm run test`, `npm t`). A file, an option or no command at all takes the same way as beside a green result. The run keeps the names of commands without a result for the notes of its next reviews, until they run. They come only from what the host started or from a report, never from a refused request. These notes hold nothing up. It also keeps every item that a report about this change left open: one called `failed` or `not_run`, or one that passed by a result with old failures although it names another command. The card then names that command and says that the reviewer reported it as passed on the result of another check, because the words of the reviewer say that all is well. A failed item that the host dropped as an old failure is not one of them. Beside an old failure such an item ends only by a full pass of the very command that it named, or if a later step has changed files. A finding ends when a later report no longer has it, beside an old failure as beside green tests. If no file is known to have changed since then, the card has a note about it. The note speaks of a withdrawal only if the reviewer answered a question of the host. Otherwise it says that only an earlier review had the finding, because the repair can be in a file that Git ignores. The host compares commands by a digest, because the text of a long one is cut and one with a password is not shown. The digest of a command with a hidden value has a key that is never stored, so after a restart nothing matches it: its item stays open, and a correction may not run the command again. An item whose ID is not in the list keeps the run open even beside green tests, also if the next report leaves it out. A new attempt that only reads ends that beside green tests. In a private copy no list tells that, so there it takes a later write step and another source revision. A run there that was stopped before a step began to edit is measured when it goes on. Until then the run ends quietly as `unverified`, and the card names up to three of these items.

### How the host resolves conflicting results

| Decision | Required observation |
| --- | --- |
| Configured project check | The same run, step and command and a consistent result: a successful exit, or only named failures from before the run. |
| Recheck | Same requirement, command and source. A repair permits a new source revision. Named reports must cover the same cases. Totals-only reports must retain the observed total and cannot prove individual case identity. |
| Project checks | The host runs them where the user allows it and states what came out. The table below decides the state of the run. The user can commit an `unverified` result at once. Permitting the tests repeats only the last review. |
| Unavailable check | Execution denied, executable missing, timeout, cancellation or an incomplete recognized report leaves verification open. A custom script without a recognized report can establish its own exit status only. It cannot clear a previously skipped test suite. |
| Independent review | Structured findings and blockers must agree across channels. A protocol error, quoted diagnostic or model summary alone cannot grant a pass or a repair. |
| CI repair | The failed job and step must belong to the relevant commit and run attempt. Existing permissions and branch checks still apply. |
| Board and handoff | Stored results must have a consistent status and exit code. Missing evidence stays unverified. |

A check of the project is a test command that its folder declares, or the command from the session settings. "Before" is what the host measured in the same run before the first edit. The first row that fits decides (`checks/table.rs`). Nothing is carried from one run to the next, and no wording of a request or report is read for it. A defect that the reviewer reports means `needs_fix` in every row.

| What the host knows | State |
| --- | --- |
| The run changed only documents, and the command from the settings, if there is one, passed | `done`, without a word about the tests that the project declares |
| A check from before the run is gone or cannot be found any more | `unverified`, `tests_unavailable`, with its command |
| No check has a usable result: not permitted, program missing, cut off, file unreadable | `unverified` with that cause |
| A check fails, and it passed before, was not measured, or has a new failure by name | `needs_fix`; if it was not measured, the card says that nobody can tell whether the failure is new |
| A check fails as before, and one side does not name all failed tests | `unverified`, `check_failed` |
| The run changed a file of the check | `unverified`, `check_changed`, with the result and the files |
| Only tests that failed before still fail, and an item of a report of this run is still open | `unverified`, `check_failed`, with the item |
| An item with an unknown ID is open and no test has failed | `unverified`, `report_incomplete`, with the item |
| Only tests that failed before still fail | `done`, with their number and names |
| Every check that ran passed | `done`; a check without a result and an unreadable file are notes, but not a check that ran as a whole line of the script or recipe of one that passed |
| No test command was found in the project folder | `done`, and the result says that it rests on reading |

A result that is open only because its tests have no result, because the files of a check changed, or because an item is open that has an unknown ID or stands beside an old failure stays `unverified` after a review that passed, but it holds up no follow-up, project or schedule and does not count as work for the user. The command from the session settings keeps its own rule. The user chose it, so it runs after every edit, also of documents only, and decides. In a run that changed only documents, or in a project without a test command, a review ends the run if it lacks nothing but tests. Such a check must name its test command, and it must be `not_run` in the report as the reviewer sent it. A failed or refused check is something else. The stored check stays `not_run`, and the card says which test did not run and why. If a reviewer says that a command passed and names no result, the last complete result of the host for the same command on the current files is its record, and one with old failures only for the very same call. A follow-up or a schedule gets no permission for tests. The item says so and that a direct request in the session can run them, and the card offers no further review.

The files of a check are a closed list: its script in `package.json` with `pre`, `post` and the scripts that it names, the test settings in that file, `.npmrc`, `.yarnrc*`, `.pnpmfile.cjs`, `pnpm-workspace.yaml`, its recipe file and `*.mk`, the settings of known test programs, compilers and linters, `Cargo.toml` and `pyproject.toml` without dependencies and version, the settings that only the program of the check reads (`.cargo/config.toml`, `conftest.py`, `noxfile.py`, `pom.xml`, the Gradle files, `Package.swift`), every `package.json` and `Cargo.toml` below the top that Git knows, and a file whose path stands in the check, its script or its recipe. The signs `@`, `-` and `+` before the first word of a recipe line do not belong to the path. A `package.json` below the top counts for a check that starts npm, pnpm, yarn, bun or node, a `Cargo.toml` for one that starts cargo, and none in `node_modules`, `vendor` or `target`. Git names them, tracked or new, and nobody reads the lists of a workspace. So a manifest in a test fixture is named too. Dependencies and versions do not count there either, and neither does a new manifest. The first 200 have a digest each, and all others share one. If Git cannot name them, every such file in the list of edits of the run counts. Tests themselves do not count. The record from before the first edit keeps a digest of each of these files at the top of the project and of the named ones, so a change also counts if Git ignores the file or an attempt left no list. If the project could not be read, before the run or after it, no good result of a check counts. Known limit: the host does not follow these files into others, so a check that was emptied more deeply still counts as passed. Known limit: the checks of a run in a private copy do not see files that Git ignores (`.env`, `.venv`, `node_modules`), so a check that was already red there shows a failure only by the names of its tests, and a test that already failed there cannot show that this change broke it, too. Known limit: the check runs once more for each request, before its first edit, so tests with effects outside the project have them once more. Known limit: tests that use a fixed port can clash with those of another session that run at the same time.

What a check writes is no part of it (`changes/kinds.rs`, `declared/files.rs`). A file that a check names counts as follows:

- A shell file or a known recipe always counts. A source file counts if its folder or its name says so (tests, scripts, tools, CI, check, verify, lint).
- A file without an extension counts unless it is a program that was built: it begins like ELF or Mach-O, or it has a zero byte in its first 8 KB and does not begin with `#!`. A file that nobody can read counts.
- A file with an unknown extension counts like a source file, and also if the text starts it or gives it to an interpreter. A built program counts never.
- Settings such as JSON, YAML, TOML, XML and INI, and the files of the two points above, do not count if the text names them as a place to write and does not start them. That is the target of `>`, `>>` and `tee`, the value of a known option such as `-o`, `--outputFile` or `--junitxml`, and `name=value` with an option or a variable whose last word is one for a place, such as `out`, `output` or `dest`. A name with `config`, `schema`, `input` or a similar word in it says nothing.
- What a run of the check writes shows nothing, because the changed code itself could have written it. A report that a text names in another way is named in a quiet result.

The development server also requires observed command results for command-based reviews. Older messages remain readable. A verdict tag alone does not complete a new review. External deployments still require their own service or pipeline checks. A successful local command cannot establish the state of an unrelated remote service.

A report and the commands in it can hold a password or a key. The host hides such values when it reads the report, also one in quotes that goes on in the next lines, and in every copy of a command that it stores. The commands themselves stay whole only in memory.

A test runner can list cases before executing them. The host treats a successful structured listing requested with a discovery option as inventory only. It returns `discovery: true` without a verification ID. If a previous version marked a listing as pending, repeat the exact query and run the actual tests under the same check ID in the same checkout. A list cannot clear skipped or failed tests. A partial report, an unsuccessful command or a workspace change still prevents approval.

Tests needing a local PostgreSQL instance can request `testDatabase` on the same command. An example for a project using the standard PostgreSQL port variable is `{"engine":"postgres","major":17,"portVariable":"PGPORT","roles":[]}`. The matching server tools must be installed. A project can use its own `*_TEST_PORT` or `TEST_*_PORT` and request fixture roles with `name`, `login` and `connectionLimit`. The host creates a temporary cluster on loopback, supplies the connection through the standard PostgreSQL environment, and tears it down after the invocation. The test account can use `SET ROLE` for requested roles in that cluster. It does not inherit their privileges automatically. No production credentials are needed.

If tests start a second cluster themselves, include the project's binary directory variable in the same request, for example `"binVariable":"TEST_PG_BIN"` or `"binVariable":"APP_PG17_BIN"`. The host resolves the installed version and supplies a private temporary directory. Test code must shut down any server it starts. If cleanup cannot be verified, the host preserves the directory and reports an error.

### Tests that need different environments

For Node test suites, pass `caseCoverage: true` on the original test and its targeted reruns. The host checks the TAP stream against the Node reporter's file, location and test hierarchy. Inspect `verification.skippedFiles` to identify which tests need a different environment. Run those tests with the same check ID and checkout in this review. A case imported by two entry points has one source identity. Ambiguous repetitions in one entry point cannot prove coverage.

The per-command counts remain unchanged. When `verification.coverage.complete` is true, submit that result's `verification.id`. A later failure invalidates the combination. Counts alone cannot be added across environments. If an older review recorded multiple totals for one command, each total must be observed again. After a completed repair adds regression tests, all prior totals may grow by the same amount on a new revision. Each size still needs a separate run with real case evidence. For an older list of names the host requires an exact match of its fingerprint, allowing added names only when it can reconstruct that fingerprint within bounded work. A failed case needs fresh evidence before it can contribute again.

Use only the options required by the project.

- Use `urlOnly: true` with just `binVariables` for tests that start their own servers. Ordinary tests will see no global PostgreSQL connection variables.
- For CI integration tests, `urlVariables` names the connection variables. `testFlags` enables supported local database test switches. `migrationScript` selects an existing npm database initialization script to run first in the same disposable cluster. Setup pins libpq to the temporary server even in URL-only mode. A failed migration stops the test and earns no receipt.
- With `fixtureFrom`, a GitHub Actions workflow must declare a matching PostgreSQL service and literal loopback test URL in one job. Only the test identity is reused. The host allocates its own port. This profile allows inspection of ephemeral server settings on PostgreSQL 16 and later. `createRole` separately enables role creation on supported versions. Do not supply secrets, SQL, paths to binaries or external database URLs.

These options require an existing test execution grant. Only run trusted project scripts. The offline npm option limits package fetching. Project code still runs as the local user.

## 2. Module Map (`lib/` & Root)

| Path | Responsibility |
| --- | --- |
| `server.js` | HTTP/SSE server, `/api/rooms/*`, `/api/doctor`, git/diff/terminal endpoints, shutdown recovery |
| `lib/rust-app.js` / `lib/rust-http.js` / `crates/quorum-http` | Opt-in loopback listener, static asset snapshot, SSE framing and heartbeat. `--rust-app` uses packaged binaries and the regular data directory. `--rust-dev` isolates temporary data. Node handles API authorization and subscriptions over a private Unix socket. Use `httpPort()` for MCP endpoints and blocked ports. |
| `lib/collaboration.js` | Core room lifecycle: `decide`, `executeTasks` (2-wave `implement`→`verify`), `runTeam`, `discuss`, `runAutoReview`, `steer` |
| `lib/rust-workflow.js` / `crates/quorum-workflow` | Opt-in Node-API decisions for task routing, dependency order, review, retries and recovery. The host enforces permissions and schedules I/O. |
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
| `lib/rust-storage.js` / `crates/quorum-storage` | Opt-in persistence for the development server. Rust writes authoritative v1 snapshots, maintains SQLite WAL and event history, recovers interrupted replies, and verifies and restores backups. |

---

## 3. Execution Lifecycles

### 3.1 Auto Coordinator (`mode: "auto"`)
1. The main composer, task threads and `POST …/message` default to `auto`. Shortcuts apply to one message. `lib/auto-mode.js` (`usesCoordinator`) checks direct mentions, explicit tasks and pending team replies before calling `decide()`.
2. `decide()` includes available agents, recent assignments and room settings in `decisionInstructions()`. The server checks `writeBlocked` when validating the decision and choosing a fallback. Questions, explicit read-only instructions and requests for a plan only must preserve those limits.
3. Selected `action` transitions into `answer`, `consult`, `consensus`, `work`, `team`, `plan`, `approve`, `resume`, or `ask`.

### 3.2 Task execution and verification
1. `lib/completion-plan.js` converts fresh automatic assignments into ordered dependencies. It reuses or extends a final verification step that covers all writers or adds one, including for a single change. A configured command provides its own final gate.
2. `executeTasks` runs ready steps and holds dependents of incomplete work. Independent steps can run in parallel in separate Git worktrees when enabled. A retry uses the stored steps and skips completed prerequisites.
3. A verifier must return a passing verdict with evidence. A command gate must succeed. A repair invalidates affected checks so the changed result is checked again. An unverified task remains open.

### 3.3 Auto Cross-Review (`autoReview: true`)
- Runs via `runAutoReview(writerAgents)` after `work`, `team`, and writable `resume` / direct-task turns.
- Resilient to two real-world cases:
  1. Direct git commits (`HEAD` moves past `baseline.head`): `resolveChanges` falls back to `gitRangeChanges(workspace, baseHead)` and passes `baseRef` to `gitFileDiff`.
  2. Large untracked directories (e.g. >160 QA screenshots): `snapshotProject` retains `head` and tracked modifications (`untrackedOmitted: true`) rather than failing with `too-many`.

### 3.4 Lightweight `runTeam()` & Visible Opinions
- Skips redundant initial `inspect` turn when a recent non-error message already observed via `computerUse`.
- Peer `opinion` turns are grouped ahead of coordinator conclusions (`public/feed-groups.js` `opinionGroups`), with a collapsed one-line summary (`opinionPreview`) rendered via strict-CSP DOM text nodes.

### 3.5 Starting without a project folder (native host, macOS)
- A session without a folder answers and discusses. Modes that write are refused, so work needs a folder.
- `POST /api/projects/choose` with `{"action":"name","name":…}` answers with the name that a new folder would get. With `"action":"create"` it asks the owner in one macOS window whose default is to cancel, then makes the folder under `~/Quorum`, connects it with editing allowed and returns its path (`crates/quorum-native/src/projects/fresh.rs`).
- The page sends a name, never a path. The host cleans the name, adds a number if it is taken, and refuses a `~/Quorum` that is a link or a file. Nothing exists before the answer, and a failure removes the empty folder.
- The folder starts as a Git repository with one empty commit, because undo, worktrees and the change list start from one. Global Git settings, hooks and templates are not used, except for the name of the author. Without a usable Git the folder is made all the same.
- A host on port 0 and paired devices get a refusal, as for a typed path. Tests end at that question: `projects/fresh/tests.rs` covers the step itself, `scripts/rust-classic-new-folder-checks.mjs` what comes before and after it.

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
   npm run check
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
