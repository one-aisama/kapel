//! Required server protection and agent sandbox rule of the main branch, their weaknesses and gaps (R-077).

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

/// The protection layers in place; `None` is an absent layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layers {
    pub server: Option<BranchProtection>,
    pub sandbox: Option<SandboxRule>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Server,
    Sandbox,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gap {
    Weak(Layer, Weakness),
    NoLayer,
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

/// Empty when some present layer has no weakness, since R-077 asks for either one;
/// otherwise every weakness of each present layer, or `NoLayer` when there is none.
pub fn gaps(main_branch: &str, layers: &Layers) -> Vec<Gap> {
    let server = layers.server.as_ref();
    let server = server.map(|p| (Layer::Server, protection_weaknesses(main_branch, p)));
    let sandbox = layers.sandbox.as_ref();
    let sandbox = sandbox.map(|r| (Layer::Sandbox, sandbox_weaknesses(main_branch, r)));
    let checked: Vec<_> = [server, sandbox].into_iter().flatten().collect();
    if checked.is_empty() {
        return vec![Gap::NoLayer];
    }
    if checked.iter().any(|(_, found)| found.is_empty()) {
        return Vec::new();
    }
    let weak = checked
        .into_iter()
        .flat_map(|(layer, found)| found.into_iter().map(move |weakness| Gap::Weak(layer, weakness)));
    weak.collect()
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

    fn layers(server_branch: &str, sandbox_branch: &str) -> Layers {
        Layers {
            server: Some(required_protection(server_branch)),
            sandbox: Some(required_sandbox(sandbox_branch)),
        }
    }

    #[test]
    fn one_complete_layer_covers_a_weak_other_one() {
        let mut weak_sandbox = layers("main", "main");
        weak_sandbox.sandbox = Some(required_sandbox("dev"));
        assert_eq!(gaps("main", &weak_sandbox), vec![]);
        let mut weak_server = layers("main", "main");
        weak_server.server = Some(required_protection("dev"));
        assert_eq!(gaps("main", &weak_server), vec![]);
    }

    #[test]
    fn weak_layers_list_every_weakness_of_each_present_one() {
        let mut both = layers("main", "main");
        if let Some(protection) = &mut both.server {
            protection.force_push_allowed = true;
            protection.delete_allowed = true;
        }
        if let Some(rule) = &mut both.sandbox {
            rule.agent_may_update_branch = true;
        }
        let server_gaps = [
            Gap::Weak(Layer::Server, Weakness::ForceAllowed),
            Gap::Weak(Layer::Server, Weakness::DeleteAllowed),
        ];
        let sandbox_gap = Gap::Weak(Layer::Sandbox, Weakness::AgentMayUpdate);
        let mut expected = server_gaps.to_vec();
        expected.push(sandbox_gap);
        assert_eq!(gaps("main", &both), expected);

        let server_only = Layers {
            sandbox: None,
            ..both.clone()
        };
        assert_eq!(gaps("main", &server_only), server_gaps.to_vec());
        let sandbox_only = Layers { server: None, ..both };
        assert_eq!(gaps("main", &sandbox_only), vec![sandbox_gap]);
    }

    #[test]
    fn no_layers_is_a_gap() {
        let none = Layers {
            server: None,
            sandbox: None,
        };
        assert_eq!(gaps("main", &none), vec![Gap::NoLayer]);
    }

    #[test]
    fn layers_for_another_branch_do_not_count() {
        let expected = vec![
            Gap::Weak(Layer::Server, Weakness::WrongBranch),
            Gap::Weak(Layer::Sandbox, Weakness::WrongBranch),
        ];
        assert_eq!(gaps("main", &layers("dev", "dev")), expected);
    }
}
