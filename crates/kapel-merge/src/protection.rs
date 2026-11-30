//! Required server side protection of the main branch, as data, and its weaknesses (R-077).

use crate::protect::{Writer, short_name};

/// Server side settings of a branch; nothing here is applied to a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchProtection {
    pub branch: String,
    pub push_allowed: Vec<Writer>,
    pub force_push_allowed: bool,
    pub delete_allowed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Weakness {
    WrongBranch,
    AgentMayPush,
    AgentMayUpdate,
    ForceAllowed,
    DeleteAllowed,
}

/// Only the queue pushes; no force push and no delete.
pub fn required_protection(main_branch: &str) -> BranchProtection {
    BranchProtection {
        branch: main_branch.to_string(),
        push_allowed: vec![Writer::Queue],
        force_push_allowed: false,
        delete_allowed: false,
    }
}

/// Every way the settings leave the main branch open; empty when there is none.
pub fn protection_weaknesses(main_branch: &str, protection: &BranchProtection) -> Vec<Weakness> {
    let wrong_branch = short_name(&protection.branch) != short_name(main_branch);
    let found = [
        (wrong_branch, Weakness::WrongBranch),
        (protection.push_allowed.contains(&Writer::Agent), Weakness::AgentMayPush),
        (protection.force_push_allowed, Weakness::ForceAllowed),
        (protection.delete_allowed, Weakness::DeleteAllowed),
    ];
    let present = found.into_iter().filter(|(is_weak, _)| *is_weak);
    present.map(|(_, weakness)| weakness).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    type Spoil = fn(&mut BranchProtection);

    #[test]
    fn required_settings_have_no_weakness() {
        for main in ["main", "heads/main", "refs/heads/main"] {
            for branch in ["main", "heads/main", "refs/heads/main"] {
                let found = protection_weaknesses(main, &required_protection(branch));
                assert_eq!(found, vec![], "{main} {branch}");
            }
        }
    }

    #[test]
    fn each_weakness_is_listed_on_its_own() {
        let cases: [(Spoil, Weakness); 4] = [
            (|p| p.branch = "dev".to_string(), Weakness::WrongBranch),
            (|p| p.push_allowed.push(Writer::Agent), Weakness::AgentMayPush),
            (|p| p.force_push_allowed = true, Weakness::ForceAllowed),
            (|p| p.delete_allowed = true, Weakness::DeleteAllowed),
        ];
        for (spoil, weakness) in cases {
            let mut protection = required_protection("main");
            spoil(&mut protection);
            assert_eq!(protection_weaknesses("main", &protection), vec![weakness]);
        }
    }
}
