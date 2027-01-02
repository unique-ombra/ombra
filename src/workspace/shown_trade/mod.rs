//! Custom build: "Mostra sul grafico" of the backtest: takes a chart to a trade of the journal,
//! whatever it showed (another pair, another timeframe, candles that begin years later), and keeps
//! the trade drawn on it until it is put away.

use super::ChartWorkspace;
use crate::backtest::journal::{Outcome, TradeRecord};
use crate::backtest::session;
use crate::backtest::trade::ExitKind;
use crate::backtest::ui::revise::{self, Act};
use crate::backtest::ui::widgets;
use crate::model::drawings::template::style_for;
use crate::model::forecast::position::Side;
use crate::model::watchlist::WatchlistInstrument;
use crate::model::{Drawing, Geometry, Tool};
use crate::ui::{Scrolled, TradeView};
use crate::ui::kit::{self, REGULAR, size};
use crate::ui::theme;
use degenview_market_core::lock::lock;
use degenview_market_core::market::custom;
use degenview_market_core::{DataSource, Timeframe};
use eframe::egui;
use std::sync::Arc;

pub(super) struct ShownTrade {
    chart_id: u64,
    trade: TradeRecord,
    view: TradeView,
    /// The timeframe the chart was taken to the trade on; none until it was.
    placed: Option<Timeframe>,
    /// The backtest it was asked in: another one puts it away.
    run: Option<u64>,
    /// The trades it is one of, when they are looked at again one after the other.
    through: Option<Through>,
}

struct Through {
    trades: Arc<[TradeRecord]>,
    at: usize,
    /// The others on the same market.
    beside: Arc<[TradeView]>,
}

impl ShownTrade {
    /// The moment `chart_id` needs its candles back to.
    pub(super) fn reach(&self, chart_id: u64) -> Option<i64> {
        (self.chart_id == chart_id).then_some(self.trade.entry_ms)
    }

    /// Whether `drawing` is the position the trade was played on: the trade is drawn in its place.
    fn is_of(&self, drawing: &Drawing) -> bool {
        let same = |a: f64, b: f64| (a - b).abs() <= 1e-9 * a.abs().max(1.0);
        let Some(Geometry::Position { side, entry, .. }) = drawing.geometry() else {
            return false;
        };
        let beside = self.through.iter().flat_map(|through| through.beside.iter());
        std::iter::once(&self.view)
            .chain(beside)
            .any(|trade| *side == trade.side && same(entry.price, trade.entry))
    }
}

impl ChartWorkspace {
    pub(super) fn show_trade(&mut self, trade: TradeRecord, ctx: &egui::Context) {
        let name = custom::shown(&trade.symbol);
        if self.replay.is_active() {
            let view = self.replay_view();
            if view.symbol.as_deref() != Some(trade.symbol.as_str()) {
                self.say(format!("Exit the replay to see this trade on {name}."), false);
                return;
            }
            if self.replay.end_ms().is_some_and(|end| trade.entry_ms >= end) {
                self.say("The replay stands before this trade: exit the replay to see it.", false);
                return;
            }
        }
        if self.chart_of(&trade.symbol).is_none() {
            let Some(item) = self.instrument_of(&trade.symbol) else {
                self.say(format!("Open a {name} chart to see this trade."), false);
                return;
            };
            self.open_watchlist_instrument(&item, ctx);
        }
        let Some(chart_id) = self.chart_of(&trade.symbol) else {
            self.say(format!("{name} could not be opened."), true);
            return;
        };
        self.focus_chart(chart_id);
        let shared = self.shared_timeframe;
        let held = self.charts.iter().find(|chart| chart.id == chart_id).map(|chart| chart.timeframe_in(shared));
        if let Ok(timeframe) = Timeframe::parse(&trade.timeframe)
            && held != Some(timeframe)
        {
            self.apply_timeframe(timeframe, ctx);
        }
        // The trade is where to go, not the past that was in view.
        if let Some(chart) = self.charts.iter_mut().find(|chart| chart.id == chart_id) {
            chart.held = None;
        }
        let view = self.trade_view(&trade);
        self.shown_trade = Some(ShownTrade {
            chart_id,
            view,
            trade,
            placed: None,
            run: self.backtest.run_id(),
            through: None,
        });
        ctx.request_repaint();
    }

    /// Goes through `trades` on the chart from the one at `at`. Those a running replay has not got past
    /// are left out: they would give the future away.
    pub(super) fn look_again(&mut self, trades: Vec<TradeRecord>, at: usize, ctx: &egui::Context) {
        let wanted = trades.get(at).map(|trade| trade.uid);
        let end = self.replay.is_active().then(|| self.replay.end_ms()).flatten();
        let trades: Arc<[TradeRecord]> =
            trades.into_iter().filter(|trade| end.is_none_or(|end| trade.exit_ms < end)).collect();
        if trades.is_empty() {
            let said = self
                .backtest
                .language()
                .say("Esci dal replay per riguardare questi trade.", "Exit the replay to review these trades.");
            self.say(said, false);
            return;
        }
        let at = trades.iter().position(|trade| Some(trade.uid) == wanted).unwrap_or(0);
        self.step_to(trades, at, ctx);
    }

    /// Shows the trade at `at` of `trades`, with the others around it.
    fn step_to(&mut self, trades: Arc<[TradeRecord]>, at: usize, ctx: &egui::Context) {
        let Some(trade) = trades.get(at).cloned() else {
            return;
        };
        let uid = trade.uid;
        let beside: Vec<TradeView> = trades
            .iter()
            .filter(|other| other.uid != uid && other.symbol == trade.symbol)
            .map(|other| self.trade_view(other))
            .collect();
        self.show_trade(trade, ctx);
        if let Some(shown) = self.shown_trade.as_mut().filter(|shown| shown.trade.uid == uid) {
            shown.through = Some(Through { trades, at, beside: beside.into() });
        }
    }

    /// The chart that shows `symbol`: the focused one before the others.
    fn chart_of(&self, symbol: &str) -> Option<u64> {
        let focused = self.resolved_focused_id();
        self.charts
            .iter()
            .filter(|chart| chart.is_market() && chart.symbol == symbol)
            .min_by_key(|chart| Some(chart.id) != focused)
            .map(|chart| chart.id)
    }

    /// What to open for `symbol`: a trade does not say where its market comes from.
    fn instrument_of(&self, symbol: &str) -> Option<WatchlistInstrument> {
        let listed = lock(&self.watchlist)
            .lists()
            .iter()
            .flat_map(|list| list.instruments())
            .find(|item| item.instrument.symbol == symbol)
            .cloned();
        listed.or_else(|| {
            super::replay::series_start(symbol)?;
            Some(WatchlistInstrument::from_market(DataSource::Custom, symbol, &custom::shown(symbol)))
        })
    }

    fn trade_view(&mut self, trade: &TradeRecord) -> TradeView {
        let tool = match trade.side {
            Side::Long => Tool::LongPosition,
            Side::Short => Tool::ShortPosition,
        };
        let colors = style_for(tool, self.drawing_templates().defaults()).position;
        TradeView {
            side: trade.side,
            entry_ms: trade.entry_ms,
            exit_ms: trade.exit_ms,
            entry: trade.entry,
            stop: trade.stop,
            target: trade.target,
            exit: trade.exit,
            ended: match trade.kind {
                ExitKind::Manual => "",
                kind => kind.label(),
            },
            result: widgets::r_text(trade.r),
            won: match trade.outcome() {
                Outcome::Win => Some(true),
                Outcome::Loss => Some(false),
                Outcome::BreakEven => None,
            },
            partials: trade.partials.iter().map(|part| (part.at_ms, part.price)).collect(),
            profit: colors.profit,
            loss: colors.stop,
        }
    }

    /// Once a frame: takes the chart to the trade as soon as its candles are in, and tells every
    /// chart what to draw.
    pub(super) fn tick_shown_trade(&mut self) {
        let shared = self.shared_timeframe;
        let run = self.backtest.run_id();
        let keep = self.shown_trade.as_ref().is_some_and(|shown| {
            shown.run == run
                && self
                    .charts
                    .iter()
                    .any(|chart| chart.id == shown.chart_id && chart.symbol == shown.trade.symbol)
        });
        if !keep {
            self.shown_trade = None;
        }
        let mut hidden = std::collections::HashSet::new();
        let mut too_old = false;
        for chart in &mut self.charts {
            let shown = self.shown_trade.as_mut().filter(|shown| shown.chart_id == chart.id);
            chart.chart.set_trade_view(shown.as_ref().map(|shown| shown.view.clone()));
            let through = shown.as_ref().and_then(|shown| shown.through.as_ref());
            chart.chart.set_trades_beside(through.map_or_else(|| Arc::new([]) as Arc<[_]>, |through| through.beside.clone()));
            let Some(shown) = shown else {
                continue;
            };
            hidden.extend(chart.drawings.iter().filter(|drawing| shown.is_of(drawing)).map(Drawing::id));
            let timeframe = chart.timeframe_in(shared);
            let entry = shown.trade.entry_ms;
            // Seen once, a change of timeframe keeps what is in view.
            if shown.placed.is_some() && chart.held.is_some() {
                shown.placed = Some(timeframe);
            }
            if shown.placed == Some(timeframe) || chart.awaits_first_answer() || self.replay.is_rebasing() {
                continue;
            }
            let holds = chart.candles.first().is_some_and(|first| first.open_time <= entry);
            let coming = !chart.older.is_exhausted() && chart.replay_wants_older(timeframe, Some(entry));
            if chart.candles.is_empty() || (!holds && coming) {
                continue;
            }
            shown.placed = Some(timeframe);
            let cut = self.replay.cut_for(chart, shared);
            let candles = super::chart::displayed_candles(&chart.candles, cut);
            let span = (entry, shown.trade.exit_ms);
            too_old = chart.chart.show_trade_span(span, candles) != Scrolled::Done;
        }
        self.veil.stand_in(hidden);
        if too_old {
            // Going through several, the next may be within reach.
            if self.shown_trade.as_ref().is_some_and(|shown| shown.through.is_none()) {
                self.shown_trade = None;
            }
            self.say("The candles of this timeframe do not go back to this trade.", false);
        }
    }

    /// What is shown and the way to put it away, over the foot of the charts.
    pub(super) fn show_trade_box(&mut self, ctx: &egui::Context, area: egui::Rect) {
        let Some(shown) = &self.shown_trade else {
            return;
        };
        let trade = &shown.trade;
        let side = match trade.side {
            Side::Long => "Long",
            Side::Short => "Short",
        };
        let said = if shown.placed.is_some() {
            format!("{side} {}, {}", custom::shown(&trade.symbol), session::local_text(trade.entry_ms))
        } else {
            "Loading the trade's candles\u{2026}".to_owned()
        };
        let mut act = None;
        let through = shown.through.as_ref().map(|through| (through.at, through.trades.len()));
        let (trade, loading) = (trade.clone(), shown.placed.is_none());
        let result = shown.view.result.clone();
        let backtest = &mut self.backtest;
        egui::Area::new(egui::Id::unique(("shown-trade", self.id, through.is_some())))
            .order(egui::Order::Middle)
            .pivot(egui::Align2::RIGHT_BOTTOM)
            .fixed_pos(area.right_bottom() - egui::vec2(76.0, 64.0))
            .show(ctx, |ui| {
                let frame = kit::menu_frame().shadow(egui::Shadow::NONE);
                if let Some(place) = through {
                    frame.inner_margin(egui::Margin::symmetric(16, 14)).show(ui, |ui| {
                        act = revise::panel(ui, backtest, &trade, place, loading);
                    });
                    return;
                }
                frame.inner_margin(egui::Margin::symmetric(12, 7)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        ui.label(kit::text(&result, size::BODY, REGULAR, widgets::result_color(trade.r)));
                        ui.label(kit::text(said, size::BODY, REGULAR, theme::text_primary()));
                        if widgets::line_button(ui, None, "Hide", true).clicked() {
                            act = Some(Act::Hide);
                        }
                    });
                });
            });
        match act {
            Some(Act::Hide) => {
                self.shown_trade = None;
                ctx.request_repaint();
            }
            Some(Act::Step(at)) => {
                if let Some(through) = self.shown_trade.as_ref().and_then(|shown| shown.through.as_ref()) {
                    self.step_to(through.trades.clone(), at, ctx);
                }
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests;
