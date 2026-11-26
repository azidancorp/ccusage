use std::{
    collections::BTreeMap,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::Mutex,
    thread,
};

use compact_str::CompactString;
use jiff::tz::TimeZone as JiffTimeZone;
use rustc_hash::FxHasher;
use serde::{Deserialize, Serialize};

use crate::{
    CodexGroup, CodexServiceTier, CodexTokenUsageEvent, CodexUsageBucket, Result,
    cli::{AgentReportKind, SharedArgs, WeekDay},
    fast::{FxHashMap, FxHashSet},
    format_date_tz, merge_codex_service_tiers, parse_ts_timestamp, parse_tz, wants_json,
    week_start,
};

use super::{
    parser, paths, reader,
    replay::{CodexReplayPlan, ReplayProgress},
};

use ccusage_adapter_common::cache::FileState;

const CODEX_GROUPS_CACHE_DISCRIMINATOR: &str = "codex-groups-personal-v8";
const CODEX_GROUPS_POLICY: &str = "personal-skip-replay-tier-compaction-and-append-v8";

/// Compaction requests dedupe by response id, because a fork copies them
/// verbatim; ordinary usage dedupes by its payload.
#[derive(Debug, Clone, Hash, PartialEq, Eq, Serialize, Deserialize)]
enum CodexEventKey {
    Response(CompactString),
    Usage(CodexUsageKey),
}

#[derive(Debug, Clone, Hash, PartialEq, Eq, Serialize, Deserialize)]
struct CodexUsageKey {
    session_hash: u64,
    session_len: usize,
    timestamp_ms: i64,
    model_hash: u64,
    model_len: usize,
    input_tokens: u64,
    cached_input_tokens: u64,
    cache_creation_tokens: u64,
    output_tokens: u64,
    reasoning_output_tokens: u64,
    total_tokens: u64,
}

#[derive(Debug, Clone)]
struct CodexDedupeRecord {
    service_tier: Option<CodexServiceTier>,
    model: CompactString,
    session_id: Option<CompactString>,
    compaction: Option<Box<CodexCompactionEvent>>,
}

#[derive(Debug, Clone)]
struct CodexCompactionEvent {
    file_index: usize,
    timestamp: crate::TimestampMs,
    event: CodexTokenUsageEvent,
}

type CodexDedupeMap = FxHashMap<CodexEventKey, CodexDedupeRecord>;
type CodexDedupeShards = [Mutex<CodexDedupeMap>];

struct CodexAggregation {
    groups: BTreeMap<String, CodexGroup>,
    seen: CodexDedupeMap,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedCodexGroups {
    policy: String,
    file_states: BTreeMap<String, FileState>,
    parser_states: BTreeMap<String, parser::CodexParserState>,
    complete_lines: BTreeMap<String, bool>,
    /// Forks that were still inside their copied history when last read.
    replay_progress: BTreeMap<String, ReplayProgress>,
    seen: Vec<CodexEventKey>,
    groups: BTreeMap<String, CodexGroup>,
}

/// Read-only inputs every file of one aggregation run shares.
struct CodexAggregateRun<'a> {
    sessions_dir: &'a Path,
    files: &'a [PathBuf],
    shared: &'a SharedArgs,
    kind: AgentReportKind,
    replay_plan: &'a CodexReplayPlan,
    file_offset: usize,
}

pub fn load_groups(
    shared: &SharedArgs,
    kind: AgentReportKind,
) -> Result<BTreeMap<String, CodexGroup>> {
    let sources = paths::codex_usage_sources()?;
    let files = source_files_from_sources(&sources);
    let file_states = file_states_for_files(&files);
    let signature = ccusage_adapter_common::cache::create_file_state_signature(
        &files,
        &[format!("policy={CODEX_GROUPS_POLICY}")],
    );
    if let Some((cached_signature, cached)) =
        ccusage_adapter_common::cache::read_source_value_cache_entry::<CachedCodexGroups>(
            "codex",
            kind,
            shared,
            CODEX_GROUPS_CACHE_DISCRIMINATOR,
        )
        && cached.policy == CODEX_GROUPS_POLICY
    {
        if cached_signature == signature {
            return Ok(cached.groups);
        }
        if let Some(updated) =
            update_cached_groups_for_appends(cached, &sources, &file_states, shared, kind)?
        {
            ccusage_adapter_common::cache::write_source_value_cache_entry(
                "codex",
                kind,
                shared,
                CODEX_GROUPS_CACHE_DISCRIMINATOR,
                &signature,
                &updated,
            );
            return Ok(updated.groups);
        }
    }

    let loaded = load_groups_cache_value(&sources, file_states, shared, kind)?;
    ccusage_adapter_common::cache::write_source_value_cache_entry(
        "codex",
        kind,
        shared,
        CODEX_GROUPS_CACHE_DISCRIMINATOR,
        &signature,
        &loaded,
    );
    Ok(loaded.groups)
}

fn load_groups_cache_value(
    sources: &[paths::CodexUsageSource],
    file_states: BTreeMap<String, FileState>,
    shared: &SharedArgs,
    kind: AgentReportKind,
) -> Result<CachedCodexGroups> {
    let (groups, seen) = load_groups_uncached_with_seen(sources, shared, kind)?;
    let (parser_states, replay_progress) =
        parser_states_for_recent_files(sources, &file_states, 8, shared.single_thread)?;
    let complete_lines = parser_states
        .keys()
        .filter_map(|file| {
            let path = Path::new(file);
            file_ends_with_newline(path).map(|complete| (file.clone(), complete))
        })
        .collect();
    Ok(CachedCodexGroups {
        policy: CODEX_GROUPS_POLICY.to_string(),
        file_states,
        parser_states,
        complete_lines,
        replay_progress,
        seen: seen.keys().cloned().collect(),
        groups,
    })
}

fn load_groups_uncached_with_seen(
    sources: &[paths::CodexUsageSource],
    shared: &SharedArgs,
    kind: AgentReportKind,
) -> Result<(BTreeMap<String, CodexGroup>, CodexDedupeMap)> {
    if sources.len() == 1 && !wants_json(shared) {
        load_groups_from_directory_with_seen(&sources[0].dir, shared, kind)
    } else {
        load_groups_from_sources_with_seen(sources, shared, kind)
    }
}

fn source_files_from_sources(sources: &[paths::CodexUsageSource]) -> Vec<PathBuf> {
    let mut files = if let [source] = sources {
        paths::collect_codex_usage_files(&source.dir)
    } else {
        paths::collect_deduped_codex_usage_files(sources)
            .into_iter()
            .flat_map(|group| group.files)
            .collect::<Vec<_>>()
    };
    files.sort();
    files.dedup();
    files
}

fn file_states_for_files(files: &[PathBuf]) -> BTreeMap<String, FileState> {
    files
        .iter()
        .filter_map(|file| {
            ccusage_adapter_common::cache::file_state(file)
                .map(|state| (file.to_string_lossy().into_owned(), state))
        })
        .collect()
}

fn source_dirs_by_file(sources: &[paths::CodexUsageSource]) -> BTreeMap<String, PathBuf> {
    if let [source] = sources {
        return paths::collect_codex_usage_files(&source.dir)
            .into_iter()
            .map(|file| (file.to_string_lossy().into_owned(), source.dir.clone()))
            .collect();
    }
    paths::collect_deduped_codex_usage_files(sources)
        .into_iter()
        .flat_map(|group| {
            group
                .files
                .into_iter()
                .map(move |file| (file.to_string_lossy().into_owned(), group.dir.clone()))
        })
        .collect()
}

fn parser_states_for_recent_files(
    sources: &[paths::CodexUsageSource],
    file_states: &BTreeMap<String, FileState>,
    limit: usize,
    single_thread: bool,
) -> Result<(
    BTreeMap<String, parser::CodexParserState>,
    BTreeMap<String, ReplayProgress>,
)> {
    let source_dirs = source_dirs_by_file(sources);
    let mut files = file_states.iter().collect::<Vec<_>>();
    files.sort_by(|(_, left), (_, right)| {
        right
            .modified_secs
            .cmp(&left.modified_secs)
            .then_with(|| right.modified_nanos.cmp(&left.modified_nanos))
            .then_with(|| right.size.cmp(&left.size))
    });
    let recent = files
        .into_iter()
        .take(limit)
        .map(|(file, _)| file.as_str())
        .collect::<FxHashSet<_>>();
    let replay_plan = replay_plan_for_files(sources, &recent, single_thread);
    let mut states = BTreeMap::new();
    let mut replay_progress = BTreeMap::new();
    for file in recent {
        let Some(sessions_dir) = source_dirs.get(file) else {
            continue;
        };
        let mut filter = replay_plan.filter(Path::new(file));
        let state = parser::visit_codex_session_file_from_offset(
            sessions_dir,
            Path::new(file),
            0,
            parser::CodexParserState::default(),
            |event| {
                filter.keeps(&event);
                Ok(())
            },
        )?;
        states.insert(file.to_string(), state);
        if filter.progress() != ReplayProgress::Done {
            replay_progress.insert(file.to_string(), filter.progress());
        }
    }
    Ok((states, replay_progress))
}

/// Source files grouped by sessions directory, in discovery order.
fn source_file_groups(sources: &[paths::CodexUsageSource]) -> Vec<(PathBuf, Vec<PathBuf>)> {
    if let [source] = sources {
        return vec![(
            source.dir.clone(),
            paths::collect_codex_usage_files(&source.dir),
        )];
    }
    paths::collect_deduped_codex_usage_files(sources)
        .into_iter()
        .map(|group| (group.dir, group.files))
        .collect()
}

/// A replay plan for `children`, resolving their parents among every source
/// file, as a date-bounded report does.
fn replay_plan_for_files(
    sources: &[paths::CodexUsageSource],
    children: &FxHashSet<&str>,
    single_thread: bool,
) -> CodexReplayPlan {
    let available = source_file_groups(sources);
    let selected = available
        .iter()
        .map(|(dir, files)| {
            let files = files
                .iter()
                .filter(|file| children.contains(file.to_string_lossy().as_ref()))
                .cloned()
                .collect::<Vec<_>>();
            (dir.clone(), files)
        })
        .collect::<Vec<_>>();
    CodexReplayPlan::for_bounded_files(
        selected
            .iter()
            .map(|(dir, files)| (dir.as_path(), files.as_slice())),
        available
            .iter()
            .map(|(dir, files)| (dir.as_path(), files.as_slice())),
        single_thread,
    )
}

fn file_ends_with_newline(path: &Path) -> Option<bool> {
    use std::io::{Read, Seek, SeekFrom};

    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    if len == 0 {
        return Some(true);
    }
    file.seek(SeekFrom::End(-1)).ok()?;
    let mut byte = [0_u8; 1];
    file.read_exact(&mut byte).ok()?;
    Some(byte[0] == b'\n')
}

fn update_cached_groups_for_appends(
    mut cached: CachedCodexGroups,
    sources: &[paths::CodexUsageSource],
    current_states: &BTreeMap<String, FileState>,
    shared: &SharedArgs,
    kind: AgentReportKind,
) -> Result<Option<CachedCodexGroups>> {
    if cached
        .file_states
        .keys()
        .any(|file| !current_states.contains_key(file))
    {
        return Ok(None);
    }

    let source_dirs = source_dirs_by_file(sources);
    let mut changed = Vec::new();
    for (file, current) in current_states {
        match cached.file_states.get(file) {
            Some(previous) if previous == current => {}
            Some(previous)
                if current.size > previous.size
                    && !reader::is_compressed_rollout(Path::new(file))
                    && cached.complete_lines.get(file).copied().unwrap_or(false)
                    && cached.parser_states.contains_key(file) =>
            {
                changed.push((file.clone(), previous.size))
            }
            None => changed.push((file.clone(), 0)),
            Some(_) => return Ok(None),
        }
    }
    if changed.is_empty() {
        cached.file_states = current_states.clone();
        return Ok(Some(cached));
    }
    if changed.len() > 16 {
        return Ok(None);
    }

    let timezone = parse_tz(shared.timezone.as_deref()).or_else(|| Some(JiffTimeZone::system()));
    let baseline_keys = cached.seen.iter().cloned().collect::<FxHashSet<_>>();
    let mut delta = CodexAggregation {
        groups: BTreeMap::new(),
        seen: FxHashMap::default(),
    };
    let mut found_baseline_duplicate = false;
    // New files may be forks, and resumed forks may still be inside their
    // copied history; both need the parent's usage. Appends to anything else
    // are the file's own usage.
    let replay_children = changed
        .iter()
        .filter(|(file, offset)| *offset == 0 || cached.replay_progress.contains_key(file))
        .map(|(file, _)| file.as_str())
        .collect::<FxHashSet<_>>();
    let replay_plan = (!replay_children.is_empty())
        .then(|| replay_plan_for_files(sources, &replay_children, shared.single_thread));

    for (file_index, (file, offset)) in changed.iter().cloned().enumerate() {
        let Some(sessions_dir) = source_dirs.get(&file) else {
            return Ok(None);
        };
        let parser_state = if offset == 0 {
            parser::CodexParserState::default()
        } else {
            let Some(state) = cached.parser_states.remove(&file) else {
                return Ok(None);
            };
            state
        };
        let progress = cached
            .replay_progress
            .remove(&file)
            .unwrap_or(ReplayProgress::MatchingParent(0));
        let mut filter = replay_plan
            .as_ref()
            .filter(|_| replay_children.contains(file.as_str()))
            .map(|plan| plan.resume_filter(Path::new(&file), progress));
        let next_state = parser::visit_codex_session_file_from_offset(
            sessions_dir,
            Path::new(&file),
            offset,
            parser_state,
            |event| {
                if filter.as_mut().is_some_and(|filter| !filter.keeps(&event)) {
                    return Ok(());
                }
                let Some(model) = event.model.as_deref().filter(|model| !model.is_empty()) else {
                    return Ok(());
                };
                let model = crate::model_aliases::resolve_model_name(model);
                let timestamp = parse_ts_timestamp(&event.timestamp).ok_or_else(|| {
                    crate::cli_error(format!("Invalid Codex timestamp: {}", event.timestamp))
                })?;
                let key = codex_event_key(&event, timestamp, model.as_ref(), kind);
                if baseline_keys.contains(&key) {
                    found_baseline_duplicate = true;
                    return Ok(());
                }
                add_event_to_groups_local(
                    &event,
                    kind,
                    timezone.as_ref(),
                    shared,
                    &mut delta,
                    file_index,
                )
            },
        )?;
        cached.parser_states.insert(file.clone(), next_state);
        if let Some(progress) = filter
            .map(|filter| filter.progress())
            .filter(|progress| *progress != ReplayProgress::Done)
        {
            cached.replay_progress.insert(file.clone(), progress);
        }
        if let Some(complete) = file_ends_with_newline(Path::new(&file)) {
            cached.complete_lines.insert(file.clone(), complete);
        }
        if let Some(state) = current_states.get(&file) {
            cached.file_states.insert(file, *state);
        }
    }

    if found_baseline_duplicate {
        return Ok(None);
    }

    apply_recorded_usage_entries(&mut delta.groups, delta.seen.iter(), shared, kind);
    merge_groups(&mut cached.groups, delta.groups);
    cached.seen.extend(delta.seen.keys().cloned());
    Ok(Some(cached))
}

#[cfg(test)]
fn load_groups_from_sources(
    sources: &[paths::CodexUsageSource],
    shared: &SharedArgs,
    kind: AgentReportKind,
) -> Result<BTreeMap<String, CodexGroup>> {
    Ok(load_groups_from_sources_with_seen(sources, shared, kind)?.0)
}

fn load_groups_from_sources_with_seen(
    sources: &[paths::CodexUsageSource],
    shared: &SharedArgs,
    kind: AgentReportKind,
) -> Result<(BTreeMap<String, CodexGroup>, CodexDedupeMap)> {
    let file_groups = paths::collect_deduped_codex_usage_files(sources);
    let files_by_group = file_groups
        .iter()
        .map(|group| paths::filter_codex_usage_files(&group.dir, &group.files, shared))
        .collect::<Vec<_>>();
    let replay_plan = if shared.since.is_some() || shared.until.is_some() {
        CodexReplayPlan::for_bounded_files(
            file_groups
                .iter()
                .zip(&files_by_group)
                .map(|(group, files)| (group.dir.as_path(), files.as_slice())),
            file_groups
                .iter()
                .map(|group| (group.dir.as_path(), group.files.as_slice())),
            shared.single_thread,
        )
    } else {
        CodexReplayPlan::new(
            file_groups
                .iter()
                .map(|group| (group.dir.as_path(), group.files.as_slice())),
            shared.single_thread,
        )
    };
    let mut groups = BTreeMap::new();
    let seen = create_dedupe_shards();
    let mut file_offset = 0;
    for (group, files) in file_groups.iter().zip(&files_by_group) {
        if files.is_empty() {
            continue;
        }
        merge_groups(
            &mut groups,
            aggregate_files_with_dedupe(
                &CodexAggregateRun {
                    sessions_dir: &group.dir,
                    files,
                    shared,
                    kind,
                    replay_plan: &replay_plan,
                    file_offset,
                },
                &seen,
            )?,
        );
        file_offset += files.len();
    }
    apply_recorded_usage_from_shards(&mut groups, &seen, shared, kind);
    Ok((groups, collect_dedupe_shards(&seen)))
}

#[cfg(test)]
pub(super) fn load_groups_from_directory(
    sessions_dir: &Path,
    shared: &SharedArgs,
    kind: AgentReportKind,
) -> Result<BTreeMap<String, CodexGroup>> {
    Ok(load_groups_from_directory_with_seen(sessions_dir, shared, kind)?.0)
}

fn load_groups_from_directory_with_seen(
    sessions_dir: &Path,
    shared: &SharedArgs,
    kind: AgentReportKind,
) -> Result<(BTreeMap<String, CodexGroup>, CodexDedupeMap)> {
    let all_files = paths::collect_codex_usage_files(sessions_dir);
    let files = paths::filter_codex_usage_files(sessions_dir, &all_files, shared);
    let replay_plan = if shared.since.is_some() || shared.until.is_some() {
        CodexReplayPlan::for_bounded_files(
            [(sessions_dir, files.as_slice())],
            [(sessions_dir, all_files.as_slice())],
            shared.single_thread,
        )
    } else {
        CodexReplayPlan::new([(sessions_dir, all_files.as_slice())], shared.single_thread)
    };
    let run = CodexAggregateRun {
        sessions_dir,
        files: &files,
        shared,
        kind,
        replay_plan: &replay_plan,
        file_offset: 0,
    };
    if shared.single_thread {
        let CodexAggregation { mut groups, seen } = aggregate_files_local_with_seen(&run)?;
        apply_recorded_usage_entries(&mut groups, seen.iter(), shared, kind);
        return Ok((groups, seen));
    }
    let seen = create_dedupe_shards();
    let mut groups = aggregate_files_parallel(&run, &seen)?;
    apply_recorded_usage_from_shards(&mut groups, &seen, shared, kind);
    Ok((groups, collect_dedupe_shards(&seen)))
}

fn aggregate_files_with_dedupe(
    run: &CodexAggregateRun<'_>,
    seen: &CodexDedupeShards,
) -> Result<BTreeMap<String, CodexGroup>> {
    if run.shared.single_thread {
        return aggregate_files(run, seen);
    }
    aggregate_files_parallel(run, seen)
}

fn aggregate_files(
    run: &CodexAggregateRun<'_>,
    seen: &CodexDedupeShards,
) -> Result<BTreeMap<String, CodexGroup>> {
    let mut groups = BTreeMap::new();
    let timezone =
        parse_tz(run.shared.timezone.as_deref()).or_else(|| Some(JiffTimeZone::system()));
    for (index, _) in run.files.iter().enumerate() {
        aggregate_file(run, index, timezone.as_ref(), seen, &mut groups)?;
    }
    Ok(groups)
}

fn aggregate_files_parallel(
    run: &CodexAggregateRun<'_>,
    seen: &CodexDedupeShards,
) -> Result<BTreeMap<String, CodexGroup>> {
    let worker_count = thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1)
        .min(run.files.len());
    if worker_count <= 1 {
        return aggregate_files(run, seen);
    }

    let chunks = crate::chunk_file_indexes_by_size(run.files, worker_count);
    thread::scope(|scope| {
        let mut handles = Vec::with_capacity(chunks.len());
        for chunk in chunks {
            handles.push(scope.spawn(move || {
                let mut groups = BTreeMap::new();
                let timezone = parse_tz(run.shared.timezone.as_deref())
                    .or_else(|| Some(JiffTimeZone::system()));
                for index in chunk {
                    aggregate_file(run, index, timezone.as_ref(), seen, &mut groups)?;
                }
                Result::<BTreeMap<String, CodexGroup>>::Ok(groups)
            }));
        }

        let mut groups = BTreeMap::new();
        for handle in handles {
            merge_groups(
                &mut groups,
                handle
                    .join()
                    .map_err(|_| crate::cli_error("codex worker panicked"))??,
            );
        }
        Ok(groups)
    })
}

fn aggregate_file(
    run: &CodexAggregateRun<'_>,
    file_index: usize,
    timezone: Option<&JiffTimeZone>,
    seen: &CodexDedupeShards,
    groups: &mut BTreeMap<String, CodexGroup>,
) -> Result<()> {
    let file = &run.files[file_index];
    let mut filter = run.replay_plan.filter(file);
    parser::visit_codex_session_file(run.sessions_dir, file, |event| {
        if !filter.keeps(&event) {
            return Ok(());
        }
        add_event_to_groups(
            &event,
            run.kind,
            timezone,
            run.shared,
            seen,
            groups,
            run.file_offset + file_index,
        )
    })
}

fn aggregate_files_local_with_seen(run: &CodexAggregateRun<'_>) -> Result<CodexAggregation> {
    let mut aggregation = CodexAggregation {
        groups: BTreeMap::new(),
        seen: FxHashMap::default(),
    };
    let timezone =
        parse_tz(run.shared.timezone.as_deref()).or_else(|| Some(JiffTimeZone::system()));
    for (index, _) in run.files.iter().enumerate() {
        aggregate_file_local(run, index, timezone.as_ref(), &mut aggregation)?;
    }
    Ok(aggregation)
}

fn aggregate_file_local(
    run: &CodexAggregateRun<'_>,
    file_index: usize,
    timezone: Option<&JiffTimeZone>,
    aggregation: &mut CodexAggregation,
) -> Result<()> {
    let file = &run.files[file_index];
    let mut filter = run.replay_plan.filter(file);
    parser::visit_codex_session_file(run.sessions_dir, file, |event| {
        if !filter.keeps(&event) {
            return Ok(());
        }
        add_event_to_groups_local(
            &event,
            run.kind,
            timezone,
            run.shared,
            aggregation,
            run.file_offset + file_index,
        )
    })
}

fn add_event_to_groups(
    event: &CodexTokenUsageEvent,
    kind: AgentReportKind,
    timezone: Option<&JiffTimeZone>,
    shared: &SharedArgs,
    seen: &CodexDedupeShards,
    groups: &mut BTreeMap<String, CodexGroup>,
    file_index: usize,
) -> Result<()> {
    let Some(model) = event.model.as_deref().filter(|model| !model.is_empty()) else {
        return Ok(());
    };
    let model = crate::model_aliases::resolve_model_name(model);
    let timestamp = parse_ts_timestamp(&event.timestamp)
        .ok_or_else(|| crate::cli_error(format!("Invalid Codex timestamp: {}", event.timestamp)))?;
    if !insert_event_key(event, timestamp, model.as_ref(), kind, seen, file_index) {
        return Ok(());
    }
    add_deduped_event_to_groups(
        event,
        model.as_ref(),
        timestamp,
        kind,
        timezone,
        shared,
        groups,
    )
}

fn add_event_to_groups_local(
    event: &CodexTokenUsageEvent,
    kind: AgentReportKind,
    timezone: Option<&JiffTimeZone>,
    shared: &SharedArgs,
    aggregation: &mut CodexAggregation,
    file_index: usize,
) -> Result<()> {
    let Some(model) = event.model.as_deref().filter(|model| !model.is_empty()) else {
        return Ok(());
    };
    let model = crate::model_aliases::resolve_model_name(model);
    let timestamp = parse_ts_timestamp(&event.timestamp)
        .ok_or_else(|| crate::cli_error(format!("Invalid Codex timestamp: {}", event.timestamp)))?;
    let key = codex_event_key(event, timestamp, model.as_ref(), kind);
    if !insert_dedupe_record(
        &mut aggregation.seen,
        key,
        event,
        model.as_ref(),
        kind,
        timestamp,
        file_index,
    ) {
        return Ok(());
    }
    add_deduped_event_to_groups(
        event,
        model.as_ref(),
        timestamp,
        kind,
        timezone,
        shared,
        &mut aggregation.groups,
    )
}

fn add_deduped_event_to_groups(
    event: &CodexTokenUsageEvent,
    model: &str,
    timestamp: crate::TimestampMs,
    kind: AgentReportKind,
    timezone: Option<&JiffTimeZone>,
    shared: &SharedArgs,
    groups: &mut BTreeMap<String, CodexGroup>,
) -> Result<()> {
    let Some(period) = codex_period_for(
        timestamp,
        Some(event.session_id.as_str()),
        kind,
        timezone,
        shared,
    ) else {
        return Ok(());
    };
    let group = groups.entry(period).or_default();
    accumulate_codex_event_into_group(group, event, model, timestamp, None);
    Ok(())
}

fn codex_period_for(
    timestamp: crate::TimestampMs,
    session_id: Option<&str>,
    kind: AgentReportKind,
    timezone: Option<&JiffTimeZone>,
    shared: &SharedArgs,
) -> Option<String> {
    let date = format_date_tz(timestamp, timezone);
    if shared.since.is_some() || shared.until.is_some() {
        let date_key = date.replace('-', "");
        if shared.since.as_ref().is_some_and(|since| &date_key < since)
            || shared.until.as_ref().is_some_and(|until| &date_key > until)
        {
            return None;
        }
    }
    Some(match kind {
        AgentReportKind::Daily => date,
        AgentReportKind::Weekly => week_start(&date, WeekDay::Monday).unwrap_or(date),
        AgentReportKind::Monthly => date[..7].to_string(),
        AgentReportKind::Session => session_id?.to_string(),
    })
}

fn accumulate_codex_event_into_group(
    group: &mut CodexGroup,
    event: &CodexTokenUsageEvent,
    model: &str,
    timestamp: crate::TimestampMs,
    recorded_service_tier: Option<CodexServiceTier>,
) {
    group.input_tokens += event.input_tokens;
    group.cached_input_tokens += event.cached_input_tokens;
    group.cache_creation_tokens += event.cache_creation_tokens;
    group.output_tokens += event.output_tokens;
    group.reasoning_output_tokens += event.reasoning_output_tokens;
    group.total_tokens += event.total_tokens;
    if group
        .last_activity
        .as_deref()
        .is_none_or(|current| event.timestamp.as_str() > current)
    {
        group.last_activity = Some(event.timestamp.clone());
    }

    let model_usage = group.models.entry(model.to_string()).or_default();
    accumulate_codex_event_into_model_usage(
        model_usage,
        event,
        model,
        timestamp,
        recorded_service_tier,
    );
}

fn accumulate_codex_event_into_model_usage(
    model_usage: &mut crate::CodexModelUsage,
    event: &CodexTokenUsageEvent,
    model: &str,
    timestamp: crate::TimestampMs,
    recorded_service_tier: Option<CodexServiceTier>,
) {
    model_usage.input_tokens += event.input_tokens;
    model_usage.cached_input_tokens += event.cached_input_tokens;
    model_usage.cache_creation_tokens += event.cache_creation_tokens;
    model_usage.output_tokens += event.output_tokens;
    model_usage.reasoning_output_tokens += event.reasoning_output_tokens;
    model_usage.total_tokens += event.total_tokens;
    // Each event is one request, so its input size decides the pricing tier
    // here; the summed totals cannot recover per-request context sizes. The
    // boundary is per model (OpenAI's 272K models and any future tier with a
    // different threshold) rather than a single global constant, matching the
    // threshold used to price the long-context buckets.
    let is_long_context = event.input_tokens > crate::pricing::long_context_split_threshold(model);
    if is_long_context {
        model_usage.long_context_input_tokens += event.input_tokens;
        model_usage.long_context_cached_input_tokens += event.cached_input_tokens;
        model_usage.long_context_cache_creation_tokens += event.cache_creation_tokens;
        model_usage.long_context_output_tokens += event.output_tokens;
    }
    if crate::has_time_dependent_pricing(model) {
        let timestamped_usage = model_usage
            .timestamped_usage
            .entry(timestamp.as_millis())
            .or_default();
        accumulate_codex_event_into_usage_bucket(
            &mut timestamped_usage.usage,
            event,
            is_long_context,
        );
        let recorded_usage = match recorded_service_tier {
            Some(CodexServiceTier::Standard) => {
                Some(&mut timestamped_usage.recorded_standard_usage)
            }
            Some(CodexServiceTier::Fast) => Some(&mut timestamped_usage.recorded_fast_usage),
            Some(CodexServiceTier::Flex) => Some(&mut timestamped_usage.recorded_flex_usage),
            None => None,
        };
        if let Some(recorded_usage) = recorded_usage {
            accumulate_codex_event_into_usage_bucket(recorded_usage, event, is_long_context);
        }
    }
    let recorded_usage = match recorded_service_tier {
        Some(CodexServiceTier::Standard) => Some(&mut model_usage.recorded_standard_usage),
        Some(CodexServiceTier::Fast) => Some(&mut model_usage.recorded_fast_usage),
        Some(CodexServiceTier::Flex) => Some(&mut model_usage.recorded_flex_usage),
        None => None,
    };
    if let Some(recorded_usage) = recorded_usage {
        accumulate_codex_event_into_usage_bucket(recorded_usage, event, is_long_context);
    }
    model_usage.is_fallback |= event.is_fallback_model;
}

fn accumulate_codex_event_into_usage_bucket(
    usage: &mut CodexUsageBucket,
    event: &CodexTokenUsageEvent,
    is_long_context: bool,
) {
    usage.input_tokens += event.input_tokens;
    usage.cached_input_tokens += event.cached_input_tokens;
    usage.cache_creation_tokens += event.cache_creation_tokens;
    usage.output_tokens += event.output_tokens;
    if is_long_context {
        usage.long_context_input_tokens += event.input_tokens;
        usage.long_context_cached_input_tokens += event.cached_input_tokens;
        usage.long_context_cache_creation_tokens += event.cache_creation_tokens;
        usage.long_context_output_tokens += event.output_tokens;
    }
}

fn merge_codex_usage_bucket(target: &mut CodexUsageBucket, source: CodexUsageBucket) {
    target.input_tokens += source.input_tokens;
    target.cached_input_tokens += source.cached_input_tokens;
    target.cache_creation_tokens += source.cache_creation_tokens;
    target.output_tokens += source.output_tokens;
    target.long_context_input_tokens += source.long_context_input_tokens;
    target.long_context_cached_input_tokens += source.long_context_cached_input_tokens;
    target.long_context_cache_creation_tokens += source.long_context_cache_creation_tokens;
    target.long_context_output_tokens += source.long_context_output_tokens;
}

fn merge_recorded_codex_usage(
    model_usage: &mut crate::CodexModelUsage,
    model: &str,
    timestamp: crate::TimestampMs,
    service_tier: CodexServiceTier,
    usage: CodexUsageBucket,
) {
    let recorded_usage = match service_tier {
        CodexServiceTier::Standard => &mut model_usage.recorded_standard_usage,
        CodexServiceTier::Fast => &mut model_usage.recorded_fast_usage,
        CodexServiceTier::Flex => &mut model_usage.recorded_flex_usage,
    };
    merge_codex_usage_bucket(recorded_usage, usage);

    if crate::has_time_dependent_pricing(model) {
        let timestamped_usage = model_usage
            .timestamped_usage
            .entry(timestamp.as_millis())
            .or_default();
        let recorded_usage = match service_tier {
            CodexServiceTier::Standard => &mut timestamped_usage.recorded_standard_usage,
            CodexServiceTier::Fast => &mut timestamped_usage.recorded_fast_usage,
            CodexServiceTier::Flex => &mut timestamped_usage.recorded_flex_usage,
        };
        merge_codex_usage_bucket(recorded_usage, usage);
    }
}

fn apply_recorded_usage_from_shards(
    groups: &mut BTreeMap<String, CodexGroup>,
    seen: &CodexDedupeShards,
    shared: &SharedArgs,
    kind: AgentReportKind,
) {
    for shard in seen {
        let records = shard.lock().unwrap();
        apply_recorded_usage_entries(groups, records.iter(), shared, kind);
    }
}

fn apply_recorded_usage_entries<'a>(
    groups: &mut BTreeMap<String, CodexGroup>,
    records: impl IntoIterator<Item = (&'a CodexEventKey, &'a CodexDedupeRecord)>,
    shared: &SharedArgs,
    kind: AgentReportKind,
) {
    let timezone = parse_tz(shared.timezone.as_deref()).or_else(|| Some(JiffTimeZone::system()));
    for (key, record) in records {
        if let Some(compaction) = &record.compaction {
            // Workers may encounter a later file first. Compaction usage is
            // added only after every worker has selected the first file's copy.
            let service_tier =
                super::speed::effective_service_tier(record.service_tier, compaction.timestamp);
            if let Some(period) = codex_period_for(
                compaction.timestamp,
                Some(&compaction.event.session_id),
                kind,
                timezone.as_ref(),
                shared,
            ) {
                accumulate_codex_event_into_group(
                    groups.entry(period).or_default(),
                    &compaction.event,
                    &record.model,
                    compaction.timestamp,
                    service_tier,
                );
            }
            continue;
        }
        let CodexEventKey::Usage(key) = key else {
            continue;
        };
        let timestamp = crate::TimestampMs::from_millis(key.timestamp_ms);
        let service_tier = super::speed::effective_service_tier(record.service_tier, timestamp);
        let Some(service_tier) = service_tier else {
            continue;
        };
        let Some(period) = codex_period_for(
            timestamp,
            record.session_id.as_deref(),
            kind,
            timezone.as_ref(),
            shared,
        ) else {
            continue;
        };
        let Some(group) = groups.get_mut(&period) else {
            continue;
        };
        let Some(model_usage) = group.models.get_mut(record.model.as_str()) else {
            continue;
        };
        let is_long_context =
            key.input_tokens > crate::pricing::long_context_split_threshold(record.model.as_str());
        let usage = CodexUsageBucket {
            input_tokens: key.input_tokens,
            cached_input_tokens: key.cached_input_tokens,
            cache_creation_tokens: key.cache_creation_tokens,
            output_tokens: key.output_tokens,
            long_context_input_tokens: if is_long_context { key.input_tokens } else { 0 },
            long_context_cached_input_tokens: if is_long_context {
                key.cached_input_tokens
            } else {
                0
            },
            long_context_cache_creation_tokens: if is_long_context {
                key.cache_creation_tokens
            } else {
                0
            },
            long_context_output_tokens: if is_long_context {
                key.output_tokens
            } else {
                0
            },
        };
        merge_recorded_codex_usage(
            model_usage,
            record.model.as_str(),
            crate::TimestampMs::from_millis(key.timestamp_ms),
            service_tier,
            usage,
        );
    }
}

fn create_dedupe_shards() -> Vec<Mutex<CodexDedupeMap>> {
    let shard_count = thread::available_parallelism()
        .map(usize::from)
        .unwrap_or(1);
    (0..shard_count.max(1))
        .map(|_| Mutex::new(FxHashMap::default()))
        .collect()
}

fn collect_dedupe_shards(seen: &CodexDedupeShards) -> CodexDedupeMap {
    seen.iter()
        .flat_map(|shard| {
            shard
                .lock()
                .unwrap()
                .iter()
                .map(|(key, record)| (key.clone(), record.clone()))
                .collect::<Vec<_>>()
        })
        .collect()
}

fn insert_event_key(
    event: &CodexTokenUsageEvent,
    timestamp: crate::TimestampMs,
    model: &str,
    kind: AgentReportKind,
    seen: &CodexDedupeShards,
    file_index: usize,
) -> bool {
    let key = codex_event_key(event, timestamp, model, kind);
    let mut hasher = FxHasher::default();
    key.hash(&mut hasher);
    let shard_index = hasher.finish() as usize % seen.len();
    insert_dedupe_record(
        &mut seen[shard_index].lock().unwrap(),
        key,
        event,
        model,
        kind,
        timestamp,
        file_index,
    )
}

fn insert_dedupe_record(
    seen: &mut CodexDedupeMap,
    key: CodexEventKey,
    event: &CodexTokenUsageEvent,
    model: &str,
    kind: AgentReportKind,
    timestamp: crate::TimestampMs,
    file_index: usize,
) -> bool {
    if let Some(record) = seen.get_mut(&key) {
        record.service_tier = merge_codex_service_tiers(record.service_tier, event.service_tier);
        if let Some(compaction) = record.compaction.as_mut()
            && file_index < compaction.file_index
        {
            compaction.file_index = file_index;
            compaction.timestamp = timestamp;
            compaction.event = event.clone();
            record.model = CompactString::new(model);
            record.session_id =
                (kind == AgentReportKind::Session).then(|| CompactString::new(&event.session_id));
        }
        return false;
    }
    seen.insert(
        key,
        CodexDedupeRecord {
            service_tier: event.service_tier,
            model: CompactString::new(model),
            session_id: (kind == AgentReportKind::Session)
                .then(|| CompactString::new(&event.session_id)),
            compaction: event.response_id.as_ref().map(|_| {
                Box::new(CodexCompactionEvent {
                    file_index,
                    timestamp,
                    event: event.clone(),
                })
            }),
        },
    );
    event.response_id.is_none()
}

fn codex_event_key(
    event: &CodexTokenUsageEvent,
    timestamp: crate::TimestampMs,
    model: &str,
    kind: AgentReportKind,
) -> CodexEventKey {
    if let Some(response_id) = &event.response_id {
        return CodexEventKey::Response(CompactString::new(response_id));
    }
    let (session_hash, session_len) = if kind == AgentReportKind::Session {
        (hash_text(&event.session_id), event.session_id.len())
    } else {
        (0, 0)
    };
    CodexEventKey::Usage(CodexUsageKey {
        session_hash,
        session_len,
        timestamp_ms: timestamp.as_millis(),
        model_hash: hash_text(model),
        model_len: model.len(),
        input_tokens: event.input_tokens,
        cached_input_tokens: event.cached_input_tokens,
        cache_creation_tokens: event.cache_creation_tokens,
        output_tokens: event.output_tokens,
        reasoning_output_tokens: event.reasoning_output_tokens,
        total_tokens: event.total_tokens,
    })
}

fn hash_text(value: &str) -> u64 {
    let mut hasher = FxHasher::default();
    value.hash(&mut hasher);
    hasher.finish()
}

pub(super) fn merge_groups(
    target: &mut BTreeMap<String, CodexGroup>,
    source: BTreeMap<String, CodexGroup>,
) {
    for (period, group) in source {
        let target_group = target.entry(period).or_default();
        target_group.input_tokens += group.input_tokens;
        target_group.cached_input_tokens += group.cached_input_tokens;
        target_group.cache_creation_tokens += group.cache_creation_tokens;
        target_group.output_tokens += group.output_tokens;
        target_group.reasoning_output_tokens += group.reasoning_output_tokens;
        target_group.total_tokens += group.total_tokens;
        if target_group.last_activity.as_deref().is_none_or(|current| {
            group
                .last_activity
                .as_deref()
                .is_some_and(|next| next > current)
        }) {
            target_group.last_activity = group.last_activity;
        }
        for (model, usage) in group.models {
            let target_usage = target_group.models.entry(model).or_default();
            merge_codex_model_usage(target_usage, usage);
        }
    }
}

fn merge_codex_model_usage(target: &mut crate::CodexModelUsage, source: crate::CodexModelUsage) {
    target.input_tokens += source.input_tokens;
    target.cached_input_tokens += source.cached_input_tokens;
    target.cache_creation_tokens += source.cache_creation_tokens;
    target.output_tokens += source.output_tokens;
    target.reasoning_output_tokens += source.reasoning_output_tokens;
    target.total_tokens += source.total_tokens;
    target.long_context_input_tokens += source.long_context_input_tokens;
    target.long_context_cached_input_tokens += source.long_context_cached_input_tokens;
    target.long_context_cache_creation_tokens += source.long_context_cache_creation_tokens;
    target.long_context_output_tokens += source.long_context_output_tokens;
    merge_codex_usage_bucket(
        &mut target.recorded_standard_usage,
        source.recorded_standard_usage,
    );
    merge_codex_usage_bucket(&mut target.recorded_fast_usage, source.recorded_fast_usage);
    merge_codex_usage_bucket(&mut target.recorded_flex_usage, source.recorded_flex_usage);
    for (timestamp, usage) in source.timestamped_usage {
        let target_usage = target.timestamped_usage.entry(timestamp).or_default();
        merge_codex_usage_bucket(&mut target_usage.usage, usage.usage);
        merge_codex_usage_bucket(
            &mut target_usage.recorded_standard_usage,
            usage.recorded_standard_usage,
        );
        merge_codex_usage_bucket(
            &mut target_usage.recorded_fast_usage,
            usage.recorded_fast_usage,
        );
        merge_codex_usage_bucket(
            &mut target_usage.recorded_flex_usage,
            usage.recorded_flex_usage,
        );
    }
    target.is_fallback |= source.is_fallback;
}

pub fn aggregate_events(
    events: &[CodexTokenUsageEvent],
    kind: AgentReportKind,
    timezone: Option<&str>,
) -> Result<BTreeMap<String, CodexGroup>> {
    let mut groups = BTreeMap::new();
    let mut seen_compaction_responses = FxHashSet::default();
    let mut compaction_tiers = FxHashMap::default();
    // Match loader and streaming aggregation: a copied record can supply a
    // tier missing from the first copy, without changing its usage or owner.
    for event in events {
        if let Some(response_id) = event.response_id.as_deref()
            && event
                .model
                .as_deref()
                .is_some_and(|model| !model.is_empty())
        {
            let tier = compaction_tiers.entry(response_id).or_insert(None);
            *tier = merge_codex_service_tiers(*tier, event.service_tier);
        }
    }
    let timezone = parse_tz(timezone).or_else(|| Some(JiffTimeZone::system()));
    for event in events {
        let Some(model) = event.model.as_deref().filter(|model| !model.is_empty()) else {
            continue;
        };
        if let Some(response_id) = event.response_id.as_deref()
            && !seen_compaction_responses.insert(response_id)
        {
            continue;
        }
        let merged_event = event.response_id.as_deref().map(|response_id| {
            let mut merged = event.clone();
            merged.service_tier = compaction_tiers[response_id];
            merged
        });
        let event = merged_event.as_ref().unwrap_or(event);
        let timestamp = parse_ts_timestamp(&event.timestamp).ok_or_else(|| {
            crate::cli_error(format!("Invalid Codex timestamp: {}", event.timestamp))
        })?;
        let date = format_date_tz(timestamp, timezone.as_ref());
        let period = match kind {
            AgentReportKind::Daily => date,
            AgentReportKind::Weekly => week_start(&date, WeekDay::Monday).unwrap_or(date),
            AgentReportKind::Monthly => date[..7].to_string(),
            AgentReportKind::Session => event.session_id.clone(),
        };
        let group = groups.entry(period).or_insert_with(CodexGroup::default);
        let model = crate::model_aliases::resolve_model_name(model);
        accumulate_codex_event_into_group(
            group,
            event,
            model.as_ref(),
            timestamp,
            super::speed::effective_service_tier(event.service_tier, timestamp),
        );
    }
    Ok(groups)
}

pub fn filter_events_by_date(
    events: &mut Vec<CodexTokenUsageEvent>,
    shared: &SharedArgs,
) -> Result<()> {
    if shared.since.is_none() && shared.until.is_none() {
        return Ok(());
    }
    let timezone = parse_tz(shared.timezone.as_deref()).or_else(|| Some(JiffTimeZone::system()));
    let mut kept = Vec::with_capacity(events.len());
    for event in events.drain(..) {
        let timestamp = parse_ts_timestamp(&event.timestamp).ok_or_else(|| {
            crate::cli_error(format!("Invalid Codex timestamp: {}", event.timestamp))
        })?;
        let date = format_date_tz(timestamp, timezone.as_ref()).replace('-', "");
        if shared.since.as_ref().is_none_or(|since| &date >= since)
            && shared.until.as_ref().is_none_or(|until| &date <= until)
        {
            kept.push(event);
        }
    }
    *events = kept;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    use ccusage_test_support::{EnvVarsGuard, Fixture, fs_fixture};
    use serde_json::json;

    use crate::{
        CodexModelUsage, PricingMap, cli::CodexSpeed, model_aliases::set_model_aliases_for_tests,
        paths::CodexUsageSource, replay,
    };

    #[test]
    fn prices_untiered_historical_fast_events_in_the_date_filtered_path() {
        // `ccusage daily --since/--until` aggregates raw events instead of
        // reading the group cache. Both paths must resolve the historical fast
        // window the same way, or a date-filtered unified report prices
        // pre-cutoff personal usage at 1x while `ccusage codex daily` uses 2x.
        let event = |timestamp: &str| CodexTokenUsageEvent {
            session_id: "session-1".to_string(),
            response_id: None,
            timestamp: timestamp.to_string(),
            model: Some("gpt-5.3-codex".to_string()),
            input_tokens: 1_000_000,
            cached_input_tokens: 0,
            cache_creation_tokens: 0,
            output_tokens: 0,
            reasoning_output_tokens: 0,
            total_tokens: 1_000_000,
            is_fallback_model: false,
            service_tier: None,
        };

        let groups = aggregate_events(
            &[
                event("2026-04-10T01:00:00.000Z"),
                event("2026-05-10T01:00:00.000Z"),
            ],
            AgentReportKind::Daily,
            Some("UTC"),
        )
        .unwrap();

        let fast_tokens = |period: &str| {
            groups[period].models["gpt-5.3-codex"]
                .recorded_fast_usage
                .input_tokens
        };
        // 2026-04-10 sits in a historical fast window, 2026-05-10 in the gap.
        assert_eq!(fast_tokens("2026-04-10"), 1_000_000);
        assert_eq!(fast_tokens("2026-05-10"), 0);
    }

    #[test]
    fn compaction_attribution_uses_file_order_when_workers_finish_in_reverse() {
        let first = CodexTokenUsageEvent {
            session_id: "first-session".into(),
            response_id: Some("response-1".into()),
            timestamp: "2026-09-01T00:00:01Z".into(),
            model: Some("gpt-5".into()),
            input_tokens: 300,
            cached_input_tokens: 0,
            cache_creation_tokens: 0,
            output_tokens: 20,
            reasoning_output_tokens: 0,
            total_tokens: 320,
            is_fallback_model: true,
            service_tier: Some(CodexServiceTier::Standard),
        };
        let mut copied = first.clone();
        copied.session_id = "copied-session".into();
        copied.timestamp = "2026-09-02T00:00:01Z".into();
        copied.model = Some("gpt-5-mini".into());
        copied.input_tokens = 500;
        copied.total_tokens = 520;
        copied.service_tier = Some(CodexServiceTier::Fast);
        let shared = SharedArgs {
            timezone: Some("UTC".into()),
            ..SharedArgs::default()
        };
        let seen = create_dedupe_shards();
        let mut groups = BTreeMap::new();
        for (event, file_index) in [(&copied, 1), (&first, 0)] {
            add_event_to_groups(
                event,
                AgentReportKind::Session,
                None,
                &shared,
                &seen,
                &mut groups,
                file_index,
            )
            .unwrap();
        }
        apply_recorded_usage_from_shards(&mut groups, &seen, &shared, AgentReportKind::Session);

        assert_eq!(groups.len(), 1);
        let group = &groups["first-session"];
        assert_eq!(group.total_tokens, 320);
        assert_eq!(group.last_activity.as_deref(), Some("2026-09-01T00:00:01Z"));
        assert_eq!(
            group.models["gpt-5"].recorded_standard_usage.input_tokens,
            300
        );
    }

    #[test]
    fn selects_codex_period_for_each_report_kind() {
        let timestamp = parse_ts_timestamp("2026-05-29T08:01:00.000Z").unwrap();
        let timezone = parse_tz(Some("UTC")).unwrap();
        let shared = SharedArgs::default();

        for (kind, expected) in [
            (AgentReportKind::Daily, "2026-05-29"),
            (AgentReportKind::Weekly, "2026-05-25"),
            (AgentReportKind::Monthly, "2026-05"),
            (AgentReportKind::Session, "sessions/child.jsonl"),
        ] {
            assert_eq!(
                codex_period_for(
                    timestamp,
                    Some("sessions/child.jsonl"),
                    kind,
                    Some(&timezone),
                    &shared,
                )
                .as_deref(),
                Some(expected),
            );
        }
    }

    #[test]
    fn stores_timestamped_usage_only_for_time_dependent_models() {
        let event = |model: &str| CodexTokenUsageEvent {
            session_id: "session-1".to_string(),
            response_id: None,
            timestamp: "2026-08-17T01:00:00.000Z".to_string(),
            model: Some(model.to_string()),
            input_tokens: 1_000_000,
            cached_input_tokens: 0,
            cache_creation_tokens: 0,
            output_tokens: 0,
            reasoning_output_tokens: 0,
            total_tokens: 1_000_000,
            is_fallback_model: false,
            service_tier: None,
        };
        let groups = aggregate_events(
            &[event("gpt-5"), event("deepseek-v4-flash")],
            AgentReportKind::Daily,
            Some("UTC"),
        )
        .unwrap();
        let models = &groups["2026-08-17"].models;

        assert!(models["gpt-5"].timestamped_usage.is_empty());
        assert_eq!(models["deepseek-v4-flash"].timestamped_usage.len(), 1);
    }

    #[test]
    fn records_flex_usage_in_model_buckets() {
        let event = CodexTokenUsageEvent {
            session_id: "session-1".to_string(),
            timestamp: "2026-08-17T01:00:00.000Z".to_string(),
            model: Some("gpt-test".to_string()),
            input_tokens: 1_000,
            cached_input_tokens: 100,
            cache_creation_tokens: 50,
            output_tokens: 25,
            reasoning_output_tokens: 5,
            total_tokens: 1_025,
            is_fallback_model: false,
            service_tier: Some(CodexServiceTier::Flex),
            response_id: None,
        };

        let groups = aggregate_events(&[event], AgentReportKind::Daily, Some("UTC")).unwrap();
        let usage = &groups["2026-08-17"].models["gpt-test"];

        assert_eq!(usage.input_tokens, 1_000);
        assert_eq!(usage.recorded_flex_usage.input_tokens, 1_000);
        assert_eq!(usage.recorded_flex_usage.cached_input_tokens, 100);
        assert_eq!(usage.recorded_flex_usage.cache_creation_tokens, 50);
        assert_eq!(usage.recorded_flex_usage.output_tokens, 25);
    }

    #[test]
    fn omits_codex_period_outside_date_bounds() {
        let timezone = parse_tz(Some("UTC")).unwrap();
        let shared = SharedArgs {
            since: Some("20260528".to_string()),
            until: Some("20260530".to_string()),
            ..SharedArgs::default()
        };

        for timestamp in ["2026-05-27T23:59:59.000Z", "2026-05-31T00:00:00.000Z"] {
            assert_eq!(
                codex_period_for(
                    parse_ts_timestamp(timestamp).unwrap(),
                    Some("sessions/child.jsonl"),
                    AgentReportKind::Daily,
                    Some(&timezone),
                    &shared,
                ),
                None,
            );
        }
    }

    #[test]
    fn omits_session_period_without_session_id() {
        let timestamp = parse_ts_timestamp("2026-05-29T08:01:00.000Z").unwrap();
        let timezone = parse_tz(Some("UTC")).unwrap();

        assert_eq!(
            codex_period_for(
                timestamp,
                None,
                AgentReportKind::Session,
                Some(&timezone),
                &SharedArgs::default(),
            ),
            None,
        );
    }

    #[test]
    fn append_cache_persists_parser_state_for_incremental_updates() {
        let settings_line = json!({
            "timestamp": "2026-07-10T22:22:38.959Z",
            "type": "event_msg",
            "payload": {
                "type": "thread_settings_applied",
                "thread_settings": { "service_tier": "priority" },
            },
        })
        .to_string();
        let context_line = json!({
            "timestamp": "2026-07-10T22:22:39.013Z",
            "type": "turn_context",
            "payload": { "model": "gpt-test" },
        })
        .to_string();
        let usage_line = |timestamp: &str| {
            json!({
                "timestamp": timestamp,
                "type": "event_msg",
                "payload": {
                    "type": "token_count",
                    "info": {
                        "last_token_usage": {
                            "input_tokens": 1,
                            "cached_input_tokens": 0,
                            "output_tokens": 0,
                            "reasoning_output_tokens": 0,
                            "total_tokens": 1,
                        },
                    },
                },
            })
            .to_string()
        };
        let first_usage = usage_line("2026-07-10T22:22:47.188Z");
        let appended_usage = usage_line("2026-07-10T22:23:47.188Z");
        let initial = format!("{settings_line}\n{context_line}\n{first_usage}\n");
        let fixture = fs_fixture!({
            "codex/sessions/session.jsonl": &initial,
        });
        let cache = Fixture::new();
        let _env = EnvVarsGuard::set_many([
            ("CODEX_HOME", Some(fixture.path("codex").into_os_string())),
            (
                "XDG_CACHE_HOME",
                Some(cache.root().as_os_str().to_os_string()),
            ),
        ]);
        let shared = SharedArgs {
            json: true,
            offline: true,
            timezone: Some("UTC".to_string()),
            ..SharedArgs::default()
        };

        let first = load_groups(&shared, AgentReportKind::Daily).unwrap();
        let cache_dir = cache.path("ccusage/usage-rust");
        // The directory also holds the per-file events cache, so pick the
        // grouped entry by name instead of taking whichever comes first.
        let cache_file = std::fs::read_dir(cache_dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("codex-Daily-"))
            })
            .expect("grouped codex cache entry");
        let cached_json = std::fs::read_to_string(cache_file).unwrap();
        assert!(
            cached_json.contains("\"parser_states\""),
            "group cache must retain parser state for append-only updates"
        );

        std::fs::write(
            fixture.path("codex/sessions/session.jsonl"),
            format!("{initial}{appended_usage}\n"),
        )
        .unwrap();
        let appended = load_groups(&shared, AgentReportKind::Daily).unwrap();

        assert_eq!(first["2026-07-10"].input_tokens, 1);
        assert_eq!(appended["2026-07-10"].input_tokens, 2);
        assert_eq!(
            appended["2026-07-10"].models["gpt-test"]
                .recorded_fast_usage
                .input_tokens,
            2
        );
    }

    #[test]
    fn append_cache_preserves_a_pending_unknown_tier() {
        let fixture = fs_fixture!({
            "codex/sessions/session.jsonl": [
                json!({
                    "timestamp": "2026-07-10T22:22:38.959Z",
                    "type": "event_msg",
                    "payload": {
                        "type": "thread_settings_applied",
                        "thread_settings": { "service_tier": "priority" },
                    },
                })
                .to_string(),
                json!({
                    "timestamp": "2026-07-10T22:22:39.013Z",
                    "type": "turn_context",
                    "payload": { "model": "gpt-test" },
                })
                .to_string(),
                json!({
                    "timestamp": "2026-07-10T22:22:47.188Z",
                    "type": "event_msg",
                    "payload": {
                        "type": "token_count",
                        "info": {
                            "last_token_usage": {
                                "input_tokens": 1,
                                "cached_input_tokens": 0,
                                "output_tokens": 0,
                                "total_tokens": 1,
                            },
                        },
                    },
                })
                .to_string(),
                json!({
                    "timestamp": "2026-07-10T22:23:00.000Z",
                    "type": "event_msg",
                    "payload": {
                        "type": "thread_settings_applied",
                        "thread_settings": { "service_tier": "unknown" },
                    },
                })
                .to_string(),
            ]
            .join("\n") + "\n",
        });
        let cache = Fixture::new();
        let _env = EnvVarsGuard::set_many([
            ("CODEX_HOME", Some(fixture.path("codex").into_os_string())),
            (
                "XDG_CACHE_HOME",
                Some(cache.root().as_os_str().to_os_string()),
            ),
        ]);
        let shared = SharedArgs {
            json: true,
            offline: true,
            timezone: Some("UTC".to_string()),
            ..SharedArgs::default()
        };

        load_groups(&shared, AgentReportKind::Daily).unwrap();
        let appended = [
            json!({
                "timestamp": "2026-07-10T22:23:01.000Z",
                "type": "turn_context",
                "payload": { "model": "gpt-test" },
            })
            .to_string(),
            json!({
                "timestamp": "2026-07-10T22:23:02.000Z",
                "type": "event_msg",
                "payload": {
                    "type": "token_count",
                    "info": {
                        "last_token_usage": {
                            "input_tokens": 2,
                            "cached_input_tokens": 0,
                            "output_tokens": 0,
                            "total_tokens": 2,
                        },
                    },
                },
            })
            .to_string(),
        ]
        .join("\n");
        let path = fixture.path("codex/sessions/session.jsonl");
        let mut contents = std::fs::read_to_string(&path).unwrap();
        contents.push_str(&appended);
        contents.push('\n');
        std::fs::write(path, contents).unwrap();

        let groups = load_groups(&shared, AgentReportKind::Daily).unwrap();
        let usage = &groups["2026-07-10"].models["gpt-test"];
        assert_eq!(usage.input_tokens, 3);
        assert_eq!(usage.recorded_fast_usage.input_tokens, 1);
        assert_eq!(usage.recorded_standard_usage.input_tokens, 0);
    }

    #[test]
    fn append_cache_matches_a_compaction_marker_appended_after_its_usage_record() {
        let fixture = fs_fixture!({
            "codex/sessions/session.jsonl": [
                json!({
                    "timestamp": "2026-09-01T00:00:00.000Z",
                    "type": "turn_context",
                    "payload": { "model": "gpt-test" },
                })
                .to_string(),
                json!({
                    "timestamp": "2026-09-01T00:00:01.000Z",
                    "type": "token_usage_record",
                    "payload": {
                        "response_id": "compaction-1",
                        "usage": { "input_tokens": 300, "output_tokens": 30 },
                    },
                })
                .to_string(),
            ]
            .join("\n") + "\n",
        });
        let cache = Fixture::new();
        let _env = EnvVarsGuard::set_many([
            ("CODEX_HOME", Some(fixture.path("codex").into_os_string())),
            (
                "XDG_CACHE_HOME",
                Some(cache.root().as_os_str().to_os_string()),
            ),
        ]);
        let shared = SharedArgs {
            json: true,
            offline: true,
            timezone: Some("UTC".to_string()),
            ..SharedArgs::default()
        };

        // An unmatched usage record is not counted yet.
        assert!(
            load_groups(&shared, AgentReportKind::Daily)
                .unwrap()
                .is_empty()
        );

        let path = fixture.path("codex/sessions/session.jsonl");
        let mut contents = std::fs::read_to_string(&path).unwrap();
        contents.push_str(
            &json!({
                "timestamp": "2026-09-01T00:00:02.000Z",
                "type": "compacted",
                "payload": { "compaction_response_id": "compaction-1" },
            })
            .to_string(),
        );
        contents.push('\n');
        std::fs::write(path, contents).unwrap();

        // The cached parser state still holds the pending record, so the
        // appended marker releases it without a full rebuild.
        let groups = load_groups(&shared, AgentReportKind::Daily).unwrap();
        assert_eq!(groups["2026-09-01"].input_tokens, 300);
        assert_eq!(groups["2026-09-01"].total_tokens, 330);
    }

    #[test]
    fn append_cache_skips_history_copied_into_a_fork() {
        let token_count = |timestamp: &str, input_tokens: u64| {
            json!({
                "timestamp": timestamp,
                "type": "event_msg",
                "payload": {
                    "type": "token_count",
                    "info": {
                        "last_token_usage": {
                            "input_tokens": input_tokens,
                            "output_tokens": 0,
                            "total_tokens": input_tokens,
                        },
                    },
                },
            })
            .to_string()
        };
        let lines = |lines: &[String]| lines.join("\n") + "\n";
        let turn_context = json!({
            "type": "turn_context",
            "payload": { "model": "gpt-test" },
        })
        .to_string();
        let fixture = fs_fixture!({
            "codex/sessions/a-parent.jsonl": lines(&[
                json!({
                    "timestamp": "2026-09-01T00:00:00.000Z",
                    "type": "session_meta",
                    "payload": { "id": "parent" },
                })
                .to_string(),
                turn_context.clone(),
                token_count("2026-09-01T00:00:01.000Z", 100),
                token_count("2026-09-01T00:00:02.000Z", 200),
            ]),
        });
        let cache = Fixture::new();
        let _env = EnvVarsGuard::set_many([
            ("CODEX_HOME", Some(fixture.path("codex").into_os_string())),
            (
                "XDG_CACHE_HOME",
                Some(cache.root().as_os_str().to_os_string()),
            ),
        ]);
        let shared = SharedArgs {
            json: true,
            offline: true,
            timezone: Some("UTC".to_string()),
            ..SharedArgs::default()
        };
        let total =
            || load_groups(&shared, AgentReportKind::Daily).unwrap()["2026-09-01"].input_tokens;
        assert_eq!(total(), 300);

        // A fork appears holding only the history it copied, rewritten to the
        // fork instant. It adds nothing, and is left mid-match.
        let child = fixture.path("codex/sessions/b-child.jsonl");
        std::fs::write(
            &child,
            lines(&[
                json!({
                    "timestamp": "2026-09-01T00:01:00.000Z",
                    "type": "session_meta",
                    "payload": { "id": "child", "forked_from_id": "parent" },
                })
                .to_string(),
                turn_context,
                token_count("2026-09-01T00:01:00.010Z", 100),
                token_count("2026-09-01T00:01:00.020Z", 200),
            ]),
        )
        .unwrap();
        assert_eq!(total(), 300);

        // The fork's own first turn counts once the copy has been matched.
        let mut contents = std::fs::read_to_string(&child).unwrap();
        contents.push_str(&lines(&[token_count("2026-09-01T00:02:00.000Z", 50)]));
        std::fs::write(&child, contents).unwrap();
        assert_eq!(total(), 350);
    }

    #[test]
    fn same_size_rewrite_rebuilds_the_group_cache() {
        let usage_line = |input_tokens: u64| {
            json!({
                "timestamp": "2026-07-09T08:01:00.000Z",
                "type": "event_msg",
                "payload": {
                    "type": "token_count",
                    "info": {
                        "model": "gpt-5.2",
                        "last_token_usage": {
                            "input_tokens": input_tokens,
                            "cached_input_tokens": 0,
                            "output_tokens": 10,
                            "total_tokens": input_tokens + 10,
                        },
                    },
                },
            })
            .to_string()
                + "\n"
        };
        let first_line = usage_line(100);
        let second_line = usage_line(200);
        assert_eq!(first_line.len(), second_line.len());
        let fixture = fs_fixture!({
            "codex/sessions/session.jsonl": &first_line,
        });
        let cache = Fixture::new();
        let _env = EnvVarsGuard::set_many([
            ("CODEX_HOME", Some(fixture.path("codex").into_os_string())),
            (
                "XDG_CACHE_HOME",
                Some(cache.root().as_os_str().to_os_string()),
            ),
        ]);
        let shared = SharedArgs {
            json: true,
            offline: true,
            timezone: Some("UTC".to_string()),
            ..SharedArgs::default()
        };

        let first = load_groups(&shared, AgentReportKind::Daily).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(2));
        std::fs::write(fixture.path("codex/sessions/session.jsonl"), second_line).unwrap();
        let second = load_groups(&shared, AgentReportKind::Daily).unwrap();

        assert_eq!(first["2026-07-09"].input_tokens, 100);
        assert_eq!(second["2026-07-09"].input_tokens, 200);
    }

    #[test]
    fn skips_historical_files_before_parsing_but_keeps_long_running_sessions() {
        let usage_line = |timestamp: &str, input_tokens: u64| {
            json!({
                "timestamp": timestamp,
                "type": "event_msg",
                "payload": {
                    "type": "token_count",
                    "info": {
                        "model": "gpt-5",
                        "last_token_usage": {
                            "input_tokens": input_tokens,
                            "cached_input_tokens": 0,
                            "output_tokens": 1,
                            "total_tokens": input_tokens + 1,
                        },
                    },
                },
            })
            .to_string()
        };
        let historical = [
            json!({
                "timestamp": "2025-01-01T08:00:00.000Z",
                "type": "session_meta",
                "payload": {"id": "historical"},
            })
            .to_string(),
            usage_line("2026-03-15T08:01:00.000Z", 999),
        ]
        .join("\n");
        let long_running = [
            json!({
                "timestamp": "2026-01-01T08:00:00.000Z",
                "type": "session_meta",
                "payload": {"id": "long-running"},
            })
            .to_string(),
            usage_line("2026-01-01T08:01:00.000Z", 10),
            usage_line("2026-03-15T08:01:00.000Z", 100),
        ]
        .join("\n");
        let fixture = fs_fixture!({
            "sessions/2025/01/01/historical.jsonl": &historical,
            "sessions/2026/01/01/long-running.jsonl": &long_running,
        });
        let historical_path = fixture.path("sessions/2025/01/01/historical.jsonl");
        let long_running_path = fixture.path("sessions/2026/01/01/long-running.jsonl");
        crate::paths::set_file_modified(
            &historical_path,
            parse_ts_timestamp("2025-01-01T08:01:00.000Z").unwrap(),
        );
        crate::paths::set_file_modified(
            &long_running_path,
            parse_ts_timestamp("2026-03-15T08:01:00.000Z").unwrap(),
        );
        let shared = SharedArgs {
            since: Some("20260315".to_string()),
            until: Some("20260315".to_string()),
            timezone: Some("UTC".to_string()),
            ..SharedArgs::default()
        };

        for single_thread in [true, false] {
            let _ = replay::take_observed_file_read_events();
            let bounded = load_groups_from_directory(
                &fixture.path("sessions"),
                &SharedArgs {
                    single_thread,
                    ..shared.clone()
                },
                AgentReportKind::Daily,
            )
            .unwrap();
            let group = &bounded["2026-03-15"];
            assert_eq!(group.input_tokens, 100);
            assert_eq!(group.output_tokens, 1);
            assert_eq!(group.total_tokens, 101);
            if single_thread {
                let reads = replay::take_observed_file_read_events();
                assert!(reads.iter().any(|read| matches!(
                    read,
                    replay::ObservedFileRead::MetadataProbe(path) if path == &long_running_path
                )));
                assert!(reads.iter().any(|read| matches!(
                    read,
                    replay::ObservedFileRead::MetadataProbe(path) if path == &historical_path
                )));
                assert!(!reads.iter().any(|read| matches!(
                    read,
                    replay::ObservedFileRead::ParentUsage(path) if path == &historical_path
                )));
            }

            let unbounded = load_groups_from_directory(
                &fixture.path("sessions"),
                &SharedArgs {
                    single_thread,
                    ..SharedArgs::default()
                },
                AgentReportKind::Daily,
            )
            .unwrap();
            assert_eq!(unbounded["2026-03-15"].input_tokens, 1_099);
        }
    }

    #[test]
    fn retains_next_utc_path_day_for_local_until_boundary() {
        let late_utc = [
            json!({
                "timestamp": "2026-03-16T06:29:00.000Z",
                "type": "session_meta",
                "payload": {"id": "late-utc"},
            })
            .to_string(),
            json!({
                "timestamp": "2026-03-16T06:30:00.000Z",
                "type": "event_msg",
                "payload": {
                    "type": "token_count",
                    "info": {
                        "model": "gpt-5",
                        "last_token_usage": {
                            "input_tokens": 100,
                            "cached_input_tokens": 0,
                            "output_tokens": 1,
                            "total_tokens": 101,
                        },
                    },
                },
            })
            .to_string(),
        ]
        .join("\n");
        let fixture = fs_fixture!({
            "sessions/2026/03/16/late-utc.jsonl": &late_utc,
        });
        let shared = SharedArgs {
            since: Some("20260315".to_string()),
            until: Some("20260315".to_string()),
            timezone: Some("America/Los_Angeles".to_string()),
            single_thread: true,
            ..SharedArgs::default()
        };

        let groups =
            load_groups_from_directory(&fixture.path("sessions"), &shared, AgentReportKind::Daily)
                .unwrap();

        assert_eq!(groups["2026-03-15"].input_tokens, 100);
        assert_eq!(groups["2026-03-15"].total_tokens, 101);
    }

    #[test]
    fn dedupes_copied_token_usage_across_session_files() {
        let usage_line = json!({
            "timestamp": "2026-05-29T08:01:00.000Z",
            "type": "event_msg",
            "payload": {
                "type": "token_count",
                "info": {
                    "model": "gpt-5.2",
                    "last_token_usage": {
                        "input_tokens": 1_000,
                        "cached_input_tokens": 100,
                        "output_tokens": 200,
                        "reasoning_output_tokens": 20,
                        "total_tokens": 1_200,
                    },
                },
            },
        })
        .to_string();
        let service_tier_line = json!({
            "timestamp": "2026-05-29T08:00:00.000Z",
            "type": "event_msg",
            "payload": {
                "type": "thread_settings_applied",
                "thread_settings": { "service_tier": "priority" },
            },
        })
        .to_string();
        let turn_context_line = json!({
            "timestamp": "2026-05-29T08:00:30.000Z",
            "type": "turn_context",
            "payload": { "model": "gpt-5.2" },
        })
        .to_string();
        let rollout = format!("{service_tier_line}\n{turn_context_line}\n{usage_line}");
        let unclassified_first = fs_fixture!({
            "sessions/a-unclassified.jsonl": &usage_line,
            "sessions/z-recorded.jsonl": &rollout,
        });
        let recorded_first = fs_fixture!({
            "sessions/a-recorded.jsonl": &rollout,
            "sessions/z-unclassified.jsonl": &usage_line,
        });
        let mut pricing = PricingMap::default();
        pricing.load_json(
            r#"{
                "gpt-5.2": {
                    "input_cost_per_token": 0.000001,
                    "output_cost_per_token": 0.000002,
                    "cache_read_input_token_cost": 0.0000005,
                    "provider_specific_entry": { "fast": 2 }
                }
            }"#,
        );
        let mut costs = Vec::new();
        for fixture in [&unclassified_first, &recorded_first] {
            for single_thread in [true, false] {
                let shared = SharedArgs {
                    single_thread,
                    timezone: Some("UTC".to_string()),
                    ..SharedArgs::default()
                };

                let groups = load_groups_from_directory(
                    &fixture.path("sessions"),
                    &shared,
                    AgentReportKind::Daily,
                )
                .unwrap();

                assert_eq!(groups.len(), 1);
                let group = groups.get("2026-05-29").unwrap();
                assert_eq!(group.input_tokens, 1_000);
                assert_eq!(group.cached_input_tokens, 100);
                assert_eq!(group.output_tokens, 200);
                assert_eq!(group.reasoning_output_tokens, 20);
                assert_eq!(group.total_tokens, 1_200);
                assert_eq!(
                    group.models["gpt-5.2"].recorded_fast_usage.input_tokens,
                    1_000
                );
                costs.push(crate::calculate_group_cost(
                    group,
                    &pricing,
                    CodexSpeed::Auto,
                ));
            }
        }
        assert!(costs.windows(2).all(|pair| pair[0] == pair[1]));
    }

    #[test]
    fn resolves_conflicting_duplicate_tiers_as_standard() {
        let usage_line = json!({
            "timestamp": "2026-05-29T08:01:00.000Z",
            "type": "event_msg",
            "payload": {
                "type": "token_count",
                "info": {
                    "model": "gpt-5.2",
                    "last_token_usage": {
                        "input_tokens": 1_000,
                        "cached_input_tokens": 100,
                        "output_tokens": 200,
                        "total_tokens": 1_200,
                    },
                },
            },
        })
        .to_string();
        let rollout = |service_tier: &str| {
            format!(
                "{}\n{}\n{usage_line}",
                json!({
                    "timestamp": "2026-05-29T08:00:00.000Z",
                    "type": "event_msg",
                    "payload": {
                        "type": "thread_settings_applied",
                        "thread_settings": { "service_tier": service_tier },
                    },
                }),
                json!({
                    "timestamp": "2026-05-29T08:00:30.000Z",
                    "type": "turn_context",
                    "payload": { "model": "gpt-5.2" },
                }),
            )
        };
        let standard = rollout("default");
        let fast = rollout("priority");
        let standard_first = fs_fixture!({
            "sessions/a-standard.jsonl": &standard,
            "sessions/z-fast.jsonl": &fast,
        });
        let fast_first = fs_fixture!({
            "sessions/a-fast.jsonl": &fast,
            "sessions/z-standard.jsonl": &standard,
        });

        for fixture in [&standard_first, &fast_first] {
            for single_thread in [true, false] {
                let shared = SharedArgs {
                    single_thread,
                    timezone: Some("UTC".to_string()),
                    ..SharedArgs::default()
                };
                let groups = load_groups_from_directory(
                    &fixture.path("sessions"),
                    &shared,
                    AgentReportKind::Daily,
                )
                .unwrap();
                let usage = &groups["2026-05-29"].models["gpt-5.2"];

                assert_eq!(usage.input_tokens, 1_000);
                assert_eq!(usage.recorded_standard_usage.input_tokens, 1_000);
                assert_eq!(usage.recorded_fast_usage.input_tokens, 0);
            }
        }
    }

    #[test]
    fn tracks_long_context_token_split_per_request() {
        let usage_line = |input: u64, cached: u64, output: u64| {
            json!({
                "timestamp": "2026-07-09T08:01:00.000Z",
                "type": "event_msg",
                "payload": {
                    "type": "token_count",
                    "info": {
                        "model": "gpt-5.6-sol",
                        "last_token_usage": {
                            "input_tokens": input,
                            "cached_input_tokens": cached,
                            "output_tokens": output,
                            "reasoning_output_tokens": 0,
                            "total_tokens": input + output,
                        },
                    },
                },
            })
            .to_string()
        };
        // One request above the 272K input threshold and one below it.
        let long_line = usage_line(280_000, 20_000, 500);
        let short_line = usage_line(100_000, 50_000, 300);
        let fast_marker = json!({
            "timestamp": "2026-07-09T08:00:00.000Z",
            "type": "event_msg",
            "payload": {
                "type": "thread_settings_applied",
                "thread_settings": { "service_tier": "priority" },
            },
        })
        .to_string();
        let standard_marker = json!({
            "timestamp": "2026-07-09T08:02:00.000Z",
            "type": "event_msg",
            "payload": {
                "type": "thread_settings_applied",
                "thread_settings": { "service_tier": "default" },
            },
        })
        .to_string();
        let fast_turn = json!({
            "timestamp": "2026-07-09T08:00:30.000Z",
            "type": "turn_context",
            "payload": { "model": "gpt-5.6-sol" },
        })
        .to_string();
        let standard_turn = json!({
            "timestamp": "2026-07-09T08:02:30.000Z",
            "type": "turn_context",
            "payload": { "model": "gpt-5.6-sol" },
        })
        .to_string();
        let fixture = fs_fixture!({
            "sessions/root.jsonl": &format!(
                "{fast_marker}\n{fast_turn}\n{long_line}\n{standard_marker}\n{standard_turn}\n{short_line}"
            ),
        });
        let shared = SharedArgs {
            timezone: Some("UTC".to_string()),
            ..SharedArgs::default()
        };

        let groups =
            load_groups_from_directory(&fixture.path("sessions"), &shared, AgentReportKind::Daily)
                .unwrap();

        let group = groups.get("2026-07-09").unwrap();
        let usage = group.models.get("gpt-5.6-sol").unwrap();
        assert_eq!(usage.input_tokens, 380_000);
        assert_eq!(usage.cached_input_tokens, 70_000);
        assert_eq!(usage.output_tokens, 800);
        assert_eq!(usage.long_context_input_tokens, 280_000);
        assert_eq!(usage.long_context_cached_input_tokens, 20_000);
        assert_eq!(usage.long_context_output_tokens, 500);
        assert_eq!(usage.recorded_fast_usage.input_tokens, 280_000);
        assert_eq!(usage.recorded_fast_usage.cached_input_tokens, 20_000);
        assert_eq!(usage.recorded_fast_usage.output_tokens, 500);
        assert_eq!(usage.recorded_fast_usage.long_context_input_tokens, 280_000);
        assert_eq!(
            usage.recorded_fast_usage.long_context_cached_input_tokens,
            20_000
        );
        assert_eq!(usage.recorded_fast_usage.long_context_output_tokens, 500);
        assert_eq!(usage.recorded_standard_usage.input_tokens, 100_000);
        assert_eq!(usage.recorded_standard_usage.cached_input_tokens, 50_000);
        assert_eq!(usage.recorded_standard_usage.output_tokens, 300);
    }

    #[test]
    fn parallel_merge_preserves_speed_and_long_context_buckets() {
        let rollout = |marker_timestamp: &str,
                       usage_timestamp: &str,
                       service_tier: &str,
                       input_tokens: u64,
                       cached_input_tokens: u64,
                       cache_creation_tokens: u64,
                       output_tokens: u64| {
            [
                json!({
                    "timestamp": marker_timestamp,
                    "type": "event_msg",
                    "payload": {
                        "type": "thread_settings_applied",
                        "thread_settings": { "service_tier": service_tier },
                    },
                })
                .to_string(),
                json!({
                    "timestamp": usage_timestamp,
                    "type": "turn_context",
                    "payload": { "model": "gpt-5.6-sol" },
                })
                .to_string(),
                json!({
                    "timestamp": usage_timestamp,
                    "type": "event_msg",
                    "payload": {
                        "type": "token_count",
                        "info": {
                            "model": "gpt-5.6-sol",
                            "last_token_usage": {
                                "input_tokens": input_tokens,
                                "cached_input_tokens": cached_input_tokens,
                                "cache_write_input_tokens": cache_creation_tokens,
                                "output_tokens": output_tokens,
                                "total_tokens": input_tokens + output_tokens,
                            },
                        },
                    },
                })
                .to_string(),
            ]
            .join("\n")
        };
        let fast_long = rollout(
            "2026-07-09T08:00:00.000Z",
            "2026-07-09T08:01:00.000Z",
            "priority",
            280_000,
            20_000,
            30_000,
            500,
        );
        let standard_short = rollout(
            "2026-07-09T09:00:00.000Z",
            "2026-07-09T09:01:00.000Z",
            "default",
            100_000,
            50_000,
            10_000,
            300,
        );
        let fixture = fs_fixture!({
            "sessions/fast.jsonl": &fast_long,
            "sessions/standard.jsonl": &standard_short,
        });
        let mut observed = Vec::new();

        for single_thread in [true, false] {
            let shared = SharedArgs {
                single_thread,
                timezone: Some("UTC".to_string()),
                ..SharedArgs::default()
            };
            let groups = load_groups_from_directory(
                &fixture.path("sessions"),
                &shared,
                AgentReportKind::Daily,
            )
            .unwrap();
            let usage = &groups["2026-07-09"].models["gpt-5.6-sol"];

            assert_eq!(usage.input_tokens, 380_000);
            assert_eq!(usage.cache_creation_tokens, 40_000);
            assert_eq!(usage.long_context_input_tokens, 280_000);
            assert_eq!(usage.long_context_cache_creation_tokens, 30_000);
            assert_eq!(usage.recorded_fast_usage.input_tokens, 280_000);
            assert_eq!(usage.recorded_fast_usage.cache_creation_tokens, 30_000);
            assert_eq!(usage.recorded_fast_usage.long_context_input_tokens, 280_000);
            assert_eq!(
                usage.recorded_fast_usage.long_context_cache_creation_tokens,
                30_000
            );
            assert_eq!(usage.recorded_standard_usage.input_tokens, 100_000);
            assert_eq!(usage.recorded_standard_usage.cache_creation_tokens, 10_000);
            assert_eq!(usage.recorded_standard_usage.long_context_input_tokens, 0);
            observed.push((usage.recorded_fast_usage, usage.recorded_standard_usage));
        }

        assert_eq!(observed[0], observed[1]);
    }

    #[test]
    fn merges_cache_creation_usage_into_groups_and_recorded_buckets() {
        let usage = CodexModelUsage {
            cache_creation_tokens: 30,
            long_context_cache_creation_tokens: 20,
            recorded_standard_usage: CodexUsageBucket {
                cache_creation_tokens: 30,
                long_context_cache_creation_tokens: 20,
                ..CodexUsageBucket::default()
            },
            ..CodexModelUsage::default()
        };
        let mut source_group = CodexGroup {
            cache_creation_tokens: 30,
            ..CodexGroup::default()
        };
        source_group.models.insert("gpt-test".to_string(), usage);
        let source = BTreeMap::from([("2026-07-09".to_string(), source_group)]);
        let mut target = BTreeMap::new();

        merge_groups(&mut target, source);

        let merged = &target["2026-07-09"];
        let merged_usage = &merged.models["gpt-test"];
        assert_eq!(merged.cache_creation_tokens, 30);
        assert_eq!(merged_usage.cache_creation_tokens, 30);
        assert_eq!(
            merged_usage
                .recorded_standard_usage
                .long_context_cache_creation_tokens,
            20
        );
    }

    #[test]
    fn dedupes_copied_token_usage_after_model_alias_resolution() {
        let _aliases = set_model_aliases_for_tests([("private-alpha", "gpt-5.2")]);
        let private_usage_line = json!({
            "timestamp": "2026-05-29T08:01:00.000Z",
            "type": "event_msg",
            "payload": {
                "type": "token_count",
                "info": {
                    "model": "private-alpha",
                    "last_token_usage": {
                        "input_tokens": 1_000,
                        "cached_input_tokens": 100,
                        "output_tokens": 200,
                        "reasoning_output_tokens": 20,
                        "total_tokens": 1_200,
                    },
                },
            },
        })
        .to_string();
        let canonical_usage_line = json!({
            "timestamp": "2026-05-29T08:01:00.000Z",
            "type": "event_msg",
            "payload": {
                "type": "token_count",
                "info": {
                    "model": "gpt-5.2",
                    "last_token_usage": {
                        "input_tokens": 1_000,
                        "cached_input_tokens": 100,
                        "output_tokens": 200,
                        "reasoning_output_tokens": 20,
                        "total_tokens": 1_200,
                    },
                },
            },
        })
        .to_string();
        let fixture = fs_fixture!({
            "sessions/root.jsonl": &private_usage_line,
            "sessions/goal.jsonl": &canonical_usage_line,
        });
        for single_thread in [true, false] {
            let shared = SharedArgs {
                single_thread,
                timezone: Some("UTC".to_string()),
                ..SharedArgs::default()
            };

            let groups = load_groups_from_directory(
                &fixture.path("sessions"),
                &shared,
                AgentReportKind::Daily,
            )
            .unwrap();

            let group = groups.get("2026-05-29").unwrap();
            assert_eq!(group.input_tokens, 1_000);
            assert_eq!(group.models.len(), 1);
            assert_eq!(group.models["gpt-5.2"].input_tokens, 1_000);
        }
    }

    #[test]
    fn keeps_matching_token_usage_in_distinct_session_groups() {
        let usage_line = json!({
            "timestamp": "2026-05-29T08:01:00.000Z",
            "type": "event_msg",
            "payload": {
                "type": "token_count",
                "info": {
                    "model": "gpt-5.2",
                    "last_token_usage": {
                        "input_tokens": 1_000,
                        "cached_input_tokens": 100,
                        "output_tokens": 200,
                        "reasoning_output_tokens": 20,
                        "total_tokens": 1_200,
                    },
                },
            },
        })
        .to_string();
        let fixture = fs_fixture!({
            "sessions/root.jsonl": &usage_line,
            "sessions/goal.jsonl": &usage_line,
        });
        for single_thread in [true, false] {
            let shared = SharedArgs {
                single_thread,
                timezone: Some("UTC".to_string()),
                ..SharedArgs::default()
            };

            let groups = load_groups_from_directory(
                &fixture.path("sessions"),
                &shared,
                AgentReportKind::Session,
            )
            .unwrap();

            assert_eq!(groups.len(), 2);
            assert_eq!(groups["root"].input_tokens, 1_000);
            assert_eq!(groups["goal"].input_tokens, 1_000);
        }
    }

    #[test]
    fn aggregates_active_copy_when_archived_file_has_same_relative_path() {
        let active_usage = [
            json!({
                "timestamp": "2026-05-12T08:00:00.000Z",
                "type": "turn_context",
                "payload": {
                    "model": "gpt-5.2",
                },
            })
            .to_string(),
            json!({
                "timestamp": "2026-05-12T08:01:00.000Z",
                "type": "event_msg",
                "payload": {
                    "type": "token_count",
                    "info": {
                        "total_token_usage": {
                            "input_tokens": 111,
                            "cached_input_tokens": 10,
                            "output_tokens": 20,
                            "reasoning_output_tokens": 1,
                            "total_tokens": 131,
                        },
                    },
                },
            })
            .to_string(),
        ]
        .join("\n");
        let archived_usage = [
            json!({
                "timestamp": "2026-05-12T09:00:00.000Z",
                "type": "turn_context",
                "payload": {
                    "model": "gpt-5.2",
                },
            })
            .to_string(),
            json!({
                "timestamp": "2026-05-12T09:01:00.000Z",
                "type": "event_msg",
                "payload": {
                    "type": "token_count",
                    "info": {
                        "total_token_usage": {
                            "input_tokens": 999,
                            "cached_input_tokens": 90,
                            "output_tokens": 80,
                            "reasoning_output_tokens": 7,
                            "total_tokens": 1_079,
                        },
                    },
                },
            })
            .to_string(),
        ]
        .join("\n");
        let fixture = fs_fixture!({
            "codex/sessions/duplicate.jsonl": active_usage,
            "codex/archived_sessions/duplicate.jsonl": archived_usage,
            "codex/archived_sessions/archived-only.jsonl": [
                json!({
                    "timestamp": "2026-05-13T08:00:00.000Z",
                    "type": "turn_context",
                    "payload": {
                        "model": "gpt-5.2",
                    },
                })
                .to_string(),
                json!({
                    "timestamp": "2026-05-13T08:01:00.000Z",
                    "type": "event_msg",
                    "payload": {
                        "type": "token_count",
                        "info": {
                            "total_token_usage": {
                                "input_tokens": 222,
                                "cached_input_tokens": 20,
                                "output_tokens": 30,
                                "reasoning_output_tokens": 2,
                                "total_tokens": 252,
                            },
                        },
                    },
                })
                .to_string(),
            ]
            .join("\n"),
        });

        for single_thread in [true, false] {
            let shared = SharedArgs {
                single_thread,
                ..SharedArgs::default()
            };
            let sources = vec![
                CodexUsageSource::new_for_test(
                    fixture.path("codex/sessions"),
                    fixture.path("codex"),
                ),
                CodexUsageSource::new_for_test(
                    fixture.path("codex/archived_sessions"),
                    fixture.path("codex"),
                ),
            ];
            let groups =
                load_groups_from_sources(&sources, &shared, AgentReportKind::Daily).unwrap();

            assert_eq!(groups.len(), 2);
            assert_eq!(groups["2026-05-12"].input_tokens, 111);
            assert_eq!(groups["2026-05-13"].input_tokens, 222);
        }
    }
}
