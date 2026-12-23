//! Custom build, Windows: takes the prices the MetaTrader 5 bridge (`DegenViewFileBridge.mq5`)
//! writes into `MQL5\Files\degenview_outbox` to the push API. On the Mac a separate program does it.
//!
//! Each file is one request, `{"method", "path", "body"}`, taken in name order and deleted once
//! accepted. MetaTrader goes on writing while this app is closed, so what waits is sent together:
//! the bars of one symbol in one request, the last one of each time. When the app does not know a
//! symbol (its source was removed, the data folder is new) the bridge is asked to send everything
//! again. Anything else the API refuses is renamed `.refused` and left there.

use crate::ingest;
use crate::service::custom::catalog;
use crate::service::metatrader;
use crate::service::net::agent::FollowingAgent;
use crate::store::SharedStore;
use degenview_data::mapping::Mapping;
use degenview_data::source::{Connector, SourceDefinition};
use degenview_market_core::lock::lock;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Not the name "Add MetaTrader 5…" uses: that would give this source a new token.
const SOURCE: &str = "MetaTrader 5 (Ombra)";
const OUTBOX: &str = "degenview_outbox";
const OBSERVATIONS: &str = "/v1/observations";
const TOKEN_FILE: &str = "mt5-relay-token";
const IDLE: Duration = Duration::from_millis(100);
const LOOK_FOR_TERMINALS: Duration = Duration::from_secs(5);

/// Asks the bridge, beside its outbox, to forget what it has sent of a symbol, one code a line, or of
/// all of them (`*`), and send it again.
const RESYNC: &str = "degenview_resync";
/// How soon the bridge may be asked again: sending everything takes it minutes.
const RESYNC_AGAIN: Duration = Duration::from_secs(600);
/// How much is put together at most: under the API's own limits (10,000 observations, 4 MiB).
const MAX_FILES: usize = 500;
const MAX_BARS: usize = 6_000;

/// Starts the relay, with a data source of its own the first time.
pub fn start(store: &SharedStore) -> Result<(), String> {
    let folder = crate::paths::data_dir().ok_or("no data folder")?;
    let file = folder.join(TOKEN_FILE);
    let access = token(store, &file)?;
    let store = store.clone();
    std::thread::Builder::new()
        .name("mt5-relay".to_owned())
        .spawn(move || run(&store, &file, access))
        .map(drop)
        .map_err(|error| error.to_string())
}

#[derive(Debug)]
struct Access {
    token: String,
    /// The source is new: it has none of the symbols the bridge may have registered before.
    is_new: bool,
}

/// The token of the relay's source: the one kept from before, a new one when the source has
/// another by now ("New token…" in Settings), or that of a new source when there is none.
fn token(store: &SharedStore, file: &Path) -> Result<Access, String> {
    let store = lock(store);
    let sources = store.data_sources();
    if let Ok(kept) = std::fs::read_to_string(file) {
        let verifier = ingest::token::verifier(kept.trim());
        if sources.iter().any(|source| {
            matches!(&source.connector, Connector::Push { token_sha256, .. }
                if ingest::token::matches(token_sha256, &verifier))
        }) {
            return Ok(Access {
                token: kept.trim().to_owned(),
                is_new: false,
            });
        }
    }
    let said = |error: getrandom::Error| error.to_string();
    let (token, verifier) = ingest::token::generate().map_err(said)?;
    let ours = sources
        .iter()
        .find(|source| {
            source.name == SOURCE && matches!(source.connector, Connector::Push { .. })
        })
        .and_then(|source| super::held(&store, &source.id));
    let is_new = ours.is_none();
    let (source, series) = match ours {
        Some((mut source, series)) => {
            if let Connector::Push { token_sha256, .. } = &mut source.connector {
                *token_sha256 = verifier;
            }
            (source, series)
        }
        None => (
            SourceDefinition {
                id: format!("push-{:x}", getrandom::u64().map_err(said)?),
                name: SOURCE.to_owned(),
                enabled: true,
                connector: Connector::Push {
                    token_sha256: verifier,
                    register: true,
                    delete: false,
                },
                mapping: Mapping::unused(),
                aliases: BTreeMap::new(),
            },
            Vec::new(),
        ),
    };
    // Written first: a source whose token was lost could never be used.
    std::fs::write(file, &token).map_err(|error| error.to_string())?;
    catalog::save(&store, source, series)
        .and_then(catalog::Changed::activate)
        .map_err(|error| error.to_string())?;
    Ok(Access { token, is_new })
}

fn run(store: &SharedStore, file: &Path, mut access: Access) {
    let mut port = ingest::port(&lock(store));
    let mut agent = agent(port);
    let mut outboxes: Vec<PathBuf> = Vec::new();
    let mut looked: Option<Instant> = None;
    // Per outbox and symbol: when the bridge was last asked to send it again.
    let mut asked: HashMap<(PathBuf, String), Instant> = HashMap::new();
    let mut noted = false;
    loop {
        if looked.is_none_or(|at| at.elapsed() >= LOOK_FOR_TERMINALS) {
            outboxes = metatrader::files_dirs()
                .into_iter()
                .map(|files| files.join(OUTBOX))
                .filter(|outbox| outbox.is_dir())
                .collect();
            looked = Some(Instant::now());
        }
        let mut pause = IDLE;
        for outbox in &outboxes {
            if access.is_new {
                let all = (outbox.clone(), "*".to_owned());
                asked.entry(all).or_insert_with(|| {
                    ask_again(outbox, &["*".to_owned()]);
                    Instant::now()
                });
            }
            let drained = drain(outbox, &|request| {
                post(&agent, &access.token, port, request)
            });
            if let Some(status) = drained.refused
                && !noted
            {
                noted = true;
                crate::crash_report::note(&format!("MetaTrader relay: refused with {status}"));
            }
            match drained.then {
                Then::Look => {}
                Then::Wait(wait) => pause = pause.max(wait),
                Then::Resync(mut codes) => {
                    codes.retain(|code| {
                        let known = (outbox.clone(), code.clone());
                        let all = (outbox.clone(), "*".to_owned());
                        let is_recent = |key| {
                            asked
                                .get(key)
                                .is_some_and(|at: &Instant| at.elapsed() < RESYNC_AGAIN)
                        };
                        !is_recent(&known) && !is_recent(&all)
                    });
                    if !codes.is_empty() {
                        ask_again(outbox, &codes);
                        for code in codes {
                            asked.insert((outbox.clone(), code), Instant::now());
                        }
                    }
                }
                Then::Token => {
                    if let Ok(renewed) = token(store, file) {
                        access = renewed;
                    }
                    pause = pause.max(Duration::from_secs(5));
                }
                Then::Reconnect => {
                    let set = ingest::port(&lock(store));
                    if set != port {
                        port = set;
                        agent = self::agent(port);
                    }
                    pause = pause.max(Duration::from_secs(2));
                }
            }
        }
        std::thread::sleep(pause);
    }
}

fn ask_again(outbox: &Path, codes: &[String]) {
    if let Some(files) = outbox.parent() {
        let _ = std::fs::write(files.join(RESYNC), codes.join("\r\n") + "\r\n");
    }
}

/// Straight to this computer, whatever proxy is set: a loopback address always skips it.
fn agent(port: u16) -> ureq::Agent {
    FollowingAgent::new(|config| {
        config
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(30)))
    })
    .get_for(&format!("http://127.0.0.1:{port}"))
}

fn post(agent: &ureq::Agent, token: &str, port: u16, request: &Request) -> Result<u16, String> {
    let call = ureq::http::Request::builder()
        .method(request.method.as_str())
        .uri(format!("http://127.0.0.1:{port}{}", request.path))
        .header("Authorization", format!("Bearer {token}"))
        .header("Content-Type", "application/json")
        .body(request.body.to_string())
        .map_err(|error| error.to_string())?;
    let answer = agent.run(call).map_err(|error| error.to_string())?;
    Ok(answer.status().as_u16())
}

#[derive(Debug, PartialEq, serde::Deserialize)]
struct Request {
    method: String,
    path: String,
    body: serde_json::Value,
}

/// What the relay does after a look at an outbox.
#[derive(Debug, PartialEq)]
enum Then {
    /// Everything that waited is gone, or can be tried again at once.
    Look,
    Wait(Duration),
    /// The app did not know these symbols.
    Resync(Vec<String>),
    /// The token was refused.
    Token,
    /// Nobody answered.
    Reconnect,
}

#[derive(Debug, PartialEq)]
struct Drained {
    then: Then,
    /// The status of a request that was set aside.
    refused: Option<u16>,
}

/// Sends what waits in `outbox`, oldest first. Stops at the first request that cannot go now, so
/// that the order is kept.
fn drain(outbox: &Path, send: &dyn Fn(&Request) -> Result<u16, String>) -> Drained {
    let mut drained = Drained {
        then: Then::Look,
        refused: None,
    };
    let Ok(entries) = std::fs::read_dir(outbox) else {
        return drained;
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "json"))
        .collect();
    files.sort();
    let mut waiting = files.into_iter().peekable();
    while waiting.peek().is_some() {
        let (batch, blocked) = gather(&mut waiting);
        for Parcel { files, request } in batch {
            let status = match &request {
                Some(request) => match send(request) {
                    Ok(status) => status,
                    Err(_) => {
                        drained.then = Then::Reconnect;
                        return drained;
                    }
                },
                None => 400,
            };
            let gone = match status {
                200 | 201 => files.iter().try_for_each(std::fs::remove_file),
                // Of no use later: the bridge sends the symbol whole when it is asked to.
                404 => {
                    let code = request
                        .as_ref()
                        .and_then(|request| request.body.get("symbol")?.as_str())
                        .unwrap_or("*")
                        .to_owned();
                    match &mut drained.then {
                        Then::Resync(codes) if codes.contains(&code) => {}
                        Then::Resync(codes) => codes.push(code),
                        then => *then = Then::Resync(vec![code]),
                    }
                    files.iter().try_for_each(std::fs::remove_file)
                }
                429 => {
                    drained.then = Then::Wait(Duration::from_millis(500));
                    return drained;
                }
                401 => {
                    drained.then = Then::Token;
                    return drained;
                }
                500.. => {
                    drained.then = Then::Wait(Duration::from_secs(5));
                    return drained;
                }
                _ => {
                    drained.refused = Some(status);
                    files
                        .iter()
                        .try_for_each(|file| std::fs::rename(file, file.with_extension("refused")))
                }
            };
            if gone.is_err() {
                return drained;
            }
        }
        if blocked {
            return drained;
        }
    }
    drained
}

/// One request and the files it is made of. None: a file that holds no request.
struct Parcel {
    files: Vec<PathBuf>,
    request: Option<Request>,
}

/// The bars of a `POST /v1/observations`, with their symbol.
fn bars_of(request: &mut Request) -> Option<(String, Vec<serde_json::Value>)> {
    if request.method != "POST" || request.path != OBSERVATIONS {
        return None;
    }
    let symbol = request.body.get("symbol")?.as_str()?.to_owned();
    let bars = request.body.get_mut("observations")?.as_array_mut()?;
    if !bars.iter().all(|bar| bar.get("time").is_some_and(serde_json::Value::is_i64)) {
        return None;
    }
    Some((symbol, std::mem::take(bars)))
}

/// Takes the next files off `waiting`: bars up to the next request of another kind, one parcel per
/// symbol, or that one request alone. True when a file could not be read now (still held by
/// MetaTrader or an antivirus): what comes after it has to wait.
fn gather(
    waiting: &mut std::iter::Peekable<impl Iterator<Item = PathBuf>>,
) -> (Vec<Parcel>, bool) {
    type Bars = BTreeMap<i64, serde_json::Value>;
    let mut symbols: BTreeMap<String, (Vec<PathBuf>, Bars)> = BTreeMap::new();
    let (mut count, mut total) = (0, 0);
    let mut alone = None;
    let mut blocked = false;
    while count < MAX_FILES
        && total < MAX_BARS
        && let Some(file) = waiting.next()
    {
        let Ok(bytes) = std::fs::read(&file) else {
            blocked = true;
            break;
        };
        let mut request = parse(&bytes);
        let Some((symbol, bars)) = request.as_mut().and_then(bars_of) else {
            alone = Some(Parcel {
                files: vec![file],
                request,
            });
            break;
        };
        count += 1;
        total += bars.len();
        let (files, kept) = symbols.entry(symbol).or_default();
        files.push(file);
        for bar in bars {
            if let Some(time) = bar.get("time").and_then(serde_json::Value::as_i64) {
                kept.insert(time, bar);
            }
        }
    }
    let mut parcels: Vec<Parcel> = symbols
        .into_iter()
        .map(|(symbol, (files, bars))| Parcel {
            files,
            request: Some(Request {
                method: "POST".to_owned(),
                path: OBSERVATIONS.to_owned(),
                body: serde_json::json!({
                    "symbol": symbol,
                    "observations": bars.into_values().collect::<Vec<_>>(),
                }),
            }),
        })
        .collect();
    parcels.extend(alone);
    (parcels, blocked)
}

/// MetaTrader writes text files as UTF-16 with a byte order mark.
fn parse(bytes: &[u8]) -> Option<Request> {
    let text = match bytes {
        [0xff, 0xfe, rest @ ..] => {
            let units: Vec<u16> = rest
                .chunks_exact(2)
                .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                .collect();
            String::from_utf16(&units).ok()?
        }
        _ => String::from_utf8(bytes.to_vec()).ok()?,
    };
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn utf16(text: &str) -> Vec<u8> {
        let mut bytes = vec![0xff, 0xfe];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        bytes
    }

    #[test]
    fn sends_in_order_keeps_what_must_wait_and_sets_refusals_aside() {
        let outbox = std::env::temp_dir().join(format!("dv-relay-{}", std::process::id()));
        std::fs::create_dir_all(&outbox).unwrap();
        let write = |name: &str, path: &str| {
            let text = format!(r#"{{"method":"POST","path":"{path}","body":{{"a":1.25}}}}"#);
            std::fs::write(outbox.join(name), utf16(&text)).unwrap();
        };
        write("2.json", "/two");
        write("1.json", "/one");
        write("3.json", "/three");
        write("4.tmp", "/half-written");
        let seen = RefCell::new(Vec::new());
        let send = |request: &Request| {
            seen.borrow_mut().push(request.path.clone());
            Ok(match request.path.as_str() {
                "/one" => 200,
                "/two" => 422,
                _ => 429,
            })
        };
        let first = drain(&outbox, &send);
        assert_eq!(first.then, Then::Wait(Duration::from_millis(500)));
        assert_eq!(first.refused, Some(422));
        assert_eq!(*seen.borrow(), ["/one", "/two", "/three"]);
        let left = |name: &str| outbox.join(name).exists();
        assert!(!left("1.json") && left("2.refused") && left("3.json") && left("4.tmp"));
        let closed = drain(&outbox, &|_| Err("closed".to_owned()));
        assert_eq!(closed.then, Then::Reconnect);
        assert!(left("3.json"));
        std::fs::remove_dir_all(outbox).unwrap();
    }

    #[test]
    fn a_request_reaches_the_server_whole() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut text = String::new();
            let mut buffer = [0; 1024];
            while !text.ends_with(r#"{"a":1.25}"#) {
                let read = stream.read(&mut buffer).unwrap();
                assert!(read > 0, "{text}");
                text.push_str(std::str::from_utf8(&buffer[..read]).unwrap());
            }
            stream
                .write_all(b"HTTP/1.1 201 Created\r\nContent-Length: 0\r\n\r\n")
                .unwrap();
            text
        });
        let request =
            parse(&utf16(r#"{"method":"PUT","path":"/v1/x","body":{"a":1.25}}"#)).unwrap();
        assert_eq!(post(&agent(port), "abc", port, &request), Ok(201));
        let text = server.join().unwrap().to_lowercase();
        assert!(text.starts_with("put /v1/x http/1.1"), "{text}");
        assert!(text.contains("authorization: bearer abc"), "{text}");
    }

    #[test]
    fn what_piled_up_is_sent_together_and_an_unknown_symbol_asks_for_everything() {
        let outbox = std::env::temp_dir().join(format!("dv-relay-many-{}", std::process::id()));
        std::fs::create_dir_all(&outbox).unwrap();
        let bars = |name: &str, symbol: &str, bars: &[(i64, f64)]| {
            let list: Vec<_> = bars
                .iter()
                .map(|(time, close)| serde_json::json!({ "time": time, "close": close }))
                .collect();
            let text = serde_json::json!({
                "method": "POST",
                "path": OBSERVATIONS,
                "body": { "symbol": symbol, "observations": list },
            });
            std::fs::write(outbox.join(name), utf16(&text.to_string())).unwrap();
        };
        let put = r#"{"method":"PUT","path":"/v1/symbols/GOLD","body":{}}"#;
        bars("1.json", "GOLD", &[(60, 1.0), (120, 2.0)]);
        bars("2.json", "EURUSD", &[(60, 9.0)]);
        bars("3.json", "GOLD", &[(120, 3.0)]);
        std::fs::write(outbox.join("4.json"), utf16(put)).unwrap();
        bars("5.json", "GOLD", &[(120, 4.0), (180, 5.0)]);
        let seen = RefCell::new(Vec::new());
        let drained = drain(&outbox, &|request: &Request| {
            seen.borrow_mut()
                .push(format!("{} {}", request.method, request.body));
            Ok(if request.body["symbol"] == "EURUSD" { 404 } else { 200 })
        });
        assert_eq!(
            *seen.borrow(),
            [
                r#"POST {"observations":[{"close":9.0,"time":60}],"symbol":"EURUSD"}"#,
                r#"POST {"observations":[{"close":1.0,"time":60},{"close":3.0,"time":120}],"symbol":"GOLD"}"#,
                "PUT {}",
                r#"POST {"observations":[{"close":4.0,"time":120},{"close":5.0,"time":180}],"symbol":"GOLD"}"#,
            ]
        );
        assert_eq!(drained.then, Then::Resync(vec!["EURUSD".to_owned()]));
        assert_eq!(std::fs::read_dir(&outbox).unwrap().count(), 0);
        std::fs::remove_dir_all(outbox).unwrap();
    }

    #[test]
    fn a_changed_token_is_renewed_in_the_same_source() {
        let store = std::sync::Arc::new(std::sync::Mutex::new(
            crate::store::Store::open_in_memory().unwrap(),
        ));
        let file = std::env::temp_dir().join(format!("dv-relay-token-{}", std::process::id()));
        let first = token(&store, &file).unwrap();
        assert!(first.is_new);
        let again = token(&store, &file).unwrap();
        assert!(!again.is_new && again.token == first.token);
        std::fs::remove_file(&file).unwrap();
        let renewed = token(&store, &file).unwrap();
        assert!(!renewed.is_new && renewed.token != first.token);
        assert_eq!(lock(&store).data_sources().len(), 1);
        std::fs::remove_file(&file).unwrap();
    }
}
