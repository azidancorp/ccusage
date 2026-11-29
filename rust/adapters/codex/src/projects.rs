use std::collections::BTreeMap;

use super::{aggregate::load_groups_with_diagnostics, parser::codex_session_id, paths};
use crate::{
    CodexGroup, Result,
    cli::{AgentReportKind, SharedArgs},
};

pub const RESTORED_PROJECT_LABEL: &str = "Restored usage (project unavailable)";

/// Groups replay-filtered, deduplicated usage by the session's recorded cwd.
/// An empty key keeps usage with missing or conflicting project metadata visible.
pub fn load_project_groups(shared: &SharedArgs) -> Result<BTreeMap<String, CodexGroup>> {
    let diagnostics = ccusage_core::Diagnostics::new("codex");
    let pricing = ccusage_adapter_common::source::ReportPricing::for_load(shared, None);
    let (sessions, _) = load_groups_with_diagnostics(
        shared,
        AgentReportKind::Session,
        pricing.get(),
        &diagnostics,
    )?;
    diagnostics.emit(shared.debug);
    let mut projects = BTreeMap::<String, Option<String>>::new();
    for group in
        paths::collect_deduped_codex_usage_files(&paths::codex_usage_sources()?, &diagnostics)
    {
        for file in group.files {
            let id = codex_session_id(group.source.dir(), &file);
            if !sessions.contains_key(&id) {
                continue;
            }
            let cwd = paths::session_metadata(&file).and_then(|record| {
                let payload = record.get("payload")?;
                if let Some(cwd) = payload
                    .get("cwd")
                    .and_then(|cwd| cwd.as_str())
                    .filter(|cwd| !cwd.trim().is_empty())
                {
                    Some(cwd.to_string())
                } else {
                    (payload.get("source").and_then(|source| source.as_str())
                        == Some("ccusage_reconstruction"))
                    .then(|| RESTORED_PROJECT_LABEL.to_string())
                }
            });
            projects
                .entry(id)
                .and_modify(|existing| {
                    if *existing != cwd {
                        *existing = None;
                    }
                })
                .or_insert(cwd);
        }
    }
    let mut groups = BTreeMap::new();
    for (session_id, group) in sessions {
        let project = projects
            .get(&session_id)
            .and_then(Clone::clone)
            .unwrap_or_default();
        merge_group(groups.entry(project).or_default(), group);
    }
    // Merge only after source-level replay filtering, dedupe and date bounds.
    // Native session buckets retain distinct sessions and all pricing tiers.
    Ok(groups)
}

/// [`load_project_groups`] as unified rows (`period` holds the project key),
/// priced with automatic speed detection.
pub fn load_project_rows(
    shared: &SharedArgs,
    pricing: Option<&ccusage_core::PricingMap>,
) -> Result<Vec<ccusage_adapter_common::rows::SourceRow>> {
    let speed = crate::resolve_codex_speed(crate::cli::CodexSpeed::Auto);
    Ok(load_project_groups(shared)?
        .iter()
        .map(|(project, group)| {
            crate::unified_row_from_group(
                ccusage_adapter_common::source::LoadKind::Day,
                project,
                group,
                pricing,
                speed,
                shared.mode,
            )
        })
        .collect())
}

fn merge_group(target: &mut CodexGroup, group: CodexGroup) {
    target.input_tokens = target.input_tokens.saturating_add(group.input_tokens);
    target.cached_input_tokens = target
        .cached_input_tokens
        .saturating_add(group.cached_input_tokens);
    target.cache_creation_tokens = target
        .cache_creation_tokens
        .saturating_add(group.cache_creation_tokens);
    target.output_tokens = target.output_tokens.saturating_add(group.output_tokens);
    target.reasoning_output_tokens = target
        .reasoning_output_tokens
        .saturating_add(group.reasoning_output_tokens);
    target.total_tokens = target.total_tokens.saturating_add(group.total_tokens);
    if group.last_activity > target.last_activity {
        target.last_activity = group.last_activity;
    }
    for (model, usage) in group.models {
        let combined = target.models.entry(model).or_default();
        combined.usage += usage.usage;
        combined.tier_usage += usage.tier_usage;
        combined.total_tokens = combined.total_tokens.saturating_add(usage.total_tokens);
        combined.reasoning_output_tokens = combined
            .reasoning_output_tokens
            .saturating_add(usage.reasoning_output_tokens);
        combined.is_fallback |= usage.is_fallback;
        for (tiers, bucket) in usage.configured_copy_usage {
            *combined.configured_copy_usage.entry(tiers).or_default() += bucket;
        }
        for (timestamp, row) in usage.timestamped_usage {
            let at = combined.timestamped_usage.entry(timestamp).or_default();
            at.usage += row.usage;
            at.tier_usage += row.tier_usage;
            for (tiers, bucket) in row.configured_copy_usage {
                *at.configured_copy_usage.entry(tiers).or_default() += bucket;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ccusage_test_support::{Environment, fs_fixture};
    use serde_json::json;

    fn rollout(id: &str, cwd: Option<&str>, date: &str, tokens: u64) -> String {
        let meta = json!({"type":"session_meta", "payload":{"id":id,"cwd":cwd}});
        let usage = json!({"type":"event_msg", "timestamp":format!("{date}T12:00:00Z"),
        "payload":{"type":"token_count","info":{"model":"gpt-5","last_token_usage":{
            "input_tokens":tokens,"cached_input_tokens":0,"output_tokens":1,"total_tokens":tokens+1
        }}}});
        format!("{meta}\n{usage}\n")
    }

    #[test]
    fn identifies_restored_usage_from_metadata_without_guessing_projects() {
        let restored = rollout("restored", None, "2026-01-01", 10).replacen(
            "\"payload\":{",
            "\"payload\":{\"source\":\"ccusage_reconstruction\",",
            1,
        );
        let named = rollout("named", Some("/work/a"), "2026-01-01", 20).replacen(
            "\"payload\":{",
            "\"payload\":{\"source\":\"ccusage_reconstruction\",",
            1,
        );
        let fixture = fs_fixture!({
            "sessions/restored.jsonl": restored,
            "sessions/named.jsonl": named,
            "sessions/ccusage-reconstructed-ordinary.jsonl": rollout("ordinary", None, "2026-01-01", 30),
        });
        ccusage_test_support::install_pricing_snapshots();
        Environment::with_var("CODEX_HOME", fixture.root()).run(|| {
            let groups = load_project_groups(&SharedArgs {
                json: true,
                ..SharedArgs::with_defaults()
            })
            .unwrap();
            assert_eq!(
                groups["Restored usage (project unavailable)"].input_tokens,
                10
            );
            assert_eq!(groups["/work/a"].input_tokens, 20);
            assert_eq!(groups[""].input_tokens, 30);
        });
    }

    #[test]
    fn merges_sessions_by_project_and_retains_unknown_usage() {
        let fixture = fs_fixture!({
            "sessions/rollout-a.jsonl": rollout("a", Some("/work/a"), "2026-01-01", 10),
            "sessions/rollout-b.jsonl": rollout("b", Some("/work/a"), "2026-02-01", 20),
            "sessions/rollout-d.jsonl": rollout("d", Some("/work/a"), "2026-02-01", 20),
            "sessions/rollout-c.jsonl": rollout("c", Some("/work/b"), "2026-02-01", 100),
            "sessions/rollout-unknown.jsonl": rollout("unknown", None, "2026-02-01", 200),
        });
        ccusage_test_support::install_pricing_snapshots();
        Environment::with_var("CODEX_HOME", fixture.root()).run(|| {
            let args = SharedArgs {
                json: true,
                ..SharedArgs::with_defaults()
            };
            let groups = load_project_groups(&args).unwrap();
            assert_eq!(groups.len(), 3);
            // Sessions b and d hold identical recordless usage at the same instant;
            // upstream's dedupe counts it once (adopted 2026-11-29).
            assert_eq!(groups["/work/a"].models["gpt-5"].usage.input_tokens, 30);
            assert_eq!(groups[""].models["gpt-5"].usage.input_tokens, 200);
            let args = SharedArgs {
                since: Some("20260201".parse().unwrap()),
                ..args
            };
            let groups = load_project_groups(&args).unwrap();
            assert_eq!(groups["/work/a"].models["gpt-5"].usage.input_tokens, 20);
        });
    }

    #[test]
    fn excludes_replayed_parent_history_before_project_and_date_grouping() {
        let parent = rollout("parent", Some("/work/parent"), "2026-01-01", 10);
        let child_meta = json!({"type":"session_meta", "payload":{"id":"child", "cwd":"/work/child", "forked_from_id":"parent"}});
        let own = rollout("child", Some("/work/child"), "2026-02-01", 20);
        let fixture = fs_fixture!({
            "sessions/rollout-parent.jsonl": parent.clone(),
            "sessions/rollout-child.jsonl": format!("{child_meta}\n{}\n{}\n", parent.lines().nth(1).unwrap(), own.lines().nth(1).unwrap()),
        });
        ccusage_test_support::install_pricing_snapshots();
        Environment::with_var("CODEX_HOME", fixture.root()).run(|| {
            let args = SharedArgs {
                json: true,
                ..SharedArgs::with_defaults()
            };
            let groups = load_project_groups(&args).unwrap();
            assert_eq!(
                groups["/work/parent"].models["gpt-5"].usage.input_tokens,
                10
            );
            assert_eq!(groups["/work/child"].models["gpt-5"].usage.input_tokens, 20);
            let args = SharedArgs {
                since: Some("20260201".parse().unwrap()),
                ..args
            };
            let groups = load_project_groups(&args).unwrap();
            assert_eq!(groups.len(), 1);
            assert_eq!(groups["/work/child"].models["gpt-5"].usage.input_tokens, 20);
        });
    }

    #[test]
    fn reads_project_metadata_from_compressed_rollouts() {
        let fixture = fs_fixture!({});
        let file = fixture.write_file("sessions/rollout-a.jsonl.zst", "");
        std::fs::write(
            file,
            zstd::stream::encode_all(
                rollout("a", Some("/work/a"), "2026-02-01", 10).as_bytes(),
                3,
            )
            .unwrap(),
        )
        .unwrap();
        ccusage_test_support::install_pricing_snapshots();
        Environment::with_var("CODEX_HOME", fixture.root()).run(|| {
            let args = SharedArgs {
                json: true,
                project: Some("/work/a".into()),
                ..SharedArgs::with_defaults()
            };
            let groups = load_project_groups(&args).unwrap();
            assert_eq!(groups["/work/a"].models["gpt-5"].usage.input_tokens, 10);
        });
    }
}
