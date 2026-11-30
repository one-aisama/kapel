//! The parts of a system listed for display, each with a description and a storage location (R-084).

use crate::content::Part;
use crate::system::System;

/// A section of the display of a system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewSection {
    LogicAndSequence,
    Utilities,
    GuardsAndHooks,
    Watchers,
    Counters,
    Rules,
    Checks,
    Documentation,
}

impl ViewSection {
    /// Every section, in display order.
    pub const ALL: [ViewSection; 8] = [
        Self::LogicAndSequence,
        Self::Utilities,
        Self::GuardsAndHooks,
        Self::Watchers,
        Self::Counters,
        Self::Rules,
        Self::Checks,
        Self::Documentation,
    ];

    /// The English title of the section.
    pub fn label(self) -> &'static str {
        match self {
            Self::LogicAndSequence => "Logic and sequence",
            Self::Utilities => "Utilities",
            Self::GuardsAndHooks => "Guards and hooks",
            Self::Watchers => "Watchers",
            Self::Counters => "Counters",
            Self::Rules => "Rules",
            Self::Checks => "Checks",
            Self::Documentation => "Documentation",
        }
    }
}

/// One element as displayed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    pub description: String,
    pub location: String,
}

fn item(id: &str, description: &str, location: &str) -> Item {
    Item {
        id: id.into(),
        description: description.into(),
        location: location.into(),
    }
}

fn from_part(part: &Part) -> Item {
    item(&part.id, &part.description, &part.location)
}

/// The items of one section of a system, in display order.
pub fn items(system: &System, section: ViewSection) -> Vec<Item> {
    let parts = |list: &[Part]| list.iter().map(from_part).collect();
    match section {
        ViewSection::LogicAndSequence => {
            let location = format!("{}/logic", system.name);
            let logic = (!system.logic.trim().is_empty()).then(|| item("logic", &system.logic, &location));
            logic.into_iter().chain(system.steps.iter().map(from_part)).collect()
        }
        ViewSection::Utilities => parts(&system.utilities),
        ViewSection::Watchers => parts(&system.watchers),
        ViewSection::Counters => parts(&system.counters),
        ViewSection::Rules => parts(&system.rules),
        ViewSection::GuardsAndHooks | ViewSection::Checks | ViewSection::Documentation => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::tests::system;

    fn part(id: &str) -> Part {
        Part {
            id: id.into(),
            description: format!("about {id}"),
            location: format!("at/{id}"),
            body: "b".into(),
        }
    }

    fn about(id: &str) -> Item {
        item(id, &format!("about {id}"), &format!("at/{id}"))
    }

    #[test]
    fn parts_sections_list_their_own_parts_in_order() {
        let mut web = system("web");
        web.steps = vec![part("plan"), part("build")];
        web.utilities = vec![part("search")];
        web.watchers = vec![part("watch")];
        web.counters = vec![part("count")];
        web.rules = vec![part("english")];
        let logic = item("logic", "build in steps", "web/logic");
        let expected = [
            (
                ViewSection::LogicAndSequence,
                vec![logic, about("plan"), about("build")],
            ),
            (ViewSection::Utilities, vec![about("search")]),
            (ViewSection::Watchers, vec![about("watch")]),
            (ViewSection::Counters, vec![about("count")]),
            (ViewSection::Rules, vec![about("english")]),
        ];
        for (section, expected) in expected {
            assert_eq!(items(&web, section), expected, "{}", section.label());
        }
    }

    #[test]
    fn blank_logic_has_no_item() {
        let mut web = system("web");
        web.logic = "  ".into();
        web.steps = vec![part("plan")];
        assert_eq!(items(&web, ViewSection::LogicAndSequence), [about("plan")]);
    }
}
