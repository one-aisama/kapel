//! Fit of a run to the devices of the pool: admission, OS, programs, free memory and cores (R-060, R-061, R-067).

use crate::card::{DeviceCard, DeviceId, Os, session_programs};
use crate::pool::Pool;
use std::collections::BTreeMap;

/// Measured load of a device; the caller measures it and passes it in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Load {
    pub used_memory_mib: u64,
    pub busy_cores: u32,
    pub sessions: u32,
}

/// What a run needs from a device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Need {
    pub project: String,
    pub os: Option<Os>,
    pub programs: Vec<String>,
    pub memory_mib: u64,
    pub cores: u32,
}

/// Why no device fits. The reasons are a closed list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoFit {
    NoDeviceWithOs,
    NoDeviceWithProgram,
    NotAdmitted,
    NotEnoughFreeMemory,
    NotEnoughFreeCores,
    NoneInPool,
}

impl NoFit {
    pub fn label(self) -> &'static str {
        match self {
            NoFit::NoDeviceWithOs => "no_device_with_os",
            NoFit::NoDeviceWithProgram => "no_device_with_program",
            NoFit::NotAdmitted => "not_admitted",
            NoFit::NotEnoughFreeMemory => "not_enough_free_memory",
            NoFit::NotEnoughFreeCores => "not_enough_free_cores",
            NoFit::NoneInPool => "none_in_pool",
        }
    }
}

/// R-061: a device admits a project only when the project is listed on its card.
pub fn admits(card: &DeviceCard, project: &str) -> bool {
    card.projects.iter().any(|name| name == project)
}

/// Returns the in-pool devices that fit the run, most free memory first, then by id.
pub fn fit(pool: &Pool, loads: &BTreeMap<String, Load>, need: &Need) -> Result<Vec<DeviceId>, NoFit> {
    fit_requiring(pool, loads, need, |_| &[])
}

/// Like `fit` for a run that starts a session: the card must also list the `session_programs` of its OS (R-057).
pub fn fit_session(pool: &Pool, loads: &BTreeMap<String, Load>, need: &Need) -> Result<Vec<DeviceId>, NoFit> {
    fit_requiring(pool, loads, need, session_programs)
}

/// `fit` with the programs that the kind of run requires on each OS, besides those of the need.
fn fit_requiring(
    pool: &Pool,
    loads: &BTreeMap<String, Load>,
    need: &Need,
    required: fn(Os) -> &'static [&'static str],
) -> Result<Vec<DeviceId>, NoFit> {
    let mut cards: Vec<&DeviceCard> = pool
        .in_pool_ids()
        .into_iter()
        .filter_map(|id| DeviceId::new(id).ok())
        .filter_map(|id| pool.card(&id))
        .collect();
    if cards.is_empty() {
        return Err(NoFit::NoneInPool);
    }
    cards.retain(|c| admits(c, &need.project));
    if cards.is_empty() {
        return Err(NoFit::NotAdmitted);
    }
    cards.retain(|c| need.os.is_none_or(|os| c.os == os));
    if cards.is_empty() {
        return Err(NoFit::NoDeviceWithOs);
    }
    cards.retain(|c| {
        need.programs.iter().all(|p| c.programs.contains_key(p))
            && required(c.os).iter().all(|p| c.programs.contains_key(*p))
    });
    if cards.is_empty() {
        return Err(NoFit::NoDeviceWithProgram);
    }
    let free_memory = |c: &DeviceCard| {
        let used = loads.get(c.id.as_str()).map_or(0, |l| l.used_memory_mib);
        c.memory_mib.saturating_sub(used)
    };
    cards.retain(|c| free_memory(c) >= need.memory_mib);
    if cards.is_empty() {
        return Err(NoFit::NotEnoughFreeMemory);
    }
    cards.retain(|c| {
        let busy = loads.get(c.id.as_str()).map_or(0, |l| l.busy_cores);
        c.processor.cores.saturating_sub(busy) >= need.cores
    });
    if cards.is_empty() {
        return Err(NoFit::NotEnoughFreeCores);
    }
    cards.sort_by(|a, b| {
        free_memory(b)
            .cmp(&free_memory(a))
            .then_with(|| a.id.as_str().cmp(b.id.as_str()))
    });
    Ok(cards.into_iter().map(|c| c.id.clone()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::card::parse_devices;
    use crate::confirm::Verdict;

    fn card(id: &str, os: &str, projects: &str, programs: &str) -> DeviceCard {
        let text = format!(
            "[[device]]\nid = \"{id}\"\nos = \"{os}\"\nos_version = \"1\"\nmemory_mib = 1024\n\
             env_version = \"0.1\"\nprojects = [{projects}]\nkind = \"own\"\n\
             [device.processor]\ncores = 2\nmodel = \"cpu-x\"\n[device.programs]\n{programs}"
        );
        parse_devices(&text).unwrap().remove(0)
    }

    fn pooled(pool: &mut Pool, card: DeviceCard) {
        let id = card.id.clone();
        pool.add(card, 1).unwrap();
        pool.apply_check(&id, Verdict::Confirmed).unwrap();
    }

    fn need(project: &str, os: Option<Os>, programs: &[&str]) -> Need {
        Need {
            project: project.to_string(),
            os,
            programs: programs.iter().map(|p| p.to_string()).collect(),
            memory_mib: 0,
            cores: 0,
        }
    }

    #[test]
    fn windows_run_with_only_linux_devices_gives_no_device_with_os() {
        let mut pool = Pool::new();
        pooled(&mut pool, card("dev-a", "linux", "\"proj-a\"", ""));
        pooled(&mut pool, card("dev-b", "linux", "\"proj-a\"", ""));
        let result = fit(&pool, &BTreeMap::new(), &need("proj-a", Some(Os::Windows), &[]));
        assert_eq!(result, Err(NoFit::NoDeviceWithOs));
        assert_eq!(NoFit::NoDeviceWithOs.label(), "no_device_with_os");
    }

    #[test]
    fn windows_run_gets_the_windows_device() {
        let mut pool = Pool::new();
        pooled(&mut pool, card("dev-a", "linux", "\"proj-a\"", ""));
        pooled(&mut pool, card("dev-b", "linux", "\"proj-a\"", ""));
        pooled(&mut pool, card("dev-w", "windows", "\"proj-a\"", ""));
        let result = fit(&pool, &BTreeMap::new(), &need("proj-a", Some(Os::Windows), &[]));
        assert_eq!(result, Ok(vec![DeviceId::new("dev-w").unwrap()]));
    }

    #[test]
    fn project_not_admitted_gets_nothing() {
        let mut pool = Pool::new();
        pooled(&mut pool, card("dev-a", "linux", "\"proj-a\"", ""));
        let result = fit(&pool, &BTreeMap::new(), &need("proj-b", None, &[]));
        assert_eq!(result, Err(NoFit::NotAdmitted));
        assert_eq!(NoFit::NotAdmitted.label(), "not_admitted");
        assert!(!admits(&card("dev-x", "linux", "", ""), "proj-a"));
    }

    #[test]
    fn empty_pool_gives_none_in_pool() {
        let pool = Pool::new();
        let result = fit(&pool, &BTreeMap::new(), &need("proj-a", None, &[]));
        assert_eq!(result, Err(NoFit::NoneInPool));
        assert_eq!(NoFit::NoneInPool.label(), "none_in_pool");
    }

    #[test]
    fn missing_program_gives_no_device_with_program() {
        let mut pool = Pool::new();
        pooled(&mut pool, card("dev-a", "linux", "\"proj-a\"", "git = \"2.50\"\n"));
        let result = fit(&pool, &BTreeMap::new(), &need("proj-a", None, &["git", "node"]));
        assert_eq!(result, Err(NoFit::NoDeviceWithProgram));
        assert_eq!(NoFit::NoDeviceWithProgram.label(), "no_device_with_program");
    }

    #[test]
    fn device_with_all_programs_is_returned() {
        let mut pool = Pool::new();
        pooled(&mut pool, card("dev-a", "linux", "\"proj-a\"", "git = \"2.50\"\n"));
        pooled(
            &mut pool,
            card("dev-b", "linux", "\"proj-a\"", "git = \"2.50\"\nnode = \"24\"\n"),
        );
        let result = fit(&pool, &BTreeMap::new(), &need("proj-a", None, &["git", "node"]));
        assert_eq!(result, Ok(vec![DeviceId::new("dev-b").unwrap()]));
    }

    fn load(used_memory_mib: u64, busy_cores: u32) -> Load {
        Load {
            used_memory_mib,
            busy_cores,
            sessions: 0,
        }
    }

    #[test]
    fn full_memory_excludes_the_device() {
        let mut pool = Pool::new();
        pooled(&mut pool, card("dev-a", "linux", "\"proj-a\"", ""));
        let loads = BTreeMap::from([("dev-a".to_string(), load(1000, 0))]);
        let mut n = need("proj-a", None, &[]);
        n.memory_mib = 100;
        assert_eq!(fit(&pool, &loads, &n), Err(NoFit::NotEnoughFreeMemory));
        assert_eq!(NoFit::NotEnoughFreeMemory.label(), "not_enough_free_memory");
        n.memory_mib = 24;
        assert_eq!(fit(&pool, &loads, &n), Ok(vec![DeviceId::new("dev-a").unwrap()]));
    }

    #[test]
    fn too_few_free_cores_exclude_the_device() {
        let mut pool = Pool::new();
        pooled(&mut pool, card("dev-a", "linux", "\"proj-a\"", ""));
        let loads = BTreeMap::from([("dev-a".to_string(), load(0, 1))]);
        let mut n = need("proj-a", None, &[]);
        n.cores = 2;
        assert_eq!(fit(&pool, &loads, &n), Err(NoFit::NotEnoughFreeCores));
        assert_eq!(NoFit::NotEnoughFreeCores.label(), "not_enough_free_cores");
        n.cores = 1;
        assert_eq!(fit(&pool, &loads, &n), Ok(vec![DeviceId::new("dev-a").unwrap()]));
    }

    #[test]
    fn order_is_free_memory_descending_then_id() {
        let mut pool = Pool::new();
        for id in ["dev-c", "dev-a", "dev-b"] {
            pooled(&mut pool, card(id, "linux", "\"proj-a\"", ""));
        }
        let loads = BTreeMap::from([("dev-a".to_string(), load(500, 0)), ("dev-c".to_string(), load(500, 0))]);
        let ids = |v: &[&str]| v.iter().map(|s| DeviceId::new(*s).unwrap()).collect::<Vec<_>>();
        let expected = Ok(ids(&["dev-b", "dev-a", "dev-c"]));
        assert_eq!(fit(&pool, &loads, &need("proj-a", None, &[])), expected);
        assert_eq!(fit(&pool, &loads, &need("proj-a", None, &[])), expected);
    }

    #[test]
    fn vanished_device_is_never_offered() {
        let mut pool = Pool::new();
        pooled(&mut pool, card("dev-a", "linux", "\"proj-a\"", ""));
        pooled(&mut pool, card("dev-b", "linux", "\"proj-a\"", ""));
        pool.touch(&DeviceId::new("dev-b").unwrap(), 100).unwrap();
        let gone = crate::vanish::sweep(&mut pool, 100, 50);
        assert_eq!(gone.len(), 1);
        let result = fit(&pool, &BTreeMap::new(), &need("proj-a", None, &[]));
        assert_eq!(result, Ok(vec![DeviceId::new("dev-b").unwrap()]));
    }

    #[test]
    fn linux_device_without_a_session_program_is_refused_for_a_session_only() {
        for only in ["bwrap = \"0.9.0\"\n", "socat = \"1.8.0\"\n"] {
            let mut pool = Pool::new();
            pooled(&mut pool, card("dev-a", "linux", "\"proj-a\"", only));
            let n = need("proj-a", None, &[]);
            let session = fit_session(&pool, &BTreeMap::new(), &n);
            assert_eq!(session, Err(NoFit::NoDeviceWithProgram), "{only}");
            let plain = fit(&pool, &BTreeMap::new(), &n);
            assert_eq!(plain, Ok(vec![DeviceId::new("dev-a").unwrap()]), "{only}");
        }
    }

    const SANDBOX: &str = "bwrap = \"0.9.0\"\nsocat = \"1.8.0\"\n";

    #[test]
    fn linux_device_with_both_session_programs_is_returned() {
        let mut pool = Pool::new();
        pooled(&mut pool, card("dev-a", "linux", "\"proj-a\"", SANDBOX));
        let result = fit_session(&pool, &BTreeMap::new(), &need("proj-a", None, &[]));
        assert_eq!(result, Ok(vec![DeviceId::new("dev-a").unwrap()]));
    }

    #[test]
    fn windows_device_needs_no_session_program() {
        let mut pool = Pool::new();
        pooled(&mut pool, card("dev-w", "windows", "\"proj-a\"", ""));
        let result = fit_session(&pool, &BTreeMap::new(), &need("proj-a", None, &[]));
        assert_eq!(result, Ok(vec![DeviceId::new("dev-w").unwrap()]));
    }

    #[test]
    fn of_two_linux_devices_only_the_complete_one_gets_a_session() {
        let mut pool = Pool::new();
        pooled(&mut pool, card("dev-a", "linux", "\"proj-a\"", "bwrap = \"0.9.0\"\n"));
        pooled(&mut pool, card("dev-b", "linux", "\"proj-a\"", SANDBOX));
        let result = fit_session(&pool, &BTreeMap::new(), &need("proj-a", None, &[]));
        assert_eq!(result, Ok(vec![DeviceId::new("dev-b").unwrap()]));
    }
}
