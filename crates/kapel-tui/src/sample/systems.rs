//! Sample data of the Systems page.

use super::Sample;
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

/// Sample state of the Systems page.
pub struct State {
    /// The systems; their projects and security requests are filled in when they are read.
    pub systems: Vec<SystemInfo>,
}

impl Default for State {
    fn default() -> Self {
        let standard = system(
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
        quick.sessions = vec!["quick-fixes".to_owned()];
        Self {
            systems: vec![standard, quick],
        }
    }
}

/// A system that is not archived and has no session.
fn system(name: &str, description: &str, parts: &[PartRow], history: &[(&str, &str)]) -> SystemInfo {
    let parts = parts.iter().map(|(title, lines)| {
        let lines = lines.iter().map(|line| (*line).to_owned());
        ((*title).to_owned(), lines.collect())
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::projects::ProjectsSource;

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
}
