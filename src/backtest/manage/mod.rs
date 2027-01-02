//! Custom build: how the person manages a trade once it is on, and what to do instead. Every closed
//! trade is played again on the candles kept on this computer ([`Walk`]), with another break-even or
//! none, other partials and other exits, everything else left as the person did it; what earns most
//! over all the trades becomes the instruction ([`advise`]). How far it can be trusted is said with
//! it: a handful of trades never makes a rule.
//!
//! [`Coach`] reads the candles aside, so the page never waits for them. The rest is pure: no egui.

use super::insights;
use super::journal::TradeRecord;
use super::language::{Language, say};
use super::stats;
use super::trade::ExitKind;
use degenview_data_core::{ObservationStore, Range, SymbolCode, Values};
use degenview_market::ports::series::SeriesLibrary;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

const DAY_MS: i64 = 86_400_000;
/// A trade still going after this long is left out.
const LONGEST_MS: i64 = 90 * DAY_MS;
/// The candles are read this much at a time.
const CHUNK_MS: i64 = 5 * DAY_MS;

/// One candle seen from a trade, in R: positive is with it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    pub at_ms: i64,
    pub open: f64,
    pub best: f64,
    pub worst: f64,
}

/// What the market did from a trade's entry until its first stop or its target was reached,
/// whatever the person did meanwhile.
#[derive(Clone, Debug, PartialEq)]
pub struct Walk {
    steps: Vec<Step>,
    target: f64,
}

impl Walk {
    /// The walk of `trade` over `candles`, which give the next span of them on each call.
    fn read(trade: &TradeRecord, mut candles: impl FnMut(i64, i64) -> Vec<(i64, [f64; 4])>) -> Option<Self> {
        let risk = (trade.entry - trade.stop).abs();
        let sign = trade.side.sign();
        let target = (trade.target - trade.entry) * sign / risk;
        if !(risk > 0.0 && target.is_finite() && target > 0.0) {
            return None;
        }
        let of = |price: f64| (price - trade.entry) * sign / risk;
        let mut steps: Vec<Step> = Vec::new();
        let mut from = trade.entry_ms;
        while from < trade.entry_ms + LONGEST_MS {
            for (at_ms, [open, high, low, close]) in candles(from, from + CHUNK_MS) {
                let first = steps.is_empty();
                if first && !(low <= trade.entry && trade.entry <= high) {
                    if at_ms > trade.exit_ms {
                        return None;
                    }
                    continue;
                }
                let (a, b) = (of(high), of(low));
                let (mut best, worst) = (a.max(b), a.min(b));
                // On the candle that filled it the best counts only when it surely came after.
                if first && of(open) > 0.0 && of(close) < target {
                    best = of(close).max(0.0);
                }
                steps.push(Step { at_ms, open: of(open), best, worst });
                if worst <= -1.0 || best >= target {
                    return Some(Self { steps, target });
                }
            }
            from += CHUNK_MS;
        }
        None
    }

    /// When it was decided.
    fn end_ms(&self) -> i64 {
        self.steps.last().map_or(i64::MAX, |step| step.at_ms)
    }

    /// The result in R under `plan`, and whether it left at break-even.
    fn play(&self, plan: &Plan) -> (f64, bool) {
        let mut stop = -1.0;
        let (mut taken, mut left) = (0.0, 1.0);
        let mut parts = plan.parts.iter().peekable();
        for (index, step) in self.steps.iter().enumerate() {
            while let Some((_, share, r)) = parts.next_if(|(at, _, _)| *at < step.at_ms) {
                let share = f64::min(*share, left);
                taken += share * r;
                left -= share;
            }
            if let Some((at, r)) = plan.closed
                && at <= step.at_ms
                && index > 0
            {
                return (taken + left * r, false);
            }
            if plan.even_from.is_some_and(|at| at <= step.at_ms) {
                stop = 0.0;
            }
            if step.worst <= stop {
                let exit = if index == 0 { stop } else { f64::min(stop, step.open) };
                return (taken + left * exit, stop == 0.0);
            }
            if step.best >= self.target {
                return (taken + left * self.target, false);
            }
            if plan.even_at.is_some_and(|at| step.best >= at) {
                stop = 0.0;
            }
        }
        (taken + left * plan.closed.map_or(-1.0, |(_, r)| r), false)
    }
}

/// A way to manage a trade.
#[derive(Clone, Debug, Default)]
struct Plan {
    /// The stop goes to the entry once the trade is this far in profit, in R.
    even_at: Option<f64>,
    /// The stop is at the entry from this moment on.
    even_from: Option<i64>,
    /// Closed by hand: when and at how many R.
    closed: Option<(i64, f64)>,
    /// Parts closed before the rest: when, their share and their R.
    parts: Vec<(i64, f64, f64)>,
}

/// Where the trade left the market, in R, partials apart.
fn exit_r(trade: &TradeRecord) -> f64 {
    (trade.exit - trade.entry) * trade.side.sign() / (trade.entry - trade.stop).abs()
}

/// What the person did to `trade`, break-even apart.
fn own_plan(trade: &TradeRecord) -> Plan {
    let exit = exit_r(trade);
    let by_hand = match trade.kind {
        ExitKind::Target | ExitKind::BreakEven => false,
        ExitKind::Manual | ExitKind::ProfitStop => true,
        // A stop brought nearer.
        ExitKind::Stop => exit > -0.95,
    };
    Plan {
        closed: by_hand.then_some((trade.exit_ms, exit)),
        parts: trade.partials.iter().map(|part| (part.at_ms, part.fraction, part.r)).collect(),
        ..Plan::default()
    }
}

/// Whether the candles tell the trade as the journal does.
fn agrees(trade: &TradeRecord, walk: &Walk) -> bool {
    let mut plan = own_plan(trade);
    if trade.kind == ExitKind::BreakEven {
        plan.closed = Some((trade.exit_ms, exit_r(trade)));
    }
    (walk.play(&plan).0 - trade.r).abs() < 0.35
}

// MARK: Advice

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Certainty {
    /// Enough trades say it, and clearly.
    Firm,
    /// They lean this way.
    Trend,
    /// Too few to follow.
    Early,
}

/// What to do about one part of managing a trade.
#[derive(Clone, Debug, PartialEq)]
pub struct Advice {
    pub topic: &'static str,
    /// The instruction.
    pub order: String,
    /// Why, in figures.
    pub why: String,
    pub certainty: Certainty,
    /// How far to trust it.
    pub trust: String,
}

/// Everything there is to say about managing the trades.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// Managing by hand against leaving every trade alone.
    pub verdict: Option<String>,
    pub advice: Vec<Advice>,
    /// Trades that could not be played again.
    pub left_out: usize,
}

fn r(value: f64) -> String {
    stats::typeset(format!("{value:+.1}R"))
}

fn size(value: f64) -> String {
    stats::typeset(format!("{:.1}R", value.abs()))
}

/// "+1R", "+1.5R".
fn level(value: f64) -> String {
    format!("+{value}R")
}

fn times(count: usize, lang: Language) -> String {
    match count {
        1 => lang.say("1 volta", "once").to_owned(),
        _ => say!(lang, "{count} volte", "{count} times"),
    }
}

/// One way against what the person did, over every trade.
struct Rival<K> {
    way: K,
    gain: f64,
    total: f64,
    changed: usize,
    certainty: Certainty,
}

/// The way of `ways` that earns most, against the results `own` had.
fn best<K>(own: &[f64], ways: Vec<(K, Vec<f64>)>) -> Option<Rival<K>> {
    ways.into_iter()
        .map(|(way, results)| {
            let gains: Vec<f64> = results.iter().zip(own).map(|(new, old)| new - old).collect();
            let gain: f64 = gains.iter().sum();
            let n = gains.len() as f64;
            let mean = gain / n.max(1.0);
            let spread = (gains.iter().map(|one| (one - mean).powi(2)).sum::<f64>() / (n - 1.0).max(1.0)).sqrt();
            let changed = gains.iter().filter(|one| one.abs() > 0.02).count();
            let luckiest = gains.iter().copied().fold(0.0, f64::max);
            // The ways are many and the best is picked: two standard errors, not less.
            let clear = spread > 0.0 && mean / (spread / n.sqrt()) >= 2.0;
            let certainty = if gains.len() >= 30 && changed >= 10 && clear {
                Certainty::Firm
            } else if gains.len() >= 15 && changed >= 5 && gain - luckiest > 0.0 {
                Certainty::Trend
            } else {
                Certainty::Early
            };
            Rival { way, gain, total: results.iter().sum(), changed, certainty }
        })
        .reduce(|best, one| if one.gain > best.gain + 1e-9 { one } else { best })
}

fn early(lang: Language) -> String {
    lang.say("Troppo presto per dirlo", "Too early to tell").to_owned()
}

/// Less than this over all the trades is no reason to change.
const WORTH: f64 = 1.0;
/// Below this many trades "go on as you do" is no advice either.
const FEW: usize = 15;

fn trust<K>(rival: &Rival<K>, n: usize, lang: Language) -> String {
    match rival.certainty {
        Certainty::Firm => say!(lang, "Affidabile: {n} trade, {} cambierebbero", "Reliable: {n} trades, {} would change", rival.changed),
        Certainty::Trend => say!(
            lang,
            "Una tendenza, non ancora una regola: {n} trade, {} cambierebbero",
            "A trend, not a rule yet: {n} trades, {} would change",
            rival.changed
        ),
        Certainty::Early => say!(
            lang,
            "Pochi casi per cambiare adesso: {n} trade, {} cambierebbero",
            "Too few cases to change now: {n} trades, {} would change",
            rival.changed
        ),
    }
}

/// Nothing earns more than what the person does.
fn go_on(topic: &'static str, order: &str, why: String, n: usize, lang: Language) -> Advice {
    let few = n < FEW;
    Advice {
        topic,
        order: if few { early(lang) } else { order.to_owned() },
        why,
        certainty: if few { Certainty::Early } else { Certainty::Trend },
        trust: say!(lang, "Su {n} trade", "Over {n} trades"),
    }
}

/// The instruction by how sure it is: `firm` as an order, `soft` as something to try.
fn order(certainty: Certainty, firm: String, soft: String, lang: Language) -> String {
    match certainty {
        Certainty::Firm => firm,
        Certainty::Trend => soft,
        Certainty::Early => early(lang),
    }
}

/// The advice on `trades`, each with its walk.
pub fn advise(trades: &[(&TradeRecord, &Walk)], left_out: usize, lang: Language) -> Report {
    if trades.is_empty() {
        return Report { left_out, ..Report::default() };
    }
    let own: Vec<f64> = trades.iter().map(|(trade, _)| trade.r).collect();
    let alone: f64 = trades.iter().map(|(_, walk)| walk.play(&Plan::default()).0).sum();
    let total: f64 = own.iter().sum();
    let verdict = if (total - alone).abs() < WORTH {
        say!(
            lang,
            "Per ora gestire a mano cambia poco: {} come hai fatto tu, {} lasciando ogni trade al suo primo stop o target.",
            "So far managing by hand changes little: {} the way you did it, {} leaving every trade to its first stop or target.",
            r(total),
            r(alone)
        )
    } else if total > alone {
        say!(
            lang,
            "Gestire a mano ti aiuta: {} come hai fatto tu, {} lasciando ogni trade al suo primo stop o target.",
            "Managing by hand helps you: {} the way you did it, {} leaving every trade to its first stop or target.",
            r(total),
            r(alone)
        )
    } else {
        say!(
            lang,
            "Gestire a mano ti costa {}: {} come hai fatto tu, {} lasciando ogni trade al suo primo stop o target.",
            "Managing by hand costs you {}: {} the way you did it, {} leaving every trade to its first stop or target.",
            size(alone - total),
            r(total),
            r(alone)
        )
    };
    Report {
        verdict: Some(verdict),
        advice: vec![break_even(trades, &own, lang), partials(trades, &own, lang), exits(trades, &own, lang)],
        left_out,
    }
}

const EVEN_AT: [f64; 7] = [0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 4.0];

/// How far in profit the person usually is when the stop goes to the entry, on the trades that tell.
fn usual_even(trades: &[(&TradeRecord, &Walk)]) -> Option<f64> {
    let mut at: Vec<f64> = trades
        .iter()
        .filter_map(|(trade, _)| trade.stop_moves.iter().find(|moved| moved.stop_r.abs() <= 0.05))
        .map(|moved| moved.price_r)
        .collect();
    if at.len() < 3 {
        return None;
    }
    at.sort_by(f64::total_cmp);
    Some(at[at.len() / 2])
}

fn break_even(trades: &[(&TradeRecord, &Walk)], own: &[f64], lang: Language) -> Advice {
    let topic = "Break-even";
    let n = trades.len();
    let plans: Vec<Plan> = trades.iter().map(|(trade, _)| own_plan(trade)).collect();
    let with = |even_at: Option<f64>| -> (Vec<f64>, usize) {
        let played: Vec<(f64, bool)> = trades
            .iter()
            .zip(&plans)
            .map(|((_, walk), plan)| walk.play(&Plan { even_at, ..plan.clone() }))
            .collect();
        (played.iter().map(|one| one.0).collect(), played.iter().filter(|one| one.1).count())
    };
    let never = with(None).0;
    // What each exit at break-even saved or cost.
    let effect: Vec<f64> = trades
        .iter()
        .zip(&never)
        .filter(|((trade, _), _)| trade.kind == ExitKind::BreakEven)
        .map(|((trade, _), without)| trade.r - without)
        .collect();
    let mut why = String::new();
    if !effect.is_empty() {
        let cut: Vec<f64> = effect.iter().copied().filter(|one| *one < 0.0).collect();
        let net: f64 = effect.iter().sum();
        why = say!(lang, "Sei uscito a break-even {}. ", "You went out at break-even {}. ", times(effect.len(), lang));
        if cut.is_empty() {
            why += lang.say("Nessuno di quei trade sarebbe andato a target", "None of those trades would have reached the target");
        } else {
            let mean = cut.iter().sum::<f64>() / cut.len() as f64;
            why += &say!(
                lang,
                "Trade andati poi a target: {}, con {} persi in media su ognuno",
                "Trades that then reached the target: {}, with {} lost on each on average",
                cut.len(),
                size(mean)
            );
        }
        why += &say!(
            lang,
            "; in tutto il break-even ti {} {}. ",
            "; in all break-even {} you {}. ",
            if net < 0.0 { lang.say("è costato", "cost") } else { lang.say("ha salvato", "saved") },
            size(net)
        );
    }
    if let Some(usual) = usual_even(trades) {
        why += &say!(lang, "Di solito lo metti a circa {}. ", "You usually set it at about {}. ", r(usual));
    }
    let mut ways: Vec<(Option<f64>, Vec<f64>)> = vec![(None, never)];
    ways.extend(EVEN_AT.iter().map(|at| (Some(*at), with(Some(*at)).0)));
    let Some(rival) = best(own, ways) else {
        return go_on(topic, lang.say("Continua così", "Keep going like this"), why, n, lang);
    };
    if rival.gain < WORTH {
        why += lang.say("Nessun altro punto ti avrebbe fatto guadagnare di più.", "No other point would have made you more.");
        return go_on(
            topic,
            lang.say("Tieni il break-even come lo usi", "Keep using break-even as you do"),
            why.trim_end().to_owned(),
            n,
            lang,
        );
    }
    let (firm, soft, way) = match rival.way {
        None => (
            lang.say("Non mettere break-even", "Do not use break-even").to_owned(),
            lang.say("Prova senza break-even", "Try without break-even").to_owned(),
            lang.say("senza break-even", "no break-even").to_owned(),
        ),
        Some(at) => (
            say!(lang, "Metti break-even a {}", "Move to break-even at {}", level(at)),
            say!(lang, "Prova il break-even a {}", "Try break-even at {}", level(at)),
            say!(lang, "break-even a {}", "break-even at {}", level(at)),
        ),
    };
    why += &say!(lang, "Finora il meglio è: {way}, {} invece di {}", "Best so far: {way}, {} instead of {}", r(rival.total), r(own.iter().sum()));
    if rival.way.is_some() {
        let outs = with(rival.way).1;
        why += &say!(
            lang,
            ", con {} a break-even invece di {}",
            ", going out at break-even {} instead of {}",
            times(outs, lang),
            effect.len()
        );
    }
    why.push('.');
    Advice {
        topic,
        order: order(rival.certainty, firm, soft, lang),
        why,
        certainty: rival.certainty,
        trust: trust(&rival, n, lang),
    }
}

/// The trade's own exit without its partials, in R; `None` when they closed all of it.
fn without_partials(trade: &TradeRecord) -> Option<f64> {
    let share: f64 = trade.partials.iter().map(|part| part.fraction).sum();
    let taken: f64 = trade.partials.iter().map(|part| part.fraction * part.r).sum();
    (share < 0.999).then(|| (trade.r - taken) / (1.0 - share))
}

fn partials(trades: &[(&TradeRecord, &Walk)], own: &[f64], lang: Language) -> Advice {
    let topic = lang.say("Parziali", "Partials");
    let n = trades.len();
    let whole: Vec<f64> = trades
        .iter()
        .map(|(trade, _)| without_partials(trade).unwrap_or(trade.r))
        .collect();
    let taken: Vec<f64> = trades
        .iter()
        .zip(&whole)
        .filter(|((trade, _), _)| !trade.partials.is_empty())
        .map(|((trade, _), whole)| trade.r - whole)
        .collect();
    let net: f64 = taken.iter().sum();
    let mut why = if taken.is_empty() {
        lang.say("Non hai mai preso parziali. ", "You have never taken partials. ").to_owned()
    } else {
        say!(
            lang,
            "Hai preso parziali su {} trade: {} {} rispetto a tenere tutto fino alla tua uscita. ",
            "Trades with partials: {}. They {} you {} against holding everything until your exit. ",
            taken.len(),
            if net < 0.0 { lang.say("ti sono costati", "cost") } else { lang.say("ti hanno fatto guadagnare", "made") },
            size(net)
        )
    };
    let half = |at: f64| -> Vec<f64> {
        trades
            .iter()
            .zip(&whole)
            .map(|((trade, walk), rest)| {
                if walk.target > at && trade.mfe_r >= at { (at + rest) / 2.0 } else { *rest }
            })
            .collect()
    };
    let mut ways: Vec<(Option<f64>, Vec<f64>)> = vec![(None, whole.clone())];
    ways.extend([1.0, 1.5, 2.0, 3.0].map(|at| (Some(at), half(at))));
    let Some(rival) = best(own, ways) else {
        return go_on(topic, lang.say("Continua così", "Keep going like this"), why, n, lang);
    };
    if rival.gain < WORTH {
        let order = if taken.is_empty() {
            lang.say("Continua senza parziali", "Carry on without partials")
        } else {
            lang.say("Tieni i parziali come li usi", "Keep taking partials as you do")
        };
        why += lang.say("Nessun altro modo ti avrebbe fatto guadagnare di più.", "No other way would have made you more.");
        return go_on(topic, order, why, n, lang);
    }
    let (firm, soft, way) = match rival.way {
        None => (
            lang.say("Non prendere parziali", "Do not take partials").to_owned(),
            lang.say("Prova senza parziali", "Try without partials").to_owned(),
            lang.say("nessun parziale", "no partials").to_owned(),
        ),
        Some(at) => (
            say!(lang, "Chiudi metà a {}", "Close half at {}", level(at)),
            say!(lang, "Prova a chiudere metà a {}", "Try closing half at {}", level(at)),
            say!(lang, "metà chiusa a {}", "half closed at {}", level(at)),
        ),
    };
    why += &say!(lang, "Finora il meglio è: {way}, {} invece di {}.", "Best so far: {way}, {} instead of {}.", r(rival.total), r(own.iter().sum()));
    Advice {
        topic,
        order: order(rival.certainty, firm, soft, lang),
        why,
        certainty: rival.certainty,
        trust: trust(&rival, n, lang),
    }
}

#[derive(Clone, Copy)]
enum Way {
    /// Never closed by hand.
    LetRun,
    /// A target no further than this.
    Nearer(f64),
}

fn exits(trades: &[(&TradeRecord, &Walk)], own: &[f64], lang: Language) -> Advice {
    let topic = lang.say("Uscita", "Exit");
    let n = trades.len();
    let run: Vec<f64> = trades
        .iter()
        .map(|(trade, walk)| {
            if trade.kind != ExitKind::Manual {
                return trade.r;
            }
            let even_from = trade.break_even.then_some(trade.exit_ms);
            walk.play(&Plan { closed: None, even_from, ..own_plan(trade) }).0
        })
        .collect();
    let by_hand: Vec<f64> = trades
        .iter()
        .zip(&run)
        .filter(|((trade, _), _)| trade.kind == ExitKind::Manual)
        .map(|((trade, _), run)| trade.r - run)
        .collect();
    let mut why = String::new();
    if !by_hand.is_empty() {
        let net: f64 = by_hand.iter().sum();
        why = say!(
            lang,
            "Hai chiuso a mano {}: {} {} rispetto a lasciar correre. ",
            "You closed by hand {}: it {} you {} against letting it run. ",
            times(by_hand.len(), lang),
            if net < 0.0 { lang.say("ti è costato", "cost") } else { lang.say("ti ha fatto guadagnare", "made") },
            size(net)
        );
    }
    let nearer = |at: f64| -> Vec<f64> {
        trades
            .iter()
            .map(|(trade, walk)| {
                if walk.target <= at || trade.mfe_r < at {
                    return trade.r;
                }
                let before = trade.partials.iter().filter(|part| part.r < at);
                let (share, taken) =
                    before.fold((0.0, 0.0), |(share, taken), part| (share + part.fraction, taken + part.fraction * part.r));
                taken + (1.0 - share) * at
            })
            .collect()
    };
    let mut ways = vec![(Way::LetRun, run)];
    ways.extend([1.0, 1.5, 2.0, 2.5, 3.0, 4.0, 5.0].map(|at| (Way::Nearer(at), nearer(at))));
    let Some(rival) = best(own, ways) else {
        return go_on(topic, lang.say("Continua così", "Keep going like this"), why, n, lang);
    };
    if rival.gain < WORTH {
        why += lang.say(
            "Né un target più vicino né lasciar correre ti avrebbe fatto guadagnare di più.",
            "Neither a nearer target nor letting it run would have made you more.",
        );
        return go_on(topic, lang.say("Tieni i target come li usi", "Keep your targets as they are"), why, n, lang);
    }
    let (firm, soft, way) = match rival.way {
        Way::LetRun => (
            lang.say("Non chiudere a mano", "Do not close by hand").to_owned(),
            lang.say("Prova a non chiudere a mano", "Try not closing by hand").to_owned(),
            lang.say("mai chiudere a mano", "never closing by hand").to_owned(),
        ),
        Way::Nearer(at) => (
            say!(lang, "Prendi profitto a {}", "Take profit at {}", level(at)),
            say!(lang, "Prova a prendere profitto a {}", "Try taking profit at {}", level(at)),
            say!(
                lang,
                "tutto chiuso a {} quando il target è più lontano",
                "everything closed at {} when the target is further away",
                level(at)
            ),
        ),
    };
    why += &say!(lang, "Finora il meglio è: {way}, {} invece di {}.", "Best so far: {way}, {} instead of {}.", r(rival.total), r(own.iter().sum()));
    Advice {
        topic,
        order: order(rival.certainty, firm, soft, lang),
        why,
        certainty: rival.certainty,
        trust: trust(&rival, n, lang),
    }
}

// MARK: Reading the candles

/// Tells a trade's walk apart: the same trade with another target is another walk.
fn key(trade: &TradeRecord) -> u64 {
    let mut hasher = DefaultHasher::new();
    (trade.uid, trade.entry_ms, trade.exit_ms, &trade.symbol).hash(&mut hasher);
    [trade.entry, trade.stop, trade.target, trade.exit].map(f64::to_bits).hash(&mut hasher);
    hasher.finish()
}

fn read_walk(store: &dyn ObservationStore, trade: &TradeRecord) -> Option<Walk> {
    let code = SymbolCode::parse(&trade.symbol).ok()?;
    // Past the newest candle there is nothing to ask for.
    let newest = store.coverage(&code).ok()??.last_event_ms;
    let walk = Walk::read(trade, |from, until| {
        if from > newest {
            return Vec::new();
        }
        let range = Range { from_ms: Some(from), until_ms: Some(until), newest: None };
        let found = store.read(&code, range).unwrap_or_default();
        found
            .into_iter()
            .filter_map(|one| match one.values {
                Values::Bar { open, high, low, close, .. } => Some((one.event_ms, [open, high, low, close])),
                _ => None,
            })
            .collect()
    })?;
    agrees(trade, &walk).then_some(walk)
}

/// The walks read so far, and the advice on the trades last asked about.
#[derive(Default)]
pub struct Coach {
    walks: HashMap<u64, Option<Arc<Walk>>>,
    reading: Option<Receiver<(u64, Option<Arc<Walk>>)>>,
    report: Option<(u64, Report)>,
}

impl Coach {
    /// The advice on `trades`; `None` while their candles are being read (`wake` is called when they
    /// are). `playing` is the replay running now and its moment: what comes after is not told.
    pub fn get(
        &mut self,
        trades: &[&TradeRecord],
        playing: Option<(u64, i64)>,
        lang: Language,
        wake: impl Fn() + Send + 'static,
    ) -> Option<&Report> {
        if let Some(reading) = &self.reading {
            loop {
                match reading.try_recv() {
                    Ok((key, walk)) => {
                        self.walks.insert(key, walk);
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => return None,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                }
            }
            self.reading = None;
        }
        let missing: Vec<TradeRecord> = trades
            .iter()
            .filter(|trade| !self.walks.contains_key(&key(trade)))
            .map(|trade| (*trade).clone())
            .collect();
        if !missing.is_empty() {
            let (told, reading) = channel();
            self.reading = Some(reading);
            std::thread::spawn(move || {
                let store = crate::service::custom::library().observations().ok();
                for trade in &missing {
                    let walk = store.as_deref().and_then(|store| read_walk(store, trade));
                    if told.send((key(trade), walk.map(Arc::new))).is_err() {
                        return;
                    }
                }
                drop(told);
                wake();
            });
            return None;
        }
        let mut hasher = DefaultHasher::new();
        (insights::fingerprint(trades, 0.0), playing, lang).hash(&mut hasher);
        for trade in trades {
            (key(trade), trade.partials.len(), trade.stop_moves.len()).hash(&mut hasher);
        }
        let stamp = hasher.finish();
        if self.report.as_ref().is_none_or(|(of, _)| *of != stamp) {
            let told: Vec<(&TradeRecord, &Walk)> = trades
                .iter()
                .filter_map(|trade| Some((*trade, self.walks.get(&key(trade))?.as_deref()?)))
                .filter(|(trade, walk)| {
                    playing.is_none_or(|(run, moment)| trade.run_id != run || walk.end_ms() < moment)
                })
                .collect();
            let report = advise(&told, trades.len() - told.len(), lang);
            self.report = Some((stamp, report));
        }
        self.report.as_ref().map(|(_, report)| report)
    }
}

#[cfg(test)]
mod tests;
