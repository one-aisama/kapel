//! A security setting is changed only by the owner with a word, and the Norms card shows the reason (R-158, R-088).

use kapel::wire_register::{record_default_system, register_event};
use kapel_core::core::Core;
use kapel_env::change::Actor;
use kapel_env::declared::Value;
use kapel_env::declaredchange::Refusal;
use kapel_journal::Who;
use kapel_link::{DeclaredRow, SettingLevel};
use kapel_model::Role;
use kapel_pages::declared::{page, set};
use kapel_project::card::ProjectKind;
use kapel_wire::declaredlog::{DeclaredLogError, override_setting};
use kapel_wire::declaredvalue::effective_settings;

type R = Result<(), Box<dyn std::error::Error>>;

fn owner() -> Who {
    Who {
        role: Role::Owner,
        session: None,
        env: None,
        model: None,
    }
}

fn row(core: &Core, name: &str) -> Result<DeclaredRow, Box<dyn std::error::Error>> {
    let page = page(core.events_after(0), "demo").map_err(|e| format!("{e:?}"))?;
    let rows = page.groups.into_iter().flat_map(|group| group.rows);
    Ok(rows.into_iter().find(|r| r.name == name).ok_or("no such row")?)
}

#[test]
fn only_the_owner_switches_secret_search_off_and_the_card_shows_why() -> R {
    let dir = std::env::temp_dir().join(format!("kapel-security-settings-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let mut core = Core::open(&dir.join("j.jsonl"))?;
    kapel::firststart::prepare(&mut core)?;
    let registered = register_event(core.events_after(0), "demo", ProjectKind::New, owner())?;
    core.record(registered.ok_or("registered twice")?.1)?;
    record_default_system(&mut core, "demo", owner())?;
    assert_eq!(row(&core, "secret_search")?.value, "on");

    let settings: Vec<_> = effective_settings(core.events_after(0), "demo")?
        .into_iter()
        .map(|e| e.setting)
        .collect();
    let off = Value::Text("off".into());
    let refused = override_setting(
        &mut core,
        "demo",
        &settings,
        "secret_search",
        off,
        &Actor::Center,
        "noisy",
    );
    assert!(matches!(
        refused,
        Err(DeclaredLogError::Refused(Refusal::OwnerWordRequired))
    ));
    assert_eq!(row(&core, "secret_search")?.value, "on");

    // The center changes a quality setting with a reason, and not without one.
    let off = Value::Text("none".into());
    let blank = override_setting(
        &mut core,
        "demo",
        &settings,
        "mutants",
        off.clone(),
        &Actor::Center,
        " ",
    );
    assert!(matches!(blank, Err(DeclaredLogError::Refused(Refusal::ReasonRequired))));
    override_setting(&mut core, "demo", &settings, "mutants", off, &Actor::Center, "too slow")?;
    let mutants = row(&core, "mutants")?;
    assert_eq!(mutants.value, "none");
    assert_eq!(mutants.history.last().map(|c| c.why.as_str()), Some("too slow"));

    set(
        &mut core,
        "demo",
        "secret_search",
        "off",
        "test fixtures hold fake keys",
        1,
    )
    .map_err(|e| format!("{e:?}"))?;
    let card = row(&core, "secret_search")?;
    assert_eq!((card.value.as_str(), card.is_default), ("off", false));
    let change = card.history.last().ok_or("no history")?;
    assert_eq!(change.why, "test fixtures hold fake keys");
    assert_eq!(change.level, SettingLevel::Project);
    assert_eq!(change.who, "owner");
    drop(std::fs::remove_dir_all(&dir));
    Ok(())
}
