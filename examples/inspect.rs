//! Shows how the pages of the router are built, without changing anything and without showing
//! addresses or names of devices: `cargo run --example inspect -- 192.168.1.1 admin`.

use std::io::{self, Write};
use std::time::Duration;

use anyhow::{Context, Result};
use router_mac::mac::Mac;
use router_mac::page;
use router_mac::router::{Router, parse_address};
use windows_sys::Win32::System::Console::{
    ENABLE_ECHO_INPUT, GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE, SetConsoleMode,
};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let address = parse_address(&args.next().unwrap_or("192.168.1.1".to_owned()))?;
    let user = args.next().unwrap_or("admin".to_owned());
    let password = read_password()?;
    let mut router = Router::new(address, &user, &password)?;
    router.check_delay = Duration::ZERO;
    for name in ["wlactrl.htm", "wlclients.htm", "dhcpclients.htm"] {
        println!("== {name}");
        let html = match router.page(name) {
            Ok(html) => html,
            Err(error) => {
                println!("not read: {error}");
                continue;
            }
        };
        for form in page::forms(&html) {
            println!("form {}", form.action);
            for field in form.fields {
                // What a text field holds can be private.
                let value = if field.kind == "text" {
                    "…"
                } else {
                    &field.value
                };
                println!(
                    "  {} {:?} = {value:?} {:?}",
                    field.kind, field.name, field.options
                );
            }
        }
        for row in page::rows(&html) {
            // The row of a device can hold its name.
            let has_device = row.cells.iter().any(|cell| cell.parse::<Mac>().is_ok());
            let cells: Vec<_> = row
                .cells
                .iter()
                .map(|cell| shape(cell, has_device))
                .collect();
            let fields: Vec<_> = row.fields.iter().map(|field| &field.name).collect();
            println!("row {cells:?} {fields:?}");
        }
        println!("{} bytes", html.len());
        // How the scripts of the page fill it in. Only this page, which holds no names.
        if name == "wlactrl.htm" {
            for line in html.lines().map(str::trim) {
                let words = [
                    "document.",
                    "elect",
                    "ode",
                    "otal",
                    "isable",
                    "<form",
                    "<input",
                    "<tr",
                    "<td",
                ];
                if words.iter().any(|word| line.contains(word)) {
                    println!("| {}", hide_macs(line));
                }
            }
        }
    }
    match router.read().map(|snapshot| snapshot.state) {
        Ok(state) => println!(
            "Read: {:?}, {} in the list, {} devices, {} of them on the Wi-Fi",
            state.mode,
            state.list.len(),
            state.devices.len(),
            state
                .devices
                .iter()
                .filter(|device| device.is_wireless)
                .count()
        ),
        Err(error) => println!("Not read: {error}"),
    }
    Ok(())
}

/// Keeps titles, and hides what has a digit or is not English.
fn shape(cell: &str, has_device: bool) -> String {
    let is_title =
        !has_device && cell.is_ascii() && !cell.contains(|letter: char| letter.is_ascii_digit());
    if cell.parse::<Mac>().is_ok() {
        "<mac>".to_owned()
    } else if cell.parse::<std::net::Ipv4Addr>().is_ok() {
        "<ip>".to_owned()
    } else if is_title && cell.contains(' ') {
        cell.chars().take(40).collect()
    } else {
        format!("<{} letters>", cell.chars().count())
    }
}

/// Replaces every 12 hexadecimal digits in a row.
fn hide_macs(line: &str) -> String {
    let mut result = String::new();
    let mut digits = String::new();
    for letter in line.chars().chain(['\n']) {
        if letter.is_ascii_hexdigit() {
            digits.push(letter);
            continue;
        }
        result.push_str(if digits.len() == 12 { "<mac>" } else { &digits });
        digits.clear();
        result.push(letter);
    }
    result.trim_end().to_owned()
}

/// Reads the password without showing it.
fn read_password() -> Result<String> {
    print!("Router password (not shown): ");
    io::stdout().flush()?;
    let mut mode = 0;
    // SAFETY: these calls only read and change the mode of the console of this process.
    let input = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    let is_console = unsafe { GetConsoleMode(input, &mut mode) } != 0;
    if is_console {
        unsafe { SetConsoleMode(input, mode & !ENABLE_ECHO_INPUT) };
    }
    let mut password = String::new();
    let result = io::stdin().read_line(&mut password);
    if is_console {
        unsafe { SetConsoleMode(input, mode) };
    }
    println!();
    result.context("could not read the password")?;
    Ok(password.trim_end_matches(['\r', '\n']).to_owned())
}
