use std::{
    path::Path,
    process::{Command, Output},
};

use ccusage_test_support::Fixture;
use serde_json::{Value, json};

#[test]
fn project_shortcuts_match_explicit_reports_and_filter_real_source_records() {
    let fixture = project_fixture();
    let project = fixture.path("project with spaces");
    let expected = report(&fixture, &project, &["monthly", "--project", ".", "--json"]);
    assert_eq!(expected["totals"]["totalTokens"], 40);

    for args in [
        vec![".", "--json"],
        vec!["--project", ".", "--json"],
        vec!["-p", ".", "--json"],
        vec![project.to_str().unwrap(), "--json"],
    ] {
        assert_eq!(report(&fixture, &project, &args), expected);
    }
    assert_eq!(
        report(&fixture, fixture.root(), &["project with spaces", "--json"]),
        expected
    );
    let unfiltered = report(&fixture, &project, &["--json"]);
    assert_eq!(unfiltered["totals"]["totalTokens"], 1344);
}

#[test]
fn project_shortcuts_preserve_tables_and_multiple_report_sections() {
    let fixture = project_fixture();
    let project = fixture.path("project with spaces");
    assert_eq!(
        text_output(&fixture, &project, &["."]),
        text_output(&fixture, &project, &["monthly", "--project", "."])
    );
    assert_eq!(
        report(
            &fixture,
            &project,
            &[".", "--sections", "daily,session", "--by-agent", "--json"]
        ),
        report(
            &fixture,
            &project,
            &[
                "monthly",
                "--project",
                ".",
                "--sections",
                "daily,session",
                "--by-agent",
                "--json"
            ]
        )
    );
}

#[test]
fn project_shortcuts_preserve_config_defaults_and_validation() {
    let fixture = project_fixture();
    let project = fixture.path("project with spaces");
    let config = fixture.write_file(
        "config.json",
        r#"{
        "commands": { "daily": { "json": true, "until": "2026-09-18" } }
    }"#,
    );
    for prefix in [vec!["."], vec!["--project", "."]] {
        let mut args = prefix;
        args.extend(["--config", config.to_str().unwrap()]);
        let actual = report(&fixture, &project, &args);
        assert_eq!(actual["totals"]["totalTokens"], 0);
    }
    let _ = fixture.write_file("config.json", r#"{ "pi": { "stores": "invalid" } }"#);
    for prefix in [vec!["."], vec!["--project", "."]] {
        let mut args = prefix;
        args.extend(["--config", config.to_str().unwrap()]);
        let output = run(&fixture, &project, &args);
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains("pi.stores must be an array"));
    }
}

#[test]
fn command_names_and_legacy_aliases_take_priority_over_directories() {
    let fixture = project_fixture();
    for name in ["daily", "codex"] {
        let _ = fixture.create_dir_all(name);
    }
    #[cfg(unix)]
    for name in ["codex:daily", "codex:bogus"] {
        let _ = fixture.create_dir_all(name);
    }
    assert!(
        report(&fixture, fixture.root(), &["daily", "--json"])
            .get("daily")
            .is_some()
    );
    for args in [
        vec!["codex", "daily", "--json"],
        vec!["codex:daily", "--json"],
    ] {
        assert_eq!(
            report(&fixture, fixture.root(), &args)["totals"]["totalTokens"],
            338
        );
    }
    for directory in ["./daily", "./codex"] {
        assert_eq!(
            report(&fixture, fixture.root(), &[directory, "--json"])["totals"]["totalTokens"],
            0
        );
    }
    #[cfg(unix)]
    for directory in ["./codex:daily", "./codex:bogus"] {
        assert_eq!(
            report(&fixture, fixture.root(), &[directory, "--json"])["totals"]["totalTokens"],
            0
        );
    }
    assert_eq!(
        run(&fixture, fixture.root(), &["codex:bogus"])
            .status
            .code(),
        Some(2)
    );
}

#[test]
#[cfg(unix)]
fn project_directory_symlinks_resolve_to_the_recorded_directory() {
    let fixture = project_fixture();
    let project = fixture.path("project with spaces");
    std::os::unix::fs::symlink(&project, fixture.path("linked-project")).unwrap();
    assert_eq!(
        report(&fixture, fixture.root(), &["./linked-project", "--json"]),
        report(&fixture, &project, &["--project", ".", "--json"])
    );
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
