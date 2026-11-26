use std::{
    collections::BTreeSet,
    io::{BufWriter, IsTerminal, Write},
};

use serde::{
    Serialize,
    ser::{SerializeMap, Serializer},
};
use serde_json::{Value, json};

use crate::{
    Align, Color, ModelBreakdown, Result, SimpleTable, UsageSummary, attach_unpriced_models,
    cli::{AgentReportKind, SharedArgs, SortOrder},
    cli_error, color, format_breakdown_model_label, format_currency, format_models_multiline,
    format_number, json_float,
    output::strip_cost_json,
    print_box_title, should_use_compact_layout, unpriced_models,
};

use super::types::{AllAccumulator, AllRow};

pub(super) fn projects_report_json(rows: &[AllRow], include_agents: bool) -> Value {
    let projects: Vec<_> = rows
        .iter()
        .map(|row| {
            let mut value = row_json(row, include_agents);
            let object = value.as_object_mut().expect("report rows are objects");
            object.remove("period");
            object.remove("agent");
            object.remove("metadata");
            if let Some(breakdowns) = object.remove("agents") {
                object.insert("agentBreakdowns".into(), breakdowns);
            }
            object.insert("project".into(), json!(row.period));
            object.insert(
                "projectPath".into(),
                if super::projects::is_absolute_project(&row.period) {
                    json!(row.period)
                } else {
                    Value::Null
                },
            );
            object.insert("agents".into(), json!(row.metadata_agents));
            value
        })
        .collect();
    json!({"projects":projects, "totals":totals_json(rows)})
}

pub(super) fn print_projects_table(rows: &[AllRow], shared: &SharedArgs) -> Result<()> {
    print_box_title("Project Usage Report", shared);
    if rows.is_empty() {
        eprintln!("No usage data found.");
        return Ok(());
    }
    let width = crate::terminal_width();
    let compact = should_use_compact_layout(
        shared,
        std::io::stdout().is_terminal(),
        width,
        crate::USAGE_COMPACT_WIDTH_THRESHOLD,
    );
    let show_models = shared.show_models || shared.breakdown;
    let (mut headers, mut aligns) =
        all_table_columns(AgentReportKind::Session, false, show_models, shared.no_cost);
    if compact {
        headers = vec!["Project", "Agents", "Tokens"];
        aligns = vec![Align::Left, Align::Left, Align::Right];
        if show_models {
            headers.insert(2, "Models");
            aligns.insert(2, Align::Left);
        }
        if !shared.no_cost {
            headers.push("Cost (USD)");
            aligns.push(Align::Right);
        }
    }
    headers[0] = "Project";
    headers.remove(1);
    aligns.remove(1);
    let mut table =
        SimpleTable::new(headers, aligns, crate::terminal_style(shared)).with_terminal_width(width);
    let mut total = AllAccumulator::default();
    for row in rows {
        table.push(project_table_row(row, compact, show_models, shared.no_cost));
        if shared.breakdown {
            for breakdown in &row.model_breakdowns {
                let mut cells = if compact {
                    vec![
                        String::new(),
                        format_breakdown_model_label(&breakdown.model_name),
                        format_number(breakdown.total_tokens()),
                    ]
                } else {
                    vec![
                        String::new(),
                        format_breakdown_model_label(&breakdown.model_name),
                        format_number(breakdown.input_tokens),
                        format_number(breakdown.output_tokens),
                        format_number(breakdown.cache_creation_tokens),
                        format_number(breakdown.cache_read_tokens),
                        format_number(breakdown.total_tokens()),
                    ]
                };
                if !shared.no_cost {
                    cells.push(format_currency(breakdown.cost));
                }
                table.push_attached(cells);
            }
        }
        total.add(row.clone());
    }
    table.separator();
    let cells = project_table_row(
        &total.into_row("Total".into()),
        compact,
        show_models,
        shared.no_cost,
    );
    table.push(cells);
    table.print()?;
    crate::print_missing_pricing_warnings(&all_rows_as_usage_summaries(rows), shared.offline);
    Ok(())
}

fn project_table_row(row: &AllRow, compact: bool, show_models: bool, no_cost: bool) -> Vec<String> {
    let mut cells = if compact {
        let mut cells = vec![
            row.period.clone(),
            String::new(),
            format_number(row.total_tokens),
        ];
        if show_models {
            cells.insert(2, String::new());
        }
        if !no_cost {
            cells.push(format_currency(row.total_cost));
        }
        cells
    } else {
        all_table_row(row, false, false, show_models, no_cost)
    };
    if show_models {
        cells[2] = format_models_multiline(&row.models_used);
    }
    cells.remove(1);
    cells
}

#[cfg(test)]
pub(super) fn report_json(rows: &[AllRow], kind: AgentReportKind) -> Value {
    report_json_with_agents(rows, kind, false)
}

pub(super) fn report_json_with_agents(
    rows: &[AllRow],
    kind: AgentReportKind,
    include_agents: bool,
) -> Value {
    json!({
        rows_key(kind): rows.iter().map(|row| row_json(row, include_agents)).collect::<Vec<_>>(),
        "totals": totals_json(rows),
    })
}

pub(super) fn sections_report_json(
    sections: &[(AgentReportKind, Vec<AllRow>)],
    command_kind: AgentReportKind,
    include_agents: bool,
) -> OrderedJsonMap {
    let mut fields = Vec::with_capacity(sections.len() + 1);
    for (kind, rows) in sections {
        fields.push((
            rows_key(*kind),
            Value::Array(
                rows.iter()
                    .map(|row| row_json(row, include_agents))
                    .collect(),
            ),
        ));
    }
    let command_rows = sections
        .iter()
        .find_map(|(kind, rows)| (*kind == command_kind).then_some(rows.as_slice()))
        .unwrap_or(&[]);
    fields.push(("totals", totals_json(command_rows)));
    OrderedJsonMap { fields }
}

pub(super) fn print_sections_report_json(
    sections: &[(AgentReportKind, Vec<AllRow>)],
    command_kind: AgentReportKind,
    include_agents: bool,
    jq: Option<&str>,
    no_cost: bool,
) -> Result<()> {
    let mut report = sections_report_json(sections, command_kind, include_agents);
    if no_cost {
        report.strip_costs();
    }
    if let Some(filter) = jq {
        let mut child = std::process::Command::new("jq")
            .arg(filter)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::inherit())
            .spawn()
            .map_err(|error| cli_error(format!("failed to run jq: {error}")))?;
        if let Some(stdin) = child.stdin.take() {
            let mut stdin = BufWriter::new(stdin);
            serde_json::to_writer(&mut stdin, &report)?;
            stdin.write_all(b"\n")?;
            stdin.flush()?;
        }
        let status = child.wait()?;
        if !status.success() {
            return Err(cli_error("jq failed"));
        }
    } else {
        let stdout = std::io::stdout();
        let mut stdout = BufWriter::new(stdout.lock());
        serde_json::to_writer_pretty(&mut stdout, &report)?;
        stdout.write_all(b"\n")?;
        stdout.flush()?;
    }
    Ok(())
}

pub(super) struct OrderedJsonMap {
    fields: Vec<(&'static str, Value)>,
}

impl OrderedJsonMap {
    #[cfg(test)]
    pub(super) fn get(&self, key: &str) -> Option<&Value> {
        self.fields
            .iter()
            .find_map(|(field, value)| (*field == key).then_some(value))
    }

    fn strip_costs(&mut self) {
        for (_, value) in &mut self.fields {
            strip_cost_json(value);
        }
    }
}

impl Serialize for OrderedJsonMap {
    fn serialize<S>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut map = serializer.serialize_map(Some(self.fields.len()))?;
        for (key, value) in &self.fields {
            map.serialize_entry(key, value)?;
        }
        map.end()
    }
}

fn row_json(row: &AllRow, include_agents: bool) -> Value {
    let mut value = agent_json(row);
    if let Some(obj) = value.as_object_mut() {
        obj.insert("period".to_string(), json!(row.period));
    }
    if let (Some(obj), Some(agents)) = (value.as_object_mut(), row.metadata_agents.as_ref()) {
        obj.insert(
            "metadata".to_string(),
            row.metadata
                .clone()
                .unwrap_or_else(|| json!({ "agents": agents })),
        );
    } else if let (Some(obj), Some(metadata)) = (value.as_object_mut(), row.metadata.as_ref()) {
        obj.insert("metadata".to_string(), metadata.clone());
    }
    if include_agents
        && let (Some(obj), Some(agent_breakdowns)) =
            (value.as_object_mut(), row.agent_breakdowns.as_ref())
    {
        obj.insert(
            "agents".to_string(),
            Value::Array(agent_breakdowns.iter().map(agent_json).collect()),
        );
    }
    value
}

fn agent_json(row: &AllRow) -> Value {
    json!({
        "agent": row.agent,
        "modelsUsed": row.models_used,
        "inputTokens": row.input_tokens,
        "outputTokens": row.output_tokens,
        "cacheCreationTokens": row.cache_creation_tokens,
        "cacheReadTokens": row.cache_read_tokens,
        "totalTokens": row.total_tokens,
        "totalCost": json_float(row.total_cost),
        "modelBreakdowns": row.model_breakdowns,
    })
}

fn totals_json(rows: &[AllRow]) -> Value {
    let mut totals = json!({
        "inputTokens": rows
            .iter()
            .map(|row| row.input_tokens)
            .fold(0, u64::saturating_add),
        "outputTokens": rows
            .iter()
            .map(|row| row.output_tokens)
            .fold(0, u64::saturating_add),
        "cacheCreationTokens": rows
            .iter()
            .map(|row| row.cache_creation_tokens)
            .fold(0, u64::saturating_add),
        "cacheReadTokens": rows
            .iter()
            .map(|row| row.cache_read_tokens)
            .fold(0, u64::saturating_add),
        "totalTokens": rows
            .iter()
            .map(|row| row.total_tokens)
            .fold(0, u64::saturating_add),
        "totalCost": json_float(rows.iter().map(|row| row.total_cost).sum::<f64>()),
    });
    attach_unpriced_models(
        &mut totals,
        unpriced_models(rows.iter().flat_map(|row| &row.model_breakdowns)),
    );
    totals
}

fn rows_key(kind: AgentReportKind) -> &'static str {
    match kind {
        AgentReportKind::Daily => "daily",
        AgentReportKind::Weekly => "weekly",
        AgentReportKind::Monthly => "monthly",
        AgentReportKind::Session => "session",
    }
}

pub(super) fn print_table(
    rows: &[AllRow],
    kind: AgentReportKind,
    shared: &SharedArgs,
    detected_agents: &[&'static str],
) -> Result<()> {
    print_box_title(&all_report_title(kind, rows, detected_agents), shared);
    if rows.is_empty() {
        eprintln!("No usage data found.");
        return Ok(());
    }
    let terminal_width = crate::terminal_width();
    let is_tty = std::io::stdout().is_terminal();
    let compact = should_use_compact_layout(
        shared,
        is_tty,
        terminal_width,
        crate::USAGE_COMPACT_WIDTH_THRESHOLD,
    );
    let show_models = shared.show_models || shared.breakdown;
    let (headers, aligns) = all_table_columns(kind, compact, show_models, shared.no_cost);
    let mut table = SimpleTable::new(headers, aligns, crate::terminal_style(shared))
        .with_terminal_width(terminal_width)
        .with_date_compaction(true);

    for row in rows {
        table.push(all_table_row(
            row,
            compact,
            false,
            show_models,
            shared.no_cost,
        ));
        if let Some(agent_breakdowns) = row.agent_breakdowns.as_ref() {
            for breakdown in agent_breakdowns {
                table.push_attached(all_table_row(
                    breakdown,
                    compact,
                    true,
                    show_models,
                    shared.no_cost,
                ));
                if shared.breakdown && !breakdown.model_breakdowns.is_empty() {
                    push_model_breakdown_rows(
                        &mut table,
                        &breakdown.model_breakdowns,
                        compact,
                        show_models,
                        shared,
                    );
                }
            }
        } else if shared.breakdown && !row.model_breakdowns.is_empty() {
            push_model_breakdown_rows(
                &mut table,
                &row.model_breakdowns,
                compact,
                show_models,
                shared,
            );
        }
    }
    table.separator();
    let totals = totals_json(rows);
    let total_tokens = rows
        .iter()
        .map(|row| row.total_tokens)
        .fold(0, u64::saturating_add);
    if compact {
        let mut total_row = vec![
            color(shared, "Total", Color::Yellow),
            String::new(),
            String::new(),
            color(
                shared,
                format_number(crate::json_value_u64(totals.get("inputTokens"))),
                Color::Yellow,
            ),
            color(
                shared,
                format_number(crate::json_value_u64(totals.get("outputTokens"))),
                Color::Yellow,
            ),
            color(
                shared,
                format_currency(
                    totals
                        .get("totalCost")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0),
                ),
                Color::Yellow,
            ),
        ];
        if shared.no_cost {
            total_row.pop();
        }
        if !show_models {
            total_row.remove(2);
        }
        table.push(total_row);
    } else {
        let mut total_row = vec![
            color(shared, "Total", Color::Yellow),
            String::new(),
            String::new(),
            color(
                shared,
                format_number(crate::json_value_u64(totals.get("inputTokens"))),
                Color::Yellow,
            ),
            color(
                shared,
                format_number(crate::json_value_u64(totals.get("outputTokens"))),
                Color::Yellow,
            ),
            color(
                shared,
                format_number(crate::json_value_u64(totals.get("cacheCreationTokens"))),
                Color::Yellow,
            ),
            color(
                shared,
                format_number(crate::json_value_u64(totals.get("cacheReadTokens"))),
                Color::Yellow,
            ),
            color(shared, format_number(total_tokens), Color::Yellow),
            color(
                shared,
                format_currency(
                    totals
                        .get("totalCost")
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0),
                ),
                Color::Yellow,
            ),
        ];
        if shared.no_cost {
            total_row.pop();
        }
        if !show_models {
            total_row.remove(2);
        }
        table.push(total_row);
    }
    table.print()?;
    crate::print_missing_pricing_warnings(&all_rows_as_usage_summaries(rows), shared.offline);
    if compact {
        eprintln!("\nRunning in Compact Mode");
        eprintln!("Expand terminal width to see cache metrics and total tokens");
    }
    Ok(())
}

fn all_rows_as_usage_summaries(rows: &[AllRow]) -> Vec<UsageSummary> {
    rows.iter()
        .map(|row| UsageSummary {
            date: None,
            month: None,
            week: None,
            session_id: None,
            project_path: None,
            last_activity: None,
            first_activity: None,
            input_tokens: row.input_tokens,
            output_tokens: row.output_tokens,
            cache_creation_tokens: row.cache_creation_tokens,
            cache_read_tokens: row.cache_read_tokens,
            extra_total_tokens: row.total_tokens.saturating_sub(component_total_tokens(row)),
            total_cost: row.total_cost,
            credits: None,
            message_count: None,
            models_used: row.models_used.clone(),
            model_breakdowns: row.model_breakdowns.clone(),
            project: None,
            versions: None,
        })
        .collect()
}

pub(super) fn all_report_title(
    kind: AgentReportKind,
    rows: &[AllRow],
    detected_agents: &[&'static str],
) -> String {
    format!(
        "Coding (Agent) CLI Usage Report - {}\nDetected: {}",
        match kind {
            AgentReportKind::Daily => "Daily",
            AgentReportKind::Weekly => "Weekly",
            AgentReportKind::Monthly => "Monthly",
            AgentReportKind::Session => "Session",
        },
        detected_agent_labels(rows, detected_agents)
    )
}

fn detected_agent_labels(rows: &[AllRow], detected_agents: &[&'static str]) -> String {
    let mut agents = BTreeSet::new();
    if detected_agents.is_empty() {
        for row in rows {
            if let Some(metadata_agents) = row.metadata_agents.as_ref() {
                agents.extend(metadata_agents.iter().copied());
            } else if row.agent != "all" {
                agents.insert(row.agent);
            }
            if let Some(breakdowns) = row.agent_breakdowns.as_ref() {
                agents.extend(breakdowns.iter().map(|breakdown| breakdown.agent));
            }
        }
    } else {
        agents.extend(detected_agents.iter().copied());
    }
    if agents.is_empty() {
        return "None".to_string();
    }
    agents
        .into_iter()
        .map(agent_label)
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn all_table_row(
    row: &AllRow,
    compact: bool,
    breakdown: bool,
    show_models: bool,
    no_cost: bool,
) -> Vec<String> {
    let period = if breakdown {
        String::new()
    } else {
        row.period.clone()
    };
    let agent = if breakdown {
        format!("- {}", agent_label(row.agent))
    } else if row.agent_breakdowns.is_some() {
        "All".to_string()
    } else {
        agent_label(row.agent).to_string()
    };
    let models = if row.agent_breakdowns.is_some() {
        String::new()
    } else {
        format_models_multiline(&row.models_used)
    };

    if compact {
        let mut values = vec![
            period,
            agent,
            format_number(row.input_tokens),
            format_number(row.output_tokens),
            format_currency(row.total_cost),
        ];
        if show_models {
            values.insert(2, models);
        }
        if no_cost {
            values.pop();
        }
        return values;
    }

    let mut values = vec![
        period,
        agent,
        format_number(row.input_tokens),
        format_number(row.output_tokens),
        format_number(row.cache_creation_tokens),
        format_number(row.cache_read_tokens),
        format_number(row.total_tokens),
        format_currency(row.total_cost),
    ];
    if show_models {
        values.insert(2, models);
    }
    if no_cost {
        values.pop();
    }
    values
}

fn component_total_tokens(row: &AllRow) -> u64 {
    row.input_tokens
        .saturating_add(row.output_tokens)
        .saturating_add(row.cache_creation_tokens)
        .saturating_add(row.cache_read_tokens)
}

fn push_model_breakdown_rows(
    table: &mut SimpleTable,
    breakdowns: &[ModelBreakdown],
    compact: bool,
    show_models: bool,
    shared: &SharedArgs,
) {
    for b in breakdowns {
        let total = b.total_tokens();
        let model = color(
            shared,
            format_breakdown_model_label(&b.model_name),
            Color::Grey,
        );
        if compact {
            let mut row = vec![
                String::new(),
                model,
                color(shared, format_number(b.input_tokens), Color::Grey),
                color(shared, format_number(b.output_tokens), Color::Grey),
                color(shared, format_currency(b.cost), Color::Grey),
            ];
            if show_models {
                row.insert(1, String::new());
            }
            if shared.no_cost {
                row.pop();
            }
            table.push_attached(row);
        } else {
            let mut row = vec![
                String::new(),
                model,
                color(shared, format_number(b.input_tokens), Color::Grey),
                color(shared, format_number(b.output_tokens), Color::Grey),
                color(shared, format_number(b.cache_creation_tokens), Color::Grey),
                color(shared, format_number(b.cache_read_tokens), Color::Grey),
                color(shared, format_number(total), Color::Grey),
                color(shared, format_currency(b.cost), Color::Grey),
            ];
            if show_models {
                row.insert(1, String::new());
            }
            if shared.no_cost {
                row.pop();
            }
            table.push_attached(row);
        }
    }
}

pub(super) fn all_table_columns(
    kind: AgentReportKind,
    compact: bool,
    show_models: bool,
    no_cost: bool,
) -> (Vec<&'static str>, Vec<Align>) {
    let (mut headers, mut aligns) = if compact {
        (
            vec![first_column(kind), "Agent", "Input", "Output", "Cost (USD)"],
            vec![
                Align::Left,
                Align::Left,
                Align::Right,
                Align::Right,
                Align::Right,
            ],
        )
    } else {
        (
            vec![
                first_column(kind),
                "Agent",
                "Input",
                "Output",
                "Cache Create",
                "Cache Read",
                "Total Tokens",
                "Cost (USD)",
            ],
            vec![
                Align::Left,
                Align::Left,
                Align::Right,
                Align::Right,
                Align::Right,
                Align::Right,
                Align::Right,
                Align::Right,
            ],
        )
    };
    if show_models {
        headers.insert(2, "Models");
        aligns.insert(2, Align::Left);
    }
    if no_cost {
        headers.pop();
        aligns.pop();
    }
    (headers, aligns)
}

pub(super) fn sort_rows(rows: &mut [AllRow], order: &SortOrder) {
    rows.sort_by(|a, b| match a.period.cmp(&b.period) {
        std::cmp::Ordering::Equal => a.agent.cmp(b.agent),
        order => order,
    });
    if *order == SortOrder::Desc {
        rows.reverse();
    }
}

fn first_column(kind: AgentReportKind) -> &'static str {
    match kind {
        AgentReportKind::Daily => "Date",
        AgentReportKind::Weekly => "Week",
        AgentReportKind::Monthly => "Month",
        AgentReportKind::Session => "Session",
    }
}

fn agent_label(agent: &str) -> &str {
    match agent {
        "all" => "All",
        "claude" => "Claude",
        "codex" => "Codex",
        "opencode" => "OpenCode",
        "amp" => "Amp",
        "droid" => "Droid",
        "codebuff" => "Codebuff",
        "hermes" => "Hermes",
        "pi" => "pi-agent",
        "goose" => "Goose",
        "openclaw" => "OpenClaw",
        "kilo" => "Kilo",
        "copilot" => "GitHub Copilot CLI",
        "gemini" => "Gemini CLI",
        "antigravity" => "Antigravity",
        "kimi" => "Kimi",
        "qwen" => "Qwen",
        "grok" => "Grok",
        "zcode" => "ZCode",
        _ => agent,
    }
}
