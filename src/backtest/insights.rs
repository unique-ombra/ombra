//! Custom build: the backtest's coach. It reads the closed trades and says, in plain words, where
//! the person is losing (a session, a day, an hour, a side, a symbol), what habits cost them
//! (trades given back after +1R, trading on after a stop, too many trades in a day) and where
//! their edge is. Pure: no egui.

use super::journal::{Outcome, TradeRecord};
use super::session::{Session, local_hour_and_weekday};
use super::stats::{self, Summary};
use crate::model::forecast::position::Side;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Tone {
    /// Something to stop doing.
    Warning,
    /// An edge to keep.
    Good,
    /// Worth knowing.
    Info,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Insight {
    pub tone: Tone,
    pub title: String,
    pub detail: String,
    /// How much it matters, in R: the larger first within a tone.
    pub weight: f64,
}

const DAYS: [&str; 7] = [
    "il lunedì",
    "il martedì",
    "il mercoledì",
    "il giovedì",
    "il venerdì",
    "il sabato",
    "la domenica",
];

fn session_phrase(session: Session) -> &'static str {
    match session {
        Session::Asia => "in Asia",
        Session::London => "a Londra",
        Session::NewYork => "a New York",
        Session::Off => "fuori sessione",
    }
}

fn pct(value: Option<f64>) -> String {
    value.map_or("—".to_owned(), |v| format!("{:.0}%", v * 100.0))
}

fn r(value: f64) -> String {
    stats::typeset(format!("{value:+.1}R"))
}

/// One slice of the trades (a session, a day...) and the words for it.
struct Slice<'a> {
    /// "in Asia", "il lunedì", "sugli Short".
    phrase: String,
    /// "Asia", "Lunedì", "Short": for the title.
    name: String,
    members: Vec<&'a TradeRecord>,
}

fn slices<'a>(trades: &[&'a TradeRecord]) -> Vec<Slice<'a>> {
    let mut out = Vec::new();
    let pick = |test: &dyn Fn(&TradeRecord) -> bool| -> Vec<&'a TradeRecord> {
        trades.iter().copied().filter(|trade| test(trade)).collect()
    };
    for session in Session::ALL {
        out.push(Slice {
            phrase: session_phrase(session).to_owned(),
            name: match session {
                Session::Asia => "Asia",
                Session::London => "Londra",
                Session::NewYork => "New York",
                Session::Off => "fuori sessione",
            }
            .to_owned(),
            members: pick(&|trade| trade.session == session),
        });
    }
    for (day, phrase) in DAYS.iter().enumerate() {
        out.push(Slice {
            phrase: (*phrase).to_owned(),
            name: phrase.split_whitespace().last().unwrap_or("").to_owned(),
            members: pick(&|trade| local_hour_and_weekday(trade.entry_ms).1 == day),
        });
    }
    for hour in 0..24 {
        out.push(Slice {
            phrase: format!("alle {hour:02}:00"),
            name: format!("le {hour:02}:00"),
            members: pick(&|trade| local_hour_and_weekday(trade.entry_ms).0 == hour),
        });
    }
    // Only trades whose calendar was looked in: one closed with no MetaTrader running says nothing.
    out.push(Slice {
        phrase: "vicino alle news".to_owned(),
        name: "vicino alle news".to_owned(),
        members: pick(&|trade| trade.news.as_ref().is_some_and(|news| !news.is_empty())),
    });
    out.push(Slice {
        phrase: "lontano dalle news".to_owned(),
        name: "lontano dalle news".to_owned(),
        members: pick(&|trade| trade.news.as_ref().is_some_and(Vec::is_empty)),
    });
    for (side, phrase, name) in [
        (Side::Long, "sui Long", "i Long"),
        (Side::Short, "sugli Short", "gli Short"),
    ] {
        out.push(Slice {
            phrase: phrase.to_owned(),
            name: name.to_owned(),
            members: pick(&|trade| trade.side == side),
        });
    }
    let mut symbols: Vec<&str> = Vec::new();
    for trade in trades {
        if !symbols.contains(&trade.symbol.as_str()) {
            symbols.push(&trade.symbol);
        }
    }
    if symbols.len() > 1 {
        for symbol in symbols {
            out.push(Slice {
                phrase: format!("su {symbol}"),
                name: symbol.to_owned(),
                members: pick(&|trade| trade.symbol == symbol),
            });
        }
    }
    out
}

/// A cheap stamp of `trades` and the risk, to work the insights again only when it changes.
pub fn fingerprint(trades: &[&TradeRecord], risk_percent: f64) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    risk_percent.to_bits().hash(&mut hasher);
    for trade in trades {
        trade.uid.hash(&mut hasher);
        trade.r.to_bits().hash(&mut hasher);
        trade.exit_ms.hash(&mut hasher);
        trade.news.as_ref().map(Vec::len).hash(&mut hasher);
        trade.checklist.map(|mark| (mark.done, mark.of)).hash(&mut hasher);
    }
    hasher.finish()
}

/// [`insights`], kept until the trades change.
#[derive(Default)]
pub struct Cached {
    stamp: Option<u64>,
    found: Vec<Insight>,
}

impl Cached {
    pub fn get(&mut self, trades: &[&TradeRecord], risk_percent: f64) -> &[Insight] {
        let stamp = fingerprint(trades, risk_percent);
        if self.stamp != Some(stamp) {
            self.found = insights(trades, risk_percent);
            self.stamp = Some(stamp);
        }
        &self.found
    }
}

/// What the trades say, most important first: warnings, then strengths, then notes.
/// `trades` in the order they closed.
pub fn insights(trades: &[&TradeRecord], risk_percent: f64) -> Vec<Insight> {
    let mut out = Vec::new();
    let n = trades.len();
    if n == 0 {
        return out;
    }
    let overall = stats::summary(trades, risk_percent);
    if n < 20 {
        out.push(Insight {
            tone: Tone::Info,
            title: format!("Pochi trade ({n})"),
            detail: "Con meno di 20–30 operazioni i numeri cambiano molto da un trade all'altro: \
                     prendi i consigli come indicazioni, non come regole."
                .to_owned(),
            weight: 0.0,
        });
    }
    if n < 5 {
        return out;
    }
    weak_and_strong(trades, &overall, risk_percent, &mut out);
    given_back(trades, &mut out);
    after_a_loss(trades, &overall, risk_percent, &mut out);
    streaks(&overall, &mut out);
    too_many_a_day(trades, risk_percent, &mut out);
    reward_to_risk(&overall, n, &mut out);
    holding_losers(trades, &mut out);
    break_evens(&overall, n, &mut out);
    checklist(trades, risk_percent, &mut out);
    if n >= 20
        && let Some(pf) = overall.profit_factor
        && pf >= 1.5
    {
        out.push(Insight {
            tone: Tone::Good,
            title: "La strategia è in profitto".to_owned(),
            detail: format!(
                "Profit factor {} su {n} trade, {} netti: ogni trade rende in media {}.",
                if pf.is_infinite() { "∞".to_owned() } else { stats::typeset(format!("{pf:.2}")) },
                r(overall.net_r),
                r(overall.expectancy.unwrap_or(0.0))
            ),
            weight: overall.net_r,
        });
    }
    out.sort_by(|a, b| {
        let rank = |tone: Tone| match tone {
            Tone::Warning => 0,
            Tone::Good => 1,
            Tone::Info => 2,
        };
        rank(a.tone)
            .cmp(&rank(b.tone))
            .then(b.weight.total_cmp(&a.weight))
    });
    out
}

/// Trades taken with every point of the checklist ticked against the others, once each side has
/// a few.
fn checklist(trades: &[&TradeRecord], risk_percent: f64, out: &mut Vec<Insight>) {
    let groups = stats::by_checklist(trades, risk_percent);
    let complete = &groups[0].summary;
    let incomplete = &groups[1].summary;
    if complete.trades < 3 || incomplete.trades < 3 {
        return;
    }
    let (Some(with), Some(without)) = (complete.win_rate, incomplete.win_rate) else {
        return;
    };
    let gap = complete.expectancy.unwrap_or(0.0) - incomplete.expectancy.unwrap_or(0.0);
    if gap > 0.1 {
        out.push(Insight {
            tone: Tone::Warning,
            title: "Salti la checklist e perdi".to_owned(),
            detail: format!(
                "Con la checklist completa: winrate {} su {} trade, {} netti. Senza: {} su {} \
                 trade, {} netti. Aspetta tutti i punti prima del limit.",
                pct(Some(with)),
                complete.trades,
                r(complete.net_r),
                pct(Some(without)),
                incomplete.trades,
                r(incomplete.net_r)
            ),
            weight: gap * incomplete.trades as f64,
        });
    } else if gap < -0.1 {
        out.push(Insight {
            tone: Tone::Info,
            title: "La checklist non fa ancora differenza".to_owned(),
            detail: format!(
                "Con tutti i punti: winrate {} ({} trade); senza: {} ({} trade). Rileggi i \
                 punti: forse uno ti fa entrare tardi.",
                pct(Some(with)),
                complete.trades,
                pct(Some(without)),
                incomplete.trades
            ),
            weight: -gap,
        });
    }
}

/// The slices where the person loses (and those that carry them), against the rest of the trades.
fn weak_and_strong(
    trades: &[&TradeRecord],
    overall: &Summary,
    risk_percent: f64,
    out: &mut Vec<Insight>,
) {
    let n = trades.len();
    let least = ((n as f64 * 0.1).round() as usize).max(5);
    let overall_rate = overall.win_rate.unwrap_or(0.0);
    let mut weak = Vec::new();
    let mut strong = Vec::new();
    for slice in slices(trades) {
        let count = slice.members.len();
        if count < least || count == n {
            continue;
        }
        let here = stats::summary(&slice.members, risk_percent);
        let rest: Vec<&TradeRecord> = trades
            .iter()
            .copied()
            .filter(|trade| !slice.members.iter().any(|member| std::ptr::eq(*member, *trade)))
            .collect();
        let others = stats::summary(&rest, risk_percent);
        let rate = here.win_rate.unwrap_or(0.0);
        let other_rate = others.win_rate.unwrap_or(0.0);
        if here.net_r < 0.0 && (rate + 0.15 <= other_rate || here.net_r <= -3.0) {
            let stops = slice
                .members
                .iter()
                .filter(|trade| trade.outcome() == Outcome::Loss)
                .count();
            weak.push((uids(&slice.members), Insight {
                tone: Tone::Warning,
                title: format!("Stai sbagliando {}", slice.phrase),
                detail: format!(
                    "{stops} stop su {count} trade {}: winrate {} contro il {} del resto, {} netti. \
                     Senza questi trade il totale sarebbe {} invece di {}. \
                     Valuta di non operare {} o di ridurre il rischio lì.",
                    slice.phrase,
                    pct(here.win_rate),
                    pct(others.win_rate),
                    r(here.net_r),
                    r(others.net_r),
                    r(overall.net_r),
                    slice.phrase
                ),
                weight: -here.net_r,
            }));
        } else if here.net_r > 0.0 && rate >= overall_rate + 0.1 && count >= least {
            strong.push((uids(&slice.members), Insight {
                tone: Tone::Good,
                title: format!("Punto forte: {}", slice.name),
                detail: format!(
                    "{} rendi meglio: winrate {} su {count} trade, {} netti (PF {}). È qui che sta il tuo vantaggio.",
                    capitalized(&slice.phrase),
                    pct(here.win_rate),
                    r(here.net_r),
                    here.profit_factor.map_or("—".to_owned(), |pf| {
                        if pf.is_infinite() { "∞".to_owned() } else { stats::typeset(format!("{pf:.2}")) }
                    })
                ),
                weight: here.net_r,
            }));
        }
    }
    out.extend(distinct(weak, 3));
    out.extend(distinct(strong, 2));
}

fn uids(members: &[&TradeRecord]) -> Vec<u64> {
    members.iter().map(|trade| trade.uid).collect()
}

/// The heaviest `limit` findings, leaving out one that is mostly the same trades as one already
/// kept (Asia and "at 01:00" are often the same thing said twice).
fn distinct(mut found: Vec<(Vec<u64>, Insight)>, limit: usize) -> Vec<Insight> {
    found.sort_by(|a, b| b.1.weight.total_cmp(&a.1.weight));
    let mut kept: Vec<(Vec<u64>, Insight)> = Vec::new();
    for (members, insight) in found {
        let repeats = kept.iter().any(|(other, _)| {
            let shared = members.iter().filter(|uid| other.contains(uid)).count();
            shared * 10 >= members.len().min(other.len()) * 8
        });
        if !repeats {
            kept.push((members, insight));
        }
        if kept.len() == limit {
            break;
        }
    }
    kept.into_iter().map(|(_, insight)| insight).collect()
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// Losing trades that had been at least +1R in profit.
fn given_back(trades: &[&TradeRecord], out: &mut Vec<Insight>) {
    let losses: Vec<&&TradeRecord> = trades
        .iter()
        .filter(|trade| trade.outcome() == Outcome::Loss)
        .collect();
    let given: Vec<&&TradeRecord> = losses.iter().copied().filter(|trade| trade.mfe_r >= 1.0).collect();
    if given.len() >= 3 && given.len() * 5 >= losses.len() {
        let saved: f64 = given.iter().map(|trade| -trade.r).sum();
        out.push(Insight {
            tone: Tone::Warning,
            title: "Trade in profitto finiti in stop".to_owned(),
            detail: format!(
                "{} dei {} trade persi erano arrivati almeno a +1R prima di tornare allo stop. \
                 In tutto {}. Se conviene un break-even prima, contando anche i vincenti che taglierebbe, è scritto in \
                 «Come gestire i tuoi trade».",
                given.len(),
                losses.len(),
                r(-saved)
            ),
            weight: saved,
        });
    }
}

/// The trade taken right after a stop, against the rest.
fn after_a_loss(trades: &[&TradeRecord], overall: &Summary, risk_percent: f64, out: &mut Vec<Insight>) {
    let mut by_entry: Vec<&TradeRecord> = trades.to_vec();
    by_entry.sort_by_key(|trade| trade.entry_ms);
    let after: Vec<&TradeRecord> = by_entry
        .windows(2)
        .filter(|pair| pair[0].outcome() == Outcome::Loss && pair[1].entry_ms >= pair[0].exit_ms)
        .map(|pair| pair[1])
        .collect();
    if after.len() < 5 {
        return;
    }
    let here = stats::summary(&after, risk_percent);
    let rate = here.win_rate.unwrap_or(0.0);
    let overall_rate = overall.win_rate.unwrap_or(0.0);
    if rate + 0.15 <= overall_rate && here.net_r < 0.0 {
        out.push(Insight {
            tone: Tone::Warning,
            title: "Dopo uno stop sbagli di più".to_owned(),
            detail: format!(
                "Il trade subito dopo una perdita ha winrate {} ({} trade, {}) contro il {} in generale. \
                 Dopo uno stop fermati qualche candela e rientra solo su un setup pulito.",
                pct(here.win_rate),
                after.len(),
                r(here.net_r),
                pct(overall.win_rate)
            ),
            weight: -here.net_r,
        });
    }
}

fn streaks(overall: &Summary, out: &mut Vec<Insight>) {
    if overall.longest_loss_streak >= 5 {
        out.push(Insight {
            tone: Tone::Warning,
            title: format!("{} stop di fila", overall.longest_loss_streak),
            detail: "Una serie così lunga pesa sul conto e sulla testa: datti una regola, per \
                     esempio stop alla giornata dopo 3 perdite consecutive."
                .to_owned(),
            weight: overall.longest_loss_streak as f64 * 0.5,
        });
    }
}

/// The trades past the third of a day, on this Mac's calendar.
fn too_many_a_day(trades: &[&TradeRecord], risk_percent: f64, out: &mut Vec<Insight>) {
    let mut by_entry: Vec<&TradeRecord> = trades.to_vec();
    by_entry.sort_by_key(|trade| trade.entry_ms);
    let day_of = |ms: i64| super::session::local_text(ms).chars().take(8).collect::<String>();
    let mut extra = Vec::new();
    let mut day = String::new();
    let mut count = 0;
    for trade in by_entry {
        let today = day_of(trade.entry_ms);
        if today != day {
            day = today;
            count = 0;
        }
        count += 1;
        if count > 3 {
            extra.push(trade);
        }
    }
    if extra.len() < 3 {
        return;
    }
    let here = stats::summary(&extra, risk_percent);
    if here.net_r < 0.0 {
        out.push(Insight {
            tone: Tone::Warning,
            title: "Troppi trade nella stessa giornata".to_owned(),
            detail: format!(
                "Dal 4° trade del giorno in poi: {} trade, winrate {}, {}. Prova a fermarti a 3 operazioni al giorno.",
                extra.len(),
                pct(here.win_rate),
                r(here.net_r)
            ),
            weight: -here.net_r,
        });
    }
}

fn reward_to_risk(overall: &Summary, n: usize, out: &mut Vec<Insight>) {
    let Some(rr) = overall.avg_planned_rr else {
        return;
    };
    if n < 10 || rr <= 0.0 {
        return;
    }
    let needed = 1.0 / (1.0 + rr);
    let rate = overall.win_rate.unwrap_or(0.0);
    if rate < needed {
        out.push(Insight {
            tone: Tone::Warning,
            title: "Winrate troppo basso per il tuo R:R".to_owned(),
            detail: format!(
                "Con un R:R medio di 1:{rr:.2} serve un winrate sopra il {:.0}% per guadagnare; il tuo è {}. \
                 Allarga i target o scegli entrate più selettive.",
                needed * 100.0,
                pct(overall.win_rate)
            ),
            weight: (needed - rate) * n as f64,
        });
    } else if rr < 1.0 {
        out.push(Insight {
            tone: Tone::Info,
            title: "R:R sotto 1".to_owned(),
            detail: format!(
                "Rischi in media più di quanto punti a guadagnare (1:{rr:.2}): regge solo finché il winrate resta sopra il {:.0}%.",
                needed * 100.0
            ),
            weight: 0.0,
        });
    }
}

fn holding_losers(trades: &[&TradeRecord], out: &mut Vec<Insight>) {
    let mean_hold = |outcome: Outcome| {
        let holds: Vec<i64> = trades
            .iter()
            .filter(|trade| trade.outcome() == outcome)
            .map(|trade| trade.exit_ms - trade.entry_ms)
            .collect();
        (holds.len() >= 5).then(|| holds.iter().sum::<i64>() as f64 / holds.len() as f64)
    };
    if let (Some(wins), Some(losses)) = (mean_hold(Outcome::Win), mean_hold(Outcome::Loss))
        && losses > wins * 2.0
    {
        out.push(Insight {
            tone: Tone::Info,
            title: "Le perdite durano più delle vincite".to_owned(),
            detail: format!(
                "Un trade perso resta aperto in media {:.1} volte più di uno vinto: se dopo un po' \
                 il prezzo non va nella tua direzione, l'idea probabilmente è sbagliata.",
                losses / wins.max(1.0)
            ),
            weight: 0.0,
        });
    }
}

fn break_evens(overall: &Summary, n: usize, out: &mut Vec<Insight>) {
    if n >= 10 && overall.break_evens * 100 >= n * 35 {
        out.push(Insight {
            tone: Tone::Info,
            title: "Molti break-even".to_owned(),
            detail: format!(
                "{} trade su {n} chiusi a break-even: quanto ti costano è scritto in «Come gestire i tuoi trade».",
                overall.break_evens
            ),
            weight: 0.0,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backtest::trade::ExitKind;

    /// 2025-01-13 (a Monday) 00:00 UTC.
    const MONDAY: i64 = 1_736_726_400_000;

    fn trade(uid: u64, r: f64, session: Session, entry_ms: i64, mfe: f64) -> TradeRecord {
        TradeRecord {
            uid,
            run_id: 0,
            symbol: "EURUSD".into(),
            timeframe: "5m".into(),
            side: Side::Long,
            entry_ms,
            exit_ms: entry_ms + 1_800_000,
            entry: 1.0,
            stop: 0.99,
            target: 1.02,
            exit: 1.0,
            kind: if r > 0.0 { ExitKind::Target } else { ExitKind::Stop },
            r,
            pips: r * 10.0,
            planned_rr: 2.0,
            mfe_r: mfe,
            mae_r: 0.0,
            session,
            break_even: false,
            partials: Vec::new(),
            checklist: None,
            checked: Vec::new(),
            screenshot: None,
            news: None,
            one_r: None,
            path: Vec::new(),
            stop_moves: Vec::new(),
            first_checklist: None,
        }
    }

    /// 50 trades: Asia loses 40 of 44, London wins 6 of 6. The coach points at Asia first.
    #[test]
    fn forty_stops_in_asia_is_the_first_warning() {
        let mut trades = Vec::new();
        for i in 0..44u64 {
            let r = if i % 11 == 0 { 2.0 } else { -1.0 };
            trades.push(trade(i, r, Session::Asia, MONDAY + i as i64 * 86_400_000, 0.2));
        }
        for i in 0..6u64 {
            trades.push(trade(100 + i, 2.0, Session::London, MONDAY + i as i64 * 86_400_000 + 9 * 3_600_000, 2.0));
        }
        let refs: Vec<&TradeRecord> = trades.iter().collect();
        let insights = insights(&refs, 1.0);
        let first = &insights[0];
        assert_eq!(first.tone, Tone::Warning);
        assert_eq!(first.title, "Stai sbagliando in Asia");
        assert!(first.detail.starts_with("40 stop su 44 trade in Asia"));
        assert!(
            insights
                .iter()
                .any(|i| i.tone == Tone::Good && i.title == "Punto forte: Londra")
        );
    }

    #[test]
    fn losers_that_were_one_r_up_suggest_break_even() {
        let trades: Vec<TradeRecord> = (0..10u64)
            .map(|i| {
                let r = if i < 5 { -1.0 } else { 2.0 };
                trade(i, r, Session::London, MONDAY + i as i64 * 86_400_000, if i < 4 { 1.2 } else if i == 4 { 0.3 } else { 2.0 })
            })
            .collect();
        let refs: Vec<&TradeRecord> = trades.iter().collect();
        let insights = insights(&refs, 1.0);
        let given = insights
            .iter()
            .find(|i| i.title == "Trade in profitto finiti in stop")
            .expect("the coach notices trades given back");
        assert!(given.detail.contains("4 dei 5 trade persi"));
    }

    /// 30 London trades, the same hours and days: the 10 taken into high-impact news lose, the
    /// others win. The coach says so; trades with no calendar looked in count on neither side.
    #[test]
    fn trades_into_high_impact_news_are_told_apart() {
        let mut trades = Vec::new();
        for i in 0..30u64 {
            let near = i % 3 == 0;
            let mut one = trade(
                i,
                if near { -1.0 } else { 1.0 },
                Session::London,
                MONDAY + (i as i64 % 5) * 86_400_000 + 9 * 3_600_000,
                1.0,
            );
            one.news = Some(if near { vec!["USD · Nonfarm Payrolls".to_owned()] } else { Vec::new() });
            trades.push(one);
        }
        trades.push(trade(99, -1.0, Session::London, MONDAY + 9 * 3_600_000, 0.0));
        let refs: Vec<&TradeRecord> = trades.iter().collect();
        let insights = insights(&refs, 1.0);
        let warning = insights
            .iter()
            .find(|i| i.title == "Stai sbagliando vicino alle news")
            .expect("the coach notices the losses into news");
        assert!(warning.detail.starts_with("10 stop su 10 trade vicino alle news"));
    }

    #[test]
    fn few_trades_only_say_so() {
        let trades = [trade(1, -1.0, Session::Asia, MONDAY, 0.0)];
        let refs: Vec<&TradeRecord> = trades.iter().collect();
        let insights = insights(&refs, 1.0);
        assert_eq!(insights.len(), 1);
        assert_eq!(insights[0].tone, Tone::Info);
    }
}
