# Codex Source

Data source:

```text
${CODEX_HOME:-~/.codex}/sessions/
${CODEX_HOME:-~/.codex}/archived_sessions/
```

When both directories contain the same relative JSONL path for one Codex home,
the active `sessions/` copy wins.

Relevant JSONL event:

- `type === "event_msg"`
- `payload.type === "token_count"`
- `payload.info.total_token_usage` is cumulative.
- `payload.info.last_token_usage` is the current turn delta.
- If only cumulative totals exist, subtract prior totals to recover deltas.

Relevant speed-setting event in Codex CLI 0.144.0 and later:

- `type === "event_msg"`
- `payload.type === "thread_settings_applied"`
- `payload.thread_settings.service_tier === "priority"` (or legacy `"fast"`) selects Fast.
- `payload.thread_settings.service_tier === "default"` selects Standard. Codex Desktop spells the same tier `"standard"`; both appear in the same CLI version, so this is a value mapping and not a version split.
- Token usage inherits the latest recognized setting in the rollout. A settings event without a `service_tier` key leaves the previous tier in place (auto-review threads emit these); a tier that is present but unrecognized clears it so a stale value is not inherited.
- `thread_settings_applied` is not emitted per turn, so short rollouts carry no tier at all and stay unclassified for report policy to resolve.

MultiAgent V2 subagent and fork replay accounting:

- A child rollout can contain a copied prefix of its parent's token history.
- This personal branch intentionally counts every distinct `token_count` row in
  `thread_spawn` and `forked_from_id` files, including that inherited prefix.
- Normal within-file cumulative-snapshot suppression still applies, so an exact
  repeated cumulative total is not counted twice.
- The copied rows are a personal usage-accounting convention, not evidence that
  Codex billed the inherited history again.

Token mapping:

- `input_tokens` - total input tokens.
- `cached_input_tokens` - cached prompt tokens.
- `output_tokens` - completion tokens, including reasoning cost.
- `reasoning_output_tokens` - informational breakdown; already included in output billing.
- `total_tokens` - provided directly or recomputed as input plus output for legacy entries.

Pricing uses model metadata from `turn_context`. Early sessions without metadata fall back to `gpt-5`, mark `isFallbackModel === true`, and expose fallback rows as approximate in aggregate JSON.

`codex-auto-review` is a server-routed alias and does not expose its effective model in the log. The adapter uses a manually curated timeline for API-equivalent cost estimates and keeps those events marked as fallback models. OpenAI announced a GPT-5.4 to GPT-5.6 Luna transition on 2026-07-30, so events from that date onward resolve to `gpt-5.6-luna`; events from 2026-03-05 through 2026-07-29 resolve to `gpt-5.4`. Server-side routing or catalog overrides can make the effective model differ from this estimate.
