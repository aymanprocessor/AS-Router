mod fake;

use std::net::TcpListener;
use std::time::Duration;

use fake::{Behavior, Fake, PASSWORD, USER};
use router_mac::guard::Verdict;
use router_mac::mac::Mac;
use router_mac::router::{Change, Mode, Router, RouterError, State, parse_address};
use router_mac::worker::{Reply, Request, Worker};

const FIRST: &str = "02000000000A";
const SECOND: &str = "02000000000B";

fn mac(text: &str) -> Mac {
    text.parse().unwrap()
}

fn connect(fake: &Fake, password: &str) -> Router {
    let mut router = Router::new(fake.address, USER, password).unwrap();
    router.check_delay = Duration::from_millis(1);
    router
}

fn start(behavior: Behavior) -> (Fake, Router) {
    let fake = Fake::start(0, behavior, 2, &[FIRST]);
    let router = connect(&fake, PASSWORD);
    (fake, router)
}

#[test]
fn reads_the_state() {
    let (_, router) = start(Behavior::Normal);
    let state = state(&router).unwrap();
    assert_eq!(state.mode, Mode::DenyListed);
    assert_eq!(state.list, [mac(FIRST)]);
    let devices: Vec<_> = state
        .devices
        .iter()
        .map(|device| (&*device.name, &*device.ip, device.is_wireless))
        .collect();
    assert_eq!(
        devices,
        [
            ("هاتف سارة", "192.168.1.20", true),
            ("Living & TV", "192.168.1.21", true),
            ("Desktop", "192.168.1.22", false),
        ]
    );
}

#[test]
fn adds_and_removes() {
    let (fake, router) = start(Behavior::Normal);
    assert_eq!(
        add(&router, mac(SECOND)).unwrap().list,
        [mac(FIRST), mac(SECOND)]
    );
    // Only the wanted one of two.
    assert_eq!(remove(&router, mac(FIRST)).unwrap().list, [mac(SECOND)]);
    let posts = &fake.inner().posts;
    assert!(
        posts[0].contains("mac=02000000000B&addFilterMac=Add"),
        "{}",
        posts[0]
    );
    // The other buttons of the page are not pressed.
    assert!(!posts[0].contains("setFilterMode"), "{}", posts[0]);
    assert!(!posts[1].contains("deleteAll"), "{}", posts[1]);
}

#[test]
fn changes_the_mode() {
    let (fake, router) = start(Behavior::Normal);
    assert_eq!(
        set_mode(&router, Mode::AllowListed).unwrap().mode,
        Mode::AllowListed
    );
    assert_eq!(set_mode(&router, Mode::Off).unwrap().mode, Mode::Off);
    // Already so.
    set_mode(&router, Mode::Off).unwrap();
    assert_eq!(fake.inner().posts.len(), 2);
}

#[test]
fn duplicate_is_refused() {
    let (fake, router) = start(Behavior::Normal);
    assert!(matches!(
        add(&router, mac(FIRST)),
        Err(RouterError::Refused(_))
    ));
    assert!(fake.inner().posts.is_empty());
}

#[test]
fn nothing_is_added_while_the_list_is_off() {
    let fake = Fake::start(0, Behavior::Normal, 0, &[]);
    let router = connect(&fake, PASSWORD);
    assert!(matches!(
        add(&router, mac(FIRST)),
        Err(RouterError::Refused(_))
    ));
    assert!(fake.inner().posts.is_empty());
}

#[test]
fn adding_while_off_can_be_tried() {
    for (behavior, takes_it) in [(Behavior::AddsWhileOff, true), (Behavior::Normal, false)] {
        let fake = Fake::start(0, behavior, 0, &[SECOND]);
        let mut router = connect(&fake, PASSWORD);
        router.adds_while_off = true;
        let result = add(&router, mac(FIRST));
        if takes_it {
            assert_eq!(result.unwrap().list, [mac(SECOND), mac(FIRST)]);
        } else {
            assert_eq!(result, Err(RouterError::NotConfirmed));
        }
        // It was sent once, and the list is still off.
        assert_eq!(fake.inner().posts.len(), 1);
        assert_eq!(fake.inner().mode, 0);
    }
}

#[test]
fn wrong_password() {
    let fake = Fake::start(0, Behavior::Normal, 0, &[]);
    let router = connect(&fake, "wrong");
    assert_eq!(state(&router), Err(RouterError::WrongPassword));
}

#[test]
fn silent_failure_is_not_success() {
    let (_, router) = start(Behavior::IgnoreChanges);
    assert_eq!(add(&router, mac(SECOND)), Err(RouterError::NotConfirmed));
    assert_eq!(remove(&router, mac(FIRST)), Err(RouterError::NotConfirmed));
    assert_eq!(set_mode(&router, Mode::Off), Err(RouterError::NotConfirmed));
}

#[test]
fn lost_connection_after_post() {
    let (fake, router) = start(Behavior::DropChanges);
    assert_eq!(add(&router, mac(SECOND)), Err(RouterError::NotConfirmed));
    assert_eq!(fake.inner().posts.len(), 1);
}

#[test]
fn expired_login_is_not_retried() {
    let (fake, router) = start(Behavior::LogOutOnChange);
    assert_eq!(add(&router, mac(SECOND)), Err(RouterError::LoggedOut));
    assert_eq!(fake.inner().posts.len(), 1);
}

#[test]
fn strange_page_sends_nothing() {
    let (fake, router) = start(Behavior::StrangePage);
    assert_eq!(state(&router), Err(RouterError::UnexpectedPage));
    assert_eq!(add(&router, mac(SECOND)), Err(RouterError::UnexpectedPage));
    assert!(fake.inner().posts.is_empty());
}

#[test]
fn missing_router_is_unreachable() {
    // A free port, on which nothing answers.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let address = parse_address(&format!("127.0.0.1:{port}")).unwrap();
    let router = Router::new(address, USER, PASSWORD).unwrap();
    assert_eq!(state(&router), Err(RouterError::Unreachable));
}

#[test]
fn only_home_addresses_are_accepted() {
    assert_eq!(
        parse_address(" 192.168.1.1 ").unwrap().to_string(),
        "192.168.1.1:80"
    );
    assert_eq!(parse_address("10.0.0.1:8080").unwrap().port(), 8080);
    for text in [
        "8.8.8.8",
        "8.8.8.8:80",
        "example.com",
        "",
        "http://192.168.1.1",
    ] {
        assert!(
            matches!(parse_address(text), Err(RouterError::Refused(_))),
            "{text}"
        );
    }
    let public = "8.8.8.8:80".parse().unwrap();
    assert!(Router::new(public, USER, PASSWORD).is_err());
}

/// Another person changes the router after the program has read it.
#[test]
fn guard_uses_the_state_of_the_router_now() {
    let fake = Fake::start(0, Behavior::Normal, 0, &[FIRST]);
    let worker = Worker::start_with(|| {}, || Ok(vec![mac(FIRST)]));
    worker.send(login(&fake));
    assert!(matches!(worker.replies.recv().unwrap(), Reply::Done(_)));
    fake.inner().mode = 1;
    // Seen as off, so the window would allow it. Now it cuts this computer off.
    for seen in [Mode::Off, Mode::AllowListed] {
        worker.send(Request::Change {
            change: Change::Remove(mac(FIRST)),
            seen,
            approved: Some(Vec::new()),
        });
        match worker.replies.recv().unwrap() {
            Reply::ModeChanged(state) if seen == Mode::Off => {
                assert_eq!(state.mode, Mode::AllowListed)
            }
            Reply::Ask(_, Verdict::Blocked(_)) if seen == Mode::AllowListed => {}
            reply => panic!("{reply:?}"),
        }
    }
    assert!(fake.inner().posts.is_empty());
}

#[test]
fn only_approved_devices_lose_the_wifi() {
    let fake = Fake::start(0, Behavior::Normal, 2, &[]);
    let worker = Worker::start_with(|| {}, || Ok(Vec::new()));
    worker.send(login(&fake));
    worker.replies.recv().unwrap();
    let ask = |approved| {
        worker.send(Request::Change {
            change: Change::Add(mac(SECOND)),
            seen: Mode::DenyListed,
            approved,
        });
        worker.replies.recv().unwrap()
    };
    assert!(matches!(ask(None), Reply::Ask(_, Verdict::Confirm(_))));
    assert!(matches!(
        ask(Some(vec![mac(FIRST)])),
        Reply::Ask(_, Verdict::Confirm(_))
    ));
    assert!(fake.inner().posts.is_empty());
    assert!(matches!(ask(Some(vec![mac(SECOND)])), Reply::Done(_)));
}

#[test]
fn unknown_adapters_stop_every_change_but_off() {
    let fake = Fake::start(0, Behavior::Normal, 2, &[]);
    let worker = Worker::start_with(|| {}, || anyhow::bail!("no adapters"));
    worker.send(login(&fake));
    worker.replies.recv().unwrap();
    let change = |change| {
        worker.send(Request::Change {
            change,
            seen: Mode::DenyListed,
            approved: None,
        });
        worker.replies.recv().unwrap()
    };
    let reply = change(Change::Add(mac(SECOND)));
    assert!(matches!(reply, Reply::Failed(RouterError::Refused(_))));
    assert!(matches!(change(Change::SetMode(Mode::Off)), Reply::Done(_)));
}

#[test]
fn losing_other_addresses_is_not_success() {
    let fake = Fake::start(0, Behavior::DeleteAll, 2, &[FIRST, SECOND]);
    let router = connect(&fake, PASSWORD);
    assert_eq!(remove(&router, mac(FIRST)), Err(RouterError::OtherChanges));
}

fn login(fake: &Fake) -> Request {
    Request::Connect {
        address: fake.address,
        user: USER.to_owned(),
        password: PASSWORD.to_owned(),
    }
}

fn add(router: &Router, mac: Mac) -> Result<State, RouterError> {
    router.apply(router.read()?, Change::Add(mac))
}

fn remove(router: &Router, mac: Mac) -> Result<State, RouterError> {
    router.apply(router.read()?, Change::Remove(mac))
}

fn set_mode(router: &Router, mode: Mode) -> Result<State, RouterError> {
    router.apply(router.read()?, Change::SetMode(mode))
}

fn state(router: &Router) -> Result<State, RouterError> {
    Ok(router.read()?.state)
}
