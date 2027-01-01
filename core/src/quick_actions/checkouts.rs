//! The checkouts that the overview and the Containers, Agents and Projects tabs show: the branch of each, what changed in it, and what is not pushed.
//! The app only draws them.
//!
//! Git can run programs that the config of a repository names, also while it only reads, and a program
//! in a dev container can write to that config. So the script runs only the Git commands in `CHECK`,
//! which turns all of that off. Where it cannot, or where the answer would be wrong, only the branch
//! shows, with the reason.

use super::{find_program, quote, Project, READ_LIMIT};
use crate::settings::HostSettings;
use crate::ssh::{run_script, Script};
use crate::ssh_route::SshRoute;
use std::collections::BTreeSet;
use std::time::Duration;

/// A folder with the files of one branch of a project: the main one, or a linked worktree.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Checkout {
    /// On the host. Different for each checkout.
    pub folder: String,
    /// For the user: the name of the linked worktree. None = the main checkout.
    pub worktree: Option<String>,
    /// For the user: the branch, or the short commit without one. None = not known.
    pub branch: Option<String>,
    /// For the user, such as "5 files +120 −34", or why that is not known. In the pieces to draw one
    /// after the other.
    pub changes: Vec<LinePiece>,
    /// As `changes`, such as "2 to push". Can be empty.
    pub commits: Vec<LinePiece>,
    /// Lines, in all changed files.
    pub added: u32,
    pub removed: u32,
    /// What else to know about `commits`, for the user.
    pub help: Option<String>,
    pub has_conflicts: bool,
    /// It took too long. Then do not ask for its changes again until the user does.
    pub is_too_large: bool,
    /// The first ones.
    pub files: Vec<ChangedFile>,
    /// How many there are besides `files`.
    pub more_files: u32,
}

/// Of `changes` or `commits`.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct LinePiece {
    /// With the spaces and dots around it.
    pub text: String,
    /// What is not committed or not pushed: the eye must find these first.
    pub stands_out: bool,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ChangedFile {
    /// In its checkout, for the user. Two files can have the same one: some characters show as "?".
    pub path: String,
    /// For the user, such as "modified".
    pub state: String,
    pub has_conflict: bool,
    /// For the user, such as "+3 −1". None = not known, or no line changed.
    pub lines: Option<String>,
    pub added: u32,
    pub removed: u32,
}

/// One to ask the host for.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Wanted {
    project: String,
    /// None = the main checkout, which comes first.
    worktree: Option<String>,
    folder: String,
}

/// The main checkout of each project, and the linked worktrees that an item shown is in. `projects`: that
/// of each item shown.
fn wanted(projects: &[Project]) -> Vec<Wanted> {
    let mut all = BTreeSet::new();
    for of in projects {
        let main = Wanted {
            project: of.folder.clone(),
            worktree: None,
            folder: of.folder.clone(),
        };
        if let (Some(name), Some(folder)) = (&of.worktree, &of.worktree_folder) {
            all.insert(Wanted {
                worktree: Some(name.clone()),
                folder: folder.clone(),
                ..main.clone()
            });
        }
        all.insert(main);
    }
    let is_fine = |w: &Wanted| w.folder.starts_with('/') && !w.folder.contains(char::is_control);
    all.into_iter().filter(is_fine).collect()
}

/// For one checkout, in seconds.
const CHECK_LIMIT: u64 = 2;

/// For the host. Only reads. `too_large`: folders of which only the branch is read.
fn script(wanted: &[Wanted], too_large: &[String]) -> String {
    let mut calls = String::new();
    for (number, one) in wanted.iter().enumerate() {
        let reads = match too_large.contains(&one.folder) {
            true => "branch",
            false => "all",
        };
        let (folder, project) = (quote(&one.folder), quote(&one.project));
        calls += &format!("check {number} {folder} {project} {reads}\n");
    }
    let (find, check, join) = (find_program(&["git"]), quote(CHECK), quote(JOIN));
    format!(
        r#"{find}
git=$(find_program git)
# On a Mac without the command line tools, this one only opens a dialog that offers them.
if [ "$git" = /usr/bin/git ] && [ "$(uname)" = Darwin ]; then
  tools=$(xcode-select -p 2>/dev/null) && git=$tools/usr/bin/git
  if [ -z "$tools" ] || [ ! -x "$git" ]; then git=''; fi
fi

# A Mac has no `timeout`. Both end all that the command started.
limited() {{
  if command -v timeout >/dev/null 2>&1; then
    timeout {CHECK_LIMIT} "$@"
  else
    perl -e 'my $child = fork; defined $child or exit 125;
      if (!$child) {{ setpgrp(0, 0); exec @ARGV; exit 126 }}
      $SIG{{ALRM}} = sub {{ kill "TERM", -$child; exit 124 }};
      alarm {CHECK_LIMIT}; waitpid($child, 0); exit($? ? 1 : 0)' "$@"
  fi
}}

check() {{
  printf 'checkout\t%s\n' "$1"
  shift
  limited sh -c {check} sh "$git" {join} "$@" </dev/null 2>/dev/null
  printf '\nended\t%s\n' "$?"
}}
{calls}return 0"#
    )
}

/// `sh` with the arguments GIT JOIN FOLDER PROJECT all|branch. Prints one line for each thing it finds,
/// and nothing if the folder is not that of a checkout.
const CHECK: &str = r#"
git=$1 join=$2 project=$4 reads=$5
# No names from the repository may become file names here.
set -f
newline='
'
export LC_ALL=C GIT_OPTIONAL_LOCKS=0 GIT_TERMINAL_PROMPT=0
# A partial clone gets what it lacks when Git needs it, with the programs of its config. The second one
# is for versions of Git that do not know the first.
export GIT_NO_LAZY_FETCH=1 GIT_ALLOW_PROTOCOL=

say() { printf '%s\t%s\n' "$1" "$2"; }
because() { say reason "$1"; exit 0; }

cd "$3" 2>/dev/null || exit 0
if [ -d .git ]; then
  git_folder=.git
elif [ -f .git ]; then
  git_folder=$(sed -n '1s/^gitdir: //p' .git)
else
  exit 0
fi
say found ''
is_elsewhere=''
if [ ! -d "$git_folder" ]; then
  case "$git_folder" in */worktrees/*)
    is_elsewhere=1
    git_folder=$project/.git/worktrees/${git_folder##*/} ;;
  esac
fi
# Without Git, so that the branch also shows where Git must not run or does not end.
if [ -f "$git_folder/HEAD" ]; then
  head=$(head -n 1 "$git_folder/HEAD")
  case "$head" in
    'ref: refs/heads/.invalid') ;;
    'ref: refs/heads/'*) say branch "${head#ref: refs/heads/}" ;;
    '' | *[!0-9a-f]*) ;;
    *) say commit "$head" ;;
  esac
fi
if [ -n "$is_elsewhere" ]; then because elsewhere; fi
if [ "$reads" = branch ]; then because large; fi
if [ -z "$git" ]; then because missing; fi

filters_off=''
# Empty turns fsmonitor off in all versions: to an old one, "false" is the name of a program.
run() {
  "$git" --no-pager -c core.fsmonitor= -c core.hooksPath=/dev/null -c status.renames=false \
    -c status.aheadBehind=true $filters_off "$@"
}

if ! place=$(run rev-parse --is-bare-repository --is-inside-work-tree --show-prefix); then
  case "$(run rev-parse --is-bare-repository 2>&1)" in
    *'dubious ownership'* | *'unsafe repository'*) because owner ;;
  esac
  because failed
fi
case "$place" in
  "false${newline}true") ;;
  true*) say bare ''; exit 0 ;;
  *) because failed ;;
esac

# Of the repository, its worktree and the user. Git knows no way to turn all of them off.
filters=$(run config -z --name-only --get-regexp '^filter\..*\.(clean|process|required)$' |
  tr '\000\n' '\n\001')
# Git also runs a filter whose name is empty.
case "$newline$filters" in *"${newline}filter.."*) because config ;; esac
filters=$(printf '%s\n' "$filters" | sed 's/^filter\.//; s/\.[a-z]*$//' | sort -u)
case "$filters" in *[!A-Za-z0-9._"$newline"-]*) because config ;; esac
for filter in $filters; do
  filters_off="$filters_off -c filter.$filter.clean= -c filter.$filter.process="
  filters_off="$filters_off -c filter.$filter.required=false"
done

# HEAD is no file in every kind of repository.
if name=$(run symbolic-ref -q HEAD); then say branch "${name#refs/heads/}"; fi
if ! commit=$(run rev-parse -q --verify HEAD); then because empty; fi
say commit "$commit"
if ! run rev-parse -q --verify 'HEAD^{commit}' >/dev/null; then because failed; fi

# Not `git diff`: it writes the index, and runs the hooks for that, also without optional locks.
compare() {
  run diff-index -M --no-ext-diff --no-textconv --ignore-submodules=dirty -z "$@" HEAD --
}

# Only Git with the filter could say what changed in a file that uses one.
if [ -n "$filters" ]; then
  used=$(compare --diff-filter=d --name-only | run check-attr -z --stdin filter |
    tr '\000\n' '\n\001' | awk 'NR % 3 == 0' | sort -u)
  for filter in $used; do
    case "$newline$filters$newline" in *"$newline$filter$newline"*) because filter ;; esac
  done
fi

{
  run status --porcelain=v2 --branch -z --untracked-files=all --ignore-submodules=dirty &&
    printf 'done\000' && compare --raw --numstat && printf 'done\000'
} | tr '\000\n' '\n\001' | awk "$join"
"#;

/// `awk`: joins what `git status` and `git diff-index` print, one record in each line. A path is read
/// only where one must come, so that no name of a file can pass for something else.
const JOIN: &str = r#"
function path_after(fields) {
  for (; fields > 0; fields--) sub(/^[^ ]* /, "")
  return $0
}
function file(state, lines, path, old) {
  # The app shows no more.
  if (++shown > 50) return
  gsub(/\t/, "\001", path)
  gsub(/\t/, "\001", old)
  printf "file\t%s\t%s\t%s\t%s\n", state, lines, path, old
}
skips { skips--; next }
!takes && !counts && $0 == "done" { done++; next }

!done && /^# branch\.ab / { printf "commits\t%d\t%d\n", $3, -$4; next }
!done && /^[12] / {
  skips = /^2/
  changed[path_after(skips ? 9 : 8)]
  next
}
!done && /^u / { conflict[path_after(10)]; conflicts++; next }
!done && /^\? / { untracked[++many] = path_after(1); next }
!done { next }

# Of a raw record, then of its one or two paths.
takes == "old" { old = $0; takes = "new"; next }
takes == "new" {
  takes = ""
  order[++all] = $0
  state[$0] = letter
  from[$0] = old
  mode[$0] = has_new_mode
  next
}
/^:/ {
  letter = substr($5, 1, 1)
  has_new_mode = substr($1, 2) != $2
  old = ""
  takes = letter ~ /[RC]/ ? "old" : "new"
  next
}
# Of the counts. Those of a renamed file have both paths after them.
counts { if (--counts == 0) lines[$0] = found; next }
{
  split($0, part, "\t")
  found = part[1] "\t" part[2]
  path = $0
  sub(/^[^\t]*\t[^\t]*\t/, "", path)
  if (path == "") counts = 2
  else lines[path] = found
}

END {
  if (done != 2) { print "reason\tfailed"; exit }
  for (i = 1; i <= all; i++) {
    path = order[i]
    # Only touched, or changed and then changed back.
    same = !(path in lines) || lines[path] == "0\t0"
    if (path in conflict) continue
    if (!(path in changed) || state[path] == "M" && same && !mode[path]) { delete state[path]; continue }
    kept[++files] = path
  }
  for (path in conflict) { total++; file("U", "-\t-", path, "") }
  for (i = 1; i <= files; i++) {
    path = kept[i]
    if (!(path in lines)) lines[path] = "0\t0"
    split(lines[path], part, "\t")
    added += part[1]
    removed += part[2]
    total++
    file(state[path], lines[path], path, from[path])
  }
  for (i = 1; i <= many; i++) {
    # Removed from the index only: already there as deleted.
    if (untracked[i] in state) continue
    total++
    file("?", "-\t-", untracked[i], "")
  }
  printf "total\t%.0f\t%.0f\t%.0f\t%.0f\n", total, added, removed, conflicts
}
"#;

/// What the user sees instead of the changes.
fn reason(word: &str) -> &'static str {
    match word {
        "large" => "too large to check",
        "empty" => "no commits yet",
        "missing" => "Git not found on this host",
        "owner" => "not checked: it belongs to another user",
        "filter" => "not checked: a changed file uses a filter, such as Git LFS",
        "elsewhere" => "not checked: made in a dev container",
        "config" => "not checked: its Git config could run a program",
        _ => "not checked: Git cannot read it",
    }
}

/// Reads the output of `script` for the same `wanted`.
fn checkouts(wanted: &[Wanted], output: &str) -> Vec<Checkout> {
    let mut all = Vec::new();
    for line in output.lines() {
        match line.split_once('\t') {
            Some(("checkout", number)) => {
                let number: Option<usize> = number.parse().ok();
                if let Some(wanted) = number.and_then(|n| wanted.get(n)) {
                    all.push((wanted, Vec::new()));
                }
            }
            Some((kind, rest)) => {
                if let Some((_, found)) = all.last_mut() {
                    found.push((kind, rest));
                }
            }
            None => {}
        }
    }
    let all = all.into_iter();
    all.filter_map(|(wanted, found)| checkout(wanted, &found))
        .collect()
}

/// `found`: the lines of the script for it, each split after its first word. None = there is no checkout
/// in that folder.
fn checkout(wanted: &Wanted, found: &[(&str, &str)]) -> Option<Checkout> {
    let get = |kind: &str| found.iter().rev().find(|f| f.0 == kind).map(|f| f.1);
    get("found")?;
    if get("bare").is_some() {
        return None;
    }
    let numbers = |kind: &str| -> Option<Vec<u32>> {
        get(kind)?.split('\t').map(|n| n.parse().ok()).collect()
    };
    let total = numbers("total").filter(|t| t.len() == 4);
    let why = match (get("reason"), get("ended"), &total) {
        (Some(why), ..) => Some(why),
        (None, Some("124"), _) => Some("large"),
        (None, Some("0"), Some(_)) => None,
        _ => Some("failed"),
    };

    let branch = get("branch").map(shown);
    let is_on_branch = branch.is_some();
    let commit = || get("commit").map(|c| c.chars().take(7).collect());
    let (mut changes, mut to_sync) = (Line::default(), Line::default());
    let mut checkout = Checkout {
        folder: wanted.folder.clone(),
        worktree: wanted.worktree.clone(),
        branch: branch.or_else(commit),
        changes: vec![],
        commits: vec![],
        added: 0,
        removed: 0,
        help: None,
        has_conflicts: false,
        is_too_large: why == Some("large"),
        files: vec![],
        more_files: 0,
    };
    if let Some(why) = why {
        changes.part(reason(why), false);
    } else if let Some([files, added, removed, conflicts]) = total.as_deref() {
        match files {
            0 => changes.part("no changes", false),
            1 => changes.part("1 file", true),
            _ => changes.part(format!("{files} files"), true),
        }
        if let Some(lines) = lines(*added, *removed) {
            changes.add(format!(" {lines}"), false);
        }
        match conflicts {
            0 => {}
            1 => changes.part("1 conflict", true),
            _ => changes.part(format!("{conflicts} conflicts"), true),
        }
        if let Some([to_push, to_pull]) = numbers("commits").as_deref() {
            if *to_push > 0 {
                to_sync.part(format!("{to_push} to push"), true);
            }
            if *to_pull > 0 {
                let text = format!("{to_pull} to pull");
                match to_push {
                    0 => to_sync.part(text, false),
                    _ => to_sync.add(format!(", {text}"), false),
                }
            }
            checkout.help = Some("Commits to push and to pull as of the last fetch".into());
        } else if is_on_branch {
            to_sync.part("no upstream", false);
        }
        let all = found.iter().filter(|f| f.0 == "file");
        checkout.files = all.filter_map(|f| changed_file(f.1)).collect();
        checkout.more_files = files.saturating_sub(checkout.files.len() as u32);
        (checkout.added, checkout.removed) = (*added, *removed);
        checkout.has_conflicts = *conflicts > 0;
    }
    checkout.changes = changes.0;
    checkout.commits = to_sync.0;
    Some(checkout)
}

#[derive(Default)]
struct Line(Vec<LinePiece>);

impl Line {
    fn add(&mut self, text: impl Into<String>, stands_out: bool) {
        let text = text.into();
        self.0.push(LinePiece { text, stands_out });
    }

    /// With a dot between it and the part before it.
    fn part(&mut self, text: impl Into<String>, stands_out: bool) {
        if !self.0.is_empty() {
            self.add(" · ", false);
        }
        self.add(text, stands_out);
    }
}

/// As `JOIN` prints it.
fn changed_file(text: &str) -> Option<ChangedFile> {
    let [state, added, removed, path, old] = text.split('\t').collect::<Vec<_>>()[..] else {
        return None;
    };
    let has_conflict = state == "U";
    let state = match state {
        "U" => "conflict",
        "A" | "?" => "new",
        "D" => "deleted",
        "R" => "renamed",
        _ => "modified",
    };
    let count = |n: &str| n.parse().unwrap_or(0);
    let (added, removed) = (count(added), count(removed));
    Some(ChangedFile {
        path: match old {
            "" => shown(path),
            old => format!("{} → {}", shown(old), shown(path)),
        },
        state: state.into(),
        has_conflict,
        lines: lines(added, removed),
        added,
        removed,
    })
}

/// Such as "+3 −1", without what is 0.
fn lines(added: u32, removed: u32) -> Option<String> {
    let counts = [('+', added), ('−', removed)];
    let counts = counts.iter().filter(|(_, n)| *n > 0);
    let counts: Vec<_> = counts.map(|(sign, n)| format!("{sign}{n}")).collect();
    Some(counts.join(" ")).filter(|c| !c.is_empty())
}

/// A name from the host, in one line, and without what turns the direction of the text around it.
fn shown(name: &str) -> String {
    let turns = |c| matches!(c, '\u{61c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    name.replace(|c: char| c.is_control() || turns(c), "?")
}

/// The branch and the changes of the checkouts of `projects`: that of each item shown, also more than
/// once. Takes some seconds, so read it after the quick actions. Only for while the user looks. `too_large`: folders of the
/// checkouts that were too large, unless the user asked to read them again. None = no answer.
#[uniffi::export]
pub fn read_checkouts(
    ssh_folder: String,
    host: HostSettings,
    route: SshRoute,
    projects: Vec<Project>,
    too_large: Vec<String>,
) -> Option<Vec<Checkout>> {
    let wanted = wanted(&projects);
    if wanted.is_empty() {
        return Some(vec![]);
    }
    let script = script(&wanted, &too_large);
    let limit = READ_LIMIT + Duration::from_secs(CHECK_LIMIT * wanted.len() as u64);
    match run_script(&ssh_folder, &host, route, &script, limit) {
        Script::Finished { output, .. } => Some(checkouts(&wanted, &output)),
        Script::NotStarted(_) | Script::Lost(_) => None,
    }
}

/// The script itself, with real repositories.
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::test_dir::TestDir;
    use std::process::{Command, Output};
    use std::time::Instant;

    struct Host {
        dir: TestDir,
        env: Vec<(&'static str, String)>,
    }

    impl Host {
        fn new() -> Host {
            let dir = TestDir::new();
            let env = vec![
                ("HOME", dir.path("")),
                ("GIT_CONFIG_GLOBAL", dir.path("global-config")),
                ("GIT_CONFIG_NOSYSTEM", "1".into()),
            ];
            Host { dir, env }
        }

        /// With one commit: `a` and `b`, of three lines each.
        fn with_repository() -> Host {
            let host = Host::new();
            host.git("app", &["init", "-q", "-b", "main"]);
            host.write("app/a", "1\n2\n3\n");
            host.write("app/b", "1\n2\n3\n");
            host.commit("app");
            host
        }

        fn write(&self, path: &str, text: &str) {
            let path = self.dir.path(path);
            let folder = std::path::Path::new(&path).parent().unwrap();
            std::fs::create_dir_all(folder).unwrap();
            std::fs::write(path, text).unwrap();
        }

        fn run_git(&self, folder: &str, args: &[&str]) -> Output {
            std::fs::create_dir_all(self.dir.path(folder)).unwrap();
            Command::new("git")
                .args(["-C", &self.dir.path(folder)])
                .args(["-c", "user.name=x", "-c", "user.email=x@example.com"])
                .args(["-c", "protocol.file.allow=always"])
                .args(args)
                .envs(self.env.clone())
                .output()
                .unwrap()
        }

        fn git(&self, folder: &str, args: &[&str]) {
            let out = self.run_git(folder, args);
            assert!(out.status.success(), "{args:?} {out:?}");
        }

        /// With the folder as its message: otherwise, two in the same second can be the same commit.
        fn commit(&self, folder: &str) {
            self.git(folder, &["add", "-A"]);
            self.git(folder, &["commit", "-q", "--allow-empty", "-m", folder]);
        }

        /// The main checkout of `app` and these worktrees of it, each a name and a folder.
        fn read(&self, worktrees: &[(&str, &str)], too_large: &[String]) -> Vec<Checkout> {
            let worktree = |(name, folder): &(&str, &str)| Wanted {
                project: self.dir.path("app"),
                worktree: Some(name.to_string()),
                folder: self.dir.path(folder),
            };
            let mut wanted = vec![Wanted {
                project: self.dir.path("app"),
                worktree: None,
                folder: self.dir.path("app"),
            }];
            wanted.extend(worktrees.iter().map(worktree));
            let script = script(&wanted, too_large);
            let out = Command::new("sh")
                .args(["-c", &format!("main() {{\n{script}\n}}\nmain")])
                .envs(self.env.clone())
                .output()
                .unwrap();
            assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
            checkouts(&wanted, &String::from_utf8_lossy(&out.stdout))
        }

        fn app(&self) -> Checkout {
            self.read(&[], &[]).remove(0)
        }

        fn line(&self) -> String {
            line(&self.app())
        }

        /// A command that leaves a trace if anything runs it.
        fn trap(&self) -> String {
            let text = "touch \"$(dirname \"$0\")/ran\"; cat";
            quote(&self.dir.script("trap", text))
        }

        fn trap_ran(&self) -> bool {
            std::fs::remove_file(self.dir.path("ran")).is_ok()
        }
    }

    fn line(checkout: &Checkout) -> String {
        let text = |pieces: &[LinePiece]| pieces.iter().map(|p| p.text.as_str()).collect();
        let worktree = checkout.worktree.iter().map(|w| format!("worktree {w}"));
        let mut parts: Vec<String> = worktree.chain(checkout.branch.clone()).collect();
        parts.extend([text(&checkout.changes), text(&checkout.commits)]);
        parts.retain(|p| !p.is_empty());
        parts.join(" · ")
    }

    /// What stands out beside its branch.
    fn outstanding(checkout: &Checkout) -> Vec<&str> {
        let pieces = checkout.changes.iter().chain(&checkout.commits);
        let pieces = pieces.filter(|p| p.stands_out);
        pieces.map(|p| p.text.as_str()).collect()
    }

    /// Each as "modified a +1 −1".
    fn files(checkout: &Checkout) -> Vec<String> {
        let text = |f: &ChangedFile| {
            let lines = f.lines.iter().map(|l| format!(" {l}"));
            format!("{} {}{}", f.state, f.path, lines.collect::<String>())
        };
        checkout.files.iter().map(text).collect()
    }

    #[test]
    fn changes_are_the_files_on_disk_compared_with_the_last_commit() {
        let host = Host::with_repository();
        host.write("app/.gitignore", "ignored\n");
        for name in ["gone", "old name", "back", "touched"] {
            host.write(&format!("app/{name}"), &format!("{name}\n2\n3\n4\n"));
        }
        host.write("app/binary", "x\0y");
        host.commit("app");
        assert_eq!(host.line(), "main · no changes · no upstream");

        host.write("app/a", "1\n2\nthree\nfour\n");
        host.git("app", &["add", "a"]);
        host.write("app/a", "1\n2\nthree\n");
        host.write("app/back", "staged\n");
        host.git("app", &["add", "back"]);
        host.write("app/back", "back\n2\n3\n4\n");
        host.git("app", &["rm", "-q", "gone"]);
        host.git("app", &["mv", "old name", "new name"]);
        host.write("app/staged", "1\n");
        host.git("app", &["add", "staged"]);
        host.write("app/binary", "x\0z");
        host.write("app/folder/ünï\tcode\n", "1\n");
        host.write("app/ignored", "1\n");
        host.write("app/touched", "touched\n2\n3\n4\n");
        let app = host.app();
        assert_eq!(line(&app), "main · 6 files +2 −5 · no upstream");
        assert_eq!(outstanding(&app), ["6 files"]);
        assert_eq!((app.added, app.removed), (2, 5));
        let expected = [
            "modified a +1 −1",
            "modified binary",
            "deleted gone −4",
            "renamed old name → new name",
            "new staged +1",
            "new folder/ünï?code?",
        ];
        assert_eq!(files(&app), expected);
        assert!(!app.has_conflicts && app.more_files == 0);
    }

    #[test]
    fn a_file_name_cannot_pass_for_something_else() {
        let host = Host::with_repository();
        let odd = [
            "done",
            "u UU x",
            "? x",
            ":100644 1 2 3 M",
            "x\ndone\ntotal\t9\t9\t9\t9",
            "x\nended\t124",
            "# branch.ab +1 -1",
            "$(touch ran)`x`'\"",
        ];
        for name in odd {
            host.write(&format!("app/{name}"), "1\n");
        }
        assert_eq!(host.line(), "main · 8 files · no upstream");
        host.git("app", &["add", "-A"]);
        assert_eq!(host.line(), "main · 8 files +8 · no upstream");
        host.commit("app");
        for name in odd {
            host.write(&format!("app/{name}"), "1\n2\n");
        }
        assert_eq!(host.line(), "main · 8 files +8 · no upstream");
    }

    #[test]
    fn shows_fifty_files_and_counts_the_others() {
        let host = Host::with_repository();
        for n in 0..62 {
            host.write(&format!("app/new/{n}"), "1\n");
        }
        let app = host.app();
        assert_eq!(line(&app), "main · 62 files · no upstream");
        assert_eq!((app.files.len(), app.more_files), (50, 12));
    }

    #[test]
    fn commits_are_counted_against_the_upstream_as_of_the_last_fetch() {
        let host = Host::with_repository();
        host.git("", &["clone", "-q", "app", "other"]);
        host.git("", &["clone", "-q", "app", "origin"]);
        host.git(
            "app",
            &["remote", "add", "origin", &host.dir.path("origin")],
        );
        host.git("app", &["fetch", "-q"]);
        host.git("app", &["branch", "-q", "-u", "origin/main"]);
        let app = host.app();
        assert_eq!(line(&app), "main · no changes");
        assert!(app.help.is_some());
        host.commit("app");
        host.commit("app");
        assert_eq!(host.line(), "main · no changes · 2 to push");
        host.commit("origin");
        assert_eq!(host.line(), "main · no changes · 2 to push");
        host.git("app", &["fetch", "-q"]);
        assert_eq!(host.line(), "main · no changes · 2 to push, 1 to pull");
        assert_eq!(outstanding(&host.app()), ["2 to push"]);
        host.git("app", &["config", "status.aheadBehind", "false"]);
        assert_eq!(host.line(), "main · no changes · 2 to push, 1 to pull");
    }

    #[test]
    fn a_detached_head_shows_its_commit_and_an_empty_repository_says_so() {
        let host = Host::with_repository();
        host.git("app", &["checkout", "-q", "--detach"]);
        let commit = host.run_git("app", &["rev-parse", "HEAD"]).stdout;
        let commit = String::from_utf8(commit[..7].to_vec()).unwrap();
        assert_eq!(host.line(), format!("{commit} · no changes"));

        let host = Host::new();
        host.git("app", &["init", "-q", "-b", "main"]);
        host.write("app/new", "1\n");
        assert_eq!(host.line(), "main · no commits yet");
    }

    #[test]
    fn a_conflict_marks_its_checkout() {
        let host = Host::with_repository();
        host.git("app", &["checkout", "-q", "-b", "other"]);
        host.write("app/a", "other\n");
        host.write("app/b", "other\n");
        host.commit("app");
        host.git("app", &["checkout", "-q", "main"]);
        host.write("app/a", "main\n");
        host.git("app", &["rm", "-q", "b"]);
        host.commit("app");
        assert!(!host.run_git("app", &["merge", "other"]).status.success());
        let app = host.app();
        assert!(app.has_conflicts);
        assert_eq!(line(&app), "main · 2 files · 2 conflicts · no upstream");
        assert!(app.files.iter().all(|f| f.has_conflict));
        let mut files = files(&app);
        files.sort();
        assert_eq!(files, ["conflict a", "conflict b"]);
    }

    #[test]
    fn each_worktree_has_its_own_line() {
        let host = Host::with_repository();
        let add = ["worktree", "add", "-q", "-b", "fix/wake"];
        host.git("app", &[&add[..], &["../trees/fix-wake"]].concat());
        host.write("trees/fix-wake/a", "1\n");
        let trees = [("fix-wake", "trees/fix-wake"), ("gone", "trees/gone")];
        let found = host.read(&trees, &[]);
        let lines: Vec<_> = found.iter().map(line).collect();
        let expected = [
            "main · no changes · no upstream",
            "worktree fix-wake · fix/wake · 1 file −2 · no upstream",
        ];
        assert_eq!(lines, expected);
        assert_eq!(found[1].folder, host.dir.path("trees/fix-wake"));

        // Made in a dev container, where the repository has another path.
        host.write(
            "trees/fix-wake/.git",
            "gitdir: /workspaces/app/.git/worktrees/fix-wake\n",
        );
        let expected = "worktree fix-wake · fix/wake · not checked: made in a dev container";
        assert_eq!(line(&host.read(&trees, &[])[1]), expected);
    }

    #[test]
    fn a_bare_repository_and_a_plain_folder_have_no_main_checkout() {
        let host = Host::new();
        std::fs::create_dir(host.dir.path("app")).unwrap();
        assert!(host.read(&[], &[]).is_empty());
        host.git("app", &["init", "-q", "--bare", ".bare"]);
        assert!(host.read(&[], &[]).is_empty());
        host.write("app/.git", "gitdir: ./.bare\n");
        assert!(host.read(&[], &[]).is_empty());
    }

    #[test]
    fn a_submodule_counts_only_if_it_is_at_another_commit() {
        let host = Host::with_repository();
        host.git("", &["clone", "-q", "app", "lib"]);
        let lib = host.dir.path("lib");
        host.git("app", &["submodule", "add", "-q", &lib, "lib"]);
        host.commit("app");
        host.write("app/lib/a", "changed\n");
        host.write("app/lib/new", "new\n");
        // Its own config must not run anything either.
        let trap = host.trap();
        host.write("app/lib/.gitattributes", "* filter=x\n");
        host.git("app/lib", &["config", "filter.x.clean", &trap]);
        host.git("app/lib", &["config", "core.fsmonitor", &trap]);
        assert_eq!(host.line(), "main · no changes · no upstream");
        assert!(!host.trap_ran());
        host.git("app/lib", &["config", "--unset", "filter.x.clean"]);
        host.commit("app/lib");
        host.trap_ran();
        assert_eq!(files(&host.app()), ["modified lib +1 −1"]);
        assert!(!host.trap_ran());
    }

    #[test]
    fn nothing_from_the_config_of_a_repository_runs() {
        let host = Host::with_repository();
        host.write("app/.gitattributes", "a filter=x diff=x\nb filter=y\n");
        host.commit("app");
        host.git("app", &["worktree", "add", "-q", "../tree"]);
        host.write("app/c", "1\n");
        host.write("app/a", "1\n");
        host.write("tree/b", "1\n");
        let trap = host.trap();
        host.git("app", &["config", "extensions.worktreeConfig", "true"]);
        let included = host.dir.path("included");
        host.git("app", &["config", "include.path", &included]);
        for (file, key, value) in [
            ("--local", "core.fsmonitor", &trap),
            ("--local", "core.pager", &trap),
            ("--local", "diff.external", &trap),
            ("--local", "diff.x.command", &trap),
            ("--local", "diff.x.textconv", &trap),
            ("--local", "filter.x.clean", &trap),
            ("--local", "filter.x.required", &"true".into()),
            ("--worktree", "filter.y.process", &trap),
            ("--local", "hook.x.command", &trap),
            ("--local", "hook.x.event", &"post-index-change".into()),
        ] {
            let folder = if file == "--worktree" { "tree" } else { "app" };
            host.git(folder, &["config", file, key, value]);
        }
        host.write("included", &format!("[filter \"z\"]\nclean = \"{trap}\"\n"));
        host.write(
            "app/.git/hooks/post-index-change",
            &format!("#!/bin/sh\n{trap}\n"),
        );
        let hook = host.dir.path("app/.git/hooks/post-index-change");
        let run = std::os::unix::fs::PermissionsExt::from_mode(0o755);
        std::fs::set_permissions(hook, run).unwrap();
        host.trap_ran();

        let index = || std::fs::read(host.dir.path("app/.git/index")).unwrap();
        let before = index();
        let found = host.read(&[("tree", "tree")], &[]);
        assert!(!host.trap_ran());
        assert!(before == index(), "the index was written");
        let filter = "not checked: a changed file uses a filter, such as Git LFS";
        assert_eq!(line(&found[0]), format!("main · {filter}"));
        assert_eq!(line(&found[1]), format!("worktree tree · tree · {filter}"));

        // Also while it compares the files: here, no changed one has a filter. Git would note in the index
        // that `a` was only touched, and then run the hooks.
        host.write("app/a", "1\n2\n3\n");
        host.write("app/.gitattributes", "a diff=x\n* text\n");
        let touched = std::fs::File::options()
            .write(true)
            .open(host.dir.path("app/a"))
            .unwrap();
        touched
            .set_modified(std::time::SystemTime::UNIX_EPOCH)
            .unwrap();
        let before = index();
        let app = host.app();
        assert!(!host.trap_ran());
        assert!(before == index(), "the index was written");
        assert_eq!(files(&app), ["modified .gitattributes +2 −2", "new c"]);

        // The traps work.
        host.run_git("app", &["status"]);
        assert!(host.trap_ran());
    }

    #[test]
    fn a_filter_with_a_name_that_cannot_be_turned_off_safely_stops_git() {
        for (name, has_other) in [("x=y", false), ("", false), ("", true)] {
            for key in ["clean", "process"] {
                let host = Host::with_repository();
                host.write("app/a", "1\n");
                host.write("app/.git/info/attributes", &format!("a filter={name}\n"));
                let trap = host.trap();
                let config = format!("[filter \"{name}\"]\n{key} = \"{trap}\"\n");
                host.write("included", &config);
                let included = host.dir.path("included");
                host.git("app", &["config", "include.path", &included]);
                if has_other {
                    host.git("app", &["config", "filter.lfs.clean", "cat"]);
                }
                let line = "main · not checked: its Git config could run a program";
                assert_eq!(host.line(), line, "{name:?} {key}");
                assert!(!host.trap_ran(), "{name:?} {key}");
                host.run_git("app", &["status"]);
                host.run_git("app", &["diff"]);
                assert!(host.trap_ran(), "{name:?} {key}");
            }
        }
    }

    #[test]
    fn a_repository_that_keeps_its_refs_in_a_table_shows_its_branch_or_commit() {
        let host = Host::new();
        let init = ["init", "-q", "-b", "main", "--ref-format=reftable"];
        // Git before 2.45 does not know it.
        if !host.run_git("app", &init).status.success() {
            return;
        }
        assert_eq!(host.line(), "main · no commits yet");
        host.commit("app");
        assert_eq!(host.line(), "main · no changes · no upstream");
        host.git("app", &["checkout", "-q", "--detach"]);
        let commit = host.run_git("app", &["rev-parse", "HEAD"]).stdout;
        let commit = String::from_utf8(commit[..7].to_vec()).unwrap();
        assert_eq!(host.line(), format!("{commit} · no changes"));
    }

    #[test]
    fn a_repository_without_its_last_commit_is_broken_not_empty() {
        let host = Host::with_repository();
        let gone = "1234567890123456789012345678901234567890\n";
        host.write("app/.git/refs/heads/main", gone);
        assert_eq!(host.line(), "main · not checked: Git cannot read it");
    }

    #[test]
    fn a_name_cannot_turn_the_direction_of_the_text() {
        assert_eq!(shown("a\u{202e}b\u{2066}c\td é"), "a?b?c?d é");
    }

    #[test]
    fn a_partial_clone_fetches_nothing() {
        let host = Host::with_repository();
        host.git("app", &["config", "uploadpack.allowFilter", "true"]);
        let from = format!("file://{}", host.dir.path("app").replace(' ', "%20"));
        let clone = ["clone", "-q", "--filter=blob:none", "--no-checkout", &from];
        host.git("", &[&clone[..], &["partial"]].concat());
        std::fs::rename(host.dir.path("app"), host.dir.path("first")).unwrap();
        std::fs::rename(host.dir.path("partial"), host.dir.path("app")).unwrap();
        let trap = host.trap();
        host.git(
            "app",
            &["config", "core.sshCommand", &format!("{trap} </dev/null")],
        );
        host.git("app", &["config", "remote.origin.url", "ssh://x/y"]);
        host.git("app", &["read-tree", "HEAD"]);
        host.write("app/a", "changed\n");
        host.trap_ran();
        assert_eq!(host.line(), "main · not checked: Git cannot read it");
        assert!(!host.trap_ran());
        host.run_git("app", &["diff", "HEAD"]);
        assert!(host.trap_ran());
    }

    #[test]
    fn a_repository_of_another_user_shows_only_its_branch() {
        let mut host = Host::with_repository();
        host.env
            .push(("GIT_TEST_ASSUME_DIFFERENT_OWNER", "1".into()));
        let line = "main · not checked: it belongs to another user";
        assert_eq!(host.line(), line);
    }

    /// Only these programs are in the PATH, and those with a text are fake.
    fn with_programs(host: &mut Host, fake: &[(&str, &str)]) {
        let real = [
            "sh", "git", "perl", "head", "sed", "sort", "awk", "tr", "grep", "uname",
        ];
        for name in real.iter().filter(|n| !fake.iter().any(|(f, _)| f == *n)) {
            let which = Command::new("sh")
                .args(["-c", &format!("command -v {name}")])
                .output();
            let path = String::from_utf8(which.unwrap().stdout).unwrap();
            std::fs::create_dir_all(host.dir.path("bin")).unwrap();
            let link = host.dir.path(&format!("bin/{name}"));
            std::os::unix::fs::symlink(path.trim(), link).unwrap();
        }
        for (name, text) in fake {
            host.dir.script(&format!("bin/{name}"), text);
        }
        host.env.push(("PATH", host.dir.path("bin")));
        host.env.push(("SHELL", "/bin/false".into()));
    }

    #[test]
    fn one_that_takes_too_long_shows_its_branch_and_is_not_tried_again() {
        let mut host = Host::with_repository();
        // Git waits for someone to write to it.
        let pipe = host.dir.path("app/.gitignore");
        let made = Command::new("mkfifo").arg(&pipe).status().unwrap();
        assert!(made.success());
        for has_timeout in [true, false] {
            if !has_timeout {
                with_programs(&mut host, &[]);
            }
            let began = Instant::now();
            let app = host.app();
            assert!(began.elapsed() < Duration::from_secs(CHECK_LIMIT + 3));
            assert_eq!(line(&app), "main · too large to check", "{has_timeout}");
            assert!(app.is_too_large);
        }
        let began = Instant::now();
        let app = host.read(&[], &[host.dir.path("app")]).remove(0);
        assert!(began.elapsed() < Duration::from_secs(CHECK_LIMIT));
        assert_eq!(line(&app), "main · too large to check");
        assert!(app.is_too_large);
        std::fs::remove_file(pipe).unwrap();
        // Without `timeout`, as on a Mac.
        assert_eq!(host.line(), "main · no changes · no upstream");
    }

    #[test]
    fn a_mac_without_the_command_line_tools_never_runs_its_git() {
        // Only where the script finds the same one as on a Mac.
        let exists = |path: &str| std::path::Path::new(path).exists();
        if !exists("/usr/bin/git") || exists("/usr/local/bin/git") {
            return;
        }
        let mut host = Host::with_repository();
        with_programs(&mut host, &[("uname", "echo Darwin")]);
        std::fs::remove_file(host.dir.path("bin/git")).unwrap();
        assert_eq!(host.line(), "main · Git not found on this host");
        // With them, the real one, not the one that can open a dialog.
        let tools = host.dir.path("tools");
        host.dir
            .script("bin/xcode-select", &format!("echo '{tools}'"));
        std::fs::create_dir_all(format!("{tools}/usr/bin")).unwrap();
        host.dir.script(
            "tools/usr/bin/git",
            ": >\"$HOME/ran\"; exec /usr/bin/git \"$@\"",
        );
        assert_eq!(host.line(), "main · no changes · no upstream");
        assert!(host.trap_ran());
    }

    #[test]
    fn asks_for_the_main_checkout_and_the_worktrees_that_show() {
        let project = |folder: &str, worktree: Option<&str>| Project {
            folder: folder.into(),
            name: "x".into(),
            worktree: worktree.map(Into::into),
            worktree_folder: worktree.map(|w| format!("/trees/{w}")),
        };
        let projects = [
            project("/home/me/app", Some("b")),
            project("/home/me/app", None),
            project("/home/me/app", Some("a")),
            project("/home/me/app", Some("a")),
            project("relative", None),
        ];
        let folders: Vec<_> = wanted(&projects).into_iter().map(|w| w.folder).collect();
        assert_eq!(folders, ["/home/me/app", "/trees/a", "/trees/b"]);
    }
}
