//! The entry of the program in the list of installed programs of Windows.

use std::path::Path;
use std::ptr;

use windows_sys::Win32::Foundation::ERROR_SUCCESS;
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegGetValueW, RegSetKeyValueW,
};

/// The id is the one in scripts/setup.iss.
const ENTRY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{EF3663D1-F9B7-4E2D-A1DE-810A78E5DE73}_is1";

/// Shows the version of this program in Windows, because an update replaces only the file.
/// Does nothing for a program that was not installed by the setup.
pub fn show_version() {
    if let Ok(program) = std::env::current_exe() {
        set_version(ENTRY, &program, env!("CARGO_PKG_VERSION"));
    }
}

fn set_version(entry: &str, program: &Path, version: &str) {
    let folder = program.parent().map(|folder| folder.as_os_str());
    let is_installed = read(entry, "InstallLocation").is_some_and(|installed| {
        folder.is_some_and(|folder| folder.eq_ignore_ascii_case(installed.trim_end_matches('\\')))
    });
    if is_installed && read(entry, "DisplayVersion").as_deref() != Some(version) {
        write(entry, "DisplayVersion", version);
    }
}

fn read(entry: &str, name: &str) -> Option<String> {
    let (entry, name) = (wide(entry), wide(name));
    let mut text = [0_u16; 1024];
    let mut size = size_of_val(&text) as u32;
    // SAFETY: the names end with a zero, and `size` is the size of `text` in bytes.
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            entry.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_SZ,
            ptr::null_mut(),
            text.as_mut_ptr().cast(),
            &mut size,
        )
    };
    let length = text.iter().position(|&unit| unit == 0)?;
    (result == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&text[..length]))
}

/// An error changes nothing but the number that Windows shows, so it is ignored.
fn write(entry: &str, name: &str, text: &str) {
    let (entry, name, text) = (wide(entry), wide(name), wide(text));
    // SAFETY: the texts end with a zero, and the size is the one of `text` in bytes.
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            entry.as_ptr(),
            name.as_ptr(),
            REG_SZ,
            text.as_ptr().cast(),
            size_of_val(&text[..]) as u32,
        )
    };
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

#[cfg(test)]
mod tests {
    use windows_sys::Win32::System::Registry::RegDeleteTreeW;

    use super::*;

    #[test]
    fn only_the_installed_program_changes_its_version() {
        let entry = r"Software\AS Router unit test";
        let program = Path::new(r"C:\Programs\as router\as-router.exe");
        set_version(entry, program, "0.2.0");
        assert_eq!(read(entry, "DisplayVersion"), None);

        write(entry, "InstallLocation", r"C:\Programs\AS Router\");
        write(entry, "DisplayVersion", "0.1.0");
        set_version(entry, Path::new(r"C:\Downloads\as-router.exe"), "0.2.0");
        assert_eq!(read(entry, "DisplayVersion").as_deref(), Some("0.1.0"));
        set_version(entry, program, "0.2.0");
        assert_eq!(read(entry, "DisplayVersion").as_deref(), Some("0.2.0"));

        let entry = wide(entry);
        // SAFETY: the name ends with a zero.
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, entry.as_ptr()) };
    }
}
