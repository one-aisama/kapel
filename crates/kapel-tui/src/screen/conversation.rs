//! The work area: session line, conversation and the line of background work (R-125, R-129).

use super::Lay;
use crate::app::App;
use crate::data::work::{Message, with_mark};
use crate::draw::hit::Hit;
use crate::draw::widgets::{Spans, hint_lines, put, put_spans, spans_width, trunc, width, wrap};
use crate::text::{fill, t};
use crate::theme;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Style;

/// Draws the work area above the input box.
pub fn draw(buf: &mut Buffer, l: &Lay, app: &mut App) {
    session_line(buf, l, app);
    conversation(buf, l.conv, app);
    let work = app.source.background();
    let counts = [work.jobs, work.queued, work.merges].map(|count| count.to_string());
    let [jobs, queued, merges] = counts.each_ref().map(String::as_str);
    let values = [("jobs", jobs), ("queued", queued), ("merges", merges)];
    let status = fill("work.background", &values);
    let room = l.x1.saturating_sub(l.x0);
    put(buf, l.x0 + 1, l.tip, &status, theme::dim(), room);
}

/// The current session and the switcher with its place among all sessions.
fn session_line(buf: &mut Buffer, l: &Lay, app: &mut App) {
    let all = app.sessions_with(app.session.as_deref());
    let at = all.iter().position(|s| Some(&s.id) == app.session.as_ref());
    let line = match at.map(|i| &all[i]) {
        Some(s) => vec![
            ("◆ ".to_owned(), theme::faint()),
            (s.name.clone(), theme::text()),
            (format!("  ·  {}  ·  {}", s.state.label(), s.connection), theme::dim()),
        ],
        None => vec![(t("shell.no_session"), theme::dim())],
    };
    put_spans(buf, l.x0 + 2, l.sess, &line, l.x1.saturating_sub(l.x0 + 30));
    let label = format!("{}/{}", at.map_or(0, |i| i + 1), all.len());
    let w = width(&label) + 4;
    let x = (l.x1 + 1).saturating_sub(w);
    put(buf, x, l.sess, "‹", theme::bright(), 1);
    put(buf, x + 2, l.sess, &label, theme::dim(), width(&label));
    put(buf, x + w - 1, l.sess, "›", theme::bright(), 1);
    app.hits.push((Rect::new(x, l.sess, 2, 1), Hit::Prev));
    app.hits.push((Rect::new(x + w - 2, l.sess, 2, 1), Hit::Next));
}

/// The end of the conversation, moved up by the scroll, which stops at the first line.
fn conversation(buf: &mut Buffer, area: Rect, app: &mut App) {
    let messages = app.session.as_deref().map(|id| app.source.conversation(id));
    let lines = lines(&messages.unwrap_or_default(), usize::from(area.width));
    let height = usize::from(area.height);
    app.scroll = app.scroll.min(lines.len().saturating_sub(height));
    let end = lines.len() - app.scroll;
    let shown = &lines[end.saturating_sub(height)..end];
    for (y, line) in (area.y..).zip(shown) {
        put_spans(buf, area.x, y, line, area.width);
    }
    if app.scroll > 0 {
        let above = fill("work.above", &[("count", &app.scroll.to_string())]);
        let x = area.right().saturating_sub(width(&above));
        put(buf, x, area.y, &above, theme::dim(), width(&above));
    }
}

/// The lines of the messages for an area of `w` cells, an empty line after each message.
fn lines(messages: &[Message], w: usize) -> Vec<Spans> {
    let text_w = w.saturating_sub(4).max(10);
    let mut out = Vec::new();
    for message in messages {
        match message {
            Message::User(text) => prose(&mut out, "❯ ", text, text_w, theme::dim(), theme::bright()),
            Message::Agent(text) => prose(&mut out, "● ", text, text_w, theme::text(), theme::text()),
            Message::Note(text) => prose(&mut out, "· ", text, text_w, theme::dim(), theme::dim()),
            Message::Question {
                text,
                options,
                described,
                marked,
                answered,
            } => {
                let box_w = w.saturating_sub(2).clamp(30, 84);
                let listed = *described || marked.is_some();
                question(
                    &mut out,
                    text,
                    options,
                    listed.then_some(marked.as_deref()),
                    *answered,
                    box_w,
                );
            }
            Message::Tool { name, arg, result } => {
                out.push(vec![
                    ("◆ ".to_owned(), theme::faint()),
                    (name.clone(), theme::bright()),
                    (format!(" {arg}"), theme::dim()),
                ]);
                if !result.is_empty() {
                    out.push(vec![(format!("  └ {result}"), theme::dim())]);
                }
            }
            Message::Diff { file, lines } => {
                out.push(vec![(format!("  {file}"), theme::dim())]);
                out.extend(lines.iter().map(|line| {
                    let style = match line.chars().next() {
                        Some('+') => theme::bright(),
                        Some('-') => theme::dim(),
                        _ => theme::faint(),
                    };
                    vec![(format!("  {}", trunc(line, text_w - 2)), style)]
                }));
            }
        }
        out.push(Spans::new());
    }
    out
}

/// Wrapped text with a mark before its first line.
fn prose(out: &mut Vec<Spans>, mark: &str, text: &str, w: usize, mark_style: Style, style: Style) {
    for (i, part) in wrap(text, w).into_iter().enumerate() {
        let lead = if i == 0 { mark } else { "  " };
        out.push(vec![(lead.to_owned(), mark_style), (part, style)]);
    }
}

/// Wraps like `wrap`, and also breaks a word longer than the line, so nothing is cut off.
pub(crate) fn folded(text: &str, w: usize) -> Vec<String> {
    let w = w.max(8);
    let mut out = Vec::new();
    for line in wrap(text, w) {
        let mut rest = line.as_str();
        while let Some((cut, _)) = rest.char_indices().nth(w) {
            out.push(rest[..cut].to_owned());
            rest = &rest[cut..];
        }
        out.push(rest.to_owned());
    }
    out
}

/// The options of an open question, one under another, with their marks.
fn listed_options(options: &[String], marked: Option<&[usize]>, w: usize) -> Vec<Spans> {
    let mut out = Vec::new();
    for (i, option) in options.iter().enumerate() {
        let key = format!("{} ", i + 1);
        let indent = key.len();
        for (k, part) in folded(&with_mark(marked, i, option), w - indent)
            .into_iter()
            .enumerate()
        {
            let lead = if k == 0 { key.clone() } else { " ".repeat(indent) };
            out.push(vec![(lead, theme::bold()), (part, theme::dim())]);
        }
    }
    if marked.is_some() {
        let hints = [("1–9", "common.hint_mark"), ("Enter", "common.send_marked")];
        let hints = hints.map(|(key, word)| (key.to_owned(), t(word)));
        out.extend(hint_lines(&hints, u16::try_from(w).unwrap_or(u16::MAX)));
    }
    out
}

/// The box of a question, `w` cells wide: the options while it is open, then the answer. With
/// `listed` the options stand one under another, with the marks it carries.
fn question(
    out: &mut Vec<Spans>,
    text: &str,
    options: &[String],
    listed: Option<Option<&[usize]>>,
    answered: Option<usize>,
    w: usize,
) {
    let inner = w - 4;
    let (title_style, text_style) = match answered {
        None => (theme::accent(), theme::bright()),
        Some(_) => (theme::dim(), theme::dim()),
    };
    let parts = |text: &str, style: Style| -> Vec<Spans> {
        let wrapped = folded(text, inner).into_iter();
        wrapped.map(|part| vec![(part, style)]).collect()
    };
    let mut body = parts(text, text_style);
    match answered {
        None => {
            body.push(Spans::new());
            if let Some(marked) = listed {
                body.extend(listed_options(options, marked, inner));
            } else {
                let keys = options.iter().enumerate();
                let keys = keys.map(|(i, option)| ((i + 1).to_string(), trunc(option, inner - 3)));
                body.extend(hint_lines(
                    &keys.collect::<Vec<_>>(),
                    u16::try_from(inner).unwrap_or(u16::MAX),
                ));
            }
        }
        Some(i) => {
            let number = (i + 1).to_string();
            let option = options.get(i).map_or("", String::as_str);
            let answer = fill("work.answer", &[("number", &number), ("option", option)]);
            body.extend(parts(&answer, theme::text()));
        }
    }
    let title = t("work.question");
    let rest = "─".repeat(w.saturating_sub(usize::from(width(&title)) + 5));
    out.push(vec![
        ("┌─ ".to_owned(), theme::faint()),
        (title, title_style),
        (format!(" {rest}┐"), theme::faint()),
    ]);
    for mut line in body {
        let pad = inner.saturating_sub(usize::from(spans_width(&line)));
        line.insert(0, ("│ ".to_owned(), theme::faint()));
        line.push((format!("{} │", " ".repeat(pad)), theme::faint()));
        out.push(line);
    }
    out.push(vec![(format!("└{}┘", "─".repeat(w - 2)), theme::faint())]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::work::WorkSource;
    use crate::live::Live;
    use crate::sample::Sample;
    use crate::source::{Offline, Source};
    use kapel_link::projects::SessionDetails;
    use kapel_link::{Action, Done, Link, LinkError, Page, ProjectSessions, Query, SessionNode, SessionState};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn frame(app: &mut App, w: u16, h: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(w, h)).expect("terminal");
        terminal.draw(|f| crate::screen::draw(f, app)).expect("frame");
        let cells = terminal.backend().buffer().content();
        cells.iter().map(|c| c.symbol()).collect()
    }

    /// A link with one session of Kapel and one outside session.
    struct Both;

    impl Link for Both {
        fn page(&mut self, query: &Query) -> Result<Page, LinkError> {
            let (active, outside) = match query {
                Query::Sessions => (vec![own()], Vec::new()),
                Query::OutsideSessions => (Vec::new(), vec!["fix in f".to_owned()]),
                _ => {
                    let reason = "down".to_owned();
                    return Err(LinkError::Transport { reason });
                }
            };
            Ok(Page::Sessions(vec![ProjectSessions {
                project: "p".to_owned(),
                active,
                finished: Vec::new(),
                outside,
            }]))
        }

        fn act(&mut self, _action: &Action) -> Result<Done, LinkError> {
            Ok(Done { seq: None })
        }
    }

    fn own() -> SessionNode {
        SessionNode {
            number: "1".to_owned(),
            name: "own".to_owned(),
            state: SessionState::Working,
            context: None,
            age_ms: 0,
            notification: None,
            children: Vec::new(),
            details: SessionDetails {
                device: String::new(),
                folder: String::new(),
                model: String::new(),
                effort: String::new(),
                role: String::new(),
                permissions: String::new(),
                parent: None,
            },
        }
    }

    #[test]
    fn an_open_outside_session_has_its_line_and_takes_part_in_stepping() {
        let mut app = App::new(Box::new(Live::new(Box::new(Both))));
        app.open_session("outside/p/0");
        let text = frame(&mut app, 160, 48);
        assert!(text.contains("fix in f") && text.contains("2/2"));
        assert!(!text.contains(&t("shell.no_session")));
        app.switch_session(-1);
        assert_eq!(app.session.as_deref(), Some("1"));
        assert!(frame(&mut app, 160, 48).contains("1/1"));
        app.open_session("outside/p/0");
        app.switch_session(1);
        assert_eq!(app.session.as_deref(), Some("1"));
    }

    #[test]
    fn a_sample_message_is_shown() {
        let mut app = App::new(Box::new(Sample::default()));
        app.open_session("shop-bot");
        let text = frame(&mut app, 160, 48);
        assert!(text.contains("src/cart/session.rs"));
        assert!(text.contains("Allow: merge the branch fix-cart into main?"));
    }

    /// The lines of the last box of the conversation, as plain text.
    fn last_box(source: &dyn Source) -> Vec<String> {
        let all = lines(&source.conversation("shop-bot"), 100);
        let text = |line: &Spans| line.iter().map(|(part, _)| part.as_str()).collect::<String>();
        let mut shown: Vec<String> = all.iter().map(text).collect();
        assert_eq!(shown.pop().as_deref(), Some(""));
        let top = shown.iter().rposition(|line| line.starts_with('┌')).expect("box");
        shown.split_off(top)
    }

    #[test]
    fn the_sample_conversation_ends_in_the_open_question_box() {
        let mut sample = Sample::default();
        let open = last_box(&sample);
        assert!(open[0].contains(&t("work.question")));
        assert!(open[1].contains("Allow: merge the branch fix-cart into main?"));
        assert!(open[3].contains("1 yes  |  2 yes, always in this project  |  3 no"));
        assert!(open[4].starts_with('└') && open.len() == 5);
        assert!(open.iter().all(|line| width(line) == 84));
        assert_eq!(sample.answer("shop-bot", 2), Ok(()));
        let answered = last_box(&sample);
        let answer = fill("work.answer", &[("number", "3"), ("option", "no")]);
        assert!(answered[2].contains(&answer) && answered.len() == 4);
        assert!(answered.iter().all(|line| !line.contains("1 yes") && width(line) == 84));
    }

    #[test]
    fn a_tool_without_a_result_has_no_result_line() {
        for (result, count) in [("", 2), ("done", 3)] {
            let tool = Message::Tool {
                name: "n".to_owned(),
                arg: "a".to_owned(),
                result: result.to_owned(),
            };
            assert_eq!(lines(&[tool], 80).len(), count);
        }
    }

    #[test]
    fn the_scroll_stops_at_the_first_line() {
        let mut app = App::new(Box::new(Sample::default()));
        app.open_session("shop-bot");
        app.scroll = 1000;
        let text = frame(&mut app, 100, 22);
        let area = crate::screen::layout(Rect::new(0, 0, 100, 22)).conv;
        let all = lines(&app.source.conversation("shop-bot"), usize::from(area.width));
        assert_eq!(app.scroll, all.len() - usize::from(area.height));
        assert!(text.contains("Continue with the plan."));
        assert!(text.contains(&fill("work.above", &[("count", &app.scroll.to_string())])));
    }

    #[test]
    fn the_offline_source_renders_without_a_session() {
        let mut app = App::new(Box::new(Offline));
        app.home = false;
        let mut terminal = Terminal::new(TestBackend::new(160, 48)).expect("terminal");
        terminal.draw(|f| crate::screen::draw(f, &mut app)).expect("frame");
        let l = crate::screen::layout(Rect::new(0, 0, 160, 48));
        let buf = terminal.backend().buffer();
        let row = |y| -> String { (0..160).map(|x| buf[(x, y)].symbol()).collect() };
        let session = row(l.sess);
        assert!(session.contains(&t("shell.no_session")) && session.contains("‹ 0/0 ›"));
        let zero = [("jobs", "0"), ("queued", "0"), ("merges", "0")];
        assert!(row(l.tip).contains(&fill("work.background", &zero)));
        assert!(app.hits.iter().any(|(_, hit)| *hit == Hit::Prev));
        assert!(app.hits.iter().any(|(_, hit)| *hit == Hit::Next));
    }
}
