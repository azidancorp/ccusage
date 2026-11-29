# ccusage-adapter-all

Unified reports. Keep source adapters independent of each other.

Personal branch: `projects.rs` (`run_projects`) groups usage across agents by Git
checkout for `ccusage projects`, and `projects/visibility.rs` folds insignificant
projects into an Other row. Sources hand it entries through
`UsageSource::load_project_entries`; Codex groups by session `cwd` natively.

## Build layer

Built in the `adapters` Crane layer. A change to any source adapter recompiles
this crate.
