# Personal Branch Divergence Ledger

This is the authoritative inventory of intentional behavior on `personal` that
differs from `main`. Update it whenever `main` is merged, a personal policy is
changed, or an upstream change absorbs a divergence. Generated schemas,
snapshots, and documentation that merely expose one of these behaviors do not
need separate entries.

## Audit Baseline

- Last audited: 2026-11-29. Fast-forwarded local `main` to `upstream/main`
  `5a60e73d` (691 commits) and merged it into `personal`. Upstream rewrote the
  adapter layer (`UsageSource`/`EntrySource`, `SourceRow`/`ReportRow`), deleted
  the Codex `loader.rs` and the root `commands/mod.rs`, and rebuilt Codex fork
  replay around thread-ID markers and prefix/suffix matching. Resolution:
  - Adopted upstream's recordless dedupe (identical timestamp, model and usage
    across unrelated sessions count once). Measured on this machine's 503
    rollouts: zero affected records.
  - Adopted upstream's fork-replay accounting. Compressed July 2026 forks whose
    every line carries one rewritten timestamp were skipped entirely by the old
    personal "leading burst" heuristic; upstream counts them (+774M tokens,
    175 sessions, verified as the subagents' own usage).
  - Ported `ccusage projects` onto the new row types (see that section),
    re-applied the opt-in Models column, and kept the personal tier rules.
  - **Not ported yet: the persistent usage caches** (Codex per-file/group,
    Claude summary, all-agent rows). Their host files were deleted upstream;
    the code survives in git history before this merge. Measured cost of
    going without: `codex daily` 0.4s cached vs ~36s, unified `monthly` 0.6s
    vs ~35s. See "Persistent Usage and Pricing Caches".
  - A bare `ccusage` (and `ccusage .`) now reads the `monthly` config command
    sections, matching its monthly report (previously `daily`, a leftover of
    `0bd56670`).
  - Upstream telemetry is present but inert: it needs a build-time
    `CCUSAGE_TELEMETRY_ENDPOINT`, which local builds do not set.
  - Upstream tests that assert rejected behavior are `#[ignore]`d with a
    `personal:` reason instead of deleted, so later merges stay conflict-free.
- Last audited: 2026-10-15. Follow-up: copied fork history is skipped again,
  as upstream does; cache keys `codex-groups-personal-v8`,
  `codex-file-events-personal-v7`,
  `policy=personal-skip-replay-tier-compaction-and-append-v8`.
- Fast-forwarded local `main` from `873646f8` to `upstream/main` `7585339e`
  (578 commits: 502 `chore(pricing)` snapshot updates, plus deps bumps,
  releases through v20.0.33, and Codex, Claude, and Copilot fixes) and merged
  it into `personal`. Conflicts concentrated in the Codex adapter, because
  upstream built its new features on the fork-replay plan that personal
  removed. Resolution:
  - Adopted Zstandard-compressed rollouts (#1890, `reader.rs`), OpenAI Flex
    pricing as a recorded tier and `--speed flex` (#1859), GPT-6 Sol, GPT-6.1
    Sol, and GPT-6 Luna fast multipliers (#1855), and unreported compaction
    usage (#1821) with response-ID dedupe and first-file attribution.
  - Kept personal policies (copied fork history was kept counted here, then
    retired in a follow-up the same day; see Codex accounting): tiers apply at
    the following `turn_context` (Flex included), the historical fast windows
    and 2x fast fallback stay, and auto mode still does not read `config.toml`
    (upstream's `detect_codex_service_tier`/`toml` dependency were not taken).
  - Compaction state lives in the serialized `CodexParserState`, so the
    append-aware cache can match a marker appended after its usage record.
    Compressed rollouts never resume from an offset; any change rebuilds.
  - Cache keys bumped: `codex-groups-personal-v7`, `codex-events-personal-v6`,
    `policy=personal-replay-tier-compaction-and-append-v7`.
- Last audited: 2026-09-24.
- Fast-forwarded local `main` from `1c67ec1c` to `upstream/main` `873646f8`
  (237 commits: 201 `chore(pricing)` snapshot updates plus deps bumps, the
  v20.0.25 release, and Codex session-report id filtering #1777) and merged it
  into `personal` as `de5c4dc1`. The merge's combined diff touches only
  `flake.lock` and the two generated models.dev snapshot files
  (`models-dev-catalog-rules.json`, `models-dev-pricing.json`); every Rust and
  docs difference auto-merged without conflict. `main` and `upstream/main` now
  coincide, so the checklist's `main`-based comparisons are exact again — this
  supersedes the 2026-09-16 note that `main` lagged behind `upstream/main`.
- Four personal commits followed that merge: `24556d41` (Codex untiered fast
  windows in date-filtered reports), `e2c08729` (OpenRouter pony-alpha alias),
  `032e4d48` (Kimi highspeed subscription tier), and `918ff024` (Antigravity
  registry ids). Each is recorded in its section below.
- Last audited: 2026-09-16.
- Merged `upstream/main` through `5e88263e` (18 commits past `1c67ec1c`) into
  `personal` as merge `392ba902`. One textual conflict
  (`docs/guide/codex/index.md`), resolved by keeping the personal historical
  fast-window list and the personal 2x fallback sentence while adopting
  upstream's GPT-6 Astra 2x Fast rate link. Every Rust file auto-merged,
  because personal's `pricing.rs` work (imports, GLM context limits, pricing
  JSON cache) sits in line regions disjoint from upstream's
  `FastMultiplierOverrides` and `PricingMap` edits.
- The seven `chore(pricing): update LiteLLM snapshot` commits each touch only
  `flake.lock`; the LiteLLM dataset is a Nix flake input, not a repository
  file. They therefore cannot conflict with any `pricing.rs` divergence, and
  `personal` does not modify `flake.lock`.
- Adopted upstream behaviors in this merge: GPT-6 Astra 2x fast multiplier
  (#1726), `--breakdown` honoring in codex and shared tables (#1725), Copilot
  resumed-session history (#1724), OpenClaw per-agent SQLite transcript stores
  (#1727), Claude null `usage.iterations[].model` entries (#1719), Pi empty
  reports returning zero totals instead of `null` (#1674), Pi subagent
  artifact-transcript skipping (#1714), unified session sort by descending
  cost (#1720), and the `--timezone` / `--since`+`--until` validation pair
  (#1735, #1733).
- The local `main` branch still points at `1c67ec1c` and is an ancestor of
  `upstream/main`, so the checklist commands below remain valid; note that
  `main` lags the real target and prefer `upstream/main` as the comparison
  base.
- Merged `main` through `1c67ec1c` (209 commits past `v20.0.20`) into
  `personal`. Upstream reverted the unreleased `--by-source` Codex originator
  breakdowns (#1687); personal accepted the revert, because the feature came
  from upstream rather than from personal and keeping it would diverge the
  parser, dedupe, aggregation, schema, and report paths indefinitely.
  `CodexParserState` survives the revert on personal: the append-aware grouped
  cache serializes it and the deferred tier lives on it, so it keeps its serde
  derives (as does `CodexGroup`) minus the originator field.
- Merged `main` through `8841f921` (129 commits past `v20.0.20`) into `personal`.
- That merge adopted the upstream Antigravity adapter (#1677) that reads real
  token counts from the local conversation databases. The personal heuristic
  adapter (proto parsing, 3.8 chars/token, Gemini 3.5 Flash estimates) and the
  heuristic-era `antigravity-analysis/` scripts were removed; both survive in
  git history.
- Upstream Codex changes were integrated under personal semantics: cache-write
  tokens now count (#1663), date-window file skipping applies before parsing
  (#1665), and `--by-source` originator breakdowns were adopted and then
  dropped again with the upstream revert, while the
  personal policies below still hold — copied parent history is counted, tiers
  apply at the following `turn_context`, and the pre-v0.144.0 fast windows and
  2x fast multiplier fallback stay.
- Upstream independently adopted the recorded-tier split
  (`recorded_standard_usage` / `recorded_fast_usage`), so tier accounting now
  shares one implementation.
- Codex group and per-file cache discriminators were bumped
  (`codex-groups-personal-v6`, `codex-events-personal-v5`,
  `policy=personal-replay-tier-and-append-v6`) because parser output gained
  `cache_creation_tokens` and originator sources.
- The `backup/personal-*` refs are ancestors of `personal`; they contain no
  additional divergence that needs to be recovered.

## Codex Cost and Token Accounting

Origins: `4dfd76cc`, `cd324ec6`, `24224a53`, and date-filtered tier parity
`24556d41`.

- For Codex CLI v0.144.0 and newer session logs, keep `--speed auto` pricing
  based on each thread's persisted `thread_settings_applied` event. Recorded
  `priority` and legacy `fast` tiers are fast, `flex` is Flex (adopted from
  upstream on 2026-10-15), and `default`, missing, and unknown tiers are
  standard. A new setting applies only after the following `turn_context`.
- Do not infer the speed of v0.144.0+ logs from the user's current Codex
  `config.toml`. The setting is thread-specific and may change during a session.
- Only pre-v0.144.0 logs without durable thread-tier metadata may use these
  personal fast-mode fallback windows, expressed as half-open UTC ranges:
  - `[2026-04-07T00:00:00.000Z, 2026-05-09T00:00:00.000Z)`
  - `[2026-05-14T19:33:00.000Z, 2026-07-10T09:06:20.097Z)`
- Both aggregation paths resolve an event's tier through
  `effective_service_tier` (`24556d41`): the cached grouped path and the
  date-filtered raw-event path used by `--since`/`--until`. Before the fix,
  a date-filtered report skipped the historical-window resolution and priced
  untiered pre-v0.144.0 fast events at standard rates while the full cached
  report priced them at fast.
- Keep explicit `--speed fast`, `--speed flex`, and `--speed standard` as
  overrides of all automatic detection.
- Retired 2026-10-15: personal no longer counts history that `thread_spawn`
  subagent and `forked_from_id` sessions copy from their parent. It follows
  upstream's `replay.rs` again, so each request counts once and Codex totals
  match `main` (verified on real data: 25,348,939,177 tokens, $18,098.38 at
  `--speed standard`; the old policy added 6.6B tokens and $4,106, mostly
  April-August 2026). The remaining personal work is cache integration: the
  per-file event cache keeps every event and drops the copy after loading,
  and the append-aware group cache persists each fork's match progress
  (`ReplayProgress`) so a fork read mid-copy resumes correctly.
- Keep the recorded-tier semantics precisely:
  - A `thread_settings_applied` event with no `service_tier` key **preserves**
    the previously recorded tier; one carrying an **unrecognized** value clears
    it back to unclassified. These are deliberately different outcomes.
  - `"standard"` is accepted as an alias of `"default"`, and `"priority"` /
    `"fast"` both mean fast.
  - When tiers merge, Standard wins ties over Fast, and Fast over Flex.
- Keep the personal 2x fast multiplier fallback in
  `rust/adapters/codex/src/report.rs`: use `pricing.fast_multiplier` when it is
  greater than 1.0, otherwise 2.0. Upstream instead reports standard pricing for
  unknown Fast rates. This is a deliberate divergence — personal prefers a
  modeled 2x estimate over silently under-reporting Fast usage. Upstream's
  `gpt-6-astra: 2.0` entry in `fast-multiplier-overrides.json` (#1726) narrows
  the number of models that reach the fallback but does not replace it.
- Keep `sessions/` overriding `archived_sessions/` for the same usage file, and
  keep comma-separated `CODEX_HOME` support with its direct-`*.jsonl` fallback.
- When any of these rules change, bump the Codex event/group cache
  discriminators or cost-policy key. Never reuse cached costs across incompatible
  tier or replay-accounting semantics.
- Documented, not divergent: `timestamped_usage` retention and within-file
  cumulative-snapshot suppression follow upstream.

- Tests: tier fixtures append `test_support::NEXT_TURN` after each settings
  line; upstream's `config.toml` tier tests are ignored.

Primary owners: `rust/adapters/codex/src/{parser,speed,aggregate,report}.rs`
and `aggregate/dedupe.rs` (`effective_service_tier`), `report/cost.rs` (2x
fallback), `paths.rs` (no configured tier).

## Persistent Usage and Pricing Caches

Origins: `bdd51021` and `0b90dd79`.

Status 2026-11-29 (after the upstream adapter rewrite):

- Usage caches are opt-in: `ccusage_core::usage_cache::enable()` is called by
  the `ccusage` binary, so library tests never touch the user's cache. CLI
  tests run with an isolated `XDG_CACHE_HOME`.
- Codex: `rust/adapters/codex/src/file_cache.rs` caches each rollout read
  (events, session metadata, compaction history, diagnostics) under the file's
  size and mtime plus a fingerprint of the read's inputs (sessions dir,
  fork-replay parent usage/child id, metadata and compaction modes). Only new
  or changed rollouts are re-read; dedupe, replay settlement, grouping and
  pricing still run every time. File `codex-file-events-personal-v1.json`;
  bump `CACHE_VERSION` when parser output can change. Measured: `codex daily`
  0.7s warm vs ~36s, identical output.
- OpenCode: `load_linked_entries_with_cache` (common `cache.rs`) caches the
  priced entries keyed on the database, its WAL and legacy message files,
  every cost-affecting shared option, the executable, and fetched pricing
  files when online. Discriminator `opencode-entries-personal-v1`.
- Both replay the original load's warnings through
  `Diagnostics::snapshot`/`restore` (`ccusage-core/src/diagnostics.rs`).
- Not restored: Claude summary caching and the all-agent row cache. Claude
  (~3-8s uncached) is now the slowest source of a unified report.

The bullets below describe the pre-merge design and are kept for reference.

- Keep the shared Rust usage-cache helper in
  `rust/adapters/common/src/cache.rs`.
- Keep root Claude `daily`/`session` summary caching and OpenCode summary
  caching.
- Keep all-agent row caching for Claude, Codex, and OpenCode.
- Keep Codex per-file event caching and append-aware grouped-report caching.
  Treat a file as append-only only when its byte length strictly grows;
  equal-size rewrites must rebuild the affected groups.
- Cache files live under `$XDG_CACHE_HOME/ccusage/usage-rust`, or
  `~/.cache/ccusage/usage-rust` when `XDG_CACHE_HOME` is unset.
- Cache invalidation must cover source metadata and every cost-affecting option,
  including report kind, cost mode, offline/`--no-cost`, effective timezone,
  date bounds, pricing overrides, Codex speed policy, and
  `CCUSAGE_MODEL_ALIASES`.
- Keep fetched LiteLLM and models.dev JSON under
  `$XDG_CACHE_HOME/ccusage/pricing`, use short network timeouts, and retain stale
  valid JSON as a network-failure fallback.

## OpenCode and GLM Pricing

Origins: `2a37bfce`, GLM-5.2 context correction `103f5ad6`, and pony-alpha
alias `e2c08729`.

- The core pricing alias table maps `openrouter/pony-alpha` to `zai/glm-5`
  (`rust/crates/ccusage-core/src/pricing.rs`). OpenRouter's free stealth
  preview of GLM-5 recorded the marketing id, which carries no version, so
  the fuzzy scan skipped it and the model's whole usage reported as unpriced;
  `zai/glm-5` is the catalog spelling carrying the vendor's list rates
  ($1.00/$3.20/$0.20 per million). Test
  `pricing::tests::pony_alpha_prices_as_glm_5_at_the_official_rates` pins the
  alias to GLM-5's rates and context limit.
- `gpt-5.2-codex-xmas` (the December 2025 holiday Codex variant) aliases to
  `gpt-5.2-codex` in `pricing/data.rs` `ALIASES`. Upstream's stricter name
  matching stopped fuzzy-matching it in the 2026-11-29 merge, pricing it at
  $0. Test `prices_the_holiday_codex_variant_as_gpt_5_2_codex`.

- GLM-5.2 is retired from use (fully superseded by GLM-5.3): its hardcoded
  `put_builtin_entry`/context-limit in `pricing.rs` was removed. Bare
  `glm-5.2` still prices via the embedded models.dev snapshot at the
  historical rate it carried when in use ($1.40 per million input, $4.40 per
  million output, no cache-create, 1,000,000-token context).
- Keep explicit embedded Z.ai pricing for `glm-5.1`: $1.40 per million input
  tokens, $0.26 per million cached-input tokens, $4.40 per million output
  tokens, no cache-create/storage charge, and a 200,000-token context limit.
- Include `opencode.db-wal` in source signatures so SQLite WAL writes invalidate
  cached reports even when `opencode.db` itself is unchanged.
- Keep OpenCode `Display`/`--no-cost` behavior from calculating a derived cost
  when OpenCode stored a zero or omitted cost. Explicit calculate mode may use
  embedded pricing.

## Singularity (DeepSeek V4 Flash 0731, GLM-5.3 beta) Pricing

Origins: personal config `~/.claude/ccusage.json` (2026-08-31 DeepSeek,
2026-09-02 GLM-5.3); GLM-5.3 is operator-config only, DeepSeek also exists as
an embedded scheduled card (see the correction below).

- Price `deepseek-ai/DeepSeek-V4-Flash-0731` (Singularity API, omp pi-agent
  source) at DeepSeek V4 Flash PEAK rates in ccusage via a `pricingOverrides`
  entry (per 1M tokens): input $0.44, output $1.32, cached-input $0.014, and
  no cache-create/storage charge.
- This is deliberate conservative accounting: Singularity publishes a flat
  rate card ($0.20 input / $0.50 output / $0.007 cached) without peak/off-peak
  tiers, and ccusage cannot distinguish peak vs off-peak for a reseller, so we
  assume peak to avoid under-counting cost. 
- Price `Singularity/GLM-5.3` (Singularity beta IV key, omp pi-agent source)
  at the standard Z.ai GLM-5.3 rate card via `pricingOverrides` (per 1M
  tokens): input $1.40, cached-input $0.26, output $4.40, no cache-create
  charge. The beta endpoint is a dedicated node rented by the hour, so
  per-token cost is notional accounting, not billing. Keys cover both model-id
  forms omp writes: `[pi] Singularity/GLM-5.3` and the provider-qualified
  `[pi] singularity/Singularity/GLM-5.3` (forked-thread sessions).
- **Correction (2026-09-16 audit):** an earlier revision of this ledger claimed
  the Singularity pricing was "analytic basis only — no `pricing.rs` change".
  That is false for DeepSeek. `rust/crates/ccusage-core/src/pricing.rs` already
  carries a first-class scheduled DeepSeek V4 pricing card whose flash peak
  rates are `0.44e-6` input / `1.32e-6` output / `0.014e-6` cached-input —
  numerically identical to the config override above. Two independent
  mechanisms therefore produce the same number, and the config override wins
  because user overrides outrank embedded cards
  (`pricing::tests::user_deepseek_v4_overrides_remain_authoritative`). Keep them
  numerically equal; if the embedded schedule is ever adjusted, re-check the
  override, and vice versa. Singularity/GLM-5.3 is genuinely config-only: no
  `singularity` string exists in `pricing.rs`.
- The overrides live in `~/.claude/ccusage.json` under
  `defaults.pricingOverrides` (per-token: inputCostPerToken, outputCostPerToken,
  cacheReadInputTokenCost), not embedded in `pricing.rs`. Config
  `mode` must be `calculate` (not `auto`) because omp writes `usage.cost.total
  = 0` into session JSONL (its `models.yml` was all-zeros), and `auto` mode
  trusts a present-but-zero source cost and never falls back to derived
  pricing. `calculate` always derives from tokens and so honors the override.
- Keep `~/.omp/agent/models.yml` at real rate cards — DeepSeek entries at
  Singularity's flat rates (`input: 0.200, output: 0.500, cacheRead: 0.007,
  cacheWrite: 0`) and the GLM-5.3 entry at the standard Z.ai rates
  (`input: 1.400, output: 4.400, cacheRead: 0.260, cacheWrite: 0`) — so future
  omp sessions embed a sane non-zero cost; backups at
  `~/.omp/agent/models.yml.bak`. Existing session files retain stale zero cost.
- Add/update tests or an embedded `put_builtin_entry` in `pricing.rs` only if
  this should apply to users other than this machine's operator.

Primary owner: operator config `~/.claude/ccusage.json`; would-be source
owner `rust/crates/ccusage-core/src/pricing.rs` if it is ever embedded.

## StepFun (step-5-preview) Pricing

Origins: personal config `~/.claude/ccusage.json` (2026-09-20); operator-config
only — no `stepfun`/`step-5` string exists in `pricing.rs`.

- Price `step-5-preview` (StepFun Step Plan endpoint
  `https://api.stepfun.ai/step_plan/v1`, omp pi-agent source) at the published
  StepFun rate card via `pricingOverrides` (per 1M tokens): input $1.00,
  cached-input $0.05, output $2.70, no cache-create/storage charge. Keys cover
  both model-id forms omp writes: `[pi] step-5-preview` and the
  provider-qualified `[pi] stepfun/step-5-preview` (forked-thread sessions).
- These are the vendor's own live rates, not a conservative substitution, so
  unlike the Singularity DeepSeek entry there is no peak/off-peak assumption
  baked in.
- The embedded models.dev catalog
  (`rust/crates/ccusage-core/src/models-dev-pricing.json`) carries StepFun
  Step 3.x entries but nothing for `step-5-preview`, so the override is the only
  source of a rate for this model. That file tracks upstream models.dev and is
  deliberately not hand-edited here.
- As with the Singularity entries, config `mode` must stay `calculate`: omp
  writes `usage.cost.total = 0` into session JSONL, and `auto` trusts a
  present-but-zero source cost instead of deriving from tokens.
- `~/.omp/agent/models.yml` carries the matching real rate card under the
  `stepfun` provider (`input: 1.000, output: 2.700, cacheRead: 0.050,
  cacheWrite: 0`) so future omp sessions embed a sane non-zero cost; backups at
  `~/.omp/agent/models.yml.bak-*`. Keep the two numerically equal.
- Add an embedded `put_builtin_entry` in `pricing.rs` only if this should apply
  to users other than this machine's operator.
- **Validated against StepFun's own credit meter (2026-09-20).** Five paired
  readings of (credits consumed, deduped ccusage totals) confirm the published
  card: credits are micro-yuan (1M credits = CNY 1), and the USD rates above
  reproduce the meter at roughly 6.9-7.1 CNY/USD. The two cache-free probes,
  which identify input and output independently of the cache line, give
  7.011 and 7.077; the cumulative figure is 6.907. Keep the override at the
  published rates - no adjustment is warranted. Working is in
  `~/AQL/AI/AITinkerers/stepfun-credit-calibration.md`.

Primary owner: operator config `~/.claude/ccusage.json`; would-be source owner
`rust/crates/ccusage-core/src/pricing.rs` if it is ever embedded.

## Pi Dedupe Identity Uses The Turn Timestamp

Origins: this branch, 2026-09-20, found while calibrating StepFun credits.

- `parser::entry_id_for_store` keys the pi dedupe identity on
  `message.timestamp` (the turn's own epoch-ms stamp, captured into
  `UsageMessage.id`) in preference to `UsageEntry.timestamp` (the record
  stamp), falling back to the record stamp when a session predates the field.
- Why: omp can write one assistant response to the session file twice, ~19ms
  apart, with two record ids and two record timestamps but one turn timestamp
  and one set of token counts. The record-timestamp identity treats the copy as
  a second entry and double-bills the turn. Observed in
  `2026-09-20T10-41-56-147Z_01a0be68…jsonl` (ids `b8d7e92d` / `970e07a1`,
  input 19,746 | cacheRead 256 | output 64,000), which inflated a day's
  reported output by 64,000 tokens - 45% of that day's output.
- Safety check before adopting: across all 7,869 assistant usage records in this
  machine's omp sessions, exactly one pair collapses under the new identity -
  the known duplicate - and no record lacks `message.timestamp`.
- Tests: `parser::tests::collapses_one_response_written_twice`,
  `keeps_distinct_turns_that_report_identical_usage`, and
  `falls_back_to_record_timestamp_without_a_turn_timestamp`.
- This is a straight bug fix, not a personal policy. Drop the divergence if
  upstream adopts an equivalent identity.

Primary owner: `rust/adapters/pi/src/parser.rs`.

## Kimi Source Fidelity

Origins: `ab66e270`, `0607acdb`, `1336a2b6`, K3 slug mapping `d87e23c8`, and
highspeed tier `032e4d48`.

- Keep discovery of nested `subagents/<id>/wire.jsonl` and newer
  `agents/<id>/wire.jsonl` streams, including nested `SubagentEvent` /
  `StatusUpdate` token usage.
- Keep stream-scoped deduplication: identical message IDs in parent and child
  streams are separate usage, while duplicates within one stream are not.
- Resolve the configured display model in this order: `KIMI_MODEL_NAME`,
  `config.toml`, legacy `config.json`, then the `kimi-for-coding` fallback.
- Map the K3 coding slugs (`k3`, `k3-256k`, `kimi-code/k3`, `kimi-code/k3-256k`)
  to the base `moonshot/kimi-k3` pricing candidate ($3 per million input, $15
  per million output, $0.30 per million cache-read; flat rate across context
  windows, so the 256k variant shares the base rate). Without this, bare
  `k3-256k` priced to zero and bare `k3` fuzzy-matched the pricier
  `kimi-k3-fast` variant.
- Map the highspeed subscription slugs (`kimi-for-coding-highspeed` and
  `kimi-code/kimi-for-coding-highspeed`) to
  `moonshotai/kimi-k2.7-code-highspeed`: Moonshot's platform lists the tier at
  exactly twice the k2.7-code rates ($1.90/$8.00/$0.38 per million
  input/output/cache-read). The `moonshotai/` spelling is load-bearing:
  LiteLLM carries the base model as `moonshot/kimi-k2.7-code`, so the
  `moonshot/` spelling of the tier fuzzy-matches it once the live catalog
  merges, silently billing the 2x tier at 1x online while offline reports
  stay correct. `moonshotai/` resolves exactly in models.dev (embedded and
  live) and contains no LiteLLM key, so the suffix cannot be stripped.

Primary owners: `rust/adapters/kimi/src/{paths,parser,loader}.rs`.

## Pi Session Discovery

Origins: `16b9d1b3`.

- Discover both `.pi/agent/sessions` and `.omp/agent/sessions` under the user's
  home as default pi session roots, filtered to directories that exist, rather
  than upstream's `.pi/agent/sessions` alone (`rust/adapters/pi/src/paths.rs`).
  `PI_SESSION_DIR`-style explicit configuration still wins.
- This divergence lives entirely in `paths.rs`. Upstream's later pi work
  (`a26f5173` subagent artifact-transcript skipping in `loader.rs`, `a4a31c37`
  zero-valued empty-report totals in `report.rs`) touches different files and
  composes with it; keep all three.
- Upstream `a4a31c37` replaced the `rows.is_empty() ? Value::Null` totals shape
  with an always-zero-valued `totals_json(rows)`. Personal accepted it: stable
  JSON shape on empty reports is the better contract.

Primary owner: `rust/adapters/pi/src/paths.rs`.

## Unified Report Presentation

Origins: `87597235` and full-date restoration `06d84397`.

- Hide the Models column in all-agent tables by default. Keep
  `--with-models` as an all-agent-only opt-in; `--breakdown` also shows it.
- Keep complete `YYYY-MM-DD` values visible in date-grouped tables whenever the
  table's minimum full-date layout fits. If it cannot fit, compact or split the
  date instead of replacing the day with an ellipsis.

Primary owners: `rust/crates/ccusage-adapter-all/src/report.rs` (rendering),
`rust/crates/ccusage-cli-parser/src/parser.rs` (flag parsing),
`rust/crates/ccusage-cli/src/types.rs` (`SharedArgs::show_models` / `breakdown`),
and `rust/crates/ccusage-terminal/src/table.rs` (date layout). The
`--with-models` flag is absent from `cli-help.json`'s all-agent option list, so
it is not discoverable in help even though it parses; add it there when the flag
next changes.

## Unified Project Filter

- Bare `ccusage` defaults to the all-agent monthly report (`0bd56670`).
  `ccusage .`, and `ccusage --directory .` apply the same
  directory filter and configuration defaults to that report (`4f21a5c8`).
  Command names take precedence over directory shortcuts. Use `./daily` for
  a directory named `daily`.
- `ccusage daily|weekly|monthly|session --directory <dir>` keeps only usage
  whose recorded working directory is `<dir>` or below it, across every agent.
  The parser resolves `<dir>` to an absolute path (canonical when it exists, so
  `--directory .` works; a folder that has since been renamed or deleted can still
  be named by its old path).
- `LoadedEntry::cwd` carries the source-recorded directory; the unified loader
  drops entries without one while the filter is set. Sources: OpenCode
  `path.cwd` / `session_v2.directory`, pi/omp `session` record `cwd`, Hermes
  `sessions.cwd`, Kimi Code `workspaces.json` roots and Kimi CLI
  `md5(work_dir)` session folders mapped through `kimi.json` (adds the `md5`
  crate), Antigravity trajectory workspace URI. Claude filters by its
  `~/.claude/projects/<slug>` directory (exact directory only, no
  subdirectories); Codex skips session files whose `session_meta.cwd` does not
  match and bypasses its grouped cache.
- Not wired (no local data on this machine): Gemini, Qwen, Goose, Copilot,
  Droid, Kilo, Codebuff, Amp, OpenClaw, Grok, ZCode. Their entries carry
  `cwd: None`, so they drop out of `--directory` reports.
- The unified row cache that keyed on the project is not ported (see the cache
  section).
- A bare `ccusage` and `ccusage .` read the `monthly` command sections of the
  config (`ccusage-config/src/config/discovery.rs`).

The cross-agent filter was originally spelled `--project`. Use `--directory` in personal scripts. On a unified session report, `--project` and `-p` select only the Claude contribution by name.

Primary owners: `rust/crates/ccusage-cli/src/types.rs`
(`SharedArgs::project_matches` / `claude_project_slug`),
`rust/crates/ccusage-cli-parser/src/parser.rs` (`parse_project_arg`),
`rust/adapters/common/src/pipeline.rs` (entry sources),
`rust/adapters/claude/src/source.rs`, `rust/adapters/opencode/src/source.rs`,
and `rust/adapters/codex/src/paths.rs` (`matches_directory`).

## Cross-Agent Project Report

`ccusage projects` (`ef9ef1a0`) groups recorded usage across agents by Git
checkout and sorts by cost. Nested repositories and worktrees have separate
rows. `--by-directory` uses the recorded directories, and `--directory`
filters entries before grouping. See the [project report guide](docs/guide/project-reports.md).

- Keep a project visible when its cost or tokens reach 0.1% of the selected
  period's total or 1% of the last 30 calendar days within that period.
  Always show current, explicitly filtered, unknown, restored, and
  missing-pricing rows. Fold the remainder into `Other projects (N)` with
  their totals and breakdowns. `--all` expands the table. JSON includes
  every project, with optional per-agent breakdowns through `--by-agent`.
- Group a deleted Claude subdirectory under its checkout only when the
  recorded project context is unambiguous and the surviving ancestor agrees.
  For Codex, group by session directory after deduplication and replay
  filtering. Label directory-less records marked `ccusage_reconstruction`
  as `Restored usage (project unavailable)`. Keep ordinary unknown usage
  visible separately.
- Loading (2026-11-29 port): sources expose entries through the optional
  `UsageSource::load_project_entries` (generic for `EntrySource` adapters;
  Claude loads its full history so folder context survives date filters).
  OpenCode goes through upstream's claims loader, so claude-agent turns Claude
  Code already recorded are no longer counted twice. Codex uses
  `codex::projects::load_project_rows`. Output lives in
  `ccusage-adapter-all/src/report/projects.rs`.

## Devin CLI Source

Origins: personal implementation on 2026-11-29, ported from
`ktctakigawa/ccusage` `feature/devin-cli` (`0c1be134` adapter and `f74c3d05`
registration) and corrected for this branch. The fork origin is recorded here
for provenance; this private personal branch does not use commit co-author
trailers.

- Read Devin's local SQLite session databases read-only. Discovery scans
  `$XDG_DATA_HOME/devin/cli*/sessions.db` one channel level deep, or
  `~/.local/share/devin/cli*/sessions.db` when `XDG_DATA_HOME` is unset or
  relative, so stable and `cli-next` databases merge. Canonical paths dedupe.
  `DEVIN_SESSIONS_DIR`, `CHISEL_SESSION_DB`, devin-switch, Windows paths, ATIF
  transcript files, the experimental file session store, hidden/deleted-session
  policy, blocks/statusline, and credits/ACUs are deliberately out of scope.
- Count every assistant row in `message_nodes`; do not follow `main_chain_id`.
  Subagent, abandoned-branch, and pre-compaction generations are real usage.
  Dedupe globally by `metadata.request_id`, then `message_id`, with the first
  row in `row_id` order winning. Rows with no session row are kept as session
  `unknown`, project `Devin CLI`, and no `cwd`.
- Map token buckets directly: `input_tokens` is already uncached input, while
  `cache_read_tokens` and `cache_creation_tokens` have their own buckets.
  Missing/null counts are zero, all-zero aborted rows are skipped, and
  `context_input_tokens` is never added. Timestamps prefer
  `metadata.created_at`, then `metadata.started_generation_at`, then integer
  `message_nodes.created_at` seconds or milliseconds. Models prefer
  `metadata.generation_model`, then `sessions.model`. `sessions.working_directory`
  supplies both project attribution and `LoadedEntry.cwd`, so focused and
  unified `--directory` filtering plus `ccusage projects` include Devin.
- Devin has no trustworthy per-event cost in the local database. Do not embed
  SWE pricing in core here: list-rate estimates belong in the operator's
  `~/.claude/ccusage.json` under `defaults.pricingOverrides`, merged with the
  existing overrides rather than replacing them. Missing third-party Devin
  model IDs should warn as unpriced until the operator adds exact overrides.
- Files most likely to conflict on upstream merges: `rust/Cargo.toml` and
  `rust/Cargo.lock`, `rust/crates/ccusage-cli/src/agents.rs`,
  `rust/crates/ccusage-cli-parser/src/parser/agents.rs`, `cli-commands.json`,
  and `cli-help.json`, `rust/crates/ccusage-adapter-all/Cargo.toml` plus its
  `src/lib.rs`/`src/sources.rs`, `apps/ccusage/config-schema.json`, golden
  matrix registration/fixtures/snapshots, and the CLI/config snapshots.
- Tests: `cargo test -p ccusage-adapter-devin` covers path discovery, token
  mapping, timestamp/model fallbacks, request-ID dedupe across sessions and
  release channels, missing sessions, schema drift, malformed JSON, and
  cross-channel merges. Parser coverage lives in
  `ccusage-cli-parser::tests::agents::parses_devin_standard_reports` and
  `parses_devin_directory_filter`; minimal golden coverage lives in
  `rust/crates/ccusage/tests/golden/devin.rs`.

Primary owner: `rust/adapters/devin`; integration owners are the files listed
above.

## Local Rust Builds

Commit `563b9df1` limits development and test artifact growth.
`rust/Cargo.toml` disables debug symbols and incremental compilation in
the dev profile, which the test profile inherits. `rust/.cargo/config.toml`
also disables incremental compilation when Cargo discovers that config.

## Antigravity Source

Origins: personal heuristic `1c1cbfd0`, `925413c9`, `6a0db490`, `51c15779`;
retired in favor of upstream #1677; registry-id mappings `918ff024`.

- Upstream's native adapter reads real token counts from
  `${ANTIGRAVITY_DATA_DIR:-~/.gemini/antigravity-cli}` conversation databases
  and is now the only implementation. Keep it and its rows in unified
  all-agent reports and `--last`.
- Personal maps two registry ids upstream leaves as placeholders
  (`rust/adapters/antigravity/src/parser.rs`). Usage blobs carry a numeric
  model id that overrides the chat model when naming an event; ids without a
  `model_name_from_id` arm surface as `model_placeholder_m{N}` and price at
  zero. Id `1149` is `gemini-3.5-flash-high` (its records carry
  "Gemini 3.5 Flash (High)" labels; the placeholder joins the m132/m133
  normalize arm), and id `1050` is `gemini-3.1-flash-lite`, the small model
  Antigravity calls once per conversation for background steps — identified by
  joining each usage's message id against the Antigravity CLI request logs,
  which record the served model per response id.
- Personal also adds the `Gemini 3.5 Flash (High/Medium/Low)` display-name
  effort arms to `normalize_antigravity_model` (upstream has them only for
  3.6+), so text-named and id-named turns of the same model land on one
  model id.
- Drop both when upstream adds equivalent id mappings.
- Keep the CLI, configuration schema, help, tests, and user-facing documentation
  for the adapter aligned.
- The heuristic-era `antigravity-analysis/` scripts and blueprint were removed;
  they survive in git history alongside the retired adapter.

- 2026-11-29: upstream now maps `m50` to `gemini-3.1-flash-lite` itself; the
  personal duplicate arm was dropped. `m149` remains personal.

Primary owner: `rust/adapters/antigravity` (upstream implementation).

## Retired or Rejected Divergences

- Do not restore the obsolete GLM-5.1/5.2 $0.98-per-million input and
  $3.08-per-million output override. The current official rates are recorded
  above.
- Do not replace thread-recorded Codex v0.144.0+ service tiers with a single
  current global config value or extend a historical cutoff beyond the first
  durable tier records.
- Do not restore the personal heuristic Antigravity adapter. Upstream's native
  SQLite reader supersedes it (see "Antigravity Source").
- Do not restore the `--by-source` originator breakdowns upstream reverted in
  #1687. They were never a personal divergence.
- Do not restore the `replay.rs` parent-prefix suppression machinery. Bounded
  loading keeps upstream's `filter_codex_usage_files` date-window skipping,
  which is independent of replay accounting.

## Merge Audit Checklist

After every merge from `main`:

1. Compare both commit policy and resulting trees:

   ```sh
   git log --left-right --cherry-pick --oneline main...personal
   git diff --name-status main...personal
   git diff --name-status main personal
   ```

2. Classify each difference as active, retired/upstreamed, branch lag, generated
   output, or accidental merge residue. Update the baseline and this ledger in
   the same change.

3. Run focused Codex tier/replay, GLM pricing, Kimi, all-agent layout, cache,
   Antigravity, and Devin adapter tests, followed by the Rust workspace test suite.

4. Rebuild the personal release binary. Verify that `ccusage codex daily --help`
   describes recorded thread tiers with historical fallback; a binary built
   from `main` can otherwise make correct personal source look broken.

5. Smoke-test warmed cached reports:

   ```sh
   LOG_LEVEL=0 NO_COLOR=1 COLUMNS=200 TZ=UTC ./rust/target/release/ccusage opencode daily --offline --json >/dev/null
   LOG_LEVEL=0 NO_COLOR=1 COLUMNS=200 TZ=UTC ./rust/target/release/ccusage opencode session --offline --json >/dev/null
   LOG_LEVEL=0 NO_COLOR=1 COLUMNS=200 TZ=UTC ./rust/target/release/ccusage daily --offline --json >/dev/null
   LOG_LEVEL=0 NO_COLOR=1 COLUMNS=200 TZ=UTC ./rust/target/release/ccusage session --offline --json >/dev/null
   ```
