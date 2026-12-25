//! Updates from GitHub: reads which release is the newest, and replaces this program with it.

use std::fmt::{self, Display, Formatter};
use std::io::Read;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Sender};
use std::time::Duration;
use std::{ptr, thread};

use anyhow::{Context, Result, bail, ensure};
use minisign_verify::{PublicKey, Signature};
use serde_json::Value;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::{Agent, ResponseExt};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows_sys::core::w;

pub const REPOSITORY: &str = "https://github.com/aymanprocessor/AS-Router";
/// GitHub sends this address to the file of the newest release.
const LATEST: &str =
    "https://github.com/aymanprocessor/AS-Router/releases/latest/download/latest.json";
/// Belongs to the secret key that signs the releases. Changing it cuts off installed programs.
const PUBLIC_KEY: &str = "RWTVlgvXHUW2ds6Ka459rkQ7+dhuaa3psYou3dxGA/L61QcN3GUA2o65";

/// For one request. A download has many, and goes on after a slow one.
const TIMEOUT: Duration = Duration::from_secs(20);
/// Eight were not faster than four.
const CONNECTIONS: usize = 4;
/// How many bytes one request asks for. The program in the tests has only a few bytes.
const PIECE: usize = if cfg!(test) { 4 } else { 512 * 1024 };
const MAX_FAILURES: usize = 3;
const RETRY_PAUSE: Duration = Duration::from_millis(500);
/// Far more than the program needs.
const MAX_SIZE: usize = 200 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Version([u32; 3]);

impl Version {
    /// The version of this program.
    pub fn current() -> Self {
        Self::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Self([0; 3]))
    }

    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|part| part.parse().ok());
        let version = [parts.next()??, parts.next()??, parts.next()??];
        parts.next().is_none().then_some(Self(version))
    }
}

impl Display for Version {
    fn fmt(&self, formatter: &mut Formatter) -> fmt::Result {
        let [major, minor, patch] = self.0;
        write!(formatter, "{major}.{minor}.{patch}")
    }
}

/// A release that is newer than this program.
#[derive(Debug, Clone, PartialEq)]
pub struct Update {
    pub version: Version,
    url: String,
    signature: String,
}

impl Update {
    /// The page that says what is new.
    pub fn page(&self) -> String {
        format!("{REPOSITORY}/releases/tag/v{}", self.version)
    }
}

/// Asks GitHub for the newest release. `None` means that this program is up to date.
pub fn check() -> Result<Option<Update>> {
    check_at(LATEST, Version::current())
}

fn check_at(url: &str, current: Version) -> Result<Option<Update>> {
    let latest: Value = agent()
        .get(url)
        .call()
        .context("could not ask GitHub for the newest version")?
        .body_mut()
        .read_json()
        .context("could not read the answer from GitHub")?;
    let text = |name: &str| {
        latest[name]
            .as_str()
            .with_context(|| format!("the answer from GitHub has no {name}"))
    };
    let update = Update {
        version: Version::parse(text("version")?).context("the newest version has no number")?,
        url: text("url")?.to_owned(),
        signature: text("signature")?.to_owned(),
    };
    Ok((update.version > current).then_some(update))
}

/// Replaces the file of this program with `update`. The new version runs from the next start.
///
/// `progress` gets how much is downloaded, from 0 to 1.
pub fn install(update: &Update, progress: impl Fn(f32)) -> Result<()> {
    let program = download(update, PUBLIC_KEY, progress)?;
    replace(&program_path()?, &program)
}

/// Downloads the program into memory, so that nothing unchecked is ever on the disk.
///
/// A single connection to GitHub is often very slow while another one is fast. With several, the
/// fast ones download most of the pieces.
fn download(update: &Update, public_key: &str, progress: impl Fn(f32)) -> Result<Vec<u8>> {
    let (address, size) = find_file(&update.url).context("could not download the update")?;
    ensure!(
        size <= MAX_SIZE,
        "the update is too large to be this program"
    );
    let mut program = vec![0; size];
    let next_piece = AtomicUsize::new(0);
    thread::scope(|scope| {
        let (sender, parts) = mpsc::channel();
        for _ in 0..CONNECTIONS {
            let sender = sender.clone();
            let (address, next_piece) = (&address, &next_piece);
            scope.spawn(move || {
                let agent = agent();
                loop {
                    let start = next_piece.fetch_add(1, Ordering::Relaxed) * PIECE;
                    if start >= size {
                        return;
                    }
                    let piece = start..size.min(start + PIECE);
                    if let Err(error) = download_piece(&agent, address, piece, &sender) {
                        let _ = sender.send(Err(error));
                        return;
                    }
                }
            });
        }
        // Without this one, the loop ends when the last thread does.
        drop(sender);
        let mut done = 0;
        for part in parts {
            let (start, bytes): (usize, Vec<u8>) =
                part.context("the download of the update stopped")?;
            program[start..start + bytes.len()].copy_from_slice(&bytes);
            done += bytes.len();
            progress(done as f32 / size as f32);
        }
        anyhow::Ok(())
    })?;
    verify(&program, update, public_key).context("the update was not installed")?;
    Ok(program)
}

/// Returns the address that GitHub sends `url` to, and the size of the file there.
fn find_file(url: &str) -> Result<(String, usize)> {
    let response = agent().get(url).header("Range", "bytes=0-0").call()?;
    let size = response
        .headers()
        .get("Content-Range")
        .and_then(|range| range.to_str().ok()?.rsplit('/').next()?.parse().ok())
        .context("the server did not send the size of the file")?;
    Ok((response.get_uri().to_string(), size))
}

/// Sends the bytes of `piece` and where they start. After an error it goes on from where it was,
/// and gives up when several requests in a row got nothing.
fn download_piece(
    agent: &Agent,
    address: &str,
    mut piece: Range<usize>,
    sender: &Sender<Result<(usize, Vec<u8>)>>,
) -> Result<()> {
    let mut failures = 0;
    while !piece.is_empty() {
        let start = piece.start;
        let result = request_piece(agent, address, &mut piece, sender);
        failures = if piece.start > start { 0 } else { failures + 1 };
        if failures == MAX_FAILURES {
            return result.and_then(|()| bail!("the server sent nothing"));
        }
        if failures > 0 {
            thread::sleep(RETRY_PAUSE);
        }
    }
    Ok(())
}

/// Moves the start of `piece` past the bytes that it got.
fn request_piece(
    agent: &Agent,
    address: &str,
    piece: &mut Range<usize>,
    sender: &Sender<Result<(usize, Vec<u8>)>>,
) -> Result<()> {
    let range = format!("bytes={}-{}", piece.start, piece.end - 1);
    let mut response = agent.get(address).header("Range", range).call()?;
    ensure!(
        response.status() == 206,
        "the server did not send a part of the file"
    );
    let mut reader = response.body_mut().as_reader();
    loop {
        let mut bytes = vec![0; 64 * 1024];
        let length = reader.read(&mut bytes)?;
        if length == 0 {
            return Ok(());
        }
        ensure!(length <= piece.len(), "the server sent too much");
        bytes.truncate(length);
        sender.send(Ok((piece.start, bytes)))?;
        piece.start += length;
    }
}

/// Fails unless the owner of the secret key signed `program` as this version.
fn verify(program: &[u8], update: &Update, public_key: &str) -> Result<()> {
    let key = PublicKey::from_base64(public_key)
        .ok()
        .context("this program has no key to check updates with")?;
    let signature = Signature::decode(&update.signature)
        .ok()
        .context("its signature cannot be read")?;
    if key.verify(program, &signature, false).is_err() {
        bail!("its signature is wrong");
    }
    // Signed too. Otherwise an old release could be offered as a new one.
    ensure!(
        signature.trusted_comment() == format!("AS Router {}", update.version),
        "its signature belongs to another version"
    );
    Ok(())
}

/// Windows does not let a running program be overwritten, but it can be renamed.
fn replace(path: &Path, program: &[u8]) -> Result<()> {
    let (new, old) = (path.with_extension("new"), old_path(path));
    let failed = || format!("could not replace {}", path.display());
    remove(&old).with_context(failed)?;
    std::fs::write(&new, program).with_context(failed)?;
    std::fs::rename(path, &old).with_context(failed)?;
    if let Err(error) = std::fs::rename(&new, path) {
        std::fs::rename(&old, path)
            .with_context(|| format!("the program is now at {}", old.display()))?;
        return Err(error).with_context(failed);
    }
    Ok(())
}

/// Whether this program may change the files in its folder.
pub fn can_install() -> bool {
    let Ok(path) = program_path() else {
        return false;
    };
    let test = path.with_extension("test");
    std::fs::write(&test, []).is_ok() && std::fs::remove_file(&test).is_ok()
}

/// Deletes the program from before the last update, unless it still runs.
pub fn remove_old() {
    if let Ok(path) = program_path() {
        let _ = remove(&old_path(&path));
    }
}

/// Starts the program from its file, which is the new version after an update.
pub fn start_again() -> Result<()> {
    Command::new(program_path()?)
        .arg("--about")
        .spawn()
        .context("could not start the new version")?;
    Ok(())
}

fn program_path() -> Result<PathBuf> {
    std::env::current_exe().context("could not find the path of this program")
}

fn old_path(program: &Path) -> PathBuf {
    program.with_extension("old.exe")
}

fn remove(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

/// Opens a page in the browser.
pub fn open_page(url: &str) {
    let url: Vec<u16> = url.encode_utf16().chain([0]).collect();
    // SAFETY: both texts end with a zero and live during the call. The rest may be null.
    unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            w!("open"),
            url.as_ptr(),
            ptr::null(),
            ptr::null(),
            SW_SHOWNORMAL,
        )
    };
}

fn agent() -> Agent {
    // The TLS and the certificates of Windows.
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .https_only(!cfg!(test))
        .tls_config(tls)
        .user_agent("as-router")
        .build()
        .into()
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};

    use serde_json::json;

    use super::*;

    /// This key and signature are only for the tests. The signed program is `PROGRAM`.
    const TEST_KEY: &str = "RWTbra7nHShjHvInC6imnM6MlzHU1waR/fUEz/Fn6IrMSEheNW+KYjI3";
    const SIGNATURE: &str = "untrusted comment: test\n\
        RUTbra7nHShjHqHTXR6VrJYLmKhWIiE3+CshmHcuBP3+iTa6iISdvnCFkNljDkGz4/9F7uRzBYQY+8I6yStfKE/LsoTbZtrCEQk=\n\
        trusted comment: AS Router 0.2.0\n\
        Xm4gEOkTUFxMyFZk+7iQ7VdEurEwXUVg7CISZhrAtLsDayyzoxpgVQS+5gSXGLtdJLX2+O9ScmCUylSYYP66Dg==";
    const PROGRAM: &[u8] = b"new program";

    /// Answers one request with `body`.
    fn serve(status: u16, body: &str) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let length = body.len();
        let answer = format!("HTTP/1.1 {status} X\r\nContent-Length: {length}\r\n\r\n{body}");
        thread::spawn(move || {
            let mut reader = BufReader::new(listener.accept().unwrap().0);
            read_head(&mut reader);
            reader.get_mut().write_all(answer.as_bytes()).unwrap();
        });
        url
    }

    fn read_head(reader: &mut BufReader<TcpStream>) -> String {
        let mut head = String::new();
        while reader.read_line(&mut head).unwrap() > 2 {}
        head
    }

    /// Sends the parts of `file` that are asked for, and says that it has `size` bytes. One answer
    /// has at most `limit` bytes; then the connection closes.
    fn serve_parts(file: &[u8], size: usize, limit: usize) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let file = file.to_vec();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut reader = BufReader::new(stream.unwrap());
                let head = read_head(&mut reader).to_lowercase();
                let range = head.split("range: bytes=").nth(1).unwrap();
                let (start, end) = range.lines().next().unwrap().split_once('-').unwrap();
                let (start, end): (usize, usize) = (start.parse().unwrap(), end.parse().unwrap());
                let answer = format!(
                    "HTTP/1.1 206 X\r\nConnection: close\r\nContent-Length: {}\r\n\
                     Content-Range: bytes {start}-{end}/{size}\r\n\r\n",
                    end + 1 - start
                );
                let end = (end + 1).min(start + limit).min(file.len());
                let part = file.get(start..end).unwrap_or_default();
                let stream = reader.get_mut();
                stream.write_all(answer.as_bytes()).unwrap();
                stream.write_all(part).unwrap();
            }
        });
        url
    }

    fn check_answer(status: u16, body: &str) -> Result<Option<Update>> {
        check_at(&serve(status, body), Version([0, 2, 0]))
    }

    fn update(version: [u32; 3], url: String) -> Update {
        Update {
            version: Version(version),
            url,
            signature: SIGNATURE.to_owned(),
        }
    }

    fn latest(version: &str) -> String {
        json!({ "version": version, "url": "https://x/y.exe", "signature": "s" }).to_string()
    }

    #[test]
    fn public_key_can_be_read() {
        assert!(PublicKey::from_base64(PUBLIC_KEY).is_ok());
    }

    #[test]
    fn only_a_newer_version_is_an_update() {
        for (version, is_update) in [
            ("0.2.0", false),
            ("0.1.9", false),
            ("0.2.1", true),
            ("0.10.0", true),
            ("1.0.0", true),
        ] {
            let found = check_answer(200, &latest(version)).unwrap();
            assert_eq!(found.is_some(), is_update, "{version}");
        }
    }

    #[test]
    fn unusable_answers_are_errors() {
        for body in [
            "",
            "<html>",
            "{}",
            &latest("new"),
            &latest("1.2"),
            &latest("1.2.3.4"),
        ] {
            assert!(check_answer(200, body).is_err(), "{body}");
        }
        assert!(check_answer(404, &latest("9.0.0")).is_err());
    }

    #[test]
    fn signed_program_is_downloaded() {
        // The second server closes every connection after one byte.
        for limit in [PROGRAM.len(), 1] {
            let seen = Cell::new(0.0);
            let update = update([0, 2, 0], serve_parts(PROGRAM, PROGRAM.len(), limit));
            let program = download(&update, TEST_KEY, |part| seen.set(part)).unwrap();
            assert_eq!(program, PROGRAM);
            assert_eq!(seen.get(), 1.0);
        }
    }

    #[test]
    fn anything_else_is_refused() {
        let error = |version, file: &[u8], size, key| {
            let update = update(version, serve_parts(file, size, size));
            format!("{:#}", download(&update, key, |_| {}).unwrap_err())
        };
        let changed = b"bad program";
        let length = PROGRAM.len();
        assert!(error([0, 2, 0], changed, length, TEST_KEY).contains("signature is wrong"));
        assert!(error([0, 3, 0], PROGRAM, length, TEST_KEY).contains("another version"));
        assert!(error([0, 2, 0], PROGRAM, length + 5, TEST_KEY).contains("stopped"));
        assert!(error([0, 2, 0], PROGRAM, length, "").contains("no key"));
        assert!(error([0, 2, 0], PROGRAM, MAX_SIZE + 1, TEST_KEY).contains("too large"));
        let whole = update([0, 2, 0], serve(200, "new program"));
        assert!(download(&whole, TEST_KEY, |_| {}).is_err());
    }

    #[test]
    fn program_is_replaced_or_stays() {
        let folder = std::env::temp_dir().join(format!("as-router-update-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("program.exe");
        let read = |path: &Path| std::fs::read_to_string(path).unwrap();

        std::fs::write(&path, "1").unwrap();
        replace(&path, b"2").unwrap();
        assert_eq!(
            (read(&path), read(&old_path(&path))),
            ("2".into(), "1".into())
        );
        // The file of the update before is replaced too.
        replace(&path, b"3").unwrap();
        assert_eq!(
            (read(&path), read(&old_path(&path))),
            ("3".into(), "2".into())
        );
        // A folder at the place of the new file makes the update fail.
        std::fs::create_dir(path.with_extension("new")).unwrap();
        assert!(replace(&path, b"4").is_err());
        assert_eq!(read(&path), "3");
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
