//! Personal: row-level reuse for large OpenCode v2 databases.
//!
//! The whole-result cache in `ccusage_adapter_common` is intentionally exact-state:
//! a WAL append or checkpoint makes it miss. This module is the next tier. It does
//! not trust file growth, rowids, sequence numbers, or timestamps as high-water
//! marks. Every run scans narrow row metadata and reuses a row only when its full
//! mutation fingerprint is unchanged. Payloads whose fingerprints differ are read
//! and parsed again, so ordinary streaming edits, deletes, reverts, checkpoints,
//! and writes to unrelated tables fall back to the correct rows instead of
//! invalidating the whole database.

use std::{
    collections::BTreeMap,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
};

use ccusage_adapter_common::cache::{file_state, usage_cache_path};
use ccusage_core::{
    CacheCreationRaw, LoadedEntry, SkipKind, Speed, TimestampMs, TokenUsageRaw,
    cli::{IsoDate, SharedArgs, environment::Environment},
};
use serde::{Deserialize, Serialize};

use super::LinkedEntry;
use super::session_messages::{RowOutcome, SessionMessageMeta};
use crate::parser::SessionMessageKind;

const INCREMENTAL_CACHE_VERSION: u32 = 1;
const INCREMENTAL_CACHE_DISCRIMINATOR: &str = "opencode-v2-rows-personal-v1";

#[cfg(test)]
pub(crate) static PAYLOAD_FETCHES: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

#[cfg(test)]
pub(crate) fn reset_payload_fetches() {
    PAYLOAD_FETCHES.store(0, std::sync::atomic::Ordering::Relaxed);
}

#[cfg(not(test))]
pub(crate) fn count_payload_fetch() {}

#[cfg(test)]
pub(crate) fn count_payload_fetch() {
    PAYLOAD_FETCHES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) struct IncrementalCache {
    path: PathBuf,
    namespace: String,
    rows: BTreeMap<String, CachedRow>,
    dirty: bool,
}

impl IncrementalCache {
    pub(crate) fn open(shared: &SharedArgs, db_path: &Path) -> Option<Self> {
        let path = cache_path(shared)?;
        let namespace = database_namespace(db_path)?;
        let rows = fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<CacheFile>(&raw).ok())
            .filter(|cache| cache.version == INCREMENTAL_CACHE_VERSION)
            .map(|cache| cache.rows)
            .unwrap_or_default();
        Some(Self {
            path,
            namespace,
            rows,
            dirty: false,
        })
    }

    pub(crate) fn get(&self, meta: &SessionMessageMeta) -> Option<RowOutcome> {
        if meta.updated.is_none() {
            return None;
        }
        let key = self.key(meta);
        let row = self.rows.get(&key)?;
        (row.fingerprint == fingerprint(meta)).then(|| row.outcome.to_outcome())
    }

    pub(crate) fn insert(&mut self, meta: &SessionMessageMeta, outcome: &RowOutcome) {
        if meta.updated.is_none() || matches!(outcome, RowOutcome::Unreadable) {
            return;
        }
        self.rows.insert(
            self.key(meta),
            CachedRow {
                fingerprint: fingerprint(meta),
                outcome: CachedOutcome::from_outcome(outcome),
            },
        );
        self.dirty = true;
    }

    fn key(&self, meta: &SessionMessageMeta) -> String {
        format!("{}|{}", self.namespace, meta.id)
    }

    pub(crate) fn finish(self) {
        if !self.dirty {
            return;
        }
        let cache = CacheFile {
            version: INCREMENTAL_CACHE_VERSION,
            rows: self.rows,
        };
        let Ok(raw) = serde_json::to_vec(&cache) else {
            return;
        };
        let Some(parent) = self.path.parent() else {
            return;
        };
        if fs::create_dir_all(parent).is_err() {
            return;
        }
        let temporary = self.path.with_extension("json.tmp");
        if fs::write(&temporary, raw).is_ok() {
            let _ = fs::rename(&temporary, &self.path);
        } else {
            let _ = fs::remove_file(&temporary);
        }
    }
}

#[derive(Serialize, Deserialize)]
struct CacheFile {
    version: u32,
    rows: BTreeMap<String, CachedRow>,
}

#[derive(Serialize, Deserialize)]
struct CachedRow {
    fingerprint: String,
    outcome: CachedOutcome,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "camelCase")]
enum CachedOutcome {
    Entry {
        compaction: bool,
        entry: CachedEntry,
    },
    Skipped,
    MissingTimestamp,
    Decode {
        kind: String,
        detail: String,
    },
}

impl CachedOutcome {
    fn from_outcome(outcome: &RowOutcome) -> Self {
        match outcome {
            RowOutcome::Entry(kind, linked) => Self::Entry {
                compaction: *kind == SessionMessageKind::Compaction,
                entry: CachedEntry::from_linked(linked),
            },
            RowOutcome::Skipped => Self::Skipped,
            RowOutcome::Unreadable => unreachable!(),
            RowOutcome::MissingTimestamp => Self::MissingTimestamp,
            RowOutcome::Decode(kind, detail) => Self::Decode {
                kind: skip_kind_name(*kind).to_string(),
                detail: detail.clone(),
            },
        }
    }

    fn to_outcome(&self) -> RowOutcome {
        match self {
            Self::Entry { compaction, entry } => RowOutcome::Entry(
                if *compaction {
                    SessionMessageKind::Compaction
                } else {
                    SessionMessageKind::Assistant
                },
                Box::new(entry.clone().into_linked()),
            ),
            Self::Skipped => RowOutcome::Skipped,
            Self::MissingTimestamp => RowOutcome::MissingTimestamp,
            Self::Decode { kind, detail } => RowOutcome::Decode(
                skip_kind(kind).unwrap_or(SkipKind::InvalidData),
                detail.clone(),
            ),
        }
    }
}

fn skip_kind_name(kind: SkipKind) -> &'static str {
    match kind {
        SkipKind::Unreadable => "unreadable",
        SkipKind::ReadInterrupted => "readInterrupted",
        SkipKind::UndecodedUsage => "undecodedUsage",
        SkipKind::InvalidTimestamp => "invalidTimestamp",
        SkipKind::Invariant => "invariant",
        SkipKind::InvalidData => "invalidData",
        SkipKind::UnreadableForkParent => "unreadableForkParent",
        SkipKind::MissingForkParent => "missingForkParent",
    }
}

fn skip_kind(name: &str) -> Option<SkipKind> {
    Some(match name {
        "unreadable" => SkipKind::Unreadable,
        "readInterrupted" => SkipKind::ReadInterrupted,
        "undecodedUsage" => SkipKind::UndecodedUsage,
        "invalidTimestamp" => SkipKind::InvalidTimestamp,
        "invariant" => SkipKind::Invariant,
        "invalidData" => SkipKind::InvalidData,
        "unreadableForkParent" => SkipKind::UnreadableForkParent,
        "missingForkParent" => SkipKind::MissingForkParent,
        _ => return None,
    })
}

fn fingerprint(meta: &SessionMessageMeta) -> String {
    format!(
        "{}|{}|{}|{}|{}|{}",
        meta.id,
        meta.session_id,
        meta.kind.as_str(),
        meta.created
            .map_or_else(|| "null".into(), |value| value.to_string()),
        meta.seq
            .map_or_else(|| "null".into(), |value| value.to_string()),
        meta.updated
            .map_or_else(|| "null".into(), |value| value.to_string()),
    )
}

fn database_namespace(path: &Path) -> Option<String> {
    let metadata = fs::metadata(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        return Some(format!(
            "{}|{}|{}",
            path.display(),
            metadata.dev(),
            metadata.ino()
        ));
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        Some(path.display().to_string())
    }
}

fn cache_path(shared: &SharedArgs) -> Option<PathBuf> {
    let key = hash_text(&format!(
        "discriminator={INCREMENTAL_CACHE_DISCRIMINATOR}\n{}\n{}",
        stable_shared_options(shared),
        pricing_inputs(shared).join("\n")
    ));
    usage_cache_path(&format!("opencode-incremental-{key}.json"))
}

fn stable_shared_options(shared: &SharedArgs) -> String {
    let model_aliases = Environment::current().var_os("CCUSAGE_MODEL_ALIASES");
    let timezone = ccusage_core::resolve_tz(shared.timezone.as_ref())
        .iana_name()
        .unwrap_or("system-unknown")
        .to_string();
    format!(
        "mode={:?}\noffline={}\nno_cost={}\nsince={:?}\nuntil={:?}\ntimezone={timezone:?}\npricing_overrides={:?}\nmodel_aliases={model_aliases:?}\nproject={:?}",
        shared.mode,
        shared.offline,
        shared.no_cost,
        shared.since,
        shared.until,
        shared.pricing_overrides,
        shared.project,
    )
}

fn pricing_inputs(shared: &SharedArgs) -> Vec<String> {
    let mut values = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(state) = file_state(&exe)
    {
        values.push(format!(
            "exe|{}|{}|{}",
            state.size, state.modified_secs, state.modified_nanos
        ));
    }
    if !shared.offline
        && let Some(pricing_dir) = usage_cache_path("pricing-marker")
            .as_deref()
            .and_then(Path::parent)
            .and_then(Path::parent)
            .map(|dir| dir.join("pricing"))
        && let Ok(entries) = fs::read_dir(pricing_dir)
    {
        for entry in entries.flatten() {
            if let Some(state) = file_state(&entry.path()) {
                values.push(format!(
                    "pricing|{}|{}|{}|{}",
                    entry.path().display(),
                    state.size,
                    state.modified_secs,
                    state.modified_nanos
                ));
            }
        }
    }
    values
}

fn hash_text(value: &str) -> String {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

#[derive(Clone, Serialize, Deserialize)]
struct CachedEntry {
    u: [u64; 4],
    speed: Option<bool>,
    cc: Option<[u64; 2]>,
    message_id: Option<String>,
    version: Option<String>,
    recorded_cost: Option<u64>,
    t: i64,
    date: (i32, u32, u32),
    project: String,
    session_id: String,
    project_path: String,
    cwd: Option<String>,
    cost: u64,
    extra_total_tokens: u64,
    credits: Option<u64>,
    message_count: Option<u64>,
    model: Option<String>,
    reset: Option<i64>,
    missing_pricing_model: Option<String>,
    estimated_pricing: bool,
    stored_cost: Option<u64>,
    linked: Option<String>,
}

impl CachedEntry {
    fn from_linked((entry, linked): &LinkedEntry) -> Self {
        let usage = &entry.usage;
        Self {
            u: [
                usage.input_tokens,
                usage.output_tokens,
                usage.cache_creation_input_tokens,
                usage.cache_read_input_tokens,
            ],
            speed: usage.speed.map(|speed| matches!(speed, Speed::Fast)),
            cc: usage.cache_creation.map(|split| {
                let one_hour = split.one_hour_tokens();
                let total = TokenUsageRaw {
                    cache_creation: Some(split),
                    ..TokenUsageRaw::default()
                }
                .cache_creation_token_count();
                [total.saturating_sub(one_hour), one_hour]
            }),
            message_id: entry.message_id.clone(),
            version: entry.version.clone(),
            recorded_cost: entry.recorded_cost.map(f64::to_bits),
            t: entry.timestamp.as_millis(),
            date: entry.date.parts(),
            project: entry.project.to_string(),
            session_id: entry.session_id.to_string(),
            project_path: entry.project_path.to_string(),
            cwd: entry.cwd.as_deref().map(str::to_string),
            cost: entry.cost.to_bits(),
            extra_total_tokens: entry.extra_total_tokens,
            credits: entry.credits.map(f64::to_bits),
            message_count: entry.message_count,
            model: entry.model.clone(),
            reset: entry.usage_limit_reset_time.map(TimestampMs::as_millis),
            missing_pricing_model: entry.missing_pricing_model.clone(),
            estimated_pricing: entry.estimated_pricing,
            stored_cost: entry.stored_cost.map(f64::to_bits),
            linked: linked.as_deref().map(str::to_string),
        }
    }

    fn into_linked(self) -> LinkedEntry {
        let entry = LoadedEntry {
            usage: TokenUsageRaw {
                input_tokens: self.u[0],
                output_tokens: self.u[1],
                cache_creation_input_tokens: self.u[2],
                cache_read_input_tokens: self.u[3],
                speed: self
                    .speed
                    .map(|fast| if fast { Speed::Fast } else { Speed::Standard }),
                cache_creation: self
                    .cc
                    .map(|[five, one]| CacheCreationRaw::from_splits(five, one)),
            },
            message_id: self.message_id,
            version: self.version,
            recorded_cost: self.recorded_cost.map(f64::from_bits),
            timestamp: TimestampMs::from_millis(self.t),
            date: IsoDate::from_ymd(self.date.0, self.date.1, self.date.2)
                .unwrap_or_else(|| IsoDate::from_epoch_days(0)),
            project: self.project.into(),
            session_id: self.session_id.into(),
            project_path: self.project_path.into(),
            cwd: self.cwd.map(Into::into),
            cost: f64::from_bits(self.cost),
            extra_total_tokens: self.extra_total_tokens,
            credits: self.credits.map(f64::from_bits),
            message_count: self.message_count,
            model: self.model,
            usage_limit_reset_time: self.reset.map(TimestampMs::from_millis),
            missing_pricing_model: self.missing_pricing_model,
            estimated_pricing: self.estimated_pricing,
            stored_cost: self.stored_cost.map(f64::from_bits),
        };
        (entry, self.linked.map(Into::into))
    }
}
