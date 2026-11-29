use super::*;

#[test]
fn directory_and_claude_project_select_independent_filters() {
    let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
    for args in [
        &[
            "ccusage",
            "session",
            "--directory",
            ".",
            "--project",
            "alpha",
        ][..],
        &["ccusage", "--directory=.", "session", "-p", "alpha"],
    ] {
        let Command::All(report) = parse(args) else {
            panic!("expected unified session")
        };
        assert_eq!(report.shared.project.as_deref(), cwd.to_str());
        assert_eq!(report.options.claude_project.as_deref(), Some("alpha"));
    }
    let Command::All(report) = parse(&["ccusage", "session", "--project", "alpha"]) else {
        panic!("expected unified session")
    };
    assert!(report.shared.project.is_none());
    assert_eq!(report.options.claude_project.as_deref(), Some("alpha"));
}

#[test]
fn directory_shorthand_uses_the_default_monthly_report() {
    for args in [
        &["ccusage", "."][..],
        &["ccusage", "--directory", "."],
        &["ccusage", "--json", "."],
    ] {
        let Command::All(report) = parse(args) else {
            panic!("expected unified report")
        };
        assert_eq!(report.kind, AgentReportKind::Monthly);
        assert!(
            report
                .shared
                .project_matches(std::env::current_dir().unwrap().to_str())
        );
        assert!(!report.shared.project_matches(None));
    }
    assert!(parse_error(&["ccusage", ".", "--directory=."]).contains("once"));
    assert!(parse_error(&["ccusage", ".", "daily"]).contains("combined"));
}

#[test]
fn projects_directory_is_independent_of_directory_grouping() {
    let Command::Projects(report) = parse(&[
        "ccusage",
        "projects",
        "--directory",
        ".",
        "--by-directory",
        "--all",
    ]) else {
        panic!("expected projects")
    };
    assert!(report.all && report.by_directory && report.shared.project.is_some());
}

#[test]
fn parses_root_project_filter_without_command() {
    let expected = std::fs::canonicalize(".").unwrap();
    for flags in [vec!["--directory", "."], vec!["--directory=."]] {
        let mut argv = vec!["ccusage"];
        argv.extend(flags);
        let Command::All(args) = parse(&argv) else {
            panic!("expected default all-agent monthly command");
        };
        assert_eq!(args.kind, AgentReportKind::Monthly);
        assert_eq!(args.shared.project.as_deref(), expected.to_str());
    }
}

#[test]
fn parses_project_directory_shorthand() {
    let fixture = fs_fixture!({ "project with spaces/.keep": "" });
    let absolute = fixture.path("project with spaces");
    for path in [".", "./", "..", absolute.to_str().unwrap()] {
        let expected = std::fs::canonicalize(path).unwrap();
        let Command::All(args) = parse(&["ccusage", path]) else {
            panic!("expected default all-agent monthly command");
        };
        assert_eq!(args.kind, AgentReportKind::Monthly);
        assert_eq!(args.shared.project.as_deref(), expected.to_str());
    }
}

#[test]
fn project_directory_shorthand_preserves_commandless_config() {
    let fixture = fs_fixture!({
        "ccusage.json": r#"{
            "defaults": { "timezone": "UTC" },
            "commands": {
                "monthly": { "json": true, "since": "2026-09-01" },
                ".": { "json": false, "since": "2026-10-01" }
            }
        }"#,
    });
    let config_path = fixture.path("ccusage.json");
    for flags in [vec!["."], vec!["--directory", "."]] {
        let mut argv = vec!["ccusage"];
        argv.extend(flags);
        argv.extend(["--config", config_path.to_str().unwrap()]);
        let config = ccusage_config::ConfigContext::from_args(
            &argv[1..]
                .iter()
                .map(|arg| arg.to_string())
                .collect::<Vec<_>>(),
        );
        let Command::All(args) = parse_with_config(&argv, &config) else {
            panic!("expected all-agent command");
        };
        assert!(args.shared.json);
        assert_eq!(
            args.shared.since.map(|d| d.to_string()).as_deref(),
            Some("20260901")
        );
        assert_eq!(
            args.shared.timezone.as_ref().map(|tz| tz.name()),
            Some("UTC")
        );
    }
}

#[test]
fn project_directory_shorthand_accepts_options_on_either_side() {
    for argv in [
        vec!["ccusage", "--json", ".", "--last", "1", "--by-agent"],
        vec!["ccusage", ".", "--json", "--last=1", "--by-agent"],
    ] {
        let Command::All(args) = parse(&argv) else {
            panic!("expected all-agent command");
        };
        assert!(args.shared.json);
        assert_eq!(args.shared.last.map(NonZeroU32::get), Some(1));
        assert!(args.by_agent);
        assert!(args.shared.project.is_some());
    }
}

#[test]
fn root_project_filter_preserves_explicit_report_selection() {
    for (command, kind) in [
        ("daily", AgentReportKind::Daily),
        ("weekly", AgentReportKind::Weekly),
        ("monthly", AgentReportKind::Monthly),
        ("session", AgentReportKind::Session),
    ] {
        let Command::All(args) = parse(&["ccusage", "--directory", ".", command, "--json"]) else {
            panic!("expected all-agent command");
        };
        assert_eq!(args.kind, kind);
        assert!(args.shared.project.is_some());
        assert!(args.shared.json);
    }
}

#[test]
fn root_project_filter_rejects_commands_that_do_not_support_it() {
    for command in ["codex", "claude", "pi", "blocks", "statusline"] {
        assert_eq!(
            parse_error(&["ccusage", "--directory", ".", command]),
            "Unknown option '--directory'"
        );
    }
}

#[test]
fn project_directory_shorthand_rejects_multiple_project_arguments() {
    for argv in [
        vec!["ccusage", ".", "."],
        vec!["ccusage", ".", "--directory", "."],
        vec!["ccusage", "--directory", ".", "."],
        vec!["ccusage", ".", "--directory", "."],
    ] {
        assert_eq!(parse_error(&argv), "Specify a directory only once.");
    }
}

#[test]
fn project_directory_shorthand_rejects_mixed_commands() {
    for command in ["daily", "codex", "blocks"] {
        assert_eq!(
            parse_error(&["ccusage", ".", command]),
            "A directory argument cannot be combined with a command. Use ccusage <report> --directory <directory>."
        );
    }
    assert_eq!(
        parse_error(&["ccusage", "monthly", "."]),
        "Expected option, got '.'"
    );
}

#[test]
fn project_directory_shorthand_rejects_missing_directories_files_and_typos() {
    let fixture = fs_fixture!({ "file.txt": "" });
    let missing = fixture.path("missing");
    let file = fixture.path("file.txt");
    for path in [
        missing.to_str().unwrap(),
        file.to_str().unwrap(),
        "montly",
        "",
    ] {
        assert_eq!(
            parse_error(&["ccusage", path]),
            format!("Unknown command '{path}'")
        );
    }
}

#[test]
fn root_project_filter_requires_a_value() {
    for argv in [
        vec!["ccusage", "--directory"],
        vec!["ccusage", "--directory="],
        vec!["ccusage", "--directory", "--json"],
    ] {
        assert_eq!(parse_error(&argv), "Missing value for --directory");
    }
}

#[test]
fn project_directory_shorthand_preserves_report_validation() {
    assert_eq!(
        parse_error(&["ccusage", ".", "--last", "1", "--sections", "daily"]),
        "The --last option cannot be used with --sections."
    );
    assert_eq!(
        parse_error(&["ccusage", ".", "--since", "20261106", "--until", "20261101"]),
        "The --since date '20261106' is later than the --until date '20261101'."
    );
    assert_eq!(
        parse_error(&["ccusage", ".", "--unknown"]),
        "Unknown option '--unknown'"
    );
}

#[test]
fn parses_unified_project_filter_as_absolute_directory() {
    let dir = std::env::temp_dir();
    let expected = std::fs::canonicalize(&dir).unwrap();
    let expected = expected.to_string_lossy();
    let with_slash = format!("{}/", dir.display());
    for args in [
        vec!["ccusage", "daily", "--directory", with_slash.as_str()],
        vec!["ccusage", "monthly", "--directory", with_slash.as_str()],
    ] {
        let Command::All(args) = parse(&args) else {
            panic!("expected all-agent command");
        };
        assert_eq!(args.shared.project.as_deref(), Some(expected.as_ref()));
    }
    let Command::All(args) = parse(&["ccusage", "session", "--directory=/no/such/dir/"]) else {
        panic!("expected all-agent session command");
    };
    assert_eq!(args.kind, AgentReportKind::Session);
    assert_eq!(args.shared.project.as_deref(), Some("/no/such/dir"));
}

#[test]
fn projects_all_expands_rows_before_or_after_the_command() {
    for argv in [
        vec!["ccusage", "--all", "projects"],
        vec!["ccusage", "projects", "--all"],
    ] {
        let Command::Projects(args) = parse(&argv) else {
            panic!("expected projects")
        };
        assert!(args.all);
    }
    let Command::Projects(args) = parse(&["ccusage", "projects"]) else {
        panic!("expected projects")
    };
    assert!(!args.all);
}

#[test]
fn accepts_projects_directory_detail() {
    let args = ["ccusage", "projects", "--by-directory", "--json"];
    let result = parse_from_with_config(args.iter().map(OsString::from), &NoConfig);
    assert!(result.is_ok(), "{}", result.err().unwrap());
    let Command::Projects(args) = parse(&args) else {
        panic!("expected projects command");
    };
    assert!(args.by_directory);
    assert!(parse_error(&["ccusage", "monthly", "--by-directory"]).contains("Unknown option"));
}

#[test]
fn accepts_projects_report() {
    let args = ["ccusage", "projects", "--json", "--since", "2026-01-01"];
    let result = parse_from_with_config(args.iter().map(OsString::from), &NoConfig);
    assert!(result.is_ok(), "{}", result.err().unwrap());
}

#[test]
fn projects_report_validates_options_and_keeps_namespace_rules() {
    for argv in [
        vec!["ccusage", "projects", "--last", "1"],
        vec!["ccusage", "--last", "1", "projects"],
    ] {
        assert!(parse_error(&argv).contains("--last option is only available"));
    }
    assert_eq!(
        parse_error(&["ccusage", "projects", "--sections", "daily"]),
        "The --sections option cannot be used with projects."
    );
    for agent in ["codex", "claude", "pi"] {
        assert!(parse_error(&["ccusage", agent, "projects"]).contains("not available"));
    }
    let Command::Projects(args) = parse(&[
        "ccusage",
        "--directory",
        ".",
        "projects",
        "--by-agent",
        "--no-cost",
    ]) else {
        panic!("expected projects report");
    };
    assert!(args.by_agent);
    assert!(args.shared.no_cost);
    assert!(args.shared.project.is_some());
}
