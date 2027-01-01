//! Containers inside a running container, one level deep. A container is entered only if one of `TOOLS`
//! is seen running in it from the outside. Then only that tool is asked, with fixed commands, as the
//! container's own user, and only if it already runs for that user.

use super::super::{plain_text, quote, ItemFolders, QuickActionItem, QuickActionTone, ACCOUNT};
use super::{
    call_verb, container, in_item, is_id, tool_start, verb, Container, DevContainer, Verb, EXEC,
    FORMAT, PRELUDE,
};
use crate::vitals::problem;

/// A container tool inside a container. To support another one, add it to `TOOLS`. The tools of the host
/// are in `super::TOOLS`: any of them can have any of these inside.
struct Tool {
    /// For the user. Each is different.
    name: &'static str,
    /// Its command-line program.
    program: &'static str,
    /// The names of its processes. One of them, seen from the outside, is why a container is entered.
    seen_as: &'static [&'static str],
    /// `sh`, in the container: true if it already runs for this user. Never asks the tool itself. It can
    /// use what `PRELUDE` and `INNER_PRELUDE` define, and set variables for `options`.
    runs: &'static str,
    /// For the user, when it does not run for this user. Goes into a script, so without quotes.
    idle: &'static str,
    /// `sh`: what comes between the program and its command.
    options: &'static str,
}

const TOOLS: &[Tool] = &[
    Tool {
        name: "Docker",
        program: "docker",
        seen_as: &["dockerd"],
        // Only the first: the folders can be the same one.
        runs: "docker_runs",
        idle: "its dockerd was not found",
        options: r#"--config /nonexistent --host "unix://$docker_run/docker.sock""#,
    },
    Tool {
        name: "Podman",
        program: "podman",
        seen_as: &["conmon", "conmonrs", "podman pause", "catatonit"],
        // A process of another user is not enough: the first `podman ps` of a user creates a process.
        runs: "podman_runs",
        idle: "not used by the user of this container",
        options: "--remote=false",
    },
];

/// After `PRELUDE`. The settings of the image stay, such as where Podman keeps its containers, but not
/// those that could point to another computer.
const INNER_PRELUDE: &str = r#"
find_program() { command -v "$1"; }

limit=
call() {
  env -u DOCKER_HOST -u DOCKER_CONTEXT -u CONTAINER_HOST -u CONTAINER_CONNECTION $limit "$@" 2>&1
}

docker_runs() {
  for docker_run in "$system_run" "/var$system_run" "$user_run"; do
    is_alive "$docker_run/docker.pid" dockerd && return 0
  done
  return 1
}

podman_runs() {
  for file in "$user_run/libpod/tmp/pause.pid" "/tmp/storage-run-$(id -u)/libpod/tmp/pause.pid"; do
    is_alive "$file" catatonit "podman pause" podman && return 0
  done
  for file in $(grep -lxE 'conmon|conmonrs|podman pause' /proc/[0-9]*/comm 2>/dev/null); do
    [ "$(stat -c %u "${file%/comm}" 2>/dev/null)" = "$(id -u)" ] && return 0
  done
  return 1
}
"#;

/// Sets `limit` if this computer has `timeout`: a tool that hangs in one container must not hide the
/// others. Some old versions of it take other arguments.
fn set_limit(seconds: u32) -> String {
    format!("limit=; if timeout 5 true 2>/dev/null; then limit='timeout {seconds}'; fi")
}

/// `sh` where `tool` calls a tool of the host, and `top` is its `top`: prints which processes of `tools`
/// run in the container `$id`, separated by commas. Nothing but these names gets out. The first process of
/// a container is left out: with `--init` it can be catatonit, which is also Podman's pause process.
fn seen(top: &str, tools: &[&Tool]) -> String {
    let names: Vec<_> = tools.iter().flat_map(|t| t.seen_as).copied().collect();
    format!(
        "tool top \"$id\" {top} | LC_ALL=C sed -E '1d; /^ *1 /d; s/^ *[0-9]+ +//; s/ +$//' | \
         grep -xE '{}' | sort -u | tr '\\n' ','",
        names.join("|")
    )
}

/// For the list of the host's containers, after `ps`: a line `seen` for each running container with a
/// tool inside. Runs nothing in them.
pub(super) fn seen_command() -> String {
    let all: Vec<_> = TOOLS.iter().collect();
    format!(
        r#"for id in $(tool ps --quiet --no-trunc --filter status=running | grep -xE '[0-9a-f]{{12,64}}'); do
      names=$({seen})
      [ -z "$names" ] || printf 'seen\t%s\t%s\n' "$id" "$names"
    done"#,
        seen = seen("$top", &all)
    )
}

/// A running container of the host with tools inside.
struct Outer<'a> {
    container: Container,
    item: &'a QuickActionItem,
    tools: Vec<&'static Tool>,
    is_dev: bool,
    /// Pilotlight cannot tell which user VS Code uses in it, so nothing runs there.
    has_unknown_user: bool,
}

/// `items`: the containers of the host. `output`: that of the list, without the part from inside.
fn outers<'a>(items: &'a [QuickActionItem], devs: &[DevContainer], output: &str) -> Vec<Outer<'a>> {
    let outer = |item: &'a QuickActionItem| {
        let mut container = Container::from_tag(&format!("{}/", item.id))?;
        let names = output.lines().find_map(|l| {
            let (id, names) = l.strip_prefix("seen\t")?.split_once('\t')?;
            (id == container.id).then_some(names)
        })?;
        let is_seen = |t: &&Tool| names.split(',').any(|n| t.seen_as.contains(&n));
        let tools: Vec<_> = TOOLS.iter().filter(is_seen).collect();
        let dev = devs
            .iter()
            .find(|d| d.container.tool == container.tool && d.container.id == container.id);
        if let Some(dev) = dev {
            container.user = dev.container.user.clone();
        }
        (!tools.is_empty()).then_some(Outer {
            container,
            item,
            tools,
            is_dev: dev.is_some(),
            has_unknown_user: dev.is_some_and(|d| d.has_unknown_user),
        })
    };
    items.iter().filter_map(outer).collect()
}

/// `sh` on the host that runs `script` in the container, if one of `tools` still runs in it.
/// `script` may end with `return`. `limits`: in time, for what only reads.
fn enter(
    system_run: &str,
    container: &Container,
    tools: &[&Tool],
    script: &str,
    limits: bool,
) -> String {
    let (tool, id) = (container.tool(), &container.id);
    let user = match &container.user {
        Some(user) => format!(" --user '{user}'"),
        None => String::new(),
    };
    let names: Vec<_> = tools.iter().map(|t| t.name).collect();
    let limit = match limits {
        true => set_limit(15),
        false => "limit=".into(),
    };
    let inner = format!(
        "main() {{\nsystem_run='{system_run}'\n{PRELUDE}\n{INNER_PRELUDE}\n{script}\n}}\nmain"
    );
    format!(
        r#"{start}
{limit}
tool() {{ call $limit "$program" {options} "$@"; }}
id='{id}'
names=$({seen})
if [ -z "$names" ]; then echo '{names} no longer runs in the container'; return 1; fi
tool exec{user} "$id" sh -c {inner} sh"#,
        start = tool_start(system_run, tool, EXEC),
        options = tool.options,
        seen = seen(tool.top, tools),
        names = names.join(" and "),
        inner = quote(&inner),
    )
}

const INSIDE: &str = "\ninside\t";
/// A line from the container, before anything can fail in it.
const ENTERED: &str = "entered";

/// The output of the list, without and with what came from inside.
pub(super) fn split(output: &str) -> (&str, &str) {
    output.split_at(output.find(INSIDE).unwrap_or(output.len()))
}

/// The second script of the list. For each container a line that names it, then what came back, each
/// line after a space: so no container can speak for another one.
pub(super) fn list_script(
    system_run: &str,
    items: &[QuickActionItem],
    devs: &[DevContainer],
    output: &str,
) -> Option<String> {
    let mut script = String::new();
    for outer in outers(items, devs, output) {
        if outer.has_unknown_user {
            continue;
        }
        let mut asks = format!("echo {ENTERED}\n{}\n", set_limit(10));
        for Tool {
            name,
            program,
            runs,
            idle,
            options,
            ..
        } in &outer.tools
        {
            asks += &format!(
                r#"if ! {runs}; then printf '\ntool\t{name}\t{idle}\n'
elif ! program=$(find_program {program}); then printf '\ntool\t{name}\tits program was not found\n'
else
  printf '\ntool\t{name}\truns\n'
  call "$program" {options} ps --all --no-trunc --format '{FORMAT}'
  printf '\nend\t%s\n' "$?"
fi
"#
            );
        }
        script += &format!(
            "printf '\\ninside\\t%s\\n' {tag}\ninside() {{\n{enter}\n}}\ninside 2>&1 | LC_ALL=C sed 's/^/ /'\n",
            tag = quote(&outer.container.tag()),
            enter = enter(system_run, &outer.container, &outer.tools, &asks, true),
        );
    }
    (!script.is_empty()).then_some(script)
}

/// The containers inside each container of the host, and a line for each tool that did not answer.
pub(super) fn items(
    items: &[QuickActionItem],
    devs: &[DevContainer],
    output: &str,
    inside: &str,
    host: &str,
) -> Vec<QuickActionItem> {
    let mut found = Vec::new();
    let outers = outers(items, devs, output);
    for outer in &outers {
        let tag = outer.container.tag();
        let answer = inside
            .split(INSIDE)
            .filter_map(|part| part.split_once('\n'))
            .find(|(place, _)| *place == tag)
            .map(|(_, text)| {
                let lines = text.lines().map(|l| l.strip_prefix(' ').unwrap_or(l));
                lines.collect::<Vec<_>>().join("\n")
            });
        // Two tools of the host can each have a container of this name.
        let name = &outer.item.label;
        let is_only = outers.iter().filter(|o| o.item.label == *name).count() == 1;
        let place = match is_only {
            true => name.clone(),
            false => format!("{name} ({})", outer.container.tool),
        };
        for tool in &outer.tools {
            let listed = match (&answer, outer.has_unknown_user) {
                (_, true) => Err("Pilotlight cannot tell which user VS Code uses in it".into()),
                (None, _) => Err("it did not answer".into()),
                (Some(text), _) => listed(tool, text),
            };
            match listed {
                Ok(lines) => {
                    let inner = lines.lines().filter_map(|l| container(tool.name, l, host));
                    found.extend(inner.map(|i| nested(i, tool, outer, &place, host)));
                }
                Err(why) => found.push(QuickActionItem {
                    id: in_item(tool.name, Some(&outer.container)),
                    lasting_key: None,
                    label: format!("{} inside", tool.name),
                    state: format!("not available: {why}"),
                    tone: QuickActionTone::Quiet,
                    detail: String::new(),
                    command: None,
                    group: None,
                    place: None,
                    inside_of: Some(outer.item.id.clone()),
                    folders: ItemFolders::NONE,
                    project: None,
                    kind: None,
                    needs_user: false,
                    panel_detail: None,
                    listens: false,
                    is_active: false,
                    actions: vec![],
                }),
            }
        }
    }
    found
}

/// The lines of `ps`, from what came out of one container.
fn listed(tool: &Tool, text: &str) -> Result<String, String> {
    // The tool of the host can write warnings before it.
    if !text.lines().any(|l| l == ENTERED) {
        return Err(problem(text, ACCOUNT));
    }
    let start = format!("\ntool\t{}\t", tool.name);
    let (_, text) = text.split_once(&start).ok_or("it did not answer")?;
    let text = text.split("\ntool\t").next().unwrap_or_default();
    let (state, text) = text.split_once('\n').unwrap_or((text, ""));
    if state != "runs" {
        return Err(plain_text(state));
    }
    match text.trim_end().rsplit_once("end\t") {
        Some((text, "0")) => Ok(text.into()),
        // `timeout` says nothing itself.
        Some((_, "124")) | None => Err("it did not answer".into()),
        Some((text, _)) => Err(problem(text, "the container's user")),
    }
}

/// `item`, as if it were a container of the host, with its place.
fn nested(
    mut item: QuickActionItem,
    tool: &Tool,
    outer: &Outer,
    place: &str,
    host: &str,
) -> QuickActionItem {
    item.id = in_item(&item.id, Some(&outer.container));
    // The same also if the outer container was made again.
    let outer_key = outer.item.lasting_key.as_ref().unwrap_or(&outer.item.id);
    item.lasting_key = Some(format!("{}/{} inside {outer_key}", tool.name, item.label));
    // As the other sections name a dev container.
    let kind = match outer.is_dev {
        true => "dev container",
        false => "container",
    };
    item.group = None;
    item.place = Some(format!("{kind} {place}"));
    item.inside_of = Some(outer.item.id.clone());
    item.folders = outer.item.folders.clone();
    item.actions.retain(|a| verb(a).is_some());
    for action in &mut item.actions {
        action.item = item.id.clone();
        if action.question.is_some() {
            let (label, name) = (&action.label, &item.label);
            let question = format!("{label} the container {name} inside {place} on {host}?");
            action.question = Some(question);
        }
    }
    item
}

/// `item`: the `id` of an inner item without its container.
pub(super) fn action_script(
    system_run: &str,
    item: &str,
    outer: &Container,
    verb: &Verb,
) -> Option<String> {
    let (name, id) = item.split_once('/')?;
    let tool = TOOLS.iter().find(|t| t.name == name)?;
    if !is_id(id) {
        return None;
    }
    let Tool {
        program,
        runs,
        idle,
        options,
        ..
    } = tool;
    let script = format!(
        r#"if ! {runs}; then echo '{name}: {idle}'; return 1; fi
if ! program=$(find_program {program}); then echo '{name}: its program was not found'; return 1; fi
{}"#,
        call_verb(options, verb, id)
    );
    Some(enter(system_run, outer, &[tool], &script, false))
}

#[cfg(test)]
mod tests {
    use super::super::super::{Plugin, QuickAction};
    use super::super::{dev_containers, Containers};
    use super::*;

    const WEB: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const CI: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const DB: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";

    /// `web` is a dev container.
    fn on_the_host(seen: &str, user: &str) -> String {
        format!(
            "home\t/home/me\n\ntool\tPodman\truns\n\
             {WEB}\trunning\tweb\timage\tUp 2 hours\t\n{CI}\trunning\tci\tdind\tUp 1 hour\t\n\
             dev container\t{WEB}\ttrue\t/web\t/home/me/code/web\n\
             metadata\t\"[{{\\\"remoteUser\\\":\\\"{user}\\\"}}]\"\n\
             {seen}\nend\t0\n"
        )
    }

    /// The label, the state and the place.
    fn rows(output: &str) -> Vec<(String, String, Option<String>)> {
        let items = Containers.items(output, "laptop").unwrap();
        let inner = items.into_iter().filter(|i| i.id.contains('@'));
        inner.map(|i| (i.label, i.state, i.place)).collect()
    }

    fn script(output: &str) -> Option<String> {
        Containers.list_inside(output)
    }

    #[test]
    fn enters_only_where_a_tool_is_seen() {
        assert_eq!(script(&on_the_host("", "me")), None);
        assert!(rows(&on_the_host("", "me")).is_empty());
        let one = script(&on_the_host(&format!("seen\t{CI}\tdockerd,"), "me")).unwrap();
        assert!(one.contains(CI) && !one.contains(WEB), "{one}");
        assert!(!one.contains(" --user "), "{one}");
        let dev = script(&on_the_host(&format!("seen\t{WEB}\tconmon,"), "me")).unwrap();
        assert!(dev.contains(" --user 'me' "), "{dev}");
        // Nothing runs as a user that is not known.
        let unknown = on_the_host(&format!("seen\t{WEB}\tdockerd,"), "a b");
        assert_eq!(script(&unknown), None);
        let [(label, state, None)] = &rows(&unknown)[..] else {
            panic!("not one line");
        };
        assert_eq!(label, "Docker inside");
        assert!(state.starts_with("not available: Pilotlight cannot tell"));
    }

    #[test]
    fn shows_what_each_container_said_and_no_more() {
        let seen = format!("seen\t{WEB}\tdockerd,\nseen\t{CI}\tconmon,dockerd,");
        let line = format!("{DB}\trunning\tdb\tpostgres\tUp 5 minutes");
        // The first container tries to speak for the second one.
        let output = format!(
            "{}\ninside\tPodman/{WEB}/me\n inside\tPodman/{CI}/\n entered\n \n tool\tDocker\truns\n {line}\n \n end\t0\n\
             \ninside\tPodman/{CI}/\n entered\n \n tool\tDocker\truns\n permission denied while trying to connect\n \n end\t1\n \
             \n tool\tPodman\tnot used by the user of this container\n",
            on_the_host(&seen, "me")
        );
        let row = |a: &str, b: &str, c: Option<&str>| (a.into(), b.into(), c.map(String::from));
        let expected = [
            row(
                "Docker inside",
                "not available: the container's user has no access to it",
                None,
            ),
            row(
                "Podman inside",
                "not available: not used by the user of this container",
                None,
            ),
            row("db", "Up 5 minutes", Some("dev container web")),
        ];
        assert_eq!(rows(&output), expected);

        let items = Containers.items(&output, "laptop").unwrap();
        let db = items.iter().find(|i| i.label == "db").unwrap();
        assert_eq!(db.id, format!("Docker/{DB}@Podman/{WEB}/me"));
        let web = format!("Podman/{WEB}");
        assert_eq!(db.inside_of.as_deref(), Some(web.as_str()));
        assert_eq!(
            db.folders,
            ItemFolders::First(vec!["/home/me/code/web".into()])
        );
        assert!(items.iter().any(|i| i.id == web));
        let key = "Docker/db inside dev container /home/me/code/web";
        assert_eq!(db.lasting_key.as_deref(), Some(key));
        let labels: Vec<_> = db.actions.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels, ["Stop", "Restart", "Log"]);
        let question = "Stop the container db inside web on laptop?";
        assert_eq!(db.actions[0].question.as_deref(), Some(question));
        // The second script failed: the host's containers stay.
        let alone = on_the_host(&seen, "me");
        assert_eq!(Containers.items(&alone, "laptop").unwrap().len(), 5);
        assert!(rows(&alone).iter().all(|r| r.1.ends_with("did not answer")));
        assert_eq!(dev_containers(&output).len(), 1);
    }

    #[test]
    fn refuses_what_is_not_a_known_tool_or_id() {
        let accepts = |item: &str, label: &str| {
            let action = QuickAction {
                section: "Containers".into(),
                item: item.into(),
                label: label.into(),
                title: "db".into(),
                question: None,
                command: None,
            };
            Containers.script(&action).is_ok()
        };
        assert!(accepts(&format!("Docker/{DB}@Podman/{WEB}/me"), "Stop"));
        for (item, label) in [
            (format!("Docker/{DB}@Podman/{WEB}/me"), "Terminal"),
            (format!("Other/{DB}@Podman/{WEB}/"), "Stop"),
            (format!("Docker/--all@Podman/{WEB}/"), "Stop"),
            (format!("Docker/{DB}@Podman/{WEB}/a'b"), "Stop"),
            (format!("Docker/{DB}@Podman/x/"), "Stop"),
        ] {
            assert!(!accepts(&item, label), "{item} {label}");
        }
    }

    /// The scripts themselves, with fake tools. "Inside" is another folder of the same machine.
    #[cfg(target_os = "linux")]
    #[test]
    fn asks_only_the_tool_that_runs_inside() {
        use super::super::super::QuickActionResult;
        use super::super::{action_script, list_script as host_script};
        use crate::test_dir::TestDir;
        use std::process::{Command, Stdio};

        let dir = TestDir::new();
        for folder in ["libpod/tmp", "in/libpod/tmp"] {
            std::fs::create_dir_all(dir.path(folder)).unwrap();
        }
        let calls = dir.path("calls");
        let inner = dir.path("in");
        dir.script(
            "podman",
            &format!(
                r#"shift
case "$*" in
  "ps --quiet"*) printf '{WEB}\n{CI}\n' ;;
  "ps "*) printf '{WEB}\trunning\tweb\ti\tUp\t\n{CI}\trunning\tci\ti\tUp\t\n' ;;
  "top {WEB} pid comm") cat '{inner}/top' ;;
  "top {CI} pid comm") printf 'PID COMMAND\n1 catatonit\n2 dockerd-x\n' ;;
  "exec {WEB} "*) shift 2; echo entered >> '{calls}'
    HOME='{inner}' XDG_RUNTIME_DIR='{inner}' PATH="{inner}:$PATH" DOCKER_HOST=tcp://elsewhere exec "$@" ;;
  exec*) echo "wrong container" >> '{calls}' ;;
esac"#
            ),
        );
        let ask = format!(
            r#"[ -z "$DOCKER_HOST" ] || echo "wrong host" >> '{calls}'
echo "$(basename "$0") $*" >> '{calls}'
case "$*" in
  *" ps "*) printf '{DB}\trunning\tdb\tpostgres\tUp 1 hour\n' ;;
  *" logs "*) echo out ;;
  *" stop "*) echo 'Error: no' >&2; exit 125 ;;
esac"#
        );
        dir.script("in/docker", &ask);
        dir.script("in/podman", &ask);
        for name in ["catatonit", "dockerd"] {
            dir.script(name, "read -r line");
        }
        dir.script("login-shell", r#"echo "$HOME/podman""#);
        let start = |program: &str, pid_file: &str| {
            let child = Command::new(dir.path(program))
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
            std::fs::write(dir.path(pid_file), child.id().to_string()).unwrap();
            child
        };
        let mut children = vec![
            start("catatonit", "libpod/tmp/pause.pid"),
            start("catatonit", "in/libpod/tmp/pause.pid"),
        ];
        let system = dir.path("system");
        let run = |script: &str| {
            let out = Command::new("sh")
                .args(["-c", &format!("main() {{\n{script}\n}}\nmain")])
                .env("HOME", dir.path(""))
                .env("SHELL", dir.path("login-shell"))
                .env("XDG_RUNTIME_DIR", dir.path(""))
                .output()
                .unwrap();
            assert!(out.stderr.is_empty(), "{out:?}");
            (out.status.success(), String::from_utf8(out.stdout).unwrap())
        };
        let list = || {
            let (_, host) = run(&host_script(&system));
            let items = Containers.items(&host, "laptop").unwrap();
            let inside = list_script(&system, &items, &dev_containers(&host), &host);
            let inside = inside.map(|s| run(&s).1).unwrap_or_default();
            rows(&format!("{host}\n{inside}"))
        };
        let calls = || {
            let text = std::fs::read_to_string(&calls).unwrap_or_default();
            let _ = std::fs::remove_file(&calls);
            text
        };
        let row = |a: &str, b: &str, c: Option<&str>| (a.into(), b.into(), c.map(String::from));
        let db = || row("db", "Up 1 hour", Some("container web"));
        let act = |tool: &str, label: &str| {
            let action = QuickAction {
                section: "Containers".into(),
                item: format!("{tool}/{DB}@Podman/{WEB}/"),
                label: label.into(),
                title: "db".into(),
                question: None,
                command: None,
            };
            let (success, output) = run(&action_script(&system, &action).unwrap());
            Containers.result(&action, success, &output)
        };

        // Seen, but its own files say that it does not run.
        std::fs::write(dir.path("in/top"), "PID COMMAND\n1 sh\n7 dockerd\n").unwrap();
        let state = "not available: its dockerd was not found";
        assert_eq!(list(), [row("Docker inside", state, None)]);
        assert_eq!(calls(), "entered\n");

        children.push(start("dockerd", "in/docker.pid"));
        assert_eq!(list(), [db()]);
        let docker = format!("docker --config /nonexistent --host unix://{inner}/docker.sock");
        let ps = format!("ps --all --no-trunc --format {FORMAT}");
        assert_eq!(calls(), format!("entered\n{docker} {ps}\n"));
        assert_eq!(act("Docker", "Log"), QuickActionResult::Text("out".into()));
        assert_eq!(calls(), format!("entered\n{docker} logs --tail 100 {DB}\n"));
        let failed = QuickActionResult::Failed("Error: no".into());
        assert_eq!(act("Docker", "Stop"), failed);
        assert_eq!(calls(), format!("entered\n{docker} stop {DB}\n"));

        // Podman was not seen, so its action does not enter.
        let gone = "Podman no longer runs in the container";
        assert_eq!(
            act("Podman", "Stop"),
            QuickActionResult::Failed(gone.into())
        );
        assert_eq!(calls(), "");

        std::fs::write(dir.path("in/top"), "PID COMMAND\n9 podman pause\n").unwrap();
        assert_eq!(list(), [db()]);
        assert_eq!(calls(), format!("entered\npodman --remote=false {ps}\n"));
        assert_eq!(act("Podman", "Start"), QuickActionResult::Done);
        assert_eq!(
            calls(),
            format!("entered\npodman --remote=false start {DB}\n")
        );
        for mut child in children {
            child.kill().unwrap();
            child.wait().unwrap();
        }
    }
}
