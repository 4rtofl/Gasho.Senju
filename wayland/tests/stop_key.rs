// SPDX-FileCopyrightText: 2026 4rtofl
//
// SPDX-License-Identifier: MPL-2.0

//! The stop key when the portals go down and are started again (4rtofl/Gasho.Epic#1646, 4rtofl/Gasho.Epic#1658), on a
//! session bus of the test's own (dbus-daemon) with a portal and the parts behind it that run in the test. It needs no
//! desktop, and so stands in for Hyprland's too, which no test of senju/tests/wayland.rs has.
#![cfg(target_os = "linux")]

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ashpd::zbus::message::{Message, Type};
use ashpd::zbus::wire::{ObjectPath, OwnedObjectPath, OwnedVariant, Variant};
use ashpd::zbus::{self, Connection, MessageStream, connection};
use futures_util::StreamExt;
use gasho_senju_wayland::bus::Portals;
use gasho_senju_wayland::{APP_ID, stop_key};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
/// The part behind the portal that has the shortcuts, and one that has none of them.
const PART: &str = "org.freedesktop.impl.portal.desktop.hyprland";
const OTHER_PART: &str = "org.freedesktop.impl.portal.desktop.gtk";
const TRIGGER: &str = "CTRL+ALT+SHIFT+s";
const KEYS: &str = "Ctrl+Alt+Shift+S";
/// How long the test waits for what comes within a second or two.
const WAIT: Duration = Duration::from_secs(10);

/// A session bus. It ends when this is dropped.
struct Bus {
    daemon: Child,
    address: String,
    /// Where its files are.
    dir: PathBuf,
}

impl Bus {
    /// A bus that can start no service.
    fn start() -> Bus {
        Bus::with_services(false)
    }

    /// `portal`: the bus can start the portal. The test is what then starts it (`until_told_to_start_the_portal`).
    fn with_services(portal: bool) -> Bus {
        static NTH: AtomicU32 = AtomicU32::new(0);
        let nth = NTH.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("gasho-senju-bus-{}-{nth}", std::process::id()));
        let services = dir.join("services");
        std::fs::create_dir_all(&services).unwrap();
        if portal {
            // The bus waits for the name after the program ended well.
            let told = dir.join("told");
            std::fs::write(
                services.join(format!("{PORTAL}.service")),
                format!(
                    "[D-BUS Service]\nName={PORTAL}\nExec=/usr/bin/touch {}\n",
                    told.display()
                ),
            )
            .unwrap();
        }
        let config = dir.join("bus.conf");
        std::fs::write(
            &config,
            format!(
                r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir={}</listen>
  <servicedir>{}</servicedir>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#,
                std::env::temp_dir().display(),
                services.display()
            ),
        )
        .unwrap();
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", config.display()))
            .args(["--nofork", "--nopidfile", "--print-address"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon (Debian's and Ubuntu's package dbus)");
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().unwrap())
            .read_line(&mut address)
            .unwrap();
        let address = address.trim().to_string();
        assert!(!address.is_empty(), "dbus-daemon did not start");
        Bus { daemon, address, dir }
    }

    /// Waits until the bus is told to start the portal.
    async fn until_told_to_start_the_portal(&self) {
        let end = Instant::now() + WAIT;
        while !self.dir.join("told").exists() {
            assert!(Instant::now() < end, "nobody has the bus start the portal");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    async fn connect(&self) -> Connection {
        connection::Builder::address(self.address.as_str())
            .build()
            .await
            .unwrap()
    }
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// A session as the part behind the portal has it.
struct Behind {
    session: String,
    /// The part says that the stop key is the session's.
    bound: bool,
    /// It is: pressed, it is told to this session.
    has: bool,
}

/// Among the answers to the question for the stop key: none, until `Desktop::answer_now`.
const NOT_YET: u32 = 3;

/// What the portal and the part behind it know. Each loses its own as it goes down.
#[derive(Default)]
struct Desk {
    /// The portal's: those who said their app ID, and its sessions with whose they are.
    apps: HashSet<String>,
    sessions: HashMap<String, String>,
    /// The part's.
    behind: Vec<Behind>,
    /// How many times the stop key was asked for.
    asked: usize,
    /// What the desktop answers when it is asked: 0 it is given, 1 the person said no, 2 it failed (GNOME's: or the
    /// person said no), or NOT_YET.
    answer: u32,
    /// The question that is not answered yet: whose it is, and the path of its request.
    open: Option<(String, String)>,
}

type Options = HashMap<String, OwnedVariant>;
type Results = HashMap<&'static str, Variant<'static>>;

/// What a call is answered.
enum Answer {
    Error,
    Empty,
    /// The property asked for, and all of them: each interface's version.
    Version,
    Versions,
    /// The request's Response comes after, on the request's own path.
    Response {
        handle_token: String,
        code: u32,
        results: Results,
    },
}

fn text(options: &Options, name: &str) -> String {
    options[name].downcast_ref::<&str>().unwrap().to_string()
}

/// The caller as the paths of its requests and sessions have it.
fn in_paths(caller: &str) -> String {
    caller.trim_start_matches(':').replace('.', "_")
}

/// Where the Response to a request comes.
fn request_path(caller: &str, handle_token: &str) -> String {
    format!("{PATH}/request/{}/{handle_token}", in_paths(caller))
}

/// The shortcuts as a Response has them.
fn shortcuts(bound: bool) -> Results {
    let mut list = Vec::new();
    if bound {
        let about = HashMap::from([
            ("description", Variant::from("the stop key")),
            ("trigger_description", Variant::from(KEYS)),
        ]);
        list.push(("stop", about));
    }
    HashMap::from([("shortcuts", Variant::from(list))])
}

/// The portal (xdg-desktop-portal).
fn portal(call: &Message, desk: &mut Desk) -> Answer {
    let header = call.header();
    let caller = header.sender().unwrap().to_string();
    let path = header.path().unwrap().to_string();
    let member = header.member().unwrap().to_string();
    let body = call.body();
    match member.as_str() {
        "Get" => Answer::Version,
        "GetAll" => Answer::Versions,
        "Register" => {
            desk.apps.insert(caller);
            Answer::Empty
        }
        "CreateSession" => {
            // The desktop's question names the app by its app ID: it is said before anything is asked for.
            if !desk.apps.contains(&caller) {
                return Answer::Error;
            }
            let options: Options = body.deserialize().unwrap();
            let session = format!(
                "{PATH}/session/{}/{}",
                in_paths(&caller),
                text(&options, "session_handle_token")
            );
            desk.sessions.insert(session.clone(), caller);
            desk.behind.push(Behind {
                session: session.clone(),
                bound: false,
                has: false,
            });
            Answer::Response {
                handle_token: text(&options, "handle_token"),
                code: 0,
                results: HashMap::from([("session_handle", Variant::from(session))]),
            }
        }
        "ListShortcuts" => {
            let (session, options): (OwnedObjectPath, Options) = body.deserialize().unwrap();
            if !desk.sessions.contains_key(session.as_str()) {
                return Answer::Error;
            }
            let behind = desk.behind.iter().find(|b| b.session == session.as_str());
            Answer::Response {
                handle_token: text(&options, "handle_token"),
                // A part that was started again does not know the session.
                code: if behind.is_some() { 0 } else { 2 },
                results: shortcuts(behind.is_some_and(|b| b.bound)),
            }
        }
        "BindShortcuts" => {
            let (session, _, _, options): (OwnedObjectPath, Vec<(String, Options)>, String, Options) =
                body.deserialize().unwrap();
            if !desk.sessions.contains_key(session.as_str()) {
                return Answer::Error;
            }
            desk.asked += 1;
            // As GNOME's part does: it says that the keys are the session's though another one still has them.
            let free = !desk.behind.iter().any(|b| b.has);
            if desk.answer == 0
                && let Some(b) = desk.behind.iter_mut().find(|b| b.session == session.as_str())
            {
                b.bound = true;
                b.has = free;
            }
            let handle_token = text(&options, "handle_token");
            if desk.answer == NOT_YET {
                desk.open = Some((caller.clone(), request_path(&caller, &handle_token)));
            }
            Answer::Response {
                handle_token,
                code: desk.answer,
                results: shortcuts(desk.answer == 0),
            }
        }
        "Close" if desk.sessions.remove(&path).is_some() => {
            desk.behind.retain(|b| b.session != path);
            Answer::Empty
        }
        _ => Answer::Error,
    }
}

/// The part behind the portal that has the shortcuts.
fn part(call: &Message, desk: &mut Desk) -> Answer {
    let header = call.header();
    let path = header.path().unwrap().to_string();
    let before = desk.behind.len();
    if header.member().unwrap().as_str() == "Close" {
        desk.behind.retain(|b| b.session != path);
    }
    if desk.behind.len() < before {
        Answer::Empty
    } else {
        Answer::Error
    }
}

fn other_part(_: &Message, _: &mut Desk) -> Answer {
    Answer::Error
}

/// Starts a program that has `name` on the bus and answers its calls, until its connection is closed.
async fn start(
    bus: &Bus,
    name: &'static str,
    desk: &Arc<Mutex<Desk>>,
    answer: fn(&Message, &mut Desk) -> Answer,
) -> Connection {
    let conn = bus.connect().await;
    let mut calls = MessageStream::from(&conn);
    let (me, desk) = (conn.clone(), desk.clone());
    tokio::spawn(async move {
        while let Some(Ok(call)) = calls.next().await {
            if call.message_type() != Type::MethodCall {
                continue;
            }
            let got = answer(&call, &mut desk.lock().unwrap());
            let header = call.header();
            let sent = match got {
                Answer::Error => {
                    me.reply_error(&header, "org.freedesktop.DBus.Error.AccessDenied", &"no such session")
                        .await
                }
                Answer::Empty => me.reply(&header, &()).await,
                Answer::Version => me.reply(&header, &Variant::from(2u32)).await,
                Answer::Versions => {
                    me.reply(&header, &HashMap::from([("version", Variant::from(2u32))]))
                        .await
                }
                Answer::Response {
                    handle_token,
                    code,
                    results,
                } => {
                    let caller = header.sender().unwrap().to_string();
                    let request = request_path(&caller, &handle_token);
                    let _ = me
                        .reply(&header, &ObjectPath::try_from(request.as_str()).unwrap())
                        .await;
                    if code == NOT_YET {
                        continue;
                    }
                    respond(&me, &caller, &request, code, results).await
                }
            };
            if sent.is_err() {
                return;
            }
        }
    });
    conn.request_name(name).await.unwrap();
    conn
}

/// The Response to a request.
async fn respond(portal: &Connection, caller: &str, request: &str, code: u32, results: Results) -> zbus::Result<()> {
    portal
        .emit_signal(
            Some(caller),
            request,
            "org.freedesktop.portal.Request",
            "Response",
            &(code, results),
        )
        .await
}

/// The portal with the parts behind it, and gasho-senju's stop key there.
struct Desktop {
    bus: Bus,
    desk: Arc<Mutex<Desk>>,
    portal: Connection,
    part: Connection,
    /// Each answer to asking for the stop key: what the desktop says its keys are, or why there is none.
    given: UnboundedReceiver<Result<String, String>>,
    pressed: UnboundedReceiver<()>,
}

impl Desktop {
    async fn start(answer: u32) -> Desktop {
        Desktop::on(Bus::start(), answer).await
    }

    async fn on(bus: Bus, answer: u32) -> Desktop {
        let desk = Arc::new(Mutex::new(Desk {
            answer,
            ..Desk::default()
        }));
        let portal = start(&bus, PORTAL, &desk, portal).await;
        let part = start(&bus, PART, &desk, part).await;
        let portals = Portals::open(Some(&bus.address), APP_ID).await.unwrap();
        let (tell_given, given) = unbounded_channel();
        let (tell_pressed, pressed) = unbounded_channel();
        tokio::spawn(async move {
            stop_key::keep(
                &portals,
                TRIGGER,
                |got| tell_given.send(got).unwrap(),
                || tell_pressed.send(()).unwrap(),
            )
            .await;
        });
        Desktop {
            bus,
            desk,
            portal,
            part,
            given,
            pressed,
        }
    }

    async fn end_the_portal(&self) {
        self.portal.clone().close().await.unwrap();
        let mut desk = self.desk.lock().unwrap();
        desk.apps.clear();
        desk.sessions.clear();
    }

    async fn start_the_portal(&mut self) {
        self.portal = start(&self.bus, PORTAL, &self.desk, portal).await;
    }

    async fn start_the_portal_again(&mut self) {
        self.end_the_portal().await;
        self.start_the_portal().await;
    }

    async fn end_the_part(&self) {
        self.part.clone().close().await.unwrap();
        self.desk.lock().unwrap().behind.clear();
    }

    async fn start_the_part(&mut self) {
        self.part = start(&self.bus, PART, &self.desk, part).await;
    }

    async fn start_the_part_again(&mut self) {
        self.end_the_part().await;
        self.start_the_part().await;
    }

    /// Waits until the desktop asks the person for the stop key, and has no answer yet.
    async fn until_asking(&self) {
        let end = Instant::now() + WAIT;
        while self.desk.lock().unwrap().open.is_none() {
            assert!(Instant::now() < end, "the stop key is not asked for");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// The question that had no answer yet gets one that gives no stop key.
    async fn answer_now(&self, code: u32) {
        let open = self.desk.lock().unwrap().open.take();
        let (caller, request) = open.expect("the stop key is asked for");
        respond(&self.portal, &caller, &request, code, shortcuts(false))
            .await
            .unwrap();
    }

    /// The next answer to asking for the stop key.
    async fn given(&mut self) -> Result<String, String> {
        tokio::time::timeout(WAIT, self.given.recv())
            .await
            .expect("the stop key is asked for")
            .unwrap()
    }

    fn asked(&self) -> usize {
        self.desk.lock().unwrap().asked
    }

    /// The person presses the stop key: how often gasho-senju hears it.
    async fn press(&mut self) -> usize {
        let whose = {
            let desk = self.desk.lock().unwrap();
            let has = desk.behind.iter().find(|b| b.has).map(|b| b.session.clone());
            has.and_then(|session| Some((desk.sessions.get(&session)?.clone(), session)))
        };
        // The portal tells no one of a session that it does not know.
        let Some((whose, session)) = whose else { return 0 };
        self.portal
            .emit_signal(
                Some(whose.as_str()),
                PATH,
                "org.freedesktop.portal.GlobalShortcuts",
                "Activated",
                &(ObjectPath::try_from(session).unwrap(), "stop", 0u64, Results::new()),
            )
            .await
            .unwrap();
        settled().await;
        let mut heard = 0;
        while self.pressed.try_recv().is_ok() {
            heard += 1;
        }
        heard
    }
}

/// Long enough for what gasho-senju does on its own to be done.
async fn settled() {
    tokio::time::sleep(Duration::from_millis(500)).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn when_the_part_behind_the_portal_is_started_again_the_stop_key_is_asked_for_again() {
    let mut desktop = Desktop::start(0).await;
    assert_eq!(desktop.given().await, Ok(KEYS.to_string()));
    settled().await;
    assert_eq!(desktop.press().await, 1);

    desktop.start_the_part_again().await;
    assert_eq!(desktop.given().await, Ok(KEYS.to_string()));
    settled().await;
    assert_eq!(desktop.asked(), 2);
    assert_eq!(desktop.press().await, 1, "one press stops it once");
}

#[tokio::test(flavor = "multi_thread")]
async fn when_the_portal_itself_is_started_again_the_stop_key_is_asked_for_again() {
    let mut desktop = Desktop::start(0).await;
    assert_eq!(desktop.given().await, Ok(KEYS.to_string()));

    // The part behind it goes on, with the keys still the session's from before.
    desktop.start_the_portal_again().await;
    assert_eq!(desktop.given().await, Ok(KEYS.to_string()));
    settled().await;
    assert_eq!(desktop.asked(), 2);
    assert_eq!(desktop.press().await, 1, "one press stops it once");
    assert_eq!(desktop.desk.lock().unwrap().behind.len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_portal_that_went_down_is_started_and_the_stop_key_is_asked_for_again() {
    let mut desktop = Desktop::on(Bus::with_services(true), 0).await;
    assert_eq!(desktop.given().await, Ok(KEYS.to_string()));

    // Nothing else calls the portal, which would start it.
    desktop.end_the_portal().await;
    desktop.bus.until_told_to_start_the_portal().await;
    desktop.start_the_portal().await;
    assert_eq!(desktop.given().await, Ok(KEYS.to_string()));
    settled().await;
    assert_eq!(desktop.asked(), 2);
    assert_eq!(desktop.press().await, 1, "one press stops it once");
}

#[tokio::test(flavor = "multi_thread")]
async fn without_a_portal_that_can_be_started_it_is_said_why_there_is_no_stop_key_until_one_is_there() {
    let mut desktop = Desktop::start(0).await;
    assert_eq!(desktop.given().await, Ok(KEYS.to_string()));

    desktop.end_the_portal().await;
    let why = desktop.given().await.unwrap_err();
    assert!(why.contains("cannot be started"), "{why}");

    desktop.start_the_portal().await;
    assert_eq!(desktop.given().await, Ok(KEYS.to_string()));
    settled().await;
    assert_eq!(desktop.press().await, 1, "one press stops it once");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_question_that_went_down_with_the_portal_is_not_waited_for() {
    let mut desktop = Desktop::start(NOT_YET).await;
    desktop.until_asking().await;
    desktop.end_the_portal().await;
    let why = desktop.given().await.unwrap_err();
    assert!(why.contains("cannot be started"), "{why}");
}

#[tokio::test(flavor = "multi_thread")]
async fn while_the_desktop_has_the_stop_key_it_is_asked_for_only_once() {
    let mut desktop = Desktop::start(0).await;
    assert_eq!(desktop.given().await, Ok(KEYS.to_string()));

    // Another part comes, and is started again: the one with the keys goes on.
    let other = start(&desktop.bus, OTHER_PART, &desktop.desk, other_part).await;
    settled().await;
    other.close().await.unwrap();
    let _other = start(&desktop.bus, OTHER_PART, &desktop.desk, other_part).await;
    settled().await;
    assert_eq!(desktop.asked(), 1);
    assert_eq!(desktop.press().await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_stop_key_that_is_not_given_again_is_said_and_asked_for_the_next_time() {
    let mut desktop = Desktop::start(0).await;
    assert_eq!(desktop.given().await, Ok(KEYS.to_string()));

    desktop.desk.lock().unwrap().answer = 2;
    desktop.start_the_part_again().await;
    let why = desktop.given().await.unwrap_err();
    assert!(why.contains("BindShortcuts"), "{why}");

    desktop.desk.lock().unwrap().answer = 0;
    desktop.start_the_part_again().await;
    assert_eq!(desktop.given().await, Ok(KEYS.to_string()));
    settled().await;
    assert_eq!(desktop.press().await, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_person_who_said_no_is_not_asked_again() {
    // GNOME's portal answers 2 when the person closes its dialog.
    for no in [1, 2] {
        let mut desktop = Desktop::start(no).await;
        let why = desktop.given().await.unwrap_err();
        assert!(why.contains("the person did not let"), "{no}: {why}");

        desktop.start_the_part_again().await;
        settled().await;
        desktop.start_the_portal_again().await;
        settled().await;
        assert_eq!(desktop.asked(), 1, "{no}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn an_answer_that_comes_as_the_part_behind_the_portal_goes_down_is_not_the_persons() {
    // Whether the part is there again before the answer comes.
    for (code, there_again) in [(1, false), (2, false), (1, true), (2, true)] {
        let mut desktop = Desktop::start(NOT_YET).await;
        desktop.until_asking().await;
        desktop.desk.lock().unwrap().answer = 0;
        desktop.end_the_part().await;
        if there_again {
            desktop.start_the_part().await;
        }
        desktop.answer_now(code).await;
        let why = desktop.given().await.unwrap_err();
        assert!(!why.contains("the person did not let"), "{code}: {why}");

        if !there_again {
            desktop.start_the_part().await;
        }
        assert_eq!(desktop.given().await, Ok(KEYS.to_string()), "{code}");
        settled().await;
        assert_eq!(desktop.asked(), 2, "{code}");
        assert_eq!(desktop.press().await, 1, "one press stops it once");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn on_kde_a_screen_saver_of_gnome_that_never_answers_is_not_waited_for() {
    let bus = Bus::start();
    let gnome = bus.connect().await;
    gnome.request_name("org.gnome.ScreenSaver").await.unwrap();
    let conn = bus.connect().await;
    let locked = gasho_senju_wayland::portal::locked(&conn, true);
    assert_eq!(tokio::time::timeout(Duration::from_secs(5), locked).await, Ok(false));
}
