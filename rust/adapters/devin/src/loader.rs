use std::{collections::HashSet, path::PathBuf};

use ccusage_adapter_common::{
    SqliteStage,
    dedupe::dedupe_first_wins,
    source::LoadContext,
    sqlite::{read_i64, sqlite_units},
    units::UnitError,
};
use ccusage_core::{Diagnostics, SkipKind, cost::PriceTable};
use jiff::tz::TimeZone as JiffTimeZone;

use crate::{LoadedEntry, Result, cli::SharedArgs, debug_log};

use super::{
    parser::{DevinUsageRow, RowRejection, row_to_entry},
    paths::db_paths,
};

// NOTE(2026-11-29, Devin CLI 3000.15.14): Devin records model calls as serialized chat messages in message_nodes and the project directory/model in sessions. Rows are scanned in row_id order so copied generations deduplicate to their first occurrence.
const REQUIRED_MESSAGE_COLUMNS: &[&str] = &["row_id", "session_id", "chat_message", "created_at"];
const REQUIRED_SESSION_COLUMNS: &[&str] = &["id", "model", "working_directory"];

pub(crate) fn load_entries_for_context(cx: &LoadContext<'_>) -> Result<Vec<LoadedEntry>> {
    let shared = cx.shared;
    let pricing = cx.pricing.table(cx.shared.mode);
    let tz = cx.window.timezone();
    let db_paths = db_paths(shared, cx.diagnostics)?;
    let loaded = load_entries_from_databases(&db_paths, tz, shared, pricing, cx.diagnostics);
    let mut entries: Vec<_> = dedupe_first_wins(loaded, |(id, _)| id.clone())
        .into_iter()
        .map(|(_, entry)| entry)
        .collect();
    if shared.project.is_some() {
        entries.retain(|entry| shared.project_matches(entry.cwd.as_deref()));
    }
    LoadedEntry::sort_by_timestamp(&mut entries);
    Ok(entries)
}

fn load_entries_from_databases(
    db_paths: &[PathBuf],
    tz: &JiffTimeZone,
    shared: &SharedArgs,
    pricing: PriceTable<'_>,
    diagnostics: &Diagnostics,
) -> Vec<(String, LoadedEntry)> {
    sqlite_units(
        db_paths,
        shared.single_thread,
        diagnostics,
        |connection, db_path| prepare_usage_query(connection, db_path, shared),
        |statement, _, _| {
            row_to_entry(read_usage_row(statement), tz, shared.mode, pricing).map_err(|rejection| {
                match rejection {
                    RowRejection::Json => UnitError::new(
                        SkipKind::InvalidData,
                        "Devin CLI message row contains invalid chat JSON",
                    ),
                    RowRejection::Identity => UnitError::new(
                        SkipKind::InvalidData,
                        "Devin CLI assistant row has neither request id nor message id",
                    ),
                    RowRejection::Timestamp => UnitError::new(
                        SkipKind::InvalidTimestamp,
                        "Devin CLI assistant row has an invalid timestamp",
                    ),
                }
            })
        },
    )
}

fn prepare_usage_query<'a>(
    connection: &'a sqlite::Connection,
    db_path: &std::path::Path,
    shared: &SharedArgs,
) -> std::result::Result<sqlite::Statement<'a>, UnitError> {
    validate_schema(connection)?;
    debug_log(
        shared,
        format!("Reading Devin CLI SQLite database at {}", db_path.display()),
    );
    connection
        .prepare(
            "SELECT m.session_id, m.chat_message, m.created_at, s.model, s.working_directory, s.id \
             FROM message_nodes m LEFT JOIN sessions s ON s.id = m.session_id \
             WHERE m.chat_message IS NOT NULL ORDER BY m.row_id",
        )
        .map_err(|error| UnitError::sqlite(SqliteStage::Setup, error.code))
}

fn validate_schema(connection: &sqlite::Connection) -> std::result::Result<(), UnitError> {
    let message_columns = table_columns(connection, "message_nodes")?;
    let session_columns = table_columns(connection, "sessions")?;
    let missing_message = missing_columns(&message_columns, REQUIRED_MESSAGE_COLUMNS);
    let missing_session = missing_columns(&session_columns, REQUIRED_SESSION_COLUMNS);
    if missing_message.is_empty() && missing_session.is_empty() {
        return Ok(());
    }
    let mut details = Vec::new();
    if !missing_message.is_empty() {
        details.push(format!("message_nodes: {}", missing_message.join(", ")));
    }
    if !missing_session.is_empty() {
        details.push(format!("sessions: {}", missing_session.join(", ")));
    }
    Err(UnitError::new(
        SkipKind::Invariant,
        format!(
            "database schema is not supported: missing {}",
            details.join("; ")
        ),
    ))
}

fn table_columns(
    connection: &sqlite::Connection,
    table: &str,
) -> std::result::Result<HashSet<String>, UnitError> {
    let statement = connection
        .prepare(format!("SELECT * FROM \"{table}\" LIMIT 0"))
        .map_err(|error| UnitError::sqlite(SqliteStage::Setup, error.code))?;
    Ok(statement.column_names().iter().cloned().collect())
}

fn missing_columns(columns: &HashSet<String>, required: &[&str]) -> Vec<String> {
    required
        .iter()
        .filter(|column| !columns.contains(**column))
        .map(|column| (*column).to_string())
        .collect()
}

fn read_usage_row(statement: &sqlite::Statement<'_>) -> DevinUsageRow {
    DevinUsageRow {
        session_id: read_text_column(statement, 0),
        chat_message: read_text_column(statement, 1),
        row_created_at: read_i64(statement, 2),
        session_model: read_text_column(statement, 3),
        working_directory: read_text_column(statement, 4),
        session_exists: read_text_column(statement, 5).is_some(),
    }
}

fn read_text_column(statement: &sqlite::Statement<'_>, index: usize) -> Option<String> {
    statement.read::<Option<String>, _>(index).ok().flatten()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use ccusage_adapter_common::testing;
    use ccusage_core::{
        LoadedEntry, SkipKind,
        cli::{CostMode, SharedArgs},
    };
    use ccusage_test_support::{Environment, fs_fixture};

    fn create_db(path: &Path) {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        let db = sqlite::open(path).unwrap();
        db.execute(
            "CREATE TABLE sessions (
                id TEXT PRIMARY KEY,
                working_directory TEXT,
                backend_type TEXT,
                model TEXT,
                agent_mode TEXT,
                created_at INTEGER,
                last_activity_at INTEGER
            );
            CREATE TABLE message_nodes (
                row_id INTEGER PRIMARY KEY,
                session_id TEXT,
                node_id INTEGER,
                parent_node_id INTEGER,
                chat_message TEXT,
                created_at INTEGER,
                metadata TEXT
            )",
        )
        .unwrap();
    }

    fn insert_session(db: &sqlite::Connection, id: &str, directory: &str, model: &str) {
        let mut statement = db
            .prepare(
                "INSERT INTO sessions (id, working_directory, backend_type, model, agent_mode, created_at, last_activity_at)
                 VALUES (?1, ?2, 'local', ?3, 'default', 1786900000, 1786909042)",
            )
            .unwrap();
        statement.bind((1, id)).unwrap();
        statement.bind((2, directory)).unwrap();
        statement.bind((3, model)).unwrap();
        statement.next().unwrap();
    }

    fn insert_node(
        db: &sqlite::Connection,
        row_id: i64,
        session_id: &str,
        chat_message: &str,
        created_at: i64,
    ) {
        let mut statement = db
            .prepare(
                "INSERT INTO message_nodes (row_id, session_id, node_id, parent_node_id, chat_message, created_at, metadata)
                 VALUES (?1, ?2, ?1, NULL, ?3, ?4, '{}')",
            )
            .unwrap();
        statement.bind((1, row_id)).unwrap();
        statement.bind((2, session_id)).unwrap();
        statement.bind((3, chat_message)).unwrap();
        statement.bind((4, created_at)).unwrap();
        statement.next().unwrap();
    }

    fn assistant_message(
        message_id: &str,
        request_id: &str,
        input: u64,
        output: u64,
        cache_read: u64,
    ) -> String {
        format!(
            r#"{{"role":"assistant","message_id":"{message_id}","metadata":{{"request_id":"{request_id}","created_at":"2026-08-16T19:37:22.123456789Z","generation_model":"swe-2-1-high","metrics":{{"input_tokens":{input},"output_tokens":{output},"cache_read_tokens":{cache_read},"cache_creation_tokens":null,"context_input_tokens":{}}}}}}}"#,
            input + cache_read
        )
    }

    fn insert_assistant(
        db: &sqlite::Connection,
        row_id: i64,
        session_id: &str,
        message_id: &str,
        request_id: &str,
        input: u64,
        output: u64,
        cache_read: u64,
        node_created_at: i64,
    ) {
        insert_node(
            db,
            row_id,
            session_id,
            &assistant_message(message_id, request_id, input, output, cache_read),
            node_created_at,
        );
    }

    fn fixture_db(path: &Path) {
        create_db(path);
        let db = sqlite::open(path).unwrap();
        insert_session(&db, "session-a", "/workspace/project-a", "");
        insert_session(&db, "session-copy", "/workspace/project-copy", "");
        insert_assistant(
            &db,
            1,
            "session-a",
            "assistant-original",
            "request-original",
            100,
            10,
            250,
            1_786_909_042,
        );
        insert_assistant(
            &db,
            2,
            "session-a",
            "assistant-branch",
            "request-branch",
            20,
            5,
            30,
            1_786_909_043,
        );
        insert_assistant(
            &db,
            3,
            "session-copy",
            "assistant-original",
            "request-original",
            100,
            10,
            250,
            1_786_909_100,
        );
        insert_node(
            &db,
            4,
            "session-a",
            r#"{"role":"user","message_id":"user-1"}"#,
            1_786_909_044,
        );
        insert_node(
            &db,
            5,
            "session-a",
            r#"{"role":"tool","message_id":"tool-1"}"#,
            1_786_909_045,
        );
        insert_node(
            &db,
            6,
            "session-a",
            r#"{"role":"system","message_id":"system-1"}"#,
            1_786_909_046,
        );
    }

    fn shared() -> SharedArgs {
        SharedArgs {
            mode: CostMode::Display,
            single_thread: true,
            timezone: Some(ccusage_core::cli::ReportTimezone::UTC),
            ..SharedArgs::default()
        }
    }

    fn isolated_env(fixture: &ccusage_test_support::Fixture) -> Environment {
        Environment::with_vars([
            ("XDG_DATA_HOME", Some(fixture.path("xdg").into_os_string())),
            ("HOME", Some(fixture.path("home").into_os_string())),
            ("USERPROFILE", None),
            ("HOMEDRIVE", None),
            ("HOMEPATH", None),
        ])
    }

    fn load_fixture(
        fixture: &ccusage_test_support::Fixture,
    ) -> (Vec<LoadedEntry>, ccusage_core::Diagnostics) {
        isolated_env(fixture).run(|| {
            testing::load_entries(&crate::SOURCE, &shared(), Default::default(), None).unwrap()
        })
    }

    #[test]
    fn loads_usage_and_deduplicates_copied_request_rows_across_sessions() {
        let fixture = fs_fixture!({});
        fixture_db(&fixture.path("xdg/devin/cli/sessions.db"));

        let (entries, _) = load_fixture(&fixture);

        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].message_id.as_deref(), Some("assistant-original"));
        assert_eq!(entries[0].session_id.as_ref(), "session-a");
        assert_eq!(entries[0].project_path.as_ref(), "/workspace/project-a");
        assert_eq!(entries[0].cwd.as_deref(), Some("/workspace/project-a"));
        assert_eq!(entries[0].usage.input_tokens, 100);
        assert_eq!(entries[0].usage.output_tokens, 10);
        assert_eq!(entries[0].usage.cache_read_input_tokens, 250);
        assert_eq!(entries[0].usage.cache_creation_input_tokens, 0);
        assert_eq!(entries[1].message_id.as_deref(), Some("assistant-branch"));
    }

    #[test]
    fn project_filter_uses_the_winning_copy_working_directory() {
        let fixture = fs_fixture!({});
        fixture_db(&fixture.path("xdg/devin/cli/sessions.db"));
        let filtered = |project: &str| {
            isolated_env(&fixture).run(|| {
                testing::load_entries(
                    &crate::SOURCE,
                    &SharedArgs {
                        project: Some(project.to_string()),
                        ..shared()
                    },
                    Default::default(),
                    None,
                )
                .unwrap()
                .0
            })
        };

        assert_eq!(filtered("/workspace/project-a").len(), 2);
        assert_eq!(filtered("/workspace").len(), 2);
        assert!(filtered("/workspace/project-copy").is_empty());
        assert!(filtered("/elsewhere").is_empty());
    }

    #[test]
    fn counts_distinct_branch_and_subagent_generation_ids() {
        let fixture = fs_fixture!({});
        let path = fixture.path("xdg/devin/cli/sessions.db");
        create_db(&path);
        let db = sqlite::open(&path).unwrap();
        insert_session(&db, "session-a", "/workspace/project-a", "");
        insert_assistant(
            &db,
            1,
            "session-a",
            "assistant-main",
            "request-main",
            10,
            1,
            0,
            1_786_909_042,
        );
        insert_assistant(
            &db,
            2,
            "session-a",
            "assistant-branch",
            "request-branch",
            20,
            2,
            0,
            1_786_909_043,
        );
        insert_assistant(
            &db,
            3,
            "session-a",
            "assistant-subagent",
            "request-subagent",
            30,
            3,
            0,
            1_786_909_044,
        );
        drop(db);

        let (entries, _) = load_fixture(&fixture);

        assert_eq!(entries.len(), 3);
        assert_eq!(
            entries
                .iter()
                .map(|entry| entry.usage.input_tokens)
                .sum::<u64>(),
            60
        );
    }

    #[test]
    fn request_id_deduplicates_even_when_message_ids_differ() {
        let fixture = fs_fixture!({});
        let path = fixture.path("xdg/devin/cli/sessions.db");
        create_db(&path);
        let db = sqlite::open(&path).unwrap();
        insert_session(&db, "session-a", "/workspace/project-a", "");
        insert_assistant(
            &db,
            1,
            "session-a",
            "assistant-original",
            "request-shared",
            10,
            1,
            0,
            1_786_909_042,
        );
        insert_assistant(
            &db,
            2,
            "session-a",
            "assistant-copy",
            "request-shared",
            10,
            1,
            0,
            1_786_909_100,
        );
        drop(db);

        let (entries, _) = load_fixture(&fixture);

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].message_id.as_deref(), Some("assistant-original"));
    }

    #[test]
    fn session_model_is_used_when_generation_model_is_absent() {
        let fixture = fs_fixture!({});
        let path = fixture.path("xdg/devin/cli/sessions.db");
        create_db(&path);
        let db = sqlite::open(&path).unwrap();
        insert_session(
            &db,
            "session-a",
            "/workspace/project-a",
            "session-level-model",
        );
        insert_node(
            &db,
            1,
            "session-a",
            r#"{"role":"assistant","message_id":"assistant-1","metadata":{"created_at":"2026-08-16T19:37:22Z","metrics":{"input_tokens":3,"output_tokens":4}}}"#,
            1_786_909_042,
        );
        drop(db);

        let (entries, _) = load_fixture(&fixture);

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].model.as_deref(), Some("session-level-model"));
    }

    #[test]
    fn rows_without_a_session_are_kept_with_unknown_fallbacks() {
        let fixture = fs_fixture!({});
        let path = fixture.path("xdg/devin/cli/sessions.db");
        create_db(&path);
        let db = sqlite::open(&path).unwrap();
        insert_assistant(
            &db,
            1,
            "missing-session",
            "assistant-orphan",
            "request-orphan",
            10,
            1,
            0,
            1_786_909_042,
        );
        drop(db);

        let (entries, _) = load_fixture(&fixture);

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].session_id.as_ref(), "unknown");
        assert_eq!(entries[0].project_path.as_ref(), "Devin CLI");
        assert_eq!(entries[0].cwd, None);
    }

    #[test]
    fn unsupported_schema_is_one_invariant_diagnostic_without_entries() {
        let fixture = fs_fixture!({});
        let path = fixture.path("xdg/devin/cli/sessions.db");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let db = sqlite::open(&path).unwrap();
        db.execute("CREATE TABLE unrelated (id TEXT)").unwrap();
        drop(db);

        let (entries, diagnostics) = load_fixture(&fixture);

        assert!(entries.is_empty());
        assert_eq!(diagnostics.skipped(SkipKind::Invariant), 1);
    }

    #[test]
    fn invalid_json_is_invalid_data_without_row_content() {
        let fixture = fs_fixture!({});
        let path = fixture.path("xdg/devin/cli/sessions.db");
        create_db(&path);
        let db = sqlite::open(&path).unwrap();
        insert_node(
            &db,
            1,
            "session-a",
            r#"{"role":"assistant","message_id":"SECRET_CANARY""#,
            1_786_909_042,
        );
        drop(db);

        let (entries, diagnostics) = load_fixture(&fixture);

        assert!(entries.is_empty());
        assert_eq!(diagnostics.skipped(SkipKind::InvalidData), 1);
        let warnings = diagnostics
            .warnings(&SharedArgs {
                debug: true,
                ..SharedArgs::default()
            })
            .join("\n");
        assert!(!warnings.contains("SECRET_CANARY"), "{warnings}");
    }

    #[test]
    fn merges_and_deduplicates_entries_across_release_channels() {
        let fixture = fs_fixture!({});
        let stable = fixture.path("xdg/devin/cli/sessions.db");
        let next = fixture.path("xdg/devin/cli-next/sessions.db");
        for path in [&stable, &next] {
            create_db(path);
        }
        let db = sqlite::open(&stable).unwrap();
        insert_session(&db, "session-a", "/workspace/project-a", "");
        insert_assistant(
            &db,
            1,
            "session-a",
            "assistant-a",
            "request-a",
            100,
            10,
            250,
            1_786_909_042,
        );
        insert_assistant(
            &db,
            2,
            "session-a",
            "assistant-shared",
            "request-shared",
            7,
            3,
            11,
            1_786_909_043,
        );
        drop(db);
        let db = sqlite::open(&next).unwrap();
        insert_session(&db, "session-b", "/workspace/project-b", "");
        insert_assistant(
            &db,
            1,
            "session-b",
            "assistant-b",
            "request-b",
            200,
            20,
            500,
            1_786_909_044,
        );
        insert_assistant(
            &db,
            2,
            "session-b",
            "assistant-shared-copy",
            "request-shared",
            7,
            3,
            11,
            1_786_909_045,
        );
        drop(db);

        let (entries, _) = load_fixture(&fixture);

        assert_eq!(entries.len(), 3);
        let input_total: u64 = entries.iter().map(|entry| entry.usage.input_tokens).sum();
        assert_eq!(input_total, 307);
        let variant_entry = entries
            .iter()
            .find(|entry| entry.message_id.as_deref() == Some("assistant-b"))
            .unwrap();
        assert_eq!(variant_entry.project_path.as_ref(), "/workspace/project-b");
        assert_eq!(variant_entry.cwd.as_deref(), Some("/workspace/project-b"));
    }
}
