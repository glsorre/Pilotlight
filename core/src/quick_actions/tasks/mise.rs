//! The tasks of mise, read with `mise tasks ls`. Pilotlight never trusts a project for the user: `mise
//! run` would do that by itself, so only the tasks of a project that is already trusted can run. Reading
//! the list must run nothing, but the files of a project can contain commands that mise runs while it
//! reads them. So the list needs the safe mode of mise, which 2026.7.12 added.

use super::super::quote;
use super::{Project, Run, Task, TaskRunner};
use serde::Deserialize;
use serde_json::Value;

pub struct Mise;

/// Only what is needed. Serde drops the rest.
#[derive(Deserialize)]
#[serde(default)]
#[derive(Default)]
struct Listed {
    name: String,
    aliases: Vec<String>,
    /// The file that defines it.
    source: String,
    /// Each a name with arguments, as one text or as a list.
    depends: Vec<Value>,
    depends_post: Vec<Value>,
    /// Commands, and other tasks as `{"task": …}` or `{"tasks": […]}`.
    run: Vec<Value>,
    /// The program, if the task is a file.
    file: Option<String>,
    /// Its arguments, in the language of `usage`.
    usage: String,
    /// Where and how it runs.
    dir: Option<String>,
    shell: Option<String>,
    env: Value,
    tools: Value,
    hide: bool,
    global: bool,
    interactive: bool,
    raw: bool,
}

impl TaskRunner for Mise {
    fn name(&self) -> &'static str {
        "mise"
    }

    /// In CI, or with `yes`, mise trusts a project without a question. `trust --show` only reads. A version
    /// without the safe mode is asked outside the project, so that it reads nothing there. The checksums
    /// are for the tasks that are files.
    fn list(&self) -> &'static str {
        r#"
  if program=$(find_program mise); then
    unset CI
    export MISE_YES=0 MISE_SAFE=1
    if [ "$(cd / && "$program" settings get safe 2>/dev/null)" != true ]; then
      if [ -f mise.toml ] || [ -f .mise.toml ] || [ -d mise-tasks ] || [ -d .mise ]; then
        echo | report old
      fi
    elif text=$("$program" tasks ls --json --hidden --no-global 2>/dev/null); then
      trust=trusted
      case $("$program" trust --show 2>/dev/null || echo ': untrusted') in
        *': untrusted'*) trust=untrusted ;;
      esac
      {
        find -L mise-tasks .mise-tasks mise/tasks .mise/tasks .config/mise/tasks \
          -type f -exec cksum {} + 2>/dev/null
        printf '%s\n' "$text"
      } | report "$trust"
    else
      "$program" tasks ls --json --hidden --no-global 2>&1 >/dev/null | report failed
    fi
  fi"#
    }

    fn tasks(&self, project: &Project, word: &str, text: &str) -> Result<Vec<Task>, String> {
        let inside = format!("{}/", project.real_folder.trim_end_matches('/'));
        match word {
            "old" => return Err("not available: this needs mise 2026.7.12 or newer".into()),
            // mise also looks above the project, and that is not about this project.
            "failed" if !text.contains(&inside) => return Ok(vec![]),
            "failed" => return Err("not available: mise cannot read its file".into()),
            _ => {}
        }
        let lines = text.split_inclusive('\n');
        let start: usize = lines
            .take_while(|l| !l.starts_with('['))
            .map(str::len)
            .sum();
        let (checksums, list) = text.split_at(start);
        let project = Files {
            inside: &inside,
            checksums,
        };
        let all: Vec<Listed> = serde_json::from_str(list)
            .map_err(|_| "not available: this version of mise did not list its tasks")?;
        let own = all
            .iter()
            .filter(|t| t.source.starts_with(&inside) && !t.hide && !t.global);
        let tasks = own.map(|task| {
            let (command, missing) = describe(task, &all, &project);
            let run = match missing {
                _ if word != "trusted" => Err(NOT_TRUSTED.into()),
                _ if task.interactive || task.raw || needs_arguments(&task.usage) => {
                    Err("not available: it needs input".into())
                }
                // As a pattern, the name could stand for several tasks.
                _ if task.name.starts_with('-') || task.name.contains(['*', '?', '[', '{']) => {
                    Err("not available: its name has special characters".into())
                }
                Some(name) => Err(format!(
                    "not available: it also runs {name}, which is not in this project"
                )),
                None => Ok(Run {
                    program: Some("mise"),
                    script: format!(
                        "unset CI MISE_SAFE\nexport MISE_YES=0\nexec \"$program\" run {}",
                        quote(&task.name)
                    ),
                }),
            };
            Task {
                name: task.name.clone(),
                tool: "mise",
                command,
                run,
            }
        });
        Ok(tasks.collect())
    }
}

const NOT_TRUSTED: &str = "not available: mise does not trust this project, or a folder above it. Look at their mise files, then run `mise trust --all` in the project";

/// The files of the project.
struct Files<'a> {
    /// The project folder, with a slash at the end.
    inside: &'a str,
    /// As from `cksum`.
    checksums: &'a str,
}

impl Files<'_> {
    /// For the user: the file, and a number that changes with what it contains.
    fn describe(&self, file: &str) -> Option<String> {
        let path = file.strip_prefix(self.inside)?;
        let mut lines = self.checksums.lines().map(|l| l.splitn(3, ' '));
        let sum = lines.find_map(|mut l| match (l.next(), l.next(), l.next()) {
            (Some(sum), Some(_), Some(name)) if name == path => Some(sum),
            _ => None,
        })?;
        Some(format!("{path} (checksum {sum})"))
    }
}

/// `arg "<name>"` must be given, `arg "[name]"` need not.
fn needs_arguments(usage: &str) -> bool {
    usage.lines().map(str::trim).any(|line| {
        let is_needed = line.starts_with("arg") && line.contains('<')
            || line.starts_with("flag") && line.contains("required=");
        is_needed && !line.contains("default=")
    })
}

/// All that runs with this task, in its order, so that the user also sees a change in another task.
/// Also the first name that is not in this project: nothing outside an approved project may run.
fn describe(task: &Listed, all: &[Listed], files: &Files) -> (String, Option<String>) {
    let (mut lines, mut missing) = (Vec::new(), None);
    collect(task, all, files, &mut vec![], &mut lines, &mut missing);
    let is_alone = lines.iter().all(|(name, _)| *name == task.name);
    let lines = lines.into_iter().map(|(name, command)| match is_alone {
        true => command,
        false => format!("[{name}] {command}"),
    });
    (lines.collect::<Vec<_>>().join("\n"), missing)
}

fn collect<'a>(
    task: &'a Listed,
    all: &'a [Listed],
    files: &Files,
    seen: &mut Vec<&'a str>,
    lines: &mut Vec<(&'a str, String)>,
    missing: &mut Option<String>,
) {
    if seen.contains(&task.name.as_str()) {
        return;
    }
    seen.push(&task.name);
    let file = task.file.as_deref().map(|file| {
        files.describe(file).unwrap_or_else(|| {
            missing.get_or_insert_with(|| file.into());
            file.into()
        })
    });
    let mut others = |entries: &[Value], lines: &mut Vec<_>| {
        for call in entries.iter().flat_map(calls) {
            let name = call.split_whitespace().next().unwrap_or_default();
            let found: Vec<_> = all.iter().filter(|t| is_called(t, name)).collect();
            let is_own = |t: &&Listed| t.source.starts_with(files.inside) && !t.global;
            if found.is_empty() || !found.iter().all(is_own) {
                missing.get_or_insert_with(|| name.into());
            }
            // With arguments it can do something else.
            if call != name {
                lines.push((task.name.as_str(), format!("runs: {call}")));
            }
            for other in found {
                collect(other, all, files, seen, lines, missing);
            }
        }
    };
    others(&task.depends, lines);
    let project = files.inside.trim_end_matches('/');
    let dir = task.dir.as_deref().filter(|dir| *dir != project);
    let is_set = |value: &&Value| match value {
        Value::Array(all) => !all.is_empty(),
        Value::Object(all) => !all.is_empty(),
        other => !other.is_null(),
    };
    let settings = [
        dir.map(|dir| format!("folder: {dir}")),
        task.shell.as_ref().map(|shell| format!("shell: {shell}")),
        Some(&task.env)
            .filter(is_set)
            .map(|env| format!("environment: {env}")),
        Some(&task.tools)
            .filter(is_set)
            .map(|tools| format!("tools: {tools}")),
    ];
    let settings = settings.into_iter().flatten();
    lines.extend(settings.map(|line| (task.name.as_str(), line)));
    lines.extend(file.map(|file| (task.name.as_str(), file)));
    for entry in &task.run {
        match entry.as_str() {
            Some(command) => lines.push((&task.name, command.trim_end().into())),
            None => others(std::slice::from_ref(entry), lines),
        }
    }
    others(&task.depends_post, lines);
}

/// The tasks of one entry, each with its arguments.
fn calls(entry: &Value) -> Vec<String> {
    match entry {
        Value::String(call) => vec![call.trim().into()],
        Value::Array(words) => {
            let words: Vec<_> = words.iter().filter_map(Value::as_str).collect();
            vec![words.join(" ")]
        }
        Value::Object(entry) => {
            let many = entry.get("tasks").and_then(Value::as_array);
            let one = entry.get("task").into_iter();
            one.chain(many.into_iter().flatten())
                .flat_map(calls)
                .collect()
        }
        // Not known, so it is not found either.
        other => vec![other.to_string()],
    }
}

/// `name` can be a pattern.
fn is_called(task: &Listed, name: &str) -> bool {
    let names = || task.aliases.iter().chain([&task.name]);
    match name.split_once('*') {
        None => names().any(|n| n == name),
        // Shows too much rather than too little: what follows the first star is not compared.
        Some((start, _)) => names().any(|n| n.starts_with(start)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PROJECT: Project = Project {
        folder: "/link/app",
        real_folder: "/code/app",
        is_mac: false,
        programs: &[],
    };

    fn rows(word: &str, text: &str) -> Vec<(String, String, String)> {
        let tasks = Mise.tasks(&PROJECT, word, text).unwrap();
        let row = |t: Task| (t.name, t.command, t.run.err().unwrap_or_default());
        tasks.into_iter().map(row).collect()
    }

    /// As `mise tasks ls --json --hidden --no-global` of mise 2026.12.14 prints them.
    const LIST: &str = r#"123 45 mise-tasks/file
[
{"name":"build","aliases":["b"],"source":"/code/app/mise.toml","depends":["lint",["greet","bob"]],"depends_post":["opt"],"run":["echo a",{"task":"lint"},{"tasks":["lint","file"]}],"hide":false,"file":null,"usage":"","history":null},
{"name":"file","source":"/code/app/mise-tasks/file","run":[],"file":"/code/app/mise-tasks/file"},
{"name":"greet","source":"/code/app/mise.toml","run":["echo hi {{usage.name}}"],"usage":"arg \"<name>\""},
{"name":"lint","source":"/code/app/mise.toml","run":["echo lint"],"hide":true,"dir":"/code/app","shell":null,"env":[],"tools":{}},
{"name":"opt","source":"/code/app/mise.toml","run":["echo opt"],"dir":"/tmp","shell":"bash -c","env":["K=v"],"tools":{"node":"20"},"usage":"arg \"[name]\"\nflag \"-f --force\""},
{"name":"ask","source":"/code/app/mise.toml","run":["cat"],"interactive":true},
{"name":"far","source":"/code/app/mise.toml","depends":["//other:x"],"run":["echo far"]},
{"name":"above","source":"/code/app/mise.toml","depends":["up"],"run":["echo above"]},
{"name":"new","source":"/code/app/mise-tasks/new","run":[],"file":"/code/app/mise-tasks/new"},
{"name":"up","source":"/code/mise.toml","run":["echo parent"]},
{"name":"app2","source":"/code/app2/mise.toml","run":["echo other"]}]"#;

    #[test]
    fn shows_all_that_runs_with_a_task() {
        let build = "[build] runs: greet bob\n[greet] echo hi {{usage.name}}\n[build] echo a\n\
                     [file] mise-tasks/file (checksum 123)\n[opt] folder: /tmp\n[opt] shell: bash -c\n\
                     [opt] environment: [\"K=v\"]\n[opt] tools: {\"node\":\"20\"}\n[opt] echo opt";
        let opt = "folder: /tmp\nshell: bash -c\nenvironment: [\"K=v\"]\ntools: {\"node\":\"20\"}\necho opt";
        let needs = "not available: it needs input";
        let expected = [
            ("build", &*format!("[lint] echo lint\n{build}"), ""),
            ("file", "mise-tasks/file (checksum 123)", ""),
            ("greet", "echo hi {{usage.name}}", needs),
            ("opt", opt, ""),
            ("ask", "cat", needs),
            (
                "far",
                "echo far",
                "not available: it also runs //other:x, which is not in this project",
            ),
            (
                "above",
                "[up] echo parent\n[above] echo above",
                "not available: it also runs up, which is not in this project",
            ),
            (
                "new",
                "/code/app/mise-tasks/new",
                "not available: it also runs /code/app/mise-tasks/new, which is not in this project",
            ),
        ];
        let expected = expected.map(|(a, b, c)| (a.into(), b.into(), c.into()));
        assert_eq!(rows("trusted", LIST), expected);
    }

    #[test]
    fn a_project_without_trust_runs_nothing() {
        assert!(rows("untrusted", LIST).iter().all(|r| r.2 == NOT_TRUSTED));
        let failed = |file: &str| {
            let text = format!("mise ERROR error parsing config file: {file}");
            Mise.tasks(&PROJECT, "failed", &text).map(|t| t.len())
        };
        assert!(failed("/code/app/mise.toml").is_err());
        assert_eq!(failed("/code/mise.toml"), Ok(0));
        assert!(Mise.tasks(&PROJECT, "old", "").is_err());
    }
}
