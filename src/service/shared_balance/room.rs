//! The room two people share a backtest's balance in: its code, and what is sent in it. Pure but for
//! the random numbers.
//!
//! The code is all there is to a room: twelve letters and digits, the last a check on the rest, and
//! the starting balance (`K7P4-9QXM-2LTC-10000`). The relays' topic and the key every message is
//! sealed with are both derived from it, so a relay sees neither who writes nor what.

use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, Nonce, UnboundKey};
use ring::hkdf;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// No I, L, O or U: they are read as 1, 1, 0 and V.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const LETTERS: usize = 12;
pub const MOST: f64 = 10_000_000.0;
const NONCE: usize = 12;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Code {
    letters: String,
    start: u64,
}

impl Code {
    /// A new room starting at `start`, whole.
    pub fn new(start: f64) -> Self {
        let mut bytes = [0; LETTERS - 1];
        getrandom::fill(&mut bytes).expect("the system gives random numbers");
        let mut letters: String =
            bytes.iter().map(|byte| ALPHABET[usize::from(byte % 32)] as char).collect();
        let start = start.round().clamp(1.0, MOST) as u64;
        letters.push(check(&letters, start));
        Self { letters, start }
    }

    /// The code in `text`, however it was typed; `None` when it is not one, or has a mistake.
    pub fn parse(text: &str) -> Option<Self> {
        let clean: String = text
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|letter| match letter.to_ascii_uppercase() {
                'O' => '0',
                'I' | 'L' => '1',
                'U' => 'V',
                other => other,
            })
            .collect();
        if clean.len() <= LETTERS {
            return None;
        }
        let (letters, start) = clean.split_at(LETTERS);
        let start: u64 = start.parse().ok().filter(|start| (1..=MOST as u64).contains(start))?;
        let (rest, last) = letters.split_at(LETTERS - 1);
        (last.starts_with(check(rest, start))).then(|| Self { letters: letters.to_owned(), start })
    }

    pub fn start(&self) -> f64 {
        self.start as f64
    }

    pub fn text(&self) -> String {
        format!("{}-{}-{}-{}", &self.letters[..4], &self.letters[4..8], &self.letters[8..], self.start)
    }
}

fn check(letters: &str, start: u64) -> char {
    let digest = Sha256::digest(format!("{letters}{start}"));
    ALPHABET[usize::from(digest[0] % 32)] as char
}

/// What one person tells the others: their whole share of the balance each time, so a message lost
/// is made good by the next, and an old one never undoes a newer.
#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Serialize)]
pub struct Share {
    pub from: u64,
    /// Grows with every change.
    pub seq: u64,
    /// What their closed trades made or lost.
    pub net: f64,
    pub trades: u32,
}

/// The topic and the key of a room.
pub struct Keys {
    pub topic: String,
    key: LessSafeKey,
}

struct Length(usize);

impl hkdf::KeyType for Length {
    fn len(&self) -> usize {
        self.0
    }
}

impl Keys {
    pub fn of(code: &Code) -> Self {
        let salt = hkdf::Salt::new(hkdf::HKDF_SHA256, b"ombra saldo condiviso v1");
        let secret = salt.extract(code.text().as_bytes());
        let mut key = [0; 32];
        let mut topic = [0; 16];
        for (info, out) in [(&b"key"[..], &mut key[..]), (&b"topic"[..], &mut topic[..])] {
            secret
                .expand(&[info], Length(out.len()))
                .and_then(|okm| okm.fill(out))
                .expect("a short key can be derived");
        }
        Self {
            topic: topic.iter().map(|byte| format!("{byte:02x}")).collect(),
            key: LessSafeKey::new(UnboundKey::new(&CHACHA20_POLY1305, &key).expect("32 bytes")),
        }
    }

    pub fn seal(&self, share: &Share) -> Vec<u8> {
        let mut nonce = [0; NONCE];
        getrandom::fill(&mut nonce).expect("the system gives random numbers");
        let mut sealed = serde_json::to_vec(share).unwrap_or_default();
        self.key
            .seal_in_place_append_tag(
                Nonce::assume_unique_for_key(nonce),
                Aad::from(self.topic.as_bytes()),
                &mut sealed,
            )
            .expect("a short message can be sealed");
        [&nonce[..], &sealed].concat()
    }

    /// What `message` says; `None` when it was not sealed in this room, or makes no sense.
    pub fn open(&self, message: &[u8]) -> Option<Share> {
        let (nonce, sealed) = message.split_at_checked(NONCE)?;
        let mut sealed = sealed.to_vec();
        let plain = self
            .key
            .open_in_place(
                Nonce::try_assume_unique_for_key(nonce).ok()?,
                Aad::from(self.topic.as_bytes()),
                &mut sealed,
            )
            .ok()?;
        serde_json::from_slice::<Share>(plain).ok().filter(|share| share.net.abs() <= MOST * 1_000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_read_however_it_is_typed_and_a_mistake_is_seen() {
        let code = Code::new(10_000.0);
        let text = code.text();
        assert!(text.ends_with("-10000"));
        assert_eq!(Code::parse(&text), Some(code.clone()));
        assert_eq!(Code::parse(&text.to_lowercase().replace('-', " ")), Some(code));
        assert_eq!(Code::parse("K7P4"), None);
        assert_eq!(Code::parse(""), None);
        assert_eq!(Code::parse("è una prova con lettere accentate"), None);
        // Of the balances one digit away, the check lets few by.
        let base = &text[..text.len() - 5];
        let missed = (10..60).filter(|n| Code::parse(&format!("{base}{n}000")).is_some()).count();
        assert!(missed < 12, "{missed}");
    }

    #[test]
    fn only_the_same_room_reads_a_message() {
        let code = Code::new(5_000.0);
        let share = Share { from: 7, seq: 3, net: -120.5, trades: 4 };
        let sealed = Keys::of(&code).seal(&share);
        assert_eq!(Keys::of(&code).open(&sealed), Some(share));
        assert_eq!(Keys::of(&Code::new(5_000.0)).open(&sealed), None);
        assert_eq!(Keys::of(&code).open(&sealed[..5]), None);
        let mut changed = sealed;
        *changed.last_mut().unwrap() ^= 1;
        assert_eq!(Keys::of(&code).open(&changed), None);
    }
}
