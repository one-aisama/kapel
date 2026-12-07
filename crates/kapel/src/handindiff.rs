//! What follows the diff checks of a handed-in commit: pass, one send back to the session, or a red attempt (R-050).

use std::collections::HashSet;

use kapel_core::core::Core;
use kapel_gate::mark::Fingerprint;
use kapel_wire::buildloop::Signal;
use kapel_wire::codegate::TESTS_STEP;
use kapel_wire::gatepath::{GateInput, diff_steps};

/// What the caller does with a handed-in commit.
#[derive(Debug, PartialEq, Eq)]
pub enum DiffAnswer {
    Pass,
    /// The text to send to the executor's session.
    SendBack(String),
    Red(Signal),
}

/// The sessions that already got a diff red back.
#[derive(Debug, Default)]
pub struct DiffDesk {
    sent_back: HashSet<(String, String)>,
}

impl DiffDesk {
    /// Runs the diff checks of the commit; checks that cannot be read pass, as the gate judges them.
    pub fn judge(
        &mut self,
        core: &mut Core,
        project: &str,
        input: &GateInput,
        limits: &kapel_plan::Settings,
        session: &str,
        open: bool,
    ) -> DiffAnswer {
        let tip = Fingerprint::of(input.commit, input.env_version);
        let before = core.events_after(0).len();
        let steps = match diff_steps(core, input, &tip, limits) {
            Ok(steps) => steps,
            Err(error) => {
                eprintln!("kapel: the diff checks of {} are not read: {error}", input.unit);
                return DiffAnswer::Pass;
            }
        };
        let red: Vec<&str> = steps
            .iter()
            .filter(|step| step.exit != Some(0))
            .map(|step| step.name.as_str())
            .collect();
        if red.is_empty() {
            return DiffAnswer::Pass;
        }
        if open && self.sent_back.insert((project.to_string(), session.to_string())) {
            let mut text = format!("The diff checks of commit {} are red.\n", input.commit);
            let added = core.events_after(0).iter().skip(before).map(|r| r.event());
            let checks = added.filter(|e| e.kind == "code_check");
            let data: Vec<_> = checks.filter_map(|e| e.data.as_ref()).collect();
            for name in red {
                text.push_str(&format!("Failed step: {name}\n"));
                let own = data.iter().filter(|d| d["step"] == name);
                let found = own.filter_map(|d| d["findings"].as_array()).flatten();
                for finding in found.filter_map(|f| f.as_str()) {
                    text.push_str(&format!("- {finding}\n"));
                }
                // The size step records no findings, so its limit is said here.
                if name == "unit size" {
                    let limit = limits.unit_size_limit;
                    text.push_str(&format!("- the limit is {limit} added code lines\n"));
                }
            }
            text.push_str("Fix this, commit all work and end the turn.");
            return DiffAnswer::SendBack(text);
        }
        // The separate review judges weakened tests (R-054), so its reviewer has to start.
        if red == [TESTS_STEP] {
            return DiffAnswer::Pass;
        }
        DiffAnswer::Red(Signal::DiffRed {
            unit: input.unit.to_string(),
            steps,
            commit: input.commit.to_string(),
            env_version: input.env_version.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testdir::TestDir;
    use std::error::Error;
    use std::path::Path;
    use std::process::Command;

    type R = Result<(), Box<dyn Error>>;

    fn git(dir: &Path, args: &[&str]) -> std::io::Result<()> {
        let mut command = Command::new("git");
        command
            .current_dir(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t"]);
        command.args(args).output().map(drop)
    }

    const TESTED: &str = "#[test]\nfn a() {\n    assert!(x);\n}\n";

    /// The answers of one desk for one session, asked once per `open` flag, on a unit commit that leaves `after`.
    fn answers(
        name: &str,
        (base, after): (&str, &str),
        size_limit: u32,
        opens: &[bool],
    ) -> Result<Vec<DiffAnswer>, Box<dyn Error>> {
        let dir = TestDir::new("kapel-handindiff", name)?;
        git(&dir, &["init", "-q"])?;
        for text in [TESTED, after] {
            std::fs::write(dir.join("a.rs"), text)?;
            git(&dir, &["add", "-A"])?;
            git(&dir, &["commit", "-qm", "step"])?;
        }
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let input = GateInput {
            project: "p",
            unit: "U-1",
            repo: &dir,
            base,
            commit: "HEAD",
            env_version: "1",
            parents: &[],
        };
        let limits = kapel_plan::Settings {
            unit_size_limit: size_limit,
            ..Default::default()
        };
        let mut desk = DiffDesk::default();
        let asked = opens.iter();
        Ok(asked
            .map(|open| desk.judge(&mut core, "p", &input, &limits, "7", *open))
            .collect())
    }

    #[test]
    fn the_first_red_is_sent_back_and_a_later_one_is_red() -> R {
        let found = answers("red", ("HEAD~1", "fn b() {}\n"), 0, &[true, true])?;
        let [
            DiffAnswer::SendBack(text),
            DiffAnswer::Red(Signal::DiffRed { unit, .. }),
        ] = found.as_slice()
        else {
            return Err(format!("{found:?}").into());
        };
        assert!(text.contains("Failed step: weakened tests\n- "), "{text}");
        let size = "Failed step: unit size\n- the limit is 0 added code lines\n";
        assert!(text.contains(size), "{text}");
        assert!(text.ends_with("commit all work and end the turn."));
        assert_eq!(unit, "U-1");
        let closed = answers("closed", ("HEAD~1", "fn b() {}\n"), 0, &[false])?;
        assert!(matches!(closed.as_slice(), [DiffAnswer::Red(_)]), "{closed:?}");
        Ok(())
    }

    #[test]
    fn weakened_tests_alone_reach_the_review() -> R {
        let change = ("HEAD~1", "fn b() {}\n");
        let found = answers("weak", change, 100, &[true, true])?;
        assert!(
            matches!(found.as_slice(), [DiffAnswer::SendBack(_), DiffAnswer::Pass]),
            "{found:?}"
        );
        let closed = answers("weak-closed", change, 100, &[false])?;
        assert_eq!(closed, [DiffAnswer::Pass]);
        Ok(())
    }

    #[test]
    fn green_checks_and_unreadable_checks_pass() -> R {
        let added = format!("{TESTED}fn b() {{}}\n");
        let green = answers("green", ("HEAD~1", &added), 100, &[true])?;
        assert_eq!(green, [DiffAnswer::Pass]);
        let unread = answers("unread", ("none", &added), 100, &[true])?;
        assert_eq!(unread, [DiffAnswer::Pass]);
        Ok(())
    }
}
