//! Custom build: the sheet a replay opens with: which account to play it on. Alone, a broker's
//! account with any balance or a prop firm's challenge, new or one to go on with; or a balance
//! shared with a friend, in a room of one's own or in theirs. Enter starts on what is lit; put away,
//! the replay goes on with the account it was offered.

use super::{prop, widgets};
use crate::backtest::journal::RunAccount;
use crate::backtest::prop::{FIRM, SIZES};
use crate::backtest::{BacktestState, Choice};
use crate::service::shared_balance::room::{Code, MOST};
use crate::ui::icons::Icon;
use crate::ui::kit::{self, MEDIUM, REGULAR, SEMIBOLD, sheet, size};
use crate::ui::theme;
use degenview_market_core::market::custom;
use eframe::egui::{self, Align2, Id, Response, Sense, Stroke, StrokeKind, Ui, pos2, vec2};

const WIDTH: f32 = 580.0;
const GAP: f32 = 8.0;
const TILE: f32 = 40.0;
const ROW: f32 = 40.0;
/// Challenges listed to go on with, the newest first.
const LISTED: usize = 3;

const BALANCES: [f64; 7] = [500.0, 1_000.0, 5_000.0, 10_000.0, 25_000.0, 50_000.0, 100_000.0];
pub const RISK: [(&str, f64); 4] = [("0.25%", 0.25), ("0.5%", 0.5), ("1%", 1.0), ("2%", 2.0)];

/// What is lit.
#[derive(Clone, Debug, PartialEq)]
enum Pick {
    Broker(f64),
    /// The amount typed.
    BrokerTyped,
    NewChallenge(f64),
    Challenge(u64),
    /// A room entered before.
    Room(String),
    NewRoom(f64),
    NewRoomTyped,
    /// The friend's code typed.
    Join,
}

/// A challenge to go on with, as it stood when the sheet opened.
#[derive(Clone, Debug)]
struct Going {
    id: u64,
    name: String,
    note: String,
    made: f64,
}

#[derive(Clone, Debug)]
pub struct StartState {
    with_friend: bool,
    pick: Pick,
    typed: String,
    /// The code of the room being made, kept while the sheet is open so the one copied is the one
    /// entered.
    made: Option<Code>,
    code: String,
    going: Vec<Going>,
    room: Option<String>,
    copied: bool,
}

/// The amount in `text`: digits, with the points and spaces people put between them.
fn amount(text: &str) -> Option<f64> {
    let whole = text.split(',').next().unwrap_or_default();
    let digits: String = whole.chars().filter(|c| !matches!(c, '.' | ' ' | '\'' | '€' | '$')).collect();
    digits.parse::<u64>().ok().map(|value| value as f64).filter(|value| (1.0..=MOST).contains(value))
}

fn plain(value: f64) -> String {
    widgets::money_text(value, false).trim_end_matches(" $").to_owned()
}

impl StartState {
    pub fn of(state: &BacktestState) -> Self {
        let journal = &state.journal;
        let mut going: Vec<Going> = Vec::new();
        for challenge in journal.challenges.iter().rev().filter(|challenge| !challenge.closed) {
            let standing = state.standing_of(challenge);
            if standing.failed.is_none() {
                going.push(Going {
                    id: challenge.id,
                    name: format!("{} · {}", challenge.name(), standing.phase.label()),
                    note: widgets::money_text(standing.balance, false),
                    made: standing.profit(),
                });
            }
            if going.len() == LISTED {
                break;
            }
        }
        let mut out = Self {
            with_friend: false,
            pick: Pick::Broker(journal.settings.balance),
            typed: String::new(),
            made: None,
            code: String::new(),
            going,
            room: journal.rooms.last().map(|room| room.code.clone()),
            copied: false,
        };
        match state.run_account() {
            Some(RunAccount::Prop { challenge }) if out.going.iter().any(|going| going.id == *challenge) => {
                out.pick = Pick::Challenge(*challenge);
            }
            Some(RunAccount::Shared { room }) => {
                out.with_friend = true;
                out.pick = Pick::Room(room.clone());
                out.room = Some(room.clone());
            }
            _ => {}
        }
        if let Pick::Broker(start) = out.pick
            && !BALANCES.contains(&start)
        {
            out.typed = plain(start);
            out.pick = Pick::BrokerTyped;
        }
        out
    }

    /// The room being made at the balance lit, its code made once for each balance.
    fn room_to_make(&mut self) -> Option<Code> {
        let start = match self.pick {
            Pick::NewRoom(start) => start,
            Pick::NewRoomTyped => amount(&self.typed)?,
            _ => return None,
        };
        if self.made.as_ref().is_none_or(|code| code.start() != start) {
            self.made = Some(Code::new(start));
            self.copied = false;
        }
        self.made.clone()
    }

    /// What Inizia starts on; `None` while something is missing.
    fn choice(&mut self) -> Option<Choice> {
        match &self.pick {
            Pick::Broker(start) => Some(Choice::Broker(*start)),
            Pick::BrokerTyped => amount(&self.typed).map(Choice::Broker),
            Pick::NewChallenge(size) => Some(Choice::NewChallenge(*size)),
            Pick::Challenge(id) => Some(Choice::Challenge(*id)),
            Pick::Room(code) => Code::parse(code).map(Choice::Room),
            Pick::NewRoom(_) | Pick::NewRoomTyped => self.room_to_make().map(Choice::Room),
            Pick::Join => Code::parse(&self.code).map(Choice::Room),
        }
    }

    /// Shows the page of a balance shared with a friend, for the pictures.
    #[cfg(test)]
    pub fn show_friend(&mut self) {
        self.with_friend = true;
        self.pick = Pick::NewRoom(10_000.0);
    }

    /// Lights a new challenge, for the pictures.
    #[cfg(test)]
    pub fn light_challenge(&mut self) {
        self.pick = Pick::NewChallenge(100_000.0);
    }
}

pub fn show(ctx: &egui::Context, state: &mut BacktestState) {
    // A backtest that just ended is settled first.
    if state.review.is_some() {
        return;
    }
    let Some(mut start) = state.choosing.take() else {
        return;
    };
    let run = state.run_id().and_then(|id| state.journal.run(id));
    let subtitle = run.map_or_else(String::new, |run| {
        format!(
            "{} dal {}",
            custom::shown(&run.symbol),
            crate::backtest::session::local_text(run.start_ms)
        )
    });
    let entered = ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
    let tallest = (ctx.content_rect().height() - 300.0).max(200.0);
    let mut chosen = None;
    let mut cancelled = false;
    let mut put_away = None;
    let mut risk = None;
    let current_risk = state.journal.settings.risk_percent;
    let (_, escaped) = sheet::show_escapable(ctx, Id::unique("backtest_start"), WIDTH, |ui| {
        sheet::inset(ui, |ui| {
            ui.add_space(20.0);
            sheet::header(ui, Icon::Banknote, "Con che conto inizi?", &subtitle, theme::text_secondary());
            ui.add_space(16.0);
            let width = ui.available_width();
            let page = usize::from(start.with_friend);
            if let Some(index) = widgets::segmented(ui, &["Da solo", "Con un amico"], page, width)
                && (index == 1) != start.with_friend
            {
                start.with_friend = index == 1;
                start.pick = match (start.with_friend, &start.room) {
                    (true, Some(room)) => Pick::Room(room.clone()),
                    (true, None) => Pick::NewRoom(10_000.0),
                    (false, _) => Pick::Broker(10_000.0),
                };
            }
        });
        egui::ScrollArea::vertical()
            .id_salt("backtest_start_body")
            .max_height(tallest)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                sheet::inset(ui, |ui| {
                    ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
                    if start.with_friend {
                        friend_page(ui, &mut start);
                    } else {
                        alone_page(ui, &mut start, &mut put_away);
                    }
                });
            });
        // Always in view, however long the page is.
        sheet::inset(ui, |ui| {
            section(ui, "Rischio per trade", "del saldo, al momento dell'entrata");
            let width = ui.available_width();
            let labels = RISK.map(|(label, _)| label);
            let lit = RISK
                .iter()
                .position(|(_, value)| (value - current_risk).abs() < 1e-9)
                .unwrap_or(usize::MAX);
            risk = widgets::segmented(ui, &labels, lit, width).map(|index| RISK[index].1);
            ui.add_space(18.0);
        });
        let choice = start.choice();
        sheet::footer(ui, |ui| {
            let pressed = kit::sheet_button(ui, "Inizia", true, choice.is_some()).clicked();
            if (pressed || entered) && choice.is_some() {
                chosen = choice;
            }
            cancelled = kit::sheet_button(ui, "Annulla", false, true).clicked();
        });
    });
    if let Some(risk) = risk {
        state.journal.settings.risk_percent = risk;
        state.save_settings();
    }
    if let Some(id) = put_away {
        state.put_away(id);
        start.going.retain(|going| going.id != id);
        if start.pick == Pick::Challenge(id) {
            start.pick = Pick::Broker(10_000.0);
        }
    }
    match chosen {
        Some(choice) => state.choose(choice),
        None if escaped || cancelled => {}
        None => state.choosing = Some(start),
    }
}

fn section(ui: &mut Ui, title: &str, note: &str) {
    ui.add_space(18.0);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    let drawn = widgets::paint_text(ui, rect.left_center(), Align2::LEFT_CENTER, title, size::BODY, SEMIBOLD, theme::text_primary());
    widgets::paint_text(ui, pos2(drawn.right() + 8.0, rect.center().y), Align2::LEFT_CENTER, note, size::CALLOUT, REGULAR, theme::text_secondary());
    ui.add_space(8.0);
}

fn alone_page(ui: &mut Ui, start: &mut StartState, put_away: &mut Option<u64>) {
    section(ui, "Conto broker", "nessuna regola, solo il tuo saldo");
    let lit = match start.pick {
        Pick::Broker(value) => Lit::Value(value),
        Pick::BrokerTyped => Lit::Typed,
        _ => Lit::None,
    };
    match balances(ui, lit, &mut start.typed) {
        Some(Lit::Value(value)) => start.pick = Pick::Broker(value),
        Some(Lit::Typed) => start.pick = Pick::BrokerTyped,
        _ => {}
    }

    section(ui, &format!("Prop firm · {FIRM}"), "sfida Standard in 2 fasi");
    for going in &start.going {
        let lit = start.pick == Pick::Challenge(going.id);
        let (row, remove) = going_row(ui, going, lit);
        if remove {
            *put_away = Some(going.id);
        } else if row.clicked() {
            start.pick = Pick::Challenge(going.id);
        }
        ui.add_space(GAP);
    }
    let width = (ui.available_width() - GAP * 3.0) / 4.0;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = GAP;
        for size in SIZES {
            if tile(ui, width, &format!("{} $", plain(size)), start.pick == Pick::NewChallenge(size)).clicked() {
                start.pick = Pick::NewChallenge(size);
            }
        }
    });
    if matches!(start.pick, Pick::NewChallenge(_) | Pick::Challenge(_)) {
        ui.add_space(14.0);
        prop::rules_table(ui, None);
    }
}

fn friend_page(ui: &mut Ui, start: &mut StartState) {
    ui.add_space(14.0);
    widgets::wrapped(
        ui,
        kit::text(
            "Ognuno fa il suo backtest sul suo computer. Solo il saldo è in comune: ogni trade chiuso da uno muove il saldo di tutti e due.",
            size::CALLOUT,
            REGULAR,
            theme::text_secondary(),
        ),
    );
    if let Some(room) = start.room.clone() {
        section(ui, "Continua", "la stanza dell'ultima volta");
        let lit = start.pick == Pick::Room(room.clone());
        let (rect, response) = plate(ui, ui.available_width(), ROW, lit);
        widgets::paint_text(ui, pos2(rect.left() + 14.0, rect.center().y), Align2::LEFT_CENTER, &room, size::BODY, MEDIUM, theme::text_primary());
        if response.clicked() {
            start.pick = Pick::Room(room);
        }
    }

    section(ui, "Crea una stanza", "scegli il saldo e manda il codice");
    let lit = match start.pick {
        Pick::NewRoom(value) => Lit::Value(value),
        Pick::NewRoomTyped => Lit::Typed,
        _ => Lit::None,
    };
    match balances(ui, lit, &mut start.typed) {
        Some(Lit::Value(value)) => start.pick = Pick::NewRoom(value),
        Some(Lit::Typed) => start.pick = Pick::NewRoomTyped,
        _ => {}
    }
    if let Some(code) = start.room_to_make() {
        ui.add_space(GAP);
        let text = code.text();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            ui.label(kit::text(&text, size::TITLE2, SEMIBOLD, theme::text_primary()));
            let label = if start.copied { "Copiato" } else { "Copia codice" };
            if widgets::flat_button(ui, label, None, true, None).clicked() {
                ui.ctx().copy_text(text.clone());
                start.copied = true;
            }
        });
    }

    section(ui, "Entra con un codice", "quello che ti ha mandato il tuo amico");
    let id = ui.scope_id().with("code");
    let focused = ui.memory(|memory| memory.has_focus(id));
    let mut edit = None;
    kit::input_frame(focused).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.set_height(28.0);
        ui.horizontal_centered(|ui| {
            let room = ui.available_width();
            edit = Some(kit::plain_field(ui, id, &mut start.code, "K7P4-9QXM-2LTC-10000", size::BODY, MEDIUM, room));
        });
    });
    if edit.is_some_and(|edit| edit.changed() || edit.gained_focus()) {
        start.pick = Pick::Join;
    }
    if start.pick == Pick::Join && !start.code.trim().is_empty() {
        match Code::parse(&start.code) {
            Some(code) => kit::field_hint(ui, &format!("Saldo iniziale {}", widgets::money_text(code.start(), false))),
            None => kit::field_hint(ui, "Il codice non è completo o ha un errore: copialo e incollalo tutto."),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Lit {
    None,
    Value(f64),
    Typed,
}

/// The balances in two rows of four, the last a field for any other; what was clicked or typed.
fn balances(ui: &mut Ui, lit: Lit, typed: &mut String) -> Option<Lit> {
    let width = (ui.available_width() - GAP * 3.0) / 4.0;
    let mut picked = None;
    for (row, values) in [&BALANCES[..4], &BALANCES[4..]].into_iter().enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            for value in values {
                if tile(ui, width, &format!("{} $", plain(*value)), lit == Lit::Value(*value)).clicked() {
                    picked = Some(Lit::Value(*value));
                }
            }
            if row == 1 {
                let id = ui.scope_id().with("typed");
                let (rect, response) = plate(ui, width, TILE, lit == Lit::Typed);
                let mut inside = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(rect.shrink2(vec2(14.0, 10.0)))
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                let room = inside.available_width();
                let edit = kit::plain_field(&mut inside, id, typed, "Altro saldo", size::BODY, MEDIUM, room);
                if response.clicked() {
                    edit.request_focus();
                }
                if edit.changed() || edit.gained_focus() || response.clicked() {
                    picked = Some(Lit::Typed);
                }
            }
        });
        if row == 0 {
            ui.add_space(GAP);
        }
    }
    if lit == Lit::Typed && !typed.trim().is_empty() && amount(typed).is_none() {
        kit::field_hint(ui, "Scrivi un importo intero, da 1 a 10.000.000.");
    }
    picked
}

/// A choice's surface: a hairline, brighter once lit.
fn plate(ui: &mut Ui, width: f32, height: f32, lit: bool) -> (egui::Rect, Response) {
    let (rect, response) = ui.allocate_exact_size(vec2(width, height), Sense::click());
    let fill = if lit {
        0.14
    } else if response.hovered() {
        0.08
    } else {
        0.03
    };
    ui.painter().rect_filled(rect, widgets::RADIUS, kit::primary(fill));
    let edge = if lit { Stroke::new(1.5, theme::text_primary()) } else { Stroke::new(1.0, theme::card_border(false)) };
    ui.painter().rect_stroke(rect, widgets::RADIUS, edge, StrokeKind::Inside);
    (rect, response.on_hover_cursor(egui::CursorIcon::PointingHand))
}

fn tile(ui: &mut Ui, width: f32, label: &str, lit: bool) -> Response {
    let (rect, response) = plate(ui, width, TILE, lit);
    widgets::paint_text(ui, rect.center(), Align2::CENTER_CENTER, label, size::BODY + 1.0, if lit { SEMIBOLD } else { MEDIUM }, theme::text_primary());
    crate::ui::accessibility::label(response, label)
}

/// A challenge to go on with; whether its X was pressed.
fn going_row(ui: &mut Ui, going: &Going, lit: bool) -> (Response, bool) {
    let (rect, response) = plate(ui, ui.available_width(), ROW, lit);
    let middle = rect.center().y;
    widgets::paint_text(ui, pos2(rect.left() + 14.0, middle), Align2::LEFT_CENTER, &format!("Continua {}", going.name), size::BODY, MEDIUM, theme::text_primary());
    let close = egui::Rect::from_center_size(pos2(rect.right() - 20.0, middle), vec2(24.0, 24.0));
    let removed = ui
        .interact(close, kit::child_button_id(response.id, "away"), Sense::click())
        .on_hover_text("Togli la sfida da questo elenco. I suoi trade restano nelle statistiche.");
    crate::ui::icons::paint(
        ui.painter(),
        egui::Rect::from_center_size(close.center(), vec2(10.0, 10.0)),
        Icon::Xmark,
        if removed.hovered() { theme::text_primary() } else { theme::text_tertiary() },
    );
    let made = widgets::paint_text(ui, pos2(close.left() - 8.0, middle), Align2::RIGHT_CENTER, &widgets::money_text(going.made, true), size::CALLOUT, MEDIUM, widgets::result_color(going.made));
    widgets::paint_text(ui, pos2(made.left() - 12.0, middle), Align2::RIGHT_CENTER, &going.note, size::CALLOUT, REGULAR, theme::text_secondary());
    let clicked = removed.clicked();
    (response, clicked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_amount_is_read_as_people_write_it() {
        assert_eq!(amount("100"), Some(100.0));
        assert_eq!(amount("12.500 €"), Some(12_500.0));
        assert_eq!(amount("1 000,50"), Some(1_000.0));
        assert_eq!((amount("0"), amount(""), amount("abc"), amount("99999999999")), (None, None, None, None));
    }
}
