//! Reminders to update an editor at home. They must survive a restart of the app.

use crate::settings::replace_file;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::sync::Mutex;

#[derive(Default)]
pub(crate) struct Reminders {
    /// None = not kept.
    file: Option<String>,
    state: Mutex<State>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// `Editor::quality`
    reminders: BTreeSet<String>,
}

impl Reminders {
    /// A missing or broken file means no reminders: it holds nothing that the user typed.
    pub fn load(file: Option<String>) -> Reminders {
        let text = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok());
        let state = text.and_then(|t| serde_json::from_str(&t).ok());
        Reminders {
            file,
            state: Mutex::new(state.unwrap_or_default()),
        }
    }

    pub fn all(&self) -> Vec<String> {
        self.state
            .lock()
            .unwrap()
            .reminders
            .iter()
            .cloned()
            .collect()
    }

    pub fn has(&self, quality: &str) -> bool {
        self.state.lock().unwrap().reminders.contains(quality)
    }

    /// On an error nothing changes: a reminder that is not saved would be a false promise.
    pub fn set(&self, quality: &str, on: bool) -> Result<(), String> {
        let mut state = self.state.lock().unwrap();
        let mut new = state.clone();
        if on {
            new.reminders.insert(quality.into());
        } else {
            new.reminders.remove(quality);
        }
        self.save(&new)?;
        *state = new;
        Ok(())
    }

    /// Removes the reminder, even if the file cannot be written. True = there was one.
    pub fn take(&self, quality: &str) -> bool {
        let mut state = self.state.lock().unwrap();
        let had = state.reminders.remove(quality);
        if had {
            let _ = self.save(&state);
        }
        had
    }

    fn save(&self, state: &State) -> Result<(), String> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        let text = serde_json::to_string_pretty(state).map_err(|e| e.to_string())?;
        replace_file(file, &(text + "\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_dir::TestDir;

    #[test]
    fn reminders_survive_a_restart() {
        let dir = TestDir::new();
        let load = || Reminders::load(Some(dir.path("new folder/state.json")));
        let first = load();
        assert_eq!(first.all(), [""; 0]);
        first.set("stable", true).unwrap();
        first.set("insider", true).unwrap();
        first.set("insider", false).unwrap();
        let second = load();
        assert_eq!(second.all(), ["stable"]);
        assert!(second.take("stable"));
        assert!(!second.take("stable"));
        assert!(!load().has("stable"), "shown before the restart");
    }

    #[test]
    fn a_broken_file_means_no_reminders() {
        let dir = TestDir::new();
        let file = dir.path("state.json");
        std::fs::write(&file, "{ not json").unwrap();
        let reminders = Reminders::load(Some(file));
        assert_eq!(reminders.all(), [""; 0]);
        reminders.set("stable", true).unwrap();
        assert!(reminders.has("stable"));
    }

    #[test]
    fn a_reminder_that_cannot_be_saved_is_not_set() {
        let dir = TestDir::new();
        // A folder is in the way.
        std::fs::create_dir(dir.path("state.json")).unwrap();
        let reminders = Reminders::load(Some(dir.path("state.json")));
        assert!(reminders.set("stable", true).is_err());
        assert!(!reminders.has("stable"));
    }
}
