//! The tasks in VS Code's `.vscode/tasks.json`, without VS Code: only those that name their command,
//! and only `${workspaceFolder}` is filled in.

use super::super::quote;
use super::{Project, Run, Task, TaskRunner};
use serde_json::{Map, Value};

pub struct TasksJson;

type Object = Map<String, Value>;

impl TaskRunner for TasksJson {
    fn name(&self) -> &'static str {
        "tasks.json"
    }

    fn list(&self) -> &'static str {
        r#"
  if [ -f .vscode/tasks.json ]; then
    head -c 1000000 .vscode/tasks.json | report file
  fi"#
    }

    fn tasks(&self, project: &Project, _: &str, text: &str) -> Result<Vec<Task>, String> {
        let file: Value = serde_json::from_str(&without_comments(text))
            .map_err(|_| "not available: the file cannot be read")?;
        let Some(tasks) = file["tasks"].as_array() else {
            return Ok(vec![]);
        };
        let system = if project.is_mac { "osx" } else { "linux" };
        let tasks = tasks.iter().filter(|task| task["hide"] != true);
        let tasks = tasks.filter_map(|task| {
            let name = task["label"].as_str().or(task["command"].as_str())?;
            let read = Definition {
                places: [&task[system], task, &file[system], &file],
                folder: project.folder,
            };
            let (command, run) = match read.command() {
                Ok((command, script)) => {
                    let run = Run {
                        program: None,
                        script,
                    };
                    (command, Ok(run))
                }
                Err(e) => {
                    let command = task["command"].as_str().unwrap_or_default();
                    (command.into(), Err(format!("not available: {e}")))
                }
            };
            Some(Task {
                name: name.into(),
                tool: "VS Code",
                command,
                run,
            })
        });
        Ok(tasks.collect())
    }
}

struct Definition<'a> {
    /// Where to look, the most specific first: the task for this system, the task, then the same for
    /// the whole file. Only `options` can come from the last two.
    places: [&'a Value; 4],
    folder: &'a str,
}

impl Definition<'_> {
    fn field(&self, name: &str) -> &Value {
        let mut own = self.places[..2].iter().map(|place| &place[name]);
        own.find(|v| !v.is_null()).unwrap_or(&Value::Null)
    }

    /// What the user sees, and the script. The error is the reason, for the user.
    fn command(&self) -> Result<(String, String), String> {
        // Another task can be anything, also one that waits for input.
        if !self.field("dependsOn").is_null() {
            return Err("it depends on other tasks".into());
        }
        let kind = self.field("type");
        let is_shell = match kind.as_str() {
            Some("shell") => true,
            Some("process") => false,
            None if kind.is_null() => false,
            _ => return Err(format!("VS Code's task type {kind} is not supported")),
        };
        let command = self.field("command");
        if command.is_null() {
            return Err("it has no command".into());
        }
        let args = match self.field("args") {
            Value::Null => &[][..],
            Value::Array(args) => args,
            _ => return Err("its arguments cannot be read".into()),
        };
        let line = match (is_shell, command, args) {
            // As it is: it can be a whole line for the shell.
            (true, Value::String(line), []) => self.fill_for_shell(line)?,
            _ => {
                let words = std::iter::once(command).chain(args);
                let words = words.map(|word| self.word(word, is_shell));
                words.collect::<Result<Vec<_>, _>>()?.join(" ")
            }
        };
        let (settings, mut script) = self.options(is_shell)?;
        script += &match is_shell {
            true => format!("exec \"${{SHELL:-/bin/sh}}\" -c {}", quote(&line)),
            false => format!("exec {line}"),
        };
        Ok((settings + &line, script))
    }

    /// One word of the command line, quoted as VS Code does.
    fn word(&self, word: &Value, is_shell: bool) -> Result<String, String> {
        let unknown = || "its arguments cannot be read".to_string();
        let (text, quoting) = match word {
            Value::String(text) => (text.as_str(), ""),
            Value::Object(word) => (
                word.get("value")
                    .and_then(Value::as_str)
                    .ok_or_else(unknown)?,
                word.get("quoting")
                    .and_then(Value::as_str)
                    .unwrap_or("strong"),
            ),
            _ => return Err(unknown()),
        };
        if !is_shell {
            return Ok(quote(&self.fill(text)?));
        }
        let is_quoted = text.len() > 1
            && ['\'', '"']
                .iter()
                .any(|q| text.starts_with(*q) && text.ends_with(*q));
        Ok(match quoting {
            "" if is_quoted || !text.contains(char::is_whitespace) => self.fill_for_shell(text)?,
            "weak" => format!("\"{}\"", self.fill_for_shell(text)?.replace('"', "\\\"")),
            _ => quote(&self.fill(text)?),
        })
    }

    /// What comes before the command, for the user and for the script.
    fn options(&self, is_shell: bool) -> Result<(String, String), String> {
        let all = self.places.iter().filter_map(|p| p["options"].as_object());
        let all: Vec<&Object> = all.collect();
        if is_shell && all.iter().any(|options| options.contains_key("shell")) {
            return Err("it needs a shell of its own".into());
        }
        let (mut shown, mut script) = (String::new(), String::new());
        if let Some(cwd) = all.iter().find_map(|options| options.get("cwd")) {
            let cwd = self.fill(cwd.as_str().ok_or("its folder cannot be read")?)?;
            // The script is in the project folder already.
            let cd = format!("cd {}", quote(&cwd));
            shown += &format!("{cd}\n");
            script += &format!("CDPATH= {cd} || exit\n");
        }
        let mut env = Object::new();
        for options in all.iter().rev() {
            if let Some(more) = options.get("env").and_then(Value::as_object) {
                env.extend(more.clone());
            }
        }
        for (name, value) in env {
            let is_start = |c: char| c.is_ascii_alphabetic() || c == '_';
            let is_name = name.starts_with(is_start)
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            let (true, Some(value)) = (is_name, value.as_str()) else {
                return Err("its environment cannot be read".into());
            };
            let line = format!("export {name}={}\n", quote(&self.fill(value)?));
            shown += &line;
            script += &line;
        }
        Ok((shown, script))
    }

    fn fill(&self, text: &str) -> Result<String, String> {
        let mut rest = text;
        while let Some((_, after)) = rest.split_once("${") {
            let name = after.split('}').next().unwrap_or_default();
            if name.starts_with("input:") {
                return Err("it needs input".into());
            }
            if name != "workspaceFolder" && is_variable(name) {
                return Err(format!("it needs ${{{name}}} from VS Code"));
            }
            rest = after;
        }
        Ok(text.replace("${workspaceFolder}", self.folder))
    }

    /// Where the shell still reads the text. There the name of the folder must not mean anything.
    fn fill_for_shell(&self, text: &str) -> Result<String, String> {
        let is_plain = |c: char| c.is_alphanumeric() || "/_-.+@:,".contains(c);
        if text.contains("${workspaceFolder}") && !self.folder.chars().all(is_plain) {
            return Err("the name of the project folder has special characters".into());
        }
        self.fill(text)
    }
}

/// Others, such as `${HOME}`, belong to the shell.
fn is_variable(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "cwd",
        "workspaceRoot",
        "workspaceRootFolderName",
        "workspaceFolderBasename",
        "userHome",
        "lineNumber",
        "columnNumber",
        "selectedText",
        "execPath",
        "extensionInstallFolder",
        "defaultBuildTask",
        "pathSeparator",
        "/",
    ];
    let (first, argument) = match name.split_once(':') {
        Some((first, argument)) => (first, Some(argument)),
        None => (name, None),
    };
    // `${name:-x}` and the like are for the shell.
    let is_shell = argument.is_some_and(|a| a.starts_with(['-', '=', '?', '+']));
    let with_argument = ["env", "config", "command", "input", "workspaceFolder"];
    !is_shell
        && (NAMES.contains(&first)
            || first.starts_with("file")
            || first.starts_with("relativeFile")
            || argument.is_some() && with_argument.contains(&first))
}

/// VS Code allows comments and a comma after the last entry.
fn without_comments(text: &str) -> String {
    let mut plain = String::new();
    // Where a comma is that may have nothing after it.
    let mut comma = None;
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = chars.next() {
        match (c, chars.peek()) {
            ('/', Some('/')) => {
                chars.by_ref().find(|c| *c == '\n');
                continue;
            }
            ('/', Some('*')) => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if (last, c) == ('*', '/') {
                        break;
                    }
                    last = c;
                }
                continue;
            }
            ('"', _) => {
                plain.push(c);
                while let Some(c) = chars.next() {
                    plain.push(c);
                    match c {
                        '\\' => plain.extend(chars.next()),
                        '"' => break,
                        _ => {}
                    }
                }
                comma = None;
                continue;
            }
            (']' | '}', _) => {
                if let Some(at) = comma.take() {
                    plain.remove(at);
                }
            }
            (',', _) => comma = Some(plain.len()),
            (c, _) if c.is_whitespace() => {}
            _ => comma = None,
        }
        plain.push(c);
    }
    plain
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tasks(folder: &str, tasks: &str) -> Vec<Task> {
        let project = Project {
            folder,
            real_folder: folder,
            is_mac: false,
            programs: &[],
        };
        let text = format!(
            "{{ // a comment, \"quoted\"\n\"version\": \"2.0.0\", /* , */\n\
             \"options\": {{\"env\": {{\"A\": \"all\", \"B\": \"b\"}}}},\n\"tasks\": [{tasks},],\n}}"
        );
        TasksJson.tasks(&project, "file", &text).unwrap()
    }

    /// What the user sees, without the environment of the whole file.
    fn command(text: &str) -> Result<String, String> {
        let task = tasks("/code/app", text).remove(0);
        let env = "export A='all'\nexport B='b'\n";
        let command = task.command.replace(env, "");
        task.run.map(|_| command)
    }

    #[test]
    fn makes_the_command_that_vs_code_would_run() {
        for (text, expected) in [
            (
                r#"{"label": "a", "type": "shell", "command": "make -j4 && echo \"// no comment, }\""}"#,
                r#"make -j4 && echo "// no comment, }""#,
            ),
            (
                r#"{"label": "a", "type": "shell", "command": "ls", "args": ["-l", "two words", "'q r'", "$HOME",
                    {"value": "$X's", "quoting": "strong"}, {"value": "$X y", "quoting": "weak"}]}"#,
                r#"ls -l 'two words' 'q r' $HOME '$X'\''s' "$X y""#,
            ),
            (
                r#"{"label": "a", "type": "process", "command": "ls", "args": ["$HOME", "${workspaceFolder}/x"]}"#,
                "'ls' '$HOME' '/code/app/x'",
            ),
            (
                r#"{"label": "a", "type": "shell", "command": "x", "osx": {"command": "mac"}, "linux": {"command": "tux"}}"#,
                "tux",
            ),
            (
                r#"{"label": "a", "type": "shell", "command": "echo ${HOME} ${X:-file}"}"#,
                "echo ${HOME} ${X:-file}",
            ),
        ] {
            assert_eq!(command(text), Ok(expected.into()), "{text}");
        }
        let text = r#"{"label": "a", "type": "shell", "command": "x", "options": {"cwd": "${workspaceFolder}/web", "env": {"A": "it's"}}}"#;
        let expected = "cd '/code/app/web'\nexport A='it'\\''s'\nexport B='b'\nx";
        assert_eq!(command(text), Ok(expected.into()));
    }

    #[test]
    fn says_why_a_task_cannot_run() {
        for (rest, expected) in [
            (r#""command": "x ${input:name}""#, "it needs input"),
            (
                r#""command": "cc", "args": ["${file}"]"#,
                "it needs ${file}",
            ),
            (r#""command": "x ${env:HOME}""#, "it needs ${env:HOME}"),
            (r#""command": "x", "dependsOn": "b""#, "other tasks"),
            (
                r#""command": "x", "options": {"shell": {"executable": "y"}}"#,
                "shell",
            ),
            (
                r#""command": "x", "options": {"env": {"A;B": "c"}}"#,
                "environment",
            ),
            (r#""group": "build""#, "no command"),
        ] {
            let text = format!(r#"{{"label": "a", "type": "shell", {rest}}}"#);
            let e = command(&text).unwrap_err();
            assert!(e.contains(expected), "{text}: {e}");
        }
        let e = command(r#"{"label": "a", "type": "npm", "script": "x"}"#).unwrap_err();
        assert!(e.contains("npm"), "{e}");
    }

    #[test]
    fn the_name_of_the_folder_is_never_code() {
        let text = r#"{"label": "a", "type": "shell", "command": "ls ${workspaceFolder}"}"#;
        assert!(tasks("/code/$(reboot)", text)[0].run.is_err());
        let text =
            r#"{"label": "a", "type": "process", "command": "ls", "args": ["${workspaceFolder}"]}"#;
        let command = &tasks("/code/$(reboot)", text)[0].command;
        assert!(command.ends_with("'ls' '/code/$(reboot)'"), "{command}");
    }
}
