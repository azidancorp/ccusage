use super::*;

#[test]
fn parses_models_report_with_shared_options() {
    let Command::Models(args) = parse(&[
        "ccusage",
        "models",
        "--json",
        "--since",
        "2026-01-01",
        "--until",
        "2026-12-31",
        "--mode",
        "calculate",
        "--order",
        "asc",
    ]) else {
        panic!("expected models report")
    };

    assert!(args.shared.json);
    assert_eq!(
        args.shared.since.map(|date| date.to_string()).as_deref(),
        Some("20260101")
    );
    assert_eq!(
        args.shared.until.map(|date| date.to_string()).as_deref(),
        Some("20261231")
    );
    assert_eq!(args.shared.mode, CostMode::Calculate);
    assert_eq!(args.shared.order, Some(SortOrder::Asc));
}

#[test]
fn models_report_accepts_positional_and_flag_directories() {
    let expected = std::fs::canonicalize(".").unwrap();
    for argv in [
        vec!["ccusage", "models", "."],
        vec!["ccusage", "models", "--directory", "."],
        vec!["ccusage", "--directory", ".", "models"],
    ] {
        let Command::Models(args) = parse(&argv) else {
            panic!("expected models report")
        };
        assert_eq!(args.shared.project.as_deref(), expected.to_str());
    }
}

#[test]
fn models_report_accepts_positional_directory_around_options() {
    let expected = std::fs::canonicalize(".").unwrap();
    for argv in [
        vec!["ccusage", "models", ".", "--json"],
        vec!["ccusage", "models", "--json", "."],
    ] {
        let Command::Models(args) = parse(&argv) else {
            panic!("expected models report")
        };
        assert!(args.shared.json);
        assert_eq!(args.shared.project.as_deref(), expected.to_str());
    }
}

#[test]
fn models_report_rejects_duplicate_directories() {
    for argv in [
        vec!["ccusage", "models", ".", "."],
        vec!["ccusage", "models", ".", "--directory", "."],
        vec!["ccusage", "--directory", ".", "models", "."],
    ] {
        assert_eq!(parse_error(&argv), "Specify a directory only once.");
    }
}

#[test]
fn models_report_rejects_calendar_and_nested_breakdown_options() {
    assert_eq!(
        parse_error(&["ccusage", "models", "--last", "1"]),
        "The --last option is only available for the daily, weekly, and monthly reports."
    );
    assert_eq!(
        parse_error(&["ccusage", "models", "--sections", "daily"]),
        "The --sections option cannot be used with models."
    );
    assert_eq!(
        parse_error(&["ccusage", "--by-agent", "models"]),
        "The --by-agent option cannot be used with models."
    );
    assert_eq!(
        parse_error(&["ccusage", "models", "--unknown"]),
        "Unknown option '--unknown'"
    );
}

#[test]
fn models_is_not_a_directory_shortcut() {
    assert!(!ccusage_cli::is_directory_shortcut("models"));
}
