//! The live Norms page: the declared settings of the link and the owner's change of one (R-143, R-144, R-125).

use kapel_link::{Action, ClauseMark, DeclaredGroup, DeclaredRow, Norm as LinkNorm, NormsPage, Page, Query};

use super::Live;
use super::card::date;
use crate::data::Refusal;
use crate::data::norms::{Mark, Norm, NormsSource, Setting, SettingChange, SettingGroup};

/// A declared setting of the link as a setting of the window, with the latest change of its history.
fn setting(mut row: DeclaredRow) -> Setting {
    let change = row.history.pop().map(|change| SettingChange {
        who: change.who,
        when: date(change.at_ms),
        why: change.why,
    });
    Setting {
        name: row.name,
        value: row.value,
        is_default: row.is_default,
        change,
        norm: row.norm,
        clause: row.clause,
        choices: row.choices,
    }
}

/// A group of the link with the clause counts the page gives for it.
fn group(group: DeclaredGroup, page: &NormsPage) -> SettingGroup {
    let counts = page.group_clauses.iter().find(|c| c.group == group.name);
    SettingGroup {
        held_by_checks: counts.map_or(0, |c| c.held_by_checks),
        switched_off: counts.map_or(0, |c| c.switched_off),
        name: group.name,
        settings: group.rows.into_iter().map(setting).collect(),
    }
}

fn norm(norm: LinkNorm) -> Norm {
    let clauses = norm.clauses.into_iter().map(|clause| {
        let mark = match clause.mark {
            ClauseMark::Held { holders } => Mark::Held(holders.into_iter().map(|h| (h.kind, h.id)).collect()),
            ClauseMark::Off { reason } => Mark::Off(reason),
            ClauseMark::TextOnly => Mark::TextOnly,
            ClauseMark::Gap => Mark::Gap,
        };
        (clause.title, mark)
    });
    Norm {
        clauses: clauses.collect(),
        name: norm.name,
        version: norm.version,
    }
}

impl Live {
    fn norms_page(&self, project: &str) -> Option<NormsPage> {
        let query = Query::Norms {
            project: project.to_owned(),
        };
        match self.page(&query) {
            Some(Page::Norms(page)) => Some(page),
            _ => None,
        }
    }
}

impl NormsSource for Live {
    fn setting_groups(&self, project: &str) -> Vec<SettingGroup> {
        let Some(mut page) = self.norms_page(project) else {
            return Vec::new();
        };
        let groups = std::mem::take(&mut page.groups);
        groups.into_iter().map(|g| group(g, &page)).collect()
    }

    fn norms(&self, project: &str) -> Vec<Norm> {
        let page = self.norms_page(project);
        page.map_or_else(Vec::new, |page| page.norms.into_iter().map(norm).collect())
    }

    fn set_setting(&mut self, project: &str, name: &str, value: &str, why: &str) -> Result<(), Refusal> {
        self.act(&Action::SetDeclared {
            project: project.to_owned(),
            name: name.to_owned(),
            value: value.to_owned(),
            why: why.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{DeclaredChange, Done, GroupClauses, LinkError, NormClause, SettingClass, SettingLevel};

    use super::super::tests::live;
    use super::*;

    fn change(why: &str, at_ms: u64) -> DeclaredChange {
        DeclaredChange {
            was: "on".to_owned(),
            became: "off".to_owned(),
            who: "owner".to_owned(),
            at_ms,
            why: why.to_owned(),
            level: SettingLevel::Project,
        }
    }

    #[test]
    fn groups_are_mapped_with_the_latest_change_and_a_change_is_sent() {
        let row = DeclaredRow {
            name: "tls".to_owned(),
            group: "net".to_owned(),
            class: SettingClass::Quality,
            value: "off".to_owned(),
            choices: vec!["off".to_owned(), "on".to_owned()],
            is_default: false,
            default_reason: "because".to_owned(),
            norm: Some("n".to_owned()),
            clause: Some("1".to_owned()),
            history: vec![change("first", 0), change("last", 86_400_000)],
        };
        let page = NormsPage {
            groups: vec![DeclaredGroup {
                name: "net".to_owned(),
                rows: vec![row],
            }],
            norms: vec![LinkNorm {
                name: "n".to_owned(),
                version: "2".to_owned(),
                clauses: vec![NormClause {
                    id: "1".to_owned(),
                    title: "t".to_owned(),
                    mark: ClauseMark::Off { reason: "r".to_owned() },
                }],
            }],
            group_clauses: vec![GroupClauses {
                group: "net".to_owned(),
                held_by_checks: 3,
                switched_off: 1,
            }],
        };
        let (mut source, sent) = live(Ok(Page::Norms(page)), Ok(Done { seq: None }));
        let expected = Setting {
            name: "tls".to_owned(),
            value: "off".to_owned(),
            is_default: false,
            change: Some(SettingChange {
                who: "owner".to_owned(),
                when: "02.01".to_owned(),
                why: "last".to_owned(),
            }),
            norm: Some("n".to_owned()),
            clause: Some("1".to_owned()),
            choices: vec!["off".to_owned(), "on".to_owned()],
        };
        let groups = source.setting_groups("p");
        let expected = SettingGroup {
            name: "net".to_owned(),
            settings: vec![expected],
            held_by_checks: 3,
            switched_off: 1,
        };
        assert_eq!(groups, [expected]);
        let clauses = vec![("t".to_owned(), Mark::Off("r".to_owned()))];
        assert_eq!(source.norms("p")[0].clauses, clauses);
        assert_eq!(NormsSource::set_setting(&mut source, "p", "tls", "on", "w"), Ok(()));
        let action = Action::SetDeclared {
            project: "p".to_owned(),
            name: "tls".to_owned(),
            value: "on".to_owned(),
            why: "w".to_owned(),
        };
        assert_eq!(*sent.borrow(), [action]);
    }

    #[test]
    fn a_failed_link_gives_no_groups_and_refuses_the_change() {
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (mut source, _) = live(Err(error.clone()), Err(error));
        assert!(source.setting_groups("p").is_empty());
        let set = NormsSource::set_setting(&mut source, "p", "tls", "on", "w");
        assert_eq!(set, Err(Refusal::Unavailable));
    }
}
