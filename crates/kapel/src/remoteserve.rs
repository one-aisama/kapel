//! `kapel serve --device`: builds the driver of a project on an ssh device (R-005, R-061).

use crate::drive::Driver;
use crate::harness::LocalHarness;
use crate::localconfig::local_config_text;
use crate::projectfiles::load_project;
use crate::remoteclone::RemoteRepo;
use crate::remoteconnect::connect;
use crate::remoteharness::RemoteHarness;
use crate::serve::{ServeOptions, build_with};
use kapel_core::core::Core;
use kapel_env::coderules::CodeRules;
use kapel_plan::PlanFile;
use kapel_wire::linestart::Executor;
use kapel_wire::sessionexec::SessionExecutor;
use std::path::PathBuf;
use std::sync::Arc;

/// The driver of `serve --project --device`: connects the device, then builds with its repository.
pub fn remote_driver(core: &mut Core, project: PathBuf, device: &str) -> Result<Driver, String> {
    let config_text = local_config_text(&|name| std::env::var(name).ok())?;
    let remote = connect(core, &config_text, device, &load_project(&project)?.file.name)?;
    let claude = "claude".to_string();
    build_with(
        core,
        ServeOptions {
            project,
            config_text,
            claude,
        },
        None,
        Some(remote),
    )
}

/// The session executor over the local harness, or over the remote one when the device builds.
pub fn executor(
    local: LocalHarness,
    remote: Option<Arc<RemoteRepo>>,
    (name, plan, rules): (String, PlanFile, CodeRules),
) -> Box<dyn Executor + Send> {
    match remote {
        Some(remote) => Box::new(SessionExecutor::new(
            RemoteHarness { local, remote },
            name,
            plan,
            rules,
            None,
        )),
        None => Box::new(SessionExecutor::new(local, name, plan, rules, None)),
    }
}
