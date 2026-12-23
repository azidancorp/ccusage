# Devin CLI Data Source

ccusage reads assistant model-call records from Devin CLI's local SQLite
session database and exposes the same focused and unified reports as the other
supported sources.

## Focused Views

```bash
ccusage devin daily
ccusage devin weekly
ccusage devin monthly
ccusage devin session
```

Use `ccusage daily`, `ccusage weekly`, `ccusage monthly`, or `ccusage session`
to include Devin alongside every other detected source.

## Data Source

The adapter scans every `sessions.db` one level below the release-channel
directories matching `cli*` under `$XDG_DATA_HOME/devin/`, or under
`~/.local/share/devin/` when `XDG_DATA_HOME` is unset or relative. This covers
both the stable `devin/cli/sessions.db` and release channels such as
`devin/cli-next/sessions.db`; databases are deduplicated by canonical path.

Devin writes this database live in WAL mode. ccusage opens it read-only with a
busy timeout and never modifies the database, journal, or WAL.

## What Is Counted

Devin records model calls as serialized chat messages in `message_nodes`, with
the session model and working directory in `sessions`. Every assistant row in
every session is counted rather than only `main_chain_id` rows: subagent,
abandoned-branch, and pre-compaction generations are real usage.

Compaction and forking can copy a generation into another node or session.
Copied rows keep the same generation identity, so entries are deduplicated
globally by `metadata.request_id`, falling back to `message_id`, with the
first copy in row order winning. Distinct branch or subagent generations have
distinct generation IDs and remain separate model calls.

Assistant rows carry usage in `chat_message.metadata.metrics`:

- `input_tokens` maps directly to input tokens; it already excludes cache reads
- `output_tokens` maps to output tokens
- `cache_read_tokens` maps to cache-read input tokens
- `cache_creation_tokens` maps to cache-created input tokens

Missing or null metrics count as zero, rows whose four buckets are all zero are
skipped, and `context_input_tokens` is never added separately because it is
input plus cache read. The timestamp is `metadata.created_at`, then
`metadata.started_generation_at`, then the integer `message_nodes.created_at`
epoch value. The model is `metadata.generation_model`, then `sessions.model`.
Project attribution and the `--directory` filter use
`sessions.working_directory`, so Devin also appears in
[project reports](/guide/project-reports).

## Cost Calculation

The local database has no trustworthy per-event cost or credit record, so cost
in `calculate` and `auto` modes is an estimate from ccusage's pricing map; see
[Cost Modes](/guide/cost-modes). Devin's internal `swe-*` models have no
catalog pricing and warn as unpriced unless the operator supplies
[pricing overrides](/guide/config-files#pricing-overrides). Public Gemini,
Claude, GPT, DeepSeek, and Ergo generation IDs with an effort suffix resolve to the
base model's catalog price: for example, `gemini-4-neon-high` uses the
`gemini-4-neon` rates. DeepSeek deployment IDs such as
`deepseek-v4-1-flash-1214-high` use the flat peak `deepseek-flash` rates
because Devin does not record a first-party DeepSeek route.

## Out of Scope

ATIF transcript exports, blocks/statusline quota windows, credit/ACU totals,
the experimental file session store, hidden-session semantics, Windows paths,
`DEVIN_SESSIONS_DIR`, and `CHISEL_SESSION_DB` are not read.
