//! The project folders of a host: only their tasks may run. The user adds each one, or a glob, in
//! Settings. Pilotlight only suggests folders that it already sees in dev containers and coding agent
//! sessions, and never searches the disk.

use super::{coding_agents, containers, quote, read_list, READ_LIMIT};
use crate::settings::HostSettings;
use crate::ssh::{run_script, Script};
use crate::ssh_route::SshRoute;
use crate::CoreError;
use std::collections::BTreeSet;

/// The error is for the user.
pub(crate) fn check(folder: &str) -> Result<(), String> {
    let wrong = |why: &str| Err(format!("the project folder {folder:?} {why}"));
    let Some(path) = folder
        .strip_prefix("~/")
        .or_else(|| folder.strip_prefix('/'))
    else {
        return wrong("must start with / or ~/.");
    };
    if path.contains(char::is_control) {
        return wrong("contains characters that cannot be shown.");
    }
    let path = path.strip_suffix('/').unwrap_or(path);
    for name in path.split('/') {
        match name {
            "" => return wrong("has an empty name in it."),
            "." | ".." => return wrong("must not contain . or .. as a name."),
            _ if name.contains("**") => return wrong("must not contain **."),
            _ => {}
        }
    }
    Ok(())
}

/// One word for `sh`, in which only `*` and the home folder keep their meaning.
pub(super) fn glob(folder: &str) -> String {
    let (home, path) = match folder.strip_prefix('~') {
        Some(path) => ("\"$HOME\"", path),
        None => ("", folder),
    };
    let parts: Vec<_> = path.trim_end_matches('/').split('*').map(quote).collect();
    format!("{home}{}", parts.join("*"))
}

/// Shorter, for the user.
pub(super) fn short(folder: &str, home: &str) -> String {
    match folder.strip_prefix(home) {
        Some(rest) if rest.starts_with('/') && !home.is_empty() => format!("~{rest}"),
        _ => folder.into(),
    }
}

/// What `short` made shorter.
pub(super) fn long(folder: &str, home: &str) -> String {
    match folder.strip_prefix('~') {
        Some(rest) => format!("{home}{rest}"),
        None => folder.into(),
    }
}

/// `folder` as from `short`.
fn is_covered(folder: &str, by: &str, home: &str) -> bool {
    let by = short(by.trim_end_matches('/'), home);
    let (folder, by): (Vec<_>, Vec<_>) = (folder.split('/').collect(), by.split('/').collect());
    folder.len() == by.len() && folder.iter().zip(&by).all(|(f, b)| matches(f, b))
}

/// `pattern`: `*` is any text. As in `sh`, it does not match a leading dot.
fn matches(name: &str, pattern: &str) -> bool {
    let Some((start, rest)) = pattern.split_once('*') else {
        return name == pattern;
    };
    let Some(mut name) = name.strip_prefix(start) else {
        return false;
    };
    if start.is_empty() && name.starts_with('.') {
        return false;
    }
    let parts: Vec<_> = rest.split('*').collect();
    let (end, middle) = parts.split_last().unwrap();
    for part in middle {
        let Some(at) = name.find(part) else {
            return false;
        };
        name = &name[at + part.len()..];
    }
    name.ends_with(end)
}

/// Folders that the user may want to add, as they can stand in the settings. Takes some seconds. Only
/// for when the user asks. Whether they have tasks is not known yet.
#[uniffi::export]
pub fn suggest_project_folders(
    ssh_folder: String,
    host: HostSettings,
    route: SshRoute,
) -> Result<Vec<String>, CoreError> {
    let sessions = read_list(&coding_agents::CodingAgents, &ssh_folder, &host, route)?;
    let script = format!(
        "printf 'home\\t%s\\n' \"$HOME\"\n{}",
        containers::dev_containers_script()
    );
    let containers = match run_script(&ssh_folder, &host, route, &script, READ_LIMIT) {
        Script::Finished { output, .. } => output,
        Script::NotStarted(e) | Script::Lost(e) => return Err(e.into()),
    };
    let home = containers.lines().find_map(|l| l.strip_prefix("home\t"));
    let mut found = coding_agents::folders(&sessions);
    let dev_containers = containers::dev_containers(&containers);
    found.extend(dev_containers.into_iter().map(|c| c.local_folder));
    Ok(suggestions(
        found,
        home.unwrap_or_default(),
        &host.project_folders,
    ))
}

fn suggestions(found: Vec<String>, home: &str, approved: &[String]) -> Vec<String> {
    let found: BTreeSet<_> = found
        .iter()
        .map(|f| short(f.trim_end_matches('/'), home))
        .filter(|f| f != home && !f.contains('*') && check(f).is_ok())
        .filter(|f| !approved.iter().any(|a| is_covered(f, a, home)))
        .collect();
    found.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_folders_and_one_level_globs_only() {
        for folder in ["~/code/app", "~/code/*", "/srv/my app/", "~/code/app-*/web"] {
            assert_eq!(check(folder), Ok(()), "{folder}");
        }
        for folder in [
            "",
            "code",
            "~",
            "~/",
            "/",
            "~me/code",
            "~/code/**",
            "~/a//b",
            "~/code/../x",
            "~/./x",
            "~/a\nb",
            "$HOME/x",
        ] {
            assert!(check(folder).is_err(), "{folder:?}");
        }
    }

    #[test]
    fn suggests_only_new_folders() {
        let found = [
            "/home/me/code/app",
            "/home/me/code/app/web",
            "/home/me/work/api/",
            "/home/me/work/api",
            "/home/me/.config/x",
            "/home/me",
            "/",
            "",
            "/srv/a*b",
            "/home/meme/x",
        ];
        let found = found.map(String::from).to_vec();
        let approved = ["~/code/*".into(), "/home/me/*/x".into()];
        let expected = [
            "/home/meme/x",
            "~/.config/x",
            "~/code/app/web",
            "~/work/api",
        ];
        assert_eq!(suggestions(found, "/home/me", &approved), expected);
    }

    #[test]
    fn a_star_is_any_part_of_one_name() {
        for (name, pattern, expected) in [
            ("app-web", "app-*", true),
            ("app-web-1", "*-w*-1", true),
            ("app", "app-*", false),
            (".git", "*", false),
            ("a", "a*a", false),
            ("aa", "a*a", true),
        ] {
            assert_eq!(matches(name, pattern), expected, "{name} {pattern}");
        }
    }
}
