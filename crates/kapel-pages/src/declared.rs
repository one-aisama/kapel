//! The declared settings of a project's Norms page, by group, with their effective values (R-144, R-143).

use kapel_core::pages::Refusal;
use kapel_env::class::Class;
use kapel_env::declared::{Domain, Value};
use kapel_journal::Recorded;
use kapel_link::{DeclaredChange, DeclaredGroup, DeclaredRow, NormsPage, SettingClass, SettingLevel};
use kapel_wire::declaredhistory::{Level, declared_history};
use kapel_wire::declaredvalue::{DeclaredValueError, Effective, effective_settings};

/// A value as the page shows it; words hold no whitespace, so a space separates them.
fn shown(value: &Value) -> String {
    match value {
        Value::Number(number) => number.to_string(),
        Value::Text(text) => text.clone(),
        Value::Words(words) => words.join(" "),
    }
}

/// The changes of one setting in journal order, as the page shows them.
fn history(events: &[Recorded], project: &str, name: &str) -> Result<Vec<DeclaredChange>, DeclaredValueError> {
    let changes = declared_history(events, project, name)?.into_iter();
    let shown = changes.map(|change| DeclaredChange {
        was: shown(&change.was),
        became: shown(&change.became),
        who: change.who.role.label().to_string(),
        at_ms: change.at_ms,
        why: change.why,
        level: match change.level {
            Level::System => SettingLevel::System,
            Level::Project => SettingLevel::Project,
        },
    });
    Ok(shown.collect())
}

fn row(effective: Effective) -> DeclaredRow {
    let setting = effective.setting;
    let declaration = setting.declaration;
    DeclaredRow {
        class: match setting.class {
            Class::Security => SettingClass::Security,
            Class::Quality => SettingClass::Quality,
        },
        value: shown(&setting.current),
        choices: match declaration.domain {
            Domain::Values(list) => list,
            Domain::Number | Domain::Words => Vec::new(),
        },
        is_default: effective.is_default,
        default_reason: effective.default_reason,
        name: declaration.name,
        group: declaration.group,
        norm: declaration.norm,
        clause: declaration.clause,
        history: Vec::new(),
    }
}

/// The Norms page of a registered project: the groups in the order of the first setting of each,
/// their settings in package order, each with its history. Norms and clause counts are not filled yet.
pub fn page(events: &[Recorded], project: &str) -> Result<NormsPage, Refusal> {
    let refused = |error: DeclaredValueError| Refusal::Refused(error.to_string());
    let settings = effective_settings(events, project).map_err(refused)?;
    let mut groups: Vec<DeclaredGroup> = Vec::new();
    for mut row in settings.into_iter().map(row) {
        row.history = history(events, project, &row.name).map_err(refused)?;
        match groups.iter_mut().find(|group| group.name == row.group) {
            Some(group) => group.rows.push(row),
            None => groups.push(DeclaredGroup {
                name: row.group.clone(),
                rows: vec![row],
            }),
        }
    }
    Ok(NormsPage {
        groups,
        norms: Vec::new(),
        group_clauses: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use crate::backend::Backend;
    use crate::live::NoLive;
    use kapel_core::core::Core;
    use kapel_core::pages::Refusal;
    use kapel_env::change::{Actor, Change};
    use kapel_env::declared::Value;
    use kapel_journal::Who;
    use kapel_link::{Page, Query, SettingLevel};
    use kapel_model::Role;
    use kapel_system::{record::Author, system::System};
    use kapel_wire::declaredlog::override_setting;
    use kapel_wire::declaredvalue::effective_settings;
    use kapel_wire::systemword::{Asked, change_system_guard, create_system};
    use serde_json::{Value as Json, json};

    type R = Result<(), Box<dyn std::error::Error>>;

    fn put(core: &mut Core, kind: &str, data: Json) -> R {
        let event = json!({"seq": 0, "kind": kind, "project": "p", "who": {"role": "owner"}, "data": data});
        core.record(serde_json::from_value(event)?)?;
        Ok(())
    }

    #[test]
    fn the_norms_page_shows_the_declared_settings_by_group() -> R {
        let dir = std::env::temp_dir().join(format!("kapel-pages-declared-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let mut core = Core::open(&dir.join("j.jsonl"))?;
        let element = |name: &str, group: &str| {
            let text = format!(
                "name = '{name}'\ngroup = '{group}'\ndomain = {{ values = ['off', 'on'] }}\n\
                 default = 'on'\nreason = 'because'\nnorm = 'n'\nclause = '1'"
            );
            json!({"id": name, "kind": "setting", "class": "quality", "topic": "other", "enabled": true, "text": text})
        };
        let elements = [element("tls", "net"), element("log", "audit"), element("port", "net")];
        let package = json!({"version": 1, "elements": elements, "docs": []});
        let card = json!({"number": 1, "name": "p", "kind": "new", "package": 1});
        put(
            &mut core,
            "project_registered",
            json!({"card": card, "package": package}),
        )?;
        let system: System = serde_json::from_value(json!({
            "name": "web", "logic": "l", "steps": [], "rules": [], "utilities": [], "hooks": [],
            "watchers": [], "counters": [], "plan_template": "t", "package": package,
        }))?;
        let who = Who {
            role: Role::Center,
            session: Some("s7".into()),
            env: None,
            model: None,
        };
        let (author, actor) = (Author::new(who).map_err(|e| format!("{e:?}"))?, Actor::Center);
        let asked = Asked {
            project: "p",
            actor: &actor,
            author: &author,
        };
        create_system(&mut core, asked, system).map_err(|e| format!("{e:?}"))?;
        put(
            &mut core,
            "project_system_switched",
            json!({"system": "web", "from": null}),
        )?;
        let effective = effective_settings(core.events_after(0), "p")?;
        let settings: Vec<_> = effective.into_iter().map(|e| e.setting).collect();
        let off = Value::Text("off".into());
        override_setting(&mut core, "p", &settings, "tls", off, &actor, "slow")?;
        let new_text = "name = 'tls'\ngroup = 'net'\ndomain = { values = ['off', 'on'] }\n\
                        default = 'off'\nreason = 'exposed'\nnorm = 'n'\nclause = '1'";
        let edit = Change::Edit {
            new_text: new_text.into(),
        };
        change_system_guard(&mut core, asked, "web", "tls", edit, "edited").map_err(|e| format!("{e:?}"))?;
        let mut backend = Backend::new(NoLive);
        let Ok(Page::Norms(page)) = backend.page_at(&core, &Query::Norms { project: "p".into() }, 0) else {
            return Err("no page".into());
        };
        let names = page.groups.iter().map(|g| {
            let rows: Vec<_> = g.rows.iter().map(|r| r.name.as_str()).collect();
            (g.name.as_str(), rows)
        });
        let expected = [("net", vec!["tls", "port"]), ("audit", vec!["log"])];
        assert_eq!(names.collect::<Vec<_>>(), expected);
        let tls = &page.groups[0].rows[0];
        assert_eq!((tls.value.as_str(), tls.is_default), ("off", false));
        assert_eq!((&*tls.default_reason, &*tls.choices.join(",")), ("exposed", "off,on"));
        assert_eq!((tls.norm.as_deref(), tls.clause.as_deref()), (Some("n"), Some("1")));
        let changes = tls.history.iter().map(|c| {
            let values = (c.was.as_str(), c.became.as_str());
            (c.level, values, c.who.as_str(), c.why.as_str())
        });
        let expected = [
            (SettingLevel::Project, ("on", "off"), "center", "slow"),
            (SettingLevel::System, ("on", "off"), "center", "exposed"),
        ];
        assert_eq!(changes.collect::<Vec<_>>(), expected);
        let times = core.events_after(0).iter().rev().take(2).map(|r| r.at_ms());
        assert!(times.eq(tls.history.iter().rev().map(|c| c.at_ms)));
        assert!(page.groups[0].rows[1].history.is_empty());
        let unknown = backend.page_at(&core, &Query::Norms { project: "q".into() }, 0);
        assert!(
            matches!(&unknown, Err(Refusal::Refused(why)) if why == "no project q"),
            "{unknown:?}"
        );
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }
}
