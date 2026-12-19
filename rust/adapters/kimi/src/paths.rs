use std::{
    collections::HashMap,
    path::{Component, Path, PathBuf},
    sync::{Arc, OnceLock},
};

use ccusage_adapter_common::roots::{self, RootsEnv};

use ccusage_adapter_common::collect_files_with_extension;
use ccusage_core::Diagnostics;

use crate::Result;
use serde::Deserialize;
use std::fs;
pub(super) const KIMI_AGENTS_DIR_NAME: &str = "agents";
pub(super) const KIMI_SUBAGENTS_DIR_NAME: &str = "subagents";
pub(super) const KIMI_WORKSPACES_FILE_NAME: &str = "workspaces.json";
pub(super) const KIMI_CLI_METADATA_FILE_NAME: &str = "kimi.json";
pub(super) const MAIN_STREAM_ID: &str = "main";

#[derive(Debug, Clone)]
pub(super) struct KimiWireContext {
    pub(super) session_id: String,
    pub(super) stream_id: String,
}

pub(super) const KIMI_DATA_DIR_ENV: &str = "KIMI_DATA_DIR";
const KIMI_SESSIONS_DIR_NAME: &str = "sessions";
const KIMI_WIRE_FILE_NAME: &str = "wire.jsonl";

fn paths() -> Result<Vec<PathBuf>> {
    Ok(roots::resolve(RootsEnv::List(KIMI_DATA_DIR_ENV), || {
        crate::cli::home::home_dir()
            .into_iter()
            .flat_map(|home| [".kimi", ".kimi-code"].map(|path| home.join(path)))
            .collect()
    }))
}

pub(super) fn discover_wire_files(diagnostics: &Diagnostics) -> Result<Vec<WireFile>> {
    let mut files = Vec::new();
    for kimi_path in paths()? {
        let sessions_path = kimi_path.join(KIMI_SESSIONS_DIR_NAME);
        let mut candidates = Vec::new();
        collect_files_with_extension(&sessions_path, "jsonl", &mut candidates, diagnostics);
        files.extend(
            candidates
                .into_iter()
                .filter(|file| is_kimi_wire_file(&sessions_path, file)),
        );
    }
    files.sort();
    files.dedup();
    Ok(WireFile::from_paths(files))
}

fn is_kimi_wire_file(sessions_path: &Path, file_path: &Path) -> bool {
    if file_path.file_name().and_then(|name| name.to_str()) != Some(KIMI_WIRE_FILE_NAME) {
        return false;
    }
    let Ok(relative) = file_path.strip_prefix(sessions_path) else {
        return false;
    };
    relative_wire_context(relative).is_some()
}

pub(super) fn wire_context_from_path(file_path: &Path) -> Option<KimiWireContext> {
    file_path
        .ancestors()
        .filter(|path| {
            path.file_name().and_then(|name| name.to_str()) == Some(KIMI_SESSIONS_DIR_NAME)
        })
        .filter_map(|sessions_path| {
            let relative = file_path.strip_prefix(sessions_path).ok()?;
            relative_wire_context(relative)
        })
        .last()
}

pub(super) fn root_from_wire_path(file_path: &Path) -> Option<PathBuf> {
    file_path
        .ancestors()
        .filter(|path| {
            path.file_name().and_then(|name| name.to_str()) == Some(KIMI_SESSIONS_DIR_NAME)
        })
        .filter_map(|sessions_path| {
            let relative = file_path.strip_prefix(sessions_path).ok()?;
            relative_wire_context(relative)?;
            sessions_path.parent().map(Path::to_path_buf)
        })
        .last()
}

/// Kimi Code `workspaces.json`, mapping each `sessions/<workspace>` directory
/// name to the working directory it was opened in.
#[derive(Debug, Deserialize)]
struct KimiWorkspaces {
    #[serde(default)]
    workspaces: HashMap<String, KimiWorkspace>,
}

#[derive(Debug, Deserialize)]
struct KimiWorkspace {
    root: Option<String>,
}

/// Kimi CLI `kimi.json`, listing work dirs whose sessions live under
/// `sessions/<md5 of the path>`.
#[derive(Debug, Deserialize)]
struct KimiCliMetadata {
    #[serde(default)]
    work_dirs: Vec<KimiWorkDir>,
}

#[derive(Debug, Deserialize)]
struct KimiWorkDir {
    path: Option<String>,
}

/// Reads the workspace-directory-name to working-directory map for one Kimi
/// data root, from Kimi Code's `workspaces.json` and Kimi CLI's `kimi.json`.
pub(super) fn workspace_roots(root: &Path) -> HashMap<String, Arc<str>> {
    let mut roots = HashMap::new();
    if let Ok(content) = fs::read(root.join(KIMI_WORKSPACES_FILE_NAME))
        && let Ok(workspaces) = serde_json::from_slice::<KimiWorkspaces>(&content)
    {
        roots.extend(
            workspaces
                .workspaces
                .into_iter()
                .filter_map(|(name, workspace)| {
                    let root = workspace.root.filter(|root| !root.is_empty())?;
                    Some((name, Arc::from(root)))
                }),
        );
    }
    if let Ok(content) = fs::read(root.join(KIMI_CLI_METADATA_FILE_NAME))
        && let Ok(metadata) = serde_json::from_slice::<KimiCliMetadata>(&content)
    {
        roots.extend(metadata.work_dirs.into_iter().filter_map(|work_dir| {
            let path = work_dir.path.filter(|path| !path.is_empty())?;
            Some((format!("{:x}", md5::compute(&path)), Arc::from(path)))
        }));
    }
    roots
}

fn relative_wire_context(path: &Path) -> Option<KimiWireContext> {
    let parts = path_normal_components(path);
    wire_context_from_parts(&parts)
}

fn path_normal_components(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|component| match component {
            Component::Normal(part) => part.to_str().map(ToString::to_string),
            Component::Prefix(_)
            | Component::RootDir
            | Component::CurDir
            | Component::ParentDir => None,
        })
        .collect()
}

fn wire_context_from_parts(parts: &[String]) -> Option<KimiWireContext> {
    if parts.len() < 3 || parts.last().map(String::as_str) != Some(KIMI_WIRE_FILE_NAME) {
        return None;
    }
    let session_id = parts.get(1)?.trim();
    if session_id.is_empty() {
        return None;
    }
    let nested_parts = &parts[2..parts.len() - 1];
    let stream_id = nested_stream_id(nested_parts)?;
    Some(KimiWireContext {
        session_id: session_id.to_string(),
        stream_id,
    })
}

fn nested_stream_id(parts: &[String]) -> Option<String> {
    if parts.is_empty() {
        return Some(MAIN_STREAM_ID.to_string());
    }
    if let [directory, agent_id] = parts
        && directory == KIMI_AGENTS_DIR_NAME
    {
        let agent_id = agent_id.trim();
        if agent_id.is_empty() {
            return None;
        }
        return Some(format!("agent:{agent_id}"));
    }
    if parts.len() % 2 != 0 {
        return None;
    }
    let mut stream_id = MAIN_STREAM_ID.to_string();
    for [directory, subagent_id] in parts.as_chunks::<2>().0 {
        if directory != KIMI_SUBAGENTS_DIR_NAME {
            return None;
        }
        let subagent_id = subagent_id.trim();
        if subagent_id.is_empty() {
            return None;
        }
        stream_id = combine_stream_id(&stream_id, &format!("subagent:{subagent_id}"));
    }
    Some(stream_id)
}

pub(super) fn combine_stream_id(parent_stream_id: &str, child_stream_id: &str) -> String {
    if child_stream_id == MAIN_STREAM_ID {
        return parent_stream_id.to_string();
    }
    if parent_stream_id == MAIN_STREAM_ID {
        return child_stream_id.to_string();
    }
    format!("{parent_stream_id}/{child_stream_id}")
}

#[derive(Debug)]
pub(super) struct WireConfig {
    pub(super) root: Option<PathBuf>,
    pub(super) model: OnceLock<String>,
    workspaces: OnceLock<HashMap<String, Arc<str>>>,
}

#[derive(Debug)]
pub(super) struct WireFile {
    path: PathBuf,
    pub(super) session_id: String,
    pub(super) stream_id: String,
    pub(super) cwd: Option<Arc<str>>,
    pub(super) config: Arc<WireConfig>,
}

impl AsRef<Path> for WireFile {
    fn as_ref(&self) -> &Path {
        &self.path
    }
}

impl WireFile {
    pub(super) fn from_paths(paths: Vec<PathBuf>) -> Vec<Self> {
        let mut configs = HashMap::new();
        paths
            .into_iter()
            .filter_map(|path| {
                if path
                    .file_name()
                    .is_none_or(|name| name != KIMI_WIRE_FILE_NAME)
                {
                    return None;
                }
                let context = wire_context_from_path(&path).unwrap_or_else(|| KimiWireContext {
                    session_id: path
                        .parent()
                        .and_then(Path::file_name)
                        .and_then(|name| name.to_str())
                        .unwrap_or("unknown")
                        .to_owned(),
                    stream_id: MAIN_STREAM_ID.into(),
                });
                let root = root_from_wire_path(&path);
                let config = Arc::clone(configs.entry(root.clone()).or_insert_with(|| {
                    Arc::new(WireConfig {
                        root,
                        model: OnceLock::new(),
                        workspaces: OnceLock::new(),
                    })
                }));
                let cwd = config.root.as_ref().and_then(|root| {
                    let relative = path.strip_prefix(root.join(KIMI_SESSIONS_DIR_NAME)).ok()?;
                    let workspace = relative.components().next()?.as_os_str().to_str()?;
                    config
                        .workspaces
                        .get_or_init(|| workspace_roots(root))
                        .get(workspace)
                        .cloned()
                });
                Some(Self {
                    path,
                    session_id: context.session_id,
                    stream_id: context.stream_id,
                    cwd,
                    config,
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configured_roots_ignore_unrelated_sessions_ancestors() {
        let fixture = fs_fixture!({
            "backup/sessions/kimi/sessions/wire.jsonl": "{}\n",
            "backup/sessions/kimi/sessions/group/session/wire.jsonl": "{}\n",
        });
        Environment::with_var(KIMI_DATA_DIR_ENV, fixture.path("backup/sessions/kimi")).run(|| {
            let files = discover_wire_files(&Diagnostics::new("kimi")).unwrap();
            assert_eq!(
                files
                    .iter()
                    .map(|file| file.path.clone())
                    .collect::<Vec<_>>(),
                vec![fixture.path("backup/sessions/kimi/sessions/group/session/wire.jsonl")]
            );
        })
    }
    use ccusage_test_support::{Environment, fs_fixture};

    #[test]
    fn discovers_wire_jsonl_files_under_sessions_group_session() {
        let fixture = fs_fixture!({
            "sessions/group/session/wire.jsonl": "{}\n",
            "sessions/group/session/other.jsonl": "{}\n",
            "sessions/nested/path/session/wire.jsonl": "{}\n",
        });
        Environment::with_var(KIMI_DATA_DIR_ENV, fixture.root()).run(|| {
            let files = discover_wire_files(&Diagnostics::new("kimi"))
                .unwrap()
                .into_iter()
                .map(|file| file.path)
                .collect::<Vec<_>>();

            assert_eq!(
                files,
                vec![fixture.path("sessions/group/session/wire.jsonl")]
            );
        })
    }

    #[test]
    fn discovers_both_old_and_new_layouts_and_skips_non_wire_files() {
        let fixture = fs_fixture!({
            "sessions/ws/session-c/agents/agent-1/wire.jsonl": "{}\n",
            "sessions/ws/session-c/agents/agent-1/other.jsonl": "{}\n",
            "sessions/group/session-d/wire.jsonl": "{}\n",
        });
        Environment::with_var(KIMI_DATA_DIR_ENV, fixture.root()).run(|| {
            let files = discover_wire_files(&Diagnostics::new("kimi"))
                .unwrap()
                .into_iter()
                .map(|file| file.path)
                .collect::<Vec<_>>();

            assert_eq!(
                files,
                vec![
                    fixture.path("sessions/group/session-d/wire.jsonl"),
                    fixture.path("sessions/ws/session-c/agents/agent-1/wire.jsonl"),
                ]
            );
        })
    }
}
