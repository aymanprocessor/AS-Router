mod fake;

use std::net::TcpListener;
use std::time::Duration;

use fake::{Behavior, Fake, PASSWORD, USER};
use router_mac::mac::Mac;
use router_mac::router::{Mode, Router, RouterError, parse_address};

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
    let state = router.state().unwrap();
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
        router.add(mac(SECOND)).unwrap().list,
        [mac(FIRST), mac(SECOND)]
    );
    // Only the wanted one of two.
    assert_eq!(router.remove(mac(FIRST)).unwrap().list, [mac(SECOND)]);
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
        router.set_mode(Mode::AllowListed).unwrap().mode,
        Mode::AllowListed
    );
    assert_eq!(router.set_mode(Mode::Off).unwrap().mode, Mode::Off);
    // Already so.
    router.set_mode(Mode::Off).unwrap();
    assert_eq!(fake.inner().posts.len(), 2);
}

#[test]
fn duplicate_is_refused() {
    let (fake, router) = start(Behavior::Normal);
    assert!(matches!(
        router.add(mac(FIRST)),
        Err(RouterError::Refused(_))
    ));
    assert!(fake.inner().posts.is_empty());
}

#[test]
fn nothing_is_added_while_the_list_is_off() {
    let fake = Fake::start(0, Behavior::Normal, 0, &[]);
    let router = connect(&fake, PASSWORD);
    assert!(matches!(
        router.add(mac(FIRST)),
        Err(RouterError::Refused(_))
    ));
    assert!(fake.inner().posts.is_empty());
}

#[test]
fn wrong_password() {
    let fake = Fake::start(0, Behavior::Normal, 0, &[]);
    let router = connect(&fake, "wrong");
    assert_eq!(router.state(), Err(RouterError::WrongPassword));
}

#[test]
fn silent_failure_is_not_success() {
    let (_, router) = start(Behavior::IgnoreChanges);
    assert_eq!(router.add(mac(SECOND)), Err(RouterError::NotConfirmed));
    assert_eq!(router.remove(mac(FIRST)), Err(RouterError::NotConfirmed));
    assert_eq!(router.set_mode(Mode::Off), Err(RouterError::NotConfirmed));
}

#[test]
fn lost_connection_after_post() {
    let (fake, router) = start(Behavior::DropChanges);
    assert_eq!(router.add(mac(SECOND)), Err(RouterError::NotConfirmed));
    assert_eq!(fake.inner().posts.len(), 1);
}

#[test]
fn expired_login_is_not_retried() {
    let (fake, router) = start(Behavior::LogOutOnChange);
    assert_eq!(router.add(mac(SECOND)), Err(RouterError::WrongPassword));
    assert_eq!(fake.inner().posts.len(), 1);
}

#[test]
fn strange_page_sends_nothing() {
    let (fake, router) = start(Behavior::StrangePage);
    assert_eq!(router.state(), Err(RouterError::UnexpectedPage));
    assert_eq!(router.add(mac(SECOND)), Err(RouterError::UnexpectedPage));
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
    assert_eq!(router.state(), Err(RouterError::Unreachable));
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
