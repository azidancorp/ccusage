# Codex Source

Data source:

```text
${CODEX_HOME:-~/.codex}/sessions/
${CODEX_HOME:-~/.codex}/archived_sessions/
```

Rollouts are plain `.jsonl` or Zstandard-compressed `.jsonl.zst`. Compression does not
change the session ID. When both encodings of a rollout exist in one directory, the
plain copy wins, as it does in Codex. When both directories contain the same relative
rollout path for one Codex home, the active `sessions/` copy wins regardless of encoding.

Relevant JSONL event:

- `type === "event_msg"`
- `payload.type === "token_count"`
- `payload.info.total_token_usage` is cumulative.
- `payload.info.last_token_usage` is the current turn delta.
- If only cumulative totals exist, subtract prior totals to recover deltas.

Automatic compaction usage is recorded separately:

- A top-level `token_usage_record` carries `payload.response_id` and `payload.usage`.
- Count it only when its response ID matches a `compacted` item's `payload.compaction_response_id`, in either record order.
- Local compactions also emit an advancing `token_count` between the response record and marker. When that snapshot accounts for the record's request usage or matches its cumulative `thread_token_usage`, do not add the usage again. Remote v2 compactions lack this advance.
- Keep its request timestamp and recorded service tier. Missing model metadata uses the active `turn_context` and marks the attribution as a fallback.
- Compaction usage does not advance the normal cumulative baseline or change the active turn model.
- Deduplicate copied compactions by response ID. Retain the first file's session, timestamp, and model attribution even when files are parsed in parallel; merge service tiers across copies.
- Pending and matched compaction IDs are part of the serialized parser state, so the append-aware group cache can match a marker appended after its usage record. Compressed rollouts are never resumed from an offset; a change to one rebuilds the cache.

Relevant speed-setting event in Codex CLI 0.144.0 and later:

- `type === "event_msg"`
- `payload.type === "thread_settings_applied"`
- `payload.thread_settings.service_tier === "priority"` (or legacy `"fast"`) selects Fast.
- `payload.thread_settings.service_tier === "flex"` selects Flex.
- `payload.thread_settings.service_tier === "default"` selects Standard. Codex Desktop spells the same tier `"standard"`; both appear in the same CLI version, so this is a value mapping and not a version split.
- Token usage inherits the latest recognized setting in the rollout, starting at the following `turn_context` (personal). A settings event without a `service_tier` key leaves the previous tier in place (auto-review threads emit these); a tier that is present but unrecognized clears it so a stale value is not inherited.
- `thread_settings_applied` is not emitted per turn, so short rollouts carry no tier at all and stay unclassified for report policy to resolve.

Subagent and fork replay accounting (`replay.rs`):

- A child rollout starts with a copy of its parent's token history. Its first line is
  a `session_meta` naming the parent in `payload.forked_from_id` or
  `payload.source.subagent.thread_spawn.parent_thread_id`.
- The child's leading usage events that equal the parent's usage, in order, up to the
  fork's `session_meta` timestamp, are the copy and are not counted. The first event
  that differs, and everything after it, is the child's own usage.
- When the parent log is missing or nothing matches, Codex rewrote the copy to the
  fork instant: the leading burst of usage events written less than a second apart
  is skipped instead.
- Copied compactions are recognized by response ID against the parent's compactions
  recorded before the fork.
- The per-file event cache stores every event a file records and drops the copy
  after loading. The append-aware group cache stores how far each fork that was
  still inside its copy has matched, and resumes from there.

Token mapping:

- `input_tokens` - total input tokens.
- `cached_input_tokens` - cached prompt tokens.
- `output_tokens` - completion tokens, including reasoning cost.
- `reasoning_output_tokens` - informational breakdown; already included in output billing.
- `total_tokens` - provided directly or recomputed as input plus output for legacy entries.

Pricing uses model metadata from `turn_context`. Early sessions without metadata fall back to `gpt-5`, mark `isFallbackModel === true`, and expose fallback rows as approximate in aggregate JSON.

`codex-auto-review` is a server-routed alias and does not expose its effective model in the log. The adapter uses a manually curated timeline for API-equivalent cost estimates and keeps those events marked as fallback models. OpenAI announced a GPT-5.4 to GPT-5.6 Luna transition on 2026-07-30, so events from that date onward resolve to `gpt-5.6-luna`; events from 2026-03-05 through 2026-07-29 resolve to `gpt-5.4`. Server-side routing or catalog overrides can make the effective model differ from this estimate.

For project reports, missing directories normally produce an unknown project. Session metadata with `source: "ccusage_reconstruction"` and no `cwd` instead identifies restored historical usage, labelled `Restored usage (project unavailable)`. A recorded directory takes precedence over the restoration marker. Project filters still require an actual recorded directory.
