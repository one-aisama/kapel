//! Sorting of an old text rule into guard, check, core, skill or outdated by its marks (R-114, R-085).

/// An old text rule with the marks given by the analysis of the project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OldRule {
    pub id: String,
    pub text: String,
    pub no_exceptions: bool,
    pub checkable_after_fact: bool,
    pub judgment: bool,
    pub outdated: bool,
    pub owner_view: bool,
}

/// Where an old rule goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Guard,
    Check,
    Core,
    Skill,
    Outdated { removable_without_word: bool },
}

/// The place of one rule; the core takes it only while its lines fit under the limit.
pub fn sort_rule(rule: &OldRule, core_lines_used: usize, core_limit: usize) -> Place {
    if rule.outdated {
        return Place::Outdated {
            removable_without_word: !rule.owner_view,
        };
    }
    if rule.no_exceptions {
        return Place::Guard;
    }
    if rule.checkable_after_fact {
        return Place::Check;
    }
    if core_lines_used + rule.text.lines().count() <= core_limit {
        Place::Core
    } else {
        Place::Skill
    }
}

/// The places of all rules in input order, counting the core lines of the rules placed in Core so far.
pub fn sort_all(rules: &[OldRule], core_limit: usize) -> Vec<(String, Place)> {
    sort_within(rules, core_limit, |_| false)
}

/// [`sort_all`] into the free `room` of a core; a rule that is `kept_out` goes to Skill where it would go to Core.
pub fn sort_within(rules: &[OldRule], room: usize, kept_out: impl Fn(&str) -> bool) -> Vec<(String, Place)> {
    let mut used = 0;
    let mut sorted = Vec::with_capacity(rules.len());
    for rule in rules {
        let mut place = sort_rule(rule, used, room);
        if place == Place::Core && kept_out(&rule.text) {
            place = Place::Skill;
        }
        if place == Place::Core {
            used += rule.text.lines().count();
        }
        sorted.push((rule.id.clone(), place));
    }
    sorted
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(id: usize) -> OldRule {
        OldRule {
            id: format!("r{id}"),
            text: "one line".to_string(),
            no_exceptions: false,
            checkable_after_fact: false,
            judgment: true,
            outdated: false,
            owner_view: false,
        }
    }

    #[test]
    fn three_checkable_of_ten_give_three_checks() {
        let rules: Vec<OldRule> = (0..10)
            .map(|n| OldRule {
                checkable_after_fact: n < 3,
                ..rule(n)
            })
            .collect();
        let sorted = sort_all(&rules, 200);
        assert_eq!(sorted.iter().filter(|(_, p)| *p == Place::Check).count(), 3);
        assert_eq!(sorted.iter().filter(|(_, p)| *p == Place::Core).count(), 7);
    }

    #[test]
    fn a_full_core_sends_judgment_rules_to_skill() {
        let rules = [rule(1), rule(2), rule(3)];
        let sorted = sort_all(&rules, 2);
        assert_eq!(sorted[1].1, Place::Core);
        assert_eq!(sorted[2].1, Place::Skill);
    }

    #[test]
    fn a_kept_out_rule_goes_to_skill_and_takes_no_room() {
        let overview = OldRule {
            text: "## Layout".to_string(),
            ..rule(1)
        };
        let sorted = sort_within(&[overview, rule(2)], 1, |text| text.starts_with('#'));
        assert_eq!((sorted[0].1, sorted[1].1), (Place::Skill, Place::Core));
    }

    #[test]
    fn an_outdated_rule_with_the_owner_view_is_not_removable() {
        let held = OldRule {
            outdated: true,
            owner_view: true,
            ..rule(1)
        };
        assert_eq!(
            sort_rule(&held, 0, 200),
            Place::Outdated {
                removable_without_word: false
            }
        );
    }
}
