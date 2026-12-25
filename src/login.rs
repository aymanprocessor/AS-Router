//! Keeps the login of the router in the Windows Credential Manager, if the user wants that.
//! Windows encrypts it for the Windows account of the user. The program writes it to no file.

use std::{io, ptr, slice};

use anyhow::{Context, Result};
use windows_sys::Win32::Foundation::ERROR_NOT_FOUND;
use windows_sys::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW,
    CredWriteW,
};

/// Under this name the Credential Manager shows the login.
pub const TARGET: &str = "AS Router";
/// The entry from when the program was called Router MAC.
pub const OLD_TARGET: &str = "Router MAC";

/// Without `Debug`, so that nothing prints the password by accident.
#[derive(Clone, PartialEq, Eq)]
pub struct Login {
    pub address: String,
    pub user: String,
    pub password: String,
}

/// Replaces what was saved before.
pub fn save(target: &str, login: &Login) -> Result<()> {
    let mut target = wide(target);
    let mut address = wide(&login.address);
    let mut user = wide(&login.user);
    let mut password = login.password.clone().into_bytes();
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: target.as_mut_ptr(),
        Comment: address.as_mut_ptr(),
        UserName: user.as_mut_ptr(),
        CredentialBlobSize: password.len() as u32,
        CredentialBlob: password.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    // SAFETY: every pointer is to a buffer that lives during the call, and the texts end with a zero.
    check(unsafe { CredWriteW(&credential, 0) }).context("Windows did not save the password")
}

/// Gives the entry `old` the name `target`, unless there is one already.
pub fn rename(old: &str, target: &str) -> Result<()> {
    if load(target)?.is_none()
        && let Some(login) = load(old)?
    {
        save(target, &login)?;
        delete(old)?;
    }
    Ok(())
}

/// None if nothing is saved.
pub fn load(target: &str) -> Result<Option<Login>> {
    let target = wide(target);
    let mut found: *mut CREDENTIALW = ptr::null_mut();
    // SAFETY: `target` ends with a zero, and `found` is a valid place for the result.
    let result = check(unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut found) });
    match result {
        Err(error) if is_missing(&error) => return Ok(None),
        result => result.context("Windows did not give the saved password")?,
    }
    // SAFETY: after success `found` is valid until `CredFree`. Everything is copied before that.
    let login = unsafe {
        let credential = &*found;
        let password = if credential.CredentialBlob.is_null() {
            &[]
        } else {
            let length = credential.CredentialBlobSize as usize;
            slice::from_raw_parts(credential.CredentialBlob, length)
        };
        let login = Login {
            address: text(credential.Comment),
            user: text(credential.UserName),
            password: String::from_utf8_lossy(password).into_owned(),
        };
        CredFree(found.cast());
        login
    };
    Ok(Some(login))
}

/// Does nothing if nothing is saved.
pub fn delete(target: &str) -> Result<()> {
    let target = wide(target);
    // SAFETY: `target` ends with a zero.
    match check(unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) }) {
        Err(error) if is_missing(&error) => Ok(()),
        result => result.context("Windows did not delete the saved password"),
    }
}

fn check(result: i32) -> io::Result<()> {
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn is_missing(error: &io::Error) -> bool {
    error.raw_os_error() == Some(ERROR_NOT_FOUND as i32)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// # Safety
/// `start` is null, or points to a text that ends with a zero.
unsafe fn text(start: *const u16) -> String {
    if start.is_null() {
        return String::new();
    }
    // SAFETY: the caller promises that a zero ends the text, and nothing after it is read.
    unsafe {
        let mut length = 0;
        while *start.add(length) != 0 {
            length += 1;
        }
        String::from_utf16_lossy(slice::from_raw_parts(start, length))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_is_saved_replaced_and_deleted() {
        // Not the entry of the real program.
        let target = "AS Router unit test";
        delete(target).unwrap();
        assert!(load(target).unwrap().is_none());
        for password in ["test-password", "كلمة 🔑"] {
            let login = Login {
                address: "192.168.1.1".to_owned(),
                user: "admin".to_owned(),
                password: password.to_owned(),
            };
            save(target, &login).unwrap();
            assert!(load(target).unwrap() == Some(login));
        }
        let renamed = "AS Router unit test 2";
        rename(target, renamed).unwrap();
        assert!(load(target).unwrap().is_none());
        assert!(load(renamed).unwrap().is_some());
        rename(target, renamed).unwrap();
        delete(renamed).unwrap();
        delete(target).unwrap();
        assert!(load(target).unwrap().is_none());
        delete(target).unwrap();
    }
}
