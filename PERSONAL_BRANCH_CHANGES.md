# Personal Branch Divergence Ledger

This is the authoritative inventory of intentional behavior on `personal` that
differs from `main`. Update it whenever `main` is merged, a personal policy is
changed, or an upstream change absorbs a divergence. Generated schemas,
snapshots, and documentation that merely expose one of these behaviors do not
need separate entries.

## Audit Baseline

- 2026-12-19: merged `upstream/main` `ff043f2b` (50 commits since
  `ad7c3f70`) into `personal`.
  - Adopted core preservation of non-numeric 8-char model suffixes plus
    Claude's suppression of zeroed compaction-copy cache writes, overflow
    rejection for message-iteration splits, and Agent SDK `forkSession` copy
    filtering.
  - Adopted Pi/omp carrier-aware usage accounting (#2728): cache-warming,
    extension, tool-result, compaction, branch-summary, and `model_usage`
    records count, and entry-link replay matches discarded-turn replacements
    and omp's filled cost totals. Re-applied the personal canonical-cache
    split over the upstream parser rewrite; the turn-timestamp identity and
    `.omp` discovery divergences below still apply.
  - Adopted tiered Gemini 4 Hydrogen base-rate pricing, Orca/T3 Code
    Antigravity discovery, and reading `~/.config/antigravity` beside the XDG
    root.
  - Preserved the compact personal unified-table layout while regenerating
    golden snapshots. The Pi snapshot number changes trace to #2728; fixture
    model-name changes trace to upstream's Kimi/Qwen fixture updates.
  - Cache formats `claude-file-events-v2.json` and
    `pi-file-events-v3.json` supersede the previous versions.
- 2026-12-13: fast-forwarded local `main` from `5a60e73d` to `upstream/main`
  `ad7c3f70` (169 commits through v20.1.3) and merged it into `personal`.
  - Adopted recorded Codex `tierBreakdowns` (#2624). The reported tier
    follows the next `turn_context` like pricing, but never includes the
    historical Fast fallback. A paired copy can supply a missing report
    tier without changing pricing. The grouped cache now stores both.
  - Adopted OpenCode `session_part` links (#2627) and Pi/omp title lines,
    session-ID parents, and inherited prefixes (#2631) on cold and warm
    loads. The cache formats below supersede the previous versions.
  - Adopted highest-cost-first session lists, order-independent report
    totals, frozen pricing for tests, and report-specific schema defaults.
    Preserved the monthly default, directory shorthand, `projects`, `models`,
    Devin, and the personal table layout. Both cross-agent ranking commands
    default to descending cost.
- Last audited: 2026-11-30. Full-divergence audit against merge-base
  `5a60e73d` (393 divergent files, mostly golden snapshots and generated
  schema). Corrected stale sections in place: Codex aggregation/cache framing,
  pricing file locations after upstream's modularization, the strict-resolver
  rationales, Pi naming, Claude directory semantics, the `--with-models` help
  note, and the Devin/Antigravity pricing claims. New entries since the last
  audit: catalog-alias pricing for Kimi/OpenCode slugs, Devin Gemini effort
  resolution, the seaglass zero override, terminal attached breakdown rows,
  operator install tooling, the pricing-catalog 2-day reuse window, and the
  projects-report config boundary. The 43 upstream commits pending at that
  audit are included in the 2026-12-13 merge.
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
  - **Persistent usage caches: ported later the same day** (this bullet is
    kept as merge history). The Codex per-file and OpenCode entry caches were
    re-implemented on 2026-11-29; Claude summary and all-agent row caches
    remain unported. See "Persistent Usage and Pricing Caches".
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
  The upstream configured-tier pipeline (`ConfiguredTiers`,
  `configured_copy_usage` threading, the `configured_tier` field on
  `CodexUsageSource`) is deliberately retained but inert — `paths.rs` hard-codes
  `configured_tier = None` — because keeping the plumbing makes upstream merges
  conflict-free. Re-enabling config detection is a one-line change that must
  never happen; upstream's cross-home highest-multiplier copy pricing can never
  fire as a result.
- Only pre-v0.144.0 logs without durable thread-tier metadata may use these
  personal fast-mode fallback windows, expressed as half-open UTC ranges:
  - `[2026-04-07T00:00:00.000Z, 2026-05-09T00:00:00.000Z)`
  - `[2026-05-14T19:33:00.000Z, 2026-07-10T09:06:20.097Z)`
- Since the 2026-11-29 upstream rewrite there is one aggregation pipeline:
  date-filtered, session, statusline, unified, and projects reports all fold
  through `CodexDedupe`, and tier resolution happens once in
  `CodexAttribution::new` (`aggregate/dedupe.rs`). The `24556d41` two-path
  parity concern is retired structurally; the surviving rule is that the
  historical windows must apply inside that single resolution.
- Keep explicit `--speed fast`, `--speed flex`, and `--speed standard` as
  overrides of all automatic detection.
- Retired 2026-10-15: personal no longer counts history that `thread_spawn`
  subagent and `forked_from_id` sessions copy from their parent. It follows
  upstream's `replay.rs` again, so each request counts once and Codex totals
  match `main` (verified on real data: 25,348,939,177 tokens, $18,098.38 at
  `--speed standard`; the old policy added 6.6B tokens and $4,106, mostly
  April-August 2026). `ReplayProgress` and the append-aware group cache no
  longer exist: the re-implemented per-file cache stores post-replay-filter
  events keyed by a fingerprint that includes the fork-replay inputs, and
  replay settlement re-runs on every report.
- Keep the recorded-tier semantics precisely:
  - A `thread_settings_applied` event with no `service_tier` key **preserves**
    the previously recorded tier; one carrying an **unrecognized** value clears
    it back to unclassified. These are deliberately different outcomes.
  - `"standard"` is accepted as an alias of `"default"`, and `"priority"` /
    `"fast"` both mean fast.
  - When tiers merge, precedence is Standard over Ultrafast over Fast over
    Flex.
- Keep the personal 2x fast multiplier fallback in
  `rust/adapters/codex/src/report/cost.rs`: use `pricing.fast_multiplier` when it is
  greater than 1.0, otherwise 2.0. Upstream instead reports standard pricing for
  unknown Fast rates. This is a deliberate divergence — personal prefers a
  modeled 2x estimate over silently under-reporting Fast usage. Upstream's
  `gpt-6-astra: 2.0` entry in `fast-multiplier-overrides.json` (#1726) narrows
  the number of models that reach the fallback but does not replace it.
- Documented, not divergent: `sessions/` overriding `archived_sessions/`,
  comma-separated `CODEX_HOME`, and the direct-`*.jsonl` fallback are upstream
  behaviors (#1011, #1890).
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

Status 2026-12-19:

- Usage caches are opt-in: `ccusage_core::usage_cache::enable()` is called by
  the `ccusage` binary, so library tests never touch the user's cache. CLI
  tests run with an isolated `XDG_CACHE_HOME`.
- Codex: `rust/adapters/codex/src/file_cache.rs` caches each rollout read
  under `codex-file-events-personal-v2.json`; format v2 additionally records
  logged model identities for pricing-shape validation. Exact unchanged
  grouped reports are cached under discriminator
  `codex-grouped-report-personal-v2`, skipping parse, replay settlement,
  dedupe, grouping, and report folding on an exact hit. This grouped cache is
  deliberately conservative: appended or rewritten rollouts still invalidate
  it, although unchanged rollout parse entries are reused. Rate-only catalog
  refreshes do not invalidate the grouping shape; model identity,
  long-context, or time-dependent-pricing shape changes do.
- Claude: `rust/adapters/claude/src/file_cache.rs` caches canonical
  pre-dedupe, pre-window, pre-timezone, and pre-pricing transcript records
  plus diagnostics in `claude-file-events-v2.json`. Unchanged transcripts are
  reused while global dedupe, filtering, pricing, and aggregation still run
  every time. Appended or changed transcripts are reparsed completely;
  newline-safe parser checkpoints remain future work.
- OpenCode: the exact priced-entry cache discriminator is
  `opencode-entries-personal-v5`. The dominant v2 `session_message` SQLite
  path additionally has row-level incremental reuse under
  `opencode-v2-rows-personal-v2`: unchanged rows need no payload refetch after
  ordinary database growth, while changed rows refetch only a bounded round.
  For links stored in `session_part`, cache the lookup instruction rather
  than the session ID: parts can change without a message row changing.
  v1 rows, legacy JSON imports, and schemas without `time_updated` remain
  conservative. Cached OpenCode outcomes are still priced entries, so pricing
  or implementation semantics changes must bump the discriminator rather than
  reuse stale costs.
- Kimi: `rust/adapters/kimi/src/file_cache.rs` caches canonical wire-level
  usage facts in `kimi-file-usage-v1.json`. The cache deliberately stores an
  unresolved configured-model marker rather than resolved attribution, so
  current `KIMI_MODEL_NAME`, `config.toml`, `config.json`, workspace metadata,
  cwd/session composition, dedupe, pricing, filtering, and timezone behavior
  are all recomputed on every hit. Changed or appended wire files are
  reparsed completely.
- Pi: `rust/adapters/pi/src/file_cache.rs` caches canonical pre-pricing
  session headers, usage facts with their carrier and line number, exact
  timestamp text, entry and replacement IDs, entry links, inherited usage
  boundaries, display/filled cost bits, and diagnostics in
  `pi-file-events-v3.json`.
  Variants include the exact store root, store name, and discovery-path
  spelling. Cross-file replay planning, dedupe, mode/source-cost selection,
  pricing, timezone materialization, filtering, sorting, and aggregation still
  run on every report. Changed sessions are reparsed completely.
- Devin: `rust/adapters/devin/src/cache.rs` keeps a compact per-database
  binary row cache in `devin-rows-v3-*.cache`. Every scan still reads row
  payload bytes and fingerprints them with two differently seeded XXH64 passes
  because `chat_message` can be updated in place; unchanged rows avoid JSON
  parsing and semantic analysis, not payload I/O. Cached outcomes are
  pre-pricing row facts. Database identity, exact DDL, row metadata, snapshot
  completion, and main/WAL/SHM/journal file state guard reuse; unsupported
  rowid shapes and non-Unix platforms fall back to the direct scan.
- These implementations restore or regenerate cached diagnostics exactly.
  File identity remains the documented size+mtime trust model unless a
  stricter source-specific fingerprint says otherwise.
- Unified/all-agent row caching is still absent. After the Kimi, Pi, and
  Devin source caches, controlled real-log warm unified `daily --json
  --offline` measurements on 2026-12-02 were about 0.5 seconds; do not treat
  that as a regression-proof guarantee because active logs and cache size
  change. Do not re-add a unified cost-row cache unless it proves the
  effective pricing resolution for every model present.
- Remaining performance gaps: no byte-offset append-aware parsing for Claude,
  Codex, Kimi, or Pi; no incremental OpenCode v1 or legacy JSON path; Devin
  still pays payload I/O and checksum cost on every scan; the first cold cache
  build can be expensive because it serializes canonical facts for the whole
  corpus.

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
  valid JSON as a network-failure fallback. Cached catalogs are reused for up
  to 2 days with no conditional revalidation (`rust/crates/ccusage/src/http.rs`,
  `ffbd139c`), so a warm online machine can price from catalog data up to 2
  days stale; because priced-entry caches key on the pricing files' state
  (`57be682c`), a refresh re-costs cached rows automatically. Delete
  `~/.cache/ccusage/pricing/` to force an immediate refresh.

## Pricing Resolution Policy

Rule of thumb for every missing-pricing fix: when a catalog row exists, map
the logged model id to it in the adapter (an identity — no numbers); only
invent rates in the operator's `~/.claude/ccusage.json` `pricingOverrides`
when no catalog row can represent the model. Adapter mappings track catalog
repricing automatically; copied rates in config silently go stale. Since the
2026-11-29 upstream merge the resolver is strict: a `-`/`_`-joined word is
part of the model name rather than a provider qualifier, only whitelisted
price-neutral suffixes may be dropped, and suffixes like `-free` never borrow
the base row — so adapter mappings must be explicit. models.dev rows whose
input and output are both zero are discarded as unusable, which means a
genuinely free stealth model can only ever be represented as a zero-rate
config override. The config schema has no alias mechanism, which is why
identities cannot live there.

## OpenCode and GLM Pricing

Origins: `2a37bfce`, GLM-5.2 context correction `103f5ad6`, and pony-alpha
alias `e2c08729`.

- The core pricing alias table maps `openrouter/pony-alpha` to `zai/glm-5`
  (`rust/crates/ccusage-core/src/pricing/data.rs` `ALIASES`). OpenRouter's free
  stealth preview of GLM-5 recorded the marketing id, which carries no version,
  so the fuzzy scan skipped it and the model's whole usage reported as
  unpriced; `zai/glm-5` is the catalog spelling carrying the vendor's list
  rates ($1.00/$3.20/$0.20 per million). Test
  `pricing::tests::names::pony_alpha_prices_as_glm_5_at_the_official_rates`
  (restored 2026-12-02) pins the alias resolution, rates, and context limit.
- `gpt-5.2-codex-xmas` (the December 2025 holiday Codex variant) aliases to
  `gpt-5.2-codex` in `pricing/data.rs` `ALIASES`. Upstream's stricter name
  matching stopped fuzzy-matching it in the 2026-11-29 merge, pricing it at
  $0. Test `prices_the_holiday_codex_variant_as_gpt_5_2_codex`.

- GLM-5.2 is retired from use (fully superseded by GLM-5.3): its hardcoded
  `put_builtin_entry`/context-limit in `pricing.rs` was removed. Bare
  `glm-5.2` still prices via the embedded models.dev snapshot at the
  historical rate it carried when in use ($1.40 per million input, $4.40 per
  million output, no cache-create, 1,000,000-token context).
- The embedded Z.ai rates for `glm-5`, `glm-5-turbo`, and `glm-5.1` are
  upstream's (`pricing/builtin_pricing.rs`; GLM-5.1: $1.40 input / $0.26
  cached-input / $4.40 output per million, no cache-create/storage charge).
  The remaining personal divergence is `context_limit: Some(200_000)` on all
  three rows where upstream carries `None`.
- Include `opencode.db-wal` in source signatures so SQLite WAL writes invalidate
  cached reports even when `opencode.db` itself is unchanged.
- Keep OpenCode `Display` behavior from calculating a derived cost when
  OpenCode stored a zero or omitted cost; Auto treats zero as unknown and
  derives. Explicit calculate mode may use embedded pricing. (`--no-cost` is
  unrelated output suppression — it hides cost columns but never changes
  calculation.)
- Map OpenCode's opaque Kimi coding slug `k2p5` to `moonshot/kimi-k2.5` and
  the free stealth id `muse-spark-1.2-contributor-free` to
  `meta/muse-spark-1.2` in `resolve_open_code_model_name` (2026-11-30). Both
  are identities the strict resolver cannot derive: `k2p5` is not a
  punctuation respelling of `kimi-k2.5`, and `-free` is not a price-neutral
  suffix. Muse is deliberately priced at the FULL non-contributor rates
  ($1.25/$4.25/$0.15 per million input/output/cache-read) — not the cheaper
  contributor row and not zero — per operator decision. Tests:
  `calculates_k2p5_at_standard_kimi_k25_rates` and
  `prices_free_muse_spark_contributor_at_full_muse_spark_rates` in
  `opencode/src/parser/tests.rs`. A directly priced logged id still wins over
  the alias (`prices_the_logged_id_before_its_opencode_alias`). Caveat: online
  LiteLLM resolution uses Meta's correct rates, but the offline embedded
  models.dev fallback prices the `meta/` key at a reseller-marked row ~5.8%
  higher; acceptable for a notional estimate, revisit if it matters.
- `seaglass-alpha-free` is a genuinely free stealth model; because models.dev
  all-zero rows are discarded, it is priced by an explicit zero-rate operator
  override in `~/.claude/ccusage.json` (2026-11-30). This is the canonical
  example of the pricing resolution policy: no catalog row can represent it.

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
- **Correction (2026-11-30 audit, superseding the 2026-09-16 note):** the
  embedded DeepSeek schedule now lives in `pricing/data.rs` and hands off to
  the V4.1 Flash card ($0.30/$1.20/$0.006 per million) after its cutoff, so it
  is not a durable duplicate of the override. The schedule also registers under
  `deepseek-v4-flash` while the logged Singularity id carries a four-digit
  `0731` suffix the strict resolver does not treat as a date — the logged id
  cannot borrow the schedule at all. The `[pi]` config override is therefore
  materially necessary for the intended peak-rate accounting, and wins whenever
  both could apply. `Singularity/GLM-5.3` is still config-only in that no
  `singularity` string exists in core, but note `zai/glm-5.3` is now embedded
  in the models.dev snapshot at identical rates, so that override is a
  precedence guarantee rather than the only rate source.
- The overrides live in `~/.claude/ccusage.json` under
  `defaults.pricingOverrides` (per-token: inputCostPerToken, outputCostPerToken,
  cacheReadInputTokenCost), not embedded in `pricing.rs`. Config
  `mode` must be `calculate` (not `auto`) because omp writes `usage.cost.total
  = 0` into session JSONL (its `models.yml` was all-zeros), and `auto` mode
  trusts a present-but-zero source cost and never falls back to derived
  pricing. `calculate` always derives from tokens and so honors the override.
- `~/.omp/agent/models.yml` practice: keep real rate cards so future omp
  sessions embed a sane non-zero cost. Note (2026-11-30): the file has drifted
  from this ledger's original description — the current lane-rental entry is
  `deepseek-ai/DeepSeek-V4.1-Flash` at Singularity's flat rates and no GLM-5.3
  entry exists. Reconcile the file or this note when the Singularity setup next
  changes. Existing session files retain stale zero cost regardless.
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
- The embedded models.dev catalog (now generated under
  `rust/crates/ccusage-pricing-snapshots/src/`) gained `step-5-preview` rows
  after this override was written — at reseller-marked rates (~$1.05/$2.99 per
  million input/output) that differ from the validated $1.00/$0.05/$2.70 card.
  The override is now a rate correction with precedence, not the only source
  of a price; keep it. The snapshot files track upstream models.dev and are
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

- `parser::entry_id` keys the pi dedupe identity on `message.timestamp` (the
  turn's own epoch-ms stamp, carried as `LoadedEntry.message_id`) in preference
  to the record stamp, falling back to the record stamp when a session predates
  the field. When a turn timestamp exists, `source_entry_id` is deliberately
  ignored for dedupe; it is only part of the key for records without one. Side
  records such as `model_usage` are not assistant messages and keep upstream's
  entry-ID identity.
- Why: omp can write one assistant response to the session file twice, ~19ms
  apart, with two record ids and two record timestamps but one turn timestamp
  and one set of token counts. The record-timestamp identity treats the copy as
  a second entry and double-bills the turn. Observed in
  `2026-09-20T10-41-56-147Z_01a0be68…jsonl` (ids `b8d7e92d` / `970e07a1`,
  input 19,746 | cacheRead 256 | output 64,000), which inflated a day's
  reported output by 64,000 tokens - 45% of that day's output.
- Safety check before adopting: across all 7,869 assistant usage records in this
  machine's omp sessions, exactly one pair collapses under the new identity -
  the known duplicate - and no record lacks `message.timestamp`. Re-verified
  read-only on 2026-12-19 over 453 real Pi/omp session files (23,963 assistant
  records and 842 `model_usage` records): still exactly one collapsing pair,
  the known 2026-09-20 duplicate, and every `model_usage` record lacks a turn
  timestamp and therefore keeps entry-ID identity.
- Tests: `parser::tests::collapses_one_response_written_twice`,
  `keeps_distinct_turns_that_report_identical_usage`, and
  `falls_back_to_record_timestamp_without_a_turn_timestamp` (restored
  2026-12-02 against the current parse path).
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
  windows, so the 256k variant shares the base rate). Under the strict
  resolver both bare slugs would price as missing without the mapping
  (pre-2026-11-29, bare `k3` instead fuzzy-matched the pricier `kimi-k3-fast`
  variant).
- Map the highspeed subscription slugs (`kimi-for-coding-highspeed` and
  `kimi-code/kimi-for-coding-highspeed`) to
  `moonshotai/kimi-k2.7-code-highspeed`: Moonshot's platform lists the tier at
  exactly twice the k2.7-code rates ($1.90/$8.00/$0.38 per million
  input/output/cache-read). The `moonshotai/` spelling remains load-bearing,
  but for a different reason than originally recorded: embedded models.dev
  carries the tier as an exact-only bare row plus a same-rate
  `moonshot/`-prefixed row, which the resolver reaches by stripping the vendor
  prefix. `moonshotai/` collides with no LiteLLM key, so resolution
  deterministically lands on the models.dev tier row at 2x rates instead of
  depending on fuzzy behavior.
- Map the K3.1 coding slugs (`k3.1-pro`, `kimi-code/k3.1-pro`,
  `k3.1-pro-highspeed`, `kimi-code/k3.1-pro-highspeed`) to exact candidates
  `moonshot/kimi-k3.1-pro` and `moonshot/kimi-k3.1-pro-highspeed` (2026-11-30).
  The strict resolver cannot bridge the `kimi-` prefix, so both slugs warned
  as unpriced. Rates per million input/output/cache-read: pro $2/$10/$0.20,
  highspeed $4/$20/$0.20; cache-write equals the input rate. Test:
  `pricing_identity_tests::prices_k3_variant_slugs_at_their_moonshot_rates`.
- Map `k3.2-flash` and `kimi-code/k3.2-flash` to `moonshot/kimi-k3.2-flash`
  (2026-12-23): $0.30/$1.20/$0.006 per million input/output/cache-read, per
  Moonshot's K3.2 Flash guide. The row is in the live models.dev catalog but not
  in the embedded snapshot until the next upstream merge, so `--offline` still
  warns until then. Same test as the K3.1 slugs.

Primary owners: `rust/adapters/kimi/src/{paths,parser,loader}.rs`.

## Pi Session Discovery

Origins: `16b9d1b3`.

- Discover both `.pi/agent/sessions` and `.omp/agent/sessions` under the user's
  home as default pi session roots, filtered to directories that exist, rather
  than upstream's `.pi/agent/sessions` alone (`rust/adapters/pi/src/paths.rs`).
  `PI_AGENT_DIR`, `--pi-path`, `--pi-agent-dir`, or equivalent config still
  wins.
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
- Attach breakdown rows to their parent row's visual block with no intervening
  separator: `push_attached` in `ccusage-terminal/src/table.rs` (`77d0cd26`),
  used by all-agent per-agent/per-model breakdown rows and the projects
  report. The same file carries a `ColumnKind` width model
  (Primary/Detail/Models/Text/Numeric) replacing upstream's per-column aligns,
  a 25-column Models content clamp, and `with_date_compaction_at` used by the
  Codex report.

Primary owners: `rust/crates/ccusage-adapter-all/src/report.rs` (rendering),
`rust/crates/ccusage-cli-parser/src/parser.rs` (flag parsing),
`rust/crates/ccusage-cli/src/types.rs` (`SharedArgs::show_models` / `breakdown`),
and `rust/crates/ccusage-terminal/src/table.rs` (date layout, attached rows).
`--with-models` is listed in `cli-help.json` for the all-agent and projects
reports.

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
  crate), Antigravity trajectory workspace URI. Claude records `cwd` per usage
  record (empty, null, or wrong-typed values count as absent; a nonempty
  recorded cwd wins over transcript-folder inference even when they disagree)
  and matches it with the same directory-or-descendant semantics; only entries
  with no `cwd` fall back to exact encoded-project-slug matching. Setting the
  filter switches Claude to full-entry loading instead of the summary path,
  and dedupe happens before the filter, so a copied transcript's surviving
  copy decides inclusion. Codex skips session files whose `session_meta.cwd`
  does not match.
- Not wired (no local data on this machine): Gemini, Qwen, Goose, Copilot,
  Droid, Kilo, Codebuff, Amp, OpenClaw, Grok, ZCode, Cline, DeepSeek Harness.
  Their entries carry `cwd: None`, so they drop out of `--directory` reports.
  DeepSeek Harness parses a session-header cwd for display but deliberately
  emits `cwd: None`; wiring it would be easy if a need arises.
- The unified row cache that keyed on the project is not ported (see the cache
  section).
- A bare `ccusage` and `ccusage .` read the `monthly` command sections of the
  config (`ccusage-config/src/config/discovery.rs`).

The cross-agent filter was originally spelled `--project`. Use `--directory` in personal scripts. On a unified session report, `--project` and `-p` select only the Claude contribution by name.

Primary owners: `rust/crates/ccusage-cli/src/types.rs`
(`SharedArgs::project_matches` / `claude_project_slug`),
`rust/crates/ccusage-cli-parser/src/parser.rs` (`parse_directory_arg` /
`resolve_project_directory`),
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
- Project loading does not resolve per-source config: `codex.defaults`,
  source-specific paths, timezones, cost modes, and colon command sections do
  not apply, and Codex speed is hard-coded to auto inside `load_project_rows`.
  Named `pi.stores` do apply because they ride on the top-level shared args.
  Treat this as the intended boundary unless a need arises.
- The projects table honors the same Models-column opt-in as unified reports
  (`--with-models` or `--breakdown`).
- Grouping shells out to `git rev-parse --show-toplevel` with git environment
  variables cleared; missing or non-directory paths yield no repository.
  `--by-directory` skips repository grouping. Claude context validation is
  strict: a recorded cwd is accepted only when re-slugging it reproduces the
  transcript folder slug, conflicting cwds poison the context rather than
  choosing one, and moved or deleted directories resolve only when the nearest
  surviving ancestor stays inside the same git root.

## Cross-Agent Model Report

`ccusage models` (`05afe3b3`) groups usage across agents by exact model
label, highest cost first. Residual tokens and costs go to `unknown`.
Unlike `projects`, it uses the unified source resolver, including source
defaults and named Pi stores. It accepts a positional directory as well
as `--directory`, and rejects `--sections` and `--by-agent`.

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
- The 2026-12-02 row cache stores only pre-pricing `RowFacts` and row rejection
  outcomes. Payload bytes are read and checksummed on every scan because the
  schema permits in-place `chat_message` updates; do not weaken that fingerprint
  to length or session metadata alone. Pricing, date conversion, dedupe,
  filtering, sorting, and aggregation remain report-time work.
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
  existing overrides rather than replacing them. The config currently carries
  the swe-1.6/1.7, swe-2, swe-2-flash, and swe-2-1 families in standard and
  lightning variants across the effort tiers; enumerate them there, never in
  core.
- Third-party public model IDs with an effort suffix resolve to the base
  catalog model: `effort_base_model` in the Devin parser strips
  `-low`/`-medium`/`-high`/`-xhigh` from `gemini-*` (2026-11-30) and
  `claude-*`/`gpt-*` (2026-12-08) generation IDs and adds bare `<base>` (plus
  `gemini/<base>` for Gemini) as fuzzy pricing candidates, so
  `gemini-4-neon-high` prices at `gemini-4-neon` rates ($3/$15/$0.15 per
  million — Neon's undiscounted list price), `claude-fable-5-2-high` at
  `claude-fable-5-2`, and `gpt-6-2-astra-high` at `gpt-6-2-astra`. Effort is
  price-neutral. Other unknown third-party IDs still warn as unpriced, and the
  displayed model stays the raw logged id. Tests:
  `prices_neon_high_at_gemini_neon_list_rates`,
  `prices_effort_suffixed_claude_and_gpt_at_base_model_rates`.
- Devin's `ergo-1-0-<effort>` IDs resolve through `amazon/ergo-1-0`
  (2026-12-23) at $1/$3/$0.03 per million input/output/cached, matching
  `devin models list`. Only Ergo also strips `-max`; elsewhere `-max` can name a
  separate model. Test: `prices_ergo_efforts_at_amazon_list_rates`.
- Devin's context compactor (`generation_model: "compactor"`) is priced as
  `gpt-6-luna` (2026-12-08). Evidence: rows carry the response label
  "Compactor (Luna)", and `devin models list` lists GPT-6 Luna as "Low cost"
  at $0.10/$0.50/$0.01 per million (input/output/cached), identical to the
  LiteLLM `gpt-6-luna` row; it is not free. No public doc states compaction
  billing. If Devin changes the compactor's label, revisit the mapping. Test:
  `prices_compactor_at_gpt_6_luna_rates`.
- Discovery covers every `cli*` directory under the Devin data root, not just
  the two known channel names. Cross-database dedupe order is database
  discovery order plus per-database `row_id` — there is no global row ordering
  — and `--directory` filtering happens after dedupe, so the surviving copy's
  working directory decides inclusion.
- `DEVIN_ADAPTER_IMPLEMENTATION_PLAN.md` at the repo root is the retained
  design/verification artifact for this adapter (`2c9fb9ce`). It is historical,
  not a current contract: where it disagrees with this ledger (pricing scope,
  out-of-scope lists), the ledger wins. Docs were synchronized on 2026-12-02:
  `docs/guide/devin/` is the source guide, the source-support Q&A no longer
  claims Devin is unsupported, and the source lists in the docs index,
  all-reports guide, and both READMEs include it.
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

## Operator Tooling

- `scripts/install-release.sh` (`738ada80`) builds the release binary with the
  flake-pinned LiteLLM snapshot prefetched into `~/.cache/ccusage-dev` and
  atomically installs a real-file copy — not a symlink — to
  `~/.local/bin/ccusage`, smoke-testing `--version` before the swap; `--pull`
  fast-forwards the current branch from its tracking remote first. It never
  sets `CCUSAGE_TELEMETRY_ENDPOINT`, but does not scrub an inherited one.
  `rust/justfile` exposes `install`/`update` recipes wrapping it and a `sweep`
  recipe (`5cc9d87e`) running cargo-sweep, which `nix/dev-shell.nix` provides.
  Operator-only tooling; not upstream behavior and not user-facing ccusage
  behavior.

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
- Retired claim: an earlier revision of this ledger said personal added
  `Gemini 3.5 Flash (High/Medium/Low)` display-name effort arms to
  `normalize_antigravity_model`. No such arms exist today — the display-name
  effort families are upstream's 3.6/3.7/3.8 only — so 3.5 text-named effort
  labels lose the effort suffix when normalized. Do not re-add without a
  pricing need.
- Drop both when upstream adds equivalent id mappings.
- Keep the CLI, configuration schema, help, tests, and user-facing documentation
  for the adapter aligned.
- The heuristic-era `antigravity-analysis/` scripts and blueprint were removed;
  they survive in git history alongside the retired adapter.

- 2026-11-29: upstream now maps `m50` to `gemini-3.1-flash-lite` itself; the
  personal duplicate arm was dropped. `m149` remains personal and is the only
  personal arm in `model_name_from_id`'s downstream normalize table. Test
  `maps_m149_id_and_placeholder_to_gemini_3_5_flash_high` (added 2026-12-02).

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
   LOG_LEVEL=0 NO_COLOR=1 COLUMNS=200 TZ=UTC ./rust/target/release/ccusage --offline >/dev/null
   LOG_LEVEL=0 NO_COLOR=1 COLUMNS=200 TZ=UTC ./rust/target/release/ccusage . --offline >/dev/null
   LOG_LEVEL=0 NO_COLOR=1 COLUMNS=200 TZ=UTC ./rust/target/release/ccusage opencode daily --offline --json >/dev/null
   LOG_LEVEL=0 NO_COLOR=1 COLUMNS=200 TZ=UTC ./rust/target/release/ccusage opencode session --offline --json >/dev/null
   LOG_LEVEL=0 NO_COLOR=1 COLUMNS=200 TZ=UTC ./rust/target/release/ccusage daily --offline --json >/dev/null
   LOG_LEVEL=0 NO_COLOR=1 COLUMNS=200 TZ=UTC ./rust/target/release/ccusage session --offline --json >/dev/null
   ```

   The first two commands are the operator's normal entrypoints: bare
   `ccusage` and the directory-filtered shorthand `ccusage .`. Keep both in
   warmed-cache smoke tests rather than testing only explicit `daily` or
   `session` subcommands.
