//! The router of the tests, to try the window without a real one: `cargo run --example fake_router`.

#[path = "../tests/fake/mod.rs"]
mod fake;

use fake::{Behavior, Fake, PASSWORD, USER};

fn main() {
    let fake = Fake::start(8224, Behavior::Normal, 0, &["02000000000A"]);
    println!("{} user: {USER} password: {PASSWORD}", fake.address);
    loop {
        std::thread::park();
    }
}
