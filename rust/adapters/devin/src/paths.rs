use std::path::PathBuf;

use ccusage_adapter_common::dir_entries;
use ccusage_core::{Diagnostics, cli::environment::Environment};

use crate::{Result, cli::SharedArgs, debug_log};

const XDG_DATA_HOME_ENV: &str = "XDG_DATA_HOME";

fn data_root(environment: &Environment) -> Option<PathBuf> {
    environment
        .var_os(XDG_DATA_HOME_ENV)
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .or_else(|| {
            crate::cli::home::home_dir_in(environment).map(|home| home.join(".local").join("share"))
        })
}

fn collect_db_paths(environment: &Environment, diagnostics: &Diagnostics) -> Vec<PathBuf> {
    let Some(root) = data_root(environment) else {
        return Vec::new();
    };
    let mut identities = std::collections::HashSet::new();
    let mut paths = Vec::new();
    for (channel, _) in dir_entries(&root.join("devin"), diagnostics) {
        let is_cli_channel = channel
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.starts_with("cli"));
        let path = channel.join("sessions.db");
        if is_cli_channel
            && channel.is_dir()
            && path.is_file()
            && identities.insert(crate::cli::home::path_identity(&path))
        {
            paths.push(path);
        }
    }
    paths
}

pub(super) fn db_paths(shared: &SharedArgs, diagnostics: &Diagnostics) -> Result<Vec<PathBuf>> {
    let paths = collect_db_paths(&Environment::current(), diagnostics);
    debug_log(
        shared,
        format!("Discovered {} Devin CLI session databases", paths.len()),
    );
    Ok(paths)
}

pub(crate) fn has_data() -> bool {
    !collect_db_paths(&Environment::current(), &Diagnostics::new("devin")).is_empty()
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use ccusage_test_support::{Environment, fs_fixture};

    use super::*;

    fn isolated_env(xdg_data_home: Option<OsString>, home: Option<OsString>) -> Environment {
        Environment::with_vars([
            (XDG_DATA_HOME_ENV, xdg_data_home),
            ("HOME", home),
            ("USERPROFILE", None),
            ("HOMEDRIVE", None),
            ("HOMEPATH", None),
        ])
    }

    fn collect() -> Vec<PathBuf> {
        collect_db_paths(&Environment::current(), &Diagnostics::new("devin"))
    }

    #[test]
    fn finds_stable_and_next_channel_databases() {
        let fixture = fs_fixture!({
            "xdg/devin/cli/sessions.db": "database",
            "xdg/devin/cli-next/sessions.db": "database",
            "xdg/devin/not-cli/sessions.db": "database",
        });
        isolated_env(
            Some(fixture.path("xdg").into_os_string()),
            Some(fixture.path("home").into_os_string()),
        )
        .run(|| {
            assert_eq!(
                collect(),
                [
                    fixture.path("xdg/devin/cli/sessions.db"),
                    fixture.path("xdg/devin/cli-next/sessions.db"),
                ]
            );
        });
    }

    #[test]
    fn xdg_data_home_replaces_the_home_data_directory() {
        let fixture = fs_fixture!({
            "xdg/devin/cli/sessions.db": "database",
            "home/.local/share/devin/cli/sessions.db": "database",
        });
        isolated_env(
            Some(fixture.path("xdg").into_os_string()),
            Some(fixture.path("home").into_os_string()),
        )
        .run(|| {
            assert_eq!(collect(), [fixture.path("xdg/devin/cli/sessions.db")]);
        });
    }

    #[test]
    fn falls_back_to_the_home_data_directory() {
        let fixture = fs_fixture!({
            "home/.local/share/devin/cli/sessions.db": "database",
        });
        isolated_env(None, Some(fixture.path("home").into_os_string())).run(|| {
            assert_eq!(
                collect(),
                [fixture.path("home/.local/share/devin/cli/sessions.db")]
            );
        });
    }

    #[test]
    fn nothing_found_means_no_data() {
        let fixture = fs_fixture!({});
        isolated_env(
            Some(fixture.path("xdg").into_os_string()),
            Some(fixture.path("home").into_os_string()),
        )
        .run(|| {
            assert!(collect().is_empty());
            assert!(!has_data());
        });
    }
}
