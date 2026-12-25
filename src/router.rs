//! Reads and changes the Wi-Fi access list of the router, through its web pages.

use std::fmt;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::thread;
use std::time::Duration;

use ureq::Agent;

use crate::mac::Mac;
use crate::page::{self, Field, Form};

const ACCESS_PAGE: &str = "wlactrl.htm";
const WIRELESS_PAGE: &str = "wlclients.htm";
const DHCP_PAGE: &str = "dhcpclients.htm";
/// The start of the name that receives every change of the access list.
const ACCESS_ACTION: &str = "form2WlAc";

const TIMEOUT: Duration = Duration::from_secs(8);
/// How often the list is read after a change. The router can need a moment to show it.
const CHECKS: u32 = 4;

/// What the router does with the addresses in its list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Every device can connect.
    Off,
    AllowListed,
    DenyListed,
}

impl Mode {
    /// Finds the mode in the text of an option, such as "Allow Listed".
    fn from_text(text: &str) -> Option<Self> {
        let text = text.to_ascii_lowercase();
        [
            ("disable", Self::Off),
            ("allow", Self::AllowListed),
            ("deny", Self::DenyListed),
        ]
        .into_iter()
        .find_map(|(word, mode)| text.contains(word).then_some(mode))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    /// Empty when the router does not know it.
    pub name: String,
    pub ip: String,
    pub mac: Mac,
    pub is_wireless: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub mode: Mode,
    pub list: Vec<Mac>,
    pub devices: Vec<Device>,
}

impl State {
    /// The page of the router takes no address while the list is off.
    pub fn can_add(&self) -> bool {
        self.mode != Mode::Off
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouterError {
    WrongPassword,
    Unreachable,
    /// The page is not the one of a DSL-224, so nothing was sent.
    UnexpectedPage,
    /// A change was sent, but the router does not show it.
    NotConfirmed,
    /// Not sent, for this reason.
    Refused(String),
}

impl fmt::Display for RouterError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::WrongPassword => "The router did not accept the user name or password.",
            Self::Unreachable => "The router does not answer. Check its address and the cable.",
            Self::UnexpectedPage => {
                "The page of the router is not the expected one, so nothing was changed."
            }
            Self::NotConfirmed => {
                "The change was sent, but the router does not show it. Refresh to see the list."
            }
            Self::Refused(reason) => reason,
        })
    }
}

impl std::error::Error for RouterError {}

type Result<T> = std::result::Result<T, RouterError>;

/// Reads an address such as `192.168.1.1`, with or without a port. The password goes there
/// without encryption, so only addresses of a home network are accepted.
pub fn parse_address(text: &str) -> Result<SocketAddrV4> {
    let text = text.trim();
    let address = text
        .parse()
        .or_else(|_| text.parse().map(|ip| SocketAddrV4::new(ip, 80)))
        .map_err(|_| RouterError::Refused("Enter an address such as 192.168.1.1.".to_owned()))?;
    check_address(address)?;
    Ok(address)
}

fn check_address(address: SocketAddrV4) -> Result<()> {
    let ip: &Ipv4Addr = address.ip();
    if ip.is_private() || ip.is_loopback() {
        return Ok(());
    }
    Err(RouterError::Refused(format!(
        "{ip} is not an address of a home network."
    )))
}

/// A connection to the router. It has no `Debug`, because it holds the password.
pub struct Router {
    agent: Agent,
    address: SocketAddrV4,
    authorization: String,
    /// The time between two checks of a change.
    pub check_delay: Duration,
}

impl Router {
    /// Sends nothing yet. `state()` shows whether the password is right.
    pub fn new(address: SocketAddrV4, user: &str, password: &str) -> Result<Self> {
        check_address(address)?;
        let config = Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            // The password must reach only the router.
            .proxy(None)
            .max_redirects(0)
            .http_status_as_error(false)
            // The router closes every connection.
            .max_idle_connections(0)
            .build();
        Ok(Self {
            agent: config.into(),
            address,
            authorization: format!("Basic {}", base64(format!("{user}:{password}").as_bytes())),
            check_delay: Duration::from_millis(1500),
        })
    }

    pub fn state(&self) -> Result<State> {
        let access = AccessPage::read(&self.get(ACCESS_PAGE)?)?;
        let mut devices = devices(&self.get(DHCP_PAGE)?);
        for wireless in self::devices(&self.get(WIRELESS_PAGE)?) {
            match devices.iter_mut().find(|known| known.mac == wireless.mac) {
                Some(known) => known.is_wireless = true,
                None => devices.push(Device {
                    is_wireless: true,
                    ..wireless
                }),
            }
        }
        Ok(State {
            mode: access.mode,
            list: access.list.into_iter().map(|(mac, _)| mac).collect(),
            devices,
        })
    }

    pub fn add(&self, mac: Mac) -> Result<State> {
        let page = AccessPage::read(&self.get(ACCESS_PAGE)?)?;
        if page.mode == Mode::Off {
            let reason = "Choose Allow listed or Deny listed first.";
            return Err(RouterError::Refused(reason.to_owned()));
        }
        if page.list.iter().any(|(listed, _)| *listed == mac) {
            return Err(RouterError::Refused(format!(
                "{mac} is already in the list."
            )));
        }
        let (form, input, button) = page.add;
        let body = body(&form, button, |index, field| {
            (index == input).then(|| mac.router_text()).or(sent(field))
        });
        self.change(&form.action, &body, |state| state.list.contains(&mac))
    }

    pub fn remove(&self, mac: Mac) -> Result<State> {
        let page = AccessPage::read(&self.get(ACCESS_PAGE)?)?;
        let listed = page.list.iter().find(|(listed, _)| *listed == mac);
        let Some((_, checkbox)) = listed else {
            return Err(RouterError::Refused(format!("{mac} is not in the list.")));
        };
        let (form, button) = page.delete;
        let body = body(&form, button, |_, field| {
            if field.kind == "checkbox" {
                return (field.name == *checkbox).then(|| field.value.clone());
            }
            sent(field)
        });
        self.change(&form.action, &body, |state| !state.list.contains(&mac))
    }

    pub fn set_mode(&self, mode: Mode) -> Result<State> {
        let page = AccessPage::read(&self.get(ACCESS_PAGE)?)?;
        if page.mode == mode {
            return self.state();
        }
        let (form, select, button) = page.change_mode;
        let options = &form.fields[select].options;
        let value = options
            .iter()
            .find(|(_, text)| Mode::from_text(text) == Some(mode))
            .map(|(value, _)| value.clone())
            .ok_or(RouterError::UnexpectedPage)?;
        let body = body(&form, button, |index, field| {
            (index == select).then(|| value.clone()).or(sent(field))
        });
        self.change(&form.action, &body, |state| state.mode == mode)
    }

    /// Sends a change once, and then reads the list until `is_done`.
    fn change(&self, action: &str, body: &str, is_done: impl Fn(&State) -> bool) -> Result<State> {
        let request = self
            .agent
            .post(self.url(action))
            .header("Authorization", &self.authorization)
            .header("Referer", self.url(ACCESS_PAGE))
            .content_type("application/x-www-form-urlencoded");
        // Without an answer the change can still have arrived, so only the list decides.
        if let Ok(response) = request.send(body)
            && response.status() == 401
        {
            return Err(RouterError::WrongPassword);
        }
        for check in 0..CHECKS {
            if check > 0 {
                thread::sleep(self.check_delay);
            }
            match self.state() {
                Ok(state) if is_done(&state) => return Ok(state),
                Err(RouterError::WrongPassword) => return Err(RouterError::WrongPassword),
                _ => {}
            }
        }
        Err(RouterError::NotConfirmed)
    }

    /// The HTML of a page, for `examples/inspect.rs`.
    pub fn page(&self, name: &str) -> Result<String> {
        self.get(name)
    }

    fn get(&self, page: &str) -> Result<String> {
        let request = self
            .agent
            .get(self.url(page))
            .header("Authorization", &self.authorization);
        let mut response = request.call().map_err(|_| RouterError::Unreachable)?;
        match response.status().as_u16() {
            200 => {}
            401 => return Err(RouterError::WrongPassword),
            _ => return Err(RouterError::UnexpectedPage),
        }
        let body = response.body_mut().read_to_vec();
        let body = body.map_err(|_| RouterError::Unreachable)?;
        Ok(String::from_utf8_lossy(&body).into_owned())
    }

    fn url(&self, page: &str) -> String {
        format!("http://{}/{}", self.address, page.trim_start_matches('/'))
    }
}

/// What the program needs from the page with the list. The numbers are positions of fields.
struct AccessPage {
    mode: Mode,
    /// Each address, with the name of its checkbox.
    list: Vec<(Mac, String)>,
    /// The form, its list of modes and its button.
    change_mode: (Form, usize, usize),
    /// The form, its text field and its button.
    add: (Form, usize, usize),
    /// The form and its button.
    delete: (Form, usize),
}

impl AccessPage {
    /// Finds the forms by what they contain. A page that lacks something is not used at all.
    fn read(html: &str) -> Result<Self> {
        Self::find(html).ok_or(RouterError::UnexpectedPage)
    }

    fn find(html: &str) -> Option<Self> {
        let forms: Vec<Form> = page::forms(html)
            .into_iter()
            .filter(|form| {
                form.action
                    .trim_start_matches('/')
                    .starts_with(ACCESS_ACTION)
            })
            .collect();
        let button = |form: &Form, text: &str| {
            let is_button = |field: &Field| field.kind == "submit" && field.value.trim() == text;
            form.fields.iter().position(is_button)
        };
        let change_mode = forms.iter().find_map(|form| {
            let has_modes = |field: &Field| {
                let has = |mode| {
                    let mut options = field.options.iter();
                    options.any(|(_, text)| Mode::from_text(text) == Some(mode))
                };
                has(Mode::Off) && has(Mode::AllowListed) && has(Mode::DenyListed)
            };
            let select = form.fields.iter().position(has_modes)?;
            Some((form.clone(), select, button(form, "Apply Changes")?))
        })?;
        let add = forms.iter().find_map(|form| {
            let input = form.fields.iter().position(|field| field.kind == "text")?;
            Some((form.clone(), input, button(form, "Add")?))
        })?;
        let delete = forms
            .iter()
            .find_map(|form| Some((form.clone(), button(form, "Delete Selected")?)))?;

        let select = &change_mode.0.fields[change_mode.1];
        let chosen = select
            .options
            .iter()
            .find(|(value, _)| *value == select.value);
        let mode = Mode::from_text(&chosen?.1)?;
        let list: Vec<(Mac, String)> = page::rows(html)
            .into_iter()
            .filter_map(|row| {
                let mac = row.cells.iter().find_map(|cell| cell.parse().ok())?;
                let checkbox = row
                    .fields
                    .into_iter()
                    .find(|field| field.kind == "checkbox")?;
                Some((mac, checkbox.name))
            })
            .collect();
        // The page also says how many there are. Another number means that some were not read.
        let total = delete
            .0
            .fields
            .iter()
            .find(|field| field.name == "totalNum");
        if total.is_some_and(|total| total.value.trim() != list.len().to_string()) {
            return None;
        }
        Some(Self {
            mode,
            list,
            change_mode,
            add,
            delete,
        })
    }
}

/// The devices in the tables of a page: every row with a MAC address.
fn devices(html: &str) -> Vec<Device> {
    let mut devices: Vec<Device> = Vec::new();
    for row in page::rows(html) {
        let Some(mac) = row.cells.iter().find_map(|cell| cell.parse::<Mac>().ok()) else {
            continue;
        };
        if devices.iter().any(|known| known.mac == mac) {
            continue;
        }
        let is_ip = |cell: &&String| cell.parse::<Ipv4Addr>().is_ok();
        let ip = row.cells.iter().find(is_ip).cloned().unwrap_or_default();
        // The name comes before both addresses. Other tables start with the MAC address.
        let name = row.cells.first().filter(|cell| {
            !is_ip(cell) && cell.parse::<Mac>().is_err() && !matches!(cell.as_str(), "-" | "--")
        });
        devices.push(Device {
            name: name.cloned().unwrap_or_default(),
            ip,
            mac,
            is_wireless: false,
        });
    }
    devices
}

/// What a browser sends for a field that nobody touched.
fn sent(field: &Field) -> Option<String> {
    let is_sent = match &*field.kind {
        "submit" | "button" | "reset" | "image" | "file" => false,
        "checkbox" | "radio" => field.checked,
        _ => true,
    };
    is_sent.then(|| field.value.clone())
}

/// The body of a form after a click on `button`. `value_of` gives the value of each other field.
fn body(form: &Form, button: usize, value_of: impl Fn(usize, &Field) -> Option<String>) -> String {
    let mut pairs = Vec::new();
    for (index, field) in form.fields.iter().enumerate() {
        let value = if index == button {
            Some(field.value.clone())
        } else {
            value_of(index, field)
        };
        if let Some(value) = value.filter(|_| !field.name.is_empty()) {
            pairs.push(format!("{}={}", encode(&field.name), encode(&value)));
        }
    }
    pairs.join("&")
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|byte| match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'*' => {
                char::from(byte).to_string()
            }
            b' ' => "+".to_owned(),
            _ => format!("%{byte:02X}"),
        })
        .collect()
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut result = String::new();
    for group in bytes.chunks(3) {
        let byte = |index: usize| u32::from(group.get(index).copied().unwrap_or(0));
        let bits = byte(0) << 16 | byte(1) << 8 | byte(2);
        for index in 0..4 {
            if index <= group.len() {
                let letter = bits >> (18 - 6 * index) & 63;
                result.push(char::from(LETTERS[letter as usize]));
            } else {
                result.push('=');
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard() {
        for (text, expected) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(text.as_bytes()), expected);
        }
    }

    #[test]
    fn form_values_are_encoded() {
        assert_eq!(
            encode("submit.htm?a b&هـ"),
            "submit.htm%3Fa+b%26%D9%87%D9%80"
        );
    }
}
