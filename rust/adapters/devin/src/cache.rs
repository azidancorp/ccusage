use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};

use ccusage_adapter_common::cache::usage_cache_path;
use ccusage_core::{TimestampMs, TokenUsageRaw};

use crate::parser::{RowFacts, RowRejection};

// NOTE(2026-12-02): Bump CACHE_IMPLEMENTATION_VERSION when row parsing or fingerprint semantics change; bump CACHE_FORMAT_VERSION when the serialized shape changes. Both make old row outcomes inert instead of trusting them.
const CACHE_FORMAT_VERSION: u32 = 3;
const CACHE_IMPLEMENTATION_VERSION: u32 = 1;
const CACHE_MAGIC: &[u8; 8] = b"DEVROW03";

pub(super) struct RowMetadata {
    pub(super) row_id: i64,
    pub(super) session_id: Option<String>,
    pub(super) row_created_at: Option<i64>,
    pub(super) payload_len: u64,
    pub(super) payload_type: String,
    pub(super) payload_hash: [u64; 2],
    pub(super) payload: Vec<u8>,
    pub(super) session_model: Option<String>,
    pub(super) working_directory: Option<String>,
    pub(super) joined_session_id: Option<String>,
}

impl RowMetadata {
    fn fingerprint(&self) -> RowFingerprint {
        RowFingerprint {
            row_id: self.row_id,
            session_id: self.session_id.clone(),
            row_created_at: self.row_created_at,
            payload_len: self.payload_len,
            payload_type: self.payload_type.clone(),
            payload_hash: self.payload_hash,
            session_model: self.session_model.clone(),
            working_directory: self.working_directory.clone(),
            joined_session_id: self.joined_session_id.clone(),
        }
    }
}

#[derive(Clone)]
pub(super) enum RowOutcome {
    Entry(RowFacts),
    Skipped,
    Rejected(RowRejection),
}

pub(super) struct IncrementalCache {
    path: PathBuf,
    identity: String,
    schema: String,
    rows: BTreeMap<i64, CachedRow>,
    dirty: bool,
}

impl IncrementalCache {
    pub(super) fn open(db_path: &Path, identity: &str, schema: &str) -> Option<Self> {
        let path = cache_path(db_path)?;
        let disk = fs::read(&path).ok().and_then(|raw| decode_cache(&raw));
        let (rows, dirty) = match disk {
            Some(file)
                if file.implementation == CACHE_IMPLEMENTATION_VERSION
                    && file.identity == identity =>
            {
                if file.schema == schema {
                    (file.rows, false)
                } else {
                    (BTreeMap::new(), true)
                }
            }
            Some(_) => (BTreeMap::new(), true),
            None => (BTreeMap::new(), false),
        };
        Some(Self {
            path,
            identity: identity.to_string(),
            schema: schema.to_string(),
            rows,
            dirty,
        })
    }

    pub(super) fn lookup(&self, meta: &RowMetadata) -> Option<RowOutcome> {
        let row = self.rows.get(&meta.row_id)?;
        (row.fingerprint == meta.fingerprint()).then(|| row.outcome.to_outcome())
    }

    pub(super) fn store(&mut self, meta: &RowMetadata, outcome: &RowOutcome) {
        self.rows.insert(
            meta.row_id,
            CachedRow {
                fingerprint: meta.fingerprint(),
                outcome: CachedOutcome::from_outcome(outcome),
            },
        );
        self.dirty = true;
    }

    pub(super) fn retain_rows(&mut self, row_ids: &BTreeSet<i64>) {
        let before = self.rows.len();
        self.rows.retain(|row_id, _| row_ids.contains(row_id));
        self.dirty |= self.rows.len() != before;
    }

    pub(super) fn finish(self) {
        if !self.dirty {
            return;
        }
        let raw = encode_cache(&self.identity, &self.schema, &self.rows);
        write_atomically(&self.path, &raw);
    }
}

fn write_atomically(path: &Path, raw: &[u8]) {
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let temporary = parent.join(format!(
        ".{}.{}.tmp",
        path.file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("cache"),
        std::process::id()
    ));
    if fs::write(&temporary, raw).is_ok() {
        if fs::rename(&temporary, path).is_err() {
            let _ = fs::remove_file(&temporary);
        }
    } else {
        let _ = fs::remove_file(&temporary);
    }
}

fn cache_path(db_path: &Path) -> Option<PathBuf> {
    let canonical = db_path
        .canonicalize()
        .unwrap_or_else(|_| db_path.to_path_buf());
    let key = stable_hash(canonical.as_os_str().as_encoded_bytes());
    usage_cache_path(&format!("devin-rows-v{CACHE_FORMAT_VERSION}-{key}.cache"))
}

pub(super) fn stable_hash(bytes: &[u8]) -> String {
    let first = fnv1a(bytes, 0xcbf2_9ce4_8422_2325);
    let second = fnv1a(bytes, 0x8422_2325_cbf2_9ce4);
    format!("{first:016x}{second:016x}")
}

fn fnv1a(bytes: &[u8], mut hash: u64) -> u64 {
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(unix)]
pub(super) fn database_identity(path: &Path) -> Option<String> {
    use std::os::unix::fs::MetadataExt;

    let metadata = fs::metadata(path).ok()?;
    Some(format!("unix|{}|{}", metadata.dev(), metadata.ino()))
}

#[cfg(not(unix))]
pub(super) fn database_identity(path: &Path) -> Option<String> {
    let _ = path;
    None
}

struct CacheFile {
    implementation: u32,
    identity: String,
    schema: String,
    rows: BTreeMap<i64, CachedRow>,
}

struct CachedRow {
    fingerprint: RowFingerprint,
    outcome: CachedOutcome,
}

#[derive(Clone, Eq, PartialEq)]
struct RowFingerprint {
    row_id: i64,
    session_id: Option<String>,
    row_created_at: Option<i64>,
    payload_len: u64,
    payload_type: String,
    payload_hash: [u64; 2],
    session_model: Option<String>,
    working_directory: Option<String>,
    joined_session_id: Option<String>,
}

#[derive(Clone)]
enum CachedOutcome {
    Entry {
        dedupe_key: String,
        timestamp_ms: i64,
        usage: [u64; 4],
        raw_model: String,
        session_id: String,
        working_directory: Option<String>,
        message_id: String,
    },
    Skipped,
    Rejected {
        rejection: CachedRejection,
    },
}

impl CachedOutcome {
    fn from_outcome(outcome: &RowOutcome) -> Self {
        match outcome {
            RowOutcome::Entry(facts) => Self::Entry {
                dedupe_key: facts.dedupe_key.clone(),
                timestamp_ms: facts.timestamp.as_millis(),
                usage: [
                    facts.usage.input_tokens,
                    facts.usage.output_tokens,
                    facts.usage.cache_creation_input_tokens,
                    facts.usage.cache_read_input_tokens,
                ],
                raw_model: facts.raw_model.clone(),
                session_id: facts.session_id.clone(),
                working_directory: facts.working_directory.clone(),
                message_id: facts.message_id.clone(),
            },
            RowOutcome::Skipped => Self::Skipped,
            RowOutcome::Rejected(rejection) => Self::Rejected {
                rejection: CachedRejection::from_rejection(*rejection),
            },
        }
    }

    fn to_outcome(&self) -> RowOutcome {
        match self {
            Self::Entry {
                dedupe_key,
                timestamp_ms,
                usage,
                raw_model,
                session_id,
                working_directory,
                message_id,
            } => RowOutcome::Entry(RowFacts {
                dedupe_key: dedupe_key.clone(),
                timestamp: TimestampMs::from_millis(*timestamp_ms),
                usage: TokenUsageRaw {
                    input_tokens: usage[0],
                    output_tokens: usage[1],
                    cache_creation_input_tokens: usage[2],
                    cache_read_input_tokens: usage[3],
                    speed: None,
                    cache_creation: None,
                },
                raw_model: raw_model.clone(),
                session_id: session_id.clone(),
                working_directory: working_directory.clone(),
                message_id: message_id.clone(),
            }),
            Self::Skipped => RowOutcome::Skipped,
            Self::Rejected { rejection } => RowOutcome::Rejected(rejection.to_rejection()),
        }
    }
}

#[derive(Clone, Copy)]
enum CachedRejection {
    Json,
    Identity,
    Timestamp,
}

impl CachedRejection {
    fn from_rejection(rejection: RowRejection) -> Self {
        match rejection {
            RowRejection::Json => Self::Json,
            RowRejection::Identity => Self::Identity,
            RowRejection::Timestamp => Self::Timestamp,
        }
    }

    fn to_rejection(self) -> RowRejection {
        match self {
            Self::Json => RowRejection::Json,
            Self::Identity => RowRejection::Identity,
            Self::Timestamp => RowRejection::Timestamp,
        }
    }
}

fn encode_cache(identity: &str, schema: &str, rows: &BTreeMap<i64, CachedRow>) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(CACHE_MAGIC);
    put_u32(&mut out, CACHE_FORMAT_VERSION);
    put_u32(&mut out, CACHE_IMPLEMENTATION_VERSION);
    put_string(&mut out, identity);
    put_string(&mut out, schema);
    put_u64(&mut out, rows.len() as u64);
    for (row_id, row) in rows {
        put_i64(&mut out, *row_id);
        encode_fingerprint(&mut out, &row.fingerprint);
        encode_outcome(&mut out, &row.outcome);
    }
    out
}

fn encode_fingerprint(out: &mut Vec<u8>, fingerprint: &RowFingerprint) {
    put_i64(out, fingerprint.row_id);
    put_opt_string(out, &fingerprint.session_id);
    put_opt_i64(out, fingerprint.row_created_at);
    put_u64(out, fingerprint.payload_len);
    put_string(out, &fingerprint.payload_type);
    for value in fingerprint.payload_hash {
        put_u64(out, value);
    }
    put_opt_string(out, &fingerprint.session_model);
    put_opt_string(out, &fingerprint.working_directory);
    put_opt_string(out, &fingerprint.joined_session_id);
}

fn encode_outcome(out: &mut Vec<u8>, outcome: &CachedOutcome) {
    match outcome {
        CachedOutcome::Skipped => out.push(0),
        CachedOutcome::Rejected { rejection } => {
            out.push(1);
            out.push(match rejection {
                CachedRejection::Json => 0,
                CachedRejection::Identity => 1,
                CachedRejection::Timestamp => 2,
            });
        }
        CachedOutcome::Entry {
            dedupe_key,
            timestamp_ms,
            usage,
            raw_model,
            session_id,
            working_directory,
            message_id,
        } => {
            out.push(2);
            put_string(out, dedupe_key);
            put_i64(out, *timestamp_ms);
            for value in usage {
                put_u64(out, *value);
            }
            put_string(out, raw_model);
            put_string(out, session_id);
            put_opt_string(out, working_directory);
            put_string(out, message_id);
        }
    }
}

fn decode_cache(raw: &[u8]) -> Option<CacheFile> {
    let mut reader = Reader::new(raw);
    if reader.take(CACHE_MAGIC.len())? != CACHE_MAGIC {
        return None;
    }
    if reader.u32()? != CACHE_FORMAT_VERSION {
        return None;
    }
    let implementation = reader.u32()?;
    let identity = reader.string()?;
    let schema = reader.string()?;
    let row_count = reader.u64()?;
    let mut rows = BTreeMap::new();
    for _ in 0..row_count {
        let row_id = reader.i64()?;
        let fingerprint = decode_fingerprint(&mut reader)?;
        let outcome = decode_outcome(&mut reader)?;
        if fingerprint.row_id != row_id
            || rows
                .insert(
                    row_id,
                    CachedRow {
                        fingerprint,
                        outcome,
                    },
                )
                .is_some()
        {
            return None;
        }
    }
    reader.finish()?;
    Some(CacheFile {
        implementation,
        identity,
        schema,
        rows,
    })
}

fn decode_fingerprint(reader: &mut Reader<'_>) -> Option<RowFingerprint> {
    Some(RowFingerprint {
        row_id: reader.i64()?,
        session_id: reader.opt_string()?,
        row_created_at: reader.opt_i64()?,
        payload_len: reader.u64()?,
        payload_type: reader.string()?,
        payload_hash: [reader.u64()?, reader.u64()?],
        session_model: reader.opt_string()?,
        working_directory: reader.opt_string()?,
        joined_session_id: reader.opt_string()?,
    })
}

fn decode_outcome(reader: &mut Reader<'_>) -> Option<CachedOutcome> {
    match reader.u8()? {
        0 => Some(CachedOutcome::Skipped),
        1 => {
            let rejection = match reader.u8()? {
                0 => CachedRejection::Json,
                1 => CachedRejection::Identity,
                2 => CachedRejection::Timestamp,
                _ => return None,
            };
            Some(CachedOutcome::Rejected { rejection })
        }
        2 => Some(CachedOutcome::Entry {
            dedupe_key: reader.string()?,
            timestamp_ms: reader.i64()?,
            usage: [reader.u64()?, reader.u64()?, reader.u64()?, reader.u64()?],
            raw_model: reader.string()?,
            session_id: reader.string()?,
            working_directory: reader.opt_string()?,
            message_id: reader.string()?,
        }),
        _ => None,
    }
}

fn put_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_i64(out: &mut Vec<u8>, value: i64) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put_bytes(out: &mut Vec<u8>, value: &[u8]) {
    put_u64(out, value.len() as u64);
    out.extend_from_slice(value);
}

fn put_string(out: &mut Vec<u8>, value: &str) {
    put_bytes(out, value.as_bytes());
}

fn put_opt_string(out: &mut Vec<u8>, value: &Option<String>) {
    match value {
        Some(value) => {
            out.push(1);
            put_string(out, value);
        }
        None => out.push(0),
    }
}

fn put_opt_i64(out: &mut Vec<u8>, value: Option<i64>) {
    match value {
        Some(value) => {
            out.push(1);
            put_i64(out, value);
        }
        None => out.push(0),
    }
}

struct Reader<'a> {
    raw: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    fn new(raw: &'a [u8]) -> Self {
        Self { raw, position: 0 }
    }

    fn finish(self) -> Option<()> {
        (self.position == self.raw.len()).then_some(())
    }

    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.position.checked_add(count)?;
        let bytes = self.raw.get(self.position..end)?;
        self.position = end;
        Some(bytes)
    }

    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }

    fn u64(&mut self) -> Option<u64> {
        Some(u64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn i64(&mut self) -> Option<i64> {
        Some(i64::from_le_bytes(self.take(8)?.try_into().ok()?))
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let len = usize::try_from(self.u64()?).ok()?;
        self.take(len)
    }

    fn string(&mut self) -> Option<String> {
        String::from_utf8(self.bytes()?.to_vec()).ok()
    }

    fn opt_string(&mut self) -> Option<Option<String>> {
        match self.u8()? {
            0 => Some(None),
            1 => self.string().map(Some),
            _ => None,
        }
    }

    fn opt_i64(&mut self) -> Option<Option<i64>> {
        match self.u8()? {
            0 => Some(None),
            1 => self.i64().map(Some),
            _ => None,
        }
    }
}

pub(super) fn payload_hash(bytes: &[u8]) -> [u64; 2] {
    [xxh64(bytes, 0), xxh64(bytes, 0x9e37_79b9_7f4a_7c15)]
}

fn xxh64(bytes: &[u8], seed: u64) -> u64 {
    const PRIME1: u64 = 0x9e37_79b1_85eb_ca87;
    const PRIME2: u64 = 0xc2b2_ae3d_27d4_eb4f;
    const PRIME3: u64 = 0x1656_67b1_9e37_79f9;
    const PRIME4: u64 = 0x85eb_ca77_c2b2_ae63;
    const PRIME5: u64 = 0x27d4_eb2f_1656_67c5;

    fn round(mut accumulator: u64, input: u64) -> u64 {
        accumulator = accumulator.wrapping_add(input.wrapping_mul(PRIME2));
        accumulator = accumulator.rotate_left(31);
        accumulator.wrapping_mul(PRIME1)
    }

    fn merge_round(mut hash: u64, value: u64) -> u64 {
        hash ^= round(0, value);
        hash = hash.wrapping_mul(PRIME1);
        hash.wrapping_add(PRIME4)
    }

    fn read_u64(bytes: &[u8], index: usize) -> u64 {
        let mut raw = [0_u8; 8];
        raw.copy_from_slice(&bytes[index..index + 8]);
        u64::from_le_bytes(raw)
    }

    let mut index = 0;
    let mut hash;
    if bytes.len() >= 32 {
        let mut value1 = seed.wrapping_add(PRIME1).wrapping_add(PRIME2);
        let mut value2 = seed.wrapping_add(PRIME2);
        let mut value3 = seed;
        let mut value4 = seed.wrapping_sub(PRIME1);
        while index + 32 <= bytes.len() {
            value1 = round(value1, read_u64(bytes, index));
            value2 = round(value2, read_u64(bytes, index + 8));
            value3 = round(value3, read_u64(bytes, index + 16));
            value4 = round(value4, read_u64(bytes, index + 24));
            index += 32;
        }
        hash = value1
            .rotate_left(1)
            .wrapping_add(value2.rotate_left(7))
            .wrapping_add(value3.rotate_left(12))
            .wrapping_add(value4.rotate_left(18));
        hash = merge_round(hash, value1);
        hash = merge_round(hash, value2);
        hash = merge_round(hash, value3);
        hash = merge_round(hash, value4);
    } else {
        hash = seed.wrapping_add(PRIME5);
    }
    hash = hash.wrapping_add(bytes.len() as u64);
    while index + 8 <= bytes.len() {
        let value = round(0, read_u64(bytes, index));
        hash ^= value;
        hash = hash
            .rotate_left(27)
            .wrapping_mul(PRIME1)
            .wrapping_add(PRIME4);
        index += 8;
    }
    if index + 4 <= bytes.len() {
        let mut raw = [0_u8; 4];
        raw.copy_from_slice(&bytes[index..index + 4]);
        hash ^= u64::from(u32::from_le_bytes(raw)).wrapping_mul(PRIME1);
        hash = hash
            .rotate_left(23)
            .wrapping_mul(PRIME2)
            .wrapping_add(PRIME3);
        index += 4;
    }
    while index < bytes.len() {
        hash ^= u64::from(bytes[index]).wrapping_mul(PRIME5);
        hash = hash.rotate_left(11).wrapping_mul(PRIME1);
        index += 1;
    }
    hash ^= hash >> 33;
    hash = hash.wrapping_mul(PRIME2);
    hash ^= hash >> 29;
    hash = hash.wrapping_mul(PRIME3);
    hash ^= hash >> 32;
    hash
}

#[cfg(test)]
pub(super) fn rewrite_first_entry_input(path: &Path, from: u64, to: u64) -> Option<Vec<u8>> {
    let original = fs::read(path).ok()?;
    let mut file = decode_cache(&original)?;
    for row in file.rows.values_mut() {
        if let CachedOutcome::Entry { usage, .. } = &mut row.outcome
            && usage[0] == from
        {
            usage[0] = to;
            let rewritten = encode_cache(&file.identity, &file.schema, &file.rows);
            fs::write(path, rewritten).ok()?;
            return Some(original);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::xxh64;

    #[test]
    fn xxh64_matches_reference_vectors() {
        assert_eq!(xxh64(b"", 0), 0xef46_db37_51d8_e999);
        assert_eq!(xxh64(b"hello", 0), 0x26c7_827d_889f_6da3);
        assert_eq!(
            xxh64(b"The quick brown fox jumps over the lazy dog", 0),
            0x0b24_2d36_1fda_71bc
        );
    }
}
