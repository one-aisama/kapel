//! Sample data of the Processes page.

use super::Sample;
use crate::data::processes::{Job, JobState, Machine, ProcessSource};
use crate::data::work::Background;

use JobState::{Active, Done, Failed, Queued};

/// Name, slots, memory used and total in GB, processor percent.
const MACHINES: [(&str, usize, u32, u32, u32); 3] = [
    ("desk-linux", 16, 31, 62, 22),
    ("console-linux", 6, 9, 16, 41),
    ("laptop-windows", 1, 7, 16, 12),
];

/// A sample job; the session that started it is named like the project.
fn job(id: &str, project: &str, what: &str, device: &str, state: JobState, time: &str) -> Job {
    Job {
        id: id.to_owned(),
        project: project.to_owned(),
        what: what.to_owned(),
        device: device.to_owned(),
        state,
        time: time.to_owned(),
        session: Some(project.to_owned()),
        merge: what.starts_with("merge"),
    }
}

/// Sample state of the Processes page.
pub struct State {
    pub(super) jobs: Vec<Job>,
}

impl Default for State {
    fn default() -> Self {
        let (desk, console, laptop) = ("desk-linux", "console-linux", "laptop-windows");
        Self {
            jobs: vec![
                job("206", "shop-bot", "cart tests", desk, Active, "4 min"),
                job("209", "shop-bot", "return check", console, Active, "1 min"),
                job("210", "shop-bot", "merge fix-cart into main", desk, Active, "1 min"),
                job("207", "shop-bot", "full test suite", console, Queued, "—"),
                job("208", "shop-bot", "payment check", desk, Queued, "—"),
                job("204", "shop-bot", "build of main", desk, Done, "12:40"),
                job("203", "shop-bot", "payment tests", console, Failed, "12:05"),
                job("301", "crm-sync", "import tests", console, Active, "7 min"),
                job("302", "crm-sync", "full test suite", laptop, Queued, "—"),
                job("300", "crm-sync", "build of main", console, Done, "11:52"),
            ],
        }
    }
}

impl ProcessSource for Sample {
    fn machines(&self) -> Vec<Machine> {
        let machine = |&(name, slots, mem_used_gb, mem_total_gb, cpu_percent): &(&str, usize, u32, u32, u32)| {
            let on = |j: &&Job| j.device == name && j.state == Active;
            Machine {
                name: name.to_owned(),
                busy: self.processes.jobs.iter().filter(on).count(),
                slots,
                mem_used_gb,
                mem_total_gb,
                cpu_percent,
                withdrawn: false,
            }
        };
        MACHINES.iter().map(machine).collect()
    }

    fn jobs(&self) -> Vec<Job> {
        self.processes.jobs.clone()
    }
}

/// The jobs and merges that run or wait, as the work area shows them.
pub fn background(jobs: &[Job]) -> Background {
    let count = |state, merge| jobs.iter().filter(|j| j.state == state && j.merge == merge).count();
    Background {
        jobs: count(Active, false),
        queued: count(Queued, false),
        merges: count(Active, true) + count(Queued, true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::work::WorkSource;

    #[test]
    fn busy_counts_the_active_jobs_of_a_machine() {
        let sample = Sample::default();
        let busy: Vec<_> = sample.machines().iter().map(|m| (m.name.clone(), m.busy)).collect();
        let expected = [("desk-linux", 2), ("console-linux", 2), ("laptop-windows", 0)];
        assert_eq!(busy, expected.map(|(n, b)| (n.to_owned(), b)));
        assert!(sample.jobs().iter().any(|j| !j.state.live()));
    }

    #[test]
    fn background_counts_merges_apart_from_jobs() {
        let background = Sample::default().background();
        assert_eq!(
            background,
            Background {
                jobs: 3,
                queued: 3,
                merges: 1
            }
        );
    }
}
