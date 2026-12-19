use std::ffi::OsString;
use std::path::Path;

use ccusage_test_support::instant;
use serde_json::json;

const SWE_HIGH: &str = "swe-2-1-high";
const SWE_FLASH: &str = "swe-2-flash-medium";
const UNPRICED: &str = "devin-mystery-1";

#[expect(
    clippy::too_many_arguments,
    reason = "the fixture builder mirrors the row columns one-to-one"
)]
fn chat(
    message_id: &str,
    request_id: &str,
    generation_model: Option<&str>,
    created_at: &str,
    input: u64,
    output: u64,
    cache_read: u64,
    cache_creation: u64,
) -> String {
    json!({
        "role": "assistant",
        "message_id": message_id,
        "metadata": {
            "request_id": request_id,
            "generation_model": generation_model,
            "created_at": created_at,
            "metrics": {
                "input_tokens": input,
                "output_tokens": output,
                "cache_read_tokens": cache_read,
                "cache_creation_tokens": cache_creation,
                "context_input_tokens": input + cache_read
            }
        }
    })
    .to_string()
}

fn insert_message(
    db: &sqlite::Connection,
    row_id: i64,
    session_id: &str,
    created_at: &str,
    chat_message: &str,
) {
    let mut statement = db
        .prepare(
            "INSERT INTO message_nodes (row_id, session_id, chat_message, created_at) VALUES (?1, ?2, ?3, ?4)",
        )
        .expect("failed to prepare Devin message insert");
    statement.bind((1, row_id)).expect("failed to bind row id");
    statement
        .bind((2, session_id))
        .expect("failed to bind session id");
    statement
        .bind((3, chat_message))
        .expect("failed to bind chat message");
    statement
        .bind((4, instant(created_at).secs()))
        .expect("failed to bind row timestamp");
    statement.next().expect("failed to insert Devin message");
}

pub(crate) fn seed(root: &Path) -> Vec<(&'static str, Vec<OsString>)> {
    let path = root.join("xdg-data/devin/cli/sessions.db");
    std::fs::create_dir_all(path.parent().expect("Devin database path has a parent"))
        .expect("failed to create Devin database directory");
    let db = sqlite::open(&path).expect("failed to create Devin database");
    db.execute(
        "CREATE TABLE sessions (id TEXT PRIMARY KEY, model TEXT, working_directory TEXT);
         CREATE TABLE message_nodes (
             row_id INTEGER PRIMARY KEY,
             session_id TEXT,
             chat_message TEXT,
             created_at INTEGER
         );
         INSERT INTO sessions VALUES
             ('sess-alpha', 'swe-2-flash-medium', '/work/alpha'),
             ('sess-beta', 'swe-2-1-high', '/work/beta');",
    )
    .expect("failed to create Devin schema");

    let rows = [
        (
            1,
            "sess-alpha",
            "2025-12-27T22:00:00Z",
            chat(
                "msg-stale",
                "req-stale",
                Some(SWE_HIGH),
                "2025-12-27T22:00:00Z",
                100,
                50,
                30,
                0,
            ),
        ),
        (
            2,
            "sess-alpha",
            "2025-12-30T10:00:00Z",
            chat(
                "msg-before",
                "req-before",
                Some(SWE_HIGH),
                "2025-12-30T10:00:00Z",
                1000,
                200,
                300,
                100,
            ),
        ),
        (
            3,
            "sess-beta",
            "2025-12-31T15:30:00Z",
            chat(
                "msg-tokyo",
                "req-tokyo",
                Some(SWE_HIGH),
                "2025-12-31T15:30:00Z",
                2000,
                300,
                600,
                400,
            ),
        ),
        (
            4,
            "sess-beta",
            "2025-12-31T23:50:00Z",
            chat(
                "msg-replayed",
                "req-replayed",
                Some(SWE_FLASH),
                "2025-12-31T23:50:00Z",
                900,
                400,
                100,
                0,
            ),
        ),
        (
            5,
            "sess-beta",
            "2025-12-31T23:55:00Z",
            chat(
                "msg-replayed-copy",
                "req-replayed",
                Some(SWE_FLASH),
                "2025-12-31T23:50:00Z",
                9999,
                7777,
                0,
                0,
            ),
        ),
        (
            6,
            "sess-beta",
            "2026-01-01T00:10:00Z",
            chat(
                "msg-branch",
                "req-branch",
                Some(SWE_FLASH),
                "2026-01-01T00:10:00Z",
                900,
                400,
                100,
                0,
            ),
        ),
        (
            7,
            "sess-alpha",
            "2026-01-01T12:00:00Z",
            chat(
                "msg-mystery",
                "req-mystery",
                Some(UNPRICED),
                "2026-01-01T12:00:00Z",
                300,
                70,
                0,
                0,
            ),
        ),
        (
            8,
            "sess-alpha",
            "2026-01-02T10:00:00Z",
            chat(
                "msg-fallback",
                "req-fallback",
                None,
                "2026-01-02T10:00:00Z",
                800,
                300,
                600,
                50,
            ),
        ),
        (
            9,
            "sess-alpha",
            "2026-01-02T11:00:00Z",
            chat(
                "msg-zero",
                "req-zero",
                Some(SWE_HIGH),
                "2026-01-02T11:00:00Z",
                0,
                0,
                0,
                0,
            ),
        ),
        (
            10,
            "sess-alpha",
            "2026-01-02T12:00:00Z",
            json!({"role":"user","message_id":"msg-user","content":"not usage"}).to_string(),
        ),
    ];
    for (row_id, session_id, created_at, chat_message) in rows {
        insert_message(&db, row_id, session_id, created_at, &chat_message);
    }

    Vec::new()
}
