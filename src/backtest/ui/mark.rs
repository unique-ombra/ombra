//! Custom build: what a backtest trade says on its position drawing while the replay plays it, as
//! FX Replay does: the result in R and in money now, and how it is managed. After a partial that is the
//! part still open, with what the partial brought in under it. Closed, it says nothing.

use super::widgets::{money_text, r_text};
use crate::backtest::trade::Status;
use crate::backtest::{Tracked, stats};
use crate::model::forecast::position::{Standing, TradeMark};

/// The mark of `trade` on an account of `balance` risking `risk_percent` a trade; `None` for one
/// that cannot be played, which the panel explains.
pub fn mark(trade: &Tracked, balance: f64, risk_percent: f64) -> Option<TradeMark> {
    let evaluation = &trade.evaluation;
    let (text, standing) = match evaluation.status {
        Status::Invalid => return None,
        Status::Waiting => ("In attesa".to_owned(), Standing::Waiting),
        Status::Closed { .. } => (String::new(), Standing::Closed),
        Status::Open => {
            let taken_r = evaluation.taken_r(trade.side);
            let r = evaluation.r(trade.side)? - taken_r;
            // On what it risked when it filled.
            let one_r = trade.one_r.unwrap_or(stats::money(1.0, balance, risk_percent));
            let money = |r: f64| money_text(r * one_r, true);
            let mut notes = Vec::new();
            if evaluation.at_break_even {
                notes.push("BE".to_owned());
            }
            let taken = 1.0 - evaluation.remaining();
            if taken > 1e-9 {
                notes.push(format!("chiuso {:.0}% {}", taken * 100.0, money(taken_r)));
            }
            let standing = if r > 0.005 {
                Standing::Gain
            } else if r < -0.005 {
                Standing::Loss
            } else {
                Standing::Flat
            };
            let mut text = format!("{}  {}", r_text(r), money(r));
            if !notes.is_empty() {
                text.push('\n');
                text.push_str(&notes.join(" · "));
            }
            (text, standing)
        }
    };
    Some(TradeMark {
        drawing_id: trade.drawing_id,
        text,
        standing,
    })
}
