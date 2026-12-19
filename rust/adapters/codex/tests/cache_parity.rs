#![cfg(test)]

use ccusage_adapter_codex::SOURCE;
use ccusage_adapter_common::source::{
    LoadKind, LoadRequest, ProgressOwner, SourceOptions, UsageSource,
};
use ccusage_core::cli::{CostMode, SharedArgs};
use ccusage_test_support::{Environment, Fixture};

fn usage(timestamp: &str, input: u64, output: u64) -> String {
    format!(
        r#"{{"timestamp":"{timestamp}","type":"event_msg","payload":{{"type":"token_count","info":{{"model":"gpt-5","last_token_usage":{{"input_tokens":{input},"output_tokens":{output},"total_tokens":{}}}}}}}}}"#,
        input + output
    )
}

fn load_debug(shared: &SharedArgs) -> String {
    let loaded = SOURCE
        .load_rows(&LoadRequest {
            kind: LoadKind::Day,
            shared,
            options: SourceOptions::default(),
            pricing: None,
            progress: ProgressOwner::Caller,
        })
        .unwrap();
    format!("{:?}", loaded.rows)
}

#[test]
fn unchanged_report_uses_persistent_cache_and_appends_preserve_output_parity() {
    ccusage_test_support::install_pricing_snapshots();
    ccusage_core::usage_cache::enable();
    let fixture = Fixture::new();
    let rollout = fixture.write_file(
        "home/sessions/2026/01/02/rollout.jsonl",
        format!("{}\n", usage("2026-01-02T00:00:00Z", 100, 10)),
    );
    let cache = fixture.create_dir_all("cache");
    Environment::with_vars([
        ("CODEX_HOME", Some(fixture.path("home").into())),
        ("XDG_CACHE_HOME", Some(cache.clone().into())),
        ("LOG_LEVEL", Some("0".into())),
    ])
    .run(|| {
        let shared = SharedArgs {
            mode: CostMode::Calculate,
            offline: true,
            timezone: Some(ccusage_core::cli::ReportTimezone::UTC),
            ..Default::default()
        };
        let first = load_debug(&shared);
        let second = load_debug(&shared);
        assert_eq!(second, first);

        let cache_files = ccusage_test_support::read_fixture_dir(&cache.join("ccusage/usage-rust"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect::<Vec<_>>();
        assert!(
            cache_files
                .iter()
                .any(|name| name.starts_with("codex-Daily-")),
            "missing grouped report cache in {cache_files:?}"
        );
        assert!(
            cache_files
                .iter()
                .any(|name| name == "codex-file-events-personal-v2.json"),
            "missing rollout cache in {cache_files:?}"
        );

        let artifact = cache_files
            .iter()
            .find(|name| name.starts_with("codex-Daily-"))
            .map(|name| cache.join("ccusage/usage-rust").join(name))
            .unwrap();
        let original_artifact = std::fs::read_to_string(&artifact).unwrap();
        let mut edited: serde_json::Value = serde_json::from_str(&original_artifact).unwrap();
        let group = edited["value"]["groups"]
            .as_object_mut()
            .unwrap()
            .values_mut()
            .next()
            .unwrap();
        group["input_tokens"] = serde_json::json!(999);
        std::fs::write(&artifact, serde_json::to_vec(&edited).unwrap()).unwrap();
        assert!(
            load_debug(&shared).contains("input_tokens: 999"),
            "grouped report cache was not used"
        );
        std::fs::write(&artifact, original_artifact).unwrap();
        assert_eq!(load_debug(&shared), first);

        let mut contents = std::fs::read_to_string(&rollout).unwrap();
        contents.push_str(&usage("2026-01-02T00:10:00Z", 200, 20));
        std::fs::write(&rollout, contents).unwrap();
        let appended = load_debug(&shared);
        assert_ne!(appended, first);
        assert!(appended.contains("total_tokens: 330"), "{appended}");
        assert!(appended.contains("input_tokens: 300"), "{appended}");
        assert!(appended.contains("output_tokens: 30"), "{appended}");
        assert_eq!(appended, load_debug(&shared));
    });
}
