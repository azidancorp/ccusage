//! Persistent per-transcript cache of canonical Claude usage records.
//!
//! The cache stores pre-dedupe, pre-window, pre-timezone and pre-pricing
//! records plus the diagnostics produced by a complete read. File identity is
//! the exact discovery path (encoded losslessly), projects-root variant, size
//! and modification time. Dedupe, filtering, pricing and aggregation still run
//! on every report.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use ccusage_core::{
    CacheCreationRaw, DiagnosticsSnapshot, Speed, TimestampMs, TokenUsageRaw, usage_cache,
};
use serde::{Deserialize, Serialize};

use crate::{
    daily::CanonicalUsageRecord,
    dedupe::{DedupKey, Request},
};

/// Bump when parsing, response-key construction, or the stored shape changes.
const CACHE_VERSION: u32 = 1;
const CACHE_FILE: &str = "claude-file-events-v1.json";
const MAX_VARIANTS_PER_FILE: usize = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(super) struct FileState {
    size: u64,
    modified_secs: i64,
    modified_nanos: u32,
}

#[derive(Clone)]
pub(super) struct CachedRead {
    pub(super) records: Vec<CanonicalUsageRecord>,
    pub(super) diagnostics: DiagnosticsSnapshot,
}

fn file_state(path: &Path) -> Option<FileState> {
    let metadata = std::fs::metadata(path).ok()?;
    let modified = metadata.modified().ok()?;
    let since_epoch = modified.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(FileState {
        size: metadata.len(),
        modified_secs: since_epoch.as_secs() as i64,
        modified_nanos: since_epoch.subsec_nanos(),
    })
}

/// The file's current state, or `None` when it cannot be cached.
pub(super) fn current_state(path: &Path) -> Option<FileState> {
    cache_file().map(|_| ())?;
    file_state(path)
}

pub(super) fn lookup(
    path: &Path,
    state: FileState,
    projects_root: Option<&Path>,
) -> Option<CachedRead> {
    let key = path_key(path);
    let variant = variant_key(projects_root);
    let hit = with_store(path, |store| {
        store
            .files
            .get(&key)?
            .iter()
            .find(|entry| entry.state == state && entry.variant == variant)
            .map(|entry| entry.read.to_read())
    })??;
    #[cfg(test)]
    record_lookup(&key, true);
    Some(hit)
}

#[cfg(test)]
fn note_miss(path: &Path) {
    record_lookup(&path_key(path), false);
}

#[cfg(test)]
pub(super) fn note_lookup_miss(path: &Path) {
    note_miss(path);
}

pub(super) fn insert(
    path: &Path,
    state: FileState,
    projects_root: Option<&Path>,
    read: &CachedRead,
) {
    let variant = variant_key(projects_root);
    let _ = with_store(path, |store| {
        let entries = store.files.entry(path_key(path)).or_default();
        entries.retain(|entry| !(entry.state == state && entry.variant == variant));
        if entries.len() >= MAX_VARIANTS_PER_FILE {
            entries.remove(0);
        }
        entries.push(StoredEntry {
            state,
            variant,
            read: StoredRead::from_read(read),
        });
        store.dirty = true;
        Some(())
    });
}

/// Writes every loaded cache store changed by this run. Entries for files a
/// filtered report omitted are retained; entries for paths that no longer
/// exist are dropped when their path encoding can be decoded on this platform.
pub(super) fn flush() {
    let Some(stores) = stores() else {
        return;
    };
    let Ok(mut stores) = stores.lock() else {
        return;
    };
    for (path, store) in &mut stores.stores {
        if !store.dirty {
            continue;
        }
        store.files.retain(|file, _| {
            decode_path_key(file)
                .map(|path| path.try_exists().unwrap_or(true))
                .unwrap_or(true)
        });
        let disk = DiskCache {
            version: CACHE_VERSION,
            files: std::mem::take(&mut store.files),
        };
        if let Ok(raw) = serde_json::to_vec(&disk) {
            write_atomically(path, &raw);
        }
        store.files = disk.files;
        store.dirty = false;
    }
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

struct Stores {
    stores: HashMap<PathBuf, Store>,
}

struct Store {
    files: HashMap<String, Vec<StoredEntry>>,
    dirty: bool,
}

fn stores() -> Option<&'static Mutex<Stores>> {
    static STORES: OnceLock<Option<Mutex<Stores>>> = OnceLock::new();
    STORES
        .get_or_init(|| {
            usage_cache::enabled().then(|| {
                Mutex::new(Stores {
                    stores: HashMap::new(),
                })
            })
        })
        .as_ref()
}

fn cache_file() -> Option<PathBuf> {
    if !usage_cache::enabled() {
        return None;
    }
    #[cfg(test)]
    let _ = ccusage_core::cli::environment::Environment::current().var_os("XDG_CACHE_HOME")?;

    let root = ccusage_core::cli::environment::Environment::current()
        .var_os("XDG_CACHE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| ccusage_core::cli::home::home_dir().map(|home| home.join(".cache")))?;
    Some(root.join("ccusage").join("usage-rust").join(CACHE_FILE))
}

fn with_store<T>(
    trigger: &Path,
    operation: impl FnOnce(&mut Store) -> Option<T>,
) -> Option<Option<T>> {
    let cache = cache_file()?;
    let stores = stores()?;
    let Ok(mut stores) = stores.lock() else {
        return None;
    };
    let store = stores.stores.entry(cache.clone()).or_insert_with(|| {
        let files = std::fs::read(&cache)
            .ok()
            .and_then(|raw| serde_json::from_slice::<DiskCache>(&raw).ok())
            .filter(|disk| disk.version == CACHE_VERSION)
            .map(|disk| disk.files)
            .unwrap_or_default();
        let _ = trigger;
        Store {
            files,
            dirty: false,
        }
    });
    Some(operation(store))
}

fn variant_key(projects_root: Option<&Path>) -> String {
    projects_root.map(path_key).unwrap_or_default()
}

fn hex_encode(bytes: impl IntoIterator<Item = u8>) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let bytes = bytes.into_iter().collect::<Vec<_>>();
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0xf) as usize] as char);
    }
    out
}

fn hex_decode(text: &str) -> Option<Vec<u8>> {
    if text.len() % 2 != 0 {
        return None;
    }
    let value = |byte: u8| match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    };
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        out.push((value(pair[0])? << 4) | value(pair[1])?);
    }
    Some(out)
}

#[cfg(unix)]
fn path_key(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    hex_encode(path.as_os_str().as_bytes().iter().copied())
}

#[cfg(unix)]
fn decode_path_key(key: &str) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    hex_decode(key)
        .map(std::ffi::OsString::from_vec)
        .map(PathBuf::from)
}

#[cfg(windows)]
fn path_key(path: &Path) -> String {
    use std::os::windows::ffi::OsStrExt;
    hex_encode(path.as_os_str().encode_wide().flat_map(u16::to_le_bytes))
}

#[cfg(windows)]
fn decode_path_key(key: &str) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let bytes = hex_decode(key)?;
    if bytes.len() % 2 != 0 {
        return None;
    }
    let wide = bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect::<Vec<_>>();
    Some(PathBuf::from(std::ffi::OsString::from_wide(&wide)))
}

#[cfg(not(any(unix, windows)))]
fn path_key(path: &Path) -> String {
    hex_encode(path.to_string_lossy().as_bytes().iter().copied())
}

#[cfg(not(any(unix, windows)))]
fn decode_path_key(_key: &str) -> Option<PathBuf> {
    None
}

#[cfg(test)]
static TEST_STATS: OnceLock<Mutex<HashMap<String, (usize, usize)>>> = OnceLock::new();

#[cfg(test)]
fn record_lookup(key: &str, hit: bool) {
    let stats = TEST_STATS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut stats) = stats.lock() {
        let entry = stats.entry(key.to_owned()).or_default();
        if hit {
            entry.0 += 1;
        } else {
            entry.1 += 1;
        }
    }
}

#[cfg(test)]
pub(super) fn test_stats(path: &Path) -> (usize, usize) {
    TEST_STATS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .ok()
        .and_then(|stats| stats.get(&path_key(path)).copied())
        .unwrap_or((0, 0))
}

#[derive(Serialize, Deserialize)]
struct DiskCache {
    version: u32,
    files: HashMap<String, Vec<StoredEntry>>,
}

#[derive(Clone, Serialize, Deserialize)]
struct StoredEntry {
    state: FileState,
    variant: String,
    read: StoredRead,
}

#[derive(Clone, Serialize, Deserialize)]
struct StoredRead {
    #[serde(rename = "r", default)]
    records: Vec<StoredRecord>,
    #[serde(rename = "d", default)]
    diagnostics: DiagnosticsSnapshot,
}

impl StoredRead {
    fn from_read(read: &CachedRead) -> Self {
        Self {
            records: read.records.iter().map(StoredRecord::from_record).collect(),
            diagnostics: read.diagnostics.clone(),
        }
    }

    fn to_read(&self) -> CachedRead {
        CachedRead {
            records: self.records.iter().map(StoredRecord::to_record).collect(),
            diagnostics: self.diagnostics.clone(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct StoredRecord {
    t: i64,
    s: String,
    m: Option<String>,
    ri: Option<String>,
    rk: Option<u64>,
    cwd: Option<String>,
    tt: String,
    v: Option<String>,
    sid: Option<String>,
    cu: Option<u64>,
    rm: Option<String>,
    u: [u64; 4],
    sp: Option<u8>,
    cc: Option<[u64; 2]>,
    adv: Vec<(String, StoredUsage)>,
    sc: bool,
    ae: Option<bool>,
    rt: Option<i64>,
}

#[derive(Clone, Serialize, Deserialize)]
struct StoredUsage {
    u: [u64; 4],
    sp: Option<u8>,
    cc: Option<[u64; 2]>,
}

impl StoredUsage {
    fn from_usage(usage: TokenUsageRaw) -> Self {
        Self {
            u: [
                usage.input_tokens,
                usage.output_tokens,
                usage.cache_creation_input_tokens,
                usage.cache_read_input_tokens,
            ],
            sp: usage.speed.map(|speed| match speed {
                Speed::Standard => 0,
                Speed::Fast => 1,
            }),
            cc: usage.cache_creation.map(|creation| {
                let one_hour = creation.one_hour_tokens();
                [
                    usage.cache_creation_token_count().saturating_sub(one_hour),
                    one_hour,
                ]
            }),
        }
    }

    fn to_usage(&self) -> TokenUsageRaw {
        TokenUsageRaw {
            input_tokens: self.u[0],
            output_tokens: self.u[1],
            cache_creation_input_tokens: self.u[2],
            cache_read_input_tokens: self.u[3],
            speed: self.sp.map(|speed| match speed {
                0 => Speed::Standard,
                _ => Speed::Fast,
            }),
            cache_creation: self.cc.map(|[five_minute, one_hour]| {
                CacheCreationRaw::from_splits(five_minute, one_hour)
            }),
        }
    }
}

impl StoredRecord {
    fn from_record(record: &CanonicalUsageRecord) -> Self {
        let (request_id, response_key) = match &record.key.request {
            Request::Id(id) => (Some(id.to_string()), None),
            Request::Missing(response) => (None, response.map(std::num::NonZeroU64::get)),
        };
        Self {
            t: record.key.timestamp.as_millis(),
            s: record.key.session_id.to_string(),
            m: record.key.message_id.as_deref().map(str::to_owned),
            ri: request_id,
            rk: response_key,
            cwd: record.cwd.clone(),
            tt: record.timestamp_text.clone(),
            v: record.version.clone(),
            sid: record.session_id.clone(),
            cu: record.cost_usd.map(f64::to_bits),
            rm: record.raw_model.clone(),
            u: [
                record.usage.input_tokens,
                record.usage.output_tokens,
                record.usage.cache_creation_input_tokens,
                record.usage.cache_read_input_tokens,
            ],
            sp: record.usage.speed.map(|speed| match speed {
                Speed::Standard => 0,
                Speed::Fast => 1,
            }),
            cc: record.usage.cache_creation.map(|creation| {
                let one_hour = creation.one_hour_tokens();
                [
                    record
                        .usage
                        .cache_creation_token_count()
                        .saturating_sub(one_hour),
                    one_hour,
                ]
            }),
            adv: record
                .advisors
                .iter()
                .map(|advisor| (advisor.0.clone(), StoredUsage::from_usage(advisor.1)))
                .collect(),
            sc: record.is_sidechain,
            ae: record.is_api_error_message,
            rt: record.usage_limit_reset_time.map(TimestampMs::as_millis),
        }
    }

    fn to_record(&self) -> CanonicalUsageRecord {
        let usage = TokenUsageRaw {
            input_tokens: self.u[0],
            output_tokens: self.u[1],
            cache_creation_input_tokens: self.u[2],
            cache_read_input_tokens: self.u[3],
            speed: self.sp.map(|speed| match speed {
                0 => Speed::Standard,
                _ => Speed::Fast,
            }),
            cache_creation: self.cc.map(|[five_minute, one_hour]| {
                CacheCreationRaw::from_splits(five_minute, one_hour)
            }),
        };
        CanonicalUsageRecord {
            key: DedupKey {
                timestamp: TimestampMs::from_millis(self.t),
                session_id: std::sync::Arc::from(self.s.as_str()),
                message_id: self.m.clone().map(String::into_boxed_str),
                request: Request::new(self.ri.clone(), self.rk.and_then(std::num::NonZeroU64::new)),
            },
            cwd: self.cwd.clone(),
            timestamp_text: self.tt.clone(),
            version: self.v.clone(),
            session_id: self.sid.clone(),
            cost_usd: self.cu.map(f64::from_bits),
            raw_model: self.rm.clone(),
            usage,
            advisors: self
                .adv
                .iter()
                .map(|(model, usage)| (model.clone(), usage.to_usage()))
                .collect(),
            is_sidechain: self.sc,
            is_api_error_message: self.ae,
            usage_limit_reset_time: self.rt.map(TimestampMs::from_millis),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn unix_path_keys_preserve_invalid_utf8_distinctions() {
        use std::os::unix::ffi::OsStringExt;

        let one = PathBuf::from(std::ffi::OsString::from_vec(b"project-\xff".to_vec()));
        let two = PathBuf::from(std::ffi::OsString::from_vec(b"project-\xfe".to_vec()));
        assert_ne!(path_key(&one), path_key(&two));
        assert_eq!(decode_path_key(&path_key(&one)), Some(one));
    }
}
