//! Custom build: what the backtest draws: the balance bar under the charts, the dashboard that
//! rises from under them, the checklist sheet that opens when a trade closes and the dialog that keeps or
//! discards a finished backtest.

pub mod balance;
pub mod checklist;
pub mod controls;
pub mod close;
pub mod dashboard;
pub mod mark;
pub mod review;
pub mod widgets;

#[cfg(test)]
mod gallery_tests;
