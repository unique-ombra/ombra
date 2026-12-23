//! Custom build: the sheet that connects MetaTrader 5: the account's three values, then the steps
//! with a tick each as `service::metatrader_setup` walks them. A pure view: it draws the state it is
//! given and returns what was asked.

#[cfg(test)]
mod tests;

use crate::i18n::tr;
use crate::service::metatrader_setup::{Account, Reason, State, USUAL_SERVER, Wrong};
use crate::ui::icons::{self, Icon};
use crate::ui::kit::loading::LoadingIndicator;
use crate::ui::kit::{self, REGULAR, SEMIBOLD, focus, sheet, size};
use crate::ui::settings::window::status_message;
use crate::ui::theme;
use eframe::egui::{self, Id, Rect, Sense, Ui, Vec2, pos2, vec2};
use std::time::Duration;

const WIDTH: f32 = 480.0;
/// The clear space around the sheet, and the height of its buttons' row.
const MARGIN: f32 = 40.0;
const FOOTER: f32 = 66.0;
/// A step's mark, and the room beside it.
const MARK: f32 = 18.0;
const MARK_GAP: f32 = 12.0;
const STEP_GAP: f32 = 16.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    /// Connect the account of the form.
    Connect,
    /// Give up what is running, and go back to the form.
    Cancel,
    Close,
}

/// What is typed. It is gone with the sheet.
#[derive(Clone, Debug)]
pub struct Form {
    pub account: Account,
    wrong: Option<Wrong>,
}

impl Default for Form {
    fn default() -> Self {
        Self {
            account: Account {
                server: USUAL_SERVER.to_owned(),
                ..Account::default()
            },
            wrong: None,
        }
    }
}

pub fn show(ctx: &egui::Context, form: &mut Form, state: State) -> Option<Action> {
    let id = Id::unique("connect-prices");
    let screen = ctx.content_rect();
    let width = WIDTH.min(screen.width() - MARGIN);
    let room = (screen.height() - MARGIN - FOOTER).max(120.0);
    let is_form = matches!(state, State::Idle | State::Failed(_));
    if is_form {
        take_paste(ctx, form);
    }
    let answered = state == State::Done && focus::default_enter(ctx, id, true);
    let ring = focus::start_on(ctx, id, is_form.then(|| kit::field_id("connect-number")));
    let mut action = answered.then_some(Action::Close);
    let ((), escaped) = sheet::show_escapable(ctx, id, width, |ui| {
        focus::note_modal(ui, id);
        kit::scroll::keep_bars_visible(ui);
        egui::ScrollArea::vertical()
            .id_salt(("connect-body", is_form))
            .max_height(room)
            .show(ui, |ui| {
                ui.set_width(width);
                sheet::inset(ui, |ui| {
                    ui.add_space(20.0);
                    if is_form {
                        action = action.or(form_body(ui, form, state));
                    } else {
                        progress_body(ui, state);
                    }
                    ui.add_space(20.0);
                });
            });
        action = action.or(footer(ui, id, form, state, ring));
    });
    // What is running is given up with its button, not by a stray key.
    if escaped && !state.is_busy() {
        action = action.or(Some(Action::Close));
    }
    if action == Some(Action::Connect) {
        form.wrong = form.account.wrong();
        return action.filter(|_| form.wrong.is_none());
    }
    action
}

/// A message with all the values, pasted in any field or in none, fills them all.
fn take_paste(ctx: &egui::Context, form: &mut Form) {
    ctx.input_mut(|input| {
        input.events.retain(|event| match event {
            egui::Event::Paste(text) => !form.account.take_pasted(text),
            _ => true,
        });
    });
}

fn title(ui: &mut Ui, title: &str, detail: &str) {
    let width = ui.available_width();
    let title = kit::paragraph(
        ui,
        title,
        size::TITLE2 + 1.0,
        SEMIBOLD,
        theme::text_primary(),
        width,
    );
    ui.label(title);
    ui.add_space(6.0);
    note(ui, detail);
}

fn note(ui: &mut Ui, text: &str) {
    ui.add(
        egui::Label::new(kit::text(
            text,
            size::SUBHEADLINE + 1.0,
            REGULAR,
            theme::text_secondary(),
        ))
        .wrap(),
    );
}

fn form_body(ui: &mut Ui, form: &mut Form, state: State) -> Option<Action> {
    title(
        ui,
        tr!("Connect your prices"),
        tr!(
            "Prices come from MetaTrader 5. Type the three values of your demo account and Ombra does the rest."
        ),
    );
    ui.add_space(12.0);
    if let State::Failed(reason) = state {
        status_message(ui, failure(reason), true);
        ui.add_space(12.0);
    }
    ui.spacing_mut().item_spacing.y = 6.0;
    let account = &mut form.account;
    let mut is_sent = false;
    for (wrong, salt, label, hint, prompt, value) in [
        (
            Wrong::Number,
            "connect-number",
            tr!("Account number"),
            Some(tr!("You can also paste the whole message with the three values here.")),
            "12345678",
            &mut account.number,
        ),
        (
            Wrong::Password,
            "connect-password",
            tr!("Password"),
            Some(tr!(
                "It goes only to MetaTrader 5, on this computer. Ombra does not keep it."
            )),
            "",
            &mut account.password.0,
        ),
        (
            Wrong::Server,
            "connect-server",
            tr!("Server"),
            None,
            USUAL_SERVER,
            &mut account.server,
        ),
    ] {
        let is_secret = wrong == Wrong::Password;
        let field = kit::field(ui, salt, label, hint, prompt, value, is_secret);
        if field.changed() && form.wrong == Some(wrong) {
            form.wrong = None;
        }
        is_sent |= field.lost_focus() && ui.input(|input| input.key_pressed(egui::Key::Enter));
        if form.wrong == Some(wrong) {
            status_message(ui, refusal(wrong), true);
        }
        ui.add_space(12.0);
    }
    (is_sent && account.is_filled()).then_some(Action::Connect)
}

fn refusal(wrong: Wrong) -> &'static str {
    match wrong {
        Wrong::Number => tr!("The account number has only digits."),
        Wrong::Password => tr!("Type the password on one line."),
        Wrong::Server => tr!("Type the server as your broker writes it."),
    }
}

/// What went wrong, and what to do about it.
fn failure(reason: Reason) -> &'static str {
    match reason {
        Reason::Download => {
            tr!("MetaTrader 5 could not be downloaded. Check the internet connection and try again.")
        }
        Reason::NotGenuine => {
            tr!("The downloaded file is not signed by the makers of MetaTrader 5, so it was not opened. Try again later.")
        }
        Reason::PermissionRefused => {
            tr!("Windows did not get the permission to install MetaTrader 5. Try again and press Yes when it asks.")
        }
        Reason::NotInstalled => {
            tr!("MetaTrader 5 did not start. Try again, or install it from your broker's website.")
        }
        Reason::StillOpen => tr!("MetaTrader 5 is still open. Close it and try again."),
        Reason::NotWritten => {
            tr!("Ombra could not write in the folder of MetaTrader 5. Restart the computer and try again.")
        }
        Reason::WrongAccount => {
            tr!("The number or the password is not right. Check them and try again.")
        }
        Reason::NoConnection => {
            tr!("MetaTrader 5 could not reach the server. Check the internet connection and try again.")
        }
        Reason::NoAnswer => {
            tr!("The server did not answer. Check that its name is right and try again.")
        }
        Reason::NoPrices => {
            tr!("The login worked, but no prices came. Check that MetaTrader 5 is open, then try again.")
        }
        Reason::NoSymbols => {
            tr!("The login worked. Close this window and look for a symbol in the search to get its prices.")
        }
    }
}

/// The steps as shown, and what is said under the one at work.
fn progress(state: State) -> (usize, Option<String>) {
    match state {
        State::Downloading(percent) => (
            0,
            Some(tr!("Downloading: {percent}%", percent = percent)),
        ),
        State::Installing => (
            0,
            Some(tr!("When Windows asks for permission, press Yes. It takes a few minutes.").into()),
        ),
        State::WaitingForTerminal => (1, None),
        State::WaitingForClose => (
            1,
            Some(tr!("Close MetaTrader 5: Ombra opens it again by itself.").into()),
        ),
        State::LoggingIn => (2, Some(tr!("It can take a minute.").into())),
        State::WaitingForPrices => (3, Some(tr!("The first ones can take a few minutes.").into())),
        State::Done => (4, None),
        State::Idle | State::Failed(_) => (0, None),
    }
}

fn progress_body(ui: &mut Ui, state: State) {
    let (current, detail) = progress(state);
    if state == State::Done {
        title(
            ui,
            tr!("Your prices are connected"),
            tr!("Look for a symbol and open it. The older candles arrive in a few minutes."),
        );
    } else {
        title(
            ui,
            tr!("Connecting your prices"),
            tr!("Leave Ombra open: it goes on by itself."),
        );
        ui.ctx().request_repaint_after(Duration::from_millis(250));
    }
    ui.add_space(18.0);
    let steps = [
        tr!("Install MetaTrader 5"),
        tr!("Open MetaTrader 5"),
        tr!("Log in to your account"),
        tr!("Receive the prices"),
    ];
    for (index, step) in steps.into_iter().enumerate() {
        if index > 0 {
            ui.add_space(STEP_GAP);
        }
        let detail = detail.as_deref().filter(|_| index == current);
        paint_step(ui, step, detail, index.cmp(&current));
    }
}

fn paint_step(ui: &mut Ui, step: &str, detail: Option<&str>, place: std::cmp::Ordering) {
    let is_ahead = place.is_gt();
    let color = if is_ahead {
        theme::text_secondary()
    } else {
        theme::text_primary()
    };
    let width = (ui.available_width() - MARK - MARK_GAP).max(60.0);
    let words = kit::paragraph(ui, step, size::BODY, REGULAR, color, width);
    let detail = detail.map(|detail| {
        kit::paragraph(
            ui,
            detail,
            size::CAPTION + 1.0,
            REGULAR,
            theme::text_secondary(),
            width,
        )
    });
    let below = detail.as_ref().map_or(0.0, |detail| 3.0 + detail.size().y);
    let height = (words.size().y + below).max(MARK);
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let mark = Rect::from_min_size(row.min, Vec2::splat(MARK));
    match place {
        std::cmp::Ordering::Less => {
            icons::paint(ui.painter(), mark, Icon::CheckCircleFill, kit::GREEN);
        }
        std::cmp::Ordering::Equal => LoadingIndicator::new().paint_at(ui, mark),
        std::cmp::Ordering::Greater => {
            icons::paint(ui.painter(), mark, Icon::Circle, theme::text_tertiary());
        }
    }
    let left = row.left() + MARK + MARK_GAP;
    let under = row.top() + words.size().y + 3.0;
    ui.painter().galley(pos2(left, row.top()), words, color);
    if let Some(detail) = detail {
        ui.painter()
            .galley(pos2(left, under), detail, theme::text_secondary());
    }
}

fn footer(ui: &mut Ui, id: Id, form: &Form, state: State, ring: bool) -> Option<Action> {
    let mut pressed = None;
    let mut button = |ui: &mut Ui, label: &str, action, is_main: bool, is_enabled: bool| {
        let id = id.with(("button", is_main));
        if kit::sheet_button_focusable(ui, id, ring, label, is_main, is_enabled).clicked() {
            pressed = Some(action);
        }
    };
    let (leading, trailing) = match state {
        State::Done => (None, Some((tr!("Done"), Action::Close, true))),
        State::Idle | State::Failed(_) => {
            let label = if state == State::Idle {
                tr!("Connect")
            } else {
                tr!("Try Again")
            };
            (
                Some((tr!("Later"), Action::Close)),
                Some((label, Action::Connect, form.account.is_filled())),
            )
        }
        _ => (Some((tr!("Cancel"), Action::Cancel)), None),
    };
    ui.separator();
    sheet::inset(ui, |ui| {
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            if let Some((label, action)) = leading {
                button(ui, label, action, false, true);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if let Some((label, action, is_enabled)) = trailing {
                    button(ui, label, action, true, is_enabled);
                }
            });
        });
        ui.add_space(14.0);
    });
    pressed
}
