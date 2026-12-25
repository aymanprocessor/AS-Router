//! A router that exists only in this process. Its answers look like those of the DSL-224.
#![allow(dead_code)]

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;

pub const USER: &str = "admin";
pub const PASSWORD: &str = "test-password";
/// `admin:test-password`
const AUTHORIZATION: &str = "Basic YWRtaW46dGVzdC1wYXNzd29yZA==";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Behavior {
    Normal,
    /// Accepts a change but does not make it.
    IgnoreChanges,
    /// Closes the connection when it gets a change.
    DropChanges,
    /// Forgets the login when it gets a change.
    LogOutOnChange,
    /// Deletes everything instead of one address.
    DeleteAll,
    /// Does not answer for a moment after each change, as when its Wi-Fi restarts.
    GoneAfterChange,
    /// Shows another page.
    StrangePage,
}

pub struct Inner {
    pub behavior: Behavior,
    pub mode: usize,
    pub list: Vec<String>,
    /// The body of each change.
    pub posts: Vec<String>,
    is_logged_out: bool,
    /// How many requests get no answer.
    gone: u32,
}

#[derive(Clone)]
pub struct Fake {
    pub address: SocketAddrV4,
    inner: Arc<Mutex<Inner>>,
}

impl Fake {
    pub fn start(port: u16, behavior: Behavior, mode: usize, list: &[&str]) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let fake = Self {
            address: SocketAddrV4::new(Ipv4Addr::LOCALHOST, port),
            inner: Arc::new(Mutex::new(Inner {
                behavior,
                mode,
                list: list.iter().map(|mac| mac.to_string()).collect(),
                posts: Vec::new(),
                is_logged_out: false,
                gone: 0,
            })),
        };
        let server = fake.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let _ = server.answer(stream);
            }
        });
        fake
    }

    pub fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap()
    }

    fn answer(&self, mut stream: TcpStream) -> std::io::Result<()> {
        let mut request = Vec::new();
        let mut buffer = [0; 1024];
        let (head, body) = loop {
            let count = stream.read(&mut buffer)?;
            if count == 0 {
                return Ok(());
            }
            request.extend_from_slice(&buffer[..count]);
            let text = String::from_utf8_lossy(&request).into_owned();
            if let Some((head, body)) = text.split_once("\r\n\r\n") {
                let length = header(head, "content-length").parse().unwrap_or(0);
                if body.len() >= length {
                    break (head.to_owned(), body.to_owned());
                }
            }
        };
        let mut inner = self.inner();
        if inner.gone > 0 {
            inner.gone -= 1;
            return Ok(());
        }
        if inner.is_logged_out || header(&head, "authorization") != AUTHORIZATION {
            // As the real one, without a text after the status.
            return stream.write_all(
                b"HTTP/1.0 401 \r\nServer:Realtron WebServer 1.1\r\n\
                  WWW-Authenticate: Basic realm=\"index.htm\"\r\n\r\n<H1>Authorization Failed</H1>",
            );
        }
        let path = head.split(' ').nth(1).unwrap_or_default().to_owned();
        if head.starts_with("POST") {
            assert_eq!(path, "/form2WlAc.cgi");
            inner.posts.push(body.clone());
            match inner.behavior {
                Behavior::DropChanges => return Ok(()),
                Behavior::LogOutOnChange => inner.is_logged_out = true,
                Behavior::IgnoreChanges => {}
                Behavior::GoneAfterChange => {
                    inner.change(&body);
                    inner.gone = 3;
                }
                Behavior::DeleteAll => inner.list.clear(),
                _ => inner.change(&body),
            }
            return stream
                .write_all(b"HTTP/1.0 302 Redirect\r\nLocation: /submit.htm?wlactrl.htm\r\n\r\n");
        }
        let page = match &*path {
            _ if inner.behavior == Behavior::StrangePage => "<h1>Another user is here</h1>".into(),
            "/wlactrl.htm" => inner.access_page(),
            "/wlclients.htm" => WIRELESS.to_owned(),
            "/dhcpclients.htm" => DHCP.to_owned(),
            _ => "<h1>Not found</h1>".to_owned(),
        };
        let head = "HTTP/1.0 200 OK\r\nServer:Realtron WebServer 1.1\r\nContent-Type: text/html";
        write!(stream, "{head}\r\n\r\n{page}")
    }
}

fn header(head: &str, name: &str) -> String {
    let mut lines = head.lines().filter_map(|line| line.split_once(':'));
    lines
        .find(|(found, _)| found.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim().to_owned())
        .unwrap_or_default()
}

/// As the real one shows an address: 12 small letters and digits.
fn bare(mac: &str) -> String {
    mac.replace(':', "").to_lowercase()
}

impl Inner {
    /// Does what a browser would have asked for.
    fn change(&mut self, body: &str) {
        let find = |name: &str| {
            let mut pairs = body.split('&').filter_map(|pair| pair.split_once('='));
            pairs
                .find(|(found, _)| *found == name)
                .map(|(_, value)| value)
        };
        // The page names itself in this field.
        if find("submit.htm%3Fwlactrl.htm") != Some("Send") {
            return;
        }
        if find("setFilterMode").is_some() {
            self.mode = find("wlanAcEnabled").unwrap().parse().unwrap();
        } else if find("addFilterMac").is_some() {
            // The form has the mode too. A browser sends the one that the page shows.
            self.mode = find("wlanAcEnabled").unwrap().parse().unwrap();
            self.list.push(find("mac").unwrap().to_owned());
        } else if find("deleteSelFilterMac").is_some() {
            let chosen = find("select").unwrap_or_default();
            self.list.retain(|mac| bare(mac) != chosen);
        }
    }

    fn access_page(&self) -> String {
        let options: String = ["Disable", "Allow Listed", "Deny Listed"]
            .iter()
            .enumerate()
            .map(|(index, name)| format!("<option value={index} >{name}</option>"))
            .collect();
        let rows: String = self
            .list
            .iter()
            .map(|mac| {
                let mac = bare(mac);
                format!(
                    "<tr><td align=center><font size=\"2\">{mac}</td>\n\
                     <td align=center><input type=\"radio\" name=\"select\" value=\"{mac}\"></td></tr>"
                )
            })
            .collect();
        format!(
            r#"<html><script>var mode = "<form action=none>";</script><table><tr><td>
            <form action=form2WlAc.cgi method=POST name="formWlAcAdd">
            <!-- <input type="checkbox" name="wlanAcEnabled" value="ON"> -->
            <select size="1" name="wlanAcEnabled" onclick="updateState()">{options}</select>
            <INPUT TYPE="HIDDEN" NAME="checkWPS2" VALUE="1">
            <input type="submit" value="Apply Changes" name="setFilterMode">
            <table><tr><td>MAC Address:</td><td><input type="text" name="mac" maxlength="12">
            </td><td>(ex. 00E086710502)</td></tr></table>
            <input type="submit" value="Add" name="addFilterMac">
            <input type="reset" value="Reset" name="reset">
            <input type="hidden" value="Send" name="submit.htm?wlactrl.htm"></form>
            <form action=form2WlAc.cgi method=POST name="formWlAcDel">
            <table><tr><td>MAC Address</td><td>Select</td></tr>{rows}</table>
            <input type="hidden" name="totalNum" value="{count}">
            <input type="submit" value="Delete Selected" name="deleteSelFilterMac">
            <input type="submit" value="Delete All" name="deleteAllFilterMac">
            <input type="hidden" value="Send" name="submit.htm?wlactrl.htm"></form>
            </td></tr></table><script>
            wlanMode=0;
            if (document.formWlAcAdd.wlanAcEnabled.selectedIndex == 1) {{ updateState(); }}
            document.formWlAcAdd.wlanAcEnabled.selectedIndex={mode};
            </script></html>"#,
            count = self.list.len(),
            mode = self.mode,
        )
    }
}

const WIRELESS: &str = "<table><tr><td>MAC Address</td><td>Tx Packet</td></tr>\
    <tr><td>02:00:00:00:00:0a</td><td>120</td></tr>\
    <tr><td>02:00:00:00:00:0b</td><td>75</td></tr></table>";

const DHCP: &str = "<table><tr><td>Name</td><td>IP Address</td><td>MAC Address</td><td>Expiry</td></tr>\
    <tr><td>هاتف سارة</td><td>192.168.1.20</td><td>02:00:00:00:00:0A</td><td>3600</td></tr>\
    <tr><td>Living &amp; TV</td><td>192.168.1.21</td><td>02:00:00:00:00:0B</td><td>3600</td></tr>\
    <tr><td>Desktop</td><td>192.168.1.22</td><td>02:00:00:00:00:0C</td><td>3600</td></tr></table>";
