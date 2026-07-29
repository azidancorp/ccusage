# ccusage-adapter-antigravity

The personal-branch Antigravity adapter. It reads local Antigravity conversation
databases and produces heuristic token and cost estimates because the source
does not expose official per-turn token counts.

## Owns

- `loader.rs` - read-only SQLite loading.
- `parser.rs` and `proto.rs` - conversation decoding and heuristic token mapping.
- `paths.rs` - `ANTIGRAVITY_DATA_DIR` discovery.
- `report.rs` - report aggregation and JSON shaping.

## Data source

- `${ANTIGRAVITY_DATA_DIR:-~/.gemini/antigravity-cli}`

## Public surface

- `load_entries`
- `summarize_entries`
- `run`

## Depends on

- `ccusage-adapter-common`
- `ccusage-core`
- `jiff`
- `serde_json`
- `sqlite`

## Build layer

Built in the `adapters` Crane artifact layer.
