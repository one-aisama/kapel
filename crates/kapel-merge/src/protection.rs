//! Required server protection and agent sandbox rule of the main branch, as data, and their weaknesses (R-077).

use crate::protect::{Writer, short_name};

/// Server side settings of a branch; nothing here is applied to a server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchProtection {
    pub branch: String,
    pub push_allowed: Vec<Writer>,
    pub force_push_allowed: bool,
    pub delete_allowed: bool,
}

/// What the agent sandbox lets an agent do to a branch; nothing here is applied to a sandbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxRule {
    pub branch: String,
    /// Local update of the branch ref.
    pub agent_may_update_branch: bool,
    pub agent_may_push_branch: bool,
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

/// The agent may neither update the main branch locally nor push it.
pub fn required_sandbox(main_branch: &str) -> SandboxRule {
    SandboxRule {
        branch: main_branch.to_string(),
        agent_may_update_branch: false,
        agent_may_push_branch: false,
    }
}

/// Every way the settings leave the main branch open; empty when there is none.
pub fn protection_weaknesses(main_branch: &str, protection: &BranchProtection) -> Vec<Weakness> {
    let found = [
        (is_wrong_branch(main_branch, &protection.branch), Weakness::WrongBranch),
        (protection.push_allowed.contains(&Writer::Agent), Weakness::AgentMayPush),
        (protection.force_push_allowed, Weakness::ForceAllowed),
        (protection.delete_allowed, Weakness::DeleteAllowed),
    ];
    present(found)
}

/// Every way the sandbox leaves the main branch open to an agent; empty when there is none.
pub fn sandbox_weaknesses(main_branch: &str, rule: &SandboxRule) -> Vec<Weakness> {
    let found = [
        (is_wrong_branch(main_branch, &rule.branch), Weakness::WrongBranch),
        (rule.agent_may_update_branch, Weakness::AgentMayUpdate),
        (rule.agent_may_push_branch, Weakness::AgentMayPush),
    ];
    present(found)
}

fn is_wrong_branch(main_branch: &str, branch: &str) -> bool {
    short_name(branch) != short_name(main_branch)
}

fn present<const N: usize>(found: [(bool, Weakness); N]) -> Vec<Weakness> {
    let weak = found.into_iter().filter(|(is_weak, _)| *is_weak);
    weak.map(|(_, weakness)| weakness).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    type Spoil = fn(&mut BranchProtection);
    type SpoilRule = fn(&mut SandboxRule);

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

    #[test]
    fn required_sandbox_has_no_weakness() {
        for main in ["main", "heads/main", "refs/heads/main"] {
            for branch in ["main", "heads/main", "refs/heads/main"] {
                let found = sandbox_weaknesses(main, &required_sandbox(branch));
                assert_eq!(found, vec![], "{main} {branch}");
            }
        }
    }

    #[test]
    fn each_sandbox_weakness_is_listed_on_its_own() {
        let cases: [(SpoilRule, Weakness); 3] = [
            (|r| r.branch = "dev".to_string(), Weakness::WrongBranch),
            (|r| r.agent_may_update_branch = true, Weakness::AgentMayUpdate),
            (|r| r.agent_may_push_branch = true, Weakness::AgentMayPush),
        ];
        for (spoil, weakness) in cases {
            let mut rule = required_sandbox("main");
            spoil(&mut rule);
            assert_eq!(sandbox_weaknesses("main", &rule), vec![weakness]);
        }
    }
}
