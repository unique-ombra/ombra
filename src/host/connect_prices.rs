//! Custom build: when the sheet that connects MetaTrader 5 is shown, and what its buttons do. The
//! sheet is `ui::connect`; the work is `service::metatrader_setup`.

use crate::service::metatrader_setup::{self, State};
use crate::store::SharedStore;
use crate::ui::connect::{self, Action, Form};
use degenview_market_core::lock::lock;
use eframe::egui;
use std::sync::{Arc, Mutex};

/// `setting`: the person closed the sheet that opened by itself. This computer's own.
const PUT_OFF_KEY: &str = "connect.putOff";

pub fn is_put_off(store: &SharedStore) -> bool {
    lock(store).setting(PUT_OFF_KEY).unwrap_or(false)
}

/// Shared by every window; the focused one draws it.
#[derive(Clone)]
pub struct ConnectPrices {
    store: SharedStore,
    open: Arc<Mutex<Option<Form>>>,
}

impl ConnectPrices {
    /// Open from the start where there is something to set up: `metatrader_setup::begin` has seen.
    pub fn new(store: SharedStore) -> Self {
        let open = metatrader_setup::is_holding().then(Form::default);
        Self {
            store,
            open: Arc::new(Mutex::new(open)),
        }
    }

    /// Opens the sheet by hand. The focused window draws it on its next frame.
    pub fn open(&self, ctx: &egui::Context) {
        lock(&self.open).get_or_insert_default();
        metatrader_setup::hold(true);
        ctx.request_repaint();
    }

    /// Draws the sheet, if it is open. Whether it is: no other sheet opens by itself meanwhile.
    pub fn show(&self, ctx: &egui::Context) -> bool {
        let mut open = lock(&self.open);
        let Some(form) = open.as_mut() else {
            return false;
        };
        let state = metatrader_setup::state();
        match connect::show(ctx, form, state) {
            Some(Action::Connect) => metatrader_setup::start(form.account.clone()),
            Some(Action::Cancel) => metatrader_setup::stop(),
            Some(Action::Close) => {
                // The password goes with the form.
                *open = None;
                metatrader_setup::hold(false);
                if state != State::Done {
                    // A write that fails asks again at the next start, which loses nothing.
                    let _ = lock(&self.store).set_setting(PUT_OFF_KEY, &true);
                }
            }
            None => return true,
        }
        ctx.request_repaint();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_the_sheet_puts_it_off_and_lets_the_terminal_go() {
        let store = Arc::new(Mutex::new(crate::store::Store::open_in_memory().unwrap()));
        let connect = ConnectPrices::new(store.clone());
        let ctx = egui::Context::default();
        crate::ui::theme::install_offscreen(&ctx);
        let frame = |events: Vec<egui::Event>| {
            let mut shown = false;
            let input = egui::RawInput {
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| shown = connect.show(ui.ctx()));
            output.textures_delta.clear();
            shown
        };
        assert!(!frame(Vec::new()));
        assert!(!is_put_off(&store));
        connect.open(&ctx);
        assert!(metatrader_setup::is_holding());
        for _ in 0..4 {
            assert!(frame(Vec::new()));
        }
        // The first Esc leaves the field being typed in.
        let escape = || {
            vec![crate::ui::kit::focus::testing::key(
                egui::Key::Escape,
                egui::Modifiers::NONE,
            )]
        };
        frame(escape());
        frame(Vec::new());
        frame(escape());
        assert!(!frame(Vec::new()));
        assert!(is_put_off(&store) && !metatrader_setup::is_holding());
    }
}
