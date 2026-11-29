//! Output for the personal `ccusage projects` report.

use serde_json::{Value, json};

use super::{
    json::{agent_json, totals_json},
    table::{MODELS_COLUMN, all_table_columns, all_table_row},
    totals,
};
use crate::{
    Color, ColumnKind, Result, SimpleTable,
    cli::{AgentReportKind, SharedArgs},
    color, format_breakdown_model_label, format_currency, format_models_multiline,
    format_number, print_box_title, print_estimated_pricing_notes_for_models,
    print_missing_pricing_warnings_for_models, should_use_compact_layout,
    types::ReportRow,
};

/// Column of the Agent label in the unified rows the project table reuses.
const AGENT_COLUMN: usize = 1;

pub(crate) fn projects_report_json(rows: &[ReportRow], include_agents: bool) -> Value {
    let projects: Vec<_> = rows
        .iter()
        .map(|row| {
            let mut value = agent_json(row.agent(), row);
            let object = value.as_object_mut().expect("report rows are objects");
            object.remove("agent");
            object.insert("project".into(), json!(row.period));
            object.insert(
                "projectPath".into(),
                if crate::projects::is_absolute_project(&row.period) {
                    json!(row.period)
                } else {
                    Value::Null
                },
            );
            object.insert("agents".into(), json!(row.agents().unwrap_or_default()));
            if include_agents && let Some(breakdowns) = row.agent_breakdowns() {
                object.insert(
                    "agentBreakdowns".into(),
                    breakdowns
                        .iter()
                        .map(|source| agent_json(source.agent, &source.usage))
                        .collect(),
                );
            }
            value
        })
        .collect();
    json!({"projects": projects, "totals": totals_json(rows)})
}

pub(crate) fn print_projects_table(rows: &[ReportRow], shared: &SharedArgs) -> Result<()> {
    print_box_title("Project Usage Report", shared)?;
    if rows.is_empty() {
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
    let show_models = shared.show_models || shared.breakdown;
    let (mut headers, mut columns) = if compact {
        (
            vec!["Project", "Models", "Tokens", "Cost (USD)"],
            vec![
                ColumnKind::Primary,
                ColumnKind::Models,
                ColumnKind::Numeric,
                ColumnKind::Numeric,
            ],
        )
    } else {
        let (mut headers, mut columns) =
            all_table_columns(AgentReportKind::Session, false, false);
        headers[0] = "Project";
        headers.remove(AGENT_COLUMN);
        columns.remove(AGENT_COLUMN);
        (headers, columns)
    };
    // Both layouts now hold Models at index 1 (Agent was removed).
    let models_column = MODELS_COLUMN - 1;
    if !show_models {
        headers.remove(models_column);
        columns.remove(models_column);
    }
    if shared.no_cost {
        headers.pop();
        columns.pop();
    }
    let mut table =
        SimpleTable::new(headers, columns, crate::terminal_style(shared)).with_terminal_width(width);
    let shape = |mut cells: Vec<String>| {
        if !show_models {
            cells.remove(models_column);
        }
        if shared.no_cost {
            cells.pop();
        }
        cells
    };
    for row in rows {
        table.push(shape(project_cells(row, compact)));
        if shared.breakdown {
            for model in &row.model_breakdowns {
                let grey = |value: String| color(shared, value, Color::Grey);
                let label = grey(format_breakdown_model_label(&model.model_name));
                let cells = if compact {
                    vec![
                        String::new(),
                        label,
                        grey(format_number(model.total_tokens())),
                        grey(format_currency(model.cost)),
                    ]
                } else {
                    vec![
                        String::new(),
                        label,
                        grey(format_number(model.input_tokens)),
                        grey(format_number(model.output_tokens)),
                        grey(format_number(model.cache_creation_tokens)),
                        grey(format_number(model.cache_read_tokens)),
                        grey(format_number(model.total_tokens())),
                        grey(format_currency(model.cost)),
                    ]
                };
                table.push_attached(shape(cells));
            }
        }
    }
    table.separator();
    let totals = totals(rows);
    let total = |value: String| color(shared, value, Color::Yellow);
    let models = rows
        .iter()
        .flat_map(|row| row.models_used.iter().cloned())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let total_models = format_models_multiline(&models);
    let total_cells = if compact {
        vec![
            total("Total".into()),
            total_models,
            total(format_number(totals.total_tokens)),
            total(format_currency(totals.total_cost)),
        ]
    } else {
        vec![
            total("Total".into()),
            format_models_multiline(&models),
            total(format_number(totals.input_tokens)),
            total(format_number(totals.output_tokens)),
            total(format_number(totals.cache_creation_tokens)),
            total(format_number(totals.cache_read_tokens)),
            total(format_number(totals.total_tokens)),
            total(format_currency(totals.total_cost)),
        ]
    };
    table.push(shape(total_cells));
    table.print()?;
    print_missing_pricing_warnings_for_models(
        totals.unpriced_models.iter().map(String::as_str),
        shared.offline,
    );
    print_estimated_pricing_notes_for_models(totals.estimated_models.iter().map(String::as_str));
    Ok(())
}

/// Cells in the project table's full column order: Project, Models, usage, Cost.
fn project_cells(row: &ReportRow, compact: bool) -> Vec<String> {
    if compact {
        return vec![
            row.period.clone(),
            format_models_multiline(&row.models_used),
            format_number(row.total_tokens),
            format_currency(row.total_cost),
        ];
    }
    let mut cells = all_table_row(row, false, false, false);
    // Unified period rows leave Models blank; a project row lists its models.
    cells[MODELS_COLUMN] = format_models_multiline(&row.models_used);
    cells.remove(AGENT_COLUMN);
    cells
}
