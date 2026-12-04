//! The parts of a system listed for display, each with a description and a storage location (R-084).

use kapel_env::class::ElementKind;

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
    CodeMap,
}

impl ViewSection {
    /// Every section, in display order.
    pub const ALL: [ViewSection; 9] = [
        Self::LogicAndSequence,
        Self::Utilities,
        Self::GuardsAndHooks,
        Self::Watchers,
        Self::Counters,
        Self::Rules,
        Self::Checks,
        Self::Documentation,
        Self::CodeMap,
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
            Self::CodeMap => "Code map",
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
    item(&part.id, &described(part), &part.location)
}

/// The description of a part, followed by its role variants when it has any (R-013).
fn described(part: &Part) -> String {
    if part.roles.is_empty() {
        return part.description.clone();
    }
    let roles: Vec<_> = part.roles.iter().map(|role| role.label()).collect();
    format!("{} [{}]", part.description, roles.join(", "))
}

/// The package docs that are the code map, or all the others (R-084).
fn docs(system: &System, code_map: bool) -> Vec<Item> {
    let docs = system.package.docs.iter();
    let chosen = docs.filter(|d| (d.id == "code-map") == code_map);
    chosen.map(|d| item(&d.id, &d.id, &d.path)).collect()
}

/// An item with " (off)" appended to the description of a switched-off element.
fn switchable(id: &str, description: &str, location: &str, enabled: bool) -> Item {
    let mark = if enabled { "" } else { " (off)" };
    item(id, &format!("{description}{mark}"), location)
}

fn elements(system: &System, kind: ElementKind) -> impl Iterator<Item = Item> {
    let matching = system.package.elements.iter().filter(move |e| e.kind == kind);
    matching.map(|e| {
        let location = format!("{}/package/{}", system.name, e.id);
        switchable(&e.id, &e.text, &location, e.enabled)
    })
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
        ViewSection::Rules => {
            let own: Vec<Item> = parts(&system.rules);
            own.into_iter().chain(elements(system, ElementKind::Rule)).collect()
        }
        ViewSection::GuardsAndHooks => {
            let hooks = system
                .hooks
                .iter()
                .map(|h| switchable(&h.part.id, &described(&h.part), &h.part.location, h.enabled));
            elements(system, ElementKind::Guard).chain(hooks).collect()
        }
        ViewSection::Checks => elements(system, ElementKind::Check).collect(),
        ViewSection::Documentation => docs(system, false),
        ViewSection::CodeMap => docs(system, true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{ActionKind, Hook, Moment};
    use crate::store::tests::system;
    use kapel_env::class::{Class, Element, Topic};
    use kapel_env::package::DocEntry;
    use kapel_model::Role;

    const PACKAGE_SECTIONS: [ViewSection; 3] = [
        ViewSection::GuardsAndHooks,
        ViewSection::Checks,
        ViewSection::Documentation,
    ];

    fn element(id: &str, kind: ElementKind, enabled: bool) -> Element {
        Element {
            id: id.into(),
            kind,
            class: Class::Quality,
            topic: Topic::Other,
            enabled,
            text: format!("about {id}"),
        }
    }

    fn hook(id: &str, enabled: bool) -> Hook {
        Hook {
            part: part(id),
            moment: Moment::TurnEnd,
            action: ActionKind::Any,
            enabled,
            class: Class::Quality,
            topic: Topic::Other,
        }
    }

    fn doc(id: &str) -> DocEntry {
        DocEntry {
            id: id.into(),
            path: format!("docs/{id}.md"),
        }
    }

    fn packaged() -> System {
        let mut web = system("web");
        web.package.elements = vec![
            element("style", ElementKind::Check, true),
            element("secrets", ElementKind::Guard, true),
            element("lint", ElementKind::Check, false),
            element("network", ElementKind::Guard, false),
        ];
        web.hooks = vec![hook("format", true), hook("notify", false)];
        web.package.docs = vec![doc("guide"), doc("api")];
        web
    }

    #[test]
    fn package_sections_list_their_items_in_order() {
        let guards = vec![
            item("secrets", "about secrets", "web/package/secrets"),
            item("network", "about network (off)", "web/package/network"),
            about("format"),
            item("notify", "about notify (off)", "at/notify"),
        ];
        let checks = vec![
            item("style", "about style", "web/package/style"),
            item("lint", "about lint (off)", "web/package/lint"),
        ];
        let docs = vec![
            item("guide", "guide", "docs/guide.md"),
            item("api", "api", "docs/api.md"),
        ];
        for (section, expected) in PACKAGE_SECTIONS.into_iter().zip([guards, checks, docs]) {
            assert_eq!(items(&packaged(), section), expected, "{}", section.label());
        }
    }

    #[test]
    fn every_item_has_a_description_and_a_location() {
        let web = packaged();
        for listed in ViewSection::ALL.into_iter().flat_map(|s| items(&web, s)) {
            assert!(!listed.description.trim().is_empty(), "{}", listed.id);
            assert!(!listed.location.trim().is_empty(), "{}", listed.id);
        }
    }

    #[test]
    fn empty_package_gives_empty_lists() {
        let mut web = system("web");
        web.package.elements.clear();
        for section in PACKAGE_SECTIONS {
            assert_eq!(items(&web, section), [], "{}", section.label());
        }
    }

    fn part(id: &str) -> Part {
        Part {
            id: id.into(),
            description: format!("about {id}"),
            location: format!("at/{id}"),
            body: "b".into(),
            roles: Vec::new(),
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
    fn rule_elements_follow_the_rule_parts_and_stay_out_of_guards_and_checks() {
        let mut web = packaged();
        web.rules = vec![part("english")];
        let guards = items(&web, ViewSection::GuardsAndHooks);
        let checks = items(&web, ViewSection::Checks);
        web.package
            .elements
            .insert(0, element("naming", ElementKind::Rule, true));
        web.package.elements.push(element("tone", ElementKind::Rule, false));
        let rules = [
            about("english"),
            item("naming", "about naming", "web/package/naming"),
            item("tone", "about tone (off)", "web/package/tone"),
        ];
        assert_eq!(items(&web, ViewSection::Rules), rules);
        assert_eq!(items(&web, ViewSection::GuardsAndHooks), guards);
        assert_eq!(items(&web, ViewSection::Checks), checks);
    }

    #[test]
    fn setting_and_norm_elements_are_listed_in_no_section() {
        let mut web = packaged();
        let listed = |web: &System| ViewSection::ALL.map(|s| items(web, s));
        let before = listed(&web);
        web.package.elements.push(element("tls", ElementKind::Setting, true));
        web.package.elements.push(element("asvs", ElementKind::Norm, true));
        assert_eq!(listed(&web), before);
    }

    #[test]
    fn the_code_map_is_listed_apart_from_the_other_docs() {
        let mut web = system("web");
        web.package.docs = vec![doc("guide"), doc("code-map"), doc("api")];
        let others = [
            item("guide", "guide", "docs/guide.md"),
            item("api", "api", "docs/api.md"),
        ];
        let map = [item("code-map", "code-map", "docs/code-map.md")];
        assert_eq!(items(&web, ViewSection::Documentation), others);
        assert_eq!(items(&web, ViewSection::CodeMap), map);
    }

    #[test]
    fn role_variants_follow_the_description_of_a_part_and_a_hook() {
        let mut web = system("web");
        let mut rule = part("english");
        rule.roles = vec![Role::Center];
        web.rules = vec![rule];
        let mut format = hook("format", false);
        format.part.roles = vec![Role::Center, Role::Executor];
        web.package.elements.clear();
        web.hooks = vec![format];
        let rules = [item("english", "about english [center]", "at/english")];
        let described = "about format [center, executor] (off)";
        let hooks = [item("format", described, "at/format")];
        assert_eq!(items(&web, ViewSection::Rules), rules);
        assert_eq!(items(&web, ViewSection::GuardsAndHooks), hooks);
    }

    #[test]
    fn blank_logic_has_no_item() {
        let mut web = system("web");
        web.logic = "  ".into();
        web.steps = vec![part("plan")];
        assert_eq!(items(&web, ViewSection::LogicAndSequence), [about("plan")]);
    }
}
