//! The scripts in `package.json`, run by the package manager of the project.

use super::super::{quote, NOT_FOUND};
use super::{Project, Run, Task, TaskRunner};
use serde::Deserialize;
use std::collections::BTreeMap;

pub struct PackageJson;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Package {
    #[serde(default)]
    scripts: BTreeMap<String, String>,
    /// Such as "pnpm@9.1.0".
    package_manager: Option<String>,
}

/// Each with its lock files.
const PACKAGE_MANAGERS: &[(&str, &[&str])] = &[
    ("npm", &["package-lock.json"]),
    ("pnpm", &["pnpm-lock.yaml"]),
    ("yarn", &["yarn.lock"]),
    ("bun", &["bun.lock", "bun.lockb"]),
];

impl TaskRunner for PackageJson {
    fn name(&self) -> &'static str {
        "package.json"
    }

    fn list(&self) -> &'static str {
        r#"
  if [ -f package.json ]; then
    lock=none
    for file in package-lock.json pnpm-lock.yaml yarn.lock bun.lock bun.lockb; do
      if [ -f "$file" ]; then lock=$file; break; fi
    done
    head -c 1000000 package.json | report "$lock"
  fi"#
    }

    fn tasks(&self, project: &Project, word: &str, text: &str) -> Result<Vec<Task>, String> {
        let package: Package =
            serde_json::from_str(text).map_err(|_| "not available: the file cannot be read")?;
        let named = package.package_manager.as_deref().unwrap_or_default();
        let named = named.split('@').next().unwrap_or_default();
        let find = |is_it: &dyn Fn(&str, &[&str]) -> bool| {
            let found = PACKAGE_MANAGERS
                .iter()
                .find(|(name, locks)| is_it(name, locks));
            found.map(|(name, _)| *name)
        };
        let manager = find(&|name, _| name == named)
            .or_else(|| find(&|_, locks| locks.contains(&word)))
            .unwrap_or("npm");
        let scripts = &package.scripts;
        let tasks = scripts.iter().map(|(name, script)| {
            // The package manager may run these too.
            let around = ["pre", "post"].map(|when| {
                let name = format!("{when}{name}");
                scripts
                    .get(&name)
                    .map(|script| format!("[{name}] {script}"))
            });
            let [before, after] = around;
            let command = match (&before, &after) {
                (None, None) => script.clone(),
                _ => {
                    let own = Some(format!("[{name}] {script}"));
                    let all: Vec<_> = [before, own, after].into_iter().flatten().collect();
                    all.join("\n")
                }
            };
            let run = if !project.programs.contains(&manager) {
                Err(format!("not available: {manager} was {NOT_FOUND}"))
            } else if name.starts_with('-') {
                Err("not available: its name has special characters".into())
            } else {
                Ok(Run {
                    program: Some(manager),
                    script: format!("exec \"$program\" run {}", quote(name)),
                })
            };
            Task {
                name: name.clone(),
                tool: manager,
                command,
                run,
            }
        });
        Ok(tasks.collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(lock: &str, text: &str) -> Vec<(String, &'static str, String, bool)> {
        let project = Project {
            folder: "/code/app",
            real_folder: "/code/app",
            is_mac: false,
            programs: &["npm", "pnpm"],
        };
        let tasks = PackageJson.tasks(&project, lock, text).unwrap();
        let row = |t: Task| (t.name, t.tool, t.command, t.run.is_ok());
        tasks.into_iter().map(row).collect()
    }

    #[test]
    fn uses_the_package_manager_of_the_project() {
        let scripts = r#""scripts": {"dev": "vite"}"#;
        for (lock, more, expected, is_found) in [
            ("none", "", "npm", true),
            ("pnpm-lock.yaml", "", "pnpm", true),
            ("bun.lockb", "", "bun", false),
            ("none", r#", "packageManager": "pnpm@9.1.0""#, "pnpm", true),
            ("none", r#", "packageManager": "rm""#, "npm", true),
        ] {
            let found = rows(lock, &format!("{{{scripts}{more}}}"));
            let expected = ("dev".into(), expected, "vite".into(), is_found);
            assert_eq!(found, [expected], "{lock} {more}");
        }
        assert_eq!(rows("none", r#"{"name": "x"}"#), []);
    }

    #[test]
    fn shows_what_runs_before_and_after() {
        let text = r#"{"scripts": {"build": "tsc", "prebuild": "rm -r dist", "postbuild": "ls"}}"#;
        let build = &rows("none", text)[0];
        let expected = "[prebuild] rm -r dist\n[build] tsc\n[postbuild] ls";
        assert_eq!((build.0.as_str(), build.2.as_str()), ("build", expected));
    }
}
