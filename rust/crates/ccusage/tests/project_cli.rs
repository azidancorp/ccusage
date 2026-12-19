#![cfg(test)]

use std::{
    path::Path,
    process::{Command, Output},
};

use ccusage_test_support::Fixture;
use serde_json::{Value, json};

#[test]
fn projects_table_folds_insignificant_rows_and_all_expands_them() {
    let fixture = project_fixture();
    write_dominant_claude(&fixture, "2026-09-19");
    let table = text_output(
        &fixture,
        fixture.root(),
        &["projects", "--until", "20260930"],
    );
    assert!(table.contains("Other projects (2)"), "{table}");
    assert!(table.contains("Unknown project"));
    let expanded = text_output(
        &fixture,
        fixture.root(),
        &["projects", "--all", "--until", "20260930"],
    );
    assert!(!expanded.contains("Other projects"));
    assert!(expanded.contains("/nested"));
    let totals = |text: &str| {
        text.lines()
            .find(|line| line.contains("│ Total "))
            .unwrap()
            .split('│')
            .map(|cell| cell.trim().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(totals(&table), totals(&expanded));
    let complete = report(
        &fixture,
        fixture.root(),
        &["projects", "--json", "--until", "20260930"],
    );
    assert_eq!(complete["projects"].as_array().unwrap().len(), 4);
    assert_eq!(
        complete,
        report(
            &fixture,
            fixture.root(),
            &["projects", "--all", "--json", "--until", "20260930"]
        )
    );
}

#[test]
fn projects_table_keeps_small_recent_projects() {
    let fixture = project_fixture();
    write_dominant_claude(&fixture, "2026-01-01");
    let table = text_output(
        &fixture,
        fixture.root(),
        &["projects", "--until", "20260930"],
    );
    assert!(!table.contains("Other projects"), "{table}");
    assert!(table.contains("/nested"));
}

#[test]
fn projects_table_pins_the_current_directory() {
    let fixture = project_fixture();
    write_dominant_claude(&fixture, "2026-09-19");
    let table = text_output(
        &fixture,
        &fixture.path("project with spaces/nested"),
        &["projects", "--until", "20260930"],
    );
    assert!(table.contains("Other projects (1)"), "{table}");
    assert!(table.contains("/nested"));
}

#[test]
fn projects_json_labels_reconstructed_codex_usage_without_a_project() {
    let fixture = project_fixture();
    let meta = json!({"type":"session_meta","payload":{"id":"restored","source":"ccusage_reconstruction"}});
    let usage = json!({"type":"event_msg","timestamp":"2026-09-19T00:00:00Z","payload":{"type":"token_count","info":{"model":"gpt-5","last_token_usage":{"input_tokens":10,"output_tokens":1,"total_tokens":11}}}});
    let _ = fixture.write_file(
        "codex/archived_sessions/restored.jsonl",
        format!("{meta}\n{usage}\n"),
    );
    let output = report(&fixture, fixture.root(), &["projects", "--json"]);
    let restored = output["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["project"] == "Restored usage (project unavailable)")
        .unwrap();
    assert_eq!(restored["totalTokens"], 11);
    assert_eq!(restored["projectPath"], Value::Null);
    assert_eq!(output["totals"]["totalTokens"], 1355);
}

fn write_dominant_claude(fixture: &Fixture, date: &str) {
    let root = fixture.path("project with spaces");
    let slug: String = root
        .to_str()
        .unwrap()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let dominant = json!({"timestamp":format!("{date}T12:00:00Z"),"cwd":root,"sessionId":"dominant","requestId":"dominant",
        "message":{"id":"dominant","model":"claude-sonnet-4-20250514","usage":{"input_tokens":1000000000,"output_tokens":1}}});
    let _ = fixture.write_file(
        format!("claude/projects/{slug}/dominant.jsonl"),
        dominant.to_string(),
    );
}

#[test]
fn projects_report_restores_deleted_children_with_recorded_claude_context() {
    let fixture = project_fixture();
    let root = std::fs::canonicalize(fixture.path("project with spaces")).unwrap();
    assert!(
        Command::new("git")
            .args(["init", "--quiet"])
            .arg(&root)
            .status()
            .unwrap()
            .success()
    );
    let missing = root.join("app/old-assets");
    let slug: String = root
        .to_str()
        .unwrap()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let usage = json!({"timestamp":"2026-09-20T12:00:00Z", "cwd":missing,"sessionId":"missing-child","requestId":"missing-child","costUSD":1,
        "message":{"id":"missing-child","model":"claude-sonnet-4-20250514","usage":{"input_tokens":10,"output_tokens":1}}});
    let _ = fixture.write_file(
        format!("claude/projects/{slug}/missing-child.jsonl"),
        usage.to_string(),
    );
    let grouped = report(&fixture, fixture.root(), &["projects", "--json"]);
    assert_eq!(grouped["projects"].as_array().unwrap().len(), 3);
    assert_eq!(grouped["totals"]["totalTokens"], 1355);
    let root_row = grouped["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| {
            Path::new(row["project"].as_str().unwrap())
                .canonicalize()
                .ok()
                .as_ref()
                == Some(&root)
        })
        .unwrap();
    assert_eq!(root_row["totalTokens"], 51);
    let raw = report(
        &fixture,
        fixture.root(),
        &["projects", "--by-directory", "--json"],
    );
    assert_eq!(raw["projects"].as_array().unwrap().len(), 5);
    assert_eq!(
        raw["totals"]["totalTokens"],
        grouped["totals"]["totalTokens"]
    );
    let scoped = report(
        &fixture,
        fixture.root(),
        &[
            "projects",
            "--directory",
            missing.to_str().unwrap(),
            "--since",
            "20260920",
            "--json",
        ],
    );
    assert_eq!(scoped["totals"]["totalTokens"], 11);
    assert_eq!(
        Path::new(scoped["projects"][0]["project"].as_str().unwrap())
            .canonicalize()
            .unwrap(),
        root
    );
}

#[test]
fn projects_report_keeps_missing_children_across_nested_git_boundaries() {
    let fixture = project_fixture();
    let root = fixture.path("project with spaces");
    for path in [&root, &root.join("nested")] {
        assert!(
            Command::new("git")
                .args(["init", "--quiet"])
                .arg(path)
                .status()
                .unwrap()
                .success()
        );
    }
    assert_missing_claude_directory_preserved(&fixture, &root, &root.join("nested/old-assets"));
}

#[test]
fn projects_report_keeps_missing_original_projects_separate() {
    let fixture = project_fixture();
    let root = fixture.path("project with spaces");
    assert!(
        Command::new("git")
            .args(["init", "--quiet"])
            .arg(&root)
            .status()
            .unwrap()
            .success()
    );
    let missing = root.join("former-independent-project");
    assert_missing_claude_directory_preserved(&fixture, &missing, &missing);
}

#[test]
fn projects_report_keeps_ambiguous_claude_project_contexts_separate() {
    let fixture = project_fixture();
    let root = fixture.path("project with spaces");
    assert!(
        Command::new("git")
            .args(["init", "--quiet"])
            .arg(&root)
            .status()
            .unwrap()
            .success()
    );
    let collision = fixture.create_dir_all("project-with-spaces");
    write_claude_directory(&fixture, &root, "collision", &collision);
    assert_missing_claude_directory_preserved(&fixture, &root, &root.join("old-assets"));
}

#[test]
#[cfg(unix)]
fn projects_report_keeps_missing_directories_across_symlink_boundaries() {
    let fixture = project_fixture();
    let root = fixture.path("project with spaces");
    assert!(
        Command::new("git")
            .args(["init", "--quiet"])
            .arg(&root)
            .status()
            .unwrap()
            .success()
    );
    std::os::unix::fs::symlink(
        fixture.path("project with spaces-other"),
        root.join("outside"),
    )
    .unwrap();
    assert_missing_claude_directory_preserved(&fixture, &root, &root.join("outside/old-assets"));
}

fn write_claude_directory(fixture: &Fixture, source: &Path, id: &str, cwd: &Path) {
    let slug: String = source
        .to_str()
        .unwrap()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let usage = json!({"timestamp":"2026-09-20T12:00:00Z", "cwd":cwd, "sessionId":id,"requestId":id,
        "message":{"id":id,"model":"claude-sonnet-4-20250514","usage":{"input_tokens":10,"output_tokens":1}}});
    let _ = fixture.write_file(
        format!("claude/projects/{slug}/{id}.jsonl"),
        format!("{usage}\n"),
    );
}

fn assert_missing_claude_directory_preserved(fixture: &Fixture, source: &Path, missing: &Path) {
    write_claude_directory(fixture, source, "missing-child", missing);
    let output = report(fixture, fixture.root(), &["projects", "--json"]);
    let row = output["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["project"].as_str() == missing.to_str())
        .unwrap();
    assert_eq!(row["totalTokens"], 11);
}

#[test]
fn projects_report_groups_repository_subdirectories_by_default() {
    let fixture = project_fixture();
    let root = fixture.path("project with spaces");
    let git = Command::new("git")
        .args(["init", "--quiet"])
        .arg(&root)
        .output()
        .unwrap();
    assert!(
        git.status.success(),
        "{}",
        String::from_utf8_lossy(&git.stderr)
    );
    let output = report(&fixture, fixture.root(), &["projects", "--json"]);
    assert_eq!(output["projects"].as_array().unwrap().len(), 3);
    let canonical = std::fs::canonicalize(&root).unwrap();
    let project = output["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| {
            Path::new(row["project"].as_str().unwrap())
                .canonicalize()
                .ok()
                .as_ref()
                == Some(&canonical)
        })
        .unwrap();
    assert_eq!(project["totalTokens"], 40);
    assert_eq!(output["totals"]["totalTokens"], 1344);
    let directories = report(
        &fixture,
        fixture.root(),
        &["projects", "--by-directory", "--json"],
    );
    assert_eq!(directories["projects"].as_array().unwrap().len(), 4);
    assert_eq!(
        output["totals"]["totalTokens"],
        directories["totals"]["totalTokens"]
    );
    assert!(
        (output["totals"]["totalCost"].as_f64().unwrap()
            - directories["totals"]["totalCost"].as_f64().unwrap())
        .abs()
            < 1e-12
    );
    let nested = fixture.path("project with spaces/nested");
    let scoped = report(
        &fixture,
        fixture.root(),
        &[
            "projects",
            "--directory",
            nested.to_str().unwrap(),
            "--json",
        ],
    );
    assert_eq!(scoped["projects"].as_array().unwrap().len(), 1);
    assert_eq!(scoped["totals"]["totalTokens"], 22);
    assert_eq!(
        Path::new(scoped["projects"][0]["project"].as_str().unwrap())
            .canonicalize()
            .unwrap(),
        canonical
    );
}

#[test]
fn projects_report_preserves_nested_repositories_and_deleted_paths() {
    let fixture = project_fixture();
    let root = fixture.path("project with spaces");
    let nested = fixture.path("project with spaces/nested");
    for path in [&root, &nested] {
        assert!(
            Command::new("git")
                .args(["init", "--quiet"])
                .arg(path)
                .status()
                .unwrap()
                .success()
        );
    }
    let output = report(&fixture, fixture.root(), &["projects", "--json"]);
    assert_eq!(output["projects"].as_array().unwrap().len(), 4);
    assert_eq!(output["totals"]["totalTokens"], 1344);
    // Delete only this test fixture's empty repository. Its historical cwd must
    // remain distinct rather than being assigned to today's parent repository.
    std::fs::remove_dir_all(nested.join(".git")).unwrap();
    std::fs::remove_dir(&nested).unwrap();
    let output = report(&fixture, fixture.root(), &["projects", "--json"]);
    assert_eq!(output["projects"].as_array().unwrap().len(), 4);
    assert!(
        output["projects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["project"].as_str().unwrap().ends_with("/nested")
                || row["project"].as_str().unwrap().ends_with("\\nested"))
    );
    assert_eq!(output["totals"]["totalTokens"], 1344);
}

#[test]
fn projects_report_supports_git_files_and_leaves_non_git_directories_separate() {
    let fixture = project_fixture();
    let root = fixture.path("project with spaces");
    let git_directory = fixture.path("git-metadata");
    assert!(
        Command::new("git")
            .args(["init", "--quiet", "--separate-git-dir"])
            .arg(git_directory)
            .arg(&root)
            .status()
            .unwrap()
            .success()
    );
    assert!(root.join(".git").is_file());
    let output = report(&fixture, fixture.root(), &["projects", "--json"]);
    assert_eq!(output["projects"].as_array().unwrap().len(), 3);
    assert_eq!(output["totals"]["totalTokens"], 1344);
}

#[test]
fn projects_report_combines_agents_without_losing_unattributed_usage() {
    let fixture = project_fixture();
    let output = report(
        &fixture,
        fixture.root(),
        &["projects", "--json", "--by-agent"],
    );
    let rows = output["projects"].as_array().unwrap();
    assert_eq!(rows.len(), 4);
    assert_eq!(output["totals"]["totalTokens"], 1344);
    let path = std::fs::canonicalize(fixture.path("project with spaces")).unwrap();
    let project = rows
        .iter()
        .find(|row| row["project"] == path.to_str().unwrap())
        .unwrap();
    assert_eq!(project["totalTokens"], 18);
    assert_eq!(project["agents"], json!(["claude", "codex"]));
    assert_eq!(project["agentBreakdowns"].as_array().unwrap().len(), 2);
    let unknown = rows
        .iter()
        .find(|row| row["project"] == "Unknown project")
        .unwrap();
    assert_eq!(unknown["totalTokens"], 202);
    assert_eq!(unknown["projectPath"], Value::Null);
    let monthly = report(&fixture, fixture.root(), &["monthly", "--json"]);
    assert_eq!(
        output["totals"]["totalTokens"],
        monthly["totals"]["totalTokens"]
    );
    let difference = output["totals"]["totalCost"].as_f64().unwrap()
        - monthly["totals"]["totalCost"].as_f64().unwrap();
    assert!(difference.abs() < 1e-12);
    assert!(rows.windows(2).all(
        |pair| pair[0]["totalCost"].as_f64().unwrap() >= pair[1]["totalCost"].as_f64().unwrap()
    ));
}

#[test]
fn projects_report_filters_events_before_grouping_and_supports_ordering() {
    let fixture = project_fixture();
    let file = fixture.path("codex/sessions/2026/09/19/rollout-project.jsonl");
    let later = json!({"type":"event_msg", "timestamp":"2026-09-20T12:00:00Z", "payload":{
        "type":"token_count","info":{"model":"gpt-5", "last_token_usage":{
            "input_tokens":5,"cached_input_tokens":0,"output_tokens":1,"total_tokens":6
        }}
    }});
    let content = std::fs::read_to_string(&file).unwrap();
    std::fs::write(file, format!("{content}{later}\n")).unwrap();
    let output = report(
        &fixture,
        fixture.root(),
        &["projects", "--since", "2026-09-20", "--json"],
    );
    assert_eq!(output["totals"]["totalTokens"], 6);
    assert_eq!(output["projects"].as_array().unwrap().len(), 1);
    let output = report(
        &fixture,
        fixture.root(),
        &[
            "projects", "--until", "20260919", "--order", "asc", "--json",
        ],
    );
    assert_eq!(output["totals"]["totalTokens"], 1344);
    let rows = output["projects"].as_array().unwrap();
    assert!(rows.windows(2).all(
        |pair| pair[0]["totalCost"].as_f64().unwrap() <= pair[1]["totalCost"].as_f64().unwrap()
    ));
    assert!(rows.iter().all(|row| row.get("agentBreakdowns").is_none()));
}

#[test]
fn projects_report_keeps_date_config_and_project_filter_and_hides_costs() {
    let fixture = project_fixture();
    let config = fixture.write_file(
        "config.json",
        r#"{"commands":{"projects":{"since":"2026-09-20"}}}"#,
    );
    let output = report(
        &fixture,
        fixture.root(),
        &["projects", "--config", config.to_str().unwrap(), "--json"],
    );
    assert!(output["projects"].as_array().unwrap().is_empty());
    let output = report(
        &fixture,
        &fixture.path("project with spaces"),
        &["projects", "--directory", ".", "--no-cost", "--json"],
    );
    assert_eq!(output["totals"]["totalTokens"], 40);
    assert!(output["totals"].get("totalCost").is_none());
    assert!(!output.to_string().contains("totalCost"));
    let table = text_output(
        &fixture,
        fixture.root(),
        &["projects", "--no-cost", "--compact"],
    );
    assert!(table.contains("Project"));
    assert!(table.contains("Tokens"));
    assert!(table.contains("Total"));
    assert!(!table.contains("Cost"));
    assert!(!table.contains('$'));
}

#[test]
fn projects_report_includes_named_pi_stores_and_copilot_cost_adjustments() {
    let fixture = project_fixture();
    let path = std::fs::canonicalize(fixture.path("project with spaces")).unwrap();
    let meta = json!({"type":"session", "id":"pi-session", "cwd":path, "timestamp":"2026-09-19T12:00:00Z"});
    let usage = json!({"type":"message", "timestamp":"2026-09-19T12:00:01Z", "message":{
        "role":"assistant", "model":"gpt-5", "usage":{"input":10,"output":1}
    }});
    let _ = fixture.write_file(
        "named-pi/agent_pi-session.jsonl",
        format!("{meta}\n{usage}\n"),
    );
    let config = fixture.write_file(
        "config.json",
        json!({"pi":{"stores":[{"name":"omp","path":fixture.path("named-pi")} ]}}).to_string(),
    );
    let _ = fixture.write_file(
        "copilot/session-state/session-credits/events.jsonl",
        include_str!(
            "../../../adapters/copilot/tests/fixtures/session-state/session-credits/events.jsonl"
        ),
    );
    let output = report(
        &fixture,
        fixture.root(),
        &["projects", "--config", config.to_str().unwrap(), "--json"],
    );
    let rows = output["projects"].as_array().unwrap();
    let project = rows
        .iter()
        .find(|row| row["project"] == path.to_str().unwrap())
        .unwrap();
    assert_eq!(project["totalTokens"], 29);
    assert_eq!(project["agents"], json!(["claude", "codex", "omp"]));
    let monthly = report(
        &fixture,
        fixture.root(),
        &["monthly", "--config", config.to_str().unwrap(), "--json"],
    );
    assert_eq!(
        output["totals"]["totalTokens"],
        monthly["totals"]["totalTokens"]
    );
    assert!(
        (output["totals"]["totalCost"].as_f64().unwrap()
            - monthly["totals"]["totalCost"].as_f64().unwrap())
        .abs()
            < 1e-10
    );
    assert!(rows.iter().any(|row| {
        row["agents"]
            .as_array()
            .unwrap()
            .contains(&json!("copilot"))
            && row["totalCost"].as_f64().unwrap() > 0.0
    }));
}

#[test]
fn snapshots_projects_hybrid_other_rows() {
    let fixture = Fixture::new();
    for (id, input, cost) in [("large", 100000, 100.0), ("tiny", 1, 0.001)] {
        let usage = json!({"timestamp":"2026-09-19T12:00:00Z","cwd":format!("/work/{id}"),"sessionId":id,"requestId":id,"costUSD":cost,
            "message":{"id":id,"model":"claude-sonnet-4-20250514","usage":{"input_tokens":input,"output_tokens":2,"cache_read_input_tokens":3,"cache_creation_input_tokens":4}}});
        let _ = fixture.write_file(
            format!("claude/projects/{id}/{id}.jsonl"),
            usage.to_string(),
        );
    }
    insta::assert_snapshot!(
        "projects_hybrid_table",
        text_output(
            &fixture,
            fixture.root(),
            &["projects", "--until", "20260930"]
        )
    );
    insta::assert_snapshot!(
        "projects_hybrid_compact",
        text_output(
            &fixture,
            fixture.root(),
            &["projects", "--until", "20260930", "--compact"]
        )
    );
    insta::assert_snapshot!(
        "projects_hybrid_breakdown",
        text_output(
            &fixture,
            fixture.root(),
            &[
                "projects",
                "--until",
                "20260930",
                "--no-cost",
                "--breakdown"
            ]
        )
    );
}

#[test]
fn snapshots_projects_json_and_table_layouts() {
    let fixture = Fixture::new();
    for (id, path, input, cost) in [("a", "/work/a", 10, 1.25), ("b", "/work/b", 1, 2.5)] {
        let usage = json!({"timestamp":"2026-09-19T12:00:00Z","cwd":path,"sessionId":id,"requestId":id,"costUSD":cost,
        "message":{"id":id,"model":"claude-sonnet-4-20250514","usage":{
            "input_tokens":input,"output_tokens":2,"cache_read_input_tokens":3,"cache_creation_input_tokens":4
        }}});
        let _ = fixture.write_file(
            format!("claude/projects/{id}/{id}.jsonl"),
            usage.to_string(),
        );
    }
    insta::assert_json_snapshot!(
        "projects_json",
        report(
            &fixture,
            fixture.root(),
            &["projects", "--json", "--by-agent"]
        )
    );
    let table = text_output(&fixture, fixture.root(), &["projects"]);
    assert!(!table.contains("Agents"));
    assert!(!table.contains("claude"));
    insta::assert_snapshot!("projects_table", table);
    insta::assert_snapshot!(
        "projects_compact_table",
        text_output(&fixture, fixture.root(), &["projects", "--compact"])
    );
    insta::assert_snapshot!(
        "projects_no_cost_breakdown",
        text_output(
            &fixture,
            fixture.root(),
            &["projects", "--compact", "--no-cost", "--breakdown"]
        )
    );
    insta::assert_snapshot!(
        "projects_full_breakdown",
        text_output(&fixture, fixture.root(), &["projects", "--breakdown"])
    );
}

#[test]
fn project_shortcuts_match_explicit_reports_and_filter_real_source_records() {
    let fixture = project_fixture();
    let project = fixture.path("project with spaces");
    let expected = report(
        &fixture,
        &project,
        &["monthly", "--directory", ".", "--json"],
    );
    assert_eq!(expected["totals"]["totalTokens"], 40);

    for args in [
        vec![".", "--json"],
        vec!["--directory", ".", "--json"],
        vec!["--directory=.", "--json"],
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
        text_output(&fixture, &project, &["monthly", "--directory", "."])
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
                "--directory",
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
        "commands": { "monthly": { "json": true, "until": "2026-09-18" } }
    }"#,
    );
    for prefix in [vec!["."], vec!["--directory", "."]] {
        let mut args = prefix;
        args.extend(["--config", config.to_str().unwrap()]);
        let actual = report(&fixture, &project, &args);
        assert_eq!(actual["totals"]["totalTokens"], 0);
    }
    let _ = fixture.write_file("config.json", r#"{ "pi": { "stores": "invalid" } }"#);
    for prefix in [vec!["."], vec!["--directory", "."]] {
        let mut args = prefix;
        args.extend(["--config", config.to_str().unwrap()]);
        let output = run(&fixture, &project, &args);
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains("pi.stores: invalid type"));
    }
}

#[test]
fn command_names_and_legacy_aliases_take_priority_over_directories() {
    let fixture = project_fixture();
    for name in ["daily", "codex", "projects"] {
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
    for directory in ["./daily", "./codex", "./projects"] {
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
        report(&fixture, &project, &["--directory", ".", "--json"])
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
        .env("COPILOT_HOME", fixture.path("copilot"))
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
