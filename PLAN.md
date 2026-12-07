# Cartograph — plan

Agreed with the user in chat, 2026-11-20. The user does not read this file; anything they need to see goes in chat. Design only: nothing is built yet. The decision-by-decision log is DESIGN-STATE.md.

## Goal
A local tool that maps a very large codebase into a queryable graph, then draws a plain-English interactive map from that same graph. It combines what Graphify (queryable graph for agents) and Floorplan (readable map for humans) each do half of. Research behind it: Graphify (Graphify-Labs/graphify, Apache-2.0, tree-sitter, about 40 languages, offline for code) and Floorplan (haydenschmitty/floorplan, MIT, the model reads the code to describe it, always needs a cloud model call).

## Scale and concurrency
- Built from the start for the biggest projects. Yardstick: Gecko (mozilla-central), tens of millions of LOC and several hundred thousand files (size from memory, verify when the corpus is set up). Gecko is not on the dev machine yet; the budgets below were measured on a depth-1 Linux kernel clone (97,267 files, 68,699 indexed, 1.88M nodes and 6.81M edges loaded) by `scripts/bench.sh`, on a 6-core host that other work kept at a load average of 20 to 25, so wall times are upper bounds. Re-measure on Gecko when it is set up; memory and time grow linearly with files.
- Budgets (Linux kernel, 68.7k indexed files; measured then rounded up):
  - Full index: 5 minutes wall under that load (283 s measured, 365 CPU-seconds; the pre-optimisation indexer took 483 s and 466 CPU-seconds in the same conditions). Peak memory 1.5 GiB (1469 MiB measured; it was 2.7 GiB). On disk: `graph.db` 1.2 GiB plus the indexer's `extraction-cache.db` 1.8 GiB.
  - Incremental index: 1 edited file 10 s (8.3 s measured), 100 edited files 12 s (10.2 s), nothing changed 2 s (1.8 s; was 20 to 27 s for every run). Peak memory 1 GiB (749 and 928 MiB, 142 MiB when nothing changed).
  - Query latency: 1 s at p50 for find, callers, impact and overview (755 to 856 ms measured). Almost all of it is the per-query staleness check (a walk of the tree plus a read of the file table), which grows with files and is still the next thing to cut.
  - Concurrency: 30 simultaneous queries on a stale tree start exactly one indexer, the other 29 report the stale warning and "indexing in progress", no errors.
  - Cluster (removed 2026-12-07 with the cluster crate): 15 s and 143 MiB for 65k files (388 components). Map top level (`/api/level`): 11 s at p50, over budget: it recomputes the cross-file links of all 6.8M edges on every request; storing or caching them is open work.
- Dozens of agents and any number of map views query one graph at the same time.

## Decisions
- Own tree-sitter indexer; Graphify is only a test oracle for cross-checking edge counts and missed files.
- Rust. One static binary. Nix flake plus GitHub release binaries (static Linux x86_64 and aarch64, macOS).
- One-shot CLI. `cartograph mcp` is a thin stdio process over the same graph file. No daemon; a foreground `cartograph watch` comes later.
- One graph per directory root, in `.cartograph/` inside it; the developer chooses monorepo root or per-repo. Everything below the root is one graph; files carry a repo tag from the nearest .git; a nested `.cartograph/` is skipped and reported.
- The map is written by an agent that reads the code (2026-12-07, replaces Leiden clustering; see DESIGN-STATE.md topic 20). The backend is an agent CLI with tool access: `claude -p` with read-only tools, or `codex exec`. A plain ollama prompt cannot read code, so offline mapping needs an agent CLI that drives a local model (not checked).

## Layers (Cargo workspace by feature; dependencies point one way: cli -> query/describe/map/index -> graph)
Crates: graph (types + SQLite store), index (walker + parsing), languages (one module per language and framework plugin), query, describe (mapping agent and backends), map (server + embedded frontend), cli (binary + MCP).

1. **index**: walks the root (respects .gitignore and `.cartographignore`), parses with tree-sitter in parallel, emits nodes and edges. Incremental by content hash, with a size plus modification-time check that skips reading a file the graph already hashed (only trusted for files left alone for 2 seconds before the run). What each file extracted lives in an `extraction-cache.db` beside the graph, so a run holds only the small part other files can see (definitions and non-call references) and builds facts one file at a time. Pure functions from file bytes to facts; I/O only in the walker.
2. **store**: SQLite in WAL mode. Integer ids, edge table indexed both directions, FTS5 for names, batched writes from one writer thread while parsers run in parallel. A first load goes in as one transaction with the secondary indexes and the word index built at the end, which beat row-by-row index upkeep because symbol ids are random 63-bit hashes. Deep traversals (impact, path) run in Rust over a small in-memory CSR slice built per query.
3. **cluster**: removed. Folder-seeded Leiden gave folder-shaped trees named after paths; the mapping agent (describe) builds the tree instead.
4. **query**: see Query contract.
5. **describe**: `cartograph describe` maps the project with an agent that reads the code, top-down. Pass 1, one session, reads manifests, READMEs, entry points and the graph (cartograph's own overview, find, explore) and splits the repo into systems: name, description, file patterns. Pass 2, one session per system in parallel with a bounded budget each, splits its system into subsystems and components: name, description, files, every file in exactly one component. Replies are validated as JSON before storage. Ids carry over by file overlap so descriptions and overrides survive remaps. Overrides in `.cartograph/overrides.toml` always win. Before the first run, or without a model, the tree says "Not mapped yet" with the command; queries need no model.
6. **map**: see Map.

## Graph model
- Node kinds: file, module, symbol (function, method, class, type), route, table, config key, hook.
- Edge kinds: contains, imports, calls, inherits, implements, reads, writes, handles_route, registers_hook, fires_hook, declared.
- Every edge: provenance (`extracted`, `inferred`, `declared`), file and line, and for `inferred` a short reason. Unresolved calls are kept as edges to an `unresolved` node so coverage is measurable.
- Symbol ids are stable across re-indexing: a hash of qualified name + file path + kind.

## Query contract
- Output is agents first: dense plain text, one line per node or edge with file:line; `--json` gives the full structure; MCP returns the same structure.
- Every query takes `--budget` (default about 2k tokens). Results are ranked (nearest, most connected, same component first), cut at the budget, and end with a footer: how many more exist and the exact follow-up command (`--component`, `--depth`, `--after <cursor>`).
- Name lookup is fuzzy (FTS5). Ambiguous names return ranked candidates (qualified name, file:line, component, edge count) each with a short stable id usable next (`callers @a3f9`). Qualified names and `file:line` resolve directly.
- Six MCP tools, each with `budget`: `overview`, `find`, `explore` (callers, callees, contains, depth), `path`, `impact`, `coverage`. The CLI mirrors them with aliases such as `callers` and `callees`.

## Languages and frameworks
- First: C/C++, Rust, JavaScript/TypeScript, PHP with Laravel as the first framework plugin (target: Mainstay). Python is not in the first set; its files show up as unparsed in `coverage`.
- Each language is a tree-sitter grammar, a `.scm` queries file and an optional small Rust module for resolution rules; frameworks have the same shape layered on a language. All compiled in, extra grammars behind Cargo features. No WASM plugins.
- C/C++: heuristics by default (include search over the tree, calls by name and enclosing scope, tagged `inferred`, ambiguous calls left unresolved); `compile_commands.json`, when present, gives exact include paths, defines and overload sets. No libclang.
- Each language has a fixture corpus of tricky cases that must resolve before it counts as supported.

## Freshness and concurrency
- Files keyed by content hash. `index` re-parses only changed files (git diff plus mtime check for dirty trees). Every query runs a cheap staleness check: few changed files re-index inline, many give a one-line warning with the graph's age. Components whose files changed are marked stale, not remapped inline; new files go to an "unplaced" bucket. A remap sends the agent only the stale systems and the unplaced files; pass 1 runs again only for files no system pattern covers.
- Many processes share one SQLite file. Readers never block on the writer. A lock file makes one process the indexer; the others serve the last committed snapshot and report "indexing in progress". A `jobs` table with claim rows deduplicates index and mapping work (simultaneous Map buttons and SessionStart hooks start one run), which also stops 30 agents all re-indexing the same stale files.
- Every query sits behind a small trait so a shared server can be added later if a benchmark (30 concurrent agents on Gecko) shows the file approach is not enough.

## Map
- `cartograph map` is a foreground command running a local HTTP server (bind 0.0.0.0, chosen port, offline, no external assets, frontend embedded in the binary). It streams only the visible level from SQLite. An unmapped or stale project shows "Not mapped yet" / "N parts stale" with a Map button that runs `describe` in the background with progress. The server lives only while the command runs. No static export.
- Boxes and arrows, one level at a time: the children of one node as named boxes with the description beneath, arrows for the strongest dependencies (thickness = edge count), at most about 50 boxes on screen. Click drills in, breadcrumb goes up, a side panel shows description, key symbols and the equivalent `cartograph` command.
- Frontend: React, with UI SDK (@ui-sdk/core, @ui-sdk/react, Vercel, Apache-2.0, beta) for panels and behaviours (side panel, breadcrumb, search combobox, trees, dialogs), and a canvas library (PixiJS or Konva, chosen at build time) drawing the boxes and arrows with our own layered layout. UI SDK stays limited to panels because it is beta and DOM-based. Each is a dependency needing approval at build time.
- No chat panel in the map. Search and drill-down only.

## Agent integration
- `cartograph install` registers the MCP server and adds a small skill/CLAUDE.md snippet saying when to call `overview`, `find`, `explore` first. Works for Claude Code, Codex and any MCP client.
- `cartograph install` also writes a Claude Code SessionStart hook into the project's `.claude/settings.json` that starts a background remap of unmapped and stale parts.
- Optional opt-in strict hook (PreToolUse, like Graphify's `--strict`) denies Read and Grep until a graph query has oriented the agent in the session. Off by default; it must allow Read and Grep when `coverage` says the relevant files are unparsed.

## Skip rules and privacy
- The walk respects .gitignore and `.cartographignore` (same syntax, read only by cartograph; the generic `.ignore` is not read, so ripgrep and cartograph exclusions stay separate). Vendored (third_party/, vendor/, node_modules/, *.min.js) and generated (generated-file headers) paths are indexed but tagged, de-ranked in queries and excluded from components by default (`--include-vendored`). Patterns are overridable in `.cartograph/config.toml`. Linked git worktrees below the root (a `.git` file pointing into a `worktrees/` folder) are skipped, since they hold the same code on another branch; a root holding only worktrees refuses to index and lists them. Submodules are still indexed.
- Secret files (.env, *.pem, key files, credential patterns) are never parsed or stored; `coverage` lists what was skipped and why.
- No telemetry, no network except the chosen describer backend. Query logs stay local.

## Differences from the two reference tools
- Remaps are incremental: only stale systems and unplaced files go back to the agent.
- Map and agent queries read the same graph.
- Parse failures are loud: coverage per language and per file. (Graphify silently drops files when a parser fails.)
- Blind spots declared: queues, cron, webhooks and runtime routes go in `links.yaml` in the target repo and become `declared` edges.
- Staleness shown: each description records the component hash it was written for; the map greys out components whose code has moved on.

## Milestones
1. **Index + store**, C/C++ and Rust first (Gecko), then TypeScript and PHP. `index`, `coverage`, `callers`. Cross-check against Graphify on two real repos; differences explained or fixed. First Gecko measurement sets the numeric budgets.
2. **Query layer + MCP + concurrency.** Six tools, budgets and footers, fuzzy lookup with stable ids, WAL multi-process with the indexer lock and jobs table, incremental re-index; a 30-agent test on Gecko.
3. **Cluster + describe.** Hierarchical components, pluggable backends, hash-keyed cache, overrides.
4. **Map.** Served React map, canvas boxes and arrows, panels, lazy describe from the map; headless-browser check.
5. **Laravel plugin, `links.yaml`, agent install and strict hook.**
6. **AI mapping** (2026-12-07, built on `feat/ai-mapping`): agent-written map replaces the cluster crate; Map button in herdr sidebar and map; SessionStart hook. Steps in "AI mapping build" below.
7. After real use: `watch`, more languages and git-diff impact summaries.

## Tests
- Per language: fixture repo with expected edges as a golden file; the test fails if an expected edge is missing or an unexpected `unresolved` appears.
- Incremental index equals a clean full index.
- Mapping: fake agent backend; JSON validation; every mapped file placed exactly once; remap touches only stale systems and unplaced files; ids carry over by file overlap.
- Concurrency: many readers during a write; one indexer under 30 simultaneous stale queries.
- Map: headless render of a fixture graph, no console errors.
- Benchmark script against Gecko recording index time, memory and query latency.

## Herdr mod
- A Herdr desktop app mod (Herdr.app 0.1.16; the API is `~/.config/herdr-app/AGENTS.md`, `herdr.d.ts` and `gpui-kit.d.ts`). Source in `integrations/herdr/`, installed by symlinking `~/.config/herdr-app/mods/cartograph` to it. Plain JavaScript on Herdr's gpui-kit, no dependencies.
- Data comes only from the CLI: `cartograph --json overview [--component <id>]` per expand, run with `exec` in the folder, cached per folder and component until Refresh. No Rust changes, no server.
- Sidebar (default, docked on the left next to the agents): follows the focused agent's or space's folder; the system > subsystem > component tree, foldable, name and one-line description per node, stale components greyed with "(stale)"; the selected node's description, key symbols and command under the tree; repo name and Refresh on top, file count and graph age at the bottom; clear states for cartograph not on PATH, no graph (shows `cartograph index`), indexing in progress and CLI errors (stderr shown as is); "Open full view".
- Full view (the same mod with props `{view: "full", folder, terminal}`): a new tab with the map and, split beside it, the focused agent's own terminal (`hc attach`), so the chat is the agent itself. Breadcrumb, the current component's children as boxes with descriptions, click drills in; a detail panel with description, key symbols, the equivalent command and "Ask agent about this", which types a prompt naming the component and its command into the agent's terminal (`hc send`).
- No arrows between boxes: the CLI JSON has no component-to-component links (they exist only in the map server's `/api/level`). The detail panel lists the strongest links instead, counted from `explore` on the box's key symbols.
- Map button (sidebar): runs `cartograph describe --background` and shows `cartograph --json describe --status` under it ("Not mapped yet", "N stale", progress, the last failure). A 2 s timer reads the status only while a run is live or just started and the window is visible; the tree reloads when a run finishes. "Update graph" only indexes.
- A `cartograph` prop, or the mod copy's `cartograph` localStorage key, points the mod at another executable (used for testing with a fake).

## AI mapping build (milestone 6)
Status (2026-12-07): all 13 steps built on `feat/ai-mapping`, each verified and pushed; not merged. Still to do on the Mac: the herdr visual check (herdr-mod-testing skill) and a `claude --restricted` smoke test with the MCP config. Choices made while building: DESIGN-STATE.md 20i.

Plan of 2026-12-07, stress-tested by a critic against the code; decisions in DESIGN-STATE.md 20 to 20g. Rust builds and tests run on the Linux VM (`./dev.sh cargo test --workspace`); this Mac has no cargo. CI tests only on pushes to main and runs `--locked`, so every Cargo.toml change carries a hand edit of `Cargo.lock`. Every commit compiles and passes its tests: new code is built beside the old, and each old module, test and flag is deleted in the commit that removes its last user. Chris's uncommitted herdr work (`toggle.js`, `panel-memory.js`, `panel-memory.test.mjs`) is never overwritten; commits stage explicit paths only.

### Agent contract
- Mapped files: `FileRow::is_mapped()` = status Parsed and neither vendored nor generated (replaces `cluster::is_clustered`, `crates/cluster/src/lib.rs:47`).
- Patterns (pure): a directory prefix ending in `/` or an exact relative path; a file belongs to the longest matching pattern. Rejected: leading `/`, `..`, `*`, empty, matching no file in scope, duplicates. `shortcut:` no globs; upgrade through the installed `ignore` crate if prefixes prove too coarse.
- Pass 1, one session, `--model claude-opus-5-5`: reads manifests, READMEs and entry points (Read, Glob, Grep) and the graph (cartograph `overview`, `find`, `explore`), given file counts per language and a folder digest (one line per folder, capped, "… N more omitted"). Reply `{"systems":[{"name","description","tags","patterns"}]}`, at most 30 systems. On a remap it gets the existing systems and only the files no pattern covers; a returned name matching an existing system (case-insensitive) extends its patterns. A new pattern that would take files another existing system owns is rejected (DESIGN-STATE 20h); every file in scope must land in a system.
- Pass 2, one session per system, `--model claude-sonnet-5-5`, at most 4 at once: given the system, its folder digest (full file list when it fits) and on a remap only its stale subtrees plus "keep names of parts whose purpose is unchanged". Reply `{"description","tags","parts":[...]}`; a part has `patterns` or `parts`, never both; at most one part may be `"rest": true`, only directly under the system (every file of the system no pattern claims; DESIGN-STATE 20h). At most 2 levels below a system, 50 parts per node, unique sibling names. Code expands patterns to files and requires every file in exactly one leaf; errors list up to 20 uncovered files.
- Text rules from `describe/src/output.rs` (name up to 60 characters, description up to 1200, 1 to 8 tags). One retry with the errors and the previous reply. Still failing: a remap keeps the old subtree; a first map leaves the system as one leaf holding its files, marked stale.
- Every agent call uses `--output-format json` and adds `total_cost_usd` to the run total. Ceiling $20 per run; per session `--max-budget-usd` is the smaller of the remaining run budget and the pass cap (pass 1 $5, pass 2 $1.50). A run that reaches the ceiling keeps the systems it saved; the next run continues.
- Claude command line (flags confirmed in `claude --help` 2.1.337 and by a nested call from inside a Claude Code session): `claude -p --model <m> --restricted --tools Read,Glob,Grep --mcp-config '{"mcpServers":{"cartograph":{"command":"<current_exe>","args":["mcp","--root","<root>"]}}}' --strict-mcp-config --allowedTools Read,Glob,Grep,mcp__cartograph__overview,mcp__cartograph__find,mcp__cartograph__explore --permission-prompts none --no-session-persistence --output-format json --max-budget-usd <b>`, working folder the root. Codex: `codex exec - --sandbox read-only --skip-git-repo-check -C <root>` with the MCP server through `-c mcp_servers.cartograph...` and `--output-last-message`; codex flags are unverified (not installed on the Mac).
- Storage, existing tables only: systems are level 0, parts levels 1 and 2, leaves own `files.component_id`; `components.name` and `descriptions.name` hold the agent's name; `descriptions.component_hash` is the member hash at commit. Pass-1 patterns live in `meta` under `map.systems` as `[{id, patterns}]`. Each system is saved on its own by a subtree writer that reads the old subtree, replaces it and writes `map.systems` in one transaction (never `DELETE FROM components` wholesale). Ids carry over by file overlap (`assign_ids`), with components outside the remapped systems reserved. A file whose content hash changed between run start and commit leaves its part stale. Readers tolerate system ids missing from `components`.
- Work selection (pure): stale systems (level 0 stale or with a stale description), systems whose patterns cover unplaced files (mapped files with `component_id` NULL), a pass-1 rerun for unplaced files no pattern covers. Staleness itself already comes from the loader (`graph/src/loader.rs`, `mark_component_and_ancestors_stale`).

### Runs, progress and triggers
- One run at a time: job kind `map`, key `run-N` (N+1 after Done, else N), claimed through the existing `claim_job`. A heartbeat every 60 s on a 5 min lease. `report_job` and every save require the run's owner and Claimed state; a run that updates 0 rows stops (lease taken over after a sleep).
- Status `{"mapped","systems","stale_systems","unplaced_files","job":{"state","running","detail","owner","claimed_at","finished_at"}}` from `cartograph --json describe --status` and `GET /api/map`; `detail` carries progress such as "pass 2: 3 of 12 systems mapped".
- `cartograph describe --background` prints nothing on stdout (SessionStart stdout becomes session context). It checks only that a graph exists and no run is live, then starts `describe` detached (stdin null, output to `.cartograph/describe.log`, own process group) and exits. The child indexes incrementally, then picks the work, then claims.
- Hook-started runs wait 6 h after the last finished run, failed ones included; the command and Map buttons do not wait. The SessionStart hook (matcher `startup`, written by `install`) also starts the first map.

### Steps (one conventional commit each)
1. `feat(graph): job progress, latest job, meta access and the mapped-file rule`: `report_job` (owner-checked), `latest_job`, `meta`/`put_meta`, `FileRow::is_mapped`, the subtree writer. Tests: progress only by the owner, heartbeat keeps the claim, takeover after the lease stops the old run, meta round trip, subtree replace leaves other systems and their stale flags untouched.
2. `refactor(graph): move component identity and member hash from cluster`: `identity.rs`, `member_hash`, `check_staleness` move into graph (which already depends on blake3), `assign_ids` gains reserved ids; cluster imports them from graph. No Cargo.toml change.
3. `feat(describe): validate pass replies against the file list`: `parse_json<T>`, patterns, pass-1 and pass-2 validation. Pure tests, including 5k synthetic files covered by prefixes and a rest part.
4. `feat(describe): pass prompts with a capped folder digest`: new module beside `prompt.rs`.
5. `feat(describe): agent command lines and cost accounting`: claude and codex constructors beside the existing ones, JSON result and cost parsing, `FakeBackend::answering(&[(needle, reply)])`.
6. `feat(describe): map runner`: work selection, claim, heartbeat, pass 1, parallel pass 2, subtree saves, cost ceiling, status. FakeBackend tests: first map; remap sends only stale subtrees and unplaced files; uncovered files rerun pass 1; ids, descriptions and overrides carry over; a failing system leaves the others saved and the job Failed with detail; a second claim gets HeldBy; an edit during the run leaves its part stale; the ceiling stops the run and the next continues.
7. `feat(cli): describe maps the project, with --background and --status`: `args.rs` (old describe flags and `ollama:` go), `commands/describe.rs`, `query/src/render.rs:268` says "not mapped yet; run `cartograph describe`". Tests with a fake `claude` script on PATH: two parallel `--background` starts give one run, `--background` returns at once with empty stdout, `--status` JSON, cooldown after a failed run.
8. `build(map): pin esbuild as a devDependency`: `crates/map/frontend/package.json` and its lockfile (also fixes `release.yml`'s `npm ci && npm run build`).
9. `feat(map): Map button with progress replaces describe-on-open`: `GET`/`POST /api/map`, `MapServer::bind(store, addr, start)`, `cli/commands/map.rs` builds the starter; frontend `MapBar.jsx` (polls every 2 s while running), `api.js`, `App.jsx`, `SidePanel.jsx`, rebuilt `dist/`. Deletes `map/src/describe_on_open.rs`, `describe/src/service.rs`, `source.rs`, the old prompt, `describe/tests/describe.rs` and the ollama backend.
10. `feat(cli): install writes a SessionStart hook that maps in the background`: `with_strict_hook` generalised to `with_hook(event, matcher, command)`; idempotent, foreign hooks kept.
11. `feat(herdr): Map button with progress; Update graph only indexes`: `model.js` (`mapButton`, `parseMapStatus`), `cli.js`, `source.js`, `sidebar.js` (timer polls status only while a run is live and the window is visible), `parts.js` ("Not mapped yet"), `main.js` passes `cx` to `init`; `node --test` here and a visual check with the herdr-mod-testing skill.
12. `refactor!: remove the cluster crate and the cluster command`: `crates/cluster`, `commands/cluster.rs`, the `Cluster` args, `stale_components.rs` and its two calls (`commands/index.rs:10`, `auto_index.rs:167`), workspace and cli Cargo.toml lines with the `Cargo.lock` hand edit, `scripts/bench.sh` cluster stage, doc comments naming cluster; cli tests `queries.rs` and `map.rs` map with the fake `claude`.
13. `docs: mark AI mapping built`.

### Open risks
- Codex flags, Opus and Sonnet behaviour on long replies, and herdr's `exec` handling of detached children are unverified.
- Every new file in a system costs a pass-2 call for its stale subtree; the cooldown and ceiling bound it.
- `/api/level` is still 11 s at p50 at kernel scale; not part of this work.

## Still to settle at build time
- Overrides are keyed by component id (`["#12"]`), names still accepted.
- Canvas library (PixiJS or Konva).
- Dependency list (tree-sitter crates, rusqlite, React, UI SDK, canvas library): each needs Chris's approval before it is added.
- Embedding-based search: leaning FTS only.
