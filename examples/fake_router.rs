//! The router of the tests, to try the window without a real one: `cargo run --example fake_router`.

#[path = "../tests/fake/mod.rs"]
mod fake;

use fake::{Behavior, Fake, PASSWORD, USER};

fn main() {
    // With this word it takes new addresses while the list is off.
    let behavior = match std::env::args().nth(1).as_deref() {
        Some("adds-while-off") => Behavior::AddsWhileOff,
        _ => Behavior::Normal,
    };
    let fake = Fake::start(8224, behavior, 0, &["02000000000A"]);
    println!("{} user: {USER} password: {PASSWORD}", fake.address);
    loop {
        std::thread::park();
    }
}
