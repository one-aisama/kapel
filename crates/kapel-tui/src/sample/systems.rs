//! Sample data of the Systems page.

use kapel_link::{SystemItem, SystemVersion};

use super::Sample;
use crate::data::Refusal;
use crate::data::notices::{NoticeKind, NoticeSource, Target};
use crate::data::projects::ProjectState;
use crate::data::systems::{SystemInfo, SystemsSource};

/// Title and lines of a part of a system.
type PartRow = (&'static str, &'static [&'static str]);

const STANDARD_PARTS: [PartRow; 5] = [
    (
        "Logic",
        &[
            "a structure item is split into tasks",
            "a task goes into a line",
            "nothing is merged into the branch without a review",
        ],
    ),
    ("Sequence", &["structure → task → review → merge → version"]),
    ("Utilities", &["job start", "branch merge", "report build"]),
    ("Hooks", &["before a file is written", "after a job", "before a merge"]),
    (
        "Rules",
        &[
            "security: writing only into the project folder",
            "security: secrets stay out of the journal",
            "code style",
        ],
    ),
];

const QUICK_PARTS: [PartRow; 5] = [
    ("Logic", &["a fix goes straight into a line"]),
    ("Sequence", &["fix → job → merge"]),
    ("Utilities", &["job start"]),
    ("Hooks", &["after a job"]),
    ("Rules", &["security: writing only into the project folder"]),
];

/// When and what, the latest change first.
const STANDARD_HISTORY: [(&str, &str); 3] = [
    ("yesterday", "a hook before a merge added"),
    ("3 days ago", "a style rule made precise"),
    ("a week ago", "the job start utility replaced"),
];

const QUICK_HISTORY: [(&str, &str); 1] = [("2 days ago", "created as a copy of \"Standard build\"")];

/// Version, session and description of a package, the newest first.
const STANDARD_PACKAGES: [(u32, &str, &str); 2] = [
    (2, "build-change", "a hook before a merge added"),
    (1, "build-start", "the first package"),
];

/// Sample state of the Systems page.
pub struct State {
    /// The systems; their projects and security requests are filled in when they are read.
    pub systems: Vec<SystemInfo>,
}

impl Default for State {
    fn default() -> Self {
        let mut standard = system(
            "Standard build",
            "Full cycle: sessions, lines, review, merge, releases.",
            &STANDARD_PARTS,
            &STANDARD_HISTORY,
        );
        let mut quick = system(
            "Quick fixes",
            "Short cycle of small fixes: one line, review by choice.",
            &QUICK_PARTS,
            &QUICK_HISTORY,
        );
        let package = |(version, session, description): (u32, &str, &str)| SystemVersion {
            version,
            session: session.to_owned(),
            location: format!("packages/{version}"),
            description: description.to_owned(),
        };
        standard.packages = STANDARD_PACKAGES.map(package).to_vec();
        quick.sessions = vec!["quick-fixes".to_owned()];
        Self {
            systems: vec![standard, quick],
        }
    }
}

/// A system that is not archived and has no session.
fn system(name: &str, description: &str, parts: &[PartRow], history: &[(&str, &str)]) -> SystemInfo {
    let parts = parts.iter().map(|(title, lines)| {
        let items = lines.iter().enumerate().map(|(at, line)| {
            let id = format!("{}-{}", title.to_lowercase(), at + 1);
            SystemItem {
                location: format!("parts/{id}"),
                id,
                description: (*line).to_owned(),
            }
        });
        ((*title).to_owned(), items.collect())
    });
    let history = history
        .iter()
        .map(|(when, what)| ((*when).to_owned(), (*what).to_owned()));
    SystemInfo {
        name: name.to_owned(),
        description: description.to_owned(),
        archived: false,
        used_by: Vec::new(),
        parts: parts.collect(),
        packages: Vec::new(),
        history: history.collect(),
        sessions: Vec::new(),
        pending_security: false,
    }
}

impl SystemsSource for Sample {
    fn systems(&self) -> Vec<SystemInfo> {
        let notices = self.notices();
        let mut systems = self.systems.systems.clone();
        for system in &mut systems {
            let projects = self.projects.projects.iter();
            let using = projects.filter(|p| p.state != ProjectState::Archived && p.system == system.name);
            system.used_by = using.map(|p| p.name.clone()).collect();
            let target = Target::System(system.name.clone());
            system.pending_security = notices
                .iter()
                .any(|n| n.kind == NoticeKind::Security && n.target == target);
        }
        systems
    }

    fn copy_system(&mut self, name: &str) -> Result<(), Refusal> {
        let systems = &mut self.systems.systems;
        let source = systems.iter().find(|s| s.name == name).ok_or(Refusal::NotFound)?;
        let copy_name = format!("{name} (copy)");
        if systems.iter().any(|s| s.name == copy_name) {
            return Err(Refusal::Already);
        }
        let line = format!("created as a copy of \"{name}\"");
        let copy = SystemInfo {
            name: copy_name,
            archived: false,
            packages: Vec::new(),
            history: vec![("now".to_owned(), line)],
            sessions: Vec::new(),
            ..source.clone()
        };
        systems.push(copy);
        Ok(())
    }

    fn archive_system(&mut self, name: &str) -> Result<(), Refusal> {
        let found = self.systems().into_iter().find(|s| s.name == name);
        let used_by = found.ok_or(Refusal::NotFound)?.used_by;
        if !used_by.is_empty() {
            return Err(Refusal::UsedBy(used_by));
        }
        let found = self.systems.systems.iter_mut().find(|s| s.name == name);
        let system = found.ok_or(Refusal::NotFound)?;
        if system.archived {
            return Err(Refusal::Already);
        }
        system.archived = true;
        Ok(())
    }

    fn start_system_session(&mut self, name: Option<&str>) -> Result<String, Refusal> {
        let Some(name) = name else {
            return Ok(self.sessions.start_system("new system"));
        };
        let found = self.systems.systems.iter_mut().find(|s| s.name == name);
        let system = found.ok_or(Refusal::NotFound)?;
        let id = self.sessions.start_system(&format!("change of \"{name}\""));
        system.sessions.push(id.clone());
        Ok(id)
    }

    fn set_role_model(&mut self, system: &str, role: &str, model: &str, why: &str) -> Result<(), Refusal> {
        let found = self.systems.systems.iter_mut().find(|s| s.name == system);
        let line = format!("the model of {role} set to {model}: {why}");
        found
            .ok_or(Refusal::NotFound)?
            .history
            .insert(0, ("now".to_owned(), line));
        Ok(())
    }

    fn set_usage_action(&mut self, system: &str, action: &str) -> Result<(), Refusal> {
        if !matches!(action, "stop" | "hand_over") {
            return Err(Refusal::Invalid);
        }
        let found = self.systems.systems.iter_mut().find(|s| s.name == system);
        let line = format!("at the usage threshold: {action}");
        found
            .ok_or(Refusal::NotFound)?
            .history
            .insert(0, ("now".to_owned(), line));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::projects::ProjectsSource;
    use crate::data::sessions::{Place, SessionsSource};

    #[test]
    fn used_by_follows_the_sample_projects() {
        let mut sample = Sample::default();
        let used = |sample: &Sample| -> Vec<(String, Vec<String>)> {
            let systems = sample.systems().into_iter();
            systems.map(|s| (s.name, s.used_by)).collect()
        };
        let expected = |standard: &[&str], quick: &[&str]| {
            [("Standard build", standard), ("Quick fixes", quick)]
                .map(|(name, projects)| {
                    let projects = projects.iter().map(|p| (*p).to_owned());
                    (name.to_owned(), projects.collect::<Vec<_>>())
                })
                .to_vec()
        };
        assert_eq!(used(&sample), expected(&["shop-bot", "kapel"], &["crm-sync"]));
        assert_eq!(sample.archive_project("crm-sync"), Ok(()));
        assert_eq!(used(&sample), expected(&["shop-bot", "kapel"], &[]));
    }

    #[test]
    fn archive_is_refused_while_used() {
        let mut sample = Sample::default();
        let used = Refusal::UsedBy(vec!["crm-sync".to_owned()]);
        assert_eq!(sample.archive_system("Quick fixes"), Err(used));
        assert!(!sample.systems()[1].archived);
        assert_eq!(sample.archive_project("crm-sync"), Ok(()));
        assert_eq!(sample.archive_system("Quick fixes"), Ok(()));
        assert!(sample.systems()[1].archived);
        assert_eq!(sample.archive_system("Quick fixes"), Err(Refusal::Already));
        assert_eq!(sample.archive_system("nope"), Err(Refusal::NotFound));
    }

    #[test]
    fn a_copy_appears_with_its_history_line() {
        let mut sample = Sample::default();
        assert_eq!(sample.copy_system("Quick fixes"), Ok(()));
        let systems = sample.systems();
        let copy = &systems[2];
        assert_eq!(copy.name, "Quick fixes (copy)");
        assert_eq!(copy.parts, systems[1].parts);
        assert!(copy.used_by.is_empty() && copy.sessions.is_empty());
        let line = "created as a copy of \"Quick fixes\"".to_owned();
        assert_eq!(copy.history, [("now".to_owned(), line)]);
        assert_eq!(sample.copy_system("Quick fixes"), Err(Refusal::Already));
        assert_eq!(sample.copy_system("nope"), Err(Refusal::NotFound));
    }

    #[test]
    fn a_started_session_exists_in_the_sessions() {
        let mut sample = Sample::default();
        let before = sample.sessions().len();
        let changing = sample.start_system_session(Some("Standard build"));
        let creating = sample.start_system_session(None);
        assert_ne!(changing, creating);
        assert_eq!(sample.systems()[0].sessions, Vec::from_iter(changing.clone()));
        let sessions = sample.sessions();
        assert_eq!(sessions.len(), before + 2);
        for id in [changing, creating] {
            let found = sessions.iter().find(|s| Ok(&s.id) == id.as_ref());
            assert_eq!(found.map(|s| s.place), Some(Place::System));
        }
        assert_eq!(sample.start_system_session(Some("nope")), Err(Refusal::NotFound));
        assert_eq!(sample.sessions().len(), before + 2);
    }

    #[test]
    fn a_setting_is_recorded_in_the_history() {
        let mut sample = Sample::default();
        assert_eq!(sample.set_role_model("Quick fixes", "runner", "m", "cheaper"), Ok(()));
        assert_eq!(sample.set_usage_action("Quick fixes", "hand_over"), Ok(()));
        let history = &sample.systems()[1].history;
        assert_eq!(history[0].1, "at the usage threshold: hand_over");
        assert_eq!(history[1].1, "the model of runner set to m: cheaper");
        assert_eq!(sample.set_usage_action("Quick fixes", "x"), Err(Refusal::Invalid));
        assert_eq!(sample.set_usage_action("nope", "stop"), Err(Refusal::NotFound));
        assert_eq!(sample.set_role_model("nope", "r", "m", "w"), Err(Refusal::NotFound));
    }
}
