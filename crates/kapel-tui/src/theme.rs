//! Palettes and background colours of the interface, with the styles built from them.

use crate::text;
use ratatui::style::{Color, Modifier, Style};
use std::cell::Cell;

/// Number of themes: dark, light, contrast.
pub const THEME_COUNT: usize = 3;
/// Number of background colours of every theme.
pub const BG_COUNT: usize = 4;
const LIGHT: usize = 1;

const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::Rgb(r, g, b)
}

/// Backgrounds of the dark and the contrast theme.
const BG_DARK: [Color; BG_COUNT] = [rgb(22, 22, 22), rgb(0, 0, 0), rgb(15, 21, 36), rgb(14, 28, 20)];
/// Pale backgrounds: dark text on a dark background would be unreadable.
const BG_LIGHT: [Color; BG_COUNT] = [
    rgb(240, 240, 237),
    rgb(255, 255, 255),
    rgb(232, 238, 246),
    rgb(234, 243, 234),
];

/// Text in two levels, faint lines, the bar of the selected row and one accent colour.
struct Pal {
    bar: Color,
    fg: Color,
    bright: Color,
    dim: Color,
    faint: Color,
    accent: Color,
}

const PALS: [Pal; THEME_COUNT] = [
    // Dark
    Pal {
        bar: rgb(58, 58, 58),
        fg: rgb(200, 200, 200),
        bright: rgb(238, 238, 238),
        dim: rgb(125, 125, 125),
        faint: rgb(80, 80, 80),
        accent: rgb(226, 168, 92),
    },
    // Light
    Pal {
        bar: rgb(206, 206, 203),
        fg: rgb(55, 55, 55),
        bright: rgb(15, 15, 15),
        dim: rgb(125, 125, 125),
        faint: rgb(180, 180, 177),
        accent: rgb(178, 98, 10),
    },
    // Contrast
    Pal {
        bar: rgb(80, 80, 80),
        fg: rgb(235, 235, 235),
        bright: rgb(255, 255, 255),
        dim: rgb(175, 175, 175),
        faint: rgb(135, 135, 135),
        accent: rgb(255, 196, 64),
    },
];

thread_local! {
    /// Current theme and background colour.
    static CURRENT: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

/// Sets the theme and the background colour of the current thread.
pub fn set(theme: usize, bg: usize) {
    CURRENT.set((theme % THEME_COUNT, bg % BG_COUNT));
}

/// Name of a theme.
pub fn name(theme: usize) -> String {
    text::t(&format!("settings.theme_{}", theme % THEME_COUNT))
}

/// Name of a background colour under a theme; the light names follow the dark ones.
pub fn bg_name(theme: usize, bg: usize) -> String {
    let first = if theme % THEME_COUNT == LIGHT { BG_COUNT } else { 0 };
    text::t(&format!("settings.bg_{}", first + bg % BG_COUNT))
}

fn p() -> &'static Pal {
    &PALS[CURRENT.get().0]
}

/// Background of the work area and the windows.
pub fn bg_color() -> Color {
    let (theme, bg) = CURRENT.get();
    if theme == LIGHT { BG_LIGHT[bg] } else { BG_DARK[bg] }
}

/// Background of the command list: a little lighter on dark, darker on light.
pub fn pop_color() -> Color {
    let step = if CURRENT.get().0 == LIGHT { -12 } else { 9 };
    let shade = |v: u8| v.saturating_add_signed(step);
    match bg_color() {
        Color::Rgb(r, g, b) => Color::Rgb(shade(r), shade(g), shade(b)),
        other => other,
    }
}

/// Background of the selected row.
pub fn bar_color() -> Color {
    p().bar
}

pub fn base() -> Style {
    text().bg(bg_color())
}

pub fn text() -> Style {
    Style::new().fg(p().fg)
}

pub fn bright() -> Style {
    Style::new().fg(p().bright)
}

pub fn bold() -> Style {
    bright().add_modifier(Modifier::BOLD)
}

pub fn dim() -> Style {
    Style::new().fg(p().dim)
}

pub fn dim_bold() -> Style {
    dim().add_modifier(Modifier::BOLD)
}

pub fn faint() -> Style {
    Style::new().fg(p().faint)
}

pub fn accent() -> Style {
    Style::new().fg(p().accent).add_modifier(Modifier::BOLD)
}

pub fn bar() -> Style {
    Style::new().bg(bar_color())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn each_theme_has_a_distinct_background() {
        // Dark and contrast share the background colours; the selected row tells them apart.
        let seen: HashSet<_> = (0..THEME_COUNT * BG_COUNT)
            .map(|i| {
                set(i / BG_COUNT, i % BG_COUNT);
                (bg_color(), bar_color())
            })
            .collect();
        assert_eq!(seen.len(), THEME_COUNT * BG_COUNT);
    }

    #[test]
    fn light_theme_backgrounds_are_pale() {
        for bg in 0..BG_COUNT {
            set(LIGHT, bg);
            let pale = matches!(bg_color(), Color::Rgb(r, g, b) if r.min(g).min(b) >= 220);
            assert!(pale, "{bg}");
        }
    }

    #[test]
    fn names_differ() {
        for lang in [text::Lang::Ru, text::Lang::En] {
            text::set_lang(lang);
            let themes: HashSet<_> = (0..THEME_COUNT).map(name).collect();
            assert_eq!(themes.len(), THEME_COUNT);
            let backgrounds: HashSet<_> = [0, LIGHT]
                .into_iter()
                .flat_map(|theme| (0..BG_COUNT).map(move |bg| bg_name(theme, bg)))
                .collect();
            assert_eq!(backgrounds.len(), 2 * BG_COUNT);
            let mut all = themes.iter().chain(&backgrounds);
            assert!(all.all(|n| !n.starts_with("settings.")));
        }
    }
}
