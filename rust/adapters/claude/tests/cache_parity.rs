#![cfg(test)]

use ccusage_adapter_claude::SOURCE;
use ccusage_adapter_common::source::{
    LoadKind, LoadRequest, ProgressOwner, SourceOptions, UsageSource,
};
use ccusage_core::cli::{CostMode, SharedArgs};
use ccusage_test_support::Fixture;
use std::{path::Path, process::Command};

const CHILD_OUT: &str = "CLAUDE_CACHE_CHILD_OUT";
const BAD_USAGE: &str =
    r#"{"type":"assistant","timestamp":"bad","message":{"usage":{"input_tokens":1}}}"#;

fn usage(ts: &str, id: &str, input: u64, out: u64) -> String {
    format!(
        r#"{{"type":"assistant","timestamp":"{ts}","sessionId":"session-a","requestId":"req-{id}","message":{{"id":"msg-{id}","model":"claude-sonnet-4-20250514","usage":{{"input_tokens":{input},"output_tokens":{out},"cache_creation_input_tokens":0,"cache_read_input_tokens":0}}}}}}"#
    )
}

fn load(shared: &SharedArgs) -> String {
    let loaded = SOURCE
        .load_rows(&LoadRequest {
            kind: LoadKind::Day,
            shared,
            options: SourceOptions::default(),
            pricing: None,
            progress: ProgressOwner::Caller,
        })
        .unwrap();
    format!(
        "{:?}\n{:?}",
        loaded.rows,
        loaded.diagnostics.warnings(shared)
    )
}

fn run_child(fixture: &Fixture, cache: &Path, out: &Path) {
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["cache_child_stage", "--exact", "--nocapture"])
        .env("CLAUDE_CONFIG_DIR", fixture.path("home"))
        .env("XDG_CACHE_HOME", cache)
        .env(CHILD_OUT, out)
        .env("LOG_LEVEL", "0")
        .status()
        .unwrap();
    assert!(status.success());
}

fn cache_file(cache: &Path) -> std::path::PathBuf {
    cache.join("ccusage/usage-rust/claude-file-events-v2.json")
}

fn mutate_first_cached_input(cache: &Path) -> Vec<u8> {
    let path = cache_file(cache);
    let original = std::fs::read(&path).unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&original).unwrap();
    let entry = json["files"]
        .as_object_mut()
        .and_then(|files| files.values_mut().next())
        .and_then(|entries| entries.as_array_mut())
        .and_then(|entries| entries.first_mut())
        .expect("cached file entry");
    entry["read"]["r"][0]["u"][0] = serde_json::json!(999);
    std::fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();
    original
}

#[test]
fn cache_child_stage() {
    let Some(out) = ccusage_core::cli::environment::Environment::current().var_os(CHILD_OUT) else {
        return;
    };
    ccusage_test_support::install_pricing_snapshots();
    ccusage_core::usage_cache::enable();
    let shared = SharedArgs {
        mode: CostMode::Display,
        offline: true,
        single_thread: true,
        timezone: Some(ccusage_core::cli::ReportTimezone::UTC),
        ..Default::default()
    };
    std::fs::write(out, load(&shared)).unwrap();
}

#[test]
fn persistent_cache_is_read_and_append_invalidation_preserves_output() {
    let fixture = Fixture::new();
    let file = fixture.write_file(
        "home/projects/project-a/session.jsonl",
        format!(
            "{}\n{}\n",
            usage("2026-01-02T00:00:00Z", "one", 100, 10),
            BAD_USAGE
        ),
    );
    let cache = fixture.create_dir_all("cache");
    let cold_out = fixture.path("cold.out");
    let warm_out = fixture.path("warm.out");
    let restored_out = fixture.path("restored.out");
    let appended_out = fixture.path("appended.out");
    let rewarmed_out = fixture.path("rewarmed.out");

    run_child(&fixture, &cache, &cold_out);
    assert!(cache_file(&cache).is_file());
    let cold = std::fs::read_to_string(&cold_out).unwrap();
    assert!(cold.contains("input_tokens: 100"), "{cold}");

    let original_cache = mutate_first_cached_input(&cache);
    run_child(&fixture, &cache, &warm_out);
    let warm = std::fs::read_to_string(&warm_out).unwrap();
    assert!(warm.contains("input_tokens: 999"), "{warm}");

    std::fs::write(cache_file(&cache), original_cache).unwrap();
    run_child(&fixture, &cache, &restored_out);
    assert_eq!(std::fs::read_to_string(&restored_out).unwrap(), cold);

    let mut bytes = format!(
        "{}\n{}\n",
        usage("2026-01-02T00:00:00Z", "one", 100, 10),
        BAD_USAGE
    );
    bytes.push_str(&format!(
        "{}\n",
        usage("2026-01-02T00:02:00Z", "two", 200, 20)
    ));
    std::fs::write(&file, bytes).unwrap();
    run_child(&fixture, &cache, &appended_out);
    let appended = std::fs::read_to_string(&appended_out).unwrap();
    assert_ne!(appended, cold);
    assert!(appended.contains("input_tokens: 300"), "{appended}");

    run_child(&fixture, &cache, &rewarmed_out);
    assert_eq!(std::fs::read_to_string(&rewarmed_out).unwrap(), appended);
}
