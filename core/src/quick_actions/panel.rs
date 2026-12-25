//! What the menu-bar panel shows of a host: what needs the user, what the user waits for, one way to
//! continue, and a count of the rest. The app only draws it.

use super::open::{opens_any, AppChoice, TERMINAL};
use super::overview::{all_items, last_use, project_of, Found, UsedItem};
use super::{ItemKind, QuickAction, QuickActionItem, QuickActionSection, QuickActionTone};

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct HostPanel {
    /// Each needs the user. Only the first few.
    pub needs: Vec<PanelRow>,
    /// For the user, such as "2 more need you". It opens the overview.
    pub more_needs: Option<String>,
    /// Running builds, then the way to continue.
    pub others: Vec<PanelRow>,
    /// For the user: what runs without a row of its own. It opens the overview.
    pub running: Option<String>,
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PanelRow {
    /// Title of the plugin that its item belongs to.
    pub section: String,
    /// `id` of its item.
    pub item: String,
    pub kind: ItemKind,
    pub tone: QuickActionTone,
    /// For the user.
    pub title: String,
    /// For the user: the state, and where the item is.
    pub subtitle: String,
    /// At most two.
    pub buttons: Vec<QuickAction>,
    /// The other actions, behind "…". Can be empty.
    pub menu: Vec<QuickAction>,
}

const MOST_NEEDS: usize = 3;
const OPEN: &str = "Open in ";

/// `used`: newest first. `terminal`, `editor`: as for `shown_quick_actions`, which made `sections`.
#[uniffi::export]
pub fn quick_action_panel(
    sections: Vec<QuickActionSection>,
    used: Vec<UsedItem>,
    terminal: Option<AppChoice>,
    editor: Option<AppChoice>,
) -> HostPanel {
    let items = all_items(&sections);
    let (needs, others): (Vec<_>, Vec<_>) = items.iter().partition(|(_, i)| i.needs_user);
    let waits = |(_, i): &Found| i.kind == Some(ItemKind::CodingAgent);
    let (waiting, troubled): (Vec<_>, Vec<_>) = needs.into_iter().partition(waits);
    let mut needs: Vec<_> = waiting.into_iter().chain(troubled).map(row).collect();
    let more = needs.len().saturating_sub(MOST_NEEDS);
    needs.truncate(MOST_NEEDS);

    let is_build = |(_, i): &Found| i.kind == Some(ItemKind::Task) && i.is_active && !i.listens;
    let (builds, mut rest): (Vec<_>, Vec<_>) = others.into_iter().partition(is_build);
    let mut others: Vec<_> = builds.into_iter().map(row).collect();
    // One that needs the user has its row already.
    let found = last_dev_container(&items, &used).filter(|(_, i)| !i.needs_user);
    let next = found.and_then(|f| Some((f, continue_row(f, opens_any(&terminal, &editor))?)));
    if let Some((found, row)) = next {
        rest.retain(|(section, i)| (*section, &i.id) != (found.0, &found.1.id));
        others.push(row);
    }
    HostPanel {
        needs,
        more_needs: match more {
            0 => None,
            1 => Some("1 more needs you".into()),
            _ => Some(format!("{more} more need you")),
        },
        others,
        running: running(&rest),
    }
}

/// That of the project used last that has one, otherwise the only one that runs.
fn last_dev_container<'a>(items: &[Found<'a>], used: &[UsedItem]) -> Option<Found<'a>> {
    let devs = items
        .iter()
        .filter(|(_, i)| i.kind == Some(ItemKind::DevContainer));
    let devs: Vec<_> = devs.copied().collect();
    let place = |dev: &Found| {
        let project = project_of(dev.1);
        let own = items.iter().filter(|i| match project {
            Some(_) => project_of(i.1) == project,
            None => i.1.id == dev.1.id,
        });
        last_use(project, &own.copied().collect::<Vec<_>>(), used)
    };
    let used_devs = devs.iter().filter_map(|d| Some((place(d)?, *d)));
    // A project can have several, such as one for each worktree, or an old one beside the new one.
    let own_use = |dev: &Found| used.iter().position(|u| u.is(*dev)).unwrap_or(usize::MAX);
    let last = used_devs.min_by_key(|(place, d)| (*place, own_use(d), !d.1.is_active));
    let mut running = devs.iter().filter(|(_, i)| i.is_active);
    match (last, running.next(), running.next()) {
        (Some((_, dev)), _, _) => Some(dev),
        (None, Some(dev), None) => Some(*dev),
        _ => None,
    }
}

/// None = there is nothing to continue with. `opens`: the user did not turn off both the editor and the
/// terminal.
fn continue_row((section, item): Found, opens: bool) -> Option<PanelRow> {
    let (buttons, menu) = match item.is_active {
        true => split(item, &[OPEN, TERMINAL]),
        false => split(item, &["Start"]),
    };
    if buttons.is_empty() || !opens {
        return None;
    }
    let project = item.project.as_ref();
    let worktree = project.and_then(|p| Some(format!("worktree {}", p.worktree.as_ref()?)));
    let texts = [Some("Continue".into()), worktree, Some(item.state.clone())];
    Some(PanelRow {
        section: section.into(),
        item: item.id.clone(),
        kind: ItemKind::DevContainer,
        tone: item.tone,
        // Its own name is made up by VS Code.
        title: project.map_or("Dev container", |p| &p.name).into(),
        subtitle: joined(texts),
        buttons,
        menu,
    })
}

fn row((section, item): Found) -> PanelRow {
    let kind = item.kind.unwrap_or(ItemKind::Container);
    let project = || item.project.as_ref().map(|p| p.name.clone());
    let (title, place) = match kind {
        ItemKind::DevContainer => {
            let place = [project(), Some(item.label.clone())];
            ("Dev container".into(), Some(joined(place)))
        }
        ItemKind::Container => {
            let place = item.place.clone().or_else(project);
            (item.label.clone(), place.or_else(|| item.group.clone()))
        }
        ItemKind::CodingAgent => {
            let place = [item.panel_detail.clone(), item.place.clone()];
            (item.label.clone(), Some(joined(place)))
        }
        _ => (item.label.clone(), item.group.clone()),
    };
    let (buttons, menu) = match kind {
        ItemKind::CodingAgent => split(item, &["Approve", "Deny"]),
        _ => split(item, &["Log"]),
    };
    PanelRow {
        section: section.into(),
        item: item.id.clone(),
        kind,
        tone: match (item.needs_user, item.tone) {
            (true, QuickActionTone::Waiting) | (false, _) => item.tone,
            (true, _) if kind == ItemKind::CodingAgent => QuickActionTone::Waiting,
            (true, _) => QuickActionTone::Failed,
        },
        title,
        subtitle: joined([Some(item.state.clone()), place]),
        buttons,
        menu,
    }
}

fn joined<const N: usize>(texts: [Option<String>; N]) -> String {
    let texts = texts.into_iter().flatten().filter(|t| !t.is_empty());
    texts.collect::<Vec<_>>().join(" · ")
}

/// The actions with these labels, or labels that start like these, and the others.
fn split(item: &QuickActionItem, shown: &[&str]) -> (Vec<QuickAction>, Vec<QuickAction>) {
    let place = |all: &[&str], a: &QuickAction| {
        let is_it = |l: &&str| a.label == *l || *l == OPEN && a.label.starts_with(OPEN);
        all.iter().position(is_it)
    };
    let (mut buttons, mut menu): (Vec<_>, Vec<_>) = item
        .actions
        .iter()
        .cloned()
        .partition(|a| place(shown, a).is_some());
    buttons.sort_by_key(|a| place(shown, a));
    let order = ["Run", "Start", "Log", "Restart", "Stop", TERMINAL, OPEN];
    menu.sort_by_key(|a| place(&order, a).unwrap_or(order.len()));
    (buttons, menu)
}

/// Such as "Running: 2 dev servers, 1 coding agent". None = nothing else runs.
fn running(rest: &[Found]) -> Option<String> {
    let count = |name: &str, kinds: &[ItemKind]| {
        let is_one = |(_, i): &&Found| i.is_active && i.kind.is_some_and(|k| kinds.contains(&k));
        match rest.iter().filter(is_one).count() {
            0 => None,
            1 => Some(format!("1 {name}")),
            n => Some(format!("{n} {name}s")),
        }
    };
    // A task has no row of its own only if it listens on a port.
    let counts = [
        count("dev server", &[ItemKind::DevServer, ItemKind::Task]),
        count("coding agent", &[ItemKind::CodingAgent]),
        count("notebook server", &[ItemKind::NotebookServer]),
        count("container", &[ItemKind::Container, ItemKind::DevContainer]),
    ];
    let counts: Vec<_> = counts.into_iter().flatten().collect();
    (!counts.is_empty()).then(|| format!("Running: {}", counts.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::super::overview::tests::{in_group, item, needs, sections, used};
    use super::*;
    use ItemKind::*;

    fn with(labels: &[&str], mut item: QuickActionItem) -> QuickActionItem {
        let action = |label: &&str| QuickAction {
            section: String::new(),
            item: item.id.clone(),
            label: label.to_string(),
            title: item.label.clone(),
            question: None,
            command: None,
        };
        item.actions = labels.iter().map(action).collect();
        item
    }

    const DEV: &[&str] = &["Stop", "Restart", "Log", "Terminal", "Open in VS Code"];

    fn dev(text: &str, is_active: bool) -> QuickActionItem {
        let labels = if is_active { DEV } else { &["Start", "Log"] };
        with(labels, item(DevContainer, text, is_active))
    }

    fn panel(items: &[QuickActionItem], ids: &[&str]) -> HostPanel {
        let sections = sections(items.to_vec());
        let used = used(&sections, ids);
        quick_action_panel(sections, used, None, None)
    }

    /// "title: buttons | menu".
    fn look(rows: &[PanelRow]) -> Vec<String> {
        let labels = |all: &[QuickAction]| {
            let labels: Vec<_> = all.iter().map(|a| a.label.as_str()).collect();
            labels.join(", ")
        };
        let row =
            |r: &PanelRow| format!("{}: {} | {}", r.title, labels(&r.buttons), labels(&r.menu));
        rows.iter().map(row).collect()
    }

    #[test]
    fn each_row_shows_the_obvious_action_and_the_others_behind_the_menu() {
        let listens = QuickActionItem {
            listens: true,
            ..item(Task, "app serve", true)
        };
        let found = panel(
            &[
                needs(with(&DEV[..4], item(Container, "app db", true))),
                needs(with(
                    &["Approve", "Deny"],
                    item(CodingAgent, "app asks", true),
                )),
                needs(with(&["Stop"], item(CodingAgent, "app waits", true))),
                with(&["Stop", "Log"], item(Task, "app build", true)),
                listens,
                dev("app sad_wu", true),
                item(CodingAgent, "app busy", true),
                item(Container, "- x", true),
                item(Container, "- y", true),
                item(Container, "- z", false),
                item(DevServer, "app vite", true),
            ],
            &[],
        );
        let needs = [
            "asks: Approve, Deny | ",
            "waits:  | Stop",
            "db: Log | Restart, Stop, Terminal",
        ];
        assert_eq!(look(&found.needs), needs);
        let others = [
            "build: Log | Stop",
            "app: Open in VS Code, Terminal | Log, Restart, Stop",
        ];
        assert_eq!(look(&found.others), others);
        assert_eq!(found.more_needs, None);
        let running = "Running: 2 dev servers, 1 coding agent, 2 containers";
        assert_eq!(found.running.as_deref(), Some(running));
    }

    #[test]
    fn a_failure_offers_its_log_first() {
        let items = [
            needs(with(
                &["Run", "Log"],
                in_group("~/app", item(Task, "app test", false)),
            )),
            needs(with(
                &["Start", "Log"],
                item(NotebookServer, "app lab", false),
            )),
        ];
        let found = panel(&items, &[]);
        assert_eq!(look(&found.needs), ["test: Log | Run", "lab: Log | Start"]);
        assert_eq!(found.needs[0].tone, QuickActionTone::Failed);
        assert_eq!(found.needs[0].subtitle, "~/app");
        assert_eq!((found.others, found.running), (vec![], None));
    }

    #[test]
    fn at_most_three_rows_need_the_user_and_the_others_are_one_line() {
        let items: Vec<_> = (1..=5)
            .map(|n| needs(item(CodingAgent, &format!("app a{n}"), true)))
            .collect();
        let more = |n: usize| {
            let found = panel(&items[..n], &[]);
            // The line stands for them, so they are not counted again.
            assert_eq!(found.running, None);
            (found.needs.len(), found.more_needs)
        };
        assert_eq!(more(3), (3, None));
        assert_eq!(more(4), (3, Some("1 more needs you".into())));
        assert_eq!(more(5), (3, Some("2 more need you".into())));
    }

    #[test]
    fn continue_is_the_project_used_last_that_has_a_dev_container() {
        let items = [
            dev("a d1", false),
            dev("b d2", true),
            dev("c d3", true),
            item(Task, "a t", false),
            item(Task, "x u", false),
        ];
        let next = |ids: &[&str]| look(&panel(&items, ids).others);
        // By any item of the project. x has no dev container.
        assert_eq!(next(&["u", "t", "d2"]), ["a: Start | Log"]);
        let b = "b: Open in VS Code, Terminal | Log, Restart, Stop";
        assert_eq!(next(&["d2", "t"]), [b]);
        // Nothing used: only if exactly one runs.
        assert!(next(&[]).is_empty());
        assert_eq!(look(&panel(&items[..2], &[]).others), [b]);
        assert!(panel(&items[..1], &[]).others.is_empty());
    }

    #[test]
    fn continue_follows_a_dev_container_made_again() {
        let made = |id: &str, is_active| QuickActionItem {
            lasting_key: Some("dev container /home/me/app".into()),
            ..dev(&format!("app {id}"), is_active)
        };
        let before = sections(vec![made("old", true)]);
        let used = used(&before, &["old"]);
        let now = sections(vec![
            made("old", false),
            made("new", true),
            dev("b d", true),
        ]);
        let found = quick_action_panel(now, used, None, None);
        assert_eq!(found.others[0].item, "new");
    }

    #[test]
    fn continue_needs_an_editor_or_a_terminal_and_no_row_of_its_own() {
        let off = Some(AppChoice::Off);
        let rows =
            |item: QuickActionItem, terminal: &Option<AppChoice>, editor: &Option<AppChoice>| {
                let all = super::super::open::shown_quick_actions(
                    sections(vec![item]),
                    terminal.clone(),
                    editor.clone(),
                );
                let used = used(&all, &["d"]);
                look(&quick_action_panel(all, used, terminal.clone(), editor.clone()).others)
            };
        let terminal = ["a: Terminal | Log, Restart, Stop"];
        assert_eq!(rows(dev("a d", true), &None, &off), terminal);
        let editor = ["a: Open in VS Code | Log, Restart, Stop"];
        assert_eq!(rows(dev("a d", true), &off, &None), editor);
        for runs in [true, false] {
            assert!(rows(dev("a d", runs), &off, &off).is_empty());
        }
        let found = panel(&[needs(dev("a d", true))], &["d"]);
        let trouble = "Dev container: Log | Restart, Stop, Terminal, Open in VS Code";
        assert_eq!(look(&found.needs), [trouble]);
        assert_eq!(found.needs[0].subtitle, "a · d");
        assert!(found.others.is_empty());
    }
}
