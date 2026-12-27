//! The few MQTT 3.1.1 packets a room needs: connect, subscribe, publish (kept by the relay for who
//! comes later) and ping. Pure.

/// The most a packet read may hold: a share is a couple of hundred bytes, a page of trades at its
/// longest under 200 KB.
const MOST: usize = 256 * 1024;

fn packet(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![kind];
    let mut length = body.len();
    loop {
        let byte = (length % 128) as u8;
        length /= 128;
        out.push(if length > 0 { byte | 0x80 } else { byte });
        if length == 0 {
            break;
        }
    }
    out.extend_from_slice(body);
    out
}

fn text(out: &mut Vec<u8>, value: &str) {
    out.extend_from_slice(&(value.len() as u16).to_be_bytes());
    out.extend_from_slice(value.as_bytes());
}

pub fn connect(client: &str, keep_alive_secs: u16) -> Vec<u8> {
    let mut body = Vec::new();
    text(&mut body, "MQTT");
    // Version 4, a clean session.
    body.extend_from_slice(&[4, 0x02]);
    body.extend_from_slice(&keep_alive_secs.to_be_bytes());
    text(&mut body, client);
    packet(0x10, &body)
}

pub fn subscribe(topic: &str) -> Vec<u8> {
    let mut body = vec![0, 1];
    text(&mut body, topic);
    body.push(0);
    packet(0x82, &body)
}

/// Published once and kept.
pub fn publish(topic: &str, message: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    text(&mut body, topic);
    body.extend_from_slice(message);
    packet(0x31, &body)
}

pub fn ping() -> Vec<u8> {
    vec![0xC0, 0]
}

#[derive(Debug, PartialEq)]
pub enum Packet {
    /// The relay took the connection, or did not.
    Connected(bool),
    /// `kept` is one the relay had from before.
    Message { kept: bool, message: Vec<u8> },
    Other,
}

/// What of the stream has not made a whole packet yet: a frame may hold half of one, or several.
#[derive(Default)]
pub struct Reader(Vec<u8>);

impl Reader {
    pub fn push(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }

    /// The next whole packet; `Err` when the stream makes no sense.
    pub fn next(&mut self) -> Result<Option<Packet>, ()> {
        let mut length = 0usize;
        let mut at = 1;
        loop {
            let Some(byte) = self.0.get(at) else {
                return if at > 4 { Err(()) } else { Ok(None) };
            };
            length |= usize::from(byte & 0x7F) << (7 * (at - 1));
            at += 1;
            if byte & 0x80 == 0 {
                break;
            }
            if at > 4 {
                return Err(());
            }
        }
        if length > MOST {
            return Err(());
        }
        if self.0.len() < at + length {
            return Ok(None);
        }
        let kind = self.0[0];
        let body: Vec<u8> = self.0.drain(..at + length).skip(at).collect();
        Ok(Some(match kind >> 4 {
            2 => Packet::Connected(body.get(1) == Some(&0)),
            3 => {
                let topic = body.get(..2).map(|size| usize::from(u16::from_be_bytes([size[0], size[1]])));
                // A quality of service over 0 puts the packet's number before the message.
                let numbered = if kind & 0x06 == 0 { 0 } else { 2 };
                match topic.and_then(|size| body.get(2 + size + numbered..)) {
                    Some(message) => Packet::Message { kept: kind & 1 == 1, message: message.to_vec() },
                    None => return Err(()),
                }
            }
            _ => Packet::Other,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packets_are_read_whole_from_any_pieces() {
        let long = vec![9u8; 300];
        let mut stream = vec![0x20, 2, 0, 0];
        stream.extend(publish("a/b", &long));
        stream.extend([0xD0, 0]);
        let mut reader = Reader::default();
        let mut found = Vec::new();
        for byte in stream {
            reader.push(&[byte]);
            while let Some(packet) = reader.next().unwrap() {
                found.push(packet);
            }
        }
        assert_eq!(
            found,
            [Packet::Connected(true), Packet::Message { kept: true, message: long }, Packet::Other]
        );
    }

    #[test]
    fn nonsense_is_refused() {
        let mut reader = Reader::default();
        reader.push(&[0x30, 0xFF, 0xFF, 0xFF, 0xFF, 0x01]);
        assert!(reader.next().is_err());
        let mut reader = Reader::default();
        reader.push(&[0x30, 2, 0, 9]);
        assert!(reader.next().is_err());
    }
}
