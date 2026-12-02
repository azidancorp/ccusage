use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use ccusage_adapter_common::cache::{FileState, file_state, usage_cache_path};
use ccusage_core::{DiagnosticsSnapshot, TimestampMs};
use serde::{Deserialize, Serialize};

use crate::parser::{KimiWireModel, KimiWireUsage};

// NOTE(2026-12-02): Cached usage is wire-level, so path, workspace, and configured-model inputs resolve after lookup instead of joining the cache variant. File trust is size plus mtime.
// Bump CACHE_VERSION and CACHE_FILE together when wire parsing or the stored shape changes; resolution-only changes do not require a bump.
const CACHE_VERSION: u32 = 1;
const CACHE_FILE: &str = "kimi-file-usage-v1.json";

pub(super) struct CachedRead {
    pub(super) usage: Vec<KimiWireUsage>,
    pub(super) diagnostics: DiagnosticsSnapshot,
}

pub(super) fn current_state(path: &Path) -> Option<FileState> {
    cache_file().map(|_| ())?;
    file_state(path)
}

pub(super) fn lookup(path: &Path, state: FileState) -> Option<CachedRead> {
    let key = path_key(path);
    with_store(|store| {
        store
            .files
            .get(&key)
            .filter(|entry| entry.state == state)
            .map(|entry| entry.read.to_read())
    })
    .flatten()
}

pub(super) fn insert(path: &Path, state: FileState, read: &CachedRead) {
    let _ = with_store(|store| {
        store.files.insert(
            path_key(path),
            StoredEntry {
                state,
                read: StoredRead::from_read(read),
            },
        );
        store.dirty = true;
    });
}

pub(super) fn flush() {
    let Some(stores) = stores() else {
        return;
    };
    let Ok(mut stores) = stores.lock() else {
        return;
    };
    for (path, store) in &mut stores.stores {
        let entries_before = store.files.len();
        store.files.retain(|file, _| {
            decode_path_key(file)
                .map(|path| path.try_exists().unwrap_or(true))
                .unwrap_or(true)
        });
        if !store.dirty && store.files.len() == entries_before {
            continue;
        }
        let disk = DiskCache {
            version: CACHE_VERSION,
            files: std::mem::take(&mut store.files),
        };
        let written = serde_json::to_vec(&disk)
            .map(|raw| write_atomically(path, &raw))
            .unwrap_or(false);
        store.files = disk.files;
        store.dirty = !written;
    }
}

fn write_atomically(path: &Path, raw: &[u8]) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    if std::fs::create_dir_all(parent).is_err() {
        return false;
    }
    let temporary = parent.join(format!(
        ".{}.{}.tmp",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("cache"),
        std::process::id()
    ));
    if std::fs::write(&temporary, raw).is_err() {
        let _ = std::fs::remove_file(&temporary);
        return false;
    }
    if std::fs::rename(&temporary, path).is_ok() {
        return true;
    }
    let _ = std::fs::remove_file(&temporary);
    false
}

struct Stores {
    stores: HashMap<PathBuf, Store>,
}

struct Store {
    files: HashMap<String, StoredEntry>,
    dirty: bool,
}

fn stores() -> Option<&'static Mutex<Stores>> {
    static STORES: OnceLock<Option<Mutex<Stores>>> = OnceLock::new();
    STORES
        .get_or_init(|| {
            usage_cache_path(CACHE_FILE).map(|_| {
                Mutex::new(Stores {
                    stores: HashMap::new(),
                })
            })
        })
        .as_ref()
}

fn cache_file() -> Option<PathBuf> {
    usage_cache_path(CACHE_FILE)
}

fn with_store<T>(operation: impl FnOnce(&mut Store) -> T) -> Option<T> {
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
        Store {
            files,
            dirty: false,
        }
    });
    Some(operation(store))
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
    let (pairs, _) = bytes.as_chunks::<2>();
    for pair in pairs {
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

#[derive(Serialize, Deserialize)]
struct DiskCache {
    version: u32,
    files: HashMap<String, StoredEntry>,
}

#[derive(Clone, Serialize, Deserialize)]
struct StoredEntry {
    state: FileState,
    read: StoredRead,
}

#[derive(Clone, Serialize, Deserialize)]
struct StoredRead {
    #[serde(rename = "u", default)]
    usage: Vec<StoredUsage>,
    #[serde(rename = "d", default)]
    diagnostics: DiagnosticsSnapshot,
}

#[derive(Clone, Serialize, Deserialize)]
struct StoredUsage {
    t: i64,
    m: StoredModel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    s: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    u: [u64; 5],
}

#[derive(Clone, Serialize, Deserialize)]
enum StoredModel {
    #[serde(rename = "c")]
    Configured,
    #[serde(rename = "k")]
    Known { m: String, lm: Option<String> },
}

impl StoredRead {
    fn from_read(read: &CachedRead) -> Self {
        Self {
            usage: read.usage.iter().map(StoredUsage::from_usage).collect(),
            diagnostics: read.diagnostics.clone(),
        }
    }

    fn to_read(&self) -> CachedRead {
        CachedRead {
            usage: self.usage.iter().map(StoredUsage::to_usage).collect(),
            diagnostics: self.diagnostics.clone(),
        }
    }
}

impl StoredUsage {
    fn from_usage(usage: &KimiWireUsage) -> Self {
        Self {
            t: usage.timestamp.as_millis(),
            m: StoredModel::from_model(&usage.model),
            s: usage.child_stream.clone(),
            id: usage.message_id.clone(),
            u: [
                usage.input_tokens,
                usage.output_tokens,
                usage.cache_creation_tokens,
                usage.cache_read_tokens,
                usage.report_remainder,
            ],
        }
    }

    fn to_usage(&self) -> KimiWireUsage {
        KimiWireUsage {
            timestamp: TimestampMs::from_millis(self.t),
            model: self.m.to_model(),
            child_stream: self.s.clone(),
            message_id: self.id.clone(),
            input_tokens: self.u[0],
            output_tokens: self.u[1],
            cache_creation_tokens: self.u[2],
            cache_read_tokens: self.u[3],
            report_remainder: self.u[4],
        }
    }
}

impl StoredModel {
    fn from_model(model: &KimiWireModel) -> Self {
        match model {
            KimiWireModel::Configured => Self::Configured,
            KimiWireModel::Known {
                model,
                logged_model,
            } => Self::Known {
                m: model.clone(),
                lm: logged_model.clone(),
            },
        }
    }

    fn to_model(&self) -> KimiWireModel {
        match self {
            Self::Configured => KimiWireModel::Configured,
            Self::Known { m, lm } => KimiWireModel::Known {
                model: m.clone(),
                logged_model: lm.clone(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stored_usage_round_trips_wire_usage() {
        let configured = KimiWireUsage {
            timestamp: TimestampMs::from_millis(1_770_983_427_123),
            model: KimiWireModel::Configured,
            child_stream: Some("subagent:agent-1".to_string()),
            message_id: Some("message-1".to_string()),
            input_tokens: 100,
            output_tokens: 50,
            cache_creation_tokens: 20,
            cache_read_tokens: 10,
            report_remainder: 7,
        };
        let known = KimiWireUsage {
            model: KimiWireModel::Known {
                model: "kimi-for-coding".to_string(),
                logged_model: Some("kimi-code/kimi-for-coding".to_string()),
            },
            child_stream: None,
            message_id: None,
            ..configured.clone()
        };

        for usage in [configured, known] {
            let stored = StoredUsage::from_usage(&usage);
            let json = serde_json::to_value(&stored).unwrap();
            let decoded = serde_json::from_value::<StoredUsage>(json).unwrap();
            assert_eq!(decoded.to_usage(), usage);
        }
    }

    #[cfg(unix)]
    #[test]
    fn unix_path_keys_preserve_invalid_utf8_distinctions() {
        use std::os::unix::ffi::OsStringExt;

        let one = PathBuf::from(std::ffi::OsString::from_vec(b"root-\xff".to_vec()));
        let two = PathBuf::from(std::ffi::OsString::from_vec(b"root-\xfe".to_vec()));
        assert_ne!(path_key(&one), path_key(&two));
        assert_eq!(decode_path_key(&path_key(&one)), Some(one));
    }
}
