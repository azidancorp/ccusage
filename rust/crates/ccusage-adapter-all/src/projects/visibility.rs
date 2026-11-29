use std::collections::BTreeMap;

use ccusage_core::{
    TimestampMs,
    cli::{DateBound, IsoDate},
    date_at, resolve_tz,
};

use super::{AllAccumulator, ReportRow, SharedArgs, codex, repository_root};

/// The report's current day in its timezone.
pub(super) fn today(shared: &SharedArgs) -> IsoDate {
    let now = TimestampMs::from_millis(shared.clock.now().as_millisecond());
    date_at(now, &resolve_tz(shared.timezone.as_ref()))
}

/// The last 30 calendar days of the selected period, ending at `--until` or today.
pub(super) fn recent_window(shared: &SharedArgs, today: IsoDate) -> SharedArgs {
    let end = shared.until.map_or(today, DateBound::day);
    let start = end.checked_add_days(-29).map(DateBound::from);
    let since = match (shared.since, start) {
        (Some(since), Some(start)) => Some(since.max(start)),
        (since, start) => since.or(start),
    };
    SharedArgs {
        since,
        until: Some(end.into()),
        ..shared.clone()
    }
}

pub(super) fn select(
    rows: Vec<ReportRow>,
    recent: &[ReportRow],
    shared: &SharedArgs,
    by_directory: bool,
) -> Vec<ReportRow> {
    let cost: f64 = rows.iter().map(|row| row.total_cost).sum();
    let tokens: u128 = rows.iter().map(|row| u128::from(row.total_tokens)).sum();
    let recent_cost: f64 = recent.iter().map(|row| row.total_cost).sum();
    let recent_tokens: u128 = recent.iter().map(|row| u128::from(row.total_tokens)).sum();
    let recent: BTreeMap<_, _> = recent
        .iter()
        .map(|row| (row.period.as_str(), row))
        .collect();
    let cwd = std::env::current_dir().ok().and_then(|cwd| {
        if by_directory {
            Some(cwd.to_string_lossy().into_owned())
        } else {
            repository_root(cwd.to_str()?).or_else(|| Some(cwd.to_string_lossy().into_owned()))
        }
    });
    let mut visible = Vec::new();
    let mut other = AllAccumulator::default();
    let mut hidden = 0;
    for row in rows {
        let significant =
            share(row.total_cost, cost, 0.001) || token_share(row.total_tokens, tokens, 1000);
        let active = recent.get(row.period.as_str()).is_some_and(|row| {
            share(row.total_cost, recent_cost, 0.01)
                || token_share(row.total_tokens, recent_tokens, 100)
        });
        let pinned = shared.project.is_some()
            || cwd.as_deref() == Some(row.period.as_str())
            || row.period == "Unknown project"
            || row.period == codex::projects::RESTORED_PROJECT_LABEL
            || row
                .model_breakdowns
                .iter()
                .any(|model| model.missing_pricing);
        if significant || active || pinned {
            visible.push(row);
        } else {
            add_to_other(&mut other, row);
            hidden += 1;
        }
    }
    if hidden > 0 {
        visible.push(other.into_row(format!("Other projects ({hidden})")));
    }
    visible
}

/// Folds a project into the Other row through its per-agent breakdowns, which
/// sum to the project's totals.
fn add_to_other(other: &mut AllAccumulator, row: ReportRow) {
    match row {
        ReportRow::Source(source) => other.add(source),
        ReportRow::Period(period) => {
            for source in period.agent_breakdowns {
                other.add(source);
            }
        }
    }
}

fn share(value: f64, total: f64, threshold: f64) -> bool {
    value > 0.0 && total > 0.0 && value >= total * threshold
}

fn token_share(value: u64, total: u128, denominator: u128) -> bool {
    value > 0 && u128::from(value) * denominator >= total
}

#[cfg(test)]
mod tests {
    use super::*;
    use ccusage_adapter_common::rows::{RowUsage, SourceRow};
    use crate::ModelBreakdown;

    fn row(name: &str, cost: f64, tokens: u64) -> ReportRow {
        let mut project = AllAccumulator::default();
        project.add(SourceRow {
            agent: "test",
            metadata: None,
            usage: RowUsage {
                period: name.into(),
                models_used: vec![],
                input_tokens: tokens,
                output_tokens: 0,
                cache_creation_tokens: 0,
                cache_read_tokens: 0,
                total_tokens: tokens,
                total_cost: cost,
                model_breakdowns: vec![],
            },
        });
        project.into_row(name.into())
    }

    #[test]
    fn keeps_cost_or_token_significance_and_preserves_other_totals() {
        let rows = vec![
            row("large", 9988.5, 997998),
            row("cost boundary", 10.0, 1),
            row("cheap tokens", 1.0, 2000),
            row("dust", 0.5, 1),
        ];
        let selected = select(rows, &[], &SharedArgs::with_defaults(), false);
        assert_eq!(
            selected
                .iter()
                .map(|row| row.period.as_str())
                .collect::<Vec<_>>(),
            [
                "large",
                "cost boundary",
                "cheap tokens",
                "Other projects (1)"
            ]
        );
        assert_eq!(
            selected.iter().map(|row| row.total_cost).sum::<f64>(),
            10000.0
        );
        assert_eq!(
            selected.iter().map(|row| row.total_tokens).sum::<u64>(),
            1000000
        );
    }

    #[test]
    fn recent_share_protects_small_active_projects_on_either_metric() {
        let rows = vec![
            row("old large", 1000000.0, 1000000000),
            row("recent cost", 1.0, 1),
            row("recent tokens", 0.0, 2),
            row("dust", 0.0, 1),
        ];
        let recent = vec![
            row("old large", 99.0, 197),
            row("recent cost", 1.0, 1),
            row("recent tokens", 0.0, 2),
        ];
        let selected = select(rows, &recent, &SharedArgs::with_defaults(), false);
        assert_eq!(
            selected
                .iter()
                .map(|row| row.period.as_str())
                .collect::<Vec<_>>(),
            [
                "old large",
                "recent cost",
                "recent tokens",
                "Other projects (1)"
            ]
        );
    }

    #[test]
    fn diagnostic_and_explicitly_filtered_rows_stay_visible() {
        let mut unpriced = row("unpriced", 0.0, 1);
        unpriced.model_breakdowns.push(ModelBreakdown {
            model_name: "missing".into(),
            missing_pricing: true,
            ..ModelBreakdown::default()
        });
        let rows = vec![
            row("large", 1000000.0, 1000000000),
            row("Unknown project", 0.0, 1),
            row(codex::projects::RESTORED_PROJECT_LABEL, 0.0, 1),
            unpriced,
        ];
        assert_eq!(
            select(rows, &[], &SharedArgs::with_defaults(), false).len(),
            4
        );
        let scoped = SharedArgs {
            project: Some("/work".into()),
            ..SharedArgs::with_defaults()
        };
        assert_eq!(
            select(
                vec![row("large", 1000000.0, 1000000000), row("tiny", 0.0, 1)],
                &[],
                &scoped,
                false
            )[1]
            .period,
            "tiny"
        );
    }

    #[test]
    fn zero_cost_uses_token_shares_without_keeping_zero_activity() {
        let selected = select(
            vec![row("large", 0.0, 999999), row("dust", 0.0, 1)],
            &[row("dust", 0.0, 0)],
            &SharedArgs::with_defaults(),
            false,
        );
        assert_eq!(selected[1].period, "Other projects (1)");
    }

    #[test]
    fn recent_window_respects_selected_dates_and_calendar_days() {
        let date = |value| DateBound::parse(value).unwrap();
        let shared = SharedArgs {
            since: Some(date("20260201")),
            until: Some(date("20260310")),
            ..SharedArgs::with_defaults()
        };
        let window = recent_window(&shared, IsoDate::parse("2000-01-01").unwrap());
        assert_eq!(window.since, Some(date("20260209")));
        assert_eq!(window.until, shared.until);
        let shared = SharedArgs {
            since: Some(date("20260305")),
            ..shared
        };
        assert_eq!(
            recent_window(&shared, IsoDate::parse("2000-01-01").unwrap()).since,
            shared.since
        );
    }

    #[test]
    fn current_date_uses_the_report_timezone() {
        let shared = SharedArgs {
            timezone: Some("Pacific/Kiritimati".parse().unwrap()),
            clock: ccusage_core::cli::ReportClock::Fixed(
                "2026-01-01T15:00:00Z".parse().unwrap(),
            ),
            ..SharedArgs::with_defaults()
        };
        let window = recent_window(&shared, today(&shared));
        assert_eq!(window.until, DateBound::parse("20260102"));
        assert_eq!(window.since, DateBound::parse("20251204"));
    }
}
