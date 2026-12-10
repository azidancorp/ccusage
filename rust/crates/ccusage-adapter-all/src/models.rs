use std::collections::BTreeMap;

use ccusage_core::{ModelBreakdown, Totals, TotalsRow};

use super::{loader, report};
use crate::{
    Result,
    cli::{ModelsArgs, SortOrder},
    print_json_or_jq,
    types::ReportRow,
    wants_json,
};

const UNKNOWN_MODEL: &str = "unknown";

pub fn run(args: ModelsArgs) -> Result<()> {
    let result = loader::load_model_rows(&args.shared, &args.sources)?;
    super::emit_diagnostics(&result.diagnostics, &args.shared, &Default::default());
    let mut models = aggregate_models(&result.rows);
    sort_models(&mut models, args.shared.order.unwrap_or(SortOrder::Desc));
    if wants_json(&args.shared) {
        return print_json_or_jq(
            report::models_report_json(&models),
            args.shared.jq.as_deref(),
            args.shared.no_cost,
        );
    }
    report::print_models_table(&models, &args.shared)
}

fn sort_models(models: &mut [ModelBreakdown], order: SortOrder) {
    models.sort_by(|a, b| {
        let cost = match order {
            SortOrder::Asc => a.cost.total_cmp(&b.cost),
            SortOrder::Desc => b.cost.total_cmp(&a.cost),
        };
        cost.then_with(|| a.model_name.cmp(&b.model_name))
    });
}

fn aggregate_models(rows: &[ReportRow]) -> Vec<ModelBreakdown> {
    let mut groups = BTreeMap::<String, ModelBreakdown>::new();
    let mut merge = |item: &ModelBreakdown| {
        let target = groups
            .entry(item.model_name.clone())
            .or_insert_with(|| ModelBreakdown {
                model_name: item.model_name.clone(),
                ..ModelBreakdown::default()
            });
        target.merge(item);
    };
    for row in rows {
        for item in &row.model_breakdowns {
            merge(item);
        }
        if let Some(item) = unattributed_model(row) {
            merge(&item);
        }
    }
    groups.into_values().collect()
}

fn unattributed_model(row: &ReportRow) -> Option<ModelBreakdown> {
    let mut residual = ModelBreakdown {
        model_name: UNKNOWN_MODEL.to_string(),
        input_tokens: row.input_tokens,
        output_tokens: row.output_tokens,
        cache_creation_tokens: row.cache_creation_tokens,
        cache_read_tokens: row.cache_read_tokens,
        extra_total_tokens: row
            .total_tokens
            .saturating_sub(row.input_tokens)
            .saturating_sub(row.output_tokens)
            .saturating_sub(row.cache_creation_tokens)
            .saturating_sub(row.cache_read_tokens),
        cost: row.total_cost,
        ..ModelBreakdown::default()
    };
    for item in &row.model_breakdowns {
        residual.input_tokens = residual.input_tokens.saturating_sub(item.input_tokens);
        residual.output_tokens = residual.output_tokens.saturating_sub(item.output_tokens);
        residual.cache_creation_tokens = residual
            .cache_creation_tokens
            .saturating_sub(item.cache_creation_tokens);
        residual.cache_read_tokens = residual
            .cache_read_tokens
            .saturating_sub(item.cache_read_tokens);
        residual.extra_total_tokens = residual
            .extra_total_tokens
            .saturating_sub(item.extra_total_tokens);
        residual.cost -= item.cost;
    }
    (residual.total_tokens() != 0 || residual.cost.abs() > 1e-9).then_some(residual)
}

pub(super) fn models_totals(models: &[ModelBreakdown]) -> Totals {
    Totals::from_rows(models.iter().map(|model| TotalsRow {
        input_tokens: model.input_tokens,
        output_tokens: model.output_tokens,
        cache_creation_tokens: model.cache_creation_tokens,
        cache_read_tokens: model.cache_read_tokens,
        total_tokens: model.total_tokens(),
        cost: model.cost,
        credits: None,
        model_breakdowns: std::slice::from_ref(model),
    }))
}

#[cfg(test)]
mod tests {
    use ccusage_adapter_common::rows::RowUsage;

    use super::*;

    fn row(breakdowns: Vec<ModelBreakdown>) -> ReportRow {
        let input_tokens = breakdowns.iter().map(|item| item.input_tokens).sum();
        let output_tokens = breakdowns.iter().map(|item| item.output_tokens).sum();
        let cache_creation_tokens = breakdowns
            .iter()
            .map(|item| item.cache_creation_tokens)
            .sum();
        let cache_read_tokens = breakdowns.iter().map(|item| item.cache_read_tokens).sum();
        let total_tokens = breakdowns.iter().map(ModelBreakdown::total_tokens).sum();
        let total_cost = breakdowns.iter().map(|item| item.cost).sum();
        ReportRow::Source(ccusage_adapter_common::rows::SourceRow {
            agent: "claude",
            metadata: None,
            usage: RowUsage {
                period: "2026-01-01".into(),
                models_used: breakdowns
                    .iter()
                    .map(|item| item.model_name.clone())
                    .collect(),
                input_tokens,
                output_tokens,
                cache_creation_tokens,
                cache_read_tokens,
                total_tokens,
                total_cost,
                model_breakdowns: breakdowns,
            },
        })
    }

    fn model(name: &str, input: u64, cost: f64) -> ModelBreakdown {
        ModelBreakdown {
            model_name: name.into(),
            input_tokens: input,
            cost,
            ..ModelBreakdown::default()
        }
    }

    #[test]
    fn aggregates_equal_model_labels_and_preserves_pricing_markers() {
        let mut first = model("claude-opus-5", 10, 0.2);
        first.output_tokens = 2;
        first.cache_creation_tokens = 3;
        first.cache_read_tokens = 4;
        first.extra_total_tokens = 5;
        first.missing_pricing = true;
        first.estimated_pricing = true;
        first.stored_cost = Some(0.1);
        let mut second = model("claude-opus-5", 20, 0.3);
        second.stored_cost = Some(0.2);
        let rows = vec![
            row(vec![first]),
            row(vec![second]),
            row(vec![model("gpt-5", 1, 1.0)]),
        ];

        let mut models = aggregate_models(&rows);
        sort_models(&mut models, SortOrder::Desc);

        assert_eq!(models[0].model_name, "gpt-5");
        assert_eq!(models[1].model_name, "claude-opus-5");
        assert_eq!(models[1].input_tokens, 30);
        assert_eq!(models[1].output_tokens, 2);
        assert_eq!(models[1].cache_creation_tokens, 3);
        assert_eq!(models[1].cache_read_tokens, 4);
        assert_eq!(models[1].total_tokens(), 44);
        assert_eq!(models[1].cost, 0.5);
        assert!((models[1].stored_cost.unwrap() - 0.3).abs() < 1e-12);
        assert!(models[1].missing_pricing);
        assert!(models[1].estimated_pricing);
    }

    #[test]
    fn attributes_usage_without_a_model_to_unknown() {
        let mut usage = row(vec![]);
        usage.input_tokens = 7;
        usage.output_tokens = 3;
        usage.total_tokens = 10;
        usage.total_cost = 0.25;

        let models = aggregate_models(&[usage]);

        assert_eq!(models.len(), 1);
        assert_eq!(models[0].model_name, UNKNOWN_MODEL);
        assert_eq!(models[0].total_tokens(), 10);
        assert_eq!(models[0].cost, 0.25);
    }

    #[test]
    fn ascending_order_uses_cost_then_model_name() {
        let mut models = vec![model("z", 0, 0.0), model("b", 0, 1.0), model("a", 0, 1.0)];
        sort_models(&mut models, SortOrder::Asc);
        assert_eq!(
            models
                .iter()
                .map(|model| model.model_name.as_str())
                .collect::<Vec<_>>(),
            ["z", "a", "b"]
        );
    }
}
