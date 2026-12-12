//! A rules core refused twice for a project overview or its length asks the owner and carries out the answer (R-113, R-085).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use kapel_core::core::Core;
use kapel_journal::Recorded;
use kapel_project::coreoverview::{Overview, Repository};
use kapel_project::rulescore::RulesCore;
use kapel_wire::confirmgate::added_existing;
use kapel_wire::inbox::{record_withdrawal, waiting_from_events};
use kapel_wire::rulescheck::change_core_limit;
use kapel_wire::settingslog::settings_from_events;
use kapel_wire::word::{record_word, words_from_events};
use kapel_word::{OwnerWord, Subject, Verdict, WordKind};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::coreentries::{self, first_words};
use crate::gatenotice::raise_choice;
use crate::projectfiles::read_local;
use crate::recover::program_event;
use crate::steprun::Mirror;

const REFUSED: &str = "core_refused";
const HANDLED: &str = "core_answer_handled";
const GONE: &str = "core_entries_gone";
const KEPT: &str = "core-kept";
const LEAVE_OUT: &str = "Leave these entries out of the core";
const KEEP: &str = "Keep them, they are rules";
const RAISE: &str = "Raise the core limit to ";

pub(crate) fn principles(repo: &Path) -> Result<Vec<String>, String> {
    let parse = toml::from_str::<BTreeMap<String, Vec<String>>>;
    let mut keys = crate::wire_steps::evidence_file(repo, "principles.toml", parse)?;
    let found = keys.remove("principles").filter(|_| keys.is_empty());
    found.ok_or_else(|| "principles.toml: the only key must be principles".to_owned())
}

/// Whether a text is a project overview the owner has not called a rule.
pub(crate) fn overview_of(events: &[Recorded], project: &str, repo: &Path) -> impl Fn(&str) -> bool + use<> {
    let kept = kept_texts(events, project);
    let repository = Repository::read(repo);
    move |text| !kept.contains(text) && repository.overview(text).is_some()
}

fn kept_texts(events: &[Recorded], project: &str) -> BTreeSet<String> {
    words_from_events(events)
        .into_iter()
        .filter(|w| w.kind == WordKind::CenterAnswer && w.subject.project == project && w.subject.target == KEPT)
        .map(|w| w.text)
        .collect()
}

fn overviews(events: &[Recorded], project: &str, repo: &Path, texts: &[String]) -> Vec<(usize, Overview)> {
    if !added_existing(project, events) {
        return Vec::new();
    }
    let kept = kept_texts(events, project);
    let repository = Repository::read(repo);
    let judged = texts.iter().enumerate().filter(|(_, text)| !kept.contains(*text));
    judged
        .filter_map(|(at, text)| Some((at, repository.overview(text)?)))
        .collect()
}

fn named(texts: &[String], found: &[(usize, Overview)]) -> String {
    let line = |(at, why): &(usize, Overview)| format!("principle {} \"{}\": {why}", at + 1, first_words(&texts[*at]));
    found.iter().map(line).collect::<Vec<_>>().join("; ")
}

/// Why the Principles step refuses the texts as a project overview.
pub(crate) fn overview_refusal(events: &[Recorded], project: &str, repo: &Path, texts: &[String]) -> Option<String> {
    let found = overviews(events, project, repo, texts);
    (!found.is_empty()).then(|| {
        format!(
            "a project overview in the rules core: {}. Principles are only rules that cannot be seen in the code",
            named(texts, &found)
        )
    })
}

/// What refuses the core of the principles file as it is now.
struct Held {
    texts: Vec<String>,
    why: Why,
}

enum Why {
    Overview(Vec<(usize, Overview)>),
    /// The size of the core, its limit and how many last entries must go to fit.
    Long(usize, u64, Option<usize>),
}

fn has_principle<'a>(texts: impl IntoIterator<Item = &'a String>) -> bool {
    texts.into_iter().any(|text| !text.trim().is_empty())
}

fn held(events: &[Recorded], project: &str, repo: &Path) -> Option<Held> {
    if !added_existing(project, events) {
        return None;
    }
    let texts = principles(repo).ok().filter(|texts| has_principle(texts))?;
    let found = overviews(events, project, repo, &texts);
    if !found.is_empty() {
        let why = Why::Overview(found);
        return Some(Held { texts, why });
    }
    let settings = settings_from_events(events, project).ok()?;
    let check = |texts: &[String]| {
        let core = RulesCore::for_template(texts, None).ok()?;
        Some(core.check(&settings))
    };
    let whole = check(&texts).filter(|check| check.is_red())?;
    let drop = (1..texts.len()).find(|drop| {
        let left = &texts[..texts.len() - drop];
        has_principle(left) && check(left).is_some_and(|check| !check.is_red())
    });
    let why = Why::Long(whole.lines, settings.get("rules_core_limit").unwrap_or(0), drop);
    Some(Held { texts, why })
}

impl Held {
    fn id(&self, project: &str) -> String {
        let kind = match self.why {
            Why::Overview(_) => "overview",
            Why::Long(..) => "length",
        };
        let digest = format!("{:x}", Sha256::digest(self.texts.join("\0")));
        format!("core/{project}/{kind}/{}", &digest[..16])
    }

    /// The positions of the entries that leaving out removes; empty when that cannot help.
    fn leaving(&self) -> Vec<usize> {
        match &self.why {
            Why::Overview(found) => {
                let out: Vec<usize> = found.iter().map(|(at, _)| *at).collect();
                let left = self.texts.iter().enumerate().filter(|(at, _)| !out.contains(at));
                match has_principle(left.map(|(_, text)| text)) {
                    true => out,
                    false => Vec::new(),
                }
            }
            Why::Long(_, _, drop) => {
                drop.map_or_else(Vec::new, |drop| (self.texts.len() - drop..self.texts.len()).collect())
            }
        }
    }

    fn left(&self) -> Vec<String> {
        self.leaving().iter().map(|at| self.texts[*at].clone()).collect()
    }

    fn options(&self) -> Vec<String> {
        let mut options = Vec::new();
        if !self.leaving().is_empty() {
            options.push(LEAVE_OUT.to_owned());
        }
        match self.why {
            Why::Overview(_) => options.push(KEEP.to_owned()),
            Why::Long(lines, ..) => options.push(format!("{RAISE}{lines} lines")),
        }
        options
    }

    fn title(&self, project: &str) -> String {
        match &self.why {
            Why::Overview(found) => format!(
                "The rules core of {project} was refused twice: it holds a project overview, not only rules.\n{}",
                named(&self.texts, found)
            ),
            Why::Long(lines, limit, _) => {
                let out: Vec<String> = self.leaving().iter().map(|at| (at + 1).to_string()).collect();
                let fit = match out.is_empty() {
                    true => String::new(),
                    false => format!("\nLeaving out the principles {} makes it fit.", out.join(", ")),
                };
                format!(
                    "The rules core of {project} was refused twice: it is {lines} lines, the limit is {limit}.{fit}"
                )
            }
        }
    }
}

/// Takes back each waiting item of the project's core other than `current`.
fn withdraw_others(core: &mut Core, project: &str, current: Option<&str>) {
    let head = format!("core/{project}/");
    let mut items = waiting_from_events(core.events_after(0));
    items.retain(|w| w.id.starts_with(&head) && Some(w.id.as_str()) != current);
    for item in items {
        if let Err(error) = record_withdrawal(core, project, &item.id, "the principles changed") {
            eprintln!("kapel: the item {} is not withdrawn: {error}", item.id);
        }
    }
}

fn note(core: &mut Core, project: &str, kind: &str, data: Value) {
    let mut event = program_event(project, kind, None);
    event.data = Some(data);
    if let Err(error) = core.record(event) {
        eprintln!("kapel: {project}: {kind} is not recorded: {error}");
    }
}

/// After the session handed in its principles: from the second refused core on, the owner is asked.
pub(crate) fn handed_in(core: &mut Core, folder: &Path, project: &str) {
    let Ok((repo, _)) = read_local(folder) else {
        return;
    };
    let held = held(core.events_after(0), project, &repo);
    let id = held.as_ref().map(|held| held.id(project));
    withdraw_others(core, project, id.as_deref());
    let (Some(held), Some(id)) = (held, id) else {
        return;
    };
    note(core, project, REFUSED, json!({"item_id": id, "leaving": held.left()}));
    let events = core.events_after(0).iter().map(Recorded::event);
    let times = events.filter(|e| e.kind == REFUSED && e.project == project).count();
    if times > 1 {
        raise_choice(core, project, &id, &held.title(project), &held.options());
    }
}

/// The latest answered item under `head` with no `handled` event yet, with the option picked.
pub(crate) fn unhandled(events: &[Recorded], head: &str, handled: &'static str) -> Option<(String, String)> {
    let all = || events.iter().map(Recorded::event);
    let of = |kind: &'static str, key: &'static str, id: String| {
        all().filter(move |e| e.kind == kind && e.data.as_ref().is_some_and(|d| d[key] == id.as_str()))
    };
    all().rev().filter(|e| e.kind == "inbox_item_answered").find_map(|e| {
        let data = e.data.as_ref()?;
        let id = data["item_id"].as_str().filter(|id| id.starts_with(head))?;
        if of(handled, "item_id", id.to_owned()).next().is_some() {
            return None;
        }
        let choice = usize::try_from(data["choice"].as_u64()?).ok()?;
        let added = of("inbox_item_added", "id", id.to_owned()).next_back()?;
        let option = added.data.as_ref()?["options"].get(choice)?.as_str()?;
        Some((id.to_owned(), option.to_owned()))
    })
}

/// The entries the item offered to leave out when the core was last refused under its id.
fn offered(events: &[Recorded], id: &str) -> Option<Vec<String>> {
    let refused = events.iter().rev().map(Recorded::event).filter(|e| e.kind == REFUSED);
    let mut data = refused.filter_map(|e| e.data.as_ref()).filter(|d| d["item_id"] == id);
    data.find_map(|d| serde_json::from_value(d["leaving"].clone()).ok())
}

fn now_ms() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    u64::try_from(since.as_millis()).unwrap_or(u64::MAX)
}

fn keep(core: &mut Core, project: &str, texts: &[String], found: &[(usize, Overview)]) -> Result<(), String> {
    for (at, _) in found {
        let subject = Subject {
            project: project.into(),
            target: KEPT.into(),
        };
        let (kind, text, yes) = (WordKind::CenterAnswer, texts[*at].clone(), Some(Verdict::Yes));
        let word = OwnerWord::new(kind, text, subject, now_ms(), yes, None, None).map_err(|e| format!("{e:?}"))?;
        record_word(core, &word).map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn raise_limit(core: &mut Core, project: &str, lines: usize) -> Result<(), String> {
    let mut settings = settings_from_events(core.events_after(0), project).map_err(|e| e.to_string())?;
    let lines = u64::try_from(lines).map_err(|e| e.to_string())?;
    let why = "the owner's answer on the refused rules core";
    change_core_limit(core, &mut settings, project, lines, "owner", why, now_ms(), None)
        .map(drop)
        .map_err(|e| e.to_string())
}

/// Carries out an answered item of the core; true when the step is to be tried again.
pub(crate) fn carry_out(core: &mut Core, folder: &Path, project: &str, mirror: &Mirror) -> bool {
    let head = format!("core/{project}/");
    let Some((id, option)) = unhandled(core.events_after(0), &head, HANDLED) else {
        return false;
    };
    let mut gone = Vec::new();
    let done = read_local(folder).and_then(|(repo, _)| {
        let held = held(core.events_after(0), project, &repo).filter(|held| held.id(project) == id);
        if option == LEAVE_OUT {
            if let Some(out) = offered(core.events_after(0), &id).or_else(|| held.map(|held| held.left())) {
                gone = coreentries::leave_out(&repo, mirror, &out)?;
            }
            return Ok(());
        }
        let Some(held) = held else {
            return Ok(());
        };
        match &held.why {
            Why::Overview(found) if option == KEEP => keep(core, project, &held.texts, found),
            Why::Long(lines, ..) if option.starts_with(RAISE) => raise_limit(core, project, *lines),
            _ => Err(format!("the option \"{option}\" does not fit")),
        }
    });
    if let Err(error) = &done {
        eprintln!("kapel: {project}: the answer on the rules core is not carried out: {error}");
    }
    if !gone.is_empty() {
        note(core, project, GONE, json!({"item_id": id, "gone": gone}));
    }
    note(core, project, HANDLED, json!({"item_id": id, "failed": done.err()}));
    true
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::coreentries::FILE;
    use crate::host::Host;
    use crate::remoteclone::core_git;
    use crate::rulesortstart::tell_sorting;
    use crate::seedfolder::AS_KAPEL;
    use crate::stepkeeper::StepKeeper;
    use crate::stepnotes::step_note;
    use crate::testdir::TestDir;
    use crate::wire_register::register_in;
    use crate::wire_steps::{StepEnv, record_step};
    use kapel_journal::Who;
    use kapel_link::Reply;
    use kapel_model::Role;
    use kapel_pages::{answer::answer, live::Live};
    use kapel_project::card::ProjectKind;
    use kapel_project::steplog::{progress, rules_core, step_event};
    use kapel_project::template::Step;
    use kapel_runs::local::Limiter;
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    pub(crate) type Outcome<T = ()> = Result<T, Box<dyn std::error::Error>>;

    const RULE: &str = "All database access goes through one module.";
    const HEADING: &str = "## Layout of the shop";
    const SECOND_HEADING: &str = "## Another part of the shop";

    const DESCRIPTION: &str = "task = 'sell soap'\ngoal = 'sell'\nin_scope = ['a']\nout_of_scope = ['b']\n\
                               scenarios = [{ text = 'buy', check = 'sold' }]\nconstraints = ['c']\nunclear = []";
    const REQUIREMENTS: &str = "### R-001 Buy\n- What: soap is bought\n- Check: test: buy one\n\
                                - Source: notes\n- Origin: derived\n";

    pub(crate) fn who() -> Who {
        Who {
            role: Role::Program,
            session: None,
            env: None,
            model: None,
        }
    }

    struct NoLive;
    impl Live for NoLive {}

    /// An ordinary repository added through `register_in`, with its creation keeper.
    pub(crate) struct Added {
        pub(crate) folder: PathBuf,
        pub(crate) name: String,
        pub(crate) core: Core,
        keeper: StepKeeper,
        host: Host,
        _dirs: [TestDir; 2],
    }

    impl Added {
        pub(crate) fn new(tag: &str) -> Outcome<Added> {
            let repo = TestDir::new("kapel-corehold", tag)?;
            let files = [
                ("src/app/main.py", "print('soap')\n"),
                ("src/store/db.py", "rows = []\n"),
                ("tests/test_app.py", "def test_app():\n    pass\n"),
                ("pyproject.toml", "[project]\nname = 'soap'\n"),
            ];
            core_git(&repo, &["init", "-q", "-b", "main"])?;
            for (path, text) in files {
                std::fs::create_dir_all(repo.join(path).parent().ok_or("no parent")?)?;
                std::fs::write(repo.join(path), text)?;
            }
            core_git(&repo, &["add", "-A"])?;
            core_git(&repo, &[&AS_KAPEL[..], &["commit", "-q", "-m", "soap"]].concat())?;
            let journal = TestDir::new("kapel-corehold-journal", tag)?;
            let mut core = Core::open(&journal.join("j.jsonl"))?;
            crate::firststart::prepare(&mut core)?;
            register_in(&mut core, &repo, ProjectKind::Existing)?;
            let mut events = core.events_after(0).iter().map(Recorded::event);
            let name = events.find(|e| e.kind == "project_created").ok_or("not added")?;
            let name = name.project.to_string();
            std::fs::create_dir_all(repo.join(".kapel/template"))?;
            std::fs::write(repo.join(".kapel/template/description.toml"), DESCRIPTION)?;
            std::fs::write(repo.join("docs/requirements.md"), REQUIREMENTS)?;
            let folder = repo.canonicalize()?;
            let keeper = StepKeeper::new(folder.clone(), "claude".into(), Limiter::default());
            let mut added = Added {
                folder,
                name,
                core,
                keeper,
                host: Host::new()?,
                _dirs: [repo, journal],
            };
            added.record(Step::Description)?;
            Ok(added)
        }

        pub(crate) fn step(&self, step: Step) -> Outcome<Result<kapel_journal::Event, String>> {
            let env = StepEnv {
                claude: "claude".into(),
                limiter: Limiter::default(),
                review_timeout: Duration::from_secs(10),
            };
            Ok(record_step(&self.folder, self.core.events_after(0), who(), step, &env))
        }

        pub(crate) fn record(&mut self, step: Step) -> Outcome {
            let event = self.step(step)??;
            self.core.record(event)?;
            Ok(())
        }

        fn write(&self, principles: &[&str]) -> Outcome {
            let text = format!("principles = {}\n", serde_json::to_string(principles)?);
            Ok(std::fs::write(self.folder.join(FILE), text)?)
        }

        fn count(&self, kind: &str) -> usize {
            let events = self.core.events_after(0).iter();
            events.filter(|r| r.event().kind == kind).count()
        }

        fn advance_until(&mut self, done: impl Fn(&Added) -> bool) -> Outcome {
            let end = Instant::now() + Duration::from_secs(90);
            while !done(self) {
                if Instant::now() > end {
                    return Err("the keeper does not get there".into());
                }
                self.keeper.advance(&mut self.core, &self.name, &self.host)?;
                std::thread::sleep(Duration::from_millis(10));
            }
            Ok(())
        }

        /// The session ends a turn and the core it holds is refused.
        fn hands_in(&mut self) -> Outcome {
            let before = self.count(REFUSED);
            self.keeper.turn_ended("creation-1");
            self.advance_until(|added| added.count(REFUSED) > before)
        }

        fn passes(&mut self) -> Outcome {
            self.advance_until(|added| {
                progress(&added.name, added.core.events_after(0)).next() != Some(Step::Principles)
            })
        }

        fn items(&self) -> Vec<(String, Vec<String>)> {
            let waiting = waiting_from_events(self.core.events_after(0));
            let events = self.core.events_after(0).iter().map(Recorded::event);
            let added = events.filter(|e| e.kind == "inbox_item_added");
            let data = added.filter_map(|e| e.data.as_ref());
            data.filter_map(|d| {
                let id = d["id"].as_str().filter(|id| waiting.iter().any(|w| w.id == *id))?;
                let options = d["options"].as_array()?.iter();
                let options = options.filter_map(Value::as_str).map(str::to_owned).collect();
                id.starts_with("core/").then(|| (id.to_owned(), options))
            })
            .collect()
        }

        fn choose(&mut self, option: &str) -> Outcome {
            let (id, options) = self.items().pop().ok_or("no item")?;
            let at = options.iter().position(|o| o == option).ok_or("no such option")?;
            let reply = Reply::Choice {
                index: u32::try_from(at)?,
                text: option.into(),
            };
            answer(&mut self.core, &mut NoLive, &format!("inbox/{id}"), &reply, 1).map_err(|e| format!("{e:?}"))?;
            Ok(())
        }

        fn kept_core(&self) -> String {
            rules_core(&self.name, self.core.events_after(0)).unwrap_or_default()
        }

        fn lines(&self, principles: &[&str]) -> Outcome<u64> {
            let texts: Vec<String> = principles.iter().map(|p| (*p).to_owned()).collect();
            let settings = settings_from_events(self.core.events_after(0), &self.name)?;
            let core = RulesCore::for_template(&texts, None).map_err(|e| format!("{e:?}"))?;
            Ok(u64::try_from(core.check(&settings).lines)?)
        }

        fn limit(&mut self, lines: u64) -> Outcome {
            let mut settings = settings_from_events(self.core.events_after(0), &self.name)?;
            change_core_limit(
                &mut self.core,
                &mut settings,
                &self.name,
                lines,
                "owner",
                "test",
                1,
                None,
            )?;
            Ok(())
        }

        fn raised_twice(&mut self) -> Outcome {
            self.hands_in()?;
            assert!(self.items().is_empty(), "the first refusal only tells the session");
            self.hands_in()?;
            self.hands_in()?;
            assert_eq!(self.items().len(), 1);
            Ok(())
        }
    }

    #[test]
    fn an_overview_is_refused_by_name_and_the_owner_is_asked_once_from_the_second_time() -> Outcome {
        let mut added = Added::new("overview")?;
        assert!(step_note(&added.name, added.core.events_after(0)).contains("never an overview of the project"));
        added.write(&[RULE, HEADING])?;
        let refusal = added.step(Step::Principles)?.err().ok_or("passed")?;
        let told = "principle 2 \"## Layout of the shop\": it holds a Markdown heading";
        assert!(refusal.contains(told), "{refusal}");
        added.raised_twice()?;
        let (_, options) = added.items().remove(0);
        assert_eq!(options, [LEAVE_OUT, KEEP]);
        Ok(())
    }

    #[test]
    fn leaving_the_overview_out_rewrites_the_file_and_passes_the_step() -> Outcome {
        let mut added = Added::new("leave-overview")?;
        added.write(&[HEADING, RULE])?;
        added.raised_twice()?;
        added.choose(LEAVE_OUT)?;
        added.passes()?;
        assert_eq!(principles(&added.folder)?, [RULE]);
        assert!(!added.kept_core().contains(HEADING));
        Ok(())
    }

    fn last_data(added: &Added, kind: &str) -> Outcome<Value> {
        let events = added.core.events_after(0).iter().rev().map(Recorded::event);
        let found = events.filter(|e| e.kind == kind).find_map(|e| e.data.clone());
        Ok(found.ok_or("no such event")?)
    }

    #[test]
    fn a_file_shortened_after_the_item_loses_the_rest_and_names_the_gone_entry() -> Outcome {
        let mut added = Added::new("shortened")?;
        added.write(&[HEADING, RULE, SECOND_HEADING])?;
        added.raised_twice()?;
        added.choose(LEAVE_OUT)?;
        added.write(&[RULE, SECOND_HEADING])?;
        assert!(carry_out(&mut added.core, &added.folder, &added.name, &None));
        assert_eq!(principles(&added.folder)?, [RULE]);
        assert_eq!(added.count(GONE), 1);
        assert_eq!(last_data(&added, GONE)?["gone"], json!([HEADING]));
        assert_eq!(last_data(&added, HANDLED)?["failed"], Value::Null);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn on_a_device_the_current_file_loses_the_entries_and_keeps_the_later_one() -> Outcome {
        use crate::remoteclone::tests::{Fixture, LOCAL_SH};

        const LATER: &str = "Money is counted in cents.";
        let mut added = Added::new("device")?;
        added.write(&[HEADING, RULE])?;
        added.raised_twice()?;
        added.choose(LEAVE_OUT)?;
        let fixture = Fixture::new("corehold-device", LOCAL_SH);
        let device = fixture.0.join("session");
        std::fs::create_dir_all(device.join(".kapel/template"))?;
        let text = format!("principles = {}\n", serde_json::to_string(&[HEADING, RULE, LATER])?);
        std::fs::write(device.join(FILE), text)?;
        let mirror = Some((std::sync::Arc::new(fixture.remote()), device.display().to_string()));
        assert!(carry_out(&mut added.core, &added.folder, &added.name, &mirror));
        assert_eq!(principles(&device)?, [RULE, LATER]);
        assert_eq!(principles(&added.folder)?, [RULE, LATER]);
        assert_eq!(added.count(GONE), 0);
        Ok(())
    }

    #[test]
    fn texts_the_owner_calls_rules_pass_from_then_on() -> Outcome {
        let mut added = Added::new("keep")?;
        added.write(&[HEADING])?;
        added.raised_twice()?;
        assert_eq!(added.items().remove(0).1, [KEEP]);
        added.choose(KEEP)?;
        added.passes()?;
        assert!(added.kept_core().contains(HEADING));
        let kept = overview_of(added.core.events_after(0), &added.name, &added.folder);
        assert!(!kept(HEADING) && kept("## Another heading"));
        Ok(())
    }

    #[test]
    fn a_long_core_offers_to_leave_the_last_entries_out_or_to_raise_the_limit() -> Outcome {
        let texts = ["one rule", "two rule", "three rule"];
        for leaving in [true, false] {
            let mut added = Added::new(&format!("long-{leaving}"))?;
            let (fits, needed) = (added.lines(&texts[..2])?, added.lines(&texts)?);
            added.limit(fits)?;
            added.write(&texts)?;
            added.raised_twice()?;
            let raise = format!("{RAISE}{needed} lines");
            assert_eq!(added.items().remove(0).1, [LEAVE_OUT.to_owned(), raise.clone()]);
            added.choose(if leaving { LEAVE_OUT } else { &raise })?;
            added.passes()?;
            let settings = settings_from_events(added.core.events_after(0), &added.name)?;
            let limit = if leaving { fits } else { needed };
            assert_eq!(settings.get("rules_core_limit"), Some(limit));
            let left = if leaving { &texts[..2] } else { &texts[..] };
            assert_eq!(principles(&added.folder)?, left);
        }
        Ok(())
    }

    #[test]
    fn a_core_that_no_leaving_out_fits_only_offers_the_limit() -> Outcome {
        let mut added = Added::new("too-small")?;
        added.limit(1)?;
        added.write(&["one rule", "two rule"])?;
        added.raised_twice()?;
        let (_, options) = added.items().remove(0);
        assert!(
            matches!(options.as_slice(), [only] if only.starts_with(RAISE)),
            "{options:?}"
        );
        Ok(())
    }

    #[test]
    fn an_item_is_withdrawn_when_the_session_fixes_the_file() -> Outcome {
        let mut added = Added::new("fixed")?;
        added.write(&[HEADING, RULE])?;
        added.raised_twice()?;
        added.write(&[RULE])?;
        added.keeper.turn_ended("creation-1");
        added.passes()?;
        assert!(added.items().is_empty());
        assert_eq!(added.count("inbox_item_withdrawn"), 1);
        Ok(())
    }

    #[test]
    fn old_rules_fill_only_the_room_left_in_the_core_and_no_overview() -> Outcome {
        let mut added = Added::new("room")?;
        added.write(&[RULE])?;
        added.record(Step::Principles)?;
        let held = u64::try_from(added.kept_core().lines().count())?;
        added.limit(held + 1)?;
        for step in [Step::Requirements, Step::ViewConfirmation] {
            added.core.record(step_event(&added.name, step, who()))?;
        }
        let rules: String = [HEADING, "first judgment", "second judgment"]
            .iter()
            .enumerate()
            .map(|(n, text)| {
                format!(
                    "[[rule]]\nid = \"r{n}\"\ntext = \"{text}\"\nno_exceptions = false\n\
                     checkable_after_fact = false\njudgment = true\noutdated = false\nowner_view = false\n"
                )
            })
            .collect();
        std::fs::write(added.folder.join(".kapel/old-rules.toml"), rules)?;
        let told = tell_sorting(&mut added.core, &added.folder);
        assert_eq!(told, "rules sorted: 3");
        let events = added.core.events_after(0).iter().map(Recorded::event);
        let sorted = events.filter(|e| e.kind == "rule_sorted");
        let places: Vec<&str> = sorted.filter_map(|e| e.data.as_ref()?["place"].as_str()).collect();
        assert_eq!(places, ["Skill", "Core", "Skill"]);
        Ok(())
    }

    #[test]
    fn a_new_project_keeps_an_overview_and_raises_nothing() -> Outcome {
        let mut dir = crate::wire_steps::tests::Dir::new("corehold-new")?;
        let text = format!("principles = [\"{HEADING}\"]");
        std::fs::write(dir.0.join(FILE), text)?;
        crate::wire_steps::tests::walk(&mut dir, Step::Requirements)?;
        let journal = TestDir::new("kapel-corehold-journal", "new")?;
        let mut core = Core::open(&journal.join("j.jsonl"))?;
        for recorded in dir.events()? {
            core.record(recorded.event().clone())?;
        }
        handed_in(&mut core, &dir.0, "demo");
        let mut kinds = core.events_after(0).iter().map(|r| r.event().kind.clone());
        assert!(!kinds.any(|kind| kind == REFUSED));
        assert!(!step_note("demo", core.events_after(0)).contains("never an overview"));
        Ok(())
    }
}
