use super::*;
use crate::i18n::{Locale, with_locale};
use crate::model::custom::Secret;
use crate::ui::render_tests::{Clicker, Screen, gallery_dir};
use crate::ui::theme::AppTheme;

const REASONS: [Reason; 11] = [
    Reason::Download,
    Reason::NotGenuine,
    Reason::PermissionRefused,
    Reason::NotInstalled,
    Reason::StillOpen,
    Reason::NotWritten,
    Reason::WrongAccount,
    Reason::NoConnection,
    Reason::NoAnswer,
    Reason::NoPrices,
    Reason::NoSymbols,
];

fn states() -> Vec<State> {
    let mut states = vec![
        State::Idle,
        State::Downloading(40),
        State::Installing,
        State::WaitingForTerminal,
        State::WaitingForClose,
        State::LoggingIn,
        State::WaitingForPrices,
        State::Done,
    ];
    states.extend(REASONS.map(State::Failed));
    states
}

fn filled() -> Form {
    let mut form = Form::default();
    form.account.number = "12345678".to_owned();
    form.account.password = Secret("not-a-password".to_owned());
    form
}

fn draw(screen: &mut Screen, form: &mut Form, state: State) -> egui::FullOutput {
    let mut last = None;
    for _ in 0..4 {
        last = Some(screen.run(Vec::new(), |ui| {
            assert_eq!(show(ui.ctx(), form, state), None);
        }));
    }
    last.expect("a frame")
}

#[test]
fn every_state_is_drawn_whole_in_a_longer_language() {
    for size in [vec2(1200.0, 800.0), vec2(620.0, 420.0)] {
        with_locale(Locale::PSEUDO, || {
            for state in states() {
                let mut screen = Screen::new(size);
                let output = draw(&mut screen, &mut filled(), state);
                let words = Screen::words(&output);
                assert_eq!(Screen::truncated_text(&output), Vec::<String>::new());
                assert_eq!(
                    Screen::untranslated(&words, &["12345678", USUAL_SERVER]),
                    Vec::<&str>::new(),
                    "{state:?}"
                );
                assert!(!words.join(" ").contains("not-a-password"), "{state:?}");
                // The buttons stay in the window, however long the rest is.
                let last = words.last().expect("a button");
                let button = Screen::rect_of(&output, last).expect("drawn");
                assert!(button.max.y <= size.y && button.max.x <= size.x, "{state:?}");
            }
        });
    }
}

#[test]
fn a_pasted_message_fills_the_form_and_connect_sends_it() {
    let mut clicker = Clicker::new(vec2(800.0, 700.0));
    let mut form = Form::default();
    let mut actions = Vec::new();
    {
        let mut body = |ui: &mut Ui| actions.extend(show(ui.ctx(), &mut form, State::Idle));
        for _ in 0..4 {
            clicker.frame(Vec::new(), &mut body);
        }
        clicker.click("Connect", &mut body);
        let message = "Conto: 12345678\nPassword: segreta\nServer: Broker-Demo";
        clicker.frame(vec![egui::Event::Paste(message.to_owned())], &mut body);
        clicker.frame(Vec::new(), &mut body);
        clicker.click("Connect", &mut body);
    }
    // The first press came with an empty form.
    assert_eq!(actions, [Action::Connect]);
    assert_eq!(form.account.number, "12345678");
    assert_eq!(form.account.password.0, "segreta");
    assert_eq!(form.account.server, "Broker-Demo");
}

#[test]
fn a_value_that_cannot_be_right_is_said_and_not_sent() {
    let mut clicker = Clicker::new(vec2(800.0, 700.0));
    let mut form = filled();
    form.account.number = "me@example.com".to_owned();
    let mut actions = Vec::new();
    let mut body = |ui: &mut Ui| actions.extend(show(ui.ctx(), &mut form, State::Idle));
    for _ in 0..4 {
        clicker.frame(Vec::new(), &mut body);
    }
    clicker.click("Connect", &mut body);
    let words = clicker.words();
    drop(body);
    assert_eq!(actions, []);
    assert!(
        words.iter().any(|word| word == refusal(Wrong::Number)),
        "{words:?}"
    );
}

#[test]
fn what_runs_is_given_up_with_its_button_only() {
    let escape = || focus::testing::key(egui::Key::Escape, egui::Modifiers::NONE);
    for (state, by_key, by_button) in [
        (State::LoggingIn, None, ("Cancel", Action::Cancel)),
        (State::Done, Some(Action::Close), ("Done", Action::Close)),
    ] {
        let mut clicker = Clicker::new(vec2(800.0, 700.0));
        let mut form = Form::default();
        let mut actions = Vec::new();
        let mut body = |ui: &mut Ui| actions.extend(show(ui.ctx(), &mut form, state));
        for _ in 0..3 {
            clicker.frame(Vec::new(), &mut body);
        }
        clicker.frame(vec![escape()], &mut body);
        clicker.click(by_button.0, &mut body);
        drop(body);
        let expected: Vec<Action> = by_key.into_iter().chain([by_button.1]).collect();
        assert_eq!(actions, expected, "{state:?}");
    }
}

/// `DEGENVIEW_GALLERY_DIR=<dir> cargo test -p degenview --lib gallery_of_connect -- --ignored`.
#[test]
#[ignore = "writes pictures; run by hand"]
fn gallery_of_connect_prices() {
    if gallery_dir().is_none() {
        return;
    }
    let _theme = theme::RestoreDefaultTheme;
    for (name, state) in [
        ("form", State::Idle),
        ("wrong", State::Failed(Reason::WrongAccount)),
        ("installing", State::Installing),
        ("prices", State::WaitingForPrices),
        ("done", State::Done),
    ] {
        for (theme_name, app_theme) in [("dark", AppTheme::Dark), ("light", AppTheme::Light)] {
            let mut screen = Screen::new(vec2(620.0, 560.0));
            egui_extras::install_image_loaders(&screen.ctx);
            theme::apply(&screen.ctx, app_theme);
            let output = draw(&mut screen, &mut filled(), state);
            screen.save(&format!("connect-{name}-{theme_name}"), output);
        }
    }
}
