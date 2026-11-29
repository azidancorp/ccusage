# Devin CLI Adapter — Personal Branch Plan

Date: 2026-11-29
Target: `personal` only. Not intended for upstream.
Verified against: `personal` `c916d811`, Devin CLI `3000.15.14`, local `sessions.db` (schema migration 21).
Supersedes the earlier upstream-oriented draft by Devin (session `beautiful-pond`).

## 1. Scope

In scope:

- `ccusage devin daily|weekly|monthly|session`
- Devin in the unified `ccusage daily|weekly|monthly|session`, in `--directory` filtering, and in `ccusage projects`
- cost estimates from Devin's published list rates via `pricingOverrides`

Deliberately out of scope:

- upstream submission, the docs site guide, redacted upstream fixtures, maintainer coordination
- `blocks`/`statusline`, credits/ACUs, ATIF transcript files, the experimental `DEVIN_SESSION_STORE=files` store, Windows
- `DEVIN_SESSIONS_DIR` and `CHISEL_SESSION_DB` overrides (not used on this machine)
- hidden-session and deleted-session handling (not used here): no filter, so every session counts
- mapping third-party model IDs run through Devin (e.g. `claude-fable-5-2-high-fast`); they show as missing pricing until needed
- dated promotional pricing

## 2. Source facts (verified on this machine)

Database: `~/.local/share/devin/cli/sessions.db` (`$XDG_DATA_HOME` replaces `~/.local/share`). It is SQLite in WAL mode and written live by Devin, so open it read-only. Release channels use sibling directories (`~/.local/share/devin/cli-next/` exists here, without a database yet).

Columns the adapter needs:

- `message_nodes`: `row_id`, `session_id`, `chat_message` (JSON text), `created_at` (INTEGER, Unix seconds)
- `sessions`: `id`, `model`, `working_directory`

Fields in an assistant `chat_message`:

- `role`, `message_id`
- `metadata.request_id`, `metadata.created_at` (RFC3339, 9-digit fraction, `Z`), `metadata.started_generation_at`, `metadata.generation_model`
- `metadata.metrics.input_tokens`, `output_tokens`, `cache_read_tokens`, `cache_creation_tokens`

Facts that shape the rules:

| Fact | Evidence |
|---|---|
| Compaction, subagents and `/fork` copy rows | 3,235 assistant rows hold 1,445 unique generations; summing raw rows overcounts 2.27× |
| Copies are identical except the row's own `created_at` | 0 of 1,445 differ in payload; 808 differ in node time |
| Most usage is off the visible conversation chain | `beautiful-pond`: 82 visible generations of 1,218 |
| `input_tokens` already excludes cached input | `context_input_tokens = input + cache_read` in 3,223 of 3,223 rows |
| Null counts are normal | `cache_read_tokens` null in 175 rows; `input_tokens` null in 4 aborted rows (output 0); `cache_creation_tokens` null in every row |
| ccusage's SQLite has no JSON functions | `SQLITE_OMIT_JSON` in `.cargo/config.toml`; `json_extract` fails with "no such function"; `PRAGMA table_info` returns nothing |
| The schema changes often | migrations 14–21 applied on 2026-11-28 across two upgrades |
| `request_id` and `message_id` are 1:1 | 1,445 of each |

## 3. Accounting rules

1. Read every assistant row in every session. Do not follow `main_chain_id`: subagent and pre-compaction generations are real usage.
2. Dedupe across all rows and sessions. Key: `request_id`, else `message_id`. The lowest `row_id` wins.
3. Map tokens directly: `input_tokens` → input, `output_tokens` → output, `cache_read_tokens` → cache read, `cache_creation_tokens` → cache write. Missing or null → 0. Skip rows whose four counts are all 0 (aborted generations). Never add `context_input_tokens`.
4. Timestamp: `metadata.created_at`, else `metadata.started_generation_at`, else `message_nodes.created_at` (Unix seconds; use `epoch_secs_or_millis`). Parse strings with `jiff`, which handles nanoseconds; ccusage's `parse_ts_timestamp` accepts only milliseconds. With no usable time, skip the row with `SkipKind::InvalidTimestamp`.
5. Model: `metadata.generation_model`, else `sessions.model`. Pass the recorded ID as the `Exact` candidate.
6. Session and project: `session_id` comes from `message_nodes.session_id`. `project_path` and `cwd` both come from `sessions.working_directory`. A row with no session row is kept with session `unknown`, project `Devin CLI`, and `cwd: None`.
7. Schema check: read column names with `SELECT * FROM <table> LIMIT 0`. A missing required column gives one `SkipKind::Invariant` diagnostic for that database. Do not gate on the migration version.
8. Skip non-assistant rows silently. Invalid JSON gives `SkipKind::InvalidData`, without row content in the message.

## 4. Implementation

Base: port `ktctakigawa/ccusage` branch `feature/devin-cli` (head `abd6c8dd`; adapter commit `0c1be134`, registration commit `f74c3d05`). Its origin is recorded here for provenance; this private personal branch does not use commit co-author trailers.

Keep from the fork:

- Rust-side parsing with a narrow serde struct (not SQL JSON)
- the `SELECT * LIMIT 0` schema check
- null → 0 and the all-zero skip
- `jiff` timestamp parsing
- the descriptor: `SessionShape::WithActivity`, `TableStyle::AutoCacheCreation`, `Detection::NonEmptyOrHasData(paths::has_data)`, id `devin`, label `Devin CLI`
- reading the environment through ccusage's `Environment`, which keeps tests isolated

Change from the fork:

| Fork | Change |
|---|---|
| dedupe key `message_id` | `request_id`, fallback `message_id` |
| timestamp `created_at` → node time | add the `started_generation_at` step |
| no `cwd` | set `cwd` (required by personal's `LoadedEntry`; the fork does not compile without it) |
| `CHISEL_SESSION_DB` override, devin-switch scan, Windows path | scan `<data>/devin/cli*/sessions.db` one level deep; dedupe with `path_identity` |
| golden matrix, docs guide | drop |

New files:

- `rust/adapters/devin/Cargo.toml` (package `ccusage-adapter-devin`)
- `rust/adapters/devin/README.md`: source path, the accounting rules above, the known limits
- `rust/adapters/devin/src/{lib.rs, paths.rs, loader.rs, parser.rs}`

Edited files (mirror what `zcode` has in each):

- `rust/Cargo.toml` (workspace member and dependency) and `rust/Cargo.lock`
- `rust/crates/ccusage-cli/src/agents.rs`: `Devin => "devin", "Devin CLI", &[];` in `agents!`
- `rust/crates/ccusage-cli-parser/src/parser/agents.rs`: add to the basic-agent arm
- `rust/crates/ccusage-cli-parser/src/cli-commands.json`: the root listing and `devin` report commands
- `rust/crates/ccusage-adapter-all/Cargo.toml`, `src/lib.rs` (import and `run` arm), `src/sources.rs` (`&devin::SOURCE`)
- `apps/ccusage/config-schema.json`: regenerate with `just schema`; do not hand-edit
- CLI parser help snapshots: review and accept

Put Devin at the same position in `agents!` and in `sources.rs` (e.g. last, after `Dsh`); `registry_matches_the_cli_source_order` checks that they match.

## 5. Pricing

Approach: `pricingOverrides` in your ccusage config, the same as StepFun's `step-5-preview` (operator config `~/.claude/ccusage.json`, under `defaults`). Merge the new keys into the existing `pricingOverrides`; do not replace the StepFun entries. No core pricing code changes.

Rates: Devin's published list rates (<https://docs.devin.ai/desktop/models>, fetched 2026-11-29). The SWE-2 and SWE-2 Flash Ultrafast rows come from `devin models list`. Prices per 1M tokens:

| Model IDs | Input | Output | Cache read | Cache write |
|---|---:|---:|---:|---:|
| `swe-2-1`, `-low`, `-medium`, `-high`, `-xhigh`, `-max` | 2.00 | 10.00 | 0.20 | 0 |
| `swe-2-1-lightning`, `swe-2-1-{low,medium,high,xhigh,max}-lightning` | 5.00 | 25.00 | 0.50 | 0 |
| `swe-2-medium`, `-high`, `-max` | 3.00 | 15.00 | 0.30 | 0 |
| `swe-2-{medium,high,max}-lightning` | 1.00 | 5.00 | 0.10 | 0* |
| `swe-2-flash-medium`, `-high`, `-max` | 0.10 | 0.50 | 0.01 | 0.125 |
| `swe-2-flash-{medium,high,max}-lightning` | 1.00 | 5.00 | 0.10 | 0* |
| `swe-1-6`, `swe-1-7`, `swe-1-7-medium` | 0.50 | 2.50 | 0.20 | 0 |

\* Not published. Devin records no cache writes, so the value has no effect.

Why list rates and not the dated promotions: ccusage prices Claude and Codex at list rates whatever plan you are on, and Devin's free and discounted windows work like a plan discount. `pricingOverrides` is flat in any case. As a result, reports show list-price value: 2026-11-29 comes to about $45.92, although SWE-2.1 is free for self-serve until 2026-12-08.

Overrides take per-token values (per-1M ÷ 1,000,000). Start with the two IDs used so far:

```json
"pricingOverrides": {
  "swe-2-1-high": {
    "inputCostPerToken": 0.000002,
    "outputCostPerToken": 0.00001,
    "cacheReadInputTokenCost": 0.0000002,
    "cacheCreationInputTokenCost": 0
  },
  "swe-2-flash-medium": {
    "inputCostPerToken": 0.0000001,
    "outputCostPerToken": 0.0000005,
    "cacheReadInputTokenCost": 0.00000001,
    "cacheCreationInputTokenCost": 0.000000125
  }
}
```

Add other IDs from the table when a missing-pricing warning names them. The default `auto` mode works because Devin records no cost of its own. Devin's prices change often (its pricing page changed during the day on 2026-11-29), so re-check the page now and then.

## 6. Tests

Adapter unit tests, using small SQLite databases built in the test as the fork does:

1. One assistant row maps to the right buckets; user, tool and system rows are ignored.
2. Null `cache_read_tokens` → 0; an aborted row (null input, 0 output) is skipped without a diagnostic; null `cache_creation_tokens` everywhere.
3. Two copies with the same `request_id`, different node `created_at`, in different sessions → one entry.
4. Distinct `request_id`s on branch or subagent rows → both counted.
5. A nanosecond timestamp parses. Missing `created_at` → `started_generation_at`. Both missing → node seconds.
6. Missing `generation_model` → `sessions.model`.
7. A missing session row → kept with the fallbacks and `cwd: None`.
8. `cwd` equals `working_directory`.
9. A missing required column → one diagnostic, no panic. Invalid JSON → `InvalidData` without content.
10. Paths: finds databases in both `cli/` and `cli-next/`; honors `XDG_DATA_HOME`; nothing found → no data.

CLI and registry: a parser test for `ccusage devin daily --json`; the existing
`registry_matches_the_cli_source_order` passes; review the help snapshots. Add
minimal focused golden-matrix coverage because this workspace requires every CLI
agent to be registered there; unified goldens change as a consequence.

Run:

```sh
cargo test --manifest-path rust/Cargo.toml -p ccusage-adapter-devin
just rust::test
```

Real-data check: install with `just rust::install`. Snapshot the live database
first with SQLite `.backup` because the current session keeps writing to it,
then compare `TZ=UTC ccusage devin daily --json --offline` against the oracle
on that same snapshot. The oracle uses the system `sqlite3`, which has JSON support; it is only a cross-check, not part of the adapter.

```sh
sqlite3 -header -column "file:$HOME/.local/share/devin/cli/sessions.db?mode=ro" "
with a as (
  select m.row_id,
    coalesce(nullif(json_extract(chat_message,'\$.metadata.request_id'),''), json_extract(chat_message,'\$.message_id')) k,
    substr(json_extract(chat_message,'\$.metadata.created_at'),1,10) day,
    coalesce(json_extract(chat_message,'\$.metadata.metrics.input_tokens'),0) i,
    coalesce(json_extract(chat_message,'\$.metadata.metrics.output_tokens'),0) o,
    coalesce(json_extract(chat_message,'\$.metadata.metrics.cache_read_tokens'),0) cr,
    coalesce(json_extract(chat_message,'\$.metadata.metrics.cache_creation_tokens'),0) cw
  from message_nodes m where json_extract(chat_message,'\$.role')='assistant'),
f as (select * from a where row_id in (select min(row_id) from a group by k) and i+o+cr+cw > 0)
select day, count(*) generations, sum(i) input, sum(o) output, sum(cr) cache_read, sum(cw) cache_write, sum(i+o+cr+cw) total
from f group by day;"
```

At 2026-11-29 16:15 UTC this gave 1,441 generations and 145,136,379 tokens. The database keeps growing, so run the oracle and the report at the same time.

## 7. Ledger and upkeep

- Add a "Devin CLI Source" section to `PERSONAL_BRANCH_CHANGES.md` covering what it reads, the accounting rules in brief, where the pricing overrides live, the fork credit, and the files that can conflict on upstream merges: `agents.rs`, parser `agents.rs`, `cli-commands.json`, adapter-all `lib.rs`/`sources.rs`/`Cargo.toml`, `rust/Cargo.toml`/`Cargo.lock`, `config-schema.json`.
- Add the Devin adapter tests to step 3 of the ledger's Merge Audit Checklist.
- After a Devin update: if reports show an unsupported-schema diagnostic or diverge from the oracle, list the table columns and update the required-column list.

## 8. Later, only if needed

- Speed. The database grew 49 MB in two days. If scans get slow, add the SQL prefilter `instr(chat_message, '"metrics":{') > 0`, which only assistant rows contain today and which skips about 60% of the bytes; confirm the totals still match the oracle. Alternatively, reuse OpenCode's database-plus-WAL entry cache (`load_linked_entries_with_cache` in `rust/adapters/common/src/cache.rs`).
- Third-party models through Devin: add a `pricingOverrides` entry for the exact ID, or write a Devin ID mapper. The mapper would strip `-low/-medium/-high/-xhigh/-max/-none` and handle `-fast`, `-priority` and `-1m`.
- Dated promotional pricing: core `PricingSchedule` entries. This needs built-in rows whose provider passes `direct_providers_cover_every_curated_vendor`.
- `DEVIN_SESSIONS_DIR`, if you ever relocate the database. Verify its layout first: Devin's changelog wording suggests `<dir>/sessions.db`, third-party tools assume `<dir>/cli/sessions.db`.

## 9. Done when

- `TZ=UTC ccusage devin daily --json --offline` matches the oracle exactly, per day.
- `ccusage daily` lists Devin once; `ccusage daily --directory ~/AQL/AI/ccusage` includes Devin sessions from that directory; `ccusage projects` attributes them.
- `swe-2-1-high` is priced at list rates, with no missing-pricing warning for configured IDs.
- `just rust::test` passes and the ledger is updated.
