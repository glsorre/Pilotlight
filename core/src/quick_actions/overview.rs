//! The overview of the host page: what goes on with a host, by project, and where the user was. The app
//! only draws it.

use super::containers::DEV_CONTAINERS;
use super::{ItemKind, QuickActionContent, QuickActionItem, QuickActionSection, QuickActionTone};
use std::collections::BTreeSet;

/// An item that the user used through Pilotlight. The app keeps a list of them, newest first.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct UsedItem {
    /// Title of the plugin it belongs to.
    pub section: String,
    /// The same when the item is made again, such as a recreated container.
    pub item: String,
    /// `folder` of its project then: the item can be gone by now.
    pub project: Option<String>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Overview {
    /// Empty = nothing runs, and nothing was used.
    pub groups: Vec<ProjectGroup>,
    /// Why nothing is known, for the user: the host could not be asked at all.
    pub unavailable: Option<String>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ProjectGroup {
    /// On the host. None = what is in no project.
    pub folder: Option<String>,
    /// For the user.
    pub name: String,
    /// Never empty.
    pub rows: Vec<OverviewRow>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
// UniFFI has no Box, and there are only a few rows.
#[allow(clippy::large_enum_variant)]
pub enum OverviewRow {
    Item(ShownItem),
    /// A Compose stack, folded into one line. All its containers, also those with a row of their own.
    Stack {
        name: String,
        items: Vec<ShownItem>,
    },
}

/// An item outside its tab, with the texts for that.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ShownItem {
    /// Title of the plugin it belongs to.
    pub section: String,
    pub item: QuickActionItem,
}

/// An item with the title of its section.
pub(super) type Found<'a> = (&'a str, &'a QuickActionItem);

/// Without what only says something about a list.
pub(super) fn all_items(sections: &[QuickActionSection]) -> Vec<Found<'_>> {
    let items = sections.iter().flat_map(|s| match &s.content {
        QuickActionContent::Items(items) => items.iter().map(|i| (s.title.as_str(), i)).collect(),
        QuickActionContent::Unavailable(_) => vec![],
    });
    items.filter(|(_, i)| i.kind.is_some()).collect()
}

/// What to remember when the user uses `item` of the section with this title.
#[uniffi::export]
pub fn used_item(section: String, item: QuickActionItem) -> UsedItem {
    let project = item.project.as_ref().map(|p| p.folder.clone());
    UsedItem {
        item: item.lasting_key.unwrap_or(item.id),
        section,
        project,
    }
}

impl UsedItem {
    pub(super) fn is(&self, (section, item): Found) -> bool {
        self.section == section && self.item == *item.lasting_key.as_ref().unwrap_or(&item.id)
    }
}

pub(super) fn project_of(item: &QuickActionItem) -> Option<&str> {
    item.project.as_ref().map(|p| p.folder.as_str())
}

/// The place of a project in `used`: 0 = used last. `items`: those of the project.
pub(super) fn last_use(project: Option<&str>, items: &[Found], used: &[UsedItem]) -> Option<usize> {
    used.iter().position(|u| {
        project.is_some() && u.project.as_deref() == project || items.iter().any(|i| u.is(*i))
    })
}

const RECENT_PROJECTS: usize = 3;
const RECENT_ITEMS: usize = 3;
const OTHER: &str = "Other";

/// `used`: newest first. `order`: the same list from when the user opened the overview, so that a project
/// does not move while the user looks at it.
#[uniffi::export]
pub fn quick_action_overview(
    sections: Vec<QuickActionSection>,
    used: Vec<UsedItem>,
    order: Vec<UsedItem>,
) -> Overview {
    let items = all_items(&sections);
    let projects: BTreeSet<_> = items.iter().map(|(_, i)| project_of(i)).collect();
    // Each project that has something to show, with its place, and whether something in it runs or needs
    // the user.
    let mut shown = Vec::new();
    let mut idle = Vec::new();
    for project in projects {
        let own = items.iter().filter(|(_, i)| project_of(i) == project);
        let own: Vec<_> = own.copied().collect();
        let rows = rows(project, &own, &used);
        if rows.is_empty() {
            continue;
        }
        let needs_user = own.iter().any(|(_, i)| i.needs_user);
        let name = own[0].1.project.as_ref().map(|p| p.name.as_str());
        let place = (
            !needs_user,
            project.is_none() && !needs_user,
            last_use(project, &own, &order).unwrap_or(usize::MAX),
            name.unwrap_or(OTHER).to_lowercase(),
        );
        let group = ProjectGroup {
            folder: project.map(Into::into),
            name: name.unwrap_or(OTHER).into(),
            rows,
        };
        let is_alive = own.iter().any(|(_, i)| i.needs_user || i.is_active);
        match last_use(project, &own, &used) {
            _ if is_alive || project.is_none() => shown.push((place, group)),
            Some(last) => idle.push((last, (place, group))),
            None => {}
        }
    }
    idle.sort_by_key(|(last, _)| *last);
    shown.extend(idle.into_iter().take(RECENT_PROJECTS).map(|(_, p)| p));
    shown.sort_by(|(a, _), (b, _)| a.cmp(b));
    Overview {
        groups: shown.into_iter().map(|(_, group)| group).collect(),
        unavailable: no_answer(&sections),
    }
}

/// Each section has its own reason for an empty list. The same one for these two, which every host is
/// asked for, is that the host did not answer.
fn no_answer(sections: &[QuickActionSection]) -> Option<String> {
    let reason = |title: &str| {
        let section = sections.iter().find(|s| s.title == title)?;
        match &section.content {
            QuickActionContent::Unavailable(why) => Some(why),
            QuickActionContent::Items(_) => None,
        }
    };
    let why = reason("Containers")?;
    (Some(why) == reason("Coding agent sessions")).then(|| why.clone())
}

/// What a project shows, in this order. An item has one row, except in its stack.
fn rows(project: Option<&str>, own: &[Found], used: &[UsedItem]) -> Vec<OverviewRow> {
    let mut rows: Vec<Found> = own.iter().filter(|(_, i)| i.needs_user).copied().collect();
    rows.sort_by_key(|(_, i)| i.kind != Some(ItemKind::CodingAgent));
    let is_new = |rows: &[Found], (section, item): Found| {
        !rows.iter().any(|(s, i)| *s == section && i.id == item.id)
    };

    // An old one can be left beside the new one for the same folder.
    let devs = own
        .iter()
        .filter(|(_, i)| i.kind == Some(ItemKind::DevContainer));
    let devs: Vec<_> = devs.copied().collect();
    for (at, dev) in devs.iter().enumerate() {
        let is_same = |other: &&Found| other.1.lasting_key == dev.1.lasting_key;
        let is_stale = !dev.1.is_active
            && (devs.iter().filter(is_same).any(|d| d.1.is_active)
                || devs[..at].iter().any(|d| is_same(&d)));
        if project.is_some() && !is_stale && is_new(&rows, *dev) {
            rows.push(*dev);
        }
    }

    let mut running: Vec<_> = own
        .iter()
        .filter(|i| i.1.is_active && (is_new(&rows, **i) || stack_of(i.1).is_some()))
        .collect();
    running.sort_by_key(|(_, i)| match i.kind {
        Some(ItemKind::Task) if !i.listens => 0,
        Some(ItemKind::CodingAgent) => 1,
        Some(ItemKind::Task | ItemKind::DevServer) => 2,
        Some(ItemKind::NotebookServer) => 3,
        _ if stack_of(i).is_some() => 4,
        _ => 5,
    });
    let mut stacks = Vec::new();
    let mut all: Vec<_> = rows.iter().map(|i| OverviewRow::Item(shown(*i))).collect();
    for item in running {
        let Some(stack) = stack_of(item.1) else {
            rows.push(*item);
            all.push(OverviewRow::Item(shown(*item)));
            continue;
        };
        let items = own.iter().filter(|(_, i)| stack_of(i) == Some(stack));
        let hides_some = items.clone().any(|i| is_new(&rows, *i));
        if hides_some && !stacks.contains(&stack) {
            stacks.push(stack);
            let in_stack = |i: &Found| {
                let mut shown = shown(*i);
                shown.item.group = None;
                shown
            };
            all.push(OverviewRow::Stack {
                name: stack.into(),
                items: items.map(in_stack).collect(),
            });
        }
    }

    let mut recent = Vec::new();
    for used in used {
        let same: Vec<_> = own.iter().filter(|i| used.is(**i)).collect();
        let runs = same.iter().any(|(_, i)| i.is_active);
        let found = same.first().filter(|i| !runs && is_new(&rows, ***i));
        if let Some(item) = found.filter(|_| recent.len() < RECENT_ITEMS) {
            rows.push(**item);
            recent.push(OverviewRow::Item(shown(**item)));
        }
    }
    all.extend(recent);
    all
}

/// The Compose stack of a container.
fn stack_of(item: &QuickActionItem) -> Option<&str> {
    let is_container = matches!(
        item.kind,
        Some(ItemKind::Container | ItemKind::DevContainer)
    );
    let stack = item.group.as_deref().filter(|_| is_container);
    stack.filter(|s| *s != DEV_CONTAINERS)
}

/// Outside its tab, an item says itself what the tab says there.
fn shown((section, item): Found) -> ShownItem {
    let mut item = item.clone();
    let mut details = Vec::new();
    if item.kind == Some(ItemKind::DevContainer) {
        // VS Code makes up the name.
        details.push(std::mem::replace(&mut item.label, "Dev container".into()));
        item.group = stack_of(&item).map(Into::into);
    }
    details.push(std::mem::take(&mut item.detail));
    if let Some(project) = &item.project {
        details.extend(project.worktree.as_ref().map(|w| format!("worktree {w}")));
        // Only if the project itself does not say it.
        let folder = item.group.as_deref().map(|g| g.trim_start_matches('~'));
        if folder.is_some_and(|f| f.starts_with('/') && project.folder.ends_with(f)) {
            item.group = None;
        }
    }
    details.retain(|d| !d.is_empty());
    item.detail = details.join(", ");
    if item.needs_user && item.tone != QuickActionTone::Waiting {
        item.tone = QuickActionTone::Failed;
    }
    ShownItem {
        section: section.into(),
        item,
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::super::{ItemFolders, Project};
    use super::*;

    /// `text`: the project, then the id. "-" = no project.
    pub fn item(kind: ItemKind, text: &str, is_active: bool) -> QuickActionItem {
        let (project, id) = text.split_once(' ').unwrap();
        let project = (project != "-").then(|| Project {
            folder: format!("/home/me/{project}"),
            name: project.into(),
            worktree: None,
            worktree_folder: None,
        });
        QuickActionItem {
            id: id.into(),
            lasting_key: None,
            label: id.into(),
            state: String::new(),
            tone: QuickActionTone::Quiet,
            detail: String::new(),
            command: None,
            group: None,
            place: None,
            inside_of: None,
            folders: ItemFolders::NONE,
            project,
            kind: Some(kind),
            needs_user: false,
            panel_detail: None,
            listens: false,
            is_active,
            actions: vec![],
        }
    }

    pub fn needs(item: QuickActionItem) -> QuickActionItem {
        QuickActionItem {
            needs_user: true,
            ..item
        }
    }

    pub fn in_group(group: &str, item: QuickActionItem) -> QuickActionItem {
        QuickActionItem {
            group: Some(group.into()),
            ..item
        }
    }

    /// Each item in the section of its kind.
    pub fn sections(items: Vec<QuickActionItem>) -> Vec<QuickActionSection> {
        let title = |i: &QuickActionItem| match i.kind {
            Some(ItemKind::Container | ItemKind::DevContainer) | None => "Containers",
            Some(ItemKind::CodingAgent) => "Coding agent sessions",
            Some(ItemKind::Task) => "Tasks",
            Some(ItemKind::DevServer) => "Dev servers",
            Some(ItemKind::NotebookServer) => "Notebooks",
        };
        let section = |plugin: &&dyn super::super::Plugin| QuickActionSection {
            title: plugin.title().into(),
            content: QuickActionContent::Items(
                items
                    .iter()
                    .filter(|i| title(i) == plugin.title())
                    .cloned()
                    .collect(),
            ),
        };
        super::super::PLUGINS.iter().map(section).collect()
    }

    /// Newest first, each by its id.
    pub fn used(sections: &[QuickActionSection], ids: &[&str]) -> Vec<UsedItem> {
        let find = |id: &&str| {
            let items = all_items(sections);
            let (section, item) = items.into_iter().find(|(_, i)| i.id == *id).unwrap();
            used_item(section.into(), item.clone())
        };
        ids.iter().map(find).collect()
    }

    /// One text for each group, such as "app: test, web 1/2".
    fn look(sections: &[QuickActionSection], used: &[UsedItem], order: &[UsedItem]) -> Vec<String> {
        let found = quick_action_overview(sections.to_vec(), used.to_vec(), order.to_vec());
        let row = |r: &OverviewRow| match r {
            OverviewRow::Item(shown) => shown.item.id.clone(),
            OverviewRow::Stack { name, items } => {
                let active = items.iter().filter(|i| i.item.is_active).count();
                format!("{name} {active}/{}", items.len())
            }
        };
        let group = |g: &ProjectGroup| {
            let rows: Vec<_> = g.rows.iter().map(row).collect();
            format!("{}: {}", g.name, rows.join(", "))
        };
        found.groups.iter().map(group).collect()
    }

    use ItemKind::*;

    #[test]
    fn a_project_shows_what_needs_the_user_then_its_dev_container_what_runs_and_what_was_used() {
        let listens = QuickActionItem {
            listens: true,
            ..item(Task, "app serve", true)
        };
        let all = sections(vec![
            in_group("shop", item(Container, "app shop-db", true)),
            in_group("shop", item(Container, "app shop-old", false)),
            in_group(DEV_CONTAINERS, item(DevContainer, "app dev", false)),
            needs(item(Container, "app sick", true)),
            item(CodingAgent, "app busy", true),
            needs(item(CodingAgent, "app asks", true)),
            item(CodingAgent, "app over", false),
            listens,
            item(Task, "app build", true),
            item(Task, "app a", false),
            item(Task, "app b", false),
            item(Task, "app c", false),
            item(Task, "app d", false),
            item(DevServer, "app vite", true),
            item(NotebookServer, "app lab", true),
        ]);
        let used = used(&all, &["c", "vite", "dev", "a", "shop-old", "b"]);
        let expected =
            "app: asks, sick, dev, build, busy, serve, vite, lab, shop 1/2, c, a, shop-old";
        assert_eq!(look(&all, &used, &used), [expected]);
    }

    #[test]
    fn a_stack_has_its_line_unless_all_its_containers_have_a_row() {
        let mut items = vec![
            in_group("web", item(DevContainer, "app dev", true)),
            needs(in_group("web", item(Container, "app db", true))),
        ];
        assert_eq!(look(&sections(items.clone()), &[], &[]), ["app: db, dev"]);
        items.push(in_group("web", item(Container, "app redis", false)));
        assert_eq!(look(&sections(items), &[], &[]), ["app: db, dev, web 2/3"]);
    }

    #[test]
    fn projects_that_run_or_were_used_last_show_and_those_that_need_the_user_come_first() {
        let mut items: Vec<_> = ["p1", "p2", "p3", "p4", "p5"]
            .map(|p| item(Task, &format!("{p} t-{p}"), false))
            .into();
        items.push(item(CodingAgent, "Zoo z", true));
        items.push(item(CodingAgent, "bar b", true));
        items.push(item(Container, "- alone", true));
        let all = sections(items.clone());
        // p5 was never used, and p1 longest ago.
        let used = used(&all, &["t-p3", "z", "t-p2", "t-p4", "t-p1"]);
        let expected = [
            "p3: t-p3",
            "Zoo: z",
            "p2: t-p2",
            "p4: t-p4",
            "bar: b",
            "Other: alone",
        ];
        assert_eq!(look(&all, &used, &used), expected);

        items.push(needs(item(CodingAgent, "bar asks", true)));
        items.push(needs(item(Container, "- sick", true)));
        let all = sections(items);
        let first = ["bar: asks, b", "Other: sick, alone", "p3: t-p3"];
        assert_eq!(look(&all, &used, &used)[..3], first);
    }

    #[test]
    fn a_project_does_not_move_when_the_user_uses_it() {
        let all = sections(vec![item(Task, "a x", true), item(Task, "b y", true)]);
        let (before, now) = (used(&all, &["x", "y"]), used(&all, &["y", "x"]));
        assert_eq!(look(&all, &now, &before), ["a: x", "b: y"]);
        assert_eq!(look(&all, &now, &now), ["b: y", "a: x"]);
        // Its item is gone, but the project is still the one used last.
        let gone = UsedItem {
            item: "gone".into(),
            ..now[0].clone()
        };
        assert_eq!(look(&all, &[], &[gone]), ["b: y", "a: x"]);
    }

    #[test]
    fn a_dev_container_made_again_shows_once() {
        let made = |id: &str, is_active| QuickActionItem {
            lasting_key: Some("dev container /home/me/app".into()),
            ..item(DevContainer, &format!("app {id}"), is_active)
        };
        let all = sections(vec![made("old", false), made("new", true)]);
        assert_eq!(look(&all, &used(&all, &["old"]), &[]), ["app: new"]);
        let all = sections(vec![made("old", false), made("older", false)]);
        assert_eq!(look(&all, &used(&all, &["old"]), &[]), ["app: old"]);
        // Nothing runs, and nothing was used.
        assert!(look(&all, &[], &[]).is_empty());
    }

    #[test]
    fn an_item_says_outside_its_tab_what_the_tab_says_there() {
        let mut dev = in_group(DEV_CONTAINERS, item(DevContainer, "app sad_wu", true));
        dev.detail = "for ~/app, Podman".into();
        dev.project.as_mut().unwrap().worktree = Some("fix".into());
        let ShownItem { item: dev, .. } = shown(("Containers", &dev));
        assert_eq!(dev.label, "Dev container");
        assert_eq!(dev.detail, "sad_wu, for ~/app, Podman, worktree fix");
        assert_eq!(dev.group, None);
        // The folder of a task shows only if it is not that of the project.
        let group = |g: &str| {
            shown(("Tasks", &in_group(g, item(Task, "app t", true))))
                .item
                .group
        };
        assert_eq!(group("~/app"), None);
        assert_eq!(group("~/app/web").as_deref(), Some("~/app/web"));
    }

    #[test]
    fn a_host_that_was_not_reached_is_not_one_where_nothing_runs() {
        let section = |title: &str, why: &str| QuickActionSection {
            title: title.into(),
            content: QuickActionContent::Unavailable(why.into()),
        };
        let look = |containers: &str, agents: &str| {
            let sections = vec![
                section("Containers", containers),
                section("Coding agent sessions", agents),
            ];
            quick_action_overview(sections, vec![], vec![]).unavailable
        };
        assert_eq!(look("no login", "no login").as_deref(), Some("no login"));
        assert_eq!(look("Docker: not found", "Codex: not found"), None);
    }
}
