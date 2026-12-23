use std::sync::Arc;

use ccusage_adapter_common::timestamps::epoch_secs_or_millis;
use ccusage_core::{
    cost::{EntryPricing, PriceTable, UsageGranularity, price_entry, price_entry_on_route},
    pricing::{BillingRoute, MatchKind},
};
use jiff::tz::TimeZone as JiffTimeZone;
use serde::Deserialize;

use crate::{LoadedEntry, TimestampMs, TokenUsageRaw, cli::CostMode, date_at, total_usage_tokens};

#[derive(Clone)]
pub(super) struct RowFacts {
    pub(super) dedupe_key: String,
    pub(super) timestamp: TimestampMs,
    pub(super) usage: TokenUsageRaw,
    pub(super) raw_model: String,
    pub(super) session_id: String,
    pub(super) working_directory: Option<String>,
    pub(super) message_id: String,
}

pub(super) struct DevinUsageRow {
    pub(super) session_id: Option<String>,
    pub(super) chat_message: Option<String>,
    pub(super) row_created_at: Option<i64>,
    pub(super) session_model: Option<String>,
    pub(super) working_directory: Option<String>,
    pub(super) session_exists: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum RowRejection {
    Json,
    Identity,
    Timestamp,
}

#[derive(Deserialize)]
struct ChatMessage<'a> {
    #[serde(borrow)]
    role: Option<&'a str>,
    #[serde(borrow)]
    message_id: Option<&'a str>,
    #[serde(borrow)]
    metadata: Option<ChatMetadata<'a>>,
}

#[derive(Deserialize, Clone, Copy)]
struct ChatMetadata<'a> {
    #[serde(borrow)]
    request_id: Option<&'a str>,
    #[serde(borrow)]
    created_at: Option<&'a str>,
    #[serde(borrow)]
    started_generation_at: Option<&'a str>,
    #[serde(borrow)]
    generation_model: Option<&'a str>,
    metrics: Option<ChatMetrics>,
}

#[derive(Deserialize, Clone, Copy)]
struct ChatMetrics {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_read_tokens: Option<u64>,
    cache_creation_tokens: Option<u64>,
}

pub(super) fn row_to_entry(
    row: DevinUsageRow,
    tz: &JiffTimeZone,
    mode: CostMode,
    pricing: PriceTable<'_>,
) -> std::result::Result<Option<(String, LoadedEntry)>, RowRejection> {
    match row_to_facts(&row)? {
        Some(facts) => Ok(Some(facts_to_entry(facts, tz, mode, pricing))),
        None => Ok(None),
    }
}

pub(super) fn row_to_facts(
    row: &DevinUsageRow,
) -> std::result::Result<Option<RowFacts>, RowRejection> {
    let chat_message = row.chat_message.as_deref().unwrap_or_default();
    if !chat_message.trim_start().starts_with('{') {
        return Ok(None);
    }
    let message: ChatMessage<'_> =
        serde_json::from_str(chat_message).map_err(|_| RowRejection::Json)?;
    if message.role != Some("assistant") {
        return Ok(None);
    }
    let metadata = message.metadata;
    let metrics = metadata.and_then(|metadata| metadata.metrics);
    let usage = TokenUsageRaw {
        input_tokens: metrics
            .and_then(|metrics| metrics.input_tokens)
            .unwrap_or(0),
        output_tokens: metrics
            .and_then(|metrics| metrics.output_tokens)
            .unwrap_or(0),
        cache_creation_input_tokens: metrics
            .and_then(|metrics| metrics.cache_creation_tokens)
            .unwrap_or(0),
        cache_read_input_tokens: metrics
            .and_then(|metrics| metrics.cache_read_tokens)
            .unwrap_or(0),
        speed: None,
        cache_creation: None,
    };
    if total_usage_tokens(usage) == 0 {
        return Ok(None);
    }

    let message_id = non_blank(message.message_id);
    let request_id = non_blank(metadata.and_then(|metadata| metadata.request_id));
    let Some(dedupe_key) = request_id.or(message_id) else {
        return Err(RowRejection::Identity);
    };

    let timestamp = if let Some(created_at) = metadata.and_then(|metadata| metadata.created_at) {
        parse_rfc3339_timestamp(created_at)?
    } else if let Some(started) = metadata.and_then(|metadata| metadata.started_generation_at) {
        parse_rfc3339_timestamp(started)?
    } else {
        row.row_created_at
            .and_then(epoch_secs_or_millis)
            .ok_or(RowRejection::Timestamp)?
    };

    let session_model = non_blank(row.session_model.as_deref());
    let raw_model = non_blank(metadata.and_then(|metadata| metadata.generation_model))
        .or(session_model)
        .unwrap_or("unknown")
        .trim()
        .to_string();
    let session_id = if row.session_exists {
        non_blank(row.session_id.as_deref()).unwrap_or("unknown")
    } else {
        "unknown"
    };
    let working_directory = row
        .session_exists
        .then(|| non_blank(row.working_directory.as_deref()))
        .flatten();
    let dedupe_key = dedupe_key.to_string();
    let message_id = message_id.map_or_else(|| dedupe_key.clone(), str::to_string);
    Ok(Some(RowFacts {
        dedupe_key,
        timestamp,
        usage,
        raw_model,
        session_id: session_id.to_string(),
        working_directory: working_directory.map(str::to_string),
        message_id,
    }))
}

pub(super) fn facts_to_entry(
    facts: RowFacts,
    tz: &JiffTimeZone,
    mode: CostMode,
    pricing: PriceTable<'_>,
) -> (String, LoadedEntry) {
    let RowFacts {
        dedupe_key,
        timestamp,
        usage,
        raw_model,
        session_id,
        working_directory,
        message_id,
    } = facts;
    let lower_model = raw_model.to_ascii_lowercase();
    let mut candidate_names = if lower_model == raw_model.as_str() {
        vec![raw_model.clone()]
    } else {
        vec![raw_model.clone(), lower_model.clone()]
    };
    // Devin's context compactor runs on GPT-6 Luna: rows label it
    // "Compactor (Luna)" and Devin lists Luna at the catalog rates.
    if lower_model == "compactor" {
        candidate_names.push("gpt-6-luna".to_string());
    }
    if let Some(model) = effort_base_model(&lower_model) {
        if model.starts_with("gemini-") {
            candidate_names.push(format!("gemini/{model}"));
        } else if model.starts_with("ergo-") {
            candidate_names.push(format!("amazon/{model}"));
        }
        candidate_names.push(model.to_string());
    }
    let candidates: Vec<_> = candidate_names
        .iter()
        .enumerate()
        .map(|(index, name)| {
            (
                name.as_str(),
                if index == 0 {
                    MatchKind::Exact
                } else {
                    MatchKind::Fuzzy
                },
            )
        })
        .collect();
    let entry_pricing = EntryPricing {
        granularity: UsageGranularity::Request,
        usage,
        reasoning_tokens: 0,
        reported_model: Some(&raw_model),
        candidates: &candidates,
        stored_cost: None,
        timestamp: Some(timestamp),
    };
    let priced = if lower_model.starts_with("deepseek-") {
        price_entry_on_route(entry_pricing, BillingRoute::Foreign, pricing)
    } else {
        price_entry(entry_pricing, pricing)
    };
    let cost = priced.cost;
    let estimated_pricing = priced.estimated;
    let missing_pricing_model = (mode != CostMode::Display && priced.missing_pricing)
        .then(|| ccusage_core::model_aliases::resolve_model_name(&raw_model).into_owned());

    let project_path = working_directory
        .as_deref()
        .unwrap_or("Devin CLI")
        .to_string();
    (
        dedupe_key,
        LoadedEntry {
            cwd: working_directory.map(Arc::from),
            usage,
            message_id: Some(message_id),
            version: None,
            recorded_cost: None,
            date: date_at(timestamp, tz),
            timestamp,
            project: Arc::from("devin"),
            session_id: Arc::from(session_id),
            project_path: Arc::from(project_path),
            cost,
            extra_total_tokens: 0,
            credits: None,
            message_count: None,
            model: Some(raw_model),
            usage_limit_reset_time: None,
            missing_pricing_model,
            estimated_pricing,
            stored_cost: None,
        },
    )
}

fn parse_rfc3339_timestamp(value: &str) -> std::result::Result<TimestampMs, RowRejection> {
    value
        .parse::<jiff::Timestamp>()
        .map(TimestampMs::from)
        .map_err(|_| RowRejection::Timestamp)
}

fn non_blank(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

/// Devin appends the reasoning effort to public model ids
/// (`claude-fable-5-2-high`, `gpt-6-2-astra-high`, `gemini-4-neon-xhigh`).
/// Effort is price-neutral, so these borrow the base model's catalog row.
/// Devin's own `swe-*` models are priced through operator `pricingOverrides`.
fn effort_base_model(model: &str) -> Option<&str> {
    // Only Ergo treats `-max` as an effort here: ids like `gpt-5.1-codex-max`
    // are separate models.
    if model.starts_with("ergo-")
        && let Some(base) = model.strip_suffix("-max")
    {
        return Some(base);
    }
    ["-low", "-medium", "-high", "-xhigh"]
        .iter()
        .find_map(|suffix| model.strip_suffix(suffix))
        .filter(|base| {
            ["gemini-", "claude-", "gpt-", "deepseek-", "ergo-"]
                .iter()
                .any(|p| base.starts_with(p))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(chat_message: &str) -> DevinUsageRow {
        DevinUsageRow {
            session_id: Some("session-1".to_string()),
            chat_message: Some(chat_message.to_string()),
            row_created_at: Some(1_786_909_042),
            session_model: Some("fallback-model".to_string()),
            working_directory: Some("/workspace/project".to_string()),
            session_exists: true,
        }
    }

    fn convert(
        row: DevinUsageRow,
    ) -> std::result::Result<Option<(String, LoadedEntry)>, RowRejection> {
        row_to_entry(
            row,
            &JiffTimeZone::UTC,
            CostMode::Display,
            PriceTable::Display,
        )
    }

    fn convert_calculated(
        row: DevinUsageRow,
        pricing: &ccusage_core::PricingMap,
    ) -> std::result::Result<Option<(String, LoadedEntry)>, RowRejection> {
        row_to_entry(
            row,
            &JiffTimeZone::UTC,
            CostMode::Calculate,
            PriceTable::Calculate(pricing),
        )
    }

    #[test]
    fn prices_neon_high_at_gemini_neon_list_rates() {
        ccusage_test_support::install_pricing_snapshots();
        let mut pricing = ccusage_core::PricingMap::default();
        pricing.load_json(
            r#"{
                "gemini/gemini-4-neon": {
                    "input_cost_per_token": 0.000003,
                    "output_cost_per_token": 0.000015,
                    "cache_read_input_token_cost": 0.00000015
                }
            }"#,
        );
        let (_, entry) = convert_calculated(
            row(r#"{
                "role":"assistant",
                "message_id":"assistant-1",
                "metadata":{
                    "created_at":"2026-08-16T19:37:22Z",
                    "generation_model":"gemini-4-neon-high",
                    "metrics":{"input_tokens":100,"output_tokens":10,"cache_read_tokens":50}
                }
            }"#),
            &pricing,
        )
        .unwrap()
        .expect("row has usage");

        assert!(
            (entry.cost - 0.0004575).abs() < 1e-12,
            "gemini-4-neon-high cost was {}",
            entry.cost
        );
        assert_eq!(entry.missing_pricing_model, None);
    }

    #[test]
    fn prices_effort_suffixed_claude_and_gpt_at_base_model_rates() {
        ccusage_test_support::install_pricing_snapshots();
        let mut pricing = ccusage_core::PricingMap::default();
        pricing.load_json(
            r#"{
                "claude-fable-5-2": {
                    "input_cost_per_token": 0.000005,
                    "output_cost_per_token": 0.000025
                },
                "gpt-6-2-astra": {
                    "input_cost_per_token": 0.000002,
                    "output_cost_per_token": 0.00001
                }
            }"#,
        );
        for (model, expected) in [
            ("claude-fable-5-2-high", 0.00075),
            ("gpt-6-2-astra-high", 0.0003),
        ] {
            let (_, entry) = convert_calculated(
                row(&format!(
                    r#"{{
                        "role":"assistant",
                        "message_id":"assistant-1",
                        "metadata":{{
                            "created_at":"2026-08-16T19:37:22Z",
                            "generation_model":"{model}",
                            "metrics":{{"input_tokens":100,"output_tokens":10}}
                        }}
                    }}"#
                )),
                &pricing,
            )
            .unwrap()
            .expect("row has usage");

            assert!(
                (entry.cost - expected).abs() < 1e-12,
                "{model} cost was {}",
                entry.cost
            );
            assert_eq!(entry.missing_pricing_model, None, "{model}");
        }
    }

    #[test]
    fn prices_deepseek_effort_snapshot_at_deepseek_peak_rates() {
        ccusage_test_support::install_pricing_snapshots();
        let pricing = ccusage_core::PricingMap::load_embedded();
        for snapshot in ["1017", "1214"] {
            let model = format!("deepseek-v4-1-flash-{snapshot}-high");
            let (_, entry) = convert_calculated(
                row(&format!(
                    r#"{{
                        "role":"assistant",
                        "message_id":"assistant-1",
                        "metadata":{{
                            "created_at":"2026-11-18T10:00:00Z",
                            "generation_model":"{model}",
                            "metrics":{{"input_tokens":100,"output_tokens":10,"cache_read_tokens":50,"cache_creation_tokens":20}}
                        }}
                    }}"#
                )),
                &pricing,
            )
            .unwrap()
            .expect("row has usage");

            assert!(
                (entry.cost - 0.0000423).abs() < 1e-12,
                "{model} cost was {}",
                entry.cost
            );
            assert_eq!(entry.missing_pricing_model, None, "{model}");
        }
    }

    #[test]
    fn prices_ergo_efforts_at_amazon_list_rates() {
        ccusage_test_support::install_pricing_snapshots();
        let mut pricing = ccusage_core::PricingMap::default();
        pricing.load_json(
            r#"{
                "amazon/ergo-1.0": {
                    "input_cost_per_token": 0.000001,
                    "output_cost_per_token": 0.000003,
                    "cache_read_input_token_cost": 0.00000003
                }
            }"#,
        );
        for effort in ["low", "medium", "high", "xhigh", "max"] {
            let model = format!("ergo-1-0-{effort}");
            let (_, entry) = convert_calculated(
                row(&format!(
                    r#"{{
                        "role":"assistant",
                        "message_id":"assistant-1",
                        "metadata":{{
                            "created_at":"2026-12-20T10:00:00Z",
                            "generation_model":"{model}",
                            "metrics":{{"input_tokens":100,"output_tokens":10,"cache_read_tokens":100}}
                        }}
                    }}"#
                )),
                &pricing,
            )
            .unwrap()
            .expect("row has usage");

            assert!(
                (entry.cost - 0.000133).abs() < 1e-12,
                "{model} cost was {}",
                entry.cost
            );
            assert_eq!(entry.missing_pricing_model, None, "{model}");
        }
    }

    #[test]
    fn prices_compactor_at_gpt_6_luna_rates() {
        ccusage_test_support::install_pricing_snapshots();
        let mut pricing = ccusage_core::PricingMap::default();
        pricing.load_json(
            r#"{
                "gpt-6-luna": {
                    "input_cost_per_token": 0.0000001,
                    "output_cost_per_token": 0.0000005,
                    "cache_read_input_token_cost": 0.00000001
                }
            }"#,
        );
        let (_, entry) = convert_calculated(
            row(r#"{
                "role":"assistant",
                "message_id":"assistant-1",
                "metadata":{
                    "created_at":"2026-11-30T15:06:50Z",
                    "generation_model":"compactor",
                    "metrics":{"input_tokens":1000,"output_tokens":100}
                }
            }"#),
            &pricing,
        )
        .unwrap()
        .expect("row has usage");

        assert!(
            (entry.cost - 0.00015).abs() < 1e-12,
            "compactor cost was {}",
            entry.cost
        );
        assert_eq!(entry.missing_pricing_model, None);
        assert_eq!(entry.model.as_deref(), Some("compactor"));
    }

    #[test]
    fn maps_assistant_metrics_without_subtracting_cache_read() {
        let (id, entry) = convert(row(r#"{
                "role":"assistant",
                "message_id":"assistant-1",
                "metadata":{
                    "request_id":"request-1",
                    "created_at":"2026-08-16T19:37:22.123456789Z",
                    "generation_model":"swe-2-1-max",
                    "metrics":{
                        "input_tokens":100,
                        "output_tokens":10,
                        "cache_read_tokens":250,
                        "cache_creation_tokens":15,
                        "context_input_tokens":350
                    }
                }
            }"#))
        .unwrap()
        .expect("row has usage");

        assert_eq!(id, "request-1");
        assert_eq!(entry.message_id.as_deref(), Some("assistant-1"));
        assert_eq!(entry.usage.input_tokens, 100);
        assert_eq!(entry.usage.output_tokens, 10);
        assert_eq!(entry.usage.cache_read_input_tokens, 250);
        assert_eq!(entry.usage.cache_creation_input_tokens, 15);
        assert_eq!(total_usage_tokens(entry.usage), 375);
        assert_eq!(entry.model.as_deref(), Some("swe-2-1-max"));
        assert_eq!(entry.session_id.as_ref(), "session-1");
        assert_eq!(entry.project_path.as_ref(), "/workspace/project");
        assert_eq!(entry.cwd.as_deref(), Some("/workspace/project"));
        assert_eq!(entry.timestamp.as_millis(), 1_786_909_042_123);
    }

    #[test]
    fn falls_back_to_message_id_for_deduplication() {
        let (id, entry) = convert(row(r#"{
                "role":"assistant",
                "message_id":"assistant-1",
                "metadata":{"metrics":{"input_tokens":1,"output_tokens":2}}
            }"#))
        .unwrap()
        .expect("row has usage");

        assert_eq!(id, "assistant-1");
        assert_eq!(entry.message_id.as_deref(), Some("assistant-1"));
    }

    #[test]
    fn uses_request_id_as_message_id_when_no_message_id_exists() {
        let (id, entry) = convert(row(r#"{
                "role":"assistant",
                "metadata":{"request_id":"request-1","metrics":{"input_tokens":1}}
            }"#))
        .unwrap()
        .expect("row has usage");

        assert_eq!(id, "request-1");
        assert_eq!(entry.message_id.as_deref(), Some("request-1"));
    }

    #[test]
    fn timestamp_preference_is_created_started_then_row_time() {
        let (_, created) = convert(row(r#"{
                "role":"assistant",
                "message_id":"assistant-1",
                "metadata":{
                    "created_at":"2026-08-16T19:37:22.123456789Z",
                    "started_generation_at":"2026-08-16T19:37:20Z",
                    "metrics":{"input_tokens":1}
                }
            }"#))
        .unwrap()
        .expect("row has usage");
        assert_eq!(created.timestamp.as_millis(), 1_786_909_042_123);

        let (_, started) = convert(row(r#"{
                "role":"assistant",
                "message_id":"assistant-1",
                "metadata":{
                    "started_generation_at":"2026-08-16T19:37:20.456789123Z",
                    "metrics":{"input_tokens":1}
                }
            }"#))
        .unwrap()
        .expect("row has usage");
        assert_eq!(started.timestamp.as_millis(), 1_786_909_040_456);

        let (_, row_time) = convert(row(r#"{
                "role":"assistant",
                "message_id":"assistant-1",
                "metadata":{"metrics":{"input_tokens":1}}
            }"#))
        .unwrap()
        .expect("row has usage");
        assert_eq!(row_time.timestamp.as_millis(), 1_786_909_042_000);
    }

    #[test]
    fn falls_back_to_session_model_and_project_defaults() {
        let mut fallback = row(r#"{
                "role":"assistant",
                "message_id":"assistant-1",
                "metadata":{"metrics":{"input_tokens":1,"output_tokens":2}}
            }"#);
        fallback.session_model = Some("  ".to_string());
        fallback.working_directory = None;
        let (_, entry) = convert(fallback).unwrap().expect("row has usage");

        assert_eq!(entry.model.as_deref(), Some("unknown"));
        assert_eq!(entry.project_path.as_ref(), "Devin CLI");
        assert_eq!(entry.cwd, None);
    }

    #[test]
    fn session_model_is_used_when_generation_model_is_absent() {
        let (_, entry) = convert(row(r#"{
                "role":"assistant",
                "message_id":"assistant-1",
                "metadata":{"metrics":{"input_tokens":1,"output_tokens":2}}
            }"#))
        .unwrap()
        .expect("row has usage");

        assert_eq!(entry.model.as_deref(), Some("fallback-model"));
        assert_eq!(entry.timestamp.as_millis(), 1_786_909_042_000);
    }

    #[test]
    fn skips_non_assistant_zero_token_and_non_json_rows() {
        for json in [
            r#"{"role":"user","message_id":"user-1"}"#,
            r#"{"role":"tool","message_id":"tool-1"}"#,
            r#"{"role":"system","message_id":"system-1"}"#,
            r#"{"role":"assistant","message_id":"assistant-1","metadata":{"metrics":{"output_tokens":0}}}"#,
            r#"{"role":"assistant","message_id":"assistant-1","metadata":{"metrics":{"input_tokens":null,"output_tokens":0,"cache_read_tokens":null,"cache_creation_tokens":null}}}"#,
        ] {
            assert!(convert(row(json)).unwrap().is_none());
        }
        assert!(convert(row("not a serialized message")).unwrap().is_none());
    }

    #[test]
    fn null_metrics_are_zero_when_any_bucket_has_usage() {
        let (_, entry) = convert(row(r#"{
                "role":"assistant",
                "message_id":"assistant-1",
                "metadata":{"metrics":{"input_tokens":1,"output_tokens":null,"cache_read_tokens":null,"cache_creation_tokens":null}}
            }"#))
        .unwrap()
        .expect("row has usage");

        assert_eq!(entry.usage.input_tokens, 1);
        assert_eq!(entry.usage.output_tokens, 0);
        assert_eq!(entry.usage.cache_read_input_tokens, 0);
        assert_eq!(entry.usage.cache_creation_input_tokens, 0);
    }

    #[test]
    fn zero_token_rows_skip_silently_even_without_identity() {
        assert!(
            convert(row(
                r#"{"role":"assistant","metadata":{"metrics":{"output_tokens":0}}}"#,
            ))
            .unwrap()
            .is_none()
        );
    }

    #[test]
    fn rejects_missing_identity_invalid_json_and_invalid_embedded_timestamp() {
        assert_eq!(
            convert(row(
                r#"{"role":"assistant","metadata":{"metrics":{"input_tokens":1}}}"#
            ))
            .unwrap_err(),
            RowRejection::Identity
        );
        assert_eq!(
            convert(row(r#"{"role":"assistant","message_id":"broken""#)).unwrap_err(),
            RowRejection::Json
        );
        assert_eq!(
            convert(row(
                r#"{"role":"assistant","message_id":"assistant-1","metadata":{"created_at":"not a timestamp","metrics":{"input_tokens":1}}}"#,
            ))
            .unwrap_err(),
            RowRejection::Timestamp
        );
    }
}
