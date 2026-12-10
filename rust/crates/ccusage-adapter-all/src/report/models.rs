use serde_json::{Value, json};

use super::super::models::models_totals;
use crate::{
    Color, ColumnKind, ModelBreakdown, Result, SimpleTable, attach_estimated_models,
    attach_unpriced_models, cli::SharedArgs, color, format_currency, format_number, json_float,
    print_box_title, print_estimated_pricing_notes_for_models,
    print_missing_pricing_warnings_for_models, should_use_compact_layout,
};

pub(crate) fn models_report_json(models: &[ModelBreakdown]) -> Value {
    let totals = models_totals(models);
    let mut totals_json = json!({
        "inputTokens": totals.input_tokens,
        "outputTokens": totals.output_tokens,
        "cacheCreationTokens": totals.cache_creation_tokens,
        "cacheReadTokens": totals.cache_read_tokens,
        "totalTokens": totals.total_tokens,
        "totalCost": json_float(totals.total_cost),
    });
    attach_unpriced_models(&mut totals_json, totals.unpriced_models);
    attach_estimated_models(&mut totals_json, totals.estimated_models);
    json!({
        "models": models.iter().map(model_json).collect::<Vec<_>>(),
        "totals": totals_json,
    })
}

fn model_json(model: &ModelBreakdown) -> Value {
    let mut value = serde_json::to_value(model).expect("model breakdowns serialize");
    let object = value.as_object_mut().expect("model breakdowns are objects");
    object.insert("totalTokens".into(), json!(model.total_tokens()));
    if let Some(cost) = object.get_mut("cost") {
        *cost = json_float(model.cost);
    }
    value
}

pub(crate) fn print_models_table(models: &[ModelBreakdown], shared: &SharedArgs) -> Result<()> {
    print_box_title("Model Usage Report", shared)?;
    if models.is_empty() {
        ccusage_core::errln!("No usage data found.");
        return Ok(());
    }
    let width = crate::terminal_width();
    let compact = should_use_compact_layout(
        shared,
        ccusage_core::stdout_is_terminal(),
        width,
        crate::USAGE_COMPACT_WIDTH_THRESHOLD,
    );
    let (mut headers, mut columns) = if compact {
        (
            vec!["Model", "Tokens", "Cost (USD)"],
            vec![
                ColumnKind::Primary,
                ColumnKind::Numeric,
                ColumnKind::Numeric,
            ],
        )
    } else {
        (
            vec![
                "Model",
                "Input",
                "Output",
                "Cache Create",
                "Cache Read",
                "Total Tokens",
                "Cost (USD)",
            ],
            vec![
                ColumnKind::Primary,
                ColumnKind::Numeric,
                ColumnKind::Numeric,
                ColumnKind::Numeric,
                ColumnKind::Numeric,
                ColumnKind::Numeric,
                ColumnKind::Numeric,
            ],
        )
    };
    if shared.no_cost {
        headers.pop();
        columns.pop();
    }
    let mut table = SimpleTable::new(headers, columns, crate::terminal_style(shared))
        .with_terminal_width(width);
    for model in models {
        let mut cells = if compact {
            vec![
                model.model_name.clone(),
                format_number(model.total_tokens()),
                format_currency(model.cost),
            ]
        } else {
            vec![
                model.model_name.clone(),
                format_number(model.input_tokens),
                format_number(model.output_tokens),
                format_number(model.cache_creation_tokens),
                format_number(model.cache_read_tokens),
                format_number(model.total_tokens()),
                format_currency(model.cost),
            ]
        };
        if shared.no_cost {
            cells.pop();
        }
        table.push(cells);
    }
    table.separator();
    let totals = models_totals(models);
    let total = |value: String| color(shared, value, Color::Yellow);
    let mut total_cells = if compact {
        vec![
            total("Total".into()),
            total(format_number(totals.total_tokens)),
            total(format_currency(totals.total_cost)),
        ]
    } else {
        vec![
            total("Total".into()),
            total(format_number(totals.input_tokens)),
            total(format_number(totals.output_tokens)),
            total(format_number(totals.cache_creation_tokens)),
            total(format_number(totals.cache_read_tokens)),
            total(format_number(totals.total_tokens)),
            total(format_currency(totals.total_cost)),
        ]
    };
    if shared.no_cost {
        total_cells.pop();
    }
    table.push(total_cells);
    table.print()?;
    print_missing_pricing_warnings_for_models(
        totals.unpriced_models.iter().map(String::as_str),
        shared.offline,
    );
    print_estimated_pricing_notes_for_models(totals.estimated_models.iter().map(String::as_str));
    Ok(())
}
