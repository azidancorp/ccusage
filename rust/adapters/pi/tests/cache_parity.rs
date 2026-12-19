#![cfg(test)]

use std::{path::Path, process::Command};

use ccusage_adapter_common::source::{
    LoadKind, LoadRequest, ProgressOwner, SourceOptions, UsageSource,
};
use ccusage_adapter_pi::{NamedStore, SOURCE};
use ccusage_core::cli::{CostMode, SharedArgs};
use ccusage_test_support::{Environment, Fixture, instant, set_modified};
use serde_json::{Value, json};

const CHILD_OUT: &str = "PI_CACHE_CHILD_OUT";
const DISABLE_CACHE: &str = "PI_CACHE_DISABLE";
const CACHE_FILE: &str = "ccusage/usage-rust/pi-file-events-v3.json";

fn session_line(id: &str, timestamp: &str, parent: Option<&Path>) -> String {
    let mut line = json!({
        "type": "session",
        "id": id,
        "timestamp": timestamp,
    });
    if let Some(parent) = parent {
        line["parentSession"] = json!(parent.to_string_lossy().to_string());
    }
    line.to_string()
}

fn usage_line(timestamp: &str, input: u64, cost: f64) -> String {
    json!({
        "type": "message",
        "timestamp": timestamp,
        "message": {
            "role": "assistant",
            "model": "gpt-5",
            "usage": {
                "input": input,
                "output": 10,
                "cacheRead": 20,
                "cacheWrite": 3,
                "totalTokens": input + 33,
                "cost": {"total": cost},
            },
        },
    })
    .to_string()
}

fn linked_usage_line(id: &str, parent_id: Option<&str>, timestamp: &str, input: u64) -> String {
    let mut line = json!({
        "type": "message",
        "id": id,
        "timestamp": timestamp,
        "message": {
            "role": "assistant",
            "model": "gpt-5",
            "usage": {
                "input": input,
                "output": 10,
                "cacheRead": 20,
                "cacheWrite": 3,
                "totalTokens": input + 33,
                "cost": {"total": 0.01},
            },
        },
    });
    line["parentId"] = parent_id.map_or(Value::Null, |parent_id| json!(parent_id));
    line.to_string()
}

fn linked_usage_line_with_cost(
    id: &str,
    parent_id: Option<&str>,
    timestamp: &str,
    input: u64,
    display_cost: f64,
) -> String {
    let mut line = json!({
        "type": "message",
        "id": id,
        "timestamp": timestamp,
        "message": {
            "role": "assistant",
            "model": "gpt-5",
            "usage": {
                "input": input,
                "output": 10,
                "cacheRead": 20,
                "cacheWrite": 3,
                "totalTokens": input + 33,
                "cost": {"total": display_cost},
            },
        },
    });
    line["parentId"] = parent_id.map_or(Value::Null, |parent_id| json!(parent_id));
    line.to_string()
}

fn user_line(id: &str, parent_id: Option<&str>, timestamp: &str) -> String {
    let mut line = json!({
        "type": "message",
        "id": id,
        "timestamp": timestamp,
        "message": {"role": "user", "content": "hello"},
    });
    line["parentId"] = parent_id.map_or(Value::Null, |parent_id| json!(parent_id));
    line.to_string()
}

fn model_usage_line(
    id: &str,
    parent_id: &str,
    timestamp: &str,
    input: u64,
    display_cost: f64,
) -> String {
    json!({
        "type": "model_usage",
        "id": id,
        "parentId": parent_id,
        "timestamp": timestamp,
        "purpose": "title",
        "role": "tiny",
        "api": "openai-responses",
        "provider": "openai",
        "model": "gpt-5-mini",
        "usage": {
            "input": input,
            "output": 5,
            "cacheRead": 0,
            "cacheWrite": 0,
            "totalTokens": input + 5,
            "cost": {"total": display_cost},
        },
        "stopReason": "stop",
    })
    .to_string()
}

fn tool_result_usage_line(
    id: &str,
    parent_id: &str,
    timestamp: &str,
    input: u64,
    display_cost: f64,
) -> String {
    json!({
        "type": "message",
        "id": id,
        "parentId": parent_id,
        "timestamp": timestamp,
        "message": {
            "role": "toolResult",
            "toolCallId": "call-1",
            "toolName": "advisor",
            "content": [],
            "isError": false,
            "usage": {
                "input": input,
                "output": 5,
                "cacheRead": 0,
                "cacheWrite": 0,
                "totalTokens": input + 5,
                "cost": {"total": display_cost},
            },
        },
    })
    .to_string()
}

fn zero_token_assistant_line(id: &str, parent_id: &str, timestamp: &str, cost: Value) -> String {
    json!({
        "type": "message",
        "id": id,
        "parentId": parent_id,
        "timestamp": timestamp,
        "message": {
            "role": "assistant",
            "model": "gpt-5",
            "usage": {
                "input": 0,
                "output": 0,
                "cacheRead": 0,
                "cacheWrite": 0,
                "totalTokens": 0,
                "cost": cost,
            },
        },
    })
    .to_string()
}

fn discarded_turn_usage_lines(turn: &str, id: &str) -> [String; 2] {
    let turn: Value = serde_json::from_str(turn).unwrap();
    let parent_id = turn["parentId"].clone();
    let replacement = json!({
        "type": "model_usage",
        "id": id,
        "parentId": parent_id,
        "timestamp": turn["timestamp"],
        "activeLeafId": parent_id,
        "purpose": "discarded-turn",
        "api": "openai-responses",
        "provider": "openai",
        "model": turn["message"]["model"],
        "usage": turn["message"]["usage"],
        "stopReason": "stop",
    });
    let marker = json!({
        "type": "branch_summary",
        "id": format!("{id}-marker"),
        "parentId": parent_id,
        "timestamp": "2026-01-01T12:00:00.000Z",
        "fromId": parent_id,
        "summary": "",
        "details": {"kind": "discarded-entry-branch", "discardedEntryId": turn["id"]},
    });
    [replacement.to_string(), marker.to_string()]
}

fn shared() -> SharedArgs {
    SharedArgs {
        mode: CostMode::Display,
        offline: true,
        single_thread: true,
        debug: true,
        timezone: Some(ccusage_core::cli::ReportTimezone::UTC),
        ..Default::default()
    }
}

fn child_shared() -> SharedArgs {
    SharedArgs {
        single_thread: false,
        ..shared()
    }
}

fn load(shared: &SharedArgs) -> String {
    let loaded = SOURCE
        .load_rows(&LoadRequest {
            kind: LoadKind::Session,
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

fn run_child(cache: &Path, sessions: &Path, out: &Path) {
    run_child_with_cache(cache, sessions, out, true);
}

fn run_child_without_cache(cache: &Path, sessions: &Path, out: &Path) {
    run_child_with_cache(cache, sessions, out, false);
}

fn run_child_with_cache(cache: &Path, sessions: &Path, out: &Path, enable_cache: bool) {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["cache_child_stage", "--exact", "--nocapture"])
        .env("PI_AGENT_DIR", sessions)
        .env("XDG_CACHE_HOME", cache)
        .env(CHILD_OUT, out)
        .env("LOG_LEVEL", "0");
    if !enable_cache {
        command.env(DISABLE_CACHE, "1");
    }
    let status = command.status().unwrap();
    assert!(status.success());
}

fn cache_file(cache: &Path) -> std::path::PathBuf {
    cache.join(CACHE_FILE)
}

fn cached_usage_records(cache: &Path) -> Vec<Value> {
    let cache_json: Value =
        serde_json::from_slice(&std::fs::read(cache_file(cache)).unwrap()).unwrap();
    cache_json["files"]
        .as_object()
        .expect("cache files object")
        .values()
        .flat_map(|entries| entries.as_array().expect("cache file entries"))
        .flat_map(|entry| entry["read"]["u"].as_array().expect("cached usage records"))
        .cloned()
        .collect()
}

fn mutate_target_cached_input(cache: &Path) -> Vec<u8> {
    let path = cache_file(cache);
    let original = std::fs::read(&path).unwrap();
    let mut cache_json: Value = serde_json::from_slice(&original).unwrap();
    let mut mutated = false;
    for entries in cache_json["files"]
        .as_object_mut()
        .expect("cache files object")
        .values_mut()
    {
        for entry in entries.as_array_mut().expect("cache file entries") {
            for record in entry["read"]["u"]
                .as_array_mut()
                .expect("cached usage records")
            {
                if record["u"][0] == json!(111) {
                    record["u"][0] = json!(999);
                    mutated = true;
                }
            }
        }
    }
    assert!(mutated, "target usage record was not cached");
    std::fs::write(&path, serde_json::to_vec(&cache_json).unwrap()).unwrap();
    original
}

#[test]
fn cache_child_stage() {
    let Some(out) = Environment::current().var_os(CHILD_OUT) else {
        return;
    };
    ccusage_test_support::install_pricing_snapshots();
    if Environment::current().var_os(DISABLE_CACHE).is_none() {
        ccusage_core::usage_cache::enable();
    }
    std::fs::write(out, load(&child_shared())).unwrap();
}

#[test]
fn persistent_cache_preserves_output_diagnostics_replay_and_invalidation() {
    let fixture = Fixture::new();
    let parent = fixture.write_file(
        "sessions/project-a/root.jsonl",
        [
            session_line("root", "2026-01-01T00:00:00.000Z", None),
            usage_line("2026-01-02T10:00:00.000Z", 100, 0.01),
            usage_line("2026-01-02T11:00:00.000Z", 200, 0.02),
        ]
        .join("\n"),
    );
    fixture.write_file(
        "sessions/project-a/child.jsonl",
        [
            session_line("child", "2026-01-02T11:00:00.000Z", Some(&parent)),
            usage_line("2026-01-02T10:00:00.000Z", 100, 0.01),
            usage_line("2026-01-02T11:00:00.000Z", 200, 0.02),
            usage_line("2026-01-02T12:00:00.000Z", 300, 0.03),
        ]
        .join("\n"),
    );
    let linked_parent = fixture.write_file(
        "sessions/project-c/linked-root.jsonl",
        [
            session_line("linked-root", "2026-01-01T00:00:00.000Z", None),
            linked_usage_line("a", None, "2026-01-02T10:00:00.000Z", 1000),
            linked_usage_line("x", Some("a"), "2026-01-02T10:30:00.000Z", 1500),
            linked_usage_line("y", Some("a"), "2026-01-02T11:00:00.000Z", 2000),
            linked_usage_line("z", Some("y"), "2026-01-02T12:00:00.000Z", 2500),
        ]
        .join("\n"),
    );
    fixture.write_file(
        "sessions/project-c/linked-child.jsonl",
        [
            session_line(
                "linked-child",
                "2026-01-02T12:00:00.000Z",
                Some(&linked_parent),
            ),
            linked_usage_line("a", None, "2026-01-02T10:00:00.000Z", 1000),
            linked_usage_line("y", Some("a"), "2026-01-02T11:00:00.000Z", 2000),
            linked_usage_line("z", Some("y"), "2026-01-02T12:00:00.000Z", 2500),
            linked_usage_line("child-only", Some("z"), "2026-01-02T13:00:00.000Z", 3000),
        ]
        .join("\n"),
    );
    let cache_user = user_line("cu1", None, "2026-01-01T10:00:01.000Z");
    let cache_first =
        linked_usage_line_with_cost("ca1", Some("cu1"), "2026-01-01T10:00:05.000Z", 4100, 0.2);
    let cache_discarded =
        linked_usage_line_with_cost("ct1", Some("ca1"), "2026-01-01T10:00:07.000Z", 410, 0.1);
    let cache_model_side = model_usage_line("cm1", "cu1", "2026-01-01T10:00:08.000Z", 41, 0.05);
    let cache_tool_side =
        tool_result_usage_line("ctool1", "cu1", "2026-01-01T10:00:09.000Z", 42, 0.06);
    let zero_components =
        json!({"input": 0.15, "output": 0.0, "cacheRead": 0.0, "cacheWrite": 0.0});
    let mut zero_filled = zero_components.clone();
    zero_filled["total"] = json!(0.15);
    let cache_zero_components =
        zero_token_assistant_line("cz1", "ca1", "2026-01-01T10:00:10.000Z", zero_components);
    let cache_zero_filled =
        zero_token_assistant_line("cz1", "ca1", "2026-01-01T10:00:10.000Z", zero_filled);
    let cache_parent = fixture.write_file(
        "sessions/project-d/cache-parent.jsonl",
        [
            session_line("cache-parent", "2026-01-01T10:00:00.000Z", None),
            cache_user.clone(),
            cache_first.clone(),
            cache_model_side.clone(),
            cache_tool_side.clone(),
            cache_zero_components,
        ]
        .into_iter()
        .chain(discarded_turn_usage_lines(&cache_discarded, "cr1"))
        .collect::<Vec<_>>()
        .join("\n"),
    );
    fixture.write_file(
        "sessions/project-d/cache-child.jsonl",
        [
            session_line(
                "cache-child",
                "2026-01-01T11:00:00.000Z",
                Some(&cache_parent),
            ),
            cache_user,
            cache_first,
            cache_discarded,
            cache_model_side,
            cache_tool_side,
            cache_zero_filled,
            user_line("cu2", Some("ca1"), "2026-01-01T11:00:01.000Z"),
            linked_usage_line_with_cost("cb1", Some("cu2"), "2026-01-01T11:00:05.000Z", 777, 0.3),
        ]
        .join("\n"),
    );
    let duplicate = usage_line("2026-01-02T13:00:00.000Z", 400, 0.04);
    fixture.write_file(
        "sessions/project-b/agent_duplicate.jsonl",
        [duplicate.clone(), duplicate].join("\n"),
    );
    let target = fixture.write_file(
        "sessions/project-b/agent_target.jsonl",
        [
            usage_line("2026-01-02T14:00:00.000Z", 111, 0.05),
            r#"{"type":"message","timestamp":"bad","message":{"role":"assistant","model":"gpt-5","usage":{"input":1,"output":1}}}"#.to_owned(),
        ]
        .join("\n"),
    );
    let cache = fixture.create_dir_all("cache");
    let sessions = fixture.path("sessions");
    let uncached_out = fixture.path("uncached.out");
    let cold_out = fixture.path("cold.out");
    let warm_out = fixture.path("warm.out");
    let restored_out = fixture.path("restored.out");
    let appended_out = fixture.path("appended.out");
    let rewarmed_out = fixture.path("rewarmed.out");
    let modified_out = fixture.path("modified.out");

    run_child_without_cache(&cache, &sessions, &uncached_out);
    assert!(!cache_file(&cache).exists());
    run_child(&cache, &sessions, &cold_out);
    assert!(cache_file(&cache).is_file());
    let cold = std::fs::read_to_string(&cold_out).unwrap();
    assert_eq!(cold, std::fs::read_to_string(&uncached_out).unwrap());
    assert!(cold.contains("input_tokens: 111"), "{cold}");
    assert!(cold.contains("input_tokens: 400"), "{cold}");
    assert!(!cold.contains("input_tokens: 800"), "{cold}");
    assert!(!cold.contains("input_tokens: 600"), "{cold}");
    assert!(cold.contains("input_tokens: 3000"), "{cold}");
    assert!(!cold.contains("input_tokens: 7500"), "{cold}");
    assert!(cold.contains("input_tokens: 4593"), "{cold}");
    assert!(cold.contains("input_tokens: 777"), "{cold}");
    assert!(!cold.contains("input_tokens: 5370"), "{cold}");
    assert!(cold.contains("invalid timestamp"), "{cold}");
    let cached_records = cached_usage_records(&cache);
    assert!(
        cached_records
            .iter()
            .any(|record| record["k"] == "ModelUsage"),
        "model_usage carrier was not cached"
    );
    assert!(
        cached_records
            .iter()
            .any(|record| record["k"] == "ToolResult"),
        "toolResult carrier was not cached"
    );
    assert!(
        cached_records.iter().any(|record| record["rid"] == "ct1"),
        "discarded-turn replacement id was not cached"
    );
    assert!(
        cached_records
            .iter()
            .any(|record| record["f"] == json!(0.15_f64.to_bits())),
        "filled missing cost total was not cached"
    );
    assert!(
        cached_records
            .iter()
            .any(|record| record["l"] == 2 && record["u"][0] == 1),
        "invalid-timestamp usage line number was not cached"
    );

    let original_cache = mutate_target_cached_input(&cache);
    run_child(&cache, &sessions, &warm_out);
    let warm = std::fs::read_to_string(&warm_out).unwrap();
    assert!(warm.contains("input_tokens: 999"), "{warm}");

    std::fs::write(cache_file(&cache), original_cache).unwrap();
    run_child(&cache, &sessions, &restored_out);
    assert_eq!(std::fs::read_to_string(&restored_out).unwrap(), cold);

    let mut appended_source = std::fs::read_to_string(&target).unwrap();
    appended_source.push('\n');
    appended_source.push_str(&usage_line("2026-01-02T15:00:00.000Z", 222, 0.06));
    appended_source.push('\n');
    std::fs::write(&target, appended_source).unwrap();
    run_child(&cache, &sessions, &appended_out);
    let appended = std::fs::read_to_string(&appended_out).unwrap();
    assert_ne!(appended, cold);
    assert!(appended.contains("input_tokens: 333"), "{appended}");
    assert!(appended.contains("invalid timestamp"), "{appended}");

    run_child(&cache, &sessions, &rewarmed_out);
    assert_eq!(std::fs::read_to_string(&rewarmed_out).unwrap(), appended);

    let modified_source = std::fs::read_to_string(&target)
        .unwrap()
        .replace(r#""input":222"#, r#""input":223"#);
    std::fs::write(&target, modified_source).unwrap();
    set_modified(&target, instant("2026-01-03T00:00:00Z"));
    run_child(&cache, &sessions, &modified_out);
    let modified = std::fs::read_to_string(&modified_out).unwrap();
    assert!(modified.contains("input_tokens: 334"), "{modified}");
}

#[test]
fn named_store_variants_keep_store_root_and_store_name_semantics() {
    ccusage_test_support::install_pricing_snapshots();
    ccusage_core::usage_cache::enable();
    let fixture = Fixture::new();
    fixture.write_file(
        "sessions/project-a/agent_session-a.jsonl",
        usage_line("2026-01-02T14:00:00.000Z", 111, 0.05),
    );
    let cache = fixture.create_dir_all("cache");
    Environment::with_vars([
        ("XDG_CACHE_HOME", Some(cache.into())),
        ("LOG_LEVEL", Some("0".into())),
    ])
    .run(|| {
        let shared = shared();
        let broad_root = fixture.path("sessions");
        let narrow_root = fixture.path("sessions/project-a");
        let load = |name, paths| {
            let source = NamedStore::new(name, paths);
            ccusage_adapter_common::testing::entries(
                &source,
                &shared,
                SourceOptions::default(),
                None,
            )
            .unwrap()
        };

        for _ in 0..2 {
            let broad = load("omp", vec![broad_root.clone()]);
            assert_eq!(broad[0].project.as_ref(), "project-a");
            assert_eq!(broad[0].model.as_deref(), Some("[omp] gpt-5"));

            let narrow = load("omp", vec![narrow_root.clone()]);
            assert_eq!(narrow[0].project.as_ref(), "unknown");
            assert_eq!(narrow[0].model.as_deref(), Some("[omp] gpt-5"));

            let default_name = load("pi", vec![broad_root.clone()]);
            assert_eq!(default_name[0].project.as_ref(), "project-a");
            assert_eq!(default_name[0].model.as_deref(), Some("[pi] gpt-5"));
        }
    });
}

#[test]
fn cached_usage_is_priced_again_from_the_current_catalog() {
    ccusage_test_support::install_pricing_snapshots();
    ccusage_core::usage_cache::enable();
    let fixture = Fixture::new();
    fixture.write_file(
        "sessions/project-a/agent_session-a.jsonl",
        r#"{"type":"message","timestamp":"2026-01-02T14:00:00.000Z","message":{"role":"assistant","model":"cache-price-model","usage":{"input":1000,"output":0}}}"#,
    );
    let cache = fixture.create_dir_all("cache");
    Environment::with_vars([
        ("XDG_CACHE_HOME", Some(cache.into())),
        ("LOG_LEVEL", Some("0".into())),
    ])
    .run(|| {
        let pricing = |input_rate: f64| {
            let mut pricing = ccusage_core::PricingMap::default();
            pricing.load_json(&format!(
                r#"{{"[pi] cache-price-model":{{"input_cost_per_token":{input_rate},"output_cost_per_token":0}}}}"#
            ));
            pricing
        };
        let first_pricing = pricing(0.001);
        let second_pricing = pricing(0.002);
        let shared = SharedArgs {
            mode: CostMode::Calculate,
            offline: true,
            single_thread: true,
            timezone: Some(ccusage_core::cli::ReportTimezone::UTC),
            ..Default::default()
        };
        let load = |pricing| {
            ccusage_adapter_common::testing::entries(
                &SOURCE,
                &shared,
                SourceOptions {
                    pi_path: fixture.path("sessions").to_str(),
                    ..Default::default()
                },
                Some(pricing),
            )
            .unwrap()
        };

        let first = load(&first_pricing);
        let second = load(&second_pricing);

        assert!((first[0].cost - 1.0).abs() < 1e-12, "{}", first[0].cost);
        assert!((second[0].cost - 2.0).abs() < 1e-12, "{}", second[0].cost);
    });
}

#[test]
fn cached_usage_is_redated_in_each_report_timezone() {
    ccusage_test_support::install_pricing_snapshots();
    ccusage_core::usage_cache::enable();
    let fixture = Fixture::new();
    fixture.write_file(
        "sessions/project-a/agent_session-a.jsonl",
        usage_line("2026-01-02T23:30:00.000Z", 111, 0.05),
    );
    let cache = fixture.create_dir_all("cache");
    Environment::with_vars([
        ("XDG_CACHE_HOME", Some(cache.into())),
        ("LOG_LEVEL", Some("0".into())),
    ])
    .run(|| {
        let load = |timezone: &str| {
            let shared = SharedArgs {
                mode: CostMode::Display,
                offline: true,
                single_thread: true,
                timezone: Some(timezone.parse().unwrap()),
                ..Default::default()
            };
            ccusage_adapter_common::testing::entries(
                &SOURCE,
                &shared,
                SourceOptions {
                    pi_path: fixture.path("sessions").to_str(),
                    ..Default::default()
                },
                None,
            )
            .unwrap()
        };

        assert_eq!(load("UTC")[0].date.to_string(), "2026-01-02");
        assert_eq!(load("Asia/Tokyo")[0].date.to_string(), "2026-01-03");
    });
}
