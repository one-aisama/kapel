//! The mapping of the versions page of the link to the project card (R-080, R-081).

use kapel_link::{VersionRow, VersionsPage};

use crate::data::card::{VersionLine, VersionState, Versions};

/// The group headings and entries of a list of changes, without the version heading.
fn changes(markdown: &str) -> Vec<String> {
    markdown
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with("## ["))
        .map(|l| l.strip_prefix("### ").unwrap_or(l).to_owned())
        .collect()
}

fn line(waits: bool, row: VersionRow) -> VersionLine {
    let state = match (row.declined, row.stable, waits) {
        (true, _, _) => VersionState::Declined,
        (false, true, _) => VersionState::Released,
        (false, false, true) => VersionState::Waits,
        (false, false, false) => VersionState::Fast,
    };
    let (kept, build, folder) = match row.kept {
        Some(record) => {
            let short: String = record.commit.chars().take(7).collect();
            let commands = record.commands.join("; ");
            let build = format!("{short} {} {commands}", record.package_version);
            let files = record.files.into_iter().map(|f| (f.path, f.sha256));
            (files.collect(), Some(build), record.folder)
        }
        None => (Vec::new(), None, None),
    };
    VersionLine {
        version: row.version,
        state,
        commit: Some(row.commit),
        restored_of: row.restored_of,
        kept,
        build,
        changes: row.changelog.as_deref().map(changes).unwrap_or_default(),
        folder,
    }
}

/// A stable version is released; the newest version that is not stable and sits above the current
/// stable one (or the newest when none is stable) waits for the owner's word; the others stay
/// fast. A declined version is shown as declined and never waits.
pub(super) fn versions(page: VersionsPage) -> Versions {
    let current = page.current_stable;
    let above = page
        .versions
        .iter()
        .position(|r| Some(&r.version) == current.as_ref())
        .unwrap_or(page.versions.len());
    let waiting = page.versions.iter().take(above).position(|r| !r.stable && !r.declined);
    let rows = page.versions.into_iter().enumerate();
    Versions {
        current_stable: current,
        release_files_off: page.release_files_off,
        rows: rows.map(|(at, row)| line(Some(at) == waiting, row)).collect(),
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{Done, KeptFile, KeptRow, LinkError, Page};

    use super::*;
    use crate::data::card::CardSource;
    use crate::live::tests::live;

    fn row(version: &str, stable: bool) -> VersionRow {
        VersionRow {
            version: version.to_owned(),
            snapshot: 1,
            commit: format!("c{version}"),
            stable,
            restored_of: None,
            declined: false,
            kept: None,
            changelog: None,
            waits_slot: false,
        }
    }

    fn states(rows: Vec<VersionRow>, current_stable: Option<&str>) -> Vec<VersionState> {
        let page = Page::ProjectVersions(VersionsPage {
            current_stable: current_stable.map(str::to_owned),
            versions: rows,
            release_files_off: false,
        });
        let shown = live(Ok(page), Ok(Done { seq: None })).0.versions("p");
        shown
            .map(|v| v.rows.iter().map(|l| l.state).collect())
            .unwrap_or_default()
    }

    #[test]
    fn the_newest_unreleased_version_waits_and_older_ones_are_fast() {
        let rows = vec![row("4", false), row("3", false), row("2", true), row("1", false)];
        let expected = [
            VersionState::Waits,
            VersionState::Fast,
            VersionState::Released,
            VersionState::Fast,
        ];
        assert_eq!(states(rows, Some("2")), expected);
        let rows = vec![row("2", false), row("1", false)];
        assert_eq!(states(rows, None), [VersionState::Waits, VersionState::Fast]);
    }

    #[test]
    fn a_declined_row_is_declined_and_the_next_one_waits() {
        let mut declined = row("2", false);
        declined.declined = true;
        let rows = vec![declined, row("1", false)];
        assert_eq!(states(rows, None), [VersionState::Declined, VersionState::Waits]);
    }

    #[test]
    fn a_newest_stable_version_leaves_nothing_waiting() {
        let rows = vec![row("2", true), row("1", false)];
        assert_eq!(states(rows, Some("2")), [VersionState::Released, VersionState::Fast]);
    }

    #[test]
    fn an_older_current_stable_lets_the_version_above_it_wait() {
        let rows = vec![row("3", true), row("2", false), row("1", true)];
        let expected = [VersionState::Released, VersionState::Waits, VersionState::Released];
        assert_eq!(states(rows, Some("1")), expected);
    }

    #[test]
    fn the_line_keeps_the_commit_and_the_restored_version() {
        let mut restored = row("3", true);
        restored.restored_of = Some("1".to_owned());
        let page = Page::ProjectVersions(VersionsPage {
            current_stable: Some("3".to_owned()),
            versions: vec![restored],
            release_files_off: false,
        });
        let shown = live(Ok(page), Ok(Done { seq: None })).0.versions("p");
        let line = shown.and_then(|v| v.rows.into_iter().next());
        assert_eq!(
            line.map(|l| (l.commit, l.restored_of)),
            Some((Some("c3".to_owned()), Some("1".to_owned())))
        );
    }

    #[test]
    fn the_kept_files_the_build_record_and_the_off_flag_are_mapped() {
        let mut kept = row("1", true);
        kept.kept = Some(KeptRow {
            files: vec![KeptFile {
                path: "app.bin".to_owned(),
                sha256: "ab12".to_owned(),
            }],
            commit: "0123456789".to_owned(),
            package_version: 3,
            commands: vec!["make".to_owned(), "make check".to_owned()],
            folder: Some("/kept/1".to_owned()),
        });
        kept.changelog = Some("## [1] - today\n\n### Added\n\n- Search\n".to_owned());
        let page = Page::ProjectVersions(VersionsPage {
            current_stable: None,
            versions: vec![kept],
            release_files_off: true,
        });
        let shown = live(Ok(page), Ok(Done { seq: None })).0.versions("p");
        assert_eq!(shown.as_ref().map(|v| v.release_files_off), Some(true));
        let line = shown.and_then(|v| v.rows.into_iter().next());
        let listed = line.as_ref().map(|l| (l.changes.clone(), l.folder.clone()));
        let expected = vec!["Added".to_owned(), "- Search".to_owned()];
        assert_eq!(listed, Some((expected, Some("/kept/1".to_owned()))));
        assert_eq!(
            line.map(|l| (l.kept, l.build)),
            Some((
                vec![("app.bin".to_owned(), "ab12".to_owned())],
                Some("0123456 3 make; make check".to_owned())
            ))
        );
    }

    #[test]
    fn a_failed_link_gives_no_versions() {
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (failed, _) = live(Err(error.clone()), Err(error));
        assert_eq!(failed.versions("p"), None);
    }
}
