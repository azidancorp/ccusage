use std::{
    collections::{BTreeSet, HashSet},
    path::{Path, PathBuf},
};

use ccusage_adapter_common::{
    SqliteStage,
    cache::file_state,
    dedupe::dedupe_first_wins,
    source::LoadContext,
    sqlite::{open_read_only, read_i64},
    units::{UnitError, read_typed_units_flat},
};
use ccusage_core::{Diagnostics, Skip, SkipKind, cost::PriceTable};
use jiff::tz::TimeZone as JiffTimeZone;

use crate::{LoadedEntry, Result, cli::SharedArgs, debug_log};

use super::{
    cache::{IncrementalCache, RowMetadata, RowOutcome, database_identity},
    parser::{DevinUsageRow, RowRejection, facts_to_entry, row_to_entry, row_to_facts},
    paths::db_paths,
};

// NOTE(2026-11-29, Devin CLI 3000.15.14): Devin records model calls as serialized chat messages in message_nodes and the project directory/model in sessions. Rows are scanned in row_id order so copied generations deduplicate to their first occurrence.
const REQUIRED_MESSAGE_COLUMNS: &[&str] = &["row_id", "session_id", "chat_message", "created_at"];
const REQUIRED_SESSION_COLUMNS: &[&str] = &["id", "model", "working_directory"];

#[cfg(test)]
static ROW_PARSE_COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
fn count_row_parse() {
    ROW_PARSE_COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(not(test))]
fn count_row_parse() {}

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
    read_typed_units_flat(db_paths, shared.single_thread, diagnostics, |db_path| {
        load_entries_from_database(db_path, tz, shared, pricing, diagnostics)
    })
}

fn load_entries_from_database(
    db_path: &Path,
    tz: &JiffTimeZone,
    shared: &SharedArgs,
    pricing: PriceTable<'_>,
    diagnostics: &Diagnostics,
) -> std::result::Result<Vec<(String, LoadedEntry)>, UnitError> {
    let identity = database_identity(db_path);
    let connection = open_read_only(db_path)?;
    validate_schema(&connection)?;
    debug_log(
        shared,
        format!("Reading Devin CLI SQLite database at {}", db_path.display()),
    );
    if let Some(entries) = scan_with_incremental_cache(
        &connection,
        db_path,
        identity.as_deref(),
        tz,
        shared.mode,
        pricing,
        diagnostics,
    ) {
        return Ok(entries);
    }
    scan_direct(&connection, db_path, tz, shared.mode, pricing, diagnostics)
}

fn scan_direct(
    connection: &sqlite::Connection,
    db_path: &Path,
    tz: &JiffTimeZone,
    mode: crate::cli::CostMode,
    pricing: PriceTable<'_>,
    diagnostics: &Diagnostics,
) -> std::result::Result<Vec<(String, LoadedEntry)>, UnitError> {
    let mut statement = prepare_usage_query(connection)?;
    let mut records = Vec::new();
    let mut row_number = 0_u32;
    loop {
        match statement.next() {
            Ok(sqlite::State::Row) => {
                row_number = row_number.saturating_add(1);
                match row_to_entry(read_usage_row(&statement), tz, mode, pricing) {
                    Ok(Some(entry)) => records.push(entry),
                    Ok(None) => {}
                    Err(rejection) => {
                        diagnostics.record(row_rejection_skip(db_path, row_number, rejection));
                    }
                }
            }
            Ok(sqlite::State::Done) => break,
            Err(error) => {
                UnitError::sqlite(SqliteStage::Rows, error.code).record(db_path, diagnostics);
                break;
            }
        }
    }
    Ok(records)
}

fn scan_with_incremental_cache(
    connection: &sqlite::Connection,
    db_path: &Path,
    identity: Option<&str>,
    tz: &JiffTimeZone,
    mode: crate::cli::CostMode,
    pricing: PriceTable<'_>,
    diagnostics: &Diagnostics,
) -> Option<Vec<(String, LoadedEntry)>> {
    let schema = cache_schema_fingerprint(connection)?;
    let identity = identity?;
    let cache = IncrementalCache::open(db_path, identity, &schema)?;
    let probe = open_read_only(db_path).ok()?;
    let version_before = data_version(&probe)?;
    let state_before = database_state_stamp(db_path);
    connection.execute("BEGIN").ok()?;
    let scan = scan_incremental_rows(connection, db_path, tz, mode, pricing, diagnostics, cache);
    let _ = connection.execute("ROLLBACK");
    let scan = scan?;
    if !scan.complete {
        return None;
    }
    let unchanged = data_version(&probe) == Some(version_before)
        && database_identity(db_path).as_deref() == Some(identity)
        && database_state_stamp(db_path) == state_before;
    if unchanged {
        scan.cache.finish();
    }
    diagnostics.merge(&scan.diagnostics);
    Some(scan.entries)
}

struct IncrementalScan {
    entries: Vec<(String, LoadedEntry)>,
    diagnostics: Diagnostics,
    cache: IncrementalCache,
    complete: bool,
}

fn scan_incremental_rows(
    connection: &sqlite::Connection,
    db_path: &Path,
    tz: &JiffTimeZone,
    mode: crate::cli::CostMode,
    pricing: PriceTable<'_>,
    diagnostics: &Diagnostics,
    mut cache: IncrementalCache,
) -> Option<IncrementalScan> {
    let mut metadata_statement = prepare_metadata_query(connection).ok()?;
    let scan_diagnostics = diagnostics.isolated();
    let mut entries = Vec::new();
    let mut row_ids = BTreeSet::new();
    let mut row_number = 0_u32;
    let mut complete = false;
    loop {
        match metadata_statement.next() {
            Ok(sqlite::State::Row) => {
                row_number = row_number.saturating_add(1);
                let Some(mut meta) = read_metadata_row(&metadata_statement) else {
                    break;
                };
                if !row_ids.insert(meta.row_id) {
                    break;
                }
                let outcome = match cache.lookup(&meta) {
                    Some(outcome) => outcome,
                    None => {
                        count_row_parse();
                        let payload = std::mem::take(&mut meta.payload);
                        let outcome = analyze_payload(&meta, payload);
                        cache.store(&meta, &outcome);
                        outcome
                    }
                };
                match outcome {
                    RowOutcome::Entry(facts) => {
                        entries.push(facts_to_entry(facts, tz, mode, pricing));
                    }
                    RowOutcome::Skipped => {}
                    RowOutcome::Rejected(rejection) => {
                        scan_diagnostics.record(row_rejection_skip(db_path, row_number, rejection));
                    }
                }
            }
            Ok(sqlite::State::Done) => {
                complete = true;
                break;
            }
            Err(_) => break,
        }
    }
    if complete {
        cache.retain_rows(&row_ids);
    }
    Some(IncrementalScan {
        entries,
        diagnostics: scan_diagnostics,
        cache,
        complete,
    })
}

fn analyze_payload(meta: &RowMetadata, payload: Vec<u8>) -> RowOutcome {
    let row = DevinUsageRow {
        session_id: meta.session_id.clone(),
        chat_message: String::from_utf8(payload).ok(),
        row_created_at: meta.row_created_at,
        session_model: meta.session_model.clone(),
        working_directory: meta.working_directory.clone(),
        session_exists: meta.joined_session_id.is_some(),
    };
    match row_to_facts(&row) {
        Ok(Some(facts)) => RowOutcome::Entry(facts),
        Ok(None) => RowOutcome::Skipped,
        Err(rejection) => RowOutcome::Rejected(rejection),
    }
}

fn read_metadata_row(statement: &sqlite::Statement<'_>) -> Option<RowMetadata> {
    let payload = statement.read::<Vec<u8>, _>(7).ok()?;
    Some(RowMetadata {
        row_id: read_i64(statement, 0)?,
        session_id: read_text_column(statement, 1),
        row_created_at: read_i64(statement, 2),
        payload_len: u64::try_from(payload.len()).ok()?,
        payload_type: read_text_column(statement, 3)?,
        payload_hash: super::cache::payload_hash(&payload),
        payload,
        session_model: read_text_column(statement, 4),
        working_directory: read_text_column(statement, 5),
        joined_session_id: read_text_column(statement, 6),
    })
}

fn row_rejection_skip(db_path: &Path, row: u32, rejection: RowRejection) -> Skip {
    let (kind, detail) = match rejection {
        RowRejection::Json => (
            SkipKind::InvalidData,
            "Devin CLI message row contains invalid chat JSON",
        ),
        RowRejection::Identity => (
            SkipKind::InvalidData,
            "Devin CLI assistant row has neither request id nor message id",
        ),
        RowRejection::Timestamp => (
            SkipKind::InvalidTimestamp,
            "Devin CLI assistant row has an invalid timestamp",
        ),
    };
    Skip::record(db_path, row, kind, detail)
}

fn prepare_usage_query<'a>(
    connection: &'a sqlite::Connection,
) -> std::result::Result<sqlite::Statement<'a>, UnitError> {
    connection
        .prepare(
            "SELECT m.session_id, m.chat_message, m.created_at, s.model, s.working_directory, s.id \
             FROM message_nodes m LEFT JOIN sessions s ON s.id = m.session_id \
             WHERE m.chat_message IS NOT NULL ORDER BY m.row_id",
        )
        .map_err(|error| UnitError::sqlite(SqliteStage::Setup, error.code))
}

fn prepare_metadata_query<'a>(
    connection: &'a sqlite::Connection,
) -> std::result::Result<sqlite::Statement<'a>, UnitError> {
    // NOTE(2026-12-02, Devin CLI 3000.15.14): message_search_after_update proves chat_message can be updated in place, so length and session metadata are not a safe row fingerprint. SQLite has no portable digest function; read the row bytes once and hash them in Rust. This still avoids reparsing unchanged JSON, but not payload I/O.
    connection
        .prepare(
            "SELECT m.rowid, m.session_id, m.created_at, typeof(m.chat_message), \
             s.model, s.working_directory, s.id, m.chat_message \
             FROM message_nodes m LEFT JOIN sessions s ON s.id = m.session_id \
             WHERE m.chat_message IS NOT NULL ORDER BY m.row_id",
        )
        .map_err(|error| UnitError::sqlite(SqliteStage::Setup, error.code))
}

fn cache_schema_fingerprint(connection: &sqlite::Connection) -> Option<String> {
    let message_sql = table_sql(connection, "message_nodes")?;
    let session_sql = table_sql(connection, "sessions")?;
    let input = format!(
        "message_nodes:{}:{}\nsessions:{}:{}",
        message_sql.len(),
        message_sql,
        session_sql.len(),
        session_sql
    );
    Some(input)
}

fn table_sql(connection: &sqlite::Connection, table: &str) -> Option<String> {
    let mut statement = connection
        .prepare("SELECT sql FROM sqlite_master WHERE type = 'table' AND name = ?1")
        .ok()?;
    statement.bind((1, table)).ok()?;
    match statement.next().ok()? {
        sqlite::State::Row => statement.read::<String, _>(0).ok(),
        sqlite::State::Done => None,
    }
}

fn data_version(connection: &sqlite::Connection) -> Option<i64> {
    let mut statement = connection.prepare("PRAGMA data_version").ok()?;
    match statement.next().ok()? {
        sqlite::State::Row => read_i64(&statement, 0),
        sqlite::State::Done => None,
    }
}

fn database_state_stamp(db_path: &Path) -> String {
    ["", "-wal", "-shm", "-journal"]
        .iter()
        .map(|suffix| {
            let mut name = db_path.as_os_str().to_os_string();
            name.push(suffix);
            file_state(&PathBuf::from(name))
        })
        .collect::<Vec<_>>()
        .iter()
        .map(|state| {
            state.map_or_else(
                || "missing".to_string(),
                |state| {
                    format!(
                        "{}:{}:{}",
                        state.size, state.modified_secs, state.modified_nanos
                    )
                },
            )
        })
        .collect::<Vec<_>>()
        .join("|")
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
    use std::{
        path::{Path, PathBuf},
        process::Command,
        sync::atomic::Ordering,
    };

    use ccusage_adapter_common::testing;
    use ccusage_core::{
        LoadedEntry, PricingMap, SkipKind,
        cli::{CostMode, SharedArgs},
    };
    use ccusage_test_support::{Environment, Fixture, fs_fixture, read_fixture_dir};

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

    #[expect(
        clippy::too_many_arguments,
        reason = "the fixture helper mirrors the node and usage columns one-to-one"
    )]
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

    const CHILD_OUT: &str = "DEVIN_CACHE_CHILD_OUT";
    const CHILD_INPUT_RATE: &str = "DEVIN_CACHE_CHILD_INPUT_RATE";
    const CHILD_DISABLE_CACHE: &str = "DEVIN_CACHE_DISABLE";

    #[test]
    fn cache_child_stage() {
        let environment = Environment::current();
        let Some(out) = environment.var_os(CHILD_OUT) else {
            return;
        };
        if environment.var_os(CHILD_DISABLE_CACHE).is_none() {
            ccusage_core::usage_cache::enable();
        }
        ccusage_test_support::install_pricing_snapshots();
        let mut child_shared = SharedArgs {
            offline: true,
            debug: true,
            ..shared()
        };
        let mut pricing = None;
        if let Ok(rate) = environment.var(CHILD_INPUT_RATE) {
            child_shared.mode = CostMode::Calculate;
            let mut map = PricingMap::default();
            let json = format!(
                r#"{{"cache-test-model":{{"input_cost_per_token":{rate},"output_cost_per_token":0}}}}"#
            );
            assert_eq!(map.load_json(&json), 1);
            pricing = Some(map);
        }
        let (entries, diagnostics) = testing::load_entries(
            &crate::SOURCE,
            &child_shared,
            Default::default(),
            pricing.as_ref(),
        )
        .unwrap();
        let input: u64 = entries.iter().map(|entry| entry.usage.input_tokens).sum();
        let output: u64 = entries.iter().map(|entry| entry.usage.output_tokens).sum();
        let cache_read: u64 = entries
            .iter()
            .map(|entry| entry.usage.cache_read_input_tokens)
            .sum();
        let cost: f64 = entries.iter().map(|entry| entry.cost).sum();
        std::fs::write(
            out,
            format!(
                "parses={}\ninput={input} output={output} cache_read={cache_read} entries={} cost={cost:.12}\n{entries:#?}\n{:?}",
                super::ROW_PARSE_COUNT.load(Ordering::Relaxed),
                entries.len(),
                diagnostics.warnings(&child_shared),
            ),
        )
        .unwrap();
    }

    fn run_cache_child(
        fixture: &Fixture,
        cache: &Path,
        out: &Path,
        input_rate: Option<&str>,
        disable_cache: bool,
    ) -> String {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["loader::tests::cache_child_stage", "--exact", "--quiet"])
            .env("XDG_DATA_HOME", fixture.path("xdg"))
            .env("HOME", fixture.path("home"))
            .env("XDG_CACHE_HOME", cache)
            .env(CHILD_OUT, out)
            .env("LOG_LEVEL", "1")
            .env_remove("USERPROFILE")
            .env_remove("HOMEDRIVE")
            .env_remove("HOMEPATH")
            .env_remove(CHILD_INPUT_RATE)
            .env_remove(CHILD_DISABLE_CACHE);
        if let Some(rate) = input_rate {
            command.env(CHILD_INPUT_RATE, rate);
        }
        if disable_cache {
            command.env(CHILD_DISABLE_CACHE, "1");
        }
        let status = command.status().unwrap();
        assert!(status.success());
        std::fs::read_to_string(out).unwrap()
    }

    fn output_body(output: &str) -> &str {
        output.split_once('\n').map_or(output, |(_, body)| body)
    }

    fn row_parse_count(output: &str) -> usize {
        output
            .strip_prefix("parses=")
            .and_then(|rest| rest.split('\n').next())
            .and_then(|count| count.parse().ok())
            .unwrap()
    }

    fn cache_files(cache: &Path) -> Vec<PathBuf> {
        let dir = cache.join("ccusage").join("usage-rust");
        let Ok(entries) = read_fixture_dir(&dir) else {
            return Vec::new();
        };
        let mut files = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension == "cache")
            })
            .collect::<Vec<_>>();
        files.sort();
        files
    }

    fn mutate_cached_input(cache: &Path, from: u64, to: u64) -> (PathBuf, Vec<u8>) {
        let path = cache_files(cache)
            .into_iter()
            .next()
            .expect("a Devin row cache file exists");
        let original = crate::cache::rewrite_first_entry_input(&path, from, to).unwrap();
        (path, original)
    }

    fn write_pricing_db(path: &Path) {
        create_db(path);
        let db = sqlite::open(path).unwrap();
        insert_session(&db, "session-a", "/workspace/project-a", "");
        insert_node(
            &db,
            1,
            "session-a",
            r#"{"role":"assistant","message_id":"assistant-priced","metadata":{"request_id":"request-priced","created_at":"2026-08-16T19:37:22Z","generation_model":"cache-test-model","metrics":{"input_tokens":100,"output_tokens":0}}}"#,
            1_786_909_042,
        );
    }

    #[test]
    fn cache_schema_probe_accepts_the_fixture_shape() {
        let fixture = fs_fixture!({});
        let db_path = fixture.path("sessions.db");
        create_db(&db_path);
        let connection = super::open_read_only(&db_path).unwrap();

        assert!(super::cache_schema_fingerprint(&connection).is_some());
    }

    #[test]
    fn persistent_cache_is_read_reused_and_tracks_appends_and_deletes() {
        let fixture = fs_fixture!({});
        let db_path = fixture.path("xdg/devin/cli/sessions.db");
        fixture_db(&db_path);
        let cache = fixture.create_dir_all("cache");
        let out = |name: &str| fixture.path(format!("{name}.out"));

        let uncached = run_cache_child(&fixture, &cache, &out("uncached"), None, true);
        assert!(cache_files(&cache).is_empty());
        let cold = run_cache_child(&fixture, &cache, &out("cold"), None, false);
        assert_eq!(output_body(&cold), output_body(&uncached));
        assert_eq!(row_parse_count(&cold), 6);
        assert!(output_body(&cold).contains("input=120"), "{cold}");
        assert_eq!(cache_files(&cache).len(), 1);

        let warm = run_cache_child(&fixture, &cache, &out("warm"), None, false);
        assert_eq!(output_body(&warm), output_body(&cold));
        assert_eq!(row_parse_count(&warm), 0);

        let (cache_path, original_cache) = mutate_cached_input(&cache, 100, 999);
        let mutated = run_cache_child(&fixture, &cache, &out("mutated"), None, false);
        assert!(
            output_body(&mutated).contains("input_tokens: 999"),
            "{mutated}"
        );
        assert_eq!(row_parse_count(&mutated), 0);
        std::fs::write(cache_path, original_cache).unwrap();

        let db = sqlite::open(&db_path).unwrap();
        insert_assistant(
            &db,
            7,
            "session-a",
            "assistant-appended",
            "request-appended",
            7,
            1,
            0,
            1_786_909_047,
        );
        drop(db);
        let appended = run_cache_child(&fixture, &cache, &out("appended"), None, false);
        assert_eq!(row_parse_count(&appended), 1);
        assert!(
            output_body(&appended).contains("assistant-appended"),
            "{appended}"
        );
        assert!(output_body(&appended).contains("input=127"), "{appended}");
        let rewarmed = run_cache_child(&fixture, &cache, &out("rewarmed"), None, false);
        assert_eq!(output_body(&rewarmed), output_body(&appended));
        assert_eq!(row_parse_count(&rewarmed), 0);

        sqlite::open(&db_path)
            .unwrap()
            .execute("DELETE FROM message_nodes WHERE row_id = 7")
            .unwrap();
        let deleted = run_cache_child(&fixture, &cache, &out("deleted"), None, false);
        assert_eq!(row_parse_count(&deleted), 0);
        assert_eq!(output_body(&deleted), output_body(&cold));
    }

    #[test]
    fn persistent_cache_reuses_rows_in_wal_mode() {
        let fixture = fs_fixture!({});
        let db_path = fixture.path("xdg/devin/cli/sessions.db");
        create_db(&db_path);
        let db = sqlite::open(&db_path).unwrap();
        db.execute("PRAGMA journal_mode=WAL").unwrap();
        insert_session(&db, "session-a", "/workspace/project-a", "");
        insert_assistant(
            &db,
            1,
            "session-a",
            "assistant-wal",
            "request-wal",
            10,
            1,
            0,
            1_786_909_042,
        );
        drop(db);
        let cache = fixture.create_dir_all("cache");

        let cold = run_cache_child(&fixture, &cache, &fixture.path("wal-cold.out"), None, false);
        assert_eq!(row_parse_count(&cold), 1);
        assert_eq!(cache_files(&cache).len(), 1);
        let warm = run_cache_child(&fixture, &cache, &fixture.path("wal-warm.out"), None, false);
        assert_eq!(row_parse_count(&warm), 0);
        assert_eq!(output_body(&warm), output_body(&cold));
    }

    #[test]
    fn persistent_cache_detects_same_length_mutations_schema_changes_and_replacement() {
        let fixture = fs_fixture!({});
        let db_path = fixture.path("xdg/devin/cli/sessions.db");
        fixture_db(&db_path);
        let cache = fixture.create_dir_all("cache");
        let out = |name: &str| fixture.path(format!("mutation-{name}.out"));

        let cold = run_cache_child(&fixture, &cache, &out("cold"), None, false);
        assert_eq!(row_parse_count(&cold), 6);
        sqlite::open(&db_path)
            .unwrap()
            .execute(
                "UPDATE message_nodes SET chat_message = replace(chat_message, '\"input_tokens\":100', '\"input_tokens\":101') WHERE row_id = 1",
            )
            .unwrap();
        let updated = run_cache_child(&fixture, &cache, &out("updated"), None, false);
        assert_eq!(row_parse_count(&updated), 1);
        assert!(output_body(&updated).contains("input=121"), "{updated}");
        let rewarmed = run_cache_child(&fixture, &cache, &out("rewarmed"), None, false);
        assert_eq!(row_parse_count(&rewarmed), 0);
        assert_eq!(output_body(&rewarmed), output_body(&updated));

        sqlite::open(&db_path)
            .unwrap()
            .execute("ALTER TABLE sessions ADD COLUMN cache_test_extra TEXT")
            .unwrap();
        let schema_changed = run_cache_child(&fixture, &cache, &out("schema"), None, false);
        assert_eq!(row_parse_count(&schema_changed), 6);
        assert_eq!(output_body(&schema_changed), output_body(&updated));

        sqlite::open(&db_path)
            .unwrap()
            .execute("PRAGMA journal_mode=DELETE")
            .unwrap();
        let replacement = fixture.path("replacement.db");
        std::fs::copy(&db_path, &replacement).unwrap();
        std::fs::remove_file(&db_path).unwrap();
        std::fs::rename(&replacement, &db_path).unwrap();
        let replaced = run_cache_child(&fixture, &cache, &out("replaced"), None, false);
        assert_eq!(row_parse_count(&replaced), 6);
        assert_eq!(output_body(&replaced), output_body(&updated));
    }

    #[test]
    fn persistent_cache_files_are_distinct_per_database() {
        let fixture = fs_fixture!({});
        fixture_db(&fixture.path("xdg/devin/cli/sessions.db"));
        fixture_db(&fixture.path("xdg/devin/cli-next/sessions.db"));
        let cache = fixture.create_dir_all("cache");

        let cold = run_cache_child(
            &fixture,
            &cache,
            &fixture.path("distinct-cold.out"),
            None,
            false,
        );
        assert_eq!(cache_files(&cache).len(), 2);
        assert_eq!(row_parse_count(&cold), 12);
        let warm = run_cache_child(
            &fixture,
            &cache,
            &fixture.path("distinct-warm.out"),
            None,
            false,
        );
        assert_eq!(row_parse_count(&warm), 0);
        assert_eq!(output_body(&warm), output_body(&cold));
    }

    #[test]
    fn persistent_cache_replays_parse_diagnostics_exactly() {
        let fixture = fs_fixture!({});
        let db_path = fixture.path("xdg/devin/cli/sessions.db");
        create_db(&db_path);
        let db = sqlite::open(&db_path).unwrap();
        insert_node(
            &db,
            1,
            "session-a",
            r#"{"role":"assistant","message_id":"broken""#,
            1_786_909_042,
        );
        insert_assistant(
            &db,
            2,
            "session-a",
            "assistant-valid",
            "request-valid",
            10,
            1,
            0,
            1_786_909_043,
        );
        drop(db);
        let cache = fixture.create_dir_all("cache");

        let uncached = run_cache_child(
            &fixture,
            &cache,
            &fixture.path("diag-uncached.out"),
            None,
            true,
        );
        let cold = run_cache_child(
            &fixture,
            &cache,
            &fixture.path("diag-cold.out"),
            None,
            false,
        );
        assert_eq!(output_body(&cold), output_body(&uncached));
        assert_eq!(row_parse_count(&cold), 2);
        assert!(
            output_body(&cold).contains("Devin CLI message row contains invalid chat JSON"),
            "{cold}"
        );
        let warm = run_cache_child(
            &fixture,
            &cache,
            &fixture.path("diag-warm.out"),
            None,
            false,
        );
        assert_eq!(row_parse_count(&warm), 0);
        assert_eq!(output_body(&warm), output_body(&cold));
    }

    #[test]
    fn cached_raw_rows_are_repriced_on_every_invocation() {
        let fixture = fs_fixture!({});
        write_pricing_db(&fixture.path("xdg/devin/cli/sessions.db"));
        let cache = fixture.create_dir_all("cache");

        let cold = run_cache_child(
            &fixture,
            &cache,
            &fixture.path("pricing-cold.out"),
            Some("0.000001"),
            false,
        );
        assert!(output_body(&cold).contains("cost=0.000100000000"), "{cold}");
        let warm = run_cache_child(
            &fixture,
            &cache,
            &fixture.path("pricing-warm.out"),
            Some("0.000002"),
            false,
        );
        assert_eq!(row_parse_count(&warm), 0);
        assert!(output_body(&warm).contains("cost=0.000200000000"), "{warm}");
    }

    #[test]
    fn without_rowid_tables_fall_back_to_the_direct_scan() {
        let fixture = fs_fixture!({});
        let db_path = fixture.path("xdg/devin/cli/sessions.db");
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        let db = sqlite::open(&db_path).unwrap();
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
                row_id TEXT PRIMARY KEY,
                session_id TEXT,
                node_id INTEGER,
                parent_node_id INTEGER,
                chat_message TEXT,
                created_at INTEGER,
                metadata TEXT
            ) WITHOUT ROWID",
        )
        .unwrap();
        insert_session(&db, "session-a", "/workspace/project-a", "");
        insert_assistant(
            &db,
            1,
            "session-a",
            "assistant-direct",
            "request-direct",
            10,
            1,
            0,
            1_786_909_042,
        );
        drop(db);
        let cache = fixture.create_dir_all("cache");

        let first = run_cache_child(
            &fixture,
            &cache,
            &fixture.path("direct-first.out"),
            None,
            false,
        );
        let second = run_cache_child(
            &fixture,
            &cache,
            &fixture.path("direct-second.out"),
            None,
            false,
        );
        assert_eq!(output_body(&second), output_body(&first));
        assert!(output_body(&first).contains("assistant-direct"), "{first}");
        assert!(cache_files(&cache).is_empty());
    }
}
