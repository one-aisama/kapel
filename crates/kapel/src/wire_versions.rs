//! The head of a green snapshot gets its version number, and the owner's answer on a version is applied (R-080, R-081, R-082).

use kapel_core::core::Core;
use kapel_merge::version::Version;
use kapel_plan::PlanFile;
use kapel_project::localproject::LocalProject;
use kapel_wire::versionanswer::{Answered, answer_version as apply_answer};
use kapel_wire::versions::{VersionsError, publish_version};

/// Publishes the version of the green snapshot head `commit`; a commit that has one keeps it. A failure
/// is printed, as the snapshot is already green (a journal fault stays set in the core).
pub fn published(core: &mut Core, project: &str, commit: &str) {
    match publish_version(core, project, commit) {
        Ok(_) | Err(VersionsError::CommitPublished { .. }) => {}
        Err(error) => eprintln!("kapel: version of {commit} not published: {error}"),
    }
}

/// Applies the owner's recorded word on `version` of the served `project` with its loaded `plan`; gives one
/// sentence for the owner.
pub fn answer_version(
    core: &mut Core,
    project: &LocalProject,
    plan: &PlanFile,
    version: &str,
) -> Result<String, String> {
    let version: Version = version
        .parse()
        .map_err(|e| format!("{version:?} is not a version number: {e}"))?;
    let answered = apply_answer(core, plan, &project.name, version, project.no_on_stable());
    Ok(
        match answered.map_err(|e| format!("Version {version} was not answered: {e:?}"))? {
            Answered::Released(v) => format!("Version {v} is released to the stable channel."),
            Answered::Corrected { version, item, .. } => {
                format!("Version {version} is kept; correction item {item} is added.")
            }
            Answered::NoSetting { version } => {
                format!("Version {version} is stable and the project has no on_stable_no setting; nothing was done.")
            }
            Answered::RollbackAsked { bad, restored } => {
                format!(
                    "The rollback of version {bad} to the code of {restored} is started; stable changes after it is merged."
                )
            }
        },
    )
}
