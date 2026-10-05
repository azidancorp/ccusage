use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use jiff::tz::TimeZone as JiffTimeZone;
use serde::Deserialize;

use ccusage_adapter_common::jsonl;

use super::paths::{
    KIMI_CONFIG_JSON_FILE_NAME, KIMI_CONFIG_TOML_FILE_NAME, KIMI_MODEL_NAME_ENV, KimiWireContext,
    MAIN_STREAM_ID, combine_stream_id, root_from_wire_path, wire_context_from_path,
};
use crate::{
    LoadedEntry, PricingMap, Result, TimestampMs, TokenUsageRaw, UsageEntry, UsageMessage,
    apply_total_token_fallback, calculate_cost_for_usage_at, cli::CostMode, fast::LinePrefilter,
    format_date_tz, missing_pricing_model_for_candidates,
};

const DEFAULT_MODEL: &str = "kimi-for-coding";
const DEFAULT_PROVIDER: &str = "moonshot";
const KIMI_FOR_CODING_K2_6_CUTOFF_MS: i64 = 1_776_698_890_072;

const KIMI_FOR_CODING_HIGHSPEED_PRICING_MODEL: &str = "moonshotai/kimi-k2.7-code-highspeed";

/// Kimi `config.json` document, used to read the configured display model.
#[derive(Debug, Deserialize)]
struct KimiConfig {
    #[serde(default, deserialize_with = "jsonl::non_empty_string")]
    model: Option<String>,
}

/// A single Kimi wire JSONL line. Only the fields ccusage consumes are declared;
/// serde skips everything else.
#[derive(Debug, Deserialize)]
struct KimiWireLine {
    #[serde(default, deserialize_with = "jsonl::non_empty_string")]
    r#type: Option<String>,
    // old format
    message: Option<KimiWireMessage>,
    #[serde(default, deserialize_with = "jsonl::lenient_f64")]
    timestamp: Option<f64>,
    // new Kimi Code format
    #[serde(default, deserialize_with = "jsonl::non_empty_string")]
    model: Option<String>,
    usage: Option<KimiCodeUsage>,
    #[serde(
        rename = "usageScope",
        default,
        deserialize_with = "jsonl::non_empty_string"
    )]
    usage_scope: Option<String>,
    #[serde(default, deserialize_with = "jsonl::lenient_i64")]
    time: Option<i64>,
}

/// The `message` block carried by a Kimi wire line.
#[derive(Debug, Deserialize)]
struct KimiWireMessage {
    #[serde(default, deserialize_with = "jsonl::non_empty_string")]
    r#type: Option<String>,
    payload: Option<KimiWirePayload>,
}

/// The `message.payload` block carrying token usage and the message id.
#[derive(Debug, Deserialize)]
struct KimiWirePayload {
    token_usage: Option<KimiTokenUsage>,
    #[serde(default, deserialize_with = "jsonl::non_empty_string")]
    message_id: Option<String>,
    event: Option<Box<KimiWireMessage>>,
    #[serde(default, deserialize_with = "jsonl::non_empty_string")]
    task_tool_call_id: Option<String>,
    #[serde(default, deserialize_with = "jsonl::non_empty_string")]
    agent_id: Option<String>,
    #[serde(default, deserialize_with = "jsonl::non_empty_string")]
    parent_tool_call_id: Option<String>,
}

/// Token counts reported under `message.payload.token_usage`.
#[derive(Debug, Default, Deserialize)]
struct KimiTokenUsage {
    #[serde(default, deserialize_with = "jsonl::lenient_u64")]
    input_other: u64,
    #[serde(default, deserialize_with = "jsonl::lenient_u64")]
    output: u64,
    #[serde(default, deserialize_with = "jsonl::lenient_u64")]
    input_cache_creation: u64,
    #[serde(default, deserialize_with = "jsonl::lenient_u64")]
    input_cache_read: u64,
    #[serde(default, deserialize_with = "jsonl::lenient_u64")]
    total: u64,
}

#[derive(Debug, Default, Deserialize)]
struct KimiCodeUsage {
    #[serde(
        rename = "inputOther",
        default,
        deserialize_with = "jsonl::lenient_u64"
    )]
    input_other: u64,
    #[serde(default, deserialize_with = "jsonl::lenient_u64")]
    output: u64,
    #[serde(
        rename = "inputCacheCreation",
        default,
        deserialize_with = "jsonl::lenient_u64"
    )]
    input_cache_creation: u64,
    #[serde(
        rename = "inputCacheRead",
        default,
        deserialize_with = "jsonl::lenient_u64"
    )]
    input_cache_read: u64,
}

#[derive(Debug, Clone)]
pub(super) struct KimiUsageEntry {
    timestamp: TimestampMs,
    timestamp_text: String,
    session_id: String,
    stream_id: String,
    model: String,
    message_id: Option<String>,
    input_tokens: u64,
    output_tokens: u64,
    cache_creation_tokens: u64,
    cache_read_tokens: u64,
    extra_total_tokens: u64,
}

#[derive(Debug, Clone)]
struct KimiModelInfo {
    display_model: String,
}

impl KimiModelInfo {
    fn default_model() -> Self {
        Self {
            display_model: DEFAULT_MODEL.to_string(),
        }
    }

    fn from_model(model: &str) -> Self {
        Self {
            display_model: non_empty_string(model).unwrap_or(DEFAULT_MODEL).to_string(),
        }
    }
}

pub(super) fn read_wire_file(path: &Path) -> Result<Vec<KimiUsageEntry>> {
    let model = read_model_from_config(path);
    let context = wire_context_from_path(path).unwrap_or_else(|| KimiWireContext {
        session_id: extract_session_id_from_parent(path),
        stream_id: MAIN_STREAM_ID.to_string(),
    });
    let fallback_timestamp = file_modified_timestamp(path);
    let content = fs::read(path)?;
    // Usable Kimi wire lines carry either `token_usage` (old format) or `usage.record` (new).
    let prefilter = LinePrefilter::any(&[br#""token_usage""#, br#""usage.record""#]);
    Ok(jsonl::records::<KimiWireLine>(&content, Some(&prefilter))
        .filter_map(|line| wire_line_to_entry(&line, &model, fallback_timestamp, &context))
        .collect::<Vec<_>>())
}

fn read_model_from_config(file_path: &Path) -> KimiModelInfo {
    if let Ok(model) = env::var(KIMI_MODEL_NAME_ENV) {
        if let Some(model) = non_empty_string(&model) {
            return KimiModelInfo::from_model(model);
        }
    }
    let Some(root) = kimi_root_from_wire_path(file_path) else {
        return KimiModelInfo::default_model();
    };
    if let Ok(content) = fs::read_to_string(root.join(KIMI_CONFIG_TOML_FILE_NAME))
        && let Some(model) = parse_config_toml_model(&content)
    {
        return model;
    }
    if let Ok(content) = fs::read_to_string(root.join(KIMI_CONFIG_JSON_FILE_NAME))
        && let Ok(config) = serde_json::from_str::<KimiConfig>(&content)
        && let Some(model) = config.model
    {
        return KimiModelInfo::from_model(&model);
    }
    KimiModelInfo::default_model()
}

fn parse_config_toml_model(content: &str) -> Option<KimiModelInfo> {
    let default_model = toml_string_assignment(content.lines(), "default_model")?;
    let model_table = find_toml_model_table(content, &default_model);
    let table_model = toml_string_assignment(model_table.iter().copied(), "model");
    let display_model = table_model
        .as_deref()
        .or(Some(default_model.as_str()))
        .and_then(non_empty_string)
        .unwrap_or(DEFAULT_MODEL)
        .to_string();
    Some(KimiModelInfo { display_model })
}

fn find_toml_model_table<'a>(content: &'a str, model: &str) -> Vec<&'a str> {
    let header = format!("[models.\"{model}\"]");
    let mut in_table = false;
    content
        .lines()
        .filter(move |line| {
            let trimmed = line.trim();
            if trimmed == header {
                in_table = true;
                return false;
            }
            if in_table && trimmed.starts_with('[') {
                in_table = false;
            }
            in_table
        })
        .collect()
}

fn toml_string_assignment<'a>(
    lines: impl IntoIterator<Item = &'a str>,
    key: &str,
) -> Option<String> {
    lines.into_iter().find_map(|line| {
        let line = line.split('#').next()?.trim();
        let (left, right) = line.split_once('=')?;
        (left.trim() == key).then(|| parse_toml_string(right.trim()))?
    })
}

fn parse_toml_string(value: &str) -> Option<String> {
    let value = value.strip_prefix('"')?.strip_suffix('"')?;
    non_empty_string(value).map(ToString::to_string)
}

fn non_empty_string(value: &str) -> Option<&str> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn kimi_root_from_wire_path(file_path: &Path) -> Option<PathBuf> {
    root_from_wire_path(file_path)
}

fn file_modified_timestamp(path: &Path) -> TimestampMs {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
        .map(TimestampMs::from_millis)
        .unwrap_or(TimestampMs::UNIX_EPOCH)
}

fn wire_line_to_entry(
    line: &KimiWireLine,
    model: &KimiModelInfo,
    fallback_timestamp: TimestampMs,
    context: &KimiWireContext,
) -> Option<KimiUsageEntry> {
    match line.r#type.as_deref() {
        Some("usage.record") => wire_line_to_entry_new(line, model, fallback_timestamp, context),
        Some("metadata") => None,
        _ => wire_line_to_entry_old(line, model, fallback_timestamp, context),
    }
}

fn wire_line_to_entry_new(
    line: &KimiWireLine,
    configured_model: &KimiModelInfo,
    fallback_timestamp: TimestampMs,
    context: &KimiWireContext,
) -> Option<KimiUsageEntry> {
    // Only aggregate turn-level records; session records are cumulative totals.
    if line.usage_scope.as_deref() != Some("turn") {
        return None;
    }
    let usage_counts = line.usage.as_ref()?;
    let usage = TokenUsageRaw {
        input_tokens: usage_counts.input_other,
        output_tokens: usage_counts.output,
        cache_creation_input_tokens: usage_counts.input_cache_creation,
        cache_read_input_tokens: usage_counts.input_cache_read,
        speed: None,
        cache_creation: None,
    };
    let (usage, extra_total_tokens) = apply_total_token_fallback(usage, 0, 0);
    if crate::total_usage_tokens(usage) + extra_total_tokens == 0 {
        return None;
    }
    let timestamp = line
        .time
        .map(TimestampMs::from_millis)
        .unwrap_or(fallback_timestamp);
    let model = line
        .model
        .as_deref()
        .unwrap_or(&configured_model.display_model);
    let model = model
        .strip_prefix("kimi-code/")
        .unwrap_or(model)
        .to_string();
    Some(KimiUsageEntry {
        timestamp,
        timestamp_text: crate::format_rfc3339_millis(timestamp),
        session_id: context.session_id.clone(),
        stream_id: context.stream_id.clone(),
        model,
        message_id: None,
        input_tokens: usage.input_tokens,
        output_tokens: usage.output_tokens,
        cache_creation_tokens: usage.cache_creation_input_tokens,
        cache_read_tokens: usage.cache_read_input_tokens,
        extra_total_tokens,
    })
}

fn wire_line_to_entry_old(
    line: &KimiWireLine,
    model: &KimiModelInfo,
    fallback_timestamp: TimestampMs,
    context: &KimiWireContext,
) -> Option<KimiUsageEntry> {
    let message = line.message.as_ref()?;
    let (status_update, child_stream_id) = status_update_message(message)?;
    let payload = status_update.payload.as_ref()?;
    let token_usage = payload.token_usage.as_ref()?;
    let usage = TokenUsageRaw {
        input_tokens: token_usage.input_other,
        output_tokens: token_usage.output,
        cache_creation_input_tokens: token_usage.input_cache_creation,
        cache_read_input_tokens: token_usage.input_cache_read,
        speed: None,
        cache_creation: None,
    };
    let (usage, extra_total_tokens) = apply_total_token_fallback(usage, 0, token_usage.total);
    if crate::total_usage_tokens(usage) + extra_total_tokens == 0 {
        return None;
    }
    let timestamp = line
        .timestamp
        .and_then(timestamp_from_seconds)
        .unwrap_or(fallback_timestamp);
    Some(KimiUsageEntry {
        timestamp,
        timestamp_text: crate::format_rfc3339_millis(timestamp),
        session_id: context.session_id.clone(),
        stream_id: combine_stream_id(&context.stream_id, &child_stream_id),
        model: model.display_model.clone(),
        message_id: payload.message_id.clone(),
        input_tokens: usage.input_tokens,
        output_tokens: usage.output_tokens,
        cache_creation_tokens: usage.cache_creation_input_tokens,
        cache_read_tokens: usage.cache_read_input_tokens,
        extra_total_tokens,
    })
}

fn status_update_message(message: &KimiWireMessage) -> Option<(&KimiWireMessage, String)> {
    match message.r#type.as_deref()? {
        "StatusUpdate" => Some((message, MAIN_STREAM_ID.to_string())),
        "SubagentEvent" => {
            let payload = message.payload.as_ref()?;
            let event = payload.event.as_deref()?;
            if event.r#type.as_deref() != Some("StatusUpdate") {
                return None;
            }
            let subagent_id = payload
                .task_tool_call_id
                .as_deref()
                .or(payload.agent_id.as_deref())
                .or(payload.parent_tool_call_id.as_deref())
                .unwrap_or("unknown");
            Some((event, format!("subagent:{subagent_id}")))
        }
        _ => None,
    }
}

fn timestamp_from_seconds(seconds: f64) -> Option<TimestampMs> {
    if !seconds.is_finite() {
        return None;
    }
    let millis = (seconds * 1000.0).trunc();
    if millis < i64::MIN as f64 || millis > i64::MAX as f64 {
        return None;
    }
    Some(TimestampMs::from_millis(millis as i64))
}

fn extract_session_id_from_parent(file_path: &Path) -> String {
    file_path
        .parent()
        .and_then(Path::file_name)
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or("unknown")
        .to_string()
}

pub(super) fn kimi_entry_key(entry: &KimiUsageEntry) -> String {
    format!(
        "{}:{}:{}:{}:{}:{}:{}:{}:{}:{}",
        entry.session_id,
        entry.stream_id,
        entry.message_id.as_deref().unwrap_or_default(),
        entry.timestamp_text,
        entry.model,
        entry.input_tokens,
        entry.output_tokens,
        entry.cache_creation_tokens,
        entry.cache_read_tokens,
        entry.extra_total_tokens
    )
}

pub(super) fn kimi_entry_to_loaded(
    entry: KimiUsageEntry,
    tz: Option<&JiffTimeZone>,
    mode: CostMode,
    pricing: &PricingMap,
) -> LoadedEntry {
    let usage = TokenUsageRaw {
        input_tokens: entry.input_tokens,
        output_tokens: entry.output_tokens,
        cache_creation_input_tokens: entry.cache_creation_tokens,
        cache_read_input_tokens: entry.cache_read_tokens,
        speed: None,
        cache_creation: None,
    };
    let cost = calculate_kimi_cost(&entry, mode, pricing, usage);
    let missing_pricing_model = missing_kimi_pricing(&entry, mode, pricing, usage);
    let data = UsageEntry {
        session_id: Some(entry.session_id.clone()),
        timestamp: entry.timestamp_text,
        version: None,
        message: UsageMessage {
            usage,
            model: Some(entry.model.clone()),
            id: entry.message_id.clone(),
        },
        cost_usd: None,
        request_id: None,
        is_api_error_message: None,
        is_sidechain: None,
    };
    LoadedEntry {
        cwd: None,
        date: format_date_tz(entry.timestamp, tz),
        timestamp: entry.timestamp,
        project: Arc::from("kimi"),
        session_id: Arc::from(entry.session_id),
        project_path: Arc::from("Kimi"),
        cost,
        extra_total_tokens: entry.extra_total_tokens,
        credits: None,
        message_count: None,
        model: Some(entry.model),
        usage_limit_reset_time: None,
        missing_pricing_model,
        data,
    }
}

fn calculate_kimi_cost(
    entry: &KimiUsageEntry,
    mode: CostMode,
    pricing: &PricingMap,
    usage: TokenUsageRaw,
) -> f64 {
    match mode {
        CostMode::Display => 0.0,
        CostMode::Auto | CostMode::Calculate => {
            for candidate in model_candidates(entry) {
                if pricing.find(&candidate).is_some() {
                    return calculate_cost_for_usage_at(
                        Some(&candidate),
                        usage,
                        None,
                        Some(entry.timestamp),
                        CostMode::Calculate,
                        Some(pricing),
                    );
                }
            }
            0.0
        }
    }
}

fn missing_kimi_pricing(
    entry: &KimiUsageEntry,
    mode: CostMode,
    pricing: &PricingMap,
    usage: TokenUsageRaw,
) -> Option<String> {
    if mode == CostMode::Display {
        return None;
    }
    missing_pricing_model_for_candidates(
        &entry.model,
        model_candidates(entry),
        crate::total_usage_tokens(usage).saturating_add(entry.extra_total_tokens),
        Some(pricing),
    )
}

fn model_candidates(entry: &KimiUsageEntry) -> Vec<String> {
    let mut candidates = Vec::new();
    if is_kimi_for_coding_migrating_slug(&entry.model) {
        candidates.push(kimi_for_coding_pricing_model(entry.timestamp).to_string());
    }
    if is_kimi_for_coding_highspeed_slug(&entry.model) {
        // The subscription's highspeed tier serves kimi-k2.7-code-highspeed at
        // twice the standard kimi-k2.7-code rates. The slug names no version,
        // so the fuzzy scan cannot reach the catalog id from it, and the
        // `moonshotai/` spelling is required: LiteLLM carries the base model
        // as `moonshot/kimi-k2.7-code`, which that spelling would fuzzy-match
        // online and bill at 1x instead of the tier's 2x.
        candidates.push(KIMI_FOR_CODING_HIGHSPEED_PRICING_MODEL.to_string());
    }
    if is_kimi_k3_slug(&entry.model) {
        // K3 pricing lives under the base `moonshot/kimi-k3` id; the kimi-code
        // slugs (`k3`, `k3-256k`, `kimi-code/k3*`) name the same model at
        // different context windows and share its flat rate. Pushing the priced
        // id before the raw candidates stops the fuzzy scan from wrongly
        // matching the pricier `kimi-k3-fast` variant (or nothing at all).
        candidates.push("moonshot/kimi-k3".to_string());
    }
    candidates.extend([
        format!("{DEFAULT_PROVIDER}/{}", entry.model),
        format!("kimi/{}", entry.model),
        entry.model.clone(),
    ]);
    let mut seen = std::collections::HashSet::new();
    candidates.retain(|candidate| seen.insert(candidate.clone()));
    candidates
}

fn is_kimi_for_coding_migrating_slug(model: &str) -> bool {
    matches!(
        model.trim().to_ascii_lowercase().as_str(),
        "kimi-for-coding" | "kimi-code/kimi-for-coding"
    )
}

fn is_kimi_for_coding_highspeed_slug(model: &str) -> bool {
    matches!(
        model.trim().to_ascii_lowercase().as_str(),
        "kimi-for-coding-highspeed" | "kimi-code/kimi-for-coding-highspeed"
    )
}

fn is_kimi_k3_slug(model: &str) -> bool {
    matches!(
        model.trim().to_ascii_lowercase().as_str(),
        "k3" | "k3-256k" | "kimi-code/k3" | "kimi-code/k3-256k"
    )
}

fn kimi_for_coding_pricing_model(timestamp: TimestampMs) -> &'static str {
    if timestamp.as_millis() < KIMI_FOR_CODING_K2_6_CUTOFF_MS {
        "moonshot/kimi-k2.5"
    } else {
        "moonshot/kimi-k2.6"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ccusage_test_support::{EnvVarGuard, fs_fixture};

    #[test]
    fn kimi_root_resolves_correctly_for_both_path_layouts() {
        let fixture = fs_fixture!({
            "sessions/group/session-a/wire.jsonl": "",
            "sessions/ws/session-b/agents/agent-1/wire.jsonl": "",
        });
        let old_path = fixture.path("sessions/group/session-a/wire.jsonl");
        let new_path = fixture.path("sessions/ws/session-b/agents/agent-1/wire.jsonl");

        let old_root = kimi_root_from_wire_path(&old_path).unwrap();
        let new_root = kimi_root_from_wire_path(&new_path).unwrap();

        assert_eq!(old_root, fixture.root().to_path_buf());
        assert_eq!(new_root, fixture.root().to_path_buf());
    }

    #[test]
    fn falls_back_to_total_tokens_when_kimi_parts_are_missing() {
        let fixture = fs_fixture!({
            "sessions/group/session-a/wire.jsonl": "",
        });
        let file = fixture.path("sessions/group/session-a/wire.jsonl");
        let line = serde_json::from_value::<KimiWireLine>(serde_json::json!({
            "timestamp": 1770983427.123,
            "message": {
                "type": "StatusUpdate",
                "payload": {
                    "token_usage": {
                        "total": 432
                    }
                }
            }
        }))
        .unwrap();

        let context = wire_context_from_path(&file).unwrap();
        let model = KimiModelInfo::from_model("kimi-k2");
        let entry = wire_line_to_entry(&line, &model, TimestampMs::UNIX_EPOCH, &context).unwrap();

        assert_eq!(entry.output_tokens, 432);
        assert_eq!(entry.extra_total_tokens, 0);
    }

    #[test]
    fn prices_default_kimi_model_by_timestamp_without_changing_display_model() {
        let pricing = PricingMap::load_embedded();
        let usage = TokenUsageRaw {
            input_tokens: 100,
            output_tokens: 50,
            cache_creation_input_tokens: 20,
            cache_read_input_tokens: 10,
            speed: None,
            cache_creation: None,
        };
        let before_cutoff = KimiUsageEntry {
            timestamp: TimestampMs::from_millis(1_776_698_890_071),
            timestamp_text: "2026-04-20T15:28:10.071Z".to_string(),
            session_id: "session-a".to_string(),
            stream_id: MAIN_STREAM_ID.to_string(),
            model: DEFAULT_MODEL.to_string(),
            message_id: Some("msg-before".to_string()),
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            cache_creation_tokens: usage.cache_creation_input_tokens,
            cache_read_tokens: usage.cache_read_input_tokens,
            extra_total_tokens: 0,
        };
        let at_cutoff = KimiUsageEntry {
            timestamp: TimestampMs::from_millis(1_776_698_890_072),
            timestamp_text: "2026-04-20T15:28:10.072Z".to_string(),
            message_id: Some("msg-at".to_string()),
            ..before_cutoff.clone()
        };

        let before_cost = calculate_kimi_cost(&before_cutoff, CostMode::Calculate, &pricing, usage);
        let at_cost = calculate_kimi_cost(&at_cutoff, CostMode::Calculate, &pricing, usage);
        let loaded = kimi_entry_to_loaded(at_cutoff, None, CostMode::Calculate, &pricing);

        assert!((before_cost - 0.000226).abs() < f64::EPSILON);
        assert!((at_cost - 0.00032035).abs() < f64::EPSILON);
        assert_eq!(loaded.model.as_deref(), Some(DEFAULT_MODEL));
        assert_eq!(loaded.data.message.model.as_deref(), Some(DEFAULT_MODEL));
    }

    #[test]
    fn prices_k3_and_k3_256k_at_the_base_kimi_k3_rate() {
        let pricing = PricingMap::load_embedded();
        let usage = TokenUsageRaw {
            input_tokens: 100,
            output_tokens: 50,
            cache_creation_input_tokens: 0,
            cache_read_input_tokens: 10,
            speed: None,
            cache_creation: None,
        };
        let now = TimestampMs::from_millis(1_789_000_000_000);
        for slug in ["k3", "k3-256k", "kimi-code/k3", "kimi-code/k3-256k"] {
            let entry = KimiUsageEntry {
                timestamp: now,
                timestamp_text: "2026-08-31T12:00:00.000Z".to_string(),
                session_id: "session-a".to_string(),
                stream_id: MAIN_STREAM_ID.to_string(),
                model: slug.to_string(),
                message_id: Some("msg-k3".to_string()),
                input_tokens: usage.input_tokens,
                output_tokens: usage.output_tokens,
                cache_creation_tokens: usage.cache_creation_input_tokens,
                cache_read_tokens: usage.cache_read_input_tokens,
                extra_total_tokens: 0,
            };
            let cost = calculate_kimi_cost(&entry, CostMode::Calculate, &pricing, usage);
            // moonshot/kimi-k3: $3/M input, $15/M output, $0.30/M cache read;
            // 100*3e-6 + 50*15e-6 + 10*0.3e-6 = 0.001053
            assert!(
                (cost - 0.001053).abs() < 1e-12,
                "{slug} should price at the base kimi-k3 rate, got {cost}"
            );
        }
    }
    #[test]
    fn prices_kimi_for_coding_highspeed_at_the_k2_7_code_highspeed_rate() {
        let pricing = PricingMap::load_embedded();
        let usage = TokenUsageRaw {
            input_tokens: 100,
            output_tokens: 50,
            cache_creation_input_tokens: 0,
            cache_read_input_tokens: 10,
            speed: None,
            cache_creation: None,
        };
        let now = TimestampMs::from_millis(1_789_910_724_451);
        for slug in [
            "kimi-for-coding-highspeed",
            "kimi-code/kimi-for-coding-highspeed",
        ] {
            let entry = KimiUsageEntry {
                timestamp: now,
                timestamp_text: "2026-09-20T13:25:24.451Z".to_string(),
                session_id: "session-a".to_string(),
                stream_id: MAIN_STREAM_ID.to_string(),
                model: slug.to_string(),
                message_id: Some("msg-highspeed".to_string()),
                input_tokens: usage.input_tokens,
                output_tokens: usage.output_tokens,
                cache_creation_tokens: usage.cache_creation_input_tokens,
                cache_read_tokens: usage.cache_read_input_tokens,
                extra_total_tokens: 0,
            };
            let cost = calculate_kimi_cost(&entry, CostMode::Calculate, &pricing, usage);
            // moonshotai/kimi-k2.7-code-highspeed: $1.9/M input, $8/M output,
            // $0.38/M cache read; 100*1.9e-6 + 50*8e-6 + 10*0.38e-6 = 0.0005938
            assert!(
                (cost - 0.0005938).abs() < 1e-12,
                "{slug} should price at the kimi-k2.7-code-highspeed rate, got {cost}"
            );
            assert!(
                missing_kimi_pricing(&entry, CostMode::Calculate, &pricing, usage).is_none(),
                "{slug} should not report missing pricing"
            );
        }
    }

    #[test]
    fn reads_config_toml_display_slug() {
        let fixture = fs_fixture!({
            "config.toml": [
                r#"default_model = "kimi-code/kimi-for-coding""#,
                r#"[models."kimi-code/kimi-for-coding"]"#,
                r#"model = "kimi-for-coding""#,
            ]
            .join("\n"),
            "sessions/group/session-a/wire.jsonl": r#"{"timestamp":1776698890.072,"message":{"type":"StatusUpdate","payload":{"token_usage":{"input_other":100,"output":50,"input_cache_read":10,"input_cache_creation":20},"message_id":"msg-1"}}}"#,
        });
        let entries = read_wire_file(&fixture.path("sessions/group/session-a/wire.jsonl")).unwrap();

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].model, "kimi-for-coding");
    }

    #[test]
    fn prefers_model_name_env_over_config_files() {
        let fixture = fs_fixture!({
            "config.json": r#"{"model":"kimi-k2"}"#,
            "sessions/group/session-a/wire.jsonl": r#"{"timestamp":1776698890.072,"message":{"type":"StatusUpdate","payload":{"token_usage":{"input_other":100,"output":50},"message_id":"msg-1"}}}"#,
        });
        let _model = EnvVarGuard::set(KIMI_MODEL_NAME_ENV, "moonshot/kimi-k2.6");
        let entries = read_wire_file(&fixture.path("sessions/group/session-a/wire.jsonl")).unwrap();

        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].model, "moonshot/kimi-k2.6");
    }

    #[test]
    fn prices_scoped_kimi_for_coding_by_timestamp_without_changing_display_model() {
        let pricing = PricingMap::load_embedded();
        let usage = TokenUsageRaw {
            input_tokens: 100,
            output_tokens: 50,
            cache_creation_input_tokens: 20,
            cache_read_input_tokens: 10,
            speed: None,
            cache_creation: None,
        };
        let entry = KimiUsageEntry {
            timestamp: TimestampMs::from_millis(1_776_698_890_072),
            timestamp_text: "2026-04-20T15:28:10.072Z".to_string(),
            session_id: "session-a".to_string(),
            stream_id: MAIN_STREAM_ID.to_string(),
            model: "kimi-code/kimi-for-coding".to_string(),
            message_id: Some("msg-scoped".to_string()),
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            cache_creation_tokens: usage.cache_creation_input_tokens,
            cache_read_tokens: usage.cache_read_input_tokens,
            extra_total_tokens: 0,
        };

        let cost = calculate_kimi_cost(&entry, CostMode::Calculate, &pricing, usage);
        let loaded = kimi_entry_to_loaded(entry, None, CostMode::Calculate, &pricing);

        assert!((cost - 0.00032035).abs() < f64::EPSILON);
        assert_eq!(loaded.model.as_deref(), Some("kimi-code/kimi-for-coding"));
        assert_eq!(
            loaded.data.message.model.as_deref(),
            Some("kimi-code/kimi-for-coding")
        );
    }
}
