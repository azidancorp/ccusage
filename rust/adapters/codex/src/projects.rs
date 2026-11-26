use std::collections::BTreeMap;

use super::{
    aggregate::{load_groups, merge_groups},
    parser::codex_session_id,
    paths,
};
use crate::{
    CodexGroup, Result,
    cli::{AgentReportKind, SharedArgs},
};

pub const RESTORED_PROJECT_LABEL: &str = "Restored usage (project unavailable)";

/// Groups replay-filtered, deduplicated usage by the session's recorded cwd.
/// An empty key keeps usage with missing or conflicting project metadata visible.
pub fn load_project_groups(shared: &SharedArgs) -> Result<BTreeMap<String, CodexGroup>> {
    let sessions = load_groups(shared, AgentReportKind::Session)?;
    let mut projects = BTreeMap::<String, Option<String>>::new();
    for group in paths::collect_deduped_codex_usage_files(&paths::codex_usage_sources()?) {
        for file in group.files {
            let id = codex_session_id(&group.dir, &file);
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
        merge_groups(&mut groups, BTreeMap::from([(project, group)]));
    }
    // Merge only after source-level replay filtering, dedupe and date bounds.
    // Native session buckets retain distinct sessions and all pricing tiers.
    Ok(groups)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ccusage_test_support::{EnvVarGuard, fs_fixture};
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
        let _env = EnvVarGuard::set("CODEX_HOME", fixture.root());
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
        let _env = EnvVarGuard::set("CODEX_HOME", fixture.root());
        let args = SharedArgs {
            json: true,
            ..SharedArgs::with_defaults()
        };
        let groups = load_project_groups(&args).unwrap();
        assert_eq!(groups.len(), 3);
        assert_eq!(groups["/work/a"].models["gpt-5"].input_tokens, 50);
        assert_eq!(groups[""].models["gpt-5"].input_tokens, 200);
        let args = SharedArgs {
            since: Some("20260201".into()),
            ..args
        };
        let groups = load_project_groups(&args).unwrap();
        assert_eq!(groups["/work/a"].models["gpt-5"].input_tokens, 40);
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
        let _env = EnvVarGuard::set("CODEX_HOME", fixture.root());
        let args = SharedArgs {
            json: true,
            ..SharedArgs::with_defaults()
        };
        let groups = load_project_groups(&args).unwrap();
        assert_eq!(groups["/work/parent"].models["gpt-5"].input_tokens, 10);
        assert_eq!(groups["/work/child"].models["gpt-5"].input_tokens, 20);
        let args = SharedArgs {
            since: Some("20260201".into()),
            ..args
        };
        let groups = load_project_groups(&args).unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups["/work/child"].models["gpt-5"].input_tokens, 20);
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
        let _env = EnvVarGuard::set("CODEX_HOME", fixture.root());
        let args = SharedArgs {
            json: true,
            project: Some("/work/a".into()),
            ..SharedArgs::with_defaults()
        };
        let groups = load_project_groups(&args).unwrap();
        assert_eq!(groups["/work/a"].models["gpt-5"].input_tokens, 10);
    }
}
