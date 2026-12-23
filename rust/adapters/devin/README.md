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

## Incremental row cache

When ccusage's persistent usage cache is enabled, the adapter keeps a versioned
row cache per database in the standard usage-cache root (for example
`$XDG_CACHE_HOME/ccusage/usage-rust/devin-rows-v3-*.cache`). Each run scans rows
in `row_id` order and reads the physical SQLite rowid, `session_id`, row
`created_at`, payload storage type and bytes, plus the joined session id,
model, and working directory. The payload bytes are hashed with two
differently seeded XXH64 passes and that digest is part of the row
fingerprint. A cached row is reused only when the whole fingerprint matches, so unchanged rows avoid JSON parsing and semantic
analysis even though their bytes still have to be read for the digest.

Reading payload bytes is deliberate correctness behavior, not an oversight:
Devin's schema has an `AFTER UPDATE OF chat_message` trigger, so payloads are
not structurally immutable, and a same-length metrics edit would otherwise be
indistinguishable without a digest. SQLite exposes no portable digest function
in this build, so the adapter performs the hash after SQLite returns the raw
column bytes. XXH64 is a fast non-cryptographic checksum, so this is not a
security boundary; two differently seeded 64-bit passes make accidental
same-length payload collisions negligible for already-trusted local data.

The cache stores canonical pre-pricing facts: dedupe key, timestamp, token
buckets, raw model, session id, working directory, and message id. It does not
store final costs or report rows; dedupe, project filtering, date conversion,
pricing, and aggregation are rerun on every invocation. Cache writes happen
only after a complete successful snapshot scan and a repeated database-state
check, use atomic replacement, and include the database file identity. On Unix
that identity includes the device and inode, so replacing `sessions.db` at the
same path does not reuse the old database's rows. Platforms without a reliable
file identity conservatively use the uncached scan. Schema changes invalidate
all cached outcomes for that database, and missing required schema prevents
cache use at all.

Deleting rows, appending rows, changing session metadata, changing any payload
byte, replacing the database file, or changing the schema is detected. Hash
collisions remain theoretically possible but are outside the practical trust
model for this local consistency check. There is also a short race between
the final state check and the atomic cache write; mutations visible in the
digest or metadata are rejected by the next scan.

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
`pricingOverrides` configuration. Devin appends the reasoning effort to public
generation IDs; Gemini, Claude, GPT, DeepSeek, and Ergo IDs with an effort suffix
resolve to the base model's catalog price: for example, `gemini-4-neon-high`
uses the `gemini-4-neon` rates and `claude-fable-5-2-high` uses
`claude-fable-5-2`. DeepSeek deployment IDs such as
`deepseek-v4-1-flash-1214-high` use the flat peak `deepseek-flash` rates because
Devin does not record a first-party DeepSeek route. Devin's
context compactor is logged as `compactor` and labelled "Compactor (Luna)"; it
is priced at the `gpt-6-luna` catalog rates, which match Devin's listed Luna
price.

ATIF transcript exports, blocks/statusline quota windows, credit/ACU totals,
the experimental file session store, hidden-session semantics, Windows paths,
`DEVIN_SESSIONS_DIR`, and `CHISEL_SESSION_DB` are outside this adapter's current
scope.

## Testing

```text
cargo test -p ccusage-adapter-devin
```
