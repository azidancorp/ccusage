use crate::{CodexServiceTier, cli::CodexSpeed};

const CODEX_FAST_COST_MULTIPLIER_START_MILLIS: i64 = 1_775_520_000_000;
const CODEX_FAST_COST_MULTIPLIER_END_MILLIS: i64 = 1_778_284_800_000;
const CODEX_FAST_COST_MULTIPLIER_RESTART_MILLIS: i64 = 1_778_787_180_000;
const CODEX_FAST_COST_MULTIPLIER_LATEST_END_MILLIS: i64 = 1_783_674_380_097;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CodexSpeedPolicy {
    Auto(CodexServiceTier),
    Forced(CodexServiceTier),
}

impl From<CodexSpeed> for CodexSpeedPolicy {
    fn from(speed: CodexSpeed) -> Self {
        match speed {
            CodexSpeed::Auto => Self::Auto(CodexServiceTier::Standard),
            CodexSpeed::Standard => Self::Forced(CodexServiceTier::Standard),
            CodexSpeed::Fast => Self::Forced(CodexServiceTier::Fast),
            CodexSpeed::Flex => Self::Forced(CodexServiceTier::Flex),
        }
    }
}

pub fn resolve_codex_speed(requested: CodexSpeed) -> CodexSpeedPolicy {
    match requested {
        CodexSpeed::Auto => CodexSpeedPolicy::Auto(CodexServiceTier::Standard),
        CodexSpeed::Standard => CodexSpeedPolicy::Forced(CodexServiceTier::Standard),
        CodexSpeed::Fast => CodexSpeedPolicy::Forced(CodexServiceTier::Fast),
        CodexSpeed::Flex => CodexSpeedPolicy::Forced(CodexServiceTier::Flex),
    }
}

/// The tier an event prices at: the tier Codex recorded, or Fast inside the
/// historical windows where personal accounts were billed the fast multiplier
/// without a recorded tier. Both aggregation paths resolve tiers through here
/// so a cached run and a date-filtered run agree.
pub(crate) fn effective_service_tier(
    recorded: Option<CodexServiceTier>,
    timestamp: crate::TimestampMs,
) -> Option<CodexServiceTier> {
    recorded.or_else(|| {
        is_personal_historical_fast_window(timestamp).then_some(CodexServiceTier::Fast)
    })
}

pub(crate) fn is_personal_historical_fast_window(timestamp: crate::TimestampMs) -> bool {
    let millis = timestamp.as_millis();
    (CODEX_FAST_COST_MULTIPLIER_START_MILLIS..CODEX_FAST_COST_MULTIPLIER_END_MILLIS)
        .contains(&millis)
        || (CODEX_FAST_COST_MULTIPLIER_RESTART_MILLIS..CODEX_FAST_COST_MULTIPLIER_LATEST_END_MILLIS)
            .contains(&millis)
}

#[cfg(test)]
mod tests {
    use super::is_personal_historical_fast_window;

    #[test]
    fn preserves_personal_historical_fast_windows() {
        let before_gap = crate::parse_ts_timestamp("2026-05-08T23:59:59.999Z").unwrap();
        let gap_start = crate::parse_ts_timestamp("2026-05-09T00:00:00.000Z").unwrap();
        let restart = crate::parse_ts_timestamp("2026-05-14T19:33:00.000Z").unwrap();
        let cutoff = crate::parse_ts_timestamp("2026-07-10T09:06:20.097Z").unwrap();

        assert!(is_personal_historical_fast_window(before_gap));
        assert!(!is_personal_historical_fast_window(gap_start));
        assert!(is_personal_historical_fast_window(restart));
        assert!(!is_personal_historical_fast_window(cutoff));
    }
}
