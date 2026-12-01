# ccusage-adapter-devin

The Devin CLI adapter reads assistant model-call records from Devin CLI's local
SQLite session database and turns them into the entries used by focused and
unified reports.

## Data source

The adapter scans every `sessions.db` one level below the release-channel
directories matching `cli*` under:

```text
$XDG_DATA_HOME/devin/
```

When `XDG_DATA_HOME` is unset or relative, the data root is
`~/.local/share/devin/`. In practice this covers both
`devin/cli/sessions.db` and release channels such as
`devin/cli-next/sessions.db`. Databases are deduplicated by canonical path.

Devin writes this database live in WAL mode. The adapter opens it read-only
with a busy timeout and does not modify the database, journal, or WAL.

## Accounting rules

Devin records model calls as serialized chat messages in `message_nodes`, with
the session model and working directory in `sessions`. The adapter scans every
assistant row in every session rather than following `main_chain_id`: subagent,
abandoned-branch, and pre-compaction generations are real usage.

Compaction and forking can copy a generation into another node or session.
Copied rows keep the same generation identity, so entries are deduplicated
globally by `metadata.request_id`, falling back to `message_id`. Rows are read
in `row_id` order and the first copy wins. Distinct branch or subagent
generations have distinct generation IDs and remain separate model calls.

Assistant rows carry usage in `chat_message.metadata.metrics`:

- `input_tokens` maps directly to input tokens; it already excludes cache reads.
- `output_tokens` maps to output tokens.
- `cache_read_tokens` maps to cache-read input tokens.
- `cache_creation_tokens` maps to cache-created input tokens.
- missing or null metrics count as zero; rows whose four buckets are all zero are skipped.
- `context_input_tokens` is input plus cache read and is never added separately.

The timestamp is `metadata.created_at`, then `metadata.started_generation_at`,
then the integer `message_nodes.created_at` epoch value. The model is
`metadata.generation_model`, then `sessions.model`. Project attribution and the
working-directory filter use `sessions.working_directory`.

## Cost limits

The local database has no trustworthy per-event cost or credit record. Cost in
`calculate` and `auto` modes is therefore an estimate from ccusage's pricing
map. Devin's internal `swe-*` list rates live in the operator's
`pricingOverrides` configuration. Public Gemini generation IDs with an effort
suffix resolve to the base Gemini model's catalog price: for example,
`gemini-4-neon-high` uses the `gemini-4-neon` rates.

ATIF transcript exports, blocks/statusline quota windows, credit/ACU totals,
the experimental file session store, hidden-session semantics, Windows paths,
`DEVIN_SESSIONS_DIR`, and `CHISEL_SESSION_DB` are outside this adapter's current
scope.

## Testing

```text
cargo test -p ccusage-adapter-devin
```
