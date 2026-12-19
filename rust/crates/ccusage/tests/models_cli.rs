#![cfg(test)]

use std::{
    path::Path,
    process::{Command, Output},
};

use ccusage_test_support::Fixture;
use serde_json::{Value, json};

#[test]
fn models_json_merges_exact_labels_and_reports_totals() {
    let fixture = project_fixture();
    let output = report(&fixture, fixture.root(), &["models", "--json"]);

    assert_eq!(output["totals"]["totalTokens"], 1344);
    assert_eq!(output["totals"]["inputTokens"], 1334);
    assert_eq!(output["totals"]["outputTokens"], 10);
    let models = output["models"].as_array().unwrap();
    assert_eq!(models.len(), 2);
    let claude = models
        .iter()
        .find(|model| model["modelName"] == "claude-sonnet-4-20250514")
        .unwrap();
    assert_eq!(claude["inputTokens"], 1004);
    assert_eq!(claude["outputTokens"], 2);
    assert_eq!(claude["totalTokens"], 1006);
    let gpt = models
        .iter()
        .find(|model| model["modelName"] == "gpt-5")
        .unwrap();
    assert_eq!(gpt["inputTokens"], 330);
    assert_eq!(gpt["outputTokens"], 8);
    assert_eq!(gpt["totalTokens"], 338);
    assert!(output["totals"]["totalCost"].as_f64().unwrap() > 0.0);
}

#[test]
fn models_positional_directory_matches_explicit_directory_filter() {
    let fixture = project_fixture();
    let project = fixture.path("project with spaces");
    let positional = report(&fixture, &project, &["models", ".", "--json"]);
    let explicit = report(
        &fixture,
        &project,
        &["models", "--directory", ".", "--json"],
    );

    assert_eq!(positional, explicit);
    assert_eq!(positional["totals"]["totalTokens"], 40);
    let gpt = positional["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|model| model["modelName"] == "gpt-5")
        .unwrap();
    assert_eq!(gpt["inputTokens"], 30);
    assert_eq!(gpt["totalTokens"], 34);
    let claude = positional["models"]
        .as_array()
        .unwrap()
        .iter()
        .find(|model| model["modelName"] == "claude-sonnet-4-20250514")
        .unwrap();
    assert_eq!(claude["inputTokens"], 5);
    assert_eq!(claude["totalTokens"], 6);
}

#[test]
fn models_table_and_no_cost_output_use_model_rows() {
    let fixture = project_fixture();
    let table = text_output(&fixture, fixture.root(), &["models"]);
    assert!(table.contains("claude-sonnet-4-20250514"), "{table}");
    assert!(table.contains("gpt-5"), "{table}");
    assert!(table.contains("Cost (USD)"), "{table}");

    let no_cost = text_output(&fixture, fixture.root(), &["models", "--no-cost"]);
    assert!(!no_cost.contains("Cost (USD)"), "{no_cost}");
    assert!(no_cost.contains("Total Tokens"), "{no_cost}");
}

fn project_fixture() -> Fixture {
    let fixture = Fixture::new();
    let project = std::fs::canonicalize(fixture.create_dir_all("project with spaces")).unwrap();
    let nested =
        std::fs::canonicalize(fixture.create_dir_all("project with spaces/nested")).unwrap();
    let sibling =
        std::fs::canonicalize(fixture.create_dir_all("project with spaces-other")).unwrap();
    for (id, cwd, input) in [
        ("project", Some(project.as_path()), 10),
        ("nested", Some(nested.as_path()), 20),
        ("sibling", Some(sibling.as_path()), 100),
        ("unknown", None, 200),
    ] {
        let meta = json!({ "type": "session_meta", "payload": { "id": id, "cwd": cwd } });
        let usage = json!({
            "timestamp": "2026-09-19T12:00:00.000Z", "type": "event_msg",
            "payload": { "type": "token_count", "info": {
                "model": "gpt-5", "last_token_usage": {
                    "input_tokens": input, "cached_input_tokens": 0,
                    "output_tokens": 2, "reasoning_output_tokens": 0, "total_tokens": input + 2
                }
            } }
        });
        let _ = fixture.write_file(
            format!("codex/sessions/2026/09/19/rollout-{id}.jsonl"),
            format!("{meta}\n{usage}\n"),
        );
    }
    for (id, cwd, input) in [("project", &project, 5), ("sibling", &sibling, 999)] {
        let slug: String = cwd
            .to_str()
            .unwrap()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        let usage = json!({
            "timestamp": "2026-09-19T12:00:00.000Z", "sessionId": id, "requestId": id,
            "cwd": cwd, "message": { "id": id, "model": "claude-sonnet-4-20250514",
                "usage": { "input_tokens": input, "output_tokens": 1 }
            }
        });
        let _ = fixture.write_file(
            format!("claude/projects/{slug}/{id}.jsonl"),
            format!("{usage}\n"),
        );
    }
    fixture
}

fn run(fixture: &Fixture, cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ccusage"))
        .env_clear()
        .env(
            "PATH",
            ccusage_test_support::Environment::current()
                .var_os("PATH")
                .unwrap_or_default(),
        )
        .env("HOME", fixture.path("empty-home"))
        .env("USERPROFILE", fixture.path("empty-userprofile"))
        .env("XDG_CONFIG_HOME", fixture.path("empty-config"))
        .env("CODEX_HOME", fixture.path("codex"))
        .env("CLAUDE_CONFIG_DIR", fixture.path("claude"))
        .env("LOG_LEVEL", "0")
        .env("COLUMNS", "240")
        .current_dir(cwd)
        .args(args)
        .args(["--offline", "--no-color", "--timezone", "UTC"])
        .output()
        .expect("ccusage should run")
}

fn text_output(fixture: &Fixture, cwd: &Path, args: &[&str]) -> String {
    let output = run(fixture, cwd, args);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn report(fixture: &Fixture, cwd: &Path, args: &[&str]) -> Value {
    serde_json::from_str(&text_output(fixture, cwd, args)).unwrap()
}
