//! Reads and changes the Wi-Fi access list of the router, through its web pages.

use std::fmt;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::thread;
use std::time::{Duration, Instant};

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
const CHECKS: u32 = 20;
/// After this time no new check starts. The DSL-224 restarts its Wi-Fi after each change, and
/// shows a page that asks to wait for about 20 seconds.
const LAST_CHECK: Duration = Duration::from_secs(40);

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    Add(Mac),
    Remove(Mac),
    SetMode(Mode),
}

/// The state, and the page from which it was read. A change is made with exactly this page.
pub struct Snapshot {
    pub state: State,
    page: AccessPage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouterError {
    WrongPassword,
    /// The router forgot the login while it got a change.
    LoggedOut,
    Unreachable,
    /// The page is not the one of a DSL-224, so nothing was sent.
    UnexpectedPage,
    /// A change was sent, but the router does not show it.
    NotConfirmed,
    /// The change was made, but something else changed too.
    OtherChanges,
    /// Not sent, for this reason.
    Refused(String),
}

impl fmt::Display for RouterError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::WrongPassword => "The router did not accept the user name or password.",
            Self::LoggedOut => {
                "The router asks for the password again. The last change may have been made, so \
                 connect and check the list."
            }
            Self::Unreachable => "The router does not answer. Check its address and the cable.",
            Self::UnexpectedPage => {
                "The page of the router is not the expected one, so nothing was changed."
            }
            Self::NotConfirmed => {
                "The change was sent, but the router does not show it. Refresh to see the list."
            }
            Self::OtherChanges => {
                "The router changed more than was asked. Refresh and check the list."
            }
            Self::Refused(reason) => reason,
        })
    }
}

impl std::error::Error for RouterError {}

pub type Result<T> = std::result::Result<T, RouterError>;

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
    /// Sends nothing yet. `read()` shows whether the password is right.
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
            check_delay: Duration::from_secs(2),
        })
    }

    pub fn read(&self) -> Result<Snapshot> {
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
        // Last, so that it is as new as possible when a change follows.
        let page = AccessPage::read(&self.get(ACCESS_PAGE)?)?;
        let state = State {
            mode: page.mode,
            list: page.macs(),
            devices,
        };
        Ok(Snapshot { state, page })
    }

    /// Like `read()`, but waits while the router does not answer as usual. After a change its Wi-Fi
    /// restarts, and this computer can be on it.
    pub fn read_after_change(&self) -> Result<Snapshot> {
        let start = Instant::now();
        let mut result = self.read();
        for _ in 1..CHECKS {
            let is_restarting = matches!(
                result,
                Err(RouterError::Unreachable | RouterError::UnexpectedPage)
            );
            if !is_restarting || start.elapsed() > LAST_CHECK {
                break;
            }
            thread::sleep(self.check_delay);
            result = self.read();
        }
        result
    }

    /// Sends a change once. Then it reads the list until it shows this change and no other.
    pub fn apply(&self, snapshot: Snapshot, change: Change) -> Result<State> {
        let Snapshot { mut state, page } = snapshot;
        if change == Change::SetMode(state.mode) {
            return Ok(state);
        }
        let (action, body) = page.request(change)?;
        match change {
            Change::Add(mac) => state.list.push(mac),
            Change::Remove(mac) => state.list.retain(|listed| *listed != mac),
            Change::SetMode(mode) => state.mode = mode,
        }
        let request = self
            .agent
            .post(self.url(&action))
            .header("Authorization", &self.authorization)
            .header("Referer", self.url(ACCESS_PAGE))
            .content_type("application/x-www-form-urlencoded");
        // Without an answer the change can still have arrived, so only the list decides.
        if let Ok(response) = request.send(&body)
            && response.status() == 401
        {
            return Err(RouterError::LoggedOut);
        }
        let sorted = |mut list: Vec<Mac>| {
            list.sort();
            list
        };
        let wanted = sorted(state.list.clone());
        let sent = Instant::now();
        let mut result = RouterError::NotConfirmed;
        for check in 0..CHECKS {
            if check > 0 {
                thread::sleep(self.check_delay);
            }
            if sent.elapsed() > LAST_CHECK {
                break;
            }
            let page = match self
                .get(ACCESS_PAGE)
                .and_then(|html| AccessPage::read(&html))
            {
                Ok(page) => page,
                Err(RouterError::WrongPassword) => return Err(RouterError::LoggedOut),
                Err(_) => continue,
            };
            let list = page.macs();
            if page.mode == state.mode && sorted(list.clone()) == wanted {
                state.list = list;
                return Ok(state);
            }
            let is_done = match change {
                Change::Add(mac) => list.contains(&mac),
                Change::Remove(mac) => !list.contains(&mac),
                Change::SetMode(mode) => page.mode == mode,
            };
            result = if is_done {
                RouterError::OtherChanges
            } else {
                RouterError::NotConfirmed
            };
        }
        Err(result)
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
    /// Each address, with the position of its radio button in the form that deletes.
    list: Vec<(Mac, usize)>,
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
        let mut forms: Vec<Form> = page::forms(html)
            .into_iter()
            .filter(|form| {
                form.action
                    .trim_start_matches('/')
                    .starts_with(ACCESS_ACTION)
            })
            .collect();
        for field in forms.iter_mut().flat_map(|form| &mut form.fields) {
            choose_by_script(html, field)?;
        }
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
        // Without a clear choice this program cannot know the mode.
        let mode = Mode::from_text(&chosen.filter(|_| select.checked)?.1)?;
        let rows = page::rows(html).into_iter().filter_map(|row| {
            let mac: Mac = row.cells.iter().find_map(|cell| cell.parse().ok())?;
            let checkbox = row.fields.into_iter().find(is_choice)?;
            Some((mac, checkbox))
        });
        let rows: Vec<_> = rows.collect();
        // The order says which checkbox belongs to which address, because names can repeat.
        let boxes = delete.0.fields.iter().enumerate();
        let boxes: Vec<_> = boxes.filter(|(_, field)| is_choice(field)).collect();
        // The page also says how many there are. Another number means that some were not read.
        let total = delete
            .0
            .fields
            .iter()
            .find(|field| field.name == "totalNum")?;
        if boxes.len() != rows.len() || total.value.trim() != rows.len().to_string() {
            return None;
        }
        let list = rows
            .into_iter()
            .zip(boxes)
            .map(|((mac, checkbox), (index, field))| (checkbox == *field).then_some((mac, index)))
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            mode,
            list,
            change_mode,
            add,
            delete,
        })
    }

    fn macs(&self) -> Vec<Mac> {
        self.list.iter().map(|(mac, _)| *mac).collect()
    }

    /// What a browser would send for `change`: the address of the form, and its body.
    fn request(&self, change: Change) -> Result<(String, String)> {
        let refuse = |reason: String| Err(RouterError::Refused(reason));
        let listed = |mac: Mac| self.list.iter().find(|(listed, _)| *listed == mac);
        match change {
            Change::Add(mac) if listed(mac).is_some() => {
                refuse(format!("{mac} is already in the list."))
            }
            Change::Add(mac) => {
                let (form, input, button) = &self.add;
                let body = body(form, *button, |index, field| {
                    (index == *input).then(|| mac.router_text()).or(sent(field))
                });
                Ok((form.action.clone(), body))
            }
            Change::Remove(mac) => {
                let Some((_, checkbox)) = listed(mac) else {
                    return refuse(format!("{mac} is not in the list."));
                };
                let (form, button) = &self.delete;
                let body = body(form, *button, |index, field| {
                    if is_choice(field) {
                        return (index == *checkbox).then(|| field.value.clone());
                    }
                    sent(field)
                });
                Ok((form.action.clone(), body))
            }
            Change::SetMode(mode) => {
                let (form, select, button) = &self.change_mode;
                let mut options = form.fields[*select].options.iter();
                let value = options
                    .find(|(_, text)| Mode::from_text(text) == Some(mode))
                    .map(|(value, _)| value.clone())
                    .ok_or(RouterError::UnexpectedPage)?;
                let body = body(form, *button, |index, field| {
                    (index == *select).then(|| value.clone()).or(sent(field))
                });
                Ok((form.action.clone(), body))
            }
        }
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

/// What chooses an address to delete. The DSL-224 has a `radio` for each.
fn is_choice(field: &Field) -> bool {
    matches!(&*field.kind, "radio" | "checkbox")
}

/// The DSL-224 marks no option as selected. A script at the end of the page chooses it, with a
/// line such as `document.formWlAcAdd.wlanAcEnabled.selectedIndex=0;`. None if that is unclear.
fn choose_by_script(html: &str, field: &mut Field) -> Option<()> {
    if field.options.is_empty() {
        return Some(());
    }
    let target = format!(".{}.selectedIndex", field.name);
    let mut choices = html.lines().filter_map(|line| {
        let (start, value) = line.trim().split_once('=')?;
        // `==` compares, and does not choose.
        let is_choice = start.trim_end().ends_with(&target) && !value.starts_with('=');
        is_choice.then(|| (start.starts_with("document."), value))
    });
    let Some((is_plain, value)) = choices.next() else {
        return Some(());
    };
    if !is_plain || choices.next().is_some() {
        return None;
    }
    let index: usize = value.trim().trim_end_matches(';').trim().parse().ok()?;
    field.value = field.options.get(index)?.0.clone();
    field.checked = true;
    Some(())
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

    /// A page with two addresses. Both checkboxes have the same name.
    fn page(selected: &str, total: &str) -> String {
        format!(
            "<form action=form2WlAc.cgi><select name=m><option value=0>Disable</option>\
             <option value=1 {selected}>Allow Listed</option><option value=2>Deny Listed</option>\
             </select><input type=submit value='Apply Changes' name=a><input name=mac>\
             <input type=submit value=Add name=b></form><form action=form2WlAc.cgi><table>\
             <tr><td>02000000000A<td><input type=checkbox name=sel value=1></tr>\
             <tr><td>02000000000B<td><input type=checkbox name=sel value=2></tr></table>\
             {total}<input type=submit value='Delete Selected' name=d></form>"
        )
    }

    const TOTAL: &str = "<input type=hidden name=totalNum value=2>";

    #[test]
    fn only_one_of_equal_checkboxes_is_sent() {
        let page = AccessPage::read(&page("selected", TOTAL)).ok().unwrap();
        let change = Change::Remove("02000000000B".parse().unwrap());
        let (_, body) = page.request(change).unwrap();
        assert_eq!(body, "sel=2&totalNum=2&d=Delete+Selected");
    }

    #[test]
    fn unclear_pages_are_refused() {
        // A script could choose the mode later.
        assert!(AccessPage::read(&page("", TOTAL)).is_err());
        assert!(AccessPage::read(&page("selected", "")).is_err());
        assert!(AccessPage::read(&page("selected", &TOTAL.replace('2', "3"))).is_err());
    }

    #[test]
    fn a_script_can_choose_the_mode() {
        let read = |script: &str| {
            let html = page("", TOTAL) + "\n<script>\n" + script + "\n</script>";
            AccessPage::read(&html).ok()
        };
        let choice = "document.f.m.selectedIndex=2;";
        let page = read(choice).unwrap();
        assert_eq!(page.mode, Mode::DenyListed);
        // The mode goes with the address, so adding must not turn the list off.
        let change = Change::Add("02000000000C".parse().unwrap());
        assert_eq!(
            page.request(change).unwrap().1,
            "m=2&mac=02000000000C&b=Add"
        );
        for unclear in [
            "if (document.f.m.selectedIndex == 2) {",
            "// document.f.m.selectedIndex=2;",
            "document.f.m.selectedIndex=mode;",
            "document.f.m.selectedIndex=3;",
            &format!("{choice}\n{choice}"),
        ] {
            assert!(read(unclear).is_none(), "{unclear}");
        }
    }
}
