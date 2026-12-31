use super::*;
use std::cell::{Cell, RefCell};

fn account() -> Account {
    Account {
        number: "12345678".to_owned(),
        password: Secret("a b#1".to_owned()),
        server: "OANDATMS-MT5".to_owned(),
    }
}

fn utf16(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xfe];
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    bytes
}

fn scratch(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("dv-mt5-setup-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("Programs")).unwrap();
    std::fs::create_dir_all(root.join("Terminal")).unwrap();
    root
}

#[test]
fn a_message_with_the_three_values_fills_the_fields() {
    let read = |text: &str| {
        let mut account = Account {
            server: USUAL_SERVER.to_owned(),
            ..Account::default()
        };
        account
            .take_pasted(text)
            .then_some((account.number, account.password.0, account.server))
    };
    let whole = Some((
        "12345678".to_owned(),
        "x:y=z 1".to_owned(),
        "Broker-Demo".to_owned(),
    ));
    for text in [
        "Login: 12345678\nPassword: x:y=z 1\nServer: Broker-Demo",
        "Ciao!\r\n\r\nNumero conto: 12345678\r\npassword = x:y=z 1\r\nServer:Broker-Demo\r\n",
        "Tipo di conto: demo\n**Conto:** 12345678\n**Password:** x:y=z 1\n**Server:** Broker-Demo",
        "Account number:\n12345678\nPassword:\nx:y=z 1\nServer:\nBroker-Demo",
        "Login: 12345678\nInvestor password: other\nPassword: x:y=z 1\nServer: Broker-Demo",
    ] {
        assert_eq!(read(text), whole, "{text}");
    }
    let usual = read("Login: 12345678\nPassword: p").unwrap();
    assert_eq!(usual.2, USUAL_SERVER);
    assert_eq!(read("12345678"), None);
    assert_eq!(read("Password: p"), None);
}

#[test]
fn values_that_would_break_the_file_are_refused_and_the_password_is_not_shown() {
    assert_eq!(account().wrong(), None);
    let with = |change: &dyn Fn(&mut Account)| {
        let mut account = account();
        change(&mut account);
        account.wrong()
    };
    assert_eq!(with(&|a| a.number = "12a".into()), Some(Wrong::Number));
    assert_eq!(with(&|a| a.number = "1\n2".into()), Some(Wrong::Number));
    let broken = "x\nServer=other";
    assert_eq!(
        with(&|a| a.password = Secret(broken.into())),
        Some(Wrong::Password)
    );
    assert_eq!(with(&|a| a.server = "a\rb".into()), Some(Wrong::Server));
    assert_eq!(with(&|a| a.server = " ".into()), Some(Wrong::Server));
    assert!(!format!("{:?}", account()).contains("a b#1"));
}

#[test]
fn the_login_file_holds_the_account_and_goes_away() {
    let text = login_text(&account(), true);
    assert_eq!(
        text,
        "[Common]\nLogin=12345678\nPassword=a b#1\nServer=OANDATMS-MT5\nKeepPrivate=1\n\n\
         [StartUp]\nExpert=DegenViewFileBridge\nSymbol=EURUSD.pro\nPeriod=M1\n\n\
         [Charts]\nMaxBars=1000000\n"
    );
    assert!(!login_text(&account(), false).contains("[StartUp]"));
    let elsewhere = Account {
        server: "Broker-Demo".to_owned(),
        ..account()
    };
    assert!(login_text(&elsewhere, true).contains("Symbol=EURUSD\n"));

    let root = scratch("file");
    let file = LoginFile::write(&root, &text).unwrap();
    let path = root.join(LOGIN_FILE);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
    drop(file);
    assert!(!path.exists());
    let file = LoginFile::write(&root, "Password=è").unwrap();
    assert_eq!(std::fs::read(&path).unwrap(), utf16("Password=è"));
    drop(file);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn the_log_says_how_the_login_went() {
    let line = |text: &str| format!("RP\t0\t10:00:00.000\tNetwork\t{text}\r\n");
    let refused =
        line("'12345678': authorization on OANDATMS-MT5 failed (Invalid account)");
    let lost = line("'12345678': authorization on OANDATMS-MT5 failed (No connection)");
    let entered = line("'12345678': authorized on OANDATMS-MT5 through Access Point 1 (ping: 20 ms)");
    assert_eq!(login_said(&refused, "12345678"), Some(Login::Refused));
    assert_eq!(login_said(&lost, "12345678"), Some(Login::Failed));
    assert_eq!(login_said(&entered, "12345678"), Some(Login::In));
    assert_eq!(login_said(&(lost + &entered), "12345678"), Some(Login::In));
    // Another account's, whose number holds this one.
    assert_eq!(login_said(&entered, "1234567"), None);
    assert_eq!(login_said("", "12345678"), None);

    // Only what was added counts: yesterday's login is in the log too.
    let root = scratch("log");
    std::fs::create_dir_all(root.join("logs")).unwrap();
    let today = root.join("logs/20261223.log");
    std::fs::write(&today, utf16(&entered)).unwrap();
    let logs = Logs::from_now(&root);
    assert_eq!(logs.added(), "");
    std::fs::write(&today, utf16(&(entered + &refused))).unwrap();
    assert_eq!(login_said(&logs.added(), "12345678"), Some(Login::Refused));
    std::fs::write(root.join("logs/20261224.log"), utf16("midnight")).unwrap();
    assert!(logs.added().contains("midnight"));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn only_metaquotes_signature_will_do() {
    assert!(is_from_metaquotes("Valid\r\nMetaQuotes Ltd\r\n"));
    assert!(is_from_metaquotes("Valid\nMetaQuotes Software Corp.\n"));
    for said in [
        "",
        "Valid",
        "NotSigned\r\n",
        "HashMismatch\r\nMetaQuotes Ltd\r\n",
        "Valid\r\nNot MetaQuotes Ltd\r\n",
        "Valid\r\nMetaQuotesque Ltd\r\n",
    ] {
        assert!(!is_from_metaquotes(said), "{said}");
    }
    for server in ["OANDATMS-MT5", "Broker-Demo"] {
        let host = format!("https://{INSTALLER_HOST}/");
        assert!(installer_url(server).starts_with(&host));
    }
}

/// A computer of folders, whose clock moves when the steps wait.
struct Played {
    root: PathBuf,
    program: PathBuf,
    now: Cell<Duration>,
    running: Cell<bool>,
    ours: RefCell<Option<PathBuf>>,
    /// How the installer ends.
    installs: Result<(), Stop>,
    /// What the terminal writes in its log when it is opened with a login.
    log: &'static str,
    prices: Prices,
    /// As on the Mac: what it logs is on disk once it closes.
    keeps_log: bool,
    untold: RefCell<String>,
    /// How long after its start the bridge says that it is connected.
    connects_at: Option<Duration>,
    /// The terminal closes when it is asked to.
    listens: bool,
    /// The person closes the terminal this long after the start.
    closed_by_hand: Option<Duration>,
    /// They stop it this long after the start.
    stopped_at: Option<Duration>,
    opened: RefCell<Vec<String>>,
    said: RefCell<Vec<State>>,
}

const ENTERED: &str = "'12345678': authorized on OANDATMS-MT5 through Access Point 1";
const REFUSED: &str = "'12345678': authorization on OANDATMS-MT5 failed (Invalid account)";
const LOST: &str = "'12345678': authorization on OANDATMS-MT5 failed (No connection)";

impl Played {
    fn new(name: &str) -> Self {
        let root = scratch(name);
        Self {
            program: root.join("Programs/OANDA TMS MT5/terminal64.exe"),
            root,
            now: Cell::default(),
            running: Cell::new(false),
            ours: RefCell::default(),
            installs: Ok(()),
            log: ENTERED,
            prices: Prices::Flowing,
            keeps_log: false,
            untold: RefCell::default(),
            connects_at: None,
            listens: true,
            closed_by_hand: None,
            stopped_at: None,
            opened: RefCell::default(),
            said: RefCell::default(),
        }
    }

    /// With the terminal installed and started once.
    fn installed(name: &str) -> Self {
        let computer = Self::new(name);
        computer.put_program();
        computer.put_data();
        computer
    }

    fn data(&self) -> PathBuf {
        self.root.join("Terminal/A1")
    }

    fn put_program(&self) {
        std::fs::create_dir_all(self.program.parent().unwrap()).unwrap();
        std::fs::write(&self.program, "").unwrap();
    }

    fn put_data(&self) {
        std::fs::create_dir_all(self.data().join("MQL5")).unwrap();
        std::fs::create_dir_all(self.data().join("logs")).unwrap();
        let folder = self.program.parent().unwrap().to_str().unwrap();
        std::fs::write(self.data().join("origin.txt"), utf16(folder)).unwrap();
    }

    /// Writes on disk what the terminal logged.
    fn tell(&self) {
        let lines = self.untold.take();
        let file = self.data().join("logs/20261223.log");
        let mut log = std::fs::read(&file).unwrap_or_else(|_| utf16(""));
        log.extend(&utf16(&lines)[2..]);
        std::fs::write(file, log).unwrap();
    }

    fn connect(&self) -> Result<(), Stop> {
        let outcome = connect(self, &account(), &|state| {
            let mut said = self.said.borrow_mut();
            if said.last() != Some(&state) {
                said.push(state);
            }
        });
        // However it ends, the password is nowhere on disk.
        assert!(!self.data().join(LOGIN_FILE).exists());
        outcome
    }

    fn said(&self) -> Vec<State> {
        self.said.borrow().clone()
    }
}

impl Drop for Played {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Computer for Played {
    fn terminals(&self) -> Vec<Terminal> {
        terminals_in(&self.root.join("Terminal"), &self.root.join("Programs"))
    }

    fn is_running(&self, _: &Path) -> bool {
        if self.closed_by_hand.is_some_and(|at| self.now.get() >= at) {
            self.running.set(false);
        }
        self.running.get()
    }

    fn is_ours(&self, program: &Path) -> bool {
        self.ours.borrow().as_deref() == Some(program)
    }

    fn note_ours(&self, program: &Path) {
        *self.ours.borrow_mut() = Some(program.to_owned());
    }

    fn download(&self, url: &str, percent: &dyn Fn(u8)) -> Result<PathBuf, Stop> {
        assert!(url.ends_with("oandatms5setup.exe"));
        percent(50);
        Ok(self.root.join("setup.exe"))
    }

    fn install(&self, _: &Path) -> Result<(), Stop> {
        self.installs.inspect(|()| self.put_program())
    }

    fn open(&self, terminal: &Terminal, parameters: &str) {
        assert!(!self.running.get(), "opened twice");
        self.running.set(true);
        self.opened.borrow_mut().push(parameters.to_owned());
        if terminal.data.is_none() {
            self.put_data();
        }
        if parameters.contains("/config:") {
            let login = std::fs::read_to_string(self.data().join(LOGIN_FILE)).unwrap();
            assert!(login.contains("Password=a b#1\n"));
            assert!(self.data().join(BRIDGE_FILE).is_file());
            self.untold.borrow_mut().push_str(&format!("{}\r\n", self.log));
            if !self.keeps_log {
                self.tell();
            }
        }
    }

    fn close(&self, _: &Path) {
        if self.listens {
            self.running.set(false);
            self.tell();
        }
    }

    fn is_connected(&self, _: &Path, _: SystemTime) -> bool {
        self.connects_at.is_some_and(|at| self.now.get() >= at)
    }

    fn keeps_log_to_itself(&self) -> bool {
        self.keeps_log
    }

    fn login_waits(&self) -> &[Duration] {
        const WAITS: [Duration; 2] = [Duration::from_secs(100), Duration::from_secs(180)];
        &WAITS[..if self.keeps_log { 2 } else { 1 }]
    }

    fn prices(&self, _: SystemTime) -> Prices {
        assert!(!self.data().join(LOGIN_FILE).exists(), "still there");
        self.prices
    }

    fn elapsed(&self) -> Duration {
        self.now.get()
    }

    fn pause(&self, moment: Duration) -> Result<(), Stop> {
        self.now.set(self.now.get() + moment);
        if self.stopped_at.is_some_and(|at| self.now.get() >= at) {
            return Err(Stop::Asked);
        }
        Ok(())
    }
}

#[test]
fn from_nothing_to_prices() {
    let computer = Played::new("nothing");
    assert_eq!(computer.connect(), Ok(()));
    assert_eq!(
        computer.said(),
        [
            State::Downloading(0),
            State::Downloading(50),
            State::Installing,
            State::WaitingForTerminal,
            State::LoggingIn,
            State::WaitingForPrices,
        ]
    );
    // Once to make its folder, and once to log in.
    let opened = computer.opened.borrow();
    assert_eq!(opened.len(), 2);
    assert_eq!(opened[0], "");
    assert!(opened[1].starts_with("/config:\""), "{opened:?}");
    assert!(opened[1].ends_with("config\\ombra-login.ini\""), "{opened:?}");
}

#[test]
fn a_wrong_password_is_said_and_can_be_typed_again() {
    let mut computer = Played::installed("wrong");
    computer.log = REFUSED;
    assert_eq!(computer.connect(), Err(Reason::WrongAccount.into()));
    assert_eq!(computer.said(), [State::LoggingIn]);
    // The terminal it opened is closed by itself for the second try.
    computer.log = ENTERED;
    assert_eq!(computer.connect(), Ok(()));
    assert!(!computer.said().contains(&State::WaitingForClose));
}

#[test]
fn what_goes_wrong_has_its_own_reason() {
    let failing = |name: &str, change: &dyn Fn(&mut Played)| {
        let mut computer = Played::installed(name);
        change(&mut computer);
        computer.connect().unwrap_err()
    };
    assert_eq!(failing("lost", &|c| c.log = LOST), Reason::NoConnection.into());
    assert_eq!(failing("mute", &|c| c.log = ""), Reason::NoAnswer.into());
    let prices = |prices| move |computer: &mut Played| computer.prices = prices;
    assert_eq!(failing("none", &prices(Prices::None)), Reason::NoPrices.into());
    assert_eq!(
        failing("empty", &prices(Prices::Connected)),
        Reason::NoSymbols.into()
    );
    assert_eq!(
        failing("stop", &|computer| {
            computer.log = "";
            computer.stopped_at = Some(Duration::from_secs(10));
        }),
        Stop::Asked
    );
    let mut computer = Played::new("refused");
    computer.installs = Err(Reason::PermissionRefused.into());
    assert_eq!(computer.connect(), Err(Reason::PermissionRefused.into()));
    assert!(computer.opened.borrow().is_empty());
}

#[test]
fn a_terminal_the_person_opened_is_theirs_to_close() {
    let mut computer = Played::installed("theirs");
    computer.running.set(true);
    computer.closed_by_hand = Some(Duration::from_secs(30));
    assert_eq!(computer.connect(), Ok(()));
    assert_eq!(computer.said()[0], State::WaitingForClose);

    let computer = Played::installed("open");
    computer.running.set(true);
    assert_eq!(computer.connect(), Err(Reason::StillOpen.into()));
    assert!(computer.opened.borrow().is_empty());

    // One opened here that does not listen is asked of them too.
    let mut computer = Played::installed("deaf");
    computer.running.set(true);
    computer.listens = false;
    computer.note_ours(&computer.program);
    computer.closed_by_hand = Some(Duration::from_secs(60));
    assert_eq!(computer.connect(), Ok(()));
    assert!(computer.said().contains(&State::WaitingForClose));
}

#[test]
fn another_brokers_terminal_does_not_know_oandas_server() {
    let root = scratch("brokers");
    let programs = root.join("Programs");
    for name in ["MetaTrader 5", "OANDA TMS MT5 Terminal"] {
        std::fs::create_dir_all(programs.join(name)).unwrap();
        std::fs::write(programs.join(name).join("terminal64.exe"), "").unwrap();
    }
    let all = terminals_in(&root.join("Terminal"), &programs);
    assert_eq!(all.len(), 2);
    let none = |_: &Path| false;
    let oanda = chosen(&all, "oandatms-MT5", &none).unwrap();
    assert!(oanda.program.starts_with(programs.join("OANDA TMS MT5 Terminal")));
    let other: Vec<Terminal> = all
        .iter()
        .filter(|terminal| *terminal != oanda)
        .cloned()
        .collect();
    assert_eq!(chosen(&other, USUAL_SERVER, &none), None);
    assert!(chosen(&other, USUAL_SERVER, &|_| true).is_some());
    assert!(chosen(&other, "MetaQuotes-Demo", &none).is_some());

    // Nothing was logged in to: there is something to set up, until there is.
    assert!(!all.iter().any(Terminal::is_in_use));
    let accounts = programs.join("MetaTrader 5").join(ACCOUNTS);
    std::fs::create_dir_all(accounts.parent().unwrap()).unwrap();
    std::fs::write(accounts, "x").unwrap();
    let now = terminals_in(&root.join("Terminal"), &programs);
    let used: Vec<&Terminal> = now.iter().filter(|terminal| terminal.is_in_use()).collect();
    assert_eq!(used.len(), 1);
    assert!(used[0].is_portable);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_terminal_that_logs_only_when_it_closes_is_understood() {
    let quiet = |name: &str, log: &'static str| {
        let mut computer = Played::installed(name);
        computer.keeps_log = true;
        computer.log = log;
        computer
    };
    // Logged in, and nothing says so before it is closed: it is opened again, for good.
    let computer = quiet("silent-in", ENTERED);
    assert_eq!(computer.connect(), Ok(()));
    assert_eq!(computer.opened.borrow().len(), 2);
    assert!(computer.running.get());
    // The bridge says so first: it stays open.
    let mut computer = quiet("bridge-in", "");
    computer.connects_at = Some(Duration::from_secs(20));
    assert_eq!(computer.connect(), Ok(()));
    assert_eq!(computer.opened.borrow().len(), 1);
    assert!(computer.now.get() < Duration::from_secs(60));
    // Refused: said after the first try.
    let computer = quiet("silent-out", REFUSED);
    assert_eq!(computer.connect(), Err(Reason::WrongAccount.into()));
    assert_eq!(computer.opened.borrow().len(), 1);
    // No network, and nothing at all: tried twice.
    let computer = quiet("silent-lost", LOST);
    assert_eq!(computer.connect(), Err(Reason::NoConnection.into()));
    assert_eq!(computer.opened.borrow().len(), 2);
    assert_eq!(quiet("silent", "").connect(), Err(Reason::NoAnswer.into()));
}

#[test]
fn what_a_terminal_says_without_a_network_is_no_refusal() {
    let log = "JI\t2\t01:51:44.177\tNetwork\t'10000001': no connection to OANDATMS-MT5";
    assert_eq!(login_said(log, "10000001"), Some(Login::Failed));
    let log = format!(
        "{log}\nIM\t2\t01:51:44.295\tNetwork\t'10000001': authorization on OANDATMS-MT5 failed (Invalid account)"
    );
    assert_eq!(login_said(&log, "10000001"), Some(Login::Refused));
}

#[test]
fn the_brokers_own_terminal_comes_first_even_when_another_was_opened_here() {
    let root = scratch("first");
    let programs = root.join("Programs");
    let all: Vec<Terminal> = ["OANDA TMS MT5 Terminal", "MetaTrader 5"]
        .into_iter()
        .map(|name| Terminal {
            program: programs.join(name).join("terminal64.exe"),
            data: Some(programs.join(name)),
            is_portable: true,
        })
        .collect();
    for order in [[0, 1], [1, 0]] {
        let all = order.map(|index| all[index].clone());
        let found = chosen(&all, USUAL_SERVER, &|_| true).unwrap();
        assert!(found.program.to_string_lossy().contains("OANDA"));
    }
}

#[test]
fn what_the_terminal_said_is_kept_without_its_account() {
    let root = scratch("said");
    std::fs::create_dir_all(root.join("logs")).unwrap();
    let log = "A\t'62800000': no connection to X\nB\t'62800000': login performed from 1.2.3.4\nC\tstarted";
    std::fs::write(root.join("logs/20261231.log"), utf16(log)).unwrap();
    std::fs::write(root.join("logs/metaeditor.log"), utf16("no")).unwrap();
    let said = last_said(&root);
    assert!(said.contains("'#': no connection to X") && said.ends_with("started"), "{said}");
    assert!(!said.contains("6280") && !said.contains("1.2.3"));
    std::fs::remove_dir_all(root).unwrap();
}
