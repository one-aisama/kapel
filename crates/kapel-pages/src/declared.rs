//! The declared settings of a project's Norms page, by group, and the owner's change of one (R-144, R-143, R-088).

use crate::backend::registered;
use crate::norms;
use kapel_core::core::Core;
use kapel_core::pages::Refusal;
use kapel_env::change::Actor;
use kapel_env::class::Class;
use kapel_env::declared::{Domain, Value};
use kapel_env::declaredchange;
use kapel_journal::Recorded;
use kapel_link::{DeclaredChange, DeclaredGroup, DeclaredRow, Done, NormsPage, SettingClass, SettingLevel};
use kapel_wire::declaredhistory::{Level, declared_history};
use kapel_wire::declaredlog::{DeclaredLogError, override_setting};
use kapel_wire::declaredvalue::{DeclaredValueError, Effective, effective_settings};
use kapel_wire::word::record_word;
use kapel_word::{Origin, Subject, Verdict, WordKind, WordRecorder};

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
/// their settings in package order, each with its history; the norms and the clause counts of the groups.
pub fn page(events: &[Recorded], project: &str) -> Result<NormsPage, Refusal> {
    let refused = |error: DeclaredValueError| Refusal::Refused(error.to_string());
    let settings = effective_settings(events, project).map_err(refused)?;
    let current = settings.iter().map(|e| &e.setting);
    let values = current.map(|s| (s.declaration.name.clone(), s.current.clone()));
    let values = values.collect();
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
    let (norms, group_clauses) = norms::marked(events, project, &values, &groups)?;
    Ok(NormsPage {
        groups,
        norms,
        group_clauses,
    })
}

/// Why `value` is refused as outside the domain of the setting `name`.
fn outside(name: &str, value: &str, domain: &Domain) -> String {
    match domain {
        Domain::Values(list) => format!(
            "{value} is not a choice of {name}; the choices are: {}",
            list.join(", ")
        ),
        // Any text splits into words, so only a number is left to refuse.
        Domain::Number | Domain::Words => format!("{name} takes a finite number, and {value} is not one"),
    }
}

/// Records the owner's override of a declared setting of a registered project, with the owner's word that
/// the override cites. A refusal records nothing.
pub fn set(core: &mut Core, project: &str, name: &str, value: &str, why: &str, at_ms: u64) -> Result<Done, Refusal> {
    let refused = |text: String| Refusal::Refused(text);
    if !registered(core.events_after(0), project) {
        return Err(refused(format!("no project {project}")));
    }
    if why.trim().is_empty() {
        return Err(refused("why must not be empty".to_string()));
    }
    let effective = effective_settings(core.events_after(0), project).map_err(|e| refused(e.to_string()))?;
    let settings: Vec<_> = effective.into_iter().map(|e| e.setting).collect();
    let found = settings.iter().find(|s| s.declaration.name == name);
    let found = found.ok_or_else(|| refused(format!("no declared setting {name}")))?;
    let typed = match found.declaration.domain {
        // Text that is no number stays text, which is outside the domain.
        Domain::Number => value
            .trim()
            .parse()
            .map_or_else(|_| Value::Text(value.into()), Value::Number),
        Domain::Words => Value::Words(value.split_whitespace().map(String::from).collect()),
        Domain::Values(_) => Value::Text(value.into()),
    };
    let subject = Subject {
        project: project.into(),
        target: name.into(),
    };
    let origin = Origin::OwnerPanel { panel: "tui".into() };
    // A word on a quality setting is of a kind that authorizes nothing protected.
    let kind = match found.class {
        Class::Security => WordKind::SecurityBan,
        Class::Quality => WordKind::CenterAnswer,
    };
    let verdict = Some(Verdict::Yes);
    let word = WordRecorder::new()
        .record(origin, kind, why.into(), subject, at_ms, verdict, None, None)
        .map_err(|e| refused(format!("{e:?}")))?;
    core.batch(|core| {
        record_word(core, &word)?;
        let seq = core.events_after(0).last().map(|r| r.event().seq);
        let reference = format!("J-{}", seq.unwrap_or_default());
        // A blank reference is refused, never recorded as the center's change.
        let missing = DeclaredLogError::Refused(declaredchange::Refusal::OwnerWordRequired);
        let actor = Actor::owner_word(&reference).ok_or(missing)?;
        override_setting(core, project, &settings, name, typed, &actor, why)
    })
    .map_err(|error| match error {
        DeclaredLogError::Core(e) => Refusal::Unavailable(e.to_string()),
        DeclaredLogError::Refused(declaredchange::Refusal::OutsideDomain) => {
            refused(outside(name, value, &found.declaration.domain))
        }
        other => refused(other.to_string()),
    })?;
    Ok(Done {
        seq: core.events_after(0).last().map(|r| r.event().seq),
    })
}

#[cfg(test)]
mod tests {
    use crate::backend::Backend;
    use crate::live::NoLive;
    use kapel_core::core::Core;
    use kapel_core::pages::{Pages, Refusal};
    use kapel_env::change::{Actor, Change};
    use kapel_env::declared::Value;
    use kapel_journal::Who;
    use kapel_link::{Action, ClauseHolder, ClauseMark, GroupClauses, HolderKind, Page, Query, SettingLevel};
    use kapel_model::Role;
    use kapel_system::{record::Author, system::System};
    use kapel_wire::declaredlog::override_setting;
    use kapel_wire::declaredvalue::effective_settings;
    use kapel_wire::systemword::{Asked, change_system_guard, create_system};
    use kapel_wire::word::words_from_events;
    use kapel_word::WordKind;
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
        let mut auth = element("auth", "audit");
        auth["class"] = json!("security");
        let other = |id: &str, kind: &str, text: &str| json!({"id": id, "kind": kind, "class": "quality", "topic": "other", "enabled": true, "text": text});
        let norm = "name = 'safe'\nversion = '2'\n\
                    [[clauses]]\nid = '1'\ntitle = 'sealed'\nelements = ['sealer']\n\
                    [[clauses]]\nid = '2'\ntitle = 'bound'\nelements = ['binder']\n\
                    [[clauses]]\nid = '3'\ntitle = 'reviewed'";
        let elements = [
            element("tls", "net"),
            element("log", "audit"),
            element("port", "net"),
            auth,
            other("sealer", "check", "#kapel setting: tls\ntrue\n"),
            other("binder", "check", "#kapel setting: port\ntrue\n"),
            other("safe", "norm", norm),
        ];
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
        let expected = [("net", vec!["tls", "port"]), ("audit", vec!["log", "auth"])];
        assert_eq!(names.collect::<Vec<_>>(), expected);
        let marks = page.norms.iter().flat_map(|n| &n.clauses).map(|c| c.mark.clone());
        let off = ClauseMark::Off { reason: "slow".into() };
        let binder = ClauseHolder {
            kind: HolderKind::Check,
            id: "binder".into(),
        };
        let held = ClauseMark::Held { holders: vec![binder] };
        assert_eq!(marks.collect::<Vec<_>>(), [off, held, ClauseMark::TextOnly]);
        let counts = GroupClauses {
            group: "net".into(),
            held_by_checks: 1,
            switched_off: 1,
        };
        assert_eq!(page.group_clauses, [counts]);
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
            (SettingLevel::System, ("on", "off"), "center", "edited"),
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
        let set = |project: &str, name: &str, value: &str, why: &str| Action::SetDeclared {
            project: project.into(),
            name: name.into(),
            value: value.into(),
            why: why.into(),
        };
        let before = core.events_after(0).len();
        for (action, text) in [
            (
                set("p", "auth", "strict", "x"),
                "strict is not a choice of auth; the choices are: off, on",
            ),
            (set("p", "auth", "on", "x"), "the setting already has this value"),
            (set("p", "auth", "off", " "), "why must not be empty"),
            (set("p", "nope", "off", "x"), "no declared setting nope"),
            (set("q", "auth", "off", "x"), "no project q"),
        ] {
            let answer = backend.act(&mut core, &action);
            assert!(
                matches!(&answer, Err(Refusal::Refused(why)) if why.contains(text)),
                "{answer:?}"
            );
        }
        assert_eq!(core.events_after(0).len(), before);
        let done = backend.act(&mut core, &set("p", "auth", "off", "trusted"));
        let done = done.map_err(|e| format!("{e:?}"))?;
        assert_eq!(done.seq, core.events_after(0).last().map(|r| r.event().seq));
        assert_eq!(words_from_events(core.events_after(0)).len(), 1);
        let Ok(Page::Norms(page)) = backend.page_at(&core, &Query::Norms { project: "p".into() }, 0) else {
            return Err("no page".into());
        };
        let auth = &page.groups[1].rows[1];
        let changes = auth.history.iter().map(|c| {
            let values = (c.was.as_str(), c.became.as_str());
            (c.level, values, c.who.as_str(), c.why.as_str())
        });
        let expected = [(SettingLevel::Project, ("on", "off"), "owner", "trusted")];
        assert_eq!(
            (auth.value.as_str(), changes.collect::<Vec<_>>()),
            ("off", expected.to_vec())
        );
        let quality = backend.act(&mut core, &set("p", "log", "off", "noisy"));
        quality.map_err(|e| format!("{e:?}"))?;
        let events: Vec<_> = core.events_after(0).iter().map(|r| r.event()).collect();
        let changed = events.last().and_then(|e| e.data.as_ref()).ok_or("no change")?;
        assert_eq!((&changed["name"], &changed["who"]), (&json!("log"), &json!("owner")));
        let cited = events.iter().find(|e| changed["owner_word"] == format!("J-{}", e.seq));
        let cited = cited.ok_or("the cited entry is not in the journal")?;
        assert_eq!((cited.kind.as_str(), cited.who.role), ("owner_word", Role::Owner));
        let words = words_from_events(core.events_after(0));
        let said: Vec<_> = words.iter().map(|w| (w.kind, &*w.subject.target, &*w.text)).collect();
        let expected = [
            (WordKind::SecurityBan, "auth", "trusted"),
            (WordKind::CenterAnswer, "log", "noisy"),
        ];
        assert_eq!(said, expected);
        assert_eq!(cited.data, serde_json::to_value(&words[1]).ok());
        drop(std::fs::remove_dir_all(&dir));
        Ok(())
    }
}
