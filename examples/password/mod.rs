//! Asks for the password of the router in the console.

use std::io::{self, Write};

use anyhow::{Context, Result};
use windows_sys::Win32::System::Console::{
    ENABLE_ECHO_INPUT, GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE, SetConsoleMode,
};

/// Reads the password without showing it.
pub fn read_password() -> Result<String> {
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
