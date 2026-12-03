//! The live Processes page: the machines of the link with their load (R-120).

use kapel_link::{Page, Query};

use super::Live;
use crate::data::processes::{Machine, ProcessSource};

/// The state of the link under which a device is withdrawn.
const WITHDRAWN: &str = "retired";

/// A machine of the link; a figure it does not carry stays absent.
fn machine(row: kapel_link::Machine) -> Machine {
    let count = |figure: Option<u32>| figure.map(|n| n as usize);
    // Rounded up: a part of a gigabyte is not shown as none.
    let gigabytes = |mb: Option<u64>| mb.and_then(|mb| u32::try_from(mb.div_ceil(1024)).ok());
    Machine {
        withdrawn: row.state == WITHDRAWN,
        name: row.name,
        busy: count(row.busy),
        slots: count(row.places),
        mem_used_gb: gigabytes(row.memory_used_mb),
        mem_total_gb: gigabytes(row.memory_total_mb),
        cpu_percent: row.cpu_percent,
    }
}

impl ProcessSource for Live {
    fn machines(&self) -> Vec<Machine> {
        match self.page(&Query::Processes) {
            Some(Page::Processes(page)) => page.machines.into_iter().map(machine).collect(),
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use kapel_link::{Done, LinkError, Processes};

    use super::super::tests::live;
    use super::*;

    #[test]
    fn machines_are_mapped_and_a_failed_query_gives_none() {
        let linked = kapel_link::Machine {
            name: "m".to_owned(),
            state: WITHDRAWN.to_owned(),
            busy: Some(1),
            places: Some(4),
            memory_used_mb: Some(512),
            memory_total_mb: None,
            cpu_percent: None,
        };
        let page = Page::Processes(Processes {
            machines: vec![linked],
            active: Vec::new(),
            journal: Vec::new(),
        });
        let (source, _) = live(Ok(page), Ok(Done { seq: None }));
        let expected = Machine {
            name: "m".to_owned(),
            busy: Some(1),
            slots: Some(4),
            mem_used_gb: Some(1),
            mem_total_gb: None,
            cpu_percent: None,
            withdrawn: true,
        };
        assert_eq!(source.machines(), [expected]);
        let error = LinkError::Transport {
            reason: "down".to_owned(),
        };
        let (source, _) = live(Err(error.clone()), Err(error));
        assert!(source.machines().is_empty());
    }
}
