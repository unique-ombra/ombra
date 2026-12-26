//! Custom build: a backtest's balance shared with a friend, on any system, with no server of our own.
//!
//! Each person tells the room their whole share of the balance ([`room::Share`]) through public MQTT
//! relays, sealed with a key only the room's code gives. Every relay is used at once, so one that is
//! down is not missed; the relays keep the last share, so a friend who comes later finds it. A share
//! is what the closed trades made and the trades open now; no name, no chart, no history.

pub mod mqtt;
pub mod room;

use crate::service::net::ws;
use crate::service::notify::Notify;
use degenview_market_core::lock::lock;
use mqtt::{Packet, Reader};
use room::{Code, Keys, Share};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tungstenite::Message;

/// Public relays anyone may use: host, port and path.
const RELAYS: [(&str, u16, &str); 3] = [
    ("broker.emqx.io", 8084, "/mqtt"),
    ("broker.hivemq.com", 8884, "/mqtt"),
    ("test.mosquitto.org", 8081, "/mqtt"),
];

/// How often a share is said again: it also says its owner is there.
const SAY_AGAIN: Duration = Duration::from_secs(40);
/// A friend not heard for this long is away.
const AWAY_AFTER: Duration = Duration::from_secs(100);
/// How often a trade that only moves with the price is told again.
const MOVES_EVERY: Duration = Duration::from_secs(2);
const PING: Duration = Duration::from_secs(25);
/// A relay silent for this long, pings included, is gone.
const SILENT: Duration = Duration::from_secs(70);
const KEEP_ALIVE_SECS: u16 = 60;
/// How soon a change goes out.
const LOOK: Duration = Duration::from_millis(250);
/// The most people heard in a room.
const MOST_FRIENDS: usize = 8;

struct Friend {
    share: Share,
    /// When they last spoke; `None` for what the relay kept.
    heard: Option<Instant>,
}

struct Inner {
    keys: Keys,
    me: u64,
    /// My share, when it was last told, and how many times it changed.
    mine: Mutex<Option<(Share, Instant)>>,
    changes: AtomicU64,
    friends: Mutex<BTreeMap<u64, Friend>>,
    /// Relays connected now.
    up: AtomicUsize,
    shutdown: AtomicBool,
    notify: Notify,
}

impl Inner {
    fn hear(&self, message: &[u8], kept: bool) {
        let Some(share) = self.keys.open(message).filter(|share| share.from != self.me) else {
            return;
        };
        let mut friends = lock(&self.friends);
        if friends.len() >= MOST_FRIENDS && !friends.contains_key(&share.from) {
            return;
        }
        let friend = friends.entry(share.from).or_insert_with(|| Friend { share: share.clone(), heard: None });
        if share.seq >= friend.share.seq {
            friend.share = share;
        }
        if !kept {
            // One who has just come knows of me only what the relay kept: told again at once, they
            // see I am here. Heard by then, I do not make them answer in turn for ever.
            if friend.heard.is_none_or(|at| at.elapsed() >= AWAY_AFTER) {
                self.changes.fetch_add(1, Ordering::Release);
            }
            friend.heard = Some(Instant::now());
        }
        drop(friends);
        self.notify.notify();
    }
}

/// A room open now; dropped, it is left.
pub struct Link {
    pub code: Code,
    inner: Arc<Inner>,
}

impl Link {
    /// Enters room `code` as `me`.
    pub fn open(code: &Code, me: u64, notify: Notify) -> Self {
        let link = Self::offline(code, me, notify);
        if !cfg!(test) {
            link.start();
        }
        link
    }

    fn offline(code: &Code, me: u64, notify: Notify) -> Self {
        Self {
            code: code.clone(),
            inner: Arc::new(Inner {
                keys: Keys::of(code),
                me,
                mine: Mutex::new(None),
                changes: AtomicU64::new(0),
                friends: Mutex::default(),
                up: AtomicUsize::new(0),
                shutdown: AtomicBool::new(false),
                notify,
            }),
        }
    }

    fn start(&self) {
        for relay in RELAYS {
            let inner = Arc::clone(&self.inner);
            // Without its thread a relay is only one that is down.
            let _ = std::thread::Builder::new()
                .name("shared-balance".into())
                .spawn(move || run(relay, &inner));
        }
    }

    /// Tells the room my share.
    pub fn say(&self, share: Share) {
        *lock(&self.inner.mine) = Some((share, Instant::now()));
        self.inner.changes.fetch_add(1, Ordering::Release);
    }

    /// Whether the room is to be told `share`: at once when a trade was opened or closed, and every
    /// couple of seconds while an open one only moves with the price.
    pub fn is_news(&self, share: &Share) -> bool {
        let mine = lock(&self.inner.mine);
        let Some((said, when)) = &*mine else {
            return true;
        };
        let (before, now) = (said.open.as_deref().unwrap_or_default(), share.open.as_deref().unwrap_or_default());
        (said.net, said.trades) != (share.net, share.trades)
            || before.len() != now.len()
            || before.iter().zip(now).any(|(a, b)| !a.is_same(b))
            || (before != now && when.elapsed() >= MOVES_EVERY)
    }

    /// What I last told.
    #[cfg(test)]
    pub fn said(&self) -> Option<Share> {
        lock(&self.inner.mine).as_ref().map(|(share, _)| share.clone())
    }

    pub fn shares(&self) -> Vec<Share> {
        lock(&self.inner.friends).values().map(|friend| friend.share.clone()).collect()
    }

    /// A relay is connected.
    pub fn is_up(&self) -> bool {
        self.inner.up.load(Ordering::Relaxed) > 0
    }

    /// Friends in the room now.
    pub fn present(&self) -> Vec<u64> {
        lock(&self.inner.friends)
            .iter()
            .filter(|(_, friend)| friend.heard.is_some_and(|at| at.elapsed() < AWAY_AFTER))
            .map(|(id, _)| *id)
            .collect()
    }

    /// Goes on the real relays, which a test otherwise never does.
    #[cfg(test)]
    pub fn go_live(&self) {
        self.start();
    }

    /// Hears `share` as if a relay had brought it.
    #[cfg(test)]
    pub fn hear(&self, share: &Share) {
        let sealed = self.inner.keys.seal(share);
        self.inner.hear(&sealed, false);
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.inner.shutdown.store(true, Ordering::Release);
    }
}

/// Stays on `relay` until the room is left.
fn run(relay: (&str, u16, &str), inner: &Inner) {
    let mut backoff = ws::Backoff::new();
    while !inner.shutdown.load(Ordering::Acquire) {
        let mut joined = false;
        let _ = visit(relay, inner, &mut joined);
        if joined {
            inner.up.fetch_sub(1, Ordering::Relaxed);
            inner.notify.notify();
            backoff.reset();
        }
        backoff.wait(&inner.shutdown);
    }
}

/// One connection to a relay, for as long as it lasts. `joined` once the relay has taken it.
fn visit((host, port, path): (&str, u16, &str), inner: &Inner, joined: &mut bool) -> Result<(), String> {
    fn said(error: impl std::fmt::Display) -> String {
        error.to_string()
    }
    let url = format!("wss://{host}:{port}{path}");
    let (mut socket, _) = ws::connect_speaking("mqtt", &url, host, port)?;
    ws::set_read_timeout(&mut socket, LOOK).map_err(said)?;
    let mut name = [0; 8];
    getrandom::fill(&mut name).map_err(said)?;
    let name = format!("ombra{:016x}", u64::from_be_bytes(name));
    let send = |socket: &mut tungstenite::WebSocket<_>, packet: Vec<u8>| {
        socket.send(Message::Binary(packet.into())).map_err(said)
    };
    send(&mut socket, mqtt::connect(&name, KEEP_ALIVE_SECS))?;
    let topic = format!("ombra/{}", inner.keys.topic);
    let mine = format!("{topic}/{:016x}", inner.me);
    let mut reader = Reader::default();
    let (mut heard, mut pinged) = (Instant::now(), Instant::now());
    let mut told: Option<(u64, Instant)> = None;
    while !inner.shutdown.load(Ordering::Acquire) {
        match socket.read() {
            Ok(Message::Binary(bytes)) => {
                heard = Instant::now();
                reader.push(&bytes);
                while let Some(packet) = reader.next().map_err(|()| "not MQTT".to_owned())? {
                    match packet {
                        Packet::Connected(true) if !*joined => {
                            *joined = true;
                            inner.up.fetch_add(1, Ordering::Relaxed);
                            inner.notify.notify();
                            send(&mut socket, mqtt::subscribe(&format!("{topic}/+")))?;
                        }
                        Packet::Connected(_) => return Err("refused".to_owned()),
                        Packet::Message { kept, message } => inner.hear(&message, kept),
                        Packet::Other => {}
                    }
                }
            }
            Ok(Message::Close(_)) => return Ok(()),
            Ok(_) => {}
            Err(tungstenite::Error::Io(error))
                if matches!(error.kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock) => {}
            Err(error) => return Err(said(error)),
        }
        if heard.elapsed() > SILENT {
            return Err("silent".to_owned());
        }
        if !*joined {
            continue;
        }
        let changes = inner.changes.load(Ordering::Acquire);
        if told.is_none_or(|(at, when)| at != changes || when.elapsed() >= SAY_AGAIN)
            && let Some(share) = lock(&inner.mine).as_ref().map(|(share, _)| share.clone())
        {
            send(&mut socket, mqtt::publish(&mine, &inner.keys.seal(&share)))?;
            told = Some((changes, Instant::now()));
        }
        if pinged.elapsed() >= PING {
            send(&mut socket, mqtt::ping())?;
            pinged = Instant::now();
        }
    }
    // Out of the replay, out of its trades: said on the way out, or they would seem open for a while.
    let last = lock(&inner.mine).as_ref().map(|(share, _)| share.clone());
    if let Some(mut share) = last.filter(|share| *joined && share.open.as_ref().is_some_and(|open| !open.is_empty())) {
        share.open = Some(Vec::new());
        share.seq += 1;
        send(&mut socket, mqtt::publish(&mine, &inner.keys.seal(&share)))?;
    }
    let _ = socket.close(None);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::room::Open;

    fn link(me: u64) -> Link {
        Link::open(&Code::parse(&Code::new(10_000.0).text()).unwrap(), me, Notify::new(|| {}))
    }

    #[test]
    fn a_share_replaces_the_one_before_it_and_never_a_newer_one() {
        let link = link(1);
        link.hear(&Share { from: 2, seq: 5, net: 100.0, trades: 1, open: None });
        link.hear(&Share { from: 2, seq: 4, net: 50.0, trades: 1, open: None });
        link.hear(&Share { from: 1, seq: 9, net: 999.0, trades: 1, open: None });
        assert_eq!(link.shares(), [Share { from: 2, seq: 5, net: 100.0, trades: 1, open: None }]);
        assert_eq!(link.present(), [2]);
    }

    #[test]
    fn a_trade_opened_or_closed_is_news_at_once_and_a_price_only_now_and_then() {
        let link = link(1);
        let open = |worth: f64| Open {
            symbol: "GOLD_PRO".to_owned(),
            long: true,
            entry: 100.0,
            risk: 500.0,
            r: worth / 500.0,
            worth,
        };
        let share = |open: Vec<Open>| Share { from: 1, open: Some(open), ..Share::default() };
        assert!(link.is_news(&share(vec![])));
        link.say(share(vec![]));
        assert!(!link.is_news(&share(vec![])));
        assert!(link.is_news(&share(vec![open(0.0)])));
        link.say(share(vec![open(0.0)]));
        assert!(!link.is_news(&share(vec![open(20.0)])), "a price just told waits");
        lock(&link.inner.mine).as_mut().unwrap().1 -= MOVES_EVERY;
        assert!(link.is_news(&share(vec![open(20.0)])));
        assert!(!link.is_news(&share(vec![open(0.0)])), "nothing moved");
        assert!(link.is_news(&share(vec![])), "closed");
    }

    /// Two people on the real relays: each hears the other, and one who comes back later finds what
    /// was said meanwhile.
    #[test]
    #[ignore = "uses the public relays"]
    fn two_friends_meet_on_the_relays() {
        let code = Code::new(10_000.0);
        let enter = |me: u64| {
            let link = Link::offline(&code, me, Notify::new(|| {}));
            link.start();
            link
        };
        let until = |what: &str, done: &dyn Fn() -> bool| {
            let started = Instant::now();
            while !done() {
                assert!(started.elapsed() < Duration::from_secs(40), "{what}");
                std::thread::sleep(Duration::from_millis(50));
            }
            println!("{what}: {:?}", started.elapsed());
        };
        let (mac, windows) = (enter(1), enter(2));
        until("connected", &|| mac.is_up() && windows.is_up());
        mac.say(Share { from: 1, seq: 1, net: 120.0, trades: 1, open: None });
        windows.say(Share { from: 2, seq: 1, net: -40.0, trades: 1, open: None });
        until("each hears the other", &|| {
            mac.shares().iter().any(|share| share.net == -40.0)
                && windows.shares().iter().any(|share| share.net == 120.0)
        });
        assert_eq!((mac.present().len(), windows.present().len()), (1, 1));
        std::thread::sleep(Duration::from_secs(2));
        // One who comes in later is told at once that the other is there, not at their next word.
        let late = enter(3);
        late.say(Share { from: 3, seq: 1, net: 0.0, trades: 0, open: None });
        until("a late friend sees both", &|| late.present().len() == 2);
        assert!(mac.inner.changes.load(Ordering::Relaxed) <= 3, "no answering for ever");
        drop(late);
        println!("relays up: {}", mac.inner.up.load(Ordering::Relaxed));
        drop(windows);
        mac.say(Share { from: 1, seq: 2, net: 300.0, trades: 2, open: None });
        std::thread::sleep(Duration::from_secs(2));
        drop(mac);
        let windows = enter(2);
        until("what was said while away", &|| windows.shares().iter().any(|share| share.net == 300.0));
        assert!(windows.present().is_empty(), "kept, not said now");
    }

    /// The friend of a room open in the app, to try it alone: DEGENVIEW_ROOM is its code,
    /// DEGENVIEW_ROOM_NET what they made. Stays for half a minute and says what it hears.
    #[test]
    #[ignore = "uses the public relays"]
    fn a_friend_enters_a_room_open_in_the_app() {
        let code = std::env::var("DEGENVIEW_ROOM").ok().and_then(|text| Code::parse(&text));
        let code = code.expect("DEGENVIEW_ROOM is a room's code");
        let net = std::env::var("DEGENVIEW_ROOM_NET").ok().and_then(|net| net.parse().ok()).unwrap_or(250.0);
        let friend = Link::offline(&code, 0xF, Notify::new(|| {}));
        friend.start();
        for second in 0..30u64 {
            // Nothing made at first, then the trade closes.
            let made = if second < 12 { 0.0 } else { net };
            if second == 0 || second == 12 {
                let seq = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
                friend.say(Share { from: 0xF, seq, net: made, trades: 1, open: None });
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        println!("heard {:?}, present {:?}", friend.shares(), friend.present());
        assert!(!friend.shares().is_empty());
    }
}
