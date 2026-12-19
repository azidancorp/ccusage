use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

use ccusage_adapter_common::cache::{FileState, file_state, usage_cache_path};
use ccusage_core::DiagnosticsSnapshot;
use serde::{Deserialize, Serialize};

use crate::parser::{
    ParentSession, PiCanonicalSession, PiCanonicalUsage, PiEntryLinks, PiSessionHeader,
    UsageCarrier,
};

const CACHE_VERSION: u32 = 3;
const CACHE_FILE: &str = "pi-file-events-v3.json";
const MAX_VARIANTS_PER_FILE: usize = 8;

pub(crate) struct CachedRead {
    pub(crate) session: PiCanonicalSession,
    pub(crate) diagnostics: DiagnosticsSnapshot,
}

pub(crate) fn variant_key(store_root: &Path, store_name: &str, discovery_path: &Path) -> String {
    format!(
        "{}\n{store_name}\n{}",
        discovery_path_key(store_root),
        discovery_path_key(discovery_path)
    )
}

pub(crate) fn current_state(path: &Path) -> Option<FileState> {
    cache_file().map(|_| ())?;
    file_state(path)
}

pub(crate) fn lookup(path: &Path, state: FileState, variant: &str) -> Option<CachedRead> {
    let key = path_key(path);
    with_store(|store| {
        store
            .files
            .get(&key)?
            .iter()
            .find(|entry| entry.state == state && entry.variant == variant)
            .map(|entry| entry.read.to_read())
    })
    .flatten()
}

pub(crate) fn insert(path: &Path, state: FileState, variant: String, read: &CachedRead) {
    let _ = with_store(|store| {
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
    });
}

pub(crate) fn flush() {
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
    if std::fs::write(&temporary, raw).is_ok() {
        if std::fs::rename(&temporary, path).is_err() {
            let _ = std::fs::remove_file(&temporary);
        }
    } else {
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
    for pair in bytes.as_chunks::<2>().0 {
        out.push((value(pair[0])? << 4) | value(pair[1])?);
    }
    Some(out)
}

fn absolute_path(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(unix)]
fn path_key(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    hex_encode(absolute_path(path).as_os_str().as_bytes().iter().copied())
}

#[cfg(unix)]
fn discovery_path_key(path: &Path) -> String {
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
    hex_encode(
        absolute_path(path)
            .as_os_str()
            .encode_wide()
            .flat_map(u16::to_le_bytes),
    )
}

#[cfg(windows)]
fn discovery_path_key(path: &Path) -> String {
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
    hex_encode(
        absolute_path(path)
            .to_string_lossy()
            .as_bytes()
            .iter()
            .copied(),
    )
}

#[cfg(not(any(unix, windows)))]
fn discovery_path_key(path: &Path) -> String {
    hex_encode(path.to_string_lossy().as_bytes().iter().copied())
}

#[cfg(not(any(unix, windows)))]
fn decode_path_key(_key: &str) -> Option<PathBuf> {
    None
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
    #[serde(rename = "h", default)]
    header: Option<StoredHeader>,
    #[serde(rename = "u", default)]
    usage: Vec<StoredUsage>,
    #[serde(rename = "b", default)]
    inherited_usage_boundary: usize,
    #[serde(rename = "l", default)]
    entry_links: StoredEntryLinks,
    #[serde(rename = "d", default)]
    diagnostics: DiagnosticsSnapshot,
}

#[derive(Clone, Serialize, Deserialize)]
struct StoredHeader {
    #[serde(rename = "c")]
    cwd: Option<String>,
    #[serde(rename = "s")]
    session_id: Option<String>,
    #[serde(rename = "i")]
    inherited_through_entry_id: Option<String>,
    #[serde(rename = "p")]
    parent_session: StoredParentSession,
    #[serde(rename = "t")]
    timestamp: Option<i64>,
}

#[derive(Clone, Serialize, Deserialize)]
enum StoredParentSession {
    Absent,
    Malformed,
    Path(PathBuf),
}

#[derive(Clone, Default, Serialize, Deserialize)]
enum StoredEntryLinks {
    #[default]
    Absent,
    Linked(HashMap<String, Option<String>>),
    Invalid,
}

#[derive(Clone, Serialize, Deserialize)]
enum StoredUsageCarrier {
    Assistant,
    ToolResult,
    ModelUsage,
    UsageEntry,
    Compaction,
    BranchSummary,
}

#[derive(Clone, Serialize, Deserialize)]
struct StoredUsage {
    t: Option<i64>,
    tt: Option<String>,
    l: u32,
    m: Option<String>,
    u: [u64; 5],
    c: Option<u64>,
    f: Option<u64>,
    id: Option<String>,
    rid: Option<String>,
    mt: u64,
    k: StoredUsageCarrier,
}

impl StoredRead {
    fn from_read(read: &CachedRead) -> Self {
        Self {
            header: read.session.header.as_ref().map(StoredHeader::from_header),
            usage: read
                .session
                .usage
                .iter()
                .map(StoredUsage::from_usage)
                .collect(),
            inherited_usage_boundary: read.session.inherited_usage_boundary,
            entry_links: StoredEntryLinks::from_links(&read.session.entry_links),
            diagnostics: read.diagnostics.clone(),
        }
    }

    fn to_read(&self) -> CachedRead {
        CachedRead {
            session: PiCanonicalSession {
                header: self.header.as_ref().map(StoredHeader::to_header),
                usage: self.usage.iter().map(StoredUsage::to_usage).collect(),
                inherited_usage_boundary: self.inherited_usage_boundary,
                entry_links: self.entry_links.to_links(),
            },
            diagnostics: self.diagnostics.clone(),
        }
    }
}

impl StoredHeader {
    fn from_header(header: &PiSessionHeader) -> Self {
        Self {
            cwd: header.cwd.as_deref().map(str::to_owned),
            session_id: header.session_id.clone(),
            inherited_through_entry_id: header.inherited_through_entry_id.clone(),
            parent_session: StoredParentSession::from_parent(&header.parent_session),
            timestamp: header.timestamp.map(crate::TimestampMs::as_millis),
        }
    }

    fn to_header(&self) -> PiSessionHeader {
        PiSessionHeader {
            cwd: self.cwd.as_deref().map(Arc::from),
            session_id: self.session_id.clone(),
            inherited_through_entry_id: self.inherited_through_entry_id.clone(),
            parent_session: self.parent_session.to_parent(),
            timestamp: self.timestamp.map(crate::TimestampMs::from_millis),
        }
    }
}

impl StoredParentSession {
    fn from_parent(parent: &ParentSession) -> Self {
        match parent {
            ParentSession::Absent => Self::Absent,
            ParentSession::Malformed => Self::Malformed,
            ParentSession::Path(path) => Self::Path(path.clone()),
        }
    }

    fn to_parent(&self) -> ParentSession {
        match self {
            Self::Absent => ParentSession::Absent,
            Self::Malformed => ParentSession::Malformed,
            Self::Path(path) => ParentSession::Path(path.clone()),
        }
    }
}

impl StoredEntryLinks {
    fn from_links(links: &PiEntryLinks) -> Self {
        match links {
            PiEntryLinks::Absent => Self::Absent,
            PiEntryLinks::Linked(parents) => Self::Linked(parents.clone()),
            PiEntryLinks::Invalid => Self::Invalid,
        }
    }

    fn to_links(&self) -> PiEntryLinks {
        match self {
            Self::Absent => PiEntryLinks::Absent,
            Self::Linked(parents) => PiEntryLinks::Linked(parents.clone()),
            Self::Invalid => PiEntryLinks::Invalid,
        }
    }
}

impl StoredUsageCarrier {
    fn from_carrier(carrier: UsageCarrier) -> Self {
        match carrier {
            UsageCarrier::Assistant => Self::Assistant,
            UsageCarrier::ToolResult => Self::ToolResult,
            UsageCarrier::ModelUsage => Self::ModelUsage,
            UsageCarrier::UsageEntry => Self::UsageEntry,
            UsageCarrier::Compaction => Self::Compaction,
            UsageCarrier::BranchSummary => Self::BranchSummary,
        }
    }

    fn to_carrier(&self) -> UsageCarrier {
        match self {
            Self::Assistant => UsageCarrier::Assistant,
            Self::ToolResult => UsageCarrier::ToolResult,
            Self::ModelUsage => UsageCarrier::ModelUsage,
            Self::UsageEntry => UsageCarrier::UsageEntry,
            Self::Compaction => UsageCarrier::Compaction,
            Self::BranchSummary => UsageCarrier::BranchSummary,
        }
    }
}

impl StoredUsage {
    fn from_usage(usage: &PiCanonicalUsage) -> Self {
        Self {
            t: usage.timestamp.map(crate::TimestampMs::as_millis),
            tt: usage.timestamp_text.clone(),
            l: usage.line_number,
            m: usage.raw_model.clone(),
            u: [
                usage.input_tokens,
                usage.output_tokens,
                usage.cache_creation_input_tokens,
                usage.cache_read_input_tokens,
                usage.total_tokens,
            ],
            c: usage.display_cost.map(f64::to_bits),
            f: usage.filled_cost.map(f64::to_bits),
            id: usage.entry_id.clone(),
            rid: usage.replaces_entry_id.clone(),
            mt: usage.message_timestamp,
            k: StoredUsageCarrier::from_carrier(usage.carrier),
        }
    }

    fn to_usage(&self) -> PiCanonicalUsage {
        PiCanonicalUsage {
            timestamp: self.t.map(crate::TimestampMs::from_millis),
            timestamp_text: self.tt.clone(),
            line_number: self.l,
            raw_model: self.m.clone(),
            input_tokens: self.u[0],
            output_tokens: self.u[1],
            cache_creation_input_tokens: self.u[2],
            cache_read_input_tokens: self.u[3],
            total_tokens: self.u[4],
            display_cost: self.c.map(f64::from_bits),
            filled_cost: self.f.map(f64::from_bits),
            entry_id: self.id.clone(),
            replaces_entry_id: self.rid.clone(),
            carrier: self.k.to_carrier(),
            message_timestamp: self.mt,
        }
    }
}
