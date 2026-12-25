// Without this, a console window opens next to the program.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::process::ExitCode;
use std::ptr;

use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};

fn main() -> ExitCode {
    let Err(error) = router_mac::window::show() else {
        return ExitCode::SUCCESS;
    };
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (text, title) = (wide(&format!("{error:#}")), wide("Router MAC"));
    // SAFETY: both texts end with a zero and live during the call.
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
    ExitCode::FAILURE
}
