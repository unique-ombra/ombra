//! Custom build: what the backtest draws: the balance bar under the charts, the dashboard that
//! rises from under them, the sheet that picks the account of a replay, a challenge's rules and the
//! screens of its milestones, the checklist sheet that opens when a trade closes and the dialog that keeps or
//! discards a finished backtest.

pub mod balance;
pub mod checklist;
pub mod controls;
pub mod close;
pub mod dashboard;
pub mod mark;
pub mod milestone;
pub mod prop;
pub mod review;
pub mod revise;
pub mod start;
pub mod widgets;

#[cfg(test)]
mod gallery_tests;
