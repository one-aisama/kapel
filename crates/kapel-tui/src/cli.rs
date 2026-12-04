//! The command line of the interface: its arguments, then a printed shot or the terminal run (R-129).

use std::io::{self, Write};

use kapel_link::{Link, Query};

use crate::data::settings::SettingsSource;
use crate::linkcache::LinkCache;
use crate::live::Live;
use crate::nocore::CoreAccess;
use crate::run::run;
use crate::sample::Sample;
use crate::shot::render_text;
use crate::shotlist::{IDS, app_for};
use crate::source::{Offline, Source};
use crate::text::{Lang, fill, set_lang, t};

/// The size of a shot when none is given.
const SHOT_SIZE: (u16, u16) = (160, 48);
/// The largest width or height of a shot.
const MAX_SIDE: u16 = 1000;

/// What the arguments ask for.
#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    /// `lang` is the one of `--lang`, if it was given.
    Run {
        sample: bool,
        lang: Option<Lang>,
    },
    Shot {
        id: String,
        width: u16,
        height: u16,
    },
}

/// The command of these arguments. `--lang` also sets the language at once, so that a shot and the later errors
/// use it; without it the language stays Russian until a run reads the one saved in its source.
pub fn args(list: &[String]) -> Result<Command, String> {
    let (mut sample, mut lang, mut shot) = (false, None, None);
    let mut rest = list.iter().map(String::as_str).peekable();
    while let Some(arg) = rest.next() {
        match arg {
            "--sample" => sample = true,
            "--lang" => {
                let given = match rest.next() {
                    Some("ru") => Lang::Ru,
                    Some("en") => Lang::En,
                    _ => return Err(t("common.cli_bad_lang")),
                };
                set_lang(given);
                lang = Some(given);
            }
            "--shot" => {
                let id = rest.next().filter(|id| !id.starts_with("--"));
                let id = id.ok_or_else(|| t("common.cli_no_shot"))?;
                let size = match rest.next_if(|next| !next.starts_with("--")) {
                    Some(text) => size(text).ok_or_else(|| fill("common.cli_bad_size", &[("size", text)]))?,
                    None => SHOT_SIZE,
                };
                shot = Some((id.to_owned(), size));
            }
            other => return Err(fill("common.cli_unknown", &[("arg", other)])),
        }
    }
    Ok(match shot {
        Some((id, (width, height))) => Command::Shot { id, width, height },
        None => Command::Run { sample, lang },
    })
}

/// `WxH` with both sides from 1 to the largest one.
fn size(text: &str) -> Option<(u16, u16)> {
    let (width, height) = text.split_once('x')?;
    let side = |s: &str| s.parse().ok().filter(|n| (1..=MAX_SIDE).contains(n));
    Some((side(width)?, side(height)?))
}

/// The text of a shot of the template by its id; `list` gives the ids, one per line.
fn shot_text(id: &str, width: u16, height: u16) -> Result<String, String> {
    if id == "list" {
        return Ok(IDS.iter().map(|id| format!("{id}\n")).collect());
    }
    let mut app = app_for(id).ok_or_else(|| fill("common.cli_bad_shot", &[("id", id)]))?;
    Ok(render_text(&mut app, width, height))
}

/// A live source over the link when a core answers on it; the offline source otherwise and without a link.
pub fn source(link: Option<impl Link + 'static>) -> Box<dyn Source> {
    match link.map(|mut link| (link.page(&Query::Health).is_ok(), link)) {
        Some((true, link)) => Box::new(Live::new(Box::new(LinkCache::new(link)))),
        _ => Box::new(Offline),
    }
}

/// The language a run starts in: the one of `--lang`, else the one saved in the source, else Russian.
fn start_lang(given: Option<Lang>, source: &dyn Source) -> Lang {
    given.unwrap_or_else(|| {
        let saved = SettingsSource::settings(source)
            .into_iter()
            .find(|row| row.key == "language");
        match saved {
            Some(row) if row.value == "en" => Lang::En,
            _ => Lang::Ru,
        }
    })
}

/// Runs the interface over the caller's source, or prints a shot, as the arguments ask.
pub fn main(list: &[String], source: Box<dyn Source>) -> Result<(), String> {
    main_with(list, source, None)
}

/// As `main`; with an access, a run over the offline source awaits a core and offers to start it.
pub fn main_with(list: &[String], source: Box<dyn Source>, access: Option<Box<dyn CoreAccess>>) -> Result<(), String> {
    let failed = |e: io::Error| fill("common.cli_terminal", &[("error", &e.to_string())]);
    match args(list)? {
        Command::Shot { id, width, height } => {
            let text = shot_text(&id, width, height)?;
            io::stdout().write_all(text.as_bytes()).map_err(failed)
        }
        Command::Run { sample, lang } => {
            // Sample data only on request, so that none of it is shown as real.
            let (source, waiting, linked): (Box<dyn Source>, _, _) = match access {
                _ if sample => (Box::new(Sample::default()), None, None),
                // A core that answers gives the source; otherwise the caller's source is the offline one.
                Some(mut access) => match access.connect() {
                    Some(live) => (live, None, Some(access)),
                    None => (source, Some(access), None),
                },
                None => (source, None, None),
            };
            set_lang(start_lang(lang, source.as_ref()));
            run(source, waiting, linked).map_err(failed)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn arguments_are_parsed() {
        let run = |sample, lang| Ok(Command::Run { sample, lang });
        assert_eq!(args(&[]), run(false, None));
        assert_eq!(args(&list("--sample --lang en")), run(true, Some(Lang::En)));
        assert_eq!(args(&list("--lang ru")), run(false, Some(Lang::Ru)));
        let shot = |id: &str, width, height| {
            let id = id.to_owned();
            Ok(Command::Shot { id, width, height })
        };
        assert_eq!(args(&list("--shot main")), shot("main", 160, 48));
        assert_eq!(args(&list("--shot list 80x24 --lang en")), shot("list", 80, 24));
        for bad in [
            "--other",
            "--lang",
            "--lang de",
            "--shot",
            "--shot --sample",
            "--shot main 80",
            "--shot main 0x24",
            "--shot main 80x9999",
        ] {
            assert!(args(&list(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_run_starts_in_the_saved_language() {
        let mut sample = Sample::default();
        assert_eq!(start_lang(None, &sample), Lang::Ru);
        assert_eq!(sample.set_setting("language", "en"), Ok(()));
        assert_eq!(start_lang(None, &sample), Lang::En);
        assert_eq!(start_lang(Some(Lang::Ru), &sample), Lang::Ru);
    }

    #[test]
    fn a_source_without_the_setting_starts_in_russian() {
        assert_eq!(start_lang(None, &Offline), Lang::Ru);
        assert_eq!(start_lang(Some(Lang::En), &Offline), Lang::En);
    }

    #[test]
    fn a_bad_shot_id_is_an_error() {
        let result = main(&list("--shot nowhere --lang en"), Box::new(Offline));
        set_lang(Lang::En);
        let error = fill("common.cli_bad_shot", &[("id", "nowhere")]);
        assert!(error.contains("nowhere"));
        assert_eq!(result, Err(error));
    }

    #[test]
    fn the_shot_list_is_the_one_of_the_template() {
        let listed = shot_text("list", 80, 24).map(|text| text.lines().map(str::to_owned).collect::<Vec<_>>());
        assert_eq!(listed, Ok(IDS.iter().map(|&id| id.to_owned()).collect()));
    }

    #[test]
    fn a_shot_shows_the_template_way_to_its_id() {
        // A screen, a card tab and a form: none of the last two is a page of the home menu.
        for id in ["work", "project-jobs", "device-new"] {
            let expected = app_for(id).map(|mut app| render_text(&mut app, 100, 30));
            assert_eq!(shot_text(id, 100, 30).ok(), expected, "{id}");
            assert!(expected.is_some(), "{id}");
        }
    }
}
