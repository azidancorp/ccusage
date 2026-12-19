//! Persistent, source-signature-aware caches shared by adapter crates.

use std::{
    collections::{BTreeMap, hash_map::DefaultHasher},
    fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use ccusage_core::{
    LoadedEntry, ModelBreakdown, Result, TimestampMs, TokenUsageRaw, UsageSummary,
    cli::{AgentReportKind, ReportTimezone, SharedArgs},
};

const SOURCE_VALUE_CACHE_VERSION: u32 = 1;
const FILE_ROWS_CACHE_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileState {
    pub size: u64,
    pub modified_secs: u64,
    pub modified_nanos: u32,
}

#[derive(Debug, Serialize, Deserialize)]
struct SourceValueCacheEntry<T> {
    version: u32,
    signature: String,
    value: T,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct FileRowsCacheFileEntry<T> {
    state: FileState,
    rows: Vec<T>,
}

#[derive(Debug, Serialize, Deserialize)]
struct FileRowsCacheEntry<T> {
    version: u32,
    files: BTreeMap<String, FileRowsCacheFileEntry<T>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedUsageSummary {
    date: Option<String>,
    month: Option<String>,
    week: Option<String>,
    session_id: Option<String>,
    project_path: Option<String>,
    last_activity: Option<String>,
    first_activity: Option<String>,
    input_tokens: u64,
    output_tokens: u64,
    cache_creation_tokens: u64,
    cache_read_tokens: u64,
    extra_total_tokens: u64,
    total_cost_bits: u64,
    credits_bits: Option<u64>,
    message_count: Option<u64>,
    models_used: Vec<String>,
    model_breakdowns: Vec<CachedModelBreakdown>,
    project: Option<String>,
    versions: Option<Vec<String>>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedModelBreakdown {
    model_name: String,
    input_tokens: u64,
    output_tokens: u64,
    cache_creation_tokens: u64,
    cache_read_tokens: u64,
    extra_total_tokens: u64,
    cost_bits: u64,
    missing_pricing: bool,
    estimated_pricing: bool,
    cache_creation_1h_tokens: Option<u64>,
    stored_cost_bits: Option<u64>,
}

pub fn create_file_state_signature(files: &[PathBuf], extra_values: &[String]) -> String {
    let mut states = files
        .iter()
        .map(|file| {
            let path = file.to_string_lossy();
            match file_state(file) {
                Some(state) => format!(
                    "file:{path}|{}|{}|{}",
                    state.size, state.modified_secs, state.modified_nanos
                ),
                None => format!("file:{path}|missing"),
            }
        })
        .collect::<Vec<_>>();
    states.sort();
    states.dedup();

    let mut extras = extra_values
        .iter()
        .map(|value| format!("extra:{value}"))
        .collect::<Vec<_>>();
    extras.sort();

    hash_text(&[states.join("\n"), extras.join("\n")].join("\n"))
}

pub fn load_source_value_with_cache<T>(
    agent: &str,
    kind: AgentReportKind,
    shared: &SharedArgs,
    cache_discriminator: &str,
    signature: &str,
    load_value: impl FnOnce() -> Result<T>,
) -> Result<T>
where
    T: Serialize + DeserializeOwned,
{
    let Some(cache_path) = source_value_cache_path(agent, kind, shared, cache_discriminator) else {
        return load_value();
    };
    if let Some(value) = read_source_value_cache(&cache_path, signature) {
        return Ok(value);
    }

    let value = load_value()?;
    write_source_value_cache(&cache_path, signature, &value);
    Ok(value)
}

pub fn read_source_value_cache_entry<T>(
    agent: &str,
    kind: AgentReportKind,
    shared: &SharedArgs,
    cache_discriminator: &str,
) -> Option<(String, T)>
where
    T: DeserializeOwned,
{
    let cache_path = source_value_cache_path(agent, kind, shared, cache_discriminator)?;
    let raw = fs::read_to_string(cache_path).ok()?;
    let parsed = serde_json::from_str::<SourceValueCacheEntry<T>>(&raw).ok()?;
    (parsed.version == SOURCE_VALUE_CACHE_VERSION).then_some((parsed.signature, parsed.value))
}

pub fn write_source_value_cache_entry<T>(
    agent: &str,
    kind: AgentReportKind,
    shared: &SharedArgs,
    cache_discriminator: &str,
    signature: &str,
    value: &T,
) where
    T: Serialize,
{
    let Some(cache_path) = source_value_cache_path(agent, kind, shared, cache_discriminator) else {
        return;
    };
    write_source_value_cache(&cache_path, signature, value);
}

pub fn load_usage_summaries_with_cache(
    agent: &str,
    kind: AgentReportKind,
    shared: &SharedArgs,
    cache_discriminator: &str,
    signature: &str,
    load_summaries: impl FnOnce() -> Result<Vec<UsageSummary>>,
) -> Result<Vec<UsageSummary>> {
    let Some(path) = source_value_cache_path(agent, kind, shared, cache_discriminator) else {
        return load_summaries();
    };
    if let Some(cached) = read_source_value_cache::<Vec<CachedUsageSummary>>(&path, signature) {
        return Ok(cached.into_iter().map(UsageSummary::from).collect());
    }
    let rows = load_summaries()?;
    if rows
        .iter()
        .flat_map(|row| &row.model_breakdowns)
        .any(|model| model.tier_breakdowns.is_some())
    {
        return Ok(rows);
    }
    let cached = rows
        .into_iter()
        .map(CachedUsageSummary::from)
        .collect::<Vec<_>>();
    write_source_value_cache(&path, signature, &cached);
    Ok(cached.into_iter().map(UsageSummary::from).collect())
}

pub fn load_file_rows_with_cache<T>(
    agent: &str,
    cache_discriminator: &str,
    files: &[PathBuf],
    load_rows_for_files: impl FnOnce(&[PathBuf]) -> Vec<Vec<T>>,
) -> Vec<T>
where
    T: Clone + Serialize + DeserializeOwned,
{
    let mut sorted_files = files.to_vec();
    sorted_files.sort();
    sorted_files.dedup();

    let Some(cache_path) = file_rows_cache_path(agent, cache_discriminator) else {
        return load_rows_for_files(&sorted_files)
            .into_iter()
            .flatten()
            .collect();
    };

    let cached_files = read_file_rows_cache::<T>(&cache_path);
    let file_states = sorted_files
        .iter()
        .filter_map(|file| file_state(file).map(|state| (file.clone(), state)))
        .collect::<Vec<_>>();
    let missed_files = file_states
        .iter()
        .filter_map(|(file, state)| {
            let key = cache_file_key(file);
            let cached = cached_files.get(&key)?;
            (cached.state != *state).then(|| file.clone())
        })
        .chain(file_states.iter().filter_map(|(file, _)| {
            let key = cache_file_key(file);
            (!cached_files.contains_key(&key)).then(|| file.clone())
        }))
        .collect::<Vec<_>>();

    let loaded_misses = if missed_files.is_empty() {
        Vec::new()
    } else {
        load_rows_for_files(&missed_files)
    };
    let mut loaded_by_file = missed_files
        .into_iter()
        .zip(loaded_misses)
        .map(|(file, rows)| (cache_file_key(&file), rows))
        .collect::<BTreeMap<_, _>>();

    let mut next_files = BTreeMap::new();
    let mut rows = Vec::new();
    for (file, state) in file_states {
        let key = cache_file_key(&file);
        if let Some(cached) = cached_files
            .get(&key)
            .filter(|cached| cached.state == state)
            .cloned()
        {
            rows.extend(cached.rows.clone());
            next_files.insert(key, cached);
            continue;
        }

        let loaded_rows = loaded_by_file.remove(&key).unwrap_or_default();
        rows.extend(loaded_rows.clone());
        next_files.insert(
            key,
            FileRowsCacheFileEntry {
                state,
                rows: loaded_rows,
            },
        );
    }

    if next_files.len() != cached_files.len()
        || next_files.keys().any(|key| {
            cached_files.get(key).is_none_or(|cached| {
                next_files
                    .get(key)
                    .is_some_and(|next| next.state != cached.state)
            })
        })
    {
        write_file_rows_cache(&cache_path, &next_files);
    }

    rows
}

fn source_value_cache_path(
    agent: &str,
    kind: AgentReportKind,
    shared: &SharedArgs,
    cache_discriminator: &str,
) -> Option<PathBuf> {
    let key = hash_text(&format!(
        "agent={agent}\nkind={kind:?}\ndiscriminator={cache_discriminator}\n{}",
        stable_shared_options(shared)
    ));
    usage_cache_dir().map(|dir| dir.join(format!("{agent}-{kind:?}-{key}.json")))
}

fn file_rows_cache_path(agent: &str, cache_discriminator: &str) -> Option<PathBuf> {
    let key = hash_text(&format!(
        "agent={agent}\ndiscriminator={cache_discriminator}"
    ));
    usage_cache_dir().map(|dir| dir.join(format!("{agent}-files-{key}.json")))
}

fn stable_shared_options(shared: &SharedArgs) -> String {
    let model_aliases =
        ccusage_core::cli::environment::Environment::current().var_os("CCUSAGE_MODEL_ALIASES");
    let timezone = shared
        .timezone
        .as_ref()
        .map(|tz| tz.name().to_owned())
        .unwrap_or_else(|| {
            ReportTimezone::system_zone()
                .iana_name()
                .unwrap_or("system-unknown")
                .to_string()
        });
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

/// Path of a named file in the usage cache directory, or `None` when there is
/// no cache directory (tests without `XDG_CACHE_HOME`, or no home directory).
pub fn usage_cache_path(name: &str) -> Option<PathBuf> {
    usage_cache_dir().map(|dir| dir.join(name))
}

fn usage_cache_dir() -> Option<PathBuf> {
    if !ccusage_core::usage_cache::enabled() {
        return None;
    }
    #[cfg(test)]
    let _ = ccusage_core::cli::environment::Environment::current().var_os("XDG_CACHE_HOME")?;

    let root = ccusage_core::cli::environment::Environment::current()
        .var_os("XDG_CACHE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| ccusage_core::cli::home::home_dir().map(|home| home.join(".cache")))?;
    Some(root.join("ccusage").join("usage-rust"))
}

fn read_source_value_cache<T>(cache_path: &Path, signature: &str) -> Option<T>
where
    T: DeserializeOwned,
{
    let raw = fs::read_to_string(cache_path).ok()?;
    let parsed = serde_json::from_str::<SourceValueCacheEntry<T>>(&raw).ok()?;
    if parsed.version == SOURCE_VALUE_CACHE_VERSION && parsed.signature == signature {
        Some(parsed.value)
    } else {
        None
    }
}

fn write_source_value_cache<T>(cache_path: &Path, signature: &str, value: &T)
where
    T: Serialize,
{
    let entry = SourceValueCacheEntry {
        version: SOURCE_VALUE_CACHE_VERSION,
        signature: signature.to_string(),
        value,
    };
    let Ok(raw) = serde_json::to_vec(&entry) else {
        return;
    };
    write_cache_file(cache_path, &raw);
}

fn read_file_rows_cache<T>(cache_path: &Path) -> BTreeMap<String, FileRowsCacheFileEntry<T>>
where
    T: DeserializeOwned,
{
    let Ok(raw) = fs::read_to_string(cache_path) else {
        return BTreeMap::new();
    };
    let Ok(parsed) = serde_json::from_str::<FileRowsCacheEntry<T>>(&raw) else {
        return BTreeMap::new();
    };
    if parsed.version == FILE_ROWS_CACHE_VERSION {
        parsed.files
    } else {
        BTreeMap::new()
    }
}

fn write_file_rows_cache<T>(cache_path: &Path, files: &BTreeMap<String, FileRowsCacheFileEntry<T>>)
where
    T: Clone + Serialize,
{
    let entry = FileRowsCacheEntry {
        version: FILE_ROWS_CACHE_VERSION,
        files: files.clone(),
    };
    let Ok(raw) = serde_json::to_vec(&entry) else {
        return;
    };
    write_cache_file(cache_path, &raw);
}

fn write_cache_file(cache_path: &Path, raw: &[u8]) {
    if let Some(parent) = cache_path.parent()
        && fs::create_dir_all(parent).is_err()
    {
        return;
    }
    let _ = fs::write(cache_path, raw);
}

fn cache_file_key(file: &Path) -> String {
    file.to_string_lossy().into_owned()
}

pub fn file_state(file: &Path) -> Option<FileState> {
    let metadata = fs::metadata(file).ok()?;
    if !metadata.is_file() {
        return None;
    }
    let modified = metadata.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some(FileState {
        size: metadata.len(),
        modified_secs: modified.as_secs(),
        modified_nanos: modified.subsec_nanos(),
    })
}

fn hash_text(value: &str) -> String {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

impl From<UsageSummary> for CachedUsageSummary {
    fn from(row: UsageSummary) -> Self {
        Self {
            date: row.date,
            month: row.month,
            week: row.week,
            session_id: row.session_id,
            project_path: row.project_path,
            last_activity: row.last_activity,
            first_activity: row.first_activity,
            input_tokens: row.input_tokens,
            output_tokens: row.output_tokens,
            cache_creation_tokens: row.cache_creation_tokens,
            cache_read_tokens: row.cache_read_tokens,
            extra_total_tokens: row.extra_total_tokens,
            total_cost_bits: row.total_cost.to_bits(),
            credits_bits: row.credits.map(f64::to_bits),
            message_count: row.message_count,
            models_used: row.models_used,
            model_breakdowns: row
                .model_breakdowns
                .into_iter()
                .map(CachedModelBreakdown::from)
                .collect(),
            project: row.project,
            versions: row.versions,
        }
    }
}

impl From<CachedUsageSummary> for UsageSummary {
    fn from(row: CachedUsageSummary) -> Self {
        Self {
            date: row.date,
            month: row.month,
            week: row.week,
            session_id: row.session_id,
            project_path: row.project_path,
            last_activity: row.last_activity,
            first_activity: row.first_activity,
            input_tokens: row.input_tokens,
            output_tokens: row.output_tokens,
            cache_creation_tokens: row.cache_creation_tokens,
            cache_read_tokens: row.cache_read_tokens,
            extra_total_tokens: row.extra_total_tokens,
            total_cost: f64::from_bits(row.total_cost_bits),
            credits: row.credits_bits.map(f64::from_bits),
            message_count: row.message_count,
            models_used: row.models_used,
            model_breakdowns: row
                .model_breakdowns
                .into_iter()
                .map(ModelBreakdown::from)
                .collect(),
            project: row.project,
            versions: row.versions,
        }
    }
}

impl From<ModelBreakdown> for CachedModelBreakdown {
    fn from(model: ModelBreakdown) -> Self {
        Self {
            model_name: model.model_name,
            input_tokens: model.input_tokens,
            output_tokens: model.output_tokens,
            cache_creation_tokens: model.cache_creation_tokens,
            cache_read_tokens: model.cache_read_tokens,
            extra_total_tokens: model.extra_total_tokens,
            cost_bits: model.cost.to_bits(),
            stored_cost_bits: model.stored_cost.map(f64::to_bits),
            missing_pricing: model.missing_pricing,
            estimated_pricing: model.estimated_pricing,
            cache_creation_1h_tokens: model.cache_creation_1h_tokens,
        }
    }
}

impl From<CachedModelBreakdown> for ModelBreakdown {
    fn from(model: CachedModelBreakdown) -> Self {
        Self {
            model_name: model.model_name,
            input_tokens: model.input_tokens,
            output_tokens: model.output_tokens,
            cache_creation_tokens: model.cache_creation_tokens,
            cache_read_tokens: model.cache_read_tokens,
            extra_total_tokens: model.extra_total_tokens,
            cost: f64::from_bits(model.cost_bits),
            stored_cost: model.stored_cost_bits.map(f64::from_bits),
            tier_breakdowns: None,
            missing_pricing: model.missing_pricing,
            estimated_pricing: model.estimated_pricing,
            cache_creation_1h_tokens: model.cache_creation_1h_tokens,
        }
    }
}

/// Personal: an entry plus an optional linked session id (OpenCode's
/// `claude-agent` rows carry the Claude Code session they ran in).
pub type LinkedEntry = (LoadedEntry, Option<std::sync::Arc<str>>);

/// Personal: loads a source's priced entries through the usage cache. The
/// cache file is keyed on the report kind and every cost-affecting shared
/// option; the stored signature covers `files`, `extra_values`, the running
/// executable (embedded pricing) and, online, the fetched pricing files.
/// The load's diagnostics are stored with the entries and replayed on a hit.
#[expect(
    clippy::too_many_arguments,
    reason = "the cache boundary needs the source, report shape, inputs, diagnostics, and loader separately"
)]
pub fn load_linked_entries_with_cache(
    agent: &str,
    kind: AgentReportKind,
    shared: &SharedArgs,
    cache_discriminator: &str,
    files: &[PathBuf],
    extra_values: &[String],
    diagnostics: &ccusage_core::Diagnostics,
    load: impl FnOnce(&ccusage_core::Diagnostics) -> Result<Vec<LinkedEntry>>,
) -> Result<Vec<LinkedEntry>> {
    let mut extras = extra_values.to_vec();
    extras.extend(pricing_inputs(shared));
    let signature = create_file_state_signature(files, &extras);
    let (entries, snapshot) =
        load_source_value_with_cache(agent, kind, shared, cache_discriminator, &signature, || {
            let local = diagnostics.isolated();
            let entries = load(&local)?;
            Ok((
                entries
                    .iter()
                    .map(CachedEntry::from_linked)
                    .collect::<Vec<_>>(),
                local.snapshot(),
            ))
        })?;
    diagnostics.restore(&snapshot);
    Ok(entries.into_iter().map(CachedEntry::into_linked).collect())
}

/// What decides the costs stored in cached entries besides the source files.
pub fn pricing_inputs(shared: &SharedArgs) -> Vec<String> {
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
        && let Some(pricing_dir) = usage_cache_dir()
            .as_deref()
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

#[derive(Serialize, Deserialize)]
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
            speed: usage
                .speed
                .map(|speed| matches!(speed, ccusage_core::Speed::Fast)),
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
                speed: self.speed.map(|fast| {
                    if fast {
                        ccusage_core::Speed::Fast
                    } else {
                        ccusage_core::Speed::Standard
                    }
                }),
                cache_creation: self
                    .cc
                    .map(|[five, one]| ccusage_core::CacheCreationRaw::from_splits(five, one)),
            },
            message_id: self.message_id,
            version: self.version,
            recorded_cost: self.recorded_cost.map(f64::from_bits),
            timestamp: TimestampMs::from_millis(self.t),
            date: ccusage_core::cli::IsoDate::from_ymd(self.date.0, self.date.1, self.date.2)
                .unwrap_or_else(|| ccusage_core::cli::IsoDate::from_epoch_days(0)),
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

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, ffi::OsString};

    use serde::{Deserialize, Serialize};

    use ccusage_core::cli::{AgentReportKind, SharedArgs};

    #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
    struct TestRow {
        content: String,
    }

    #[test]
    fn stable_options_include_effective_system_timezone() {
        let shared = SharedArgs::default();
        let system = ccusage_core::cli::ReportTimezone::system_zone();
        let system_timezone = system.iana_name().unwrap_or("system-unknown");

        let options = super::stable_shared_options(&shared);

        assert!(options.contains(&format!("timezone={system_timezone:?}")));
    }

    #[test]
    fn source_value_cache_key_changes_with_model_aliases() {
        ccusage_core::usage_cache::enable();
        let fixture = ccusage_test_support::Fixture::new();
        let shared = SharedArgs {
            timezone: Some(ccusage_core::cli::ReportTimezone::UTC),
            ..SharedArgs::default()
        };
        let without_aliases = ccusage_test_support::Environment::with_vars([
            (
                "XDG_CACHE_HOME",
                Some(fixture.root().as_os_str().to_os_string()),
            ),
            ("CCUSAGE_MODEL_ALIASES", None),
        ])
        .run(|| {
            super::source_value_cache_path("codex", AgentReportKind::Daily, &shared, "test-source")
                .unwrap()
        });
        let with_aliases = ccusage_test_support::Environment::with_vars([
            (
                "XDG_CACHE_HOME",
                Some(fixture.root().as_os_str().to_os_string()),
            ),
            (
                "CCUSAGE_MODEL_ALIASES",
                Some(OsString::from("private-alpha=gpt-5.2")),
            ),
        ])
        .run(|| {
            super::source_value_cache_path("codex", AgentReportKind::Daily, &shared, "test-source")
                .unwrap()
        });

        assert_ne!(without_aliases, with_aliases);
    }

    #[test]
    fn source_value_cache_reuses_rows_until_signature_changes() {
        ccusage_core::usage_cache::enable();
        let fixture = ccusage_test_support::Fixture::new();
        ccusage_test_support::Environment::with_var("XDG_CACHE_HOME", fixture.root()).run(|| {
            let shared = SharedArgs {
                timezone: Some(ccusage_core::cli::ReportTimezone::UTC),
                ..SharedArgs::default()
            };
            let mut load_count = 0;

            let first: Vec<TestRow> = super::load_source_value_with_cache(
                "claude",
                AgentReportKind::Daily,
                &shared,
                "test-source",
                "signature-a",
                || {
                    load_count += 1;
                    Ok(vec![TestRow {
                        content: "fresh-a".to_string(),
                    }])
                },
            )
            .unwrap();
            let second: Vec<TestRow> = super::load_source_value_with_cache(
                "claude",
                AgentReportKind::Daily,
                &shared,
                "test-source",
                "signature-a",
                || {
                    load_count += 1;
                    Ok(vec![TestRow {
                        content: "miss".to_string(),
                    }])
                },
            )
            .unwrap();
            let third: Vec<TestRow> = super::load_source_value_with_cache(
                "claude",
                AgentReportKind::Daily,
                &shared,
                "test-source",
                "signature-b",
                || {
                    load_count += 1;
                    Ok(vec![TestRow {
                        content: "fresh-b".to_string(),
                    }])
                },
            )
            .unwrap();

            assert_eq!(first[0].content, "fresh-a");
            assert_eq!(second[0].content, "fresh-a");
            assert_eq!(third[0].content, "fresh-b");
            assert_eq!(load_count, 2);
        });
    }

    #[test]
    fn file_rows_cache_reloads_only_changed_files() {
        ccusage_core::usage_cache::enable();
        let cache_fixture = ccusage_test_support::Fixture::new();
        ccusage_test_support::Environment::with_var("XDG_CACHE_HOME", cache_fixture.root()).run(
            || {
                let fixture = ccusage_test_support::Fixture::new();
                let a = fixture.write_file("a.jsonl", "first");
                let b = fixture.write_file("b.jsonl", "second");
                let files = vec![a.clone(), b.clone()];
                let mut load_counts = BTreeMap::<String, usize>::new();

                let mut load = |misses: &[std::path::PathBuf]| {
                    misses
                        .iter()
                        .map(|file| {
                            let key = file.to_string_lossy().into_owned();
                            *load_counts.entry(key.clone()).or_default() += 1;
                            vec![TestRow {
                                content: std::fs::read_to_string(file).unwrap(),
                            }]
                        })
                        .collect::<Vec<_>>()
                };

                let first =
                    super::load_file_rows_with_cache("codex", "test-files", &files, &mut load);
                let second =
                    super::load_file_rows_with_cache("codex", "test-files", &files, &mut load);
                std::fs::write(&b, "second-updated").unwrap();
                let third =
                    super::load_file_rows_with_cache("codex", "test-files", &files, &mut load);

                assert_eq!(first.len(), 2);
                assert_eq!(second.len(), 2);
                assert!(third.iter().any(|row| row.content == "second-updated"));
                assert_eq!(load_counts.get(a.to_string_lossy().as_ref()), Some(&1));
                assert_eq!(load_counts.get(b.to_string_lossy().as_ref()), Some(&2));
            },
        );
    }
}
