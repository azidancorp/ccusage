//! Personal `ccusage projects`: usage across every agent, grouped by Git checkout.

use std::{
    collections::BTreeMap,
    path::{Component, Path},
    sync::{Arc, Mutex},
};

use ccusage_adapter_common::rows::{SourceRow, summary_rows};
use ccusage_core::{PricingMap, ReportWindow, SessionAccumulator};

use super::{
    loader, report,
    types::{AllAccumulator, ReportRow},
};
use crate::{
    LoadedEntry, Result,
    adapter::codex,
    cli::{ProjectsArgs, SharedArgs, SortOrder},
    print_json_or_jq, wants_json,
};

mod visibility;

pub fn run(args: ProjectsArgs) -> Result<()> {
    let recent = (!args.all && !wants_json(&args.shared))
        .then(|| visibility::recent_window(&args.shared, visibility::today(&args.shared)));
    let (rows, activity) = load_rows(&args.shared, args.by_directory, recent.as_ref())?;
    if wants_json(&args.shared) {
        return print_json_or_jq(
            report::projects_report_json(&rows, args.by_agent),
            args.shared.jq.as_deref(),
            args.shared.no_cost,
        );
    }
    let visible = if args.all {
        rows
    } else {
        visibility::select(rows, &activity, &args.shared, args.by_directory)
    };
    report::print_projects_table(&visible, &args.shared)
}

fn load_rows(
    shared: &SharedArgs,
    by_directory: bool,
    recent: Option<&SharedArgs>,
) -> Result<(Vec<ReportRow>, Vec<ReportRow>)> {
    let loader_shared = SharedArgs {
        json: true,
        ..shared.clone()
    };
    let recent_shared = recent.map(|recent| SharedArgs {
        json: true,
        ..recent.clone()
    });
    let recent_rows = Mutex::new(Vec::<SourceRow>::new());
    let entry_rows = |agent: &'static str, entries: Vec<LoadedEntry>| {
        let loaded = entry_rows(
            agent,
            entries,
            &loader_shared,
            by_directory,
            recent_shared.as_ref(),
        )?;
        recent_rows
            .lock()
            .expect("recent rows lock poisoned")
            .extend(loaded.recent);
        Ok(loaded.all)
    };
    let codex_rows = |pricing: Option<&PricingMap>| {
        let convert = |rows: Vec<SourceRow>| {
            rows.into_iter()
                .map(|mut row| {
                    if row.period != codex::projects::RESTORED_PROJECT_LABEL {
                        row.period = project_key(
                            "codex",
                            (!row.period.is_empty()).then_some(row.period.as_str()),
                            "",
                        );
                    }
                    row
                })
                .collect::<Vec<_>>()
        };
        if let Some(recent) = recent_shared.as_ref() {
            // Codex reloads the recent window so its replay filtering and
            // per-request pricing apply to that window too.
            let activity = convert(codex::projects::load_project_rows(recent, pricing)?);
            recent_rows
                .lock()
                .expect("recent rows lock poisoned")
                .extend(activity);
        }
        Ok(convert(codex::projects::load_project_rows(
            &loader_shared,
            pricing,
        )?))
    };
    let loaded = loader::load_project_rows(&loader_shared, &entry_rows, &codex_rows)?;
    let mut repository_keys = BTreeMap::<String, String>::new();
    let mut rows = aggregate_projects(loaded, by_directory, &mut repository_keys);
    let mut activity = recent_rows.into_inner().expect("recent rows lock poisoned");
    activity.sort_by(|a, b| {
        a.agent
            .cmp(b.agent)
            .then_with(|| a.period.cmp(&b.period))
            .then_with(|| a.total_cost.total_cmp(&b.total_cost))
    });
    let recent = aggregate_projects(activity, by_directory, &mut repository_keys);
    rows.sort_by(|a, b| {
        let cost_order = if shared.order == Some(SortOrder::Asc) {
            a.total_cost.total_cmp(&b.total_cost)
        } else {
            b.total_cost.total_cmp(&a.total_cost)
        };
        cost_order.then_with(|| a.period.cmp(&b.period))
    });
    Ok((rows, recent))
}

fn aggregate_projects(
    rows: impl IntoIterator<Item = SourceRow>,
    by_directory: bool,
    repository_keys: &mut BTreeMap<String, String>,
) -> Vec<ReportRow> {
    let mut groups = BTreeMap::<String, AllAccumulator>::new();
    for row in rows {
        let key = if by_directory {
            row.period.clone()
        } else {
            repository_keys
                .entry(row.period.clone())
                .or_insert_with(|| {
                    repository_root(&row.period).unwrap_or_else(|| row.period.clone())
                })
                .clone()
        };
        groups.entry(key).or_default().add(row);
    }
    groups
        .into_iter()
        .map(|(key, group)| group.into_row(key))
        .collect()
}

fn repository_root(directory: &str) -> Option<String> {
    let directory = Path::new(directory);
    // A deleted path may have been a separate repository. Do not infer its
    // historical owner from whichever parent happens to exist today.
    if !directory.is_absolute() || !directory.is_dir() {
        return None;
    }
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(directory)
        .args(["rev-parse", "--show-toplevel"])
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_COMMON_DIR")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let output = String::from_utf8(output.stdout).ok()?;
    let root = output.trim_end_matches(['\r', '\n']);
    let path = Path::new(root);
    (path.is_absolute() && path.is_dir()).then(|| root.to_string())
}

struct ProjectRows {
    all: Vec<SourceRow>,
    recent: Vec<SourceRow>,
}

fn entry_rows(
    agent: &'static str,
    mut entries: Vec<LoadedEntry>,
    shared: &SharedArgs,
    by_directory: bool,
    recent: Option<&SharedArgs>,
) -> Result<ProjectRows> {
    // Read context before report filters: a session can leave its original cwd
    // before the requested date or directory range starts.
    let contexts = if agent == "claude" && !by_directory {
        claude_project_contexts(&entries)
    } else {
        BTreeMap::new()
    };
    let window = ReportWindow::from_shared(shared);
    entries.retain(|entry| window.contains_entry_date(entry.date));
    if shared.project.is_some() {
        let claude_slug = shared.claude_project_slug();
        entries.retain(|entry| {
            shared.project_matches(entry.cwd.as_deref())
                || (agent == "claude"
                    && entry.cwd.is_none()
                    && claude_slug.as_deref() == Some(entry.project.as_ref()))
        });
    }
    let recent = recent.map(ReportWindow::from_shared);
    let mut groups = BTreeMap::<
        (String, Option<Arc<str>>),
        (SessionAccumulator, Option<SessionAccumulator>),
    >::new();
    for entry in entries {
        let source_project = if agent == "claude" {
            &entry.project
        } else {
            &entry.project_path
        };
        let key = project_key(agent, entry.cwd.as_deref(), source_project);
        let context = contexts.get(&entry.project).cloned().flatten();
        let (all, activity) = groups.entry((key, context)).or_default();
        all.add_entry(&entry);
        if recent
            .as_ref()
            .is_some_and(|recent| recent.contains_entry_date(entry.date))
        {
            activity
                .get_or_insert_with(SessionAccumulator::default)
                .add_entry(&entry);
        }
    }
    let mut summaries = Vec::new();
    let mut activity = Vec::new();
    for ((key, context), (all, recent)) in groups {
        let key = context
            .as_deref()
            .and_then(|context| historical_repository_root(&key, context))
            .unwrap_or(key);
        let mut summary = all.into_summary()?;
        summary.session_id = Some(key.clone());
        summaries.push(summary);
        if let Some(recent) = recent {
            let mut summary = recent.into_summary()?;
            summary.session_id = Some(key);
            activity.push(summary);
        }
    }
    Ok(ProjectRows {
        all: summary_rows(agent, summaries, false),
        recent: summary_rows(agent, activity, false),
    })
}

fn claude_project_contexts(entries: &[LoadedEntry]) -> BTreeMap<Arc<str>, Option<Arc<str>>> {
    let mut contexts = BTreeMap::new();
    let mut slugs = BTreeMap::new();
    for entry in entries {
        let Some(cwd) = entry.cwd.as_ref() else {
            continue;
        };
        let slug = slugs.entry(Arc::clone(cwd)).or_insert_with(|| {
            SharedArgs {
                project: Some(cwd.to_string()),
                ..SharedArgs::default()
            }
            .claude_project_slug()
            .expect("project is always set")
        });
        if slug.as_str() != entry.project.as_ref() {
            continue;
        }
        contexts
            .entry(Arc::clone(&entry.project))
            .and_modify(|context: &mut Option<Arc<str>>| {
                if context.as_ref() != Some(cwd) {
                    *context = None;
                }
            })
            .or_insert_with(|| Some(Arc::clone(cwd)));
    }
    contexts
}

fn historical_repository_root(directory: &str, context: &str) -> Option<String> {
    let directory = Path::new(directory);
    let context = Path::new(context);
    // A source folder alone is ambiguous (slashes and hyphens share an encoding).
    // Require its observed cwd, a strict descendant, and current Git agreement.
    if !directory.is_absolute()
        || !context.is_absolute()
        || directory == context
        || !directory.starts_with(context)
        || directory
            .components()
            .any(|part| part == Component::ParentDir)
        || context
            .components()
            .any(|part| part == Component::ParentDir)
        || directory.try_exists().ok()?
    {
        return None;
    }
    let root = repository_root(context.to_str()?)?;
    let ancestor = directory.ancestors().skip(1).find(|path| path.exists())?;
    if !ancestor
        .canonicalize()
        .ok()?
        .starts_with(context.canonicalize().ok()?)
        || repository_root(ancestor.to_str()?)? != root
    {
        return None;
    }
    Some(root)
}

pub(super) fn is_absolute_project(path: &str) -> bool {
    Path::new(path).is_absolute()
        || (path.as_bytes().get(1) == Some(&b':')
            && path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            && matches!(path.as_bytes().get(2), Some(b'/' | b'\\')))
        || path.starts_with("\\\\")
}

fn project_key(agent: &str, cwd: Option<&str>, source_project: &str) -> String {
    let cwd = cwd.filter(|path| !path.trim().is_empty());
    if let Some(path) = cwd.filter(|path| is_absolute_project(path)) {
        let normalized = path.trim_end_matches(['/', '\\']);
        return if normalized.len() == 2 && normalized.ends_with(':') {
            format!("{normalized}/")
        } else if normalized.is_empty() {
            path.to_string()
        } else {
            normalized.to_string()
        };
    }
    let label = cwd.unwrap_or(source_project).trim();
    if label.is_empty() {
        "Unknown project".to_string()
    } else {
        format!("[{agent}] {label}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ccusage_core::{TimestampMs, TokenUsageRaw, cli::IsoDate};
    use serde_json::json;

    #[test]
    fn project_identity_retains_historical_paths_and_source_labels() {
        assert_eq!(
            project_key("claude", Some("/deleted/work/app/"), "ignored"),
            "/deleted/work/app"
        );
        assert_ne!(
            project_key("claude", Some("/work/a/app"), ""),
            project_key("claude", Some("/work/b/app"), "")
        );
        assert_eq!(project_key("codex", None, ""), "Unknown project");
        assert_eq!(
            project_key("claude", None, "opaque-slug"),
            "[claude] opaque-slug"
        );
        assert_eq!(project_key("claude", None, "default"), "[claude] default");
        assert_ne!(
            project_key("claude", None, "slug"),
            project_key("pi", None, "slug")
        );
        assert_eq!(project_key("codex", Some("/"), ""), "/");
        assert_eq!(project_key("codex", Some("C:\\"), ""), "C:/");
        assert!(is_absolute_project(&project_key("codex", Some("C:\\"), "")));
    }

    #[test]
    fn project_aggregation_retains_cache_extra_tokens_and_cost_only_usage() {
        let entry = LoadedEntry {
            usage: TokenUsageRaw {
                input_tokens: 3,
                output_tokens: 4,
                cache_creation_input_tokens: 6,
                cache_read_input_tokens: 5,
                ..TokenUsageRaw::default()
            },
            message_id: None,
            version: None,
            recorded_cost: None,
            timestamp: TimestampMs::UNIX_EPOCH,
            date: IsoDate::parse("2026-01-01").unwrap(),
            project: Arc::from("slug"),
            session_id: Arc::from("a"),
            project_path: Arc::from("slug"),
            cwd: Some(Arc::from("/work/a")),
            cost: 2.0,
            extra_total_tokens: 7,
            credits: None,
            message_count: None,
            model: Some("missing-model".into()),
            usage_limit_reset_time: None,
            missing_pricing_model: Some("missing-model".into()),
            estimated_pricing: false,
            stored_cost: None,
        };
        let mut cost_only = entry.clone();
        cost_only.cwd = None;
        cost_only.project_path = Arc::from("");
        cost_only.usage = TokenUsageRaw::default();
        cost_only.extra_total_tokens = 0;
        cost_only.cost = 3.0;
        let rows = entry_rows(
            "test",
            vec![entry, cost_only],
            &SharedArgs::with_defaults(),
            false,
            None,
        )
        .unwrap()
        .all;
        let rows = aggregate_projects(rows, true, &mut BTreeMap::new());
        let output = report::projects_report_json(&rows, false);
        assert_eq!(output["totals"]["totalTokens"], 25);
        assert_eq!(output["totals"]["totalCost"], 5.0);
        assert_eq!(output["projects"].as_array().unwrap().len(), 2);
        assert_eq!(output["totals"]["unpricedModels"], json!(["missing-model"]));
    }
}
