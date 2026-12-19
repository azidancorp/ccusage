use ccusage_adapter_common::{
    claims::NativeSessions,
    json::JsonText,
    jsonl::{self, Interruption, ReadPolicy},
};
use ccusage_core::{Diagnostics, SkipKind};
use std::{
    borrow::Cow,
    ops::ControlFlow,
    path::Path,
    sync::{Arc, LazyLock},
};

use jiff::tz::TimeZone as JiffTimeZone;

use crate::{
    IteratedTokenUsage, Rejection, TimestampMs, TokenUsageRaw,
    cost::{PriceTable, price_resolved_usage},
    date_at,
    dedupe::{DedupEntry, DedupKey, Request},
    fast::LinePrefilter,
    file_cache, parse_ts_timestamp,
    paths::extract_project,
    pricing::PricingHandle,
};

use super::{
    ClaudeEntry, DisplayModels, ParsedUsage, parse_usage_line,
    record::{ClaudeUsageMessage, ClaudeUsageRecord, is_valid_usage_record},
    response_chain::ResponseChains,
};

pub(super) const READ_POLICY: ReadPolicy = ReadPolicy {
    capacity: 256 * 1024,
    keep_interrupted_tail: |_| true,
    open_failure: Some("file open failed"),
    interrupted: |_| Interruption::KeepRecords(SkipKind::ReadInterrupted, "file read failed"),
    ..ReadPolicy::PLAIN
};

pub(crate) fn has_usage(path: &Path, projects_root: Option<&Path>) -> bool {
    let (path_session_id, _) = crate::extract_session_parts(path, projects_root);
    jsonl::read(path, None, READ_POLICY, |line, _, _| {
        if admit(line.json()).is_ok_and(|admitted| !admitted.record.is_fork_copy(&path_session_id))
        {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    })
    .is_ok_and(|found| found.is_some())
}

pub(super) enum Refusal {
    NotUsage,
    Rejected(Rejection),
    InvalidTimestamp,
    UnrepresentableUsage,
}

pub(super) struct Admitted<'a> {
    pub(super) record: ClaudeUsageRecord<'a>,
    timestamp: TimestampMs,
    advisors: crate::AdvisorUsages,
    usage_limit_reset_time: Option<TimestampMs>,
}

fn has_usage_marker(line: &[u8]) -> bool {
    static USAGE_MARKER: LazyLock<LinePrefilter> =
        LazyLock::new(|| LinePrefilter::all(&[br#""usage":{"#]));
    USAGE_MARKER.matches(line)
}

pub(super) fn admit<'a>(json: &'a JsonText<'a>) -> std::result::Result<Admitted<'a>, Refusal> {
    let line = json.bytes();
    if !has_usage_marker(line) {
        return Err(Refusal::NotUsage);
    }
    let (record, advisor_lookup) = parse_usage_line(json).map_err(Refusal::Rejected)?;
    let timestamp = parse_ts_timestamp(&record.timestamp).ok_or(Refusal::InvalidTimestamp)?;
    if !is_valid_usage_record(&record) {
        return Err(Refusal::Rejected(Rejection::Malformed));
    }
    if ccusage_core::checked_total_usage_tokens(record.message.usage.usage, 0).is_none() {
        return Err(Refusal::UnrepresentableUsage);
    }
    let advisors = match advisor_lookup.usages(line) {
        Ok(advisors) => advisors,
        Err(Rejection::Malformed) => crate::AdvisorUsages {
            malformed: 1,
            ..crate::AdvisorUsages::default()
        },
        Err(Rejection::NullContract) => crate::AdvisorUsages::default(),
    };
    let usage_limit_reset_time =
        crate::load::usage_limit_reset_time_from_line_bytes(line, record.is_api_error_message);
    Ok(Admitted {
        record,
        timestamp,
        advisors,
        usage_limit_reset_time,
    })
}

/// One admitted usage record before timezone, window, pricing, projection, or
/// dedupe. Advisors remain nested in their parent so exact-state cache entries
/// preserve record order without duplicating inherited fields.
#[derive(Clone, Debug)]
pub(crate) struct CanonicalUsageRecord {
    pub(crate) key: DedupKey,
    pub(crate) cwd: Option<String>,
    pub(crate) timestamp_text: String,
    pub(crate) version: Option<String>,
    pub(crate) session_id: Option<String>,
    pub(crate) cost_usd: Option<f64>,
    pub(crate) raw_model: Option<String>,
    pub(crate) usage: TokenUsageRaw,
    pub(crate) advisors: Vec<(String, TokenUsageRaw)>,
    pub(crate) is_sidechain: bool,
    pub(crate) is_api_error_message: Option<bool>,
    pub(crate) usage_limit_reset_time: Option<TimestampMs>,
}

impl CanonicalUsageRecord {
    fn into_admitted(self) -> (DedupKey, Admitted<'static>) {
        let timestamp = self.key.timestamp;
        let usage = self.usage;
        let advisors = crate::AdvisorUsages {
            usages: self
                .advisors
                .into_iter()
                .map(|(model, usage)| crate::advisor::AdvisorUsage { model, usage })
                .collect(),
            malformed: 0,
        };
        let record = ClaudeUsageRecord {
            cwd: self.cwd,
            timestamp: Cow::Owned(self.timestamp_text),
            message: ClaudeUsageMessage {
                usage: IteratedTokenUsage {
                    usage,
                    has_advisor_iteration: false,
                },
                model: self.raw_model,
                id: None,
            },
            version: self.version.map(Cow::Owned),
            session_id: self.session_id.map(Cow::Owned),
            forked_from: None,
            cost_usd: self.cost_usd,
            request_id: None,
            is_sidechain: Some(self.is_sidechain),
            is_api_error_message: self.is_api_error_message,
        };
        (
            self.key,
            Admitted {
                record,
                timestamp,
                advisors,
                usage_limit_reset_time: self.usage_limit_reset_time,
            },
        )
    }
}

pub(super) fn read_daily_usage_file_with_diagnostics(
    path: &Path,
    projects_root: Option<&Path>,
    tz: &JiffTimeZone,
    pricing: PriceTable<'_>,
    diagnostics: &Diagnostics,
) -> Vec<ClaudeEntry> {
    let mut models = DisplayModels::default();
    read_usage_file(path, projects_root, tz, pricing, diagnostics, |parsed| {
        parsed.into_daily(&mut models)
    })
}

struct FilePricing<'a> {
    table: PriceTable<'a>,
    models: smallvec::SmallVec<[(Box<str>, Option<PricingHandle>); 1]>,
}

impl FilePricing<'_> {
    fn price(
        &mut self,
        model: Option<&str>,
        usage: TokenUsageRaw,
        stored_cost: Option<f64>,
        timestamp: TimestampMs,
    ) -> (f64, Option<String>, bool) {
        let table = match self.table {
            PriceTable::Display => return (stored_cost.unwrap_or_default(), None, false),
            PriceTable::Auto(_) if stored_cost.is_some() => {
                return (stored_cost.unwrap_or_default(), None, false);
            }
            PriceTable::Auto(table) | PriceTable::Calculate(table) => table,
        };
        let Some(model) = model else {
            return (0.0, None, false);
        };
        let priced = |handle: Option<&PricingHandle>| {
            let (cost, missing) = price_resolved_usage(model, usage, timestamp, handle);
            (
                cost,
                missing,
                handle.is_some_and(PricingHandle::is_estimate),
            )
        };
        if let Some((_, handle)) = self.models.iter().find(|(name, _)| name.as_ref() == model) {
            return priced(handle.as_ref());
        }
        let handle = table.find_handle(model);
        let price = priced(handle.as_ref());
        self.models.push((model.into(), handle));
        price
    }
}

pub(crate) fn read_usage_file<E>(
    path: &Path,
    projects_root: Option<&Path>,
    tz: &JiffTimeZone,
    pricing: PriceTable<'_>,
    diagnostics: &Diagnostics,
    mut build: impl FnMut(ParsedUsage<'_>) -> E,
) -> Vec<E> {
    let project: Arc<str> = Arc::from(extract_project(path, projects_root));
    let mut file_pricing = FilePricing {
        table: pricing,
        models: smallvec::SmallVec::new(),
    };
    read_dedup_records(
        path,
        projects_root,
        diagnostics,
        |key, admitted, entries| {
            let Admitted {
                record: data,
                timestamp,
                advisors,
                usage_limit_reset_time,
            } = admitted;
            let usage = data.message.usage.usage;
            let raw_model = data.message.model;
            let cost_usd = data.cost_usd;
            let (cost, missing_pricing_model, estimated_pricing) =
                file_pricing.price(raw_model.as_deref(), usage, cost_usd, timestamp);
            let recorded_session_id = data
                .session_id
                .is_some()
                .then(|| Arc::clone(&key.session_id));
            let parent = ParsedUsage {
                cwd: data.cwd,
                key,
                is_sidechain: data.is_sidechain == Some(true),
                date: date_at(timestamp, tz),
                project: Arc::clone(&project),
                usage,
                cost,
                missing_pricing_model,
                estimated_pricing,
                stored_cost: cost_usd.filter(|_| matches!(pricing, PriceTable::Auto(_))),
                raw_model,
                timestamp_text: data.timestamp,
                version: data.version,
                recorded_session_id,
                cost_usd,
                is_api_error_message: data.is_api_error_message,
                usage_limit_reset_time,
            };
            let advisors = advisors
                .usages
                .into_iter()
                .enumerate()
                .map(|(index, advisor)| {
                    let (cost, missing_pricing_model, estimated_pricing) =
                        file_pricing.price(Some(&advisor.model), advisor.usage, None, timestamp);
                    ParsedUsage {
                        cwd: parent.cwd.clone(),
                        key: parent.key.advisor(index),
                        is_sidechain: parent.is_sidechain,
                        date: parent.date,
                        project: Arc::clone(&project),
                        usage: advisor.usage,
                        cost,
                        missing_pricing_model,
                        estimated_pricing,
                        stored_cost: None,
                        raw_model: Some(advisor.model),
                        timestamp_text: parent.timestamp_text.clone(),
                        version: parent.version.clone(),
                        recorded_session_id: parent.recorded_session_id.clone(),
                        cost_usd: None,
                        is_api_error_message: parent.is_api_error_message,
                        usage_limit_reset_time: parent.usage_limit_reset_time,
                    }
                })
                .collect::<Vec<_>>();
            entries.push(build(parent));
            entries.extend(advisors.into_iter().map(|advisor| build(advisor)));
        },
    )
}

pub(crate) struct ClaimEntry {
    key: DedupKey,
    usage: TokenUsageRaw,
    is_sidechain: bool,
    records_cost: bool,
}

impl ClaimEntry {
    pub(crate) fn from_entry(entry: &impl DedupEntry) -> Self {
        Self {
            key: DedupKey {
                timestamp: entry.timestamp(),
                session_id: entry.owned_session_id(),
                message_id: entry.message_id().map(Box::from),
                request: entry.request().clone(),
            },
            usage: *entry.usage(),
            is_sidechain: entry.is_sidechain(),
            records_cost: entry.records_cost(),
        }
    }
}

impl DedupEntry for ClaimEntry {
    fn timestamp(&self) -> TimestampMs {
        self.key.timestamp
    }

    fn session_id(&self) -> &str {
        &self.key.session_id
    }

    fn owned_session_id(&self) -> Arc<str> {
        Arc::clone(&self.key.session_id)
    }

    fn message_id(&self) -> Option<&str> {
        self.key.message_id.as_deref()
    }

    fn request(&self) -> &Request {
        &self.key.request
    }

    fn is_sidechain(&self) -> bool {
        self.is_sidechain
    }

    fn usage(&self) -> &TokenUsageRaw {
        &self.usage
    }

    fn records_cost(&self) -> bool {
        self.records_cost
    }
}

pub(crate) fn read_claim_entries(
    path: &Path,
    projects_root: Option<&Path>,
    diagnostics: &Diagnostics,
) -> Vec<ClaimEntry> {
    read_dedup_records(
        path,
        projects_root,
        diagnostics,
        |key, admitted, entries| {
            let Admitted {
                record, advisors, ..
            } = admitted;
            let is_sidechain = record.is_sidechain == Some(true);
            let parent = entries.len();
            entries.push(ClaimEntry {
                key,
                usage: record.message.usage.usage,
                is_sidechain,
                records_cost: record.cost_usd.is_some(),
            });
            for (index, advisor) in advisors.usages.into_iter().enumerate() {
                entries.push(ClaimEntry {
                    key: entries[parent].key.advisor(index),
                    usage: advisor.usage,
                    is_sidechain,
                    records_cost: false,
                });
            }
        },
    )
}

pub(crate) fn find_mirror_sessions(
    path: &Path,
    projects_root: Option<&Path>,
    diagnostics: &Diagnostics,
    pending: &mut NativeSessions,
    found: &mut NativeSessions,
) {
    let (path_session, _) = crate::extract_session_parts(path, projects_root);
    let _ = jsonl::read(path, Some(diagnostics), READ_POLICY, |line, _, _| {
        match admit(line.json()) {
            Ok(admitted) if admitted.record.is_fork_copy(&path_session) => {}
            Ok(admitted) if admitted.record.is_sidechain != Some(true) => {
                let session = admitted
                    .record
                    .session_id
                    .as_deref()
                    .unwrap_or(&path_session);
                if let Some(session) = pending.take(session) {
                    found.insert(session);
                }
            }
            Err(Refusal::Rejected(Rejection::Malformed)) => {
                crate::diagnostics::rejected(path, line, diagnostics);
            }
            Err(Refusal::InvalidTimestamp) => {
                crate::diagnostics::invalid_timestamp(path, line.index, diagnostics);
            }
            _ => {}
        }
        if pending.is_empty() {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    });
}

fn read_dedup_records<E>(
    path: &Path,
    projects_root: Option<&Path>,
    diagnostics: &Diagnostics,
    mut build: impl FnMut(DedupKey, Admitted<'_>, &mut Vec<E>),
) -> Vec<E> {
    let state = file_cache::current_state(path);
    let cached = state.and_then(|state| {
        let hit = file_cache::lookup(path, state, projects_root);
        #[cfg(test)]
        if hit.is_none() {
            file_cache::note_lookup_miss(path);
        }
        hit
    });
    let records = if let Some(cached) = cached {
        diagnostics.restore(&cached.diagnostics);
        cached.records
    } else {
        let local = diagnostics.isolated();
        let (path_session_id, _) = crate::paths::extract_session_parts(path, projects_root);
        let path_session_id: Arc<str> = Arc::from(path_session_id);
        let mut recorded_session_id = Arc::clone(&path_session_id);
        let mut records = Vec::new();
        let mut response_chains = ResponseChains::new(&path_session_id);
        let _ = jsonl::read(path, Some(&local), READ_POLICY, |current, _, _| {
            let line = current.bytes();
            let Admitted {
                record: mut data,
                timestamp,
                advisors,
                usage_limit_reset_time,
            } = match admit(current.json()) {
                Ok(admitted) => admitted,
                Err(Refusal::NotUsage) => {
                    if response_chains.is_tracking() {
                        response_chains.link(line, false, !current.unterminated());
                    }
                    return ControlFlow::Continue(());
                }
                Err(Refusal::Rejected(Rejection::NullContract)) => {
                    return ControlFlow::Continue(());
                }
                Err(Refusal::Rejected(Rejection::Malformed)) => {
                    if response_chains.is_tracking() {
                        response_chains.link(line, true, !current.unterminated());
                    }
                    crate::diagnostics::rejected(path, current, &local);
                    return ControlFlow::Continue(());
                }
                Err(Refusal::InvalidTimestamp) => {
                    crate::diagnostics::invalid_timestamp(path, current.index, &local);
                    return ControlFlow::Continue(());
                }
                Err(Refusal::UnrepresentableUsage) => {
                    if response_chains.is_tracking() {
                        response_chains.link(line, true, !current.unterminated());
                    }
                    local.record(ccusage_core::Skip::record(
                        path,
                        ccusage_core::Skip::line_number(current.index),
                        ccusage_core::SkipKind::InvalidData,
                        "Claude token counts exceed the u64 range",
                    ));
                    return ControlFlow::Continue(());
                }
            };
            if data.is_fork_copy(&path_session_id) {
                return ControlFlow::Continue(());
            }
            for _ in 0..advisors.malformed {
                local.record(ccusage_core::Skip::record(
                    path,
                    ccusage_core::Skip::line_number(current.index),
                    ccusage_core::SkipKind::InvalidData,
                    "invalid advisor usage",
                ));
            }
            let IteratedTokenUsage { usage, .. } = data.message.usage;
            let session_id = if let Some(session_id) = data.session_id.as_deref() {
                if recorded_session_id.as_ref() != session_id {
                    recorded_session_id = Arc::from(session_id);
                }
                Arc::clone(&recorded_session_id)
            } else {
                Arc::clone(&path_session_id)
            };
            let response = match (&data.request_id, &data.message.id) {
                (None, Some(message_id)) => {
                    response_chains.response_key(line, &session_id, message_id, &usage)
                }
                _ => None,
            };
            let key = DedupKey {
                timestamp,
                session_id,
                message_id: data.message.id.take().map(String::into_boxed_str),
                request: Request::new(data.request_id.take(), response),
            };
            records.push(CanonicalUsageRecord {
                key,
                cwd: data.cwd,
                timestamp_text: data.timestamp.into_owned(),
                version: data.version.map(Cow::into_owned),
                session_id: data.session_id.map(Cow::into_owned),
                cost_usd: data.cost_usd,
                raw_model: data.message.model,
                usage,
                advisors: advisors
                    .usages
                    .into_iter()
                    .map(|advisor| (advisor.model, advisor.usage))
                    .collect(),
                is_sidechain: data.is_sidechain == Some(true),
                is_api_error_message: data.is_api_error_message,
                usage_limit_reset_time,
            });
            ControlFlow::<()>::Continue(())
        });
        if let Some(state) = state {
            let successful = local.skipped(SkipKind::Unreadable) == 0
                && local.skipped(SkipKind::ReadInterrupted) == 0;
            if successful && file_cache::current_state(path) == Some(state) {
                file_cache::insert(
                    path,
                    state,
                    projects_root,
                    &file_cache::CachedRead {
                        records: records.clone(),
                        diagnostics: local.snapshot(),
                    },
                );
            }
        }
        diagnostics.merge(&local);
        records
    };

    let mut entries = Vec::new();
    for record in records {
        let (key, admitted) = record.into_admitted();
        build(key, admitted, &mut entries);
    }
    entries
}
