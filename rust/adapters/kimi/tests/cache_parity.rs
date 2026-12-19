#![cfg(test)]

use std::{path::Path, process::Command};

use ccusage_adapter_common::{source::SourceOptions, testing::load_entries};
use ccusage_adapter_kimi::SOURCE;
use ccusage_core::{
    PricingMap,
    cli::{CostMode, SharedArgs, environment::Environment},
};
use ccusage_test_support::{Fixture, instant, set_modified};
use serde_json::{Value, json};

const CHILD_OUT: &str = "KIMI_CACHE_CHILD_OUT";
const CACHE_FILE: &str = "ccusage/usage-rust/kimi-file-usage-v1.json";
const BAD_USAGE: &str = r#"{"timestamp":"bad","message":{"type":"StatusUpdate","payload":{"token_usage":{"input_other":1,"output":1},"message_id":"bad"}}}"#;

fn legacy_usage(timestamp: f64, id: &str, input: u64, output: u64) -> String {
    format!(
        r#"{{"timestamp":{timestamp},"message":{{"type":"StatusUpdate","payload":{{"token_usage":{{"input_other":{input},"output":{output},"input_cache_read":3,"input_cache_creation":4}},"message_id":"{id}"}}}}}}"#
    )
}

fn shared() -> SharedArgs {
    SharedArgs {
        mode: if Environment::current()
            .var_os("KIMI_CACHE_PRICE_INPUT")
            .is_some()
        {
            CostMode::Calculate
        } else {
            CostMode::Display
        },
        since: Environment::current()
            .var("KIMI_CACHE_SINCE")
            .ok()
            .map(|since| since.parse().unwrap()),
        clock: ccusage_core::cli::ReportClock::Fixed("2099-01-06T00:00:00Z".parse().unwrap()),
        offline: true,
        single_thread: true,
        debug: true,
        timezone: Some(ccusage_core::cli::ReportTimezone::UTC),
        ..Default::default()
    }
}

fn load(shared: &SharedArgs) -> String {
    let mut pricing_map = PricingMap::default();
    let pricing = Environment::current().var("KIMI_CACHE_PRICE_INPUT").ok().map(|rate| {
        pricing_map.load_json(&format!(
            r#"{{"configured-model":{{"input_cost_per_token":{rate},"output_cost_per_token":2,"cache_creation_input_token_cost":0,"cache_read_input_token_cost":0}}}}"#
        ));
        &pricing_map
    });
    let (entries, diagnostics) =
        load_entries(&SOURCE, shared, SourceOptions::default(), pricing).unwrap();
    let input: u64 = entries.iter().map(|entry| entry.usage.input_tokens).sum();
    let output: u64 = entries.iter().map(|entry| entry.usage.output_tokens).sum();
    let cost: f64 = entries.iter().map(|entry| entry.cost).sum();
    format!(
        "input={input} output={output} cost={cost}\n{entries:#?}\n{:?}",
        diagnostics.warnings(shared)
    )
}

fn fixture_with_wire(fixture: &Fixture) -> std::path::PathBuf {
    fixture.write_file("home/config.json", r#"{"model":"configured-model"}"#);
    fixture.write_file(
        "home/workspaces.json",
        r#"{"workspaces":{"ws":{"root":"/work/one"}}}"#,
    );
    fixture.write_file(
        "home/sessions/ws/session-modern/wire.jsonl",
        r#"{"type":"usage.record","model":"kimi-code/test-model","usage":{"inputOther":7,"output":2},"usageScope":"turn","time":1770983428000}"#,
    );
    fixture.write_file(
        "home/sessions/ws/session-a/wire.jsonl",
        format!(
            "{}\n{BAD_USAGE}\n",
            legacy_usage(1770983427.123, "one", 100, 10)
        ),
    )
}

fn run_child(fixture: &Fixture, cache: &Path, out: &Path, model_env: Option<&str>) {
    run_child_full(fixture, cache, out, model_env, None, None);
}

fn run_child_priced(
    fixture: &Fixture,
    cache: &Path,
    out: &Path,
    model_env: Option<&str>,
    input_rate: Option<&str>,
) {
    run_child_full(fixture, cache, out, model_env, input_rate, None);
}

fn run_child_since(fixture: &Fixture, cache: &Path, out: &Path, since: &str) {
    run_child_full(fixture, cache, out, None, None, Some(since));
}

fn run_child_full(
    fixture: &Fixture,
    cache: &Path,
    out: &Path,
    model_env: Option<&str>,
    input_rate: Option<&str>,
    since: Option<&str>,
) {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args(["cache_child_stage", "--exact", "--nocapture"])
        .env("KIMI_DATA_DIR", fixture.path("home"))
        .env("XDG_CACHE_HOME", cache)
        .env(CHILD_OUT, out)
        .env("LOG_LEVEL", "0")
        .env_remove("KIMI_MODEL_NAME")
        .env_remove("KIMI_CACHE_PRICE_INPUT")
        .env_remove("KIMI_CACHE_SINCE");
    if let Some(model) = model_env {
        command.env("KIMI_MODEL_NAME", model);
    }
    if let Some(rate) = input_rate {
        command.env("KIMI_CACHE_PRICE_INPUT", rate);
    }
    if let Some(since) = since {
        command.env("KIMI_CACHE_SINCE", since);
    }
    let status = command.status().unwrap();
    assert!(status.success());
}

fn cache_file(cache: &Path) -> std::path::PathBuf {
    cache.join(CACHE_FILE)
}

fn cached_file_count(cache: &Path) -> usize {
    let raw = std::fs::read(cache_file(cache)).unwrap();
    let cache_json: Value = serde_json::from_slice(&raw).unwrap();
    cache_json["files"].as_object().unwrap().len()
}

fn mutate_cached_input(cache: &Path, from: u64, to: u64) -> Vec<u8> {
    let path = cache_file(cache);
    let original = std::fs::read(&path).unwrap();
    let mut cache_json: Value = serde_json::from_slice(&original).unwrap();
    let mut mutated = false;
    for entry in cache_json["files"]
        .as_object_mut()
        .expect("cache files object")
        .values_mut()
    {
        for record in entry["read"]["u"]
            .as_array_mut()
            .expect("cached usage records")
        {
            if record["u"][0] == json!(from) {
                record["u"][0] = json!(to);
                mutated = true;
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
    ccusage_core::usage_cache::enable();
    std::fs::write(out, load(&shared())).unwrap();
}

#[test]
fn persistent_cache_is_read_and_append_invalidation_preserves_output_and_diagnostics() {
    let fixture = Fixture::new();
    let wire = fixture_with_wire(&fixture);
    let cache = fixture.create_dir_all("cache");
    let cold_out = fixture.path("cold.out");
    let parity_out = fixture.path("parity.out");
    let warm_out = fixture.path("warm.out");
    let restored_out = fixture.path("restored.out");
    let appended_out = fixture.path("appended.out");
    let rewarmed_out = fixture.path("rewarmed.out");

    run_child(&fixture, &cache, &cold_out, None);
    assert!(cache_file(&cache).is_file());
    let cold = std::fs::read_to_string(&cold_out).unwrap();
    assert!(cold.contains("input=107 output=12"), "{cold}");
    assert!(cold.contains("input_tokens: 100"), "{cold}");
    assert!(cold.contains("configured-model"), "{cold}");
    assert!(cold.contains("test-model"), "{cold}");
    assert!(cold.contains("/work/one"), "{cold}");
    assert!(cold.contains("invalid timestamp"), "{cold}");

    run_child(&fixture, &cache, &parity_out, None);
    assert_eq!(std::fs::read_to_string(&parity_out).unwrap(), cold);

    let original_cache = mutate_cached_input(&cache, 100, 999);
    run_child(&fixture, &cache, &warm_out, None);
    let warm = std::fs::read_to_string(&warm_out).unwrap();
    assert!(warm.contains("input=1006 output=12"), "{warm}");
    assert!(warm.contains("invalid timestamp"), "{warm}");

    std::fs::write(cache_file(&cache), original_cache).unwrap();
    run_child(&fixture, &cache, &restored_out, None);
    assert_eq!(std::fs::read_to_string(&restored_out).unwrap(), cold);

    use std::io::Write as _;
    let mut appended_wire = std::fs::OpenOptions::new()
        .append(true)
        .open(&wire)
        .unwrap();
    writeln!(
        appended_wire,
        "{}",
        legacy_usage(1770983487.123, "two", 200, 20)
    )
    .unwrap();
    drop(appended_wire);
    run_child(&fixture, &cache, &appended_out, None);
    let appended = std::fs::read_to_string(&appended_out).unwrap();
    assert_ne!(appended, cold);
    assert!(appended.contains("input=307 output=32"), "{appended}");
    assert!(appended.contains("invalid timestamp"), "{appended}");

    run_child(&fixture, &cache, &rewarmed_out, None);
    assert_eq!(std::fs::read_to_string(&rewarmed_out).unwrap(), appended);
}

#[test]
fn cache_hits_resolve_config_workspace_and_environment_model_freshly() {
    let fixture = Fixture::new();
    fixture_with_wire(&fixture);
    let cache = fixture.create_dir_all("cache");
    let cold_out = fixture.path("external-cold.out");
    let changed_out = fixture.path("external-changed.out");
    let env_out = fixture.path("external-env.out");

    run_child(&fixture, &cache, &cold_out, None);
    mutate_cached_input(&cache, 100, 999);
    fixture.write_file("home/config.json", r#"{"model":"changed-model"}"#);
    fixture.write_file(
        "home/workspaces.json",
        r#"{"workspaces":{"ws":{"root":"/work/two"}}}"#,
    );

    run_child(&fixture, &cache, &changed_out, None);
    let changed = std::fs::read_to_string(&changed_out).unwrap();
    assert!(changed.contains("input=1006 output=12"), "{changed}");
    assert!(changed.contains("changed-model"), "{changed}");
    assert!(changed.contains("/work/two"), "{changed}");
    assert!(!changed.contains("configured-model"), "{changed}");
    assert!(!changed.contains("/work/one"), "{changed}");

    run_child(&fixture, &cache, &env_out, Some("env-model"));
    let env = std::fs::read_to_string(&env_out).unwrap();
    assert!(env.contains("input=1006 output=12"), "{env}");
    assert!(env.contains("env-model"), "{env}");
    assert!(env.contains("/work/two"), "{env}");
}

#[test]
fn cache_hits_reprice_canonical_usage_with_current_rates() {
    let fixture = Fixture::new();
    fixture_with_wire(&fixture);
    let cache = fixture.create_dir_all("cache");
    let cold_out = fixture.path("pricing-cold.out");
    let warm_out = fixture.path("pricing-warm.out");

    run_child_priced(&fixture, &cache, &cold_out, None, Some("1"));
    let cold = std::fs::read_to_string(&cold_out).unwrap();
    assert!(cold.contains("input=107 output=12 cost=120"), "{cold}");

    run_child_priced(&fixture, &cache, &warm_out, None, Some("2"));
    let warm = std::fs::read_to_string(&warm_out).unwrap();
    assert!(warm.contains("input=107 output=12 cost=220"), "{warm}");
}

#[test]
fn filtered_reports_retain_cached_files_and_deleted_files_are_pruned() {
    let fixture = Fixture::new();
    fixture.write_file("home/config.json", r#"{"model":"configured-model"}"#);
    let stale = fixture.write_file(
        "home/sessions/ws/stale/wire.jsonl",
        format!("{}\n", legacy_usage(1770983427.123, "stale", 11, 1)),
    );
    let live = fixture.write_file(
        "home/sessions/ws/live/wire.jsonl",
        format!("{}\n", legacy_usage(1770983427.123, "live", 22, 2)),
    );
    let cache = fixture.create_dir_all("cache");
    let cold_out = fixture.path("retention-cold.out");
    let filtered_out = fixture.path("retention-filtered.out");
    let pruned_out = fixture.path("retention-pruned.out");

    run_child(&fixture, &cache, &cold_out, None);
    assert_eq!(cached_file_count(&cache), 2);

    use std::io::Write as _;
    let mut appended_live = std::fs::OpenOptions::new()
        .append(true)
        .open(&live)
        .unwrap();
    writeln!(
        appended_live,
        "{}",
        legacy_usage(1770983487.123, "live-more", 23, 3)
    )
    .unwrap();
    drop(appended_live);
    set_modified(&stale, instant("2099-01-01T00:00:00Z"));
    set_modified(&live, instant("2099-01-05T00:00:00Z"));

    run_child_since(&fixture, &cache, &filtered_out, "20990104");
    let filtered = std::fs::read_to_string(&filtered_out).unwrap();
    assert!(filtered.contains("input=45 output=5"), "{filtered}");
    assert_eq!(cached_file_count(&cache), 2);

    std::fs::remove_file(&stale).unwrap();
    run_child_since(&fixture, &cache, &pruned_out, "20990104");
    assert_eq!(cached_file_count(&cache), 1);
}
