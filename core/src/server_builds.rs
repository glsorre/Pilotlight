//! The server builds of each editor installed on a host, read from the folder names. Never opens or
//! changes the builds themselves.

use crate::editors::{EditorKind, EDITORS};
use crate::quick_actions::quote;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

/// The builds of one editor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Record)]
pub struct EditorBuilds {
    /// `EditorKind::id`. An app that does not know it ignores it.
    pub editor: String,
    pub ssh: Builds,
    pub containers: Builds,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, uniffi::Enum)]
#[serde(rename_all = "snake_case")]
pub enum Builds {
    /// Commits. Empty = none is installed.
    Known(Vec<String>),
    /// The reason, written for the user.
    Unknown(String),
}

/// Where a host keeps the builds.
#[derive(Debug, Clone)]
pub struct Folders {
    home: PathBuf,
    var_lib: PathBuf,
    /// Only Macs have it.
    applications: PathBuf,
    /// Where the names in its folders come from.
    source: Source,
    /// Whose access counts, for the user.
    account: &'static str,
}

#[derive(Debug, Clone)]
enum Source {
    ThisComputer,
    /// What `Folders::script` found on a host: the names in each folder. None = the folder is closed to
    /// the account. A folder that is not here does not exist.
    Listed(HashMap<PathBuf, Option<Vec<String>>>),
}

/// A container product. To support another one, add it to `PRODUCTS`.
struct Product {
    /// For the user.
    name: &'static str,
    /// Looks only at files and folders: never starts anything, and never asks the product itself.
    volume: fn(&Folders) -> Volume,
}

/// Where a product keeps the volume called `vscode`, in which Dev Containers put the server.
enum Volume {
    /// The product is not on this host.
    NoProduct,
    /// The folder with the volume's files. It does not have to exist.
    At(PathBuf),
    /// The reason why it cannot be read, written for the user.
    Closed(&'static str),
}

const PRODUCTS: [Product; 6] = [
    Product {
        name: "Docker",
        volume: |f| Volume::At(f.home.join(".local/share/docker/volumes/vscode/_data")),
    },
    Product {
        name: "Podman",
        volume: |f| {
            let storage = f.home.join(".local/share/containers/storage");
            Volume::At(storage.join("volumes/vscode/_data"))
        },
    },
    Product {
        name: "Docker",
        volume: |f| Volume::At(f.var_lib.join("docker/volumes/vscode/_data")),
    },
    Product {
        name: "Podman",
        volume: |f| {
            let storage = f.var_lib.join("containers/storage");
            Volume::At(storage.join("volumes/vscode/_data"))
        },
    },
    Product {
        name: "OrbStack",
        volume: |f| {
            let volumes = f.home.join("OrbStack/docker/volumes");
            if !f.exists(&f.applications.join("OrbStack.app")) {
                Volume::NoProduct
            } else if f.is_missing(&volumes) {
                Volume::Closed("OrbStack does not show its volumes. Is it running?")
            } else {
                Volume::At(volumes.join("vscode"))
            }
        },
    },
    Product {
        name: "Docker Desktop",
        // Not its data folder: macOS may ask the user before a program looks into it.
        volume: |f| match f.exists(&f.applications.join("Docker.app")) {
            true => Volume::Closed("Docker Desktop keeps its volumes in a virtual machine"),
            false => Volume::NoProduct,
        },
    },
];

impl Folders {
    /// Those of the account that runs this program. None = it has no home folder.
    pub fn of_this_account() -> Option<Folders> {
        Some(Folders {
            home: std::env::home_dir()?,
            var_lib: "/var/lib".into(),
            applications: "/Applications".into(),
            source: Source::ThisComputer,
            account: "the agent's account",
        })
    }

    /// Those of the SSH account on a Linux host. Needs `with_listing` before `read`.
    pub(crate) fn over_ssh() -> Folders {
        Folders {
            home: "~".into(),
            var_lib: "/var/lib".into(),
            applications: "/Applications".into(),
            source: Source::Listed(HashMap::new()),
            account: "this SSH account",
        }
    }

    /// For `sh` on the host: prints the names of the folders in which `read` looks. Only reads.
    pub(crate) fn script(&self) -> String {
        let mut script = LIST_FOLDERS.to_string();
        let mut add = |function: &str, folder: &Path| {
            let shown = folder.to_string_lossy();
            let real = match shown.strip_prefix("~/") {
                Some(rest) => format!("\"$HOME\"/{}", quote(rest)),
                None => quote(&shown),
            };
            script += &format!("{function} {real} {}\n", quote(&shown));
        };
        for editor in &EDITORS {
            let server = self.home.join(editor.server_folder);
            add("list_folder", &server.join("cli/servers"));
            add("list_platforms", &server.join("bin"));
        }
        for product in &PRODUCTS {
            let Volume::At(volume) = (product.volume)(self) else {
                continue;
            };
            add("open_folder", &volume);
            for server in EDITORS.iter().filter_map(|e| e.volume_folder) {
                add("list_platforms", &volume.join(server).join("bin"));
            }
        }
        script
    }

    /// With the output of `script`.
    pub(crate) fn with_listing(self, output: &str) -> Folders {
        let mut folders = HashMap::new();
        let mut current = PathBuf::new();
        for line in output.lines() {
            match line.split_once(' ') {
                Some(("folder", path)) => {
                    current = path.into();
                    folders.insert(current.clone(), Some(Vec::new()));
                }
                Some(("closed", path)) => {
                    folders.insert(path.into(), None);
                }
                Some(("name", name)) => {
                    if let Some(Some(names)) = folders.get_mut(&current) {
                        names.push(name.to_string());
                    }
                }
                _ => {}
            }
        }
        Folders {
            source: Source::Listed(folders),
            ..self
        }
    }

    fn exists(&self, path: &Path) -> bool {
        match &self.source {
            Source::ThisComputer => path.exists(),
            Source::Listed(folders) => folders.contains_key(path),
        }
    }

    /// False for a folder that exists but is closed to this account.
    fn is_missing(&self, path: &Path) -> bool {
        match &self.source {
            Source::ThisComputer => {
                std::fs::metadata(path).is_err_and(|e| e.kind() == ErrorKind::NotFound)
            }
            Source::Listed(folders) => !folders.contains_key(path),
        }
    }

    fn is_folder(&self, path: &Path) -> bool {
        match &self.source {
            Source::ThisComputer => path.is_dir(),
            Source::Listed(folders) => folders.contains_key(path),
        }
    }

    /// None = there is no such folder.
    fn look_into(&self, folder: &Path) -> io::Result<Option<Vec<String>>> {
        match &self.source {
            Source::ThisComputer => {
                let entries = match std::fs::read_dir(folder) {
                    Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
                    other => other?,
                };
                let name = |e: io::Result<std::fs::DirEntry>| {
                    Ok(e?.file_name().to_string_lossy().into_owned())
                };
                entries.map(name).collect::<io::Result<_>>().map(Some)
            }
            Source::Listed(folders) => match folders.get(folder) {
                None => Ok(None),
                Some(None) => Err(ErrorKind::PermissionDenied.into()),
                Some(names) => Ok(names.clone()),
            },
        }
    }

    /// A folder that does not exist is empty.
    fn names(&self, folder: &Path) -> io::Result<Vec<String>> {
        Ok(self.look_into(folder)?.unwrap_or_default())
    }

    /// None = there is no such volume. The layout is `<server>/bin/<platform>/<commit>`.
    fn volume_names(&self, volume: &Path, server: &str) -> io::Result<Option<Vec<String>>> {
        if self.look_into(volume)?.is_none() {
            return Ok(None);
        }
        let bin = volume.join(server).join("bin");
        let mut found = Vec::new();
        for platform in self.names(&bin)? {
            found.extend(self.names(&bin.join(platform))?);
        }
        Ok(Some(found))
    }

    pub fn read(&self) -> Vec<EditorBuilds> {
        let builds = |e: &EditorKind| EditorBuilds {
            editor: e.id.into(),
            ssh: self.ssh(e),
            containers: self.containers(e),
        };
        EDITORS.iter().map(builds).collect()
    }

    fn ssh(&self, editor: &EditorKind) -> Builds {
        let server = self.home.join(editor.server_folder);
        let bin = server.join("bin");
        let mut found = Vec::new();
        // The newer layout, then the older one.
        for folder in [server.join("cli/servers"), bin.clone()] {
            match self.names(&folder) {
                Ok(names) => found.extend(names),
                Err(e) => return Builds::Unknown(format!("{}: {e}", folder.display())),
            }
        }
        // Cursor's newest layout is `bin/<platform>/<commit>`. Not its `bin/.stale-builds-trash`,
        // which holds old builds until they are deleted.
        let platforms: Vec<_> = found
            .iter()
            .filter(|n| !n.starts_with('.') && !is_commit(n))
            .map(|n| bin.join(n))
            .filter(|f| self.is_folder(f))
            .collect();
        for folder in platforms {
            match self.names(&folder) {
                Ok(names) => found.extend(names),
                Err(e) => return Builds::Unknown(format!("{}: {e}", folder.display())),
            }
        }
        commits(&found, editor.prefix)
    }

    fn containers(&self, editor: &EditorKind) -> Builds {
        // As if there were none: the app shows no Dev Containers line.
        let Some(server) = editor.volume_folder else {
            return Builds::Known(Vec::new());
        };
        let mut found = None;
        let mut problem = None;
        for product in &PRODUCTS {
            let volume = match (product.volume)(self) {
                Volume::NoProduct => continue,
                Volume::Closed(reason) => {
                    problem = Some(reason.to_string());
                    continue;
                }
                Volume::At(folder) => folder,
            };
            match self.volume_names(&volume, server) {
                Ok(Some(names)) => found.get_or_insert_with(Vec::new).extend(names),
                Ok(None) => {}
                Err(e) if e.kind() == ErrorKind::PermissionDenied => {
                    problem = Some(format!(
                        "{} cannot read {}'s volumes",
                        self.account, product.name
                    ));
                }
                Err(e) => problem = Some(format!("{}: {e}", volume.display())),
            }
        }
        // Podman's system folder exists, and is closed, even where only the rootless one is used.
        // So a volume that can be read counts more than a folder that cannot.
        match (found, problem) {
            (None, Some(reason)) => Builds::Unknown(reason),
            (found, _) => commits(&found.unwrap_or_default(), ""),
        }
    }
}

/// Defines the functions of `Folders::script`. Each takes a folder, and the name to print for it.
/// `open_folder`: whether it is there and open to the account. One below a closed folder is closed too:
/// nobody can tell whether it is there. The same for a link that leads nowhere: its target may be below a
/// closed folder. `list_platforms`: also the folders in it, but not in a build.
const LIST_FOLDERS: &str = r#"
open_folder() {
  if [ -d "$1" ] && [ -r "$1" ] && [ -x "$1" ]; then printf 'folder %s\n' "$2"; return 0; fi
  above=$1
  while [ ! -e "$above" ] && [ ! -L "$above" ] && [ "$above" != / ] && [ "$above" != . ]; do above=$(dirname "$above"); done
  if [ ! -e "$above" ] || { [ -d "$above" ] && { [ "$above" = "$1" ] || [ ! -x "$above" ]; }; }; then
    printf 'closed %s\n' "$2"
  fi
  return 1
}
list_folder() {
  open_folder "$1" "$2" || return 0
  for entry in "$1"/*; do
    if [ -d "$entry" ]; then printf 'name %s\n' "${entry##*/}"; fi
  done
}
list_platforms() {
  list_folder "$1" "$2"
  for platform in "$1"/*; do
    name=${platform##*/}
    if [ -d "$platform" ] && [ "${#name}" -ne 40 ]; then list_folder "$platform" "$2/$name"; fi
  done
}
"#;

/// Skips everything that is not a finished build, such as `.staging-` folders. Sorted, so that
/// two readings can be compared.
fn commits(names: &[String], prefix: &str) -> Builds {
    let mut commits: Vec<String> = names
        .iter()
        .map(|n| n.strip_prefix(prefix).unwrap_or(n))
        .filter(|n| is_commit(n))
        .map(String::from)
        .collect();
    commits.sort();
    commits.dedup();
    Builds::Known(commits)
}

pub fn is_commit(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::test_dir::TestDir;
    use std::os::unix::fs::PermissionsExt;

    pub const A: &str = "2c33b5078ab9fee21a2e1fa1ab83a57d5ecbd0a1";
    const B: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const DOCKER: &str = "lib/docker/volumes/vscode/_data";
    const PODMAN: &str = "home/.local/share/containers/storage/volumes/vscode/_data";

    /// A host with these folders, under `home` and `lib`.
    pub fn host(dir: &TestDir, folders: &[&str]) -> Folders {
        for folder in folders {
            std::fs::create_dir_all(dir.path(folder)).unwrap();
        }
        Folders {
            home: dir.path("home").into(),
            var_lib: dir.path("lib").into(),
            applications: dir.path("apps").into(),
            source: Source::ThisComputer,
            account: "the agent's account",
        }
    }

    /// The same host without a host agent. Runs the script here, as over SSH.
    fn read_over_ssh(dir: &TestDir) -> Vec<EditorBuilds> {
        let folders = Folders {
            var_lib: dir.path("lib").into(),
            ..Folders::over_ssh()
        };
        let mut sh = std::process::Command::new("sh");
        sh.args(["-c", &folders.script()]);
        let out = sh.env("HOME", dir.path("home")).output().unwrap();
        assert!(out.stderr.is_empty(), "{out:?}");
        let output = String::from_utf8(out.stdout).unwrap();
        folders.with_listing(&output).read()
    }

    fn known(commits: &[&str]) -> Builds {
        Builds::Known(commits.iter().map(|c| c.to_string()).collect())
    }

    #[test]
    fn a_host_without_vs_code_has_no_builds() {
        let dir = TestDir::new();
        let all = host(&dir, &[]).read();
        assert_eq!(read_over_ssh(&dir), all);
        let editors: Vec<_> = all.iter().map(|b| b.editor.as_str()).collect();
        assert_eq!(editors, ["stable", "insider", "cursor"]);
        for builds in all {
            assert_eq!((builds.ssh, builds.containers), (known(&[]), known(&[])));
        }
    }

    #[test]
    fn finds_the_builds_of_each_editor_in_both_layouts() {
        let dir = TestDir::new();
        let folders = host(
            &dir,
            &[
                &format!("home/.vscode-server/cli/servers/Stable-{A}"),
                &format!("home/.vscode-server/cli/servers/Stable-{B}.staging-22b89a57-adaa"),
                "home/.vscode-server/cli/servers/lru.json",
                &format!("home/.vscode-server/bin/{A}"),
                &format!("home/.vscode-server-insiders/cli/servers/Insiders-{B}"),
            ],
        );
        let all = folders.read();
        assert_eq!(all[0].ssh, known(&[A]));
        assert_eq!(all[1].ssh, known(&[B]));
        assert_eq!(read_over_ssh(&dir), all);
    }

    #[test]
    fn finds_cursors_builds_in_its_three_layouts() {
        const C: &str = "cccccccccccccccccccccccccccccccccccccccc";
        const D: &str = "dddddddddddddddddddddddddddddddddddddddd";
        const OLD: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
        let dir = TestDir::new();
        let folders = host(
            &dir,
            &[
                &format!("home/.cursor-server/bin/linux-x64/{A}"),
                &format!("home/.cursor-server/bin/linux-arm64/{B}"),
                &format!("home/.cursor-server/bin/{C}"),
                &format!("home/.cursor-server/cli/servers/Stable-{D}/server"),
                &format!("home/.cursor-server/bin/.stale-builds-trash/{OLD}"),
                &format!("{DOCKER}/vscode-server/bin/linux-x64/{A}"),
            ],
        );
        std::fs::write(
            dir.path("home/.cursor-server/bin/cursor-server-1.tar.gz"),
            "",
        )
        .unwrap();
        let cursor = folders.read().pop().unwrap();
        assert_eq!(cursor.editor, "cursor");
        assert_eq!(cursor.ssh, known(&[A, B, C, D]));
        // It keeps its server in each container.
        assert_eq!(cursor.containers, known(&[]));
        assert_eq!(read_over_ssh(&dir).pop().unwrap(), cursor);
    }

    #[test]
    fn finds_the_builds_in_a_volume_that_it_can_read() {
        let dir = TestDir::new();
        let folders = host(
            &dir,
            &[
                &format!("{PODMAN}/vscode-server/bin/linux-x64/{B}"),
                &format!("{PODMAN}/vscode-server/bin/linux-arm64/{A}"),
                &format!("{PODMAN}/vscode-server/bin/linux-x64/{A}.staging-1"),
                &format!("{PODMAN}/vscode-server/extensionsCache"),
            ],
        );
        let all = folders.read();
        assert_eq!(all[0].containers, known(&[A, B]));
        assert_eq!(all[1].containers, known(&[]));
        assert_eq!(read_over_ssh(&dir), all);
    }

    #[test]
    fn a_closed_volume_is_unknown_unless_another_one_can_be_read() {
        let dir = TestDir::new();
        let folders = host(&dir, &[DOCKER]);
        let set_mode = |mode| {
            let docker = dir.path("lib/docker");
            std::fs::set_permissions(docker, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        set_mode(0o000);
        let closed = folders.read();
        let closed_over_ssh = read_over_ssh(&dir);
        host(
            &dir,
            &[&format!("{PODMAN}/vscode-server/bin/linux-x64/{A}")],
        );
        let with_podman = folders.read();
        let with_podman_over_ssh = read_over_ssh(&dir);
        // Otherwise the test folder cannot be deleted.
        set_mode(0o755);

        let Builds::Unknown(reason) = &closed[0].containers else {
            panic!("{closed:?}");
        };
        assert!(reason.contains("cannot read Docker's volumes"), "{reason}");
        assert_eq!(closed[0].ssh, known(&[]));
        assert_eq!(with_podman[0].containers, known(&[A]));
        let reason = "this SSH account cannot read Docker's volumes";
        assert_eq!(
            closed_over_ssh[0].containers,
            Builds::Unknown(reason.into())
        );
        assert_eq!(with_podman_over_ssh, with_podman);
    }

    #[test]
    fn a_link_into_a_closed_folder_is_unknown() {
        let dir = TestDir::new();
        let folders = host(&dir, &["lib", "private/docker/volumes/vscode/_data"]);
        std::os::unix::fs::symlink(dir.path("private/docker"), dir.path("lib/docker")).unwrap();
        let set_mode = |mode| {
            let mode = std::fs::Permissions::from_mode(mode);
            std::fs::set_permissions(dir.path("private"), mode).unwrap();
        };
        set_mode(0o000);
        let (agent, ssh) = (folders.read(), read_over_ssh(&dir));
        set_mode(0o755);
        for all in [agent, ssh] {
            let Builds::Unknown(reason) = &all[0].containers else {
                panic!("{all:?}");
            };
            assert!(reason.contains("cannot read Docker's volumes"), "{reason}");
        }
    }

    #[test]
    fn a_mac_reads_orbstack_but_not_docker_desktop() {
        let containers = |folders: &[&str]| {
            let dir = TestDir::new();
            host(&dir, folders).read()[0].containers.clone()
        };
        let unknown = |builds: Builds, expected: &str| {
            let Builds::Unknown(reason) = &builds else {
                panic!("{builds:?}");
            };
            assert!(reason.contains(expected), "{reason}");
        };
        let volumes = "home/OrbStack/docker/volumes";
        let build = format!("{volumes}/vscode/vscode-server/bin/linux-arm64/{A}");

        unknown(containers(&["apps/Docker.app"]), "virtual machine");
        unknown(containers(&["apps/OrbStack.app"]), "Is it running?");
        let no_volume = containers(&["apps/OrbStack.app", volumes]);
        assert_eq!(no_volume, known(&[]));
        let both = containers(&["apps/OrbStack.app", "apps/Docker.app", &build]);
        assert_eq!(both, known(&[A]));
    }
}
