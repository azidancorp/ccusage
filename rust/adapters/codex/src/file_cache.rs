//! Personal: persistent per-rollout cache of parsed usage events.
//!
//! Reading and decompressing rollouts dominates Codex report time, while the
//! usage they yield is small. Each read of a file is cached under the file's
//! size and modification time plus a fingerprint of every input that shapes
//! the read (sessions directory, fork-replay inputs, metadata and compaction
//! modes), so a hit replays exactly the events, metadata, compaction history
//! and diagnostics the uncached read would produce. Dedupe, replay
//! settlement, grouping and pricing still run on every report.
//!
//! The cache lives in `$XDG_CACHE_HOME/ccusage/usage-rust` (see
//! `ccusage_adapter_common::cache::usage_cache_path`). Bump
//! [`CACHE_VERSION`] whenever the parser's output for a file can change.

use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
    path::Path,
    sync::{Mutex, OnceLock},
};

use ccusage_adapter_common::cache::{FileState, file_state, usage_cache_path};
use serde::{Deserialize, Serialize};

use crate::{
    CodexServiceTier, TimestampMs, parser::CodexForkReplay, replay::CodexSessionMetadata,
    types::CodexTokenUsageEvent,
};

/// Bump when parser output, replay filtering or the stored shape changes.
const CACHE_VERSION: u32 = 2;
const CACHE_FILE: &str = "codex-file-events-personal-v2.json";
/// Distinct reads kept per file (plain, metadata, replayed, compaction history).
const MAX_VARIANTS_PER_FILE: usize = 6;

/// What one read of a rollout produced.
#[derive(Clone, Default)]
pub(super) struct CachedRead {
    pub(super) events: Vec<CodexTokenUsageEvent>,
    pub(super) metadata: CodexSessionMetadata,
    pub(super) compactions: Vec<(String, Option<TimestampMs>)>,
    pub(super) diagnostics: ccusage_core::DiagnosticsSnapshot,
    pub(super) opened: bool,
}

/// Fingerprint of everything besides the file contents that shapes a read.
pub(super) fn variant(
    sessions_dir: &Path,
    fork_replay: Option<&CodexForkReplay<'_>>,
    compaction_history: bool,
    first_line: Option<bool>,
) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    CACHE_VERSION.hash(&mut hasher);
    sessions_dir.hash(&mut hasher);
    compaction_history.hash(&mut hasher);
    first_line.hash(&mut hasher);
    match fork_replay {
        None => 0_u8.hash(&mut hasher),
        Some(replay) => {
            1_u8.hash(&mut hasher);
            replay.parent_usage.hash(&mut hasher);
            replay.missing_parent.hash(&mut hasher);
            replay.child_id.hash(&mut hasher);
            replay.ends_at_usage_record.hash(&mut hasher);
        }
    }
    hasher.finish()
}

/// The file's current state, or `None` when it cannot be cached.
pub(super) fn current_state(path: &Path) -> Option<FileState> {
    store().map(|_| ())?;
    file_state(path)
}

/// Logged model names in cached reads of `files`, or `None` when any file has
/// no cached read. Used only as a conservative pricing-shape validation input.
pub(super) fn cached_logged_models(files: &[std::path::PathBuf]) -> Option<Vec<String>> {
    let store = store()?;
    let store = store.lock().ok()?;
    let mut models = std::collections::BTreeSet::new();
    for path in files {
        models.extend(store.logged_models.get(&key(path))?.iter().cloned());
    }
    Some(models.into_iter().collect())
}

pub(super) fn lookup(path: &Path, state: FileState, variant: u64) -> Option<CachedRead> {
    let store = store()?;
    let store = store.lock().ok()?;
    store
        .files
        .get(&key(path))?
        .iter()
        .find(|entry| entry.state == state && entry.variant == variant)
        .map(|entry| entry.read.to_read())
}

pub(super) fn insert(path: &Path, state: FileState, variant: u64, read: &CachedRead) {
    let Some(store) = store() else {
        return;
    };
    let Ok(mut store) = store.lock() else {
        return;
    };
    let entries = store.files.entry(key(path)).or_default();
    entries.retain(|entry| entry.state == state && entry.variant != variant);
    if entries.len() >= MAX_VARIANTS_PER_FILE {
        entries.remove(0);
    }
    entries.push(StoredEntry {
        state,
        variant,
        read: StoredRead::from_read(read),
    });
    store
        .logged_models
        .entry(key(path))
        .or_default()
        .extend(read.events.iter().map(|event| event.model.clone()));
    store.dirty = true;
}

/// Writes the cache when this run changed it. Entries for files that no
/// longer exist are dropped; files a bounded report skipped are kept.
pub(super) fn flush() {
    let Some(store) = store() else {
        return;
    };
    let Ok(mut store) = store.lock() else {
        return;
    };
    if !store.dirty {
        return;
    }
    let Some(path) = usage_cache_path(CACHE_FILE) else {
        return;
    };
    store
        .files
        .retain(|file, _| Path::new(file).try_exists().unwrap_or(true));
    let disk = DiskCache {
        version: CACHE_VERSION,
        files: std::mem::take(&mut store.files),
        logged_models: std::mem::take(&mut store.logged_models),
    };
    if let Ok(raw) = serde_json::to_vec(&disk) {
        write_atomically(&path, &raw);
    }
    store.files = disk.files;
    store.logged_models = disk.logged_models;
    store.dirty = false;
}

fn write_atomically(path: &Path, raw: &[u8]) {
    let Some(parent) = path.parent() else {
        return;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return;
    }
    let temporary = parent.join(format!(
        ".{}.{}.tmp",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("cache"),
        std::process::id()
    ));
    if std::fs::write(&temporary, raw).is_ok() && std::fs::rename(&temporary, path).is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
}

fn key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

struct Store {
    files: HashMap<String, Vec<StoredEntry>>,
    logged_models: HashMap<String, std::collections::BTreeSet<String>>,
    dirty: bool,
}

/// `None` when no cache directory is available (tests without
/// `XDG_CACHE_HOME`, or no home directory).
fn store() -> Option<&'static Mutex<Store>> {
    static STORE: OnceLock<Option<Mutex<Store>>> = OnceLock::new();
    STORE
        .get_or_init(|| {
            let path = usage_cache_path(CACHE_FILE)?;
            let (files, logged_models) = std::fs::read(&path)
                .ok()
                .and_then(|raw| serde_json::from_slice::<DiskCache>(&raw).ok())
                .filter(|disk| disk.version == CACHE_VERSION)
                .map(|disk| (disk.files, disk.logged_models))
                .unwrap_or_default();
            Some(Mutex::new(Store {
                files,
                logged_models,
                dirty: false,
            }))
        })
        .as_ref()
}

#[derive(Serialize, Deserialize)]
struct DiskCache {
    version: u32,
    files: HashMap<String, Vec<StoredEntry>>,
    #[serde(default)]
    logged_models: HashMap<String, std::collections::BTreeSet<String>>,
}

#[derive(Clone, Serialize, Deserialize)]
struct StoredEntry {
    state: FileState,
    variant: u64,
    read: StoredRead,
}

#[derive(Clone, Serialize, Deserialize)]
struct StoredRead {
    #[serde(rename = "e")]
    events: Vec<StoredEvent>,
    #[serde(rename = "m")]
    metadata: StoredMetadata,
    #[serde(rename = "c", default)]
    compactions: Vec<(String, Option<i64>)>,
    #[serde(rename = "d", default)]
    diagnostics: ccusage_core::DiagnosticsSnapshot,
    #[serde(rename = "o")]
    opened: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct StoredEvent {
    s: String,
    r: Option<String>,
    rr: Option<String>,
    t: i64,
    a: String,
    m: String,
    u: [u64; 6],
    f: bool,
    k: Option<u8>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct StoredMetadata {
    meta: bool,
    id: Option<String>,
    parent: Option<String>,
    lineage: Option<String>,
    t: Option<i64>,
    spawned: bool,
}

impl StoredRead {
    fn from_read(read: &CachedRead) -> Self {
        let parts = read.metadata.to_parts();
        Self {
            events: read.events.iter().map(StoredEvent::from_event).collect(),
            metadata: StoredMetadata {
                meta: parts.0,
                id: parts.1,
                parent: parts.2,
                lineage: parts.3,
                t: parts.4.map(TimestampMs::as_millis),
                spawned: parts.5,
            },
            compactions: read
                .compactions
                .iter()
                .map(|(id, at)| (id.clone(), at.map(TimestampMs::as_millis)))
                .collect(),
            diagnostics: read.diagnostics.clone(),
            opened: read.opened,
        }
    }

    fn to_read(&self) -> CachedRead {
        let m = &self.metadata;
        CachedRead {
            events: self.events.iter().map(StoredEvent::to_event).collect(),
            metadata: CodexSessionMetadata::from_parts((
                m.meta,
                m.id.clone(),
                m.parent.clone(),
                m.lineage.clone(),
                m.t.map(TimestampMs::from_millis),
                m.spawned,
            )),
            compactions: self
                .compactions
                .iter()
                .map(|(id, at)| (id.clone(), at.map(TimestampMs::from_millis)))
                .collect(),
            diagnostics: self.diagnostics.clone(),
            opened: self.opened,
        }
    }
}

impl StoredEvent {
    fn from_event(event: &CodexTokenUsageEvent) -> Self {
        Self {
            s: event.session_id.clone(),
            r: event.response_id.clone(),
            rr: event.record_response_id.as_deref().map(str::to_string),
            t: event.timestamp.as_millis(),
            a: event.last_activity.clone(),
            m: event.model.clone(),
            u: [
                event.input_tokens,
                event.cached_input_tokens,
                event.cache_creation_tokens,
                event.output_tokens,
                event.reasoning_output_tokens,
                event.total_tokens,
            ],
            f: event.is_fallback_model,
            k: event.service_tier.map(|tier| match tier {
                CodexServiceTier::Standard => 0,
                CodexServiceTier::Fast => 1,
                CodexServiceTier::Flex => 2,
                CodexServiceTier::Ultrafast => 3,
            }),
        }
    }

    fn to_event(&self) -> CodexTokenUsageEvent {
        CodexTokenUsageEvent {
            session_id: self.s.clone(),
            response_id: self.r.clone(),
            record_response_id: self.rr.as_deref().map(std::sync::Arc::from),
            timestamp: TimestampMs::from_millis(self.t),
            last_activity: self.a.clone(),
            model: self.m.clone(),
            input_tokens: self.u[0],
            cached_input_tokens: self.u[1],
            cache_creation_tokens: self.u[2],
            output_tokens: self.u[3],
            reasoning_output_tokens: self.u[4],
            total_tokens: self.u[5],
            is_fallback_model: self.f,
            service_tier: self.k.map(|tier| match tier {
                0 => CodexServiceTier::Standard,
                1 => CodexServiceTier::Fast,
                2 => CodexServiceTier::Flex,
                _ => CodexServiceTier::Ultrafast,
            }),
        }
    }
}
