//! Finds out whether the router takes a new address while the list is off. It adds an address that
//! no device has, and deletes it again. It never changes the mode:
//! `cargo run --example try_add_while_off -- 192.168.1.1 admin`.

use std::time::Instant;

use anyhow::{Result, bail};
use router_mac::mac::Mac;
use router_mac::router::{Change, Mode, Router, parse_address};

#[path = "password/mod.rs"]
mod password;

const TEST_ADDRESS: &str = "02:00:00:00:00:01";

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let address = parse_address(&args.next().unwrap_or("192.168.1.1".to_owned()))?;
    let user = args.next().unwrap_or("admin".to_owned());
    println!("This adds {TEST_ADDRESS} to the list of {address} and deletes it again.");
    println!("It never changes the mode. The Wi-Fi can restart twice. Ctrl+C stops it now.");
    let password = password::read_password()?;
    let mut router = Router::new(address, &user, &password)?;
    router.adds_while_off = true;
    let test: Mac = TEST_ADDRESS.parse()?;

    let before = router.read()?;
    let (mode, count) = (before.state.mode, before.state.list.len());
    println!("1. Before: {mode:?}, {count} in the list");
    if mode != Mode::Off {
        bail!("nothing was sent: the mode must be Off");
    }
    if before.state.list.contains(&test) {
        bail!("nothing was sent: {test} is already in the list");
    }

    println!("2. Adding, up to a minute...");
    let start = Instant::now();
    let added = router.apply(before, Change::Add(test));
    let seconds = start.elapsed().as_secs();
    match &added {
        Ok(_) => println!("   ADDED while Off, after {seconds} s"),
        Err(error) => println!("   NOT CONFIRMED after {seconds} s: {error}"),
    }

    // Read again, because the address can be there even without a confirmation.
    let now = router.read()?;
    if now.state.list.contains(&test) {
        println!("3. Deleting, up to a minute...");
        router.apply(now, Change::Remove(test))?;
        println!("   DELETED");
    } else {
        println!("3. Nothing to delete: {test} is not in the list");
    }
    let after = router.read()?.state;
    println!(
        "4. After: {:?}, {} in the list",
        after.mode,
        after.list.len()
    );
    Ok(())
}
