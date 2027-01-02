//! Custom build: the question a person who has never chosen the language of the backtest's coach is
//! asked, once, as the app starts: after an update that brings the choice, or on a new computer. The
//! answer is kept with the backtest's settings; the statistics page changes it later.

use crate::backtest::journal::Journal;
use crate::backtest::language::Language;
use crate::host::setup::calm;
use crate::ui::kit::{self, REGULAR, SEMIBOLD, sheet, size};
use crate::ui::theme;
use eframe::egui::{self, Id, Ui, vec2};
use std::sync::atomic::{AtomicU8, Ordering};

const WIDTH: f32 = 440.0;

/// Nobody has looked whether a language was chosen.
const UNKNOWN: u8 = 0;
const OPEN: u8 = 1;
const ANSWERED: u8 = 2;
static STATE: AtomicU8 = AtomicU8::new(UNKNOWN);

pub fn is_open() -> bool {
    STATE.load(Ordering::Relaxed) == OPEN
}

/// Opens the question if it was never answered, once nothing else is in front of the person.
pub fn ask(ctx: &egui::Context) {
    // A test has no journal of its own to keep the answer in.
    if cfg!(test) || STATE.load(Ordering::Relaxed) != UNKNOWN || !calm(ctx) {
        return;
    }
    let chosen = Journal::load().settings.coach_language.is_some();
    STATE.store(if chosen { ANSWERED } else { OPEN }, Ordering::Relaxed);
    if !chosen {
        ctx.request_repaint();
    }
}

/// The question, until it is answered.
pub fn show(ctx: &egui::Context) {
    let Some(language) = question(ctx) else {
        return;
    };
    // Every tab reads the journal again after a save.
    let mut journal = Journal::load();
    journal.settings.coach_language = Some(language);
    journal.save();
    STATE.store(ANSWERED, Ordering::Relaxed);
    ctx.request_repaint();
}

/// The sheet, in both languages: who reads it has not said which is theirs. Only an answer closes it.
fn question(ctx: &egui::Context) -> Option<Language> {
    let mut picked = None;
    sheet::show(ctx, Id::unique("coach_language"), WIDTH, |ui| {
        ui.add_space(28.0);
        sheet::inset(ui, |ui| {
            let line = |ui: &mut Ui, text: &str, height: f32, weight, color| {
                ui.add(egui::Label::new(kit::text(text, height, weight, color)).wrap());
            };
            line(ui, "In che lingua vuoi il consigliere?", 20.0, SEMIBOLD, theme::text_primary());
            ui.add_space(4.0);
            line(ui, "Which language should the coach speak?", size::BODY + 1.0, REGULAR, theme::text_secondary());
            ui.add_space(22.0);
            let width = ui.available_width();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing = vec2(10.0, 0.0);
                for language in Language::ALL {
                    if kit::large_prominent_button(ui, language.name(), true, (width - 10.0) / 2.0).clicked() {
                        picked = Some(language);
                    }
                }
            });
            ui.add_space(18.0);
            line(
                ui,
                "Vale per i consigli nelle statistiche del backtest, dove puoi cambiarla quando vuoi.",
                size::CALLOUT,
                REGULAR,
                theme::text_secondary(),
            );
            ui.add_space(4.0);
            line(
                ui,
                "It is for the advice in the backtest statistics, where you can change it at any time.",
                size::CALLOUT,
                REGULAR,
                theme::text_secondary(),
            );
        });
        ui.add_space(24.0);
    });
    picked
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::render_tests::{Clicker, Screen};
    use eframe::egui::Vec2;

    #[test]
    fn a_click_on_a_language_answers() {
        for language in Language::ALL {
            let mut clicks = Clicker::new(Vec2::new(900.0, 600.0));
            let mut answer = None;
            macro_rules! draw { () => { &mut |ui: &mut Ui| {
                theme::sync(ui.ctx());
                answer = question(ui.ctx()).or(answer);
            } }; }
            for _ in 0..3 {
                clicks.frame(vec![], draw!());
            }
            clicks.click_text(language.name(), draw!());
            assert_eq!(answer, Some(language));
        }
    }

    #[test]
    #[ignore = "writes pictures"]
    fn gallery_of_the_question() {
        let _restore = theme::RestoreDefaultTheme;
        for (name, preference) in [
            ("coach-language-light", egui::ThemePreference::Light),
            ("coach-language-dark", egui::ThemePreference::Dark),
        ] {
            let mut screen = Screen::new(Vec2::new(900.0, 600.0));
            screen.ctx.set_theme(preference);
            let mut last = None;
            for _ in 0..4 {
                last = Some(screen.run(vec![], |ui| {
                    theme::sync(ui.ctx());
                    ui.painter().rect_filled(ui.max_rect(), 0.0, theme::background());
                    question(ui.ctx());
                }));
            }
            screen.save(name, last.unwrap());
        }
    }
}
