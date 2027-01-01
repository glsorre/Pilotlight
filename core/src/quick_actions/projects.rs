//! The project of each item: the Git repository around its folder, with its worktrees, or else a
//! project folder from Settings. It only groups what belongs together, and allows nothing: which tasks
//! may run is decided by the project folders alone.
//!
//! The script reads only `.git` files and `commondir`, going up from folders that items report. It never
//! searches the disk, and runs no Git: `checkouts.rs` does, for what the overview shows.

use super::{project_folders, quote, QuickActionContent, QuickActionItem, QuickActionSection};
use crate::ssh::Script;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Mutex;

/// What groups items of all sections.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Project {
    /// On the host, without links. The same for all items of a project, and different for each project.
    pub folder: String,
    /// For the user. With its parent folder if another project has the same name.
    pub name: String,
    /// For the user: the name of the linked worktree that the item is in.
    pub worktree: Option<String>,
    /// On the host: the folder of that worktree.
    pub worktree_folder: Option<String>,
}

/// Folders on the host that say which project an item belongs to, as they were reported.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum ItemFolders {
    /// The first one that is in a project counts. Can be empty.
    First(Vec<String>),
    /// All must be in the same project.
    Same(Vec<String>),
}

impl ItemFolders {
    /// Nothing says it.
    pub(super) const NONE: ItemFolders = ItemFolders::First(vec![]);

    pub(super) fn all(&self) -> &[String] {
        match self {
            ItemFolders::First(folders) | ItemFolders::Same(folders) => folders,
        }
    }
}

fn items(sections: &[QuickActionSection]) -> impl Iterator<Item = &QuickActionItem> {
    sections.iter().flat_map(|s| match &s.content {
        QuickActionContent::Items(items) => items.as_slice(),
        QuickActionContent::Unavailable(_) => &[],
    })
}

fn items_mut(sections: &mut [QuickActionSection]) -> impl Iterator<Item = &mut QuickActionItem> {
    sections.iter_mut().flat_map(|s| match &mut s.content {
        QuickActionContent::Items(items) => items.as_mut_slice(),
        QuickActionContent::Unavailable(_) => &mut [],
    })
}

/// Each folder that `sections` report, once and in a fixed order: the script names them by number.
fn reported(sections: &[QuickActionSection]) -> Vec<&str> {
    let folders = items(sections).flat_map(|i| i.folders.all());
    let folders = folders.map(String::as_str);
    let is_fine = |f: &&str| f.starts_with('/') && !f.contains(char::is_control);
    let folders: BTreeSet<_> = folders.filter(is_fine).collect();
    folders.into_iter().collect()
}

/// For the host, after the lists. None = there is nothing to look up. Only reads.
pub(super) fn script(sections: &[QuickActionSection], approved: &[String]) -> Option<String> {
    let mut calls = String::new();
    for (number, folder) in reported(sections).iter().enumerate() {
        calls += &format!("look {number} {}\n", quote(folder));
    }
    if calls.is_empty() {
        return None;
    }
    let globs: Vec<_> = approved.iter().map(|f| project_folders::glob(f)).collect();
    let approved = match globs.is_empty() {
        true => String::new(),
        false => format!(
            "for folder in {}; do approved \"$folder\"; done",
            globs.join(" ")
        ),
    };
    Some(format!("{LOOK}\n{approved}\n{calls}return 0"))
}

/// `sh`: `approved FOLDER` prints `approved<tab>FOLDER`. `look NUMBER FOLDER` prints the folder, the one
/// with the nearest `.git`, the shared Git folder if that is a linked worktree, and the folder of the
/// worktree. All without links, and with nothing for what there is not.
const LOOK: &str = r#"newline='
'
tab=$(printf '\t')
real_home=$(cd "$HOME" 2>/dev/null && pwd -P)
printf 'home\t%s\n' "$real_home"

is_fine() { case "$1" in *"$newline"* | *"$tab"*) return 1 ;; esac; }

approved() { (
  cd "$1" 2>/dev/null || exit
  real=$(pwd -P)
  is_fine "$real" && printf 'approved\t%s\n' "$real"
) }

look() { (
  cd "$2" 2>/dev/null || exit
  real=$(pwd -P)
  around=$real common='' worktree=''
  while :; do
    if [ -d "$around/.git" ]; then break; fi
    if [ -f "$around/.git" ]; then
      git=$(sed -n '1s/^gitdir: //p' "$around/.git" 2>/dev/null)
      case "$git" in /*) ;; *) git=$around/$git ;; esac
      if [ -f "$git/commondir" ]; then
        worktree=$around
        common=$(cat "$git/commondir" 2>/dev/null)
        case "$common" in /*) ;; *) common=$git/$common ;; esac
        common=$(cd "$common" 2>/dev/null && pwd -P)
        break
      fi
      # Made in a dev container, where the repository has another path. It is often further up.
      case "$git" in
        */worktrees/*) if [ ! -e "$git" ]; then worktree=$around; else break; fi ;;
        *) break ;;
      esac
    fi
    if [ -z "$around" ]; then break; fi
    around=${around%/*}
  done
  is_fine "$real$around$common$worktree" || exit
  printf 'folder\t%s\t%s\t%s\t%s\t%s\n' "$1" "$real" "$around" "$common" "$worktree"
) }
"#;

/// By host id: the last script that ran, and its output.
static LAST: Mutex<BTreeMap<String, (String, String)>> = Mutex::new(BTreeMap::new());

/// The output of `script`. If the connection fails now, the last one for the same folders: otherwise all
/// items would leave their projects for a moment.
pub(super) fn answer(host: &str, script: &str, ended: Script) -> Option<String> {
    let mut last = LAST.lock().unwrap();
    if let Script::Finished { output, .. } = ended {
        last.insert(host.into(), (script.into(), output.clone()));
        return Some(output);
    }
    let (asked, output) = last.get(host)?;
    (asked == script).then(|| output.clone())
}

/// Sets the project of each item, from the output of `script` for the same `sections`.
pub(super) fn find(sections: &mut [QuickActionSection], output: &str) {
    let (mut home, mut approved, mut found) = ("", Vec::new(), HashMap::new());
    let folders = reported(sections);
    for line in output.lines() {
        match line.split('\t').collect::<Vec<_>>()[..] {
            ["home", path] => home = path,
            ["approved", path] => approved.push(path),
            ["folder", number, real, around, common, worktree] => {
                let folder = number.parse().ok().and_then(|n: usize| folders.get(n));
                let project = project(real, (around, common, worktree), &approved, home);
                if let Some((folder, project)) = folder.zip(project) {
                    found.insert(folder.to_string(), project);
                }
            }
            _ => {}
        }
    }
    let all: BTreeSet<_> = found.values().map(|p| p.folder.clone()).collect();
    let names = names(&all);
    for project in found.values_mut() {
        project.name = names[&project.folder].clone();
    }
    for item in items_mut(sections) {
        item.project = match &item.folders {
            ItemFolders::First(folders) => folders.iter().find_map(|f| found.get(f)).cloned(),
            ItemFolders::Same(folders) => same(folders.iter().map(|f| found.get(f))),
        };
    }
}

fn same<'a>(mut projects: impl Iterator<Item = Option<&'a Project>>) -> Option<Project> {
    let mut first = projects.next()??.clone();
    for project in projects {
        let project = project.filter(|p| p.folder == first.folder)?;
        if project.worktree_folder != first.worktree_folder {
            first.worktree = None;
            first.worktree_folder = None;
        }
    }
    Some(first)
}

/// `git`: as from `look`. The name comes later.
fn project(real: &str, git: (&str, &str, &str), approved: &[&str], home: &str) -> Option<Project> {
    let (around, common, worktree) = git;
    let is_around = |folder: &str| {
        let rest = real.strip_prefix(folder.trim_end_matches('/'));
        rest.is_some_and(|r| r.is_empty() || r.starts_with('/'))
    };
    let is_project = |f: &&str| !f.is_empty() && *f != home;
    // The Git folder of a submodule is in that of the repository around it, by the path of the submodule.
    let submodule = common.split_once("/.git/modules/");
    let submodule =
        submodule.map(|(around, path)| format!("{around}/{}", path.replace("/modules/", "/")));
    let common = submodule.as_deref().unwrap_or(common);
    let repository = match common.rsplit_once('/') {
        // A bare repository next to its worktrees is often hidden, such as `.bare`.
        Some((parent, name)) if name.starts_with('.') && submodule.is_none() => parent,
        Some(_) => common,
        None => around,
    };
    let repository = Some(repository).filter(is_project);
    let is_repository = repository.is_some();
    let outside = || {
        let around = approved.iter().copied().filter(|f| is_around(f));
        around.filter(is_project).max_by_key(|f| f.len())
    };
    let folder = repository.or_else(outside)?;
    let worktree = Some(worktree).filter(|w| is_repository && !w.is_empty());
    Some(Project {
        folder: folder.into(),
        name: String::new(),
        worktree: worktree.map(|w| w.rsplit('/').next().unwrap_or(w).into()),
        worktree_folder: worktree.map(Into::into),
    })
}

/// For the user, by folder: the last part of it, and as many before as tell it from the others.
fn names(folders: &BTreeSet<String>) -> BTreeMap<String, String> {
    let name = |folder: &str, parts: usize| {
        let all: Vec<_> = folder.split('/').filter(|p| !p.is_empty()).collect();
        let last = all[all.len().saturating_sub(parts)..].join("/");
        match last.strip_suffix(".git") {
            Some(bare) if !bare.is_empty() && !bare.ends_with('/') => bare.into(),
            _ => last,
        }
    };
    let own = |folder: &String| {
        let is_only = |parts: &usize| {
            let others = folders.iter().filter(|f| *f != folder);
            !others
                .into_iter()
                .any(|f| name(f, *parts) == name(folder, *parts))
        };
        let most = folder.split('/').count();
        let parts = (1..=most).find(is_only).unwrap_or(most);
        (folder.clone(), name(folder, parts))
    };
    folders.iter().map(own).collect()
}

/// The script itself, with real folders and repositories.
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::super::QuickActionTone;
    use super::*;
    use crate::test_dir::TestDir;
    use std::process::Command;

    struct Host {
        dir: TestDir,
        approved: Vec<String>,
    }

    impl Host {
        fn new(approved: &[&str]) -> Host {
            Host {
                dir: TestDir::new(),
                approved: approved.iter().map(|f| f.to_string()).collect(),
            }
        }

        fn folder(&self, name: &str) -> String {
            let path = self.dir.path(name);
            std::fs::create_dir_all(&path).unwrap();
            path
        }

        fn git(&self, folder: &str, args: &[&str]) {
            let out = Command::new("git")
                .args(["-C", &self.folder(folder)])
                .args(["-c", "user.name=x", "-c", "user.email=x@example.com"])
                .args(["-c", "protocol.file.allow=always"])
                .args(args)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
        }

        fn repository(&self, folder: &str) {
            self.git(folder, &["init", "-q"]);
            self.git(folder, &["commit", "-q", "--allow-empty", "-m", "x"]);
        }

        /// The project of an item with each of these.
        fn projects(&self, folders: Vec<ItemFolders>) -> Vec<Option<Project>> {
            let item = |folders| QuickActionItem {
                id: String::new(),
                lasting_key: None,
                label: String::new(),
                state: String::new(),
                tone: QuickActionTone::Quiet,
                detail: String::new(),
                command: None,
                group: None,
                place: None,
                inside_of: None,
                folders,
                project: None,
                kind: None,
                needs_user: false,
                panel_detail: None,
                listens: false,
                is_active: false,
                actions: vec![],
            };
            let mut sections = [QuickActionSection {
                title: "Tasks".into(),
                content: QuickActionContent::Items(folders.into_iter().map(item).collect()),
            }];
            let script = script(&sections, &self.approved).unwrap();
            let out = Command::new("sh")
                .args(["-c", &format!("main() {{\n{script}\n}}\nmain")])
                .env("HOME", self.dir.path(""))
                .output()
                .unwrap();
            assert!(out.status.success() && out.stderr.is_empty(), "{out:?}");
            find(&mut sections, &String::from_utf8(out.stdout).unwrap());
            items(&sections).map(|i| i.project.clone()).collect()
        }

        /// Its name, its worktree and its folder, from that of the host's home.
        fn project(&self, folder: &str) -> Option<(String, Option<String>, String)> {
            let folders = ItemFolders::First(vec![self.dir.path(folder)]);
            let found = self.projects(vec![folders]).remove(0)?;
            let home = self.dir.path("");
            let folder = found.folder.strip_prefix(&home).unwrap_or(&found.folder);
            Some((found.name, found.worktree, folder.into()))
        }
    }

    fn found(
        name: &str,
        worktree: Option<&str>,
        folder: &str,
    ) -> Option<(String, Option<String>, String)> {
        Some((name.into(), worktree.map(Into::into), folder.into()))
    }

    #[test]
    fn a_folder_belongs_to_the_repository_around_it_approved_or_not() {
        let host = Host::new(&["~/code/app/web"]);
        host.repository("code/app");
        host.folder("code/app/web/src");
        let app = found("app", None, "code/app");
        for folder in ["code/app", "code/app/web", "code/app/web/src"] {
            assert_eq!(host.project(folder), app, "{folder}");
        }
        std::os::unix::fs::symlink(host.dir.path("code/app/web"), host.dir.path("link")).unwrap();
        assert_eq!(host.project("link"), app);
        assert_eq!(host.project("code/gone"), None);
    }

    #[test]
    fn a_worktree_belongs_to_its_main_repository() {
        let host = Host::new(&[]);
        host.repository("code/app");
        let elsewhere = host.dir.path("trees/fix 1");
        for path in [".claude/worktrees/idea", &elsewhere] {
            host.git("code/app", &["worktree", "add", "-q", "--detach", path]);
        }
        let inside = found("app", Some("idea"), "code/app");
        assert_eq!(host.project("code/app/.claude/worktrees/idea"), inside);
        host.folder("trees/fix 1/src");
        let outside = found("app", Some("fix 1"), "code/app");
        assert_eq!(host.project("trees/fix 1/src"), outside);

        // Made in a dev container: its `.git` names a path that is not on the host.
        let git = host.dir.path("code/app/.claude/worktrees/idea/.git");
        std::fs::write(git, "gitdir: /workspaces/none/.git/worktrees/idea\n").unwrap();
        assert_eq!(host.project("code/app/.claude/worktrees/idea"), inside);
    }

    #[test]
    fn the_worktrees_of_a_bare_repository_are_one_project() {
        let host = Host::new(&[]);
        host.repository("first");
        for (bare, tree, name, folder) in [
            ("code/app/.bare", "code/app/main", "app", "code/app"),
            ("code/api.git", "code/api-main", "api", "code/api.git"),
        ] {
            let (from, to) = (host.dir.path("first"), host.dir.path(bare));
            host.git("code", &["clone", "-q", "--bare", &from, &to]);
            let path = host.dir.path(tree);
            host.git(bare, &["worktree", "add", "-q", "--detach", &path]);
            let worktree = tree.rsplit('/').next();
            assert_eq!(host.project(tree), found(name, worktree, folder));
        }
    }

    #[test]
    fn a_clone_and_a_submodule_are_projects_of_their_own() {
        let host = Host::new(&[]);
        host.repository("code/app");
        host.repository("code/lib");
        let lib = host.dir.path("code/lib");
        host.git("code/app", &["submodule", "add", "-q", &lib, "vendor/lib"]);
        host.git("code", &["clone", "-q", &lib, "lib2"]);
        let submodule = found("lib", None, "code/app/vendor/lib");
        assert_eq!(host.project("code/app/vendor/lib"), submodule);
        assert_eq!(host.project("code/lib2"), found("lib2", None, "code/lib2"));
    }

    #[test]
    fn a_worktree_of_a_submodule_belongs_to_the_submodule() {
        let host = Host::new(&[]);
        host.repository("app");
        host.repository("lib");
        let lib = host.dir.path("lib");
        host.git("app", &["submodule", "add", "-q", &lib, "vendor/lib"]);
        let tree = host.dir.path("fix");
        let add = ["worktree", "add", "-q", "--detach", &tree];
        host.git("app/vendor/lib", &add);
        assert_eq!(
            host.project("fix"),
            found("lib", Some("fix"), "app/vendor/lib")
        );
    }

    #[test]
    fn a_failed_look_up_uses_the_last_answer_to_the_same_question() {
        let done = |text: &str| Script::Finished {
            success: true,
            output: text.into(),
        };
        let lost = || Script::Lost("gone".into());
        assert_eq!(answer("test host", "a", lost()), None);
        assert_eq!(answer("test host", "a", done("1")).as_deref(), Some("1"));
        assert_eq!(answer("test host", "a", lost()).as_deref(), Some("1"));
        // Other folders, or another host.
        assert_eq!(answer("test host", "b", lost()), None);
        assert_eq!(answer("test host 2", "a", lost()), None);
    }

    #[test]
    fn outside_a_repository_the_innermost_project_folder_counts_but_never_the_home_folder() {
        let host = Host::new(&["~/notes", "~/notes/*"]);
        host.folder("notes/2026/may");
        host.folder("notes-old");
        let inner = found("2026", None, "notes/2026");
        for with_repository_in_home in [false, true] {
            if with_repository_in_home {
                host.repository("");
            }
            assert_eq!(host.project("notes/2026/may"), inner);
            assert_eq!(host.project("notes"), found("notes", None, "notes"));
            assert_eq!(host.project("notes-old"), None);
            assert_eq!(host.project(""), None);
        }
        let mut host = host;
        host.approved = vec![host.dir.path("").trim_end_matches('/').into()];
        assert_eq!(host.project("notes-old"), None);
    }

    #[test]
    fn a_stack_needs_one_project_and_a_session_takes_the_first() {
        use ItemFolders::{First, Same};
        let host = Host::new(&[]);
        host.repository("app");
        host.repository("api");
        let path = |name: &str| host.dir.path(name);
        host.folder("app/docker");
        let projects = host.projects(vec![
            Same(vec![path("app/docker"), path("app")]),
            Same(vec![path("app"), path("api")]),
            Same(vec![path("app"), path("gone")]),
            Same(vec![]),
            First(vec![path("gone"), path("api"), path("app")]),
            First(vec![]),
        ]);
        let names: Vec<_> = projects
            .iter()
            .map(|p| p.as_ref().map(|p| p.name.as_str()))
            .collect();
        assert_eq!(names, [Some("app"), None, None, None, Some("api"), None]);
    }

    #[test]
    fn projects_with_the_same_name_get_their_parent_folder() {
        let folders = ["/w/app", "/p/app", "/w/api", "/a/x/web", "/b/x/web"];
        let names = names(&folders.map(String::from).into());
        let names: Vec<_> = folders.iter().map(|f| names[*f].as_str()).collect();
        assert_eq!(names, ["w/app", "p/app", "api", "a/x/web", "b/x/web"]);
    }

    #[test]
    fn what_a_host_reports_cannot_leave_its_quotes() {
        let host = Host::new(&[]);
        let odd = "it's $(touch x) `y`";
        host.repository(odd);
        assert_eq!(host.project(odd), found(odd, None, odd));
        let item = |f: &str| ItemFolders::First(vec![f.into()]);
        let fine = item(&host.dir.path(odd));
        let projects = host.projects(vec![item("relative"), item("/a\nb"), fine]);
        assert!(projects[0].is_none() && projects[1].is_none() && projects[2].is_some());
    }
}
