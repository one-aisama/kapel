//! A system: an environment package plus a plan template and the other parts, with validation (R-011, R-012, R-084).

use std::collections::BTreeSet;

use kapel_env::class::{Class, CreateError, Element, ElementKind, Topic, create_element};
use kapel_env::counter::Counter;
use kapel_env::package::{Package, PackageError, Version};
use kapel_model::Role;
use serde::{Deserialize, Serialize};

use crate::content::{Hook, Part, PartError};

/// One saved system. Its guards, checks, docs and version live in the package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct System {
    pub name: String,
    pub logic: String,
    /// The order of the steps is their sequence.
    pub steps: Vec<Part>,
    pub rules: Vec<Part>,
    pub utilities: Vec<Part>,
    pub hooks: Vec<Hook>,
    pub watchers: Vec<Part>,
    pub counters: Vec<Part>,
    pub plan_template: String,
    pub package: Package,
}

/// Why a system is invalid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SystemError {
    BlankName,
    Part(PartError),
    DuplicateId(String),
    Package(PackageError),
    /// A hook that breaks the class rules (R-088).
    Hook {
        id: String,
        error: CreateError,
    },
    /// A counter body without a threshold and an action (R-090).
    Counter {
        id: String,
        reason: String,
    },
}

/// Checks that the body of a counter part is TOML with a threshold and an action (R-090).
/// New content only: `validate` leaves it out, so that stored systems still replay.
pub(crate) fn check_counter(part: &Part) -> Result<(), SystemError> {
    #[derive(Deserialize)]
    struct Body {
        threshold: u32,
        action: Option<String>,
    }
    let refused = |reason: String| SystemError::Counter {
        id: part.id.clone(),
        reason,
    };
    let body: Body = toml::from_str(&part.body).map_err(|e| refused(e.message().into()))?;
    let counter = Counter::new(&part.id, body.threshold, body.action.as_deref());
    counter.map(drop).map_err(|e| refused(e.to_string()))
}

impl System {
    /// Checks the name, every part, ids unique across all sections and package elements,
    /// the class rules of every hook, then the package.
    /// A system may have no guard or check (R-011); its docs are checked all the same.
    pub fn validate(&self) -> Result<(), SystemError> {
        if self.name.trim().is_empty() {
            return Err(SystemError::BlankName);
        }
        let sections = [
            &self.steps,
            &self.rules,
            &self.utilities,
            &self.watchers,
            &self.counters,
        ];
        let parts = sections.into_iter().flatten().chain(self.hooks.iter().map(|h| &h.part));
        let mut ids = BTreeSet::new();
        for part in parts {
            part.check().map_err(SystemError::Part)?;
            if !ids.insert(&part.id) {
                return Err(SystemError::DuplicateId(part.id.clone()));
            }
        }
        if let Some(element) = self.package.elements.iter().find(|e| !ids.insert(&e.id)) {
            return Err(SystemError::DuplicateId(element.id.clone()));
        }
        for hook in &self.hooks {
            let (id, body) = (&hook.part.id, &hook.part.body);
            create_element(id, ElementKind::Guard, hook.topic, Some(hook.class), body)
                .map_err(|error| SystemError::Hook { id: id.clone(), error })?;
        }
        if !self.package.elements.is_empty() {
            return self.package.validate().map_err(SystemError::Package);
        }
        // A package refuses an empty list before it reads the docs, so a copy gets a stand-in element.
        let mut copy = self.package.clone();
        copy.elements.push(Element {
            id: "stand-in".into(),
            kind: ElementKind::Check,
            class: Class::Quality,
            topic: Topic::Other,
            enabled: false,
            text: "stand-in".into(),
        });
        copy.validate().map_err(SystemError::Package)
    }

    /// The variant of a role: a copy without the parts and hooks that name only other roles (R-013).
    pub fn for_role(&self, role: Role) -> System {
        let mut variant = self.clone();
        let keep = |part: &Part| part.roles.is_empty() || part.roles.contains(&role);
        let System {
            steps,
            rules,
            utilities,
            hooks,
            watchers,
            counters,
            ..
        } = &mut variant;
        for parts in [steps, rules, utilities, watchers, counters] {
            parts.retain(keep);
        }
        hooks.retain(|hook| keep(&hook.part));
        variant
    }

    /// The version of the system is the version of its package.
    pub fn version(&self) -> Version {
        self.package.version
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{ActionKind, Moment};
    use crate::feed::{Feed, claude_code::ClaudeCode};
    use crate::store::{SystemStore, tests::author};
    use kapel_env::package::DocEntry;

    fn part(id: &str) -> Part {
        Part {
            id: id.into(),
            description: "d".into(),
            location: "l".into(),
            body: "b".into(),
            roles: Vec::new(),
        }
    }

    fn system() -> System {
        System {
            name: "web".into(),
            logic: "build in steps".into(),
            steps: vec![part("plan"), part("build")],
            rules: vec![part("english")],
            utilities: vec![],
            hooks: vec![Hook {
                part: part("format"),
                moment: Moment::AfterAction,
                action: ActionKind::ChangeFile,
                enabled: true,
                class: Class::Quality,
                topic: Topic::Other,
            }],
            watchers: vec![],
            counters: vec![],
            plan_template: "template".into(),
            package: Package {
                version: Version(3),
                elements: vec![Element {
                    id: "secrets".into(),
                    kind: ElementKind::Guard,
                    class: Class::Security,
                    topic: Topic::Secrets,
                    enabled: true,
                    text: "no secrets".into(),
                }],
                docs: vec![],
            },
        }
    }

    #[test]
    fn valid_system_passes() {
        assert_eq!(system().validate(), Ok(()));
        assert_eq!(system().version(), Version(3));
    }

    #[test]
    fn blank_name_is_refused() {
        let mut s = system();
        s.name = "  ".into();
        assert_eq!(s.validate(), Err(SystemError::BlankName));
    }

    #[test]
    fn role_variant_keeps_only_its_parts_and_shared_ones() {
        let mut s = system();
        s.rules.push(part("cut"));
        s.rules[1].body = "center only".into();
        s.rules[1].roles = vec![Role::Center];
        s.hooks[0].part.roles = vec![Role::Executor, Role::Reviewer];
        let (center, executor) = (s.for_role(Role::Center), s.for_role(Role::Executor));
        assert_eq!((&center.rules, center.hooks.len()), (&s.rules, 0));
        assert_eq!((&executor.rules, &executor.hooks), (&vec![part("english")], &s.hooks));
        assert_eq!(executor.steps, s.steps);
        let text = |variant: &System| ClaudeCode.feed(variant).map(|fed| fed.text);
        assert!(text(&center).is_ok_and(|t| t.contains("center only")));
        assert!(text(&executor).is_ok_and(|t| !t.contains("center only")));
    }

    #[test]
    fn roles_without_a_variant_are_refused() {
        for role in [Role::Program, Role::Owner] {
            let mut s = system();
            s.hooks[0].part.roles = vec![Role::Center, role];
            let field = "roles".into();
            assert_eq!(s.validate(), Err(SystemError::Part(PartError { field })));
        }
    }

    #[test]
    fn blank_hook_part_is_refused() {
        let mut s = system();
        s.hooks[0].part.location = " ".into();
        let error = PartError {
            field: "location".into(),
        };
        assert_eq!(s.validate(), Err(SystemError::Part(error)));
    }

    fn classed(topic: Topic, class: Class) -> Result<(), SystemError> {
        let mut s = system();
        (s.hooks[0].topic, s.hooks[0].class) = (topic, class);
        s.validate()
    }

    fn refused(error: CreateError) -> Result<(), SystemError> {
        let id = "format".into();
        Err(SystemError::Hook { id, error })
    }

    #[test]
    fn forcing_hook_topics_are_security_only() {
        for topic in [
            Topic::Secrets,
            Topic::DataDeletion,
            Topic::OutboundNetwork,
            Topic::AccessRights,
        ] {
            let error = CreateError::SecurityTopicNotQuality;
            assert_eq!(classed(topic, Class::Quality), refused(error));
            assert_eq!(classed(topic, Class::Security), Ok(()));
        }
    }

    #[test]
    fn other_hook_topic_accepts_both_classes() {
        for class in [Class::Quality, Class::Security] {
            assert_eq!(classed(Topic::Other, class), Ok(()));
        }
    }

    #[test]
    fn blank_hook_body_is_refused() {
        for blank in ["", " \t\n"] {
            let mut s = system();
            s.hooks[0].part.body = blank.into();
            assert_eq!(s.validate(), refused(CreateError::EmptyText));
        }
    }

    #[test]
    fn duplicate_ids_are_named() {
        let mut s = system();
        s.counters = vec![part("build")];
        assert_eq!(s.validate(), Err(SystemError::DuplicateId("build".into())));
        let mut s = system();
        s.watchers = vec![part("secrets")];
        assert_eq!(s.validate(), Err(SystemError::DuplicateId("secrets".into())));
    }

    #[test]
    fn only_rules_and_steps_is_valid_and_stored() {
        let mut s = system();
        s.package.elements.clear();
        s.hooks.clear();
        assert_eq!(s.validate(), Ok(()));
        assert!(SystemStore::default().create(s, &author("s1")).is_ok());
    }

    #[test]
    fn invalid_package_is_carried() {
        let mut s = system();
        s.package.elements.clear();
        let doc = |id: &str, path: &str| DocEntry {
            id: id.into(),
            path: path.into(),
        };
        s.package.docs = vec![doc("d", "../x")];
        let error = PackageError::BadDocPath("../x".into());
        assert_eq!(s.validate(), Err(SystemError::Package(error)));
        s.package.docs = vec![doc("d", "a.md"), doc("d", "b.md")];
        let error = PackageError::DuplicateDoc("d".into());
        assert_eq!(s.validate(), Err(SystemError::Package(error)));
    }

    #[test]
    fn json_round_trip() {
        let back: Result<System, _> = serde_json::from_str(&serde_json::to_string(&system()).unwrap_or_default());
        assert_eq!(back.ok(), Some(system()));
    }
}
