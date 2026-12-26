//! The window. Its look is the one of the settings window of AS OCR Tools.

use std::thread;
use std::time::Duration;

use anyhow::{Result, anyhow};
use eframe::egui::{
    self, Align, Align2, Button, CentralPanel, Color32, ColorImage, CursorIcon, FontId, Frame, Id,
    Image, Key, Label, Layout, Margin, Modal, Panel, PointerButton, Rangef, Rect, ResizeDirection,
    RichText, Role, ScrollArea, Sense, Spinner, Stroke, StrokeKind, TextEdit, TextureFilter,
    TextureHandle, TextureOptions, Ui, UiBuilder, Vec2, ViewportBuilder, ViewportCommand,
    WidgetInfo, pos2,
    text::{CCursor, CCursorRange},
    text_edit::TextEditState,
    vec2,
};

use crate::about::About;
use crate::allow::{Outcome, Plan, Step};
use crate::arabic;
use crate::guard::{self, Verdict};
use crate::installed;
use crate::login::{self, Login};
use crate::mac::Mac;
use crate::names::{MAX_LENGTH, Names};
use crate::router::{Change, Device, Mode, RouterError, State, parse_address};
use crate::settings::Settings;
use crate::theme::{self, ButtonKind};
use crate::update;
use crate::worker::{Reply, Request, Worker};

const WINDOW_SIZE: [f32; 2] = [900.0, 640.0];
/// Narrower, the text of a row would lie under its control.
const MIN_WINDOW_SIZE: [f32; 2] = [850.0, 440.0];
/// The strip at the top that moves the window.
const TITLE_HEIGHT: f32 = 48.0;
/// How near to its edge the mouse can resize the window.
const EDGE: f32 = 5.0;
const SIDEBAR_WIDTH: f32 = 210.0;
const PAGE_BUTTON_HEIGHT: f32 = 38.0;
const ROW_HEIGHT: f32 = 68.0;
/// The height of a row that also shows the name from the router.
const TALL_ROW_HEIGHT: f32 = 86.0;
const ROW_PADDING: f32 = 18.0;
/// The part of a row that belongs to its control, which a long name must not cover.
const CONTROL_WIDTH: f32 = 150.0;

const MODES: [(Mode, &str); 3] = [
    (Mode::Off, "Off"),
    (Mode::AllowListed, "Allow listed"),
    (Mode::DenyListed, "Deny listed"),
];

/// Shows the window until the user closes it.
pub fn show(page: Page) -> Result<()> {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))?;
    let logo =
        ColorImage::from_rgba_unmultiplied([icon.width as usize, icon.height as usize], &icon.rgba);
    let options = eframe::NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size(WINDOW_SIZE)
            .with_min_inner_size(MIN_WINDOW_SIZE)
            // The window draws its own title bar.
            .with_decorations(false)
            .with_transparent(true)
            .with_icon(icon),
        renderer: eframe::Renderer::Glow,
        centered: true,
        ..Default::default()
    };
    let font = arabic::load_font("segoeui.ttf")?;
    eframe::run_native(
        "AS Router",
        options,
        Box::new(move |creation| {
            theme::apply(&creation.egui_ctx, Some(font));
            let ctx = creation.egui_ctx.clone();
            let mut window = Window {
                page,
                page_since: 0.0,
                is_glass: theme::use_glass_windows(),
                address: "192.168.1.1".to_owned(),
                user: "admin".to_owned(),
                password: String::new(),
                new_mac: String::new(),
                state: None,
                is_stale: false,
                waiting: None,
                message: None,
                message_device: None,
                dialog: None,
                allow: None,
                step: None,
                rename: None,
                about: About::default(),
                settings: Settings::load(),
                logo: creation.egui_ctx.load_texture("logo", logo, LOGO_OPTIONS),
                names: Names::default(),
                saves_password: false,
                worker: Worker::start(move || ctx.request_repaint()),
            };
            if let Err(error) = login::rename(login::OLD_TARGET, login::TARGET) {
                window.message = Some((false, format!("{error:#}.")));
            }
            window.fill_login();
            if window.settings.check_updates {
                window.about.check(&creation.egui_ctx, false);
            }
            // Not at once, because the old program may still be closing after an update.
            thread::spawn(|| {
                thread::sleep(Duration::from_secs(5));
                update::remove_old();
                installed::show_version();
            });
            match Names::load_default() {
                Ok(names) => window.names = names,
                Err(error) => window.message = Some((false, format!("{error:#}."))),
            }
            Ok(Box::new(window))
        }),
    )
    .map_err(|error| anyhow!("the window failed: {error}"))
}

/// The logo is much larger than it is drawn.
const LOGO_OPTIONS: TextureOptions =
    TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear));

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Page {
    Devices,
    List,
    Connection,
    About,
}

/// The pages in the sidebar: icon and name.
const PAGES: [(Page, &str, &str); 4] = [
    (Page::Devices, "\u{eba4}", "Devices"),
    (Page::List, "\u{e2f2}", "Access list"),
    (Page::Connection, "\u{e4ea}", "Connection"),
    (Page::About, "\u{e2ce}", "About"),
];

/// A question before a change, or the reason why it is not possible.
struct Dialog {
    title: String,
    text: String,
    /// The devices that lose the Wi-Fi.
    lost: Vec<Device>,
    /// What to send when the user agrees. Without it there is nothing to agree to.
    request: Option<Request>,
}

/// The question which devices can use the Wi-Fi, before "Allow listed" is turned on.
struct AllowDialog {
    seen: Mode,
    listed: Vec<Mac>,
    choices: Vec<Choice>,
    /// Whether the router showed something new after the user had chosen.
    is_repeated: bool,
}

struct Choice {
    device: Device,
    kind: ChoiceKind,
    is_chosen: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum ChoiceKind {
    /// On the Wi-Fi, and not in the list.
    New,
    /// The user cannot leave it out.
    ThisComputer,
    Listed,
}

impl AllowDialog {
    /// `own` has the addresses of this computer. The devices in `without` are not chosen.
    fn new(state: &State, own: &[Mac], without: &[Mac]) -> Self {
        let device = |mac: Mac, name: &str| {
            let known = state.devices.iter().find(|device| device.mac == mac);
            known.cloned().unwrap_or(Device {
                name: name.to_owned(),
                ip: String::new(),
                mac,
                is_wireless: false,
            })
        };
        let mut choices = Vec::new();
        for mac in own.iter().filter(|mac| !state.list.contains(mac)) {
            choices.push(Choice {
                device: device(*mac, "This computer"),
                kind: ChoiceKind::ThisComputer,
                is_chosen: true,
            });
        }
        for device in state.devices.iter().filter(|device| device.is_wireless) {
            if !state.list.contains(&device.mac) && !own.contains(&device.mac) {
                choices.push(Choice {
                    device: device.clone(),
                    kind: ChoiceKind::New,
                    is_chosen: !without.contains(&device.mac),
                });
            }
        }
        for mac in &state.list {
            choices.push(Choice {
                device: device(*mac, "Not connected now"),
                kind: ChoiceKind::Listed,
                is_chosen: true,
            });
        }
        Self {
            seen: state.mode,
            listed: state.list.clone(),
            choices,
            is_repeated: false,
        }
    }

    fn plan(&self) -> Plan {
        let macs = |is_chosen: bool| {
            let choices = self.choices.iter();
            choices
                .filter(|choice| choice.kind != ChoiceKind::Listed)
                .filter(|choice| choice.is_chosen == is_chosen)
                .map(|choice| choice.device.mac)
                .collect()
        };
        Plan {
            seen: self.seen,
            listed: self.listed.clone(),
            add: macs(true),
            without: macs(false),
        }
    }
}

/// The question for the name of a device.
struct Rename {
    mac: Mac,
    /// The name from the router.
    router_name: String,
    text: String,
}

struct Window {
    page: Page,
    /// When the page was opened.
    page_since: f64,
    /// Whether Windows draws the blurred desktop behind the window.
    is_glass: bool,
    address: String,
    user: String,
    password: String,
    new_mac: String,
    /// What the router said last. `None` while there is no connection.
    state: Option<State>,
    /// Whether the router can have changed since. Then nothing may be changed before a refresh.
    is_stale: bool,
    /// The request that the router has not answered yet.
    waiting: Option<Request>,
    /// The result of the last request, and whether it worked.
    message: Option<(bool, String)>,
    /// The device that the message is about, if it does not say so itself.
    message_device: Option<Mac>,
    dialog: Option<Dialog>,
    allow: Option<AllowDialog>,
    /// What the router does now, while it gets several changes.
    step: Option<Step>,
    rename: Option<Rename>,
    about: About,
    settings: Settings,
    logo: TextureHandle,
    names: Names,
    /// Whether Windows keeps the password after the next login.
    saves_password: bool,
    worker: Worker,
}

impl eframe::App for Window {
    /// Nothing, so that the glass shows.
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.receive(ui);
        self.about.is_busy = self.waiting.is_some();
        self.about.update(ui.ctx());
        // The sidebar is the clearest glass. The page is darker, because it has more text.
        let (window, accent) = (ui.max_rect(), theme::accent(ui));
        let sidebar = window.with_max_x(window.left() + SIDEBAR_WIDTH);
        let page = window.with_min_x(sidebar.right());
        for (part, opacity) in [(sidebar, 0.45), (page, 0.78)] {
            let opacity = if self.is_glass { opacity } else { 1.0 };
            let color = theme::BACKGROUND.gamma_multiply(opacity);
            ui.painter().rect_filled(part, 0, color);
        }
        theme::ambient_light(ui.painter(), window, accent);
        // Before everything else, so that what lies on the strip still gets its clicks.
        move_window(ui, window.with_max_y(window.top() + TITLE_HEIGHT));

        Panel::left("pages")
            .exact_size(SIDEBAR_WIDTH)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::new().inner_margin(12))
            .show(ui, |ui| self.draw_sidebar(ui));
        let title = Margin {
            top: TITLE_HEIGHT as i8,
            ..Margin::ZERO
        };
        let frame = Frame::new().inner_margin(title);
        CentralPanel::default().frame(frame).show(ui, |ui| {
            // The page has its own button.
            self.about.draw_banner(ui, self.page != Page::About);
            // Each page keeps its own place.
            let scroll = ScrollArea::vertical().id_salt(self.page as u8);
            scroll.auto_shrink(false).show(ui, |ui| {
                Frame::new()
                    .inner_margin(Margin {
                        top: 4,
                        ..Margin::symmetric(32, 26)
                    })
                    .show(ui, |ui| {
                        let appeared = theme::progress(ui.ctx(), self.page_since);
                        ui.multiply_opacity(appeared);
                        ui.add_space((1.0 - appeared) * 14.0);
                        match self.page {
                            Page::Devices => self.draw_devices(ui),
                            Page::List => self.draw_list(ui),
                            Page::Connection => self.draw_connection(ui),
                            Page::About => self.draw_about(ui),
                        }
                    });
            });
        });
        self.draw_dialog(ui);
        self.draw_rename(ui);
        self.draw_allow(ui);
        draw_window_buttons(ui, window);
        // Last, so that the edge wins over what touches it.
        resize_window(ui, window);
    }
}

impl Window {
    fn open(&mut self, ui: &Ui, page: Page) {
        if self.page != page {
            self.page = page;
            self.page_since = ui.input(|input| input.time);
            self.message = None;
            self.message_device = None;
        }
    }

    fn send(&mut self, request: Request) {
        if self.waiting.is_none() {
            self.message = None;
            self.message_device = None;
            self.worker.send(request.clone());
            self.waiting = Some(request);
        }
    }

    fn send_change(&mut self, change: Change) {
        if let Some(state) = &self.state {
            self.send(Request::Change {
                change,
                seen: state.mode,
                approved: None,
            });
        }
    }

    /// Whether a change can be sent now.
    fn is_free(&self) -> bool {
        self.waiting.is_none() && !self.is_stale
    }

    /// Takes the answer of the router, if there is one.
    fn receive(&mut self, ui: &Ui) {
        let Ok(reply) = self.worker.replies.try_recv() else {
            return;
        };
        if let Reply::Progress(step) = reply {
            // The answer is still to come.
            self.step = Some(step);
            return;
        }
        self.step = None;
        let request = self.waiting.take();
        match reply {
            Reply::Progress(_) => {}
            Reply::Allow(outcome) => self.receive_allow(ui, request, outcome),
            Reply::Done(state) => {
                self.set_state(state);
                let done = match request {
                    Some(Request::Connect { user, password, .. }) => {
                        // Only now is it sure that the password is right.
                        let result = self.keep_login(user, password);
                        forget_password(ui.ctx(), &mut self.password);
                        self.open(ui, Page::Devices);
                        self.message = result.err().map(|error| (false, format!("{error:#}.")));
                        return;
                    }
                    Some(Request::Change { change, .. }) => Some(match change {
                        Change::Add(mac) => {
                            self.new_mac.clear();
                            format!("{mac} is now in the list of the router.")
                        }
                        Change::Remove(mac) => format!("{mac} is no longer in the list."),
                        Change::SetMode(mode) => {
                            format!("The router now uses: {}.", mode_name(mode))
                        }
                    }),
                    _ => None,
                };
                self.message = done.map(|text| (true, text));
            }
            Reply::Ask(state, verdict) => {
                self.set_state(state);
                if let Some(Request::Change { change, seen, .. }) = request {
                    self.dialog = dialog(change, seen, verdict);
                }
            }
            Reply::ModeChanged(state) => {
                self.set_state(state);
                let text = "Nothing was sent: the mode of the router had changed. \
                            Look at it and try again.";
                self.message = Some((false, text.to_owned()));
            }
            Reply::Failed(error) => {
                match error {
                    RouterError::WrongPassword | RouterError::LoggedOut => {
                        self.state = None;
                        self.open(ui, Page::Connection);
                    }
                    RouterError::Refused(_) => {}
                    _ => self.is_stale = true,
                }
                self.message = Some((false, error.to_string()));
            }
        }
    }

    fn receive_allow(&mut self, ui: &Ui, request: Option<Request>, outcome: Outcome) {
        let Some(Request::Allow(plan)) = request else {
            return;
        };
        match outcome {
            Outcome::Done(state) => {
                let count = state.list.len();
                self.set_state(state);
                let devices = if count == 1 { "device" } else { "devices" };
                let text =
                    format!("Allow listed is on. Only the {count} listed {devices} can connect.");
                self.message = Some((true, text));
            }
            Outcome::Changed(state) => {
                self.set_state(state);
                self.ask_allow(&plan.without);
                if let Some(dialog) = &mut self.allow {
                    dialog.is_repeated = true;
                }
            }
            Outcome::Stopped { step, error } => {
                if matches!(error, RouterError::WrongPassword | RouterError::LoggedOut) {
                    self.state = None;
                    self.open(ui, Page::Connection);
                }
                self.is_stale = true;
                let text = match step {
                    Step::TurnOff | Step::TurnOn => error.to_string(),
                    Step::Add(mac, ..) => {
                        self.message_device = Some(mac);
                        let off = if plan.seen == Mode::DenyListed {
                            " The mode is Off now."
                        } else {
                            ""
                        };
                        format!(
                            "Allow listed was not turned on, because this device was not \
                             added.{off} {error}"
                        )
                    }
                };
                self.message = Some((false, text));
            }
        }
    }

    /// Opens the question for "Allow listed". The devices in `without` are not chosen.
    fn ask_allow(&mut self, without: &[Mac]) {
        let Some(state) = &self.state else { return };
        match guard::wifi_macs() {
            Ok(own) => self.allow = Some(AllowDialog::new(state, &own, without)),
            Err(error) => self.message = Some((false, format!("{error:#}."))),
        }
    }

    /// The name of the user, or the one from the router, or the address.
    fn name_of(&self, mac: Mac) -> String {
        if let Some(name) = self.names.get(mac) {
            return name.to_owned();
        }
        let mut devices = self.state.iter().flat_map(|state| &state.devices);
        devices
            .find(|device| device.mac == mac && !device.name.is_empty())
            .map_or(mac.to_string(), |device| device.name.clone())
    }

    /// Fills in what Windows keeps. It is sent only when the user clicks Connect, because another
    /// network can have another router at the same address.
    fn fill_login(&mut self) {
        match login::load(login::TARGET) {
            Ok(Some(login)) => {
                self.address = login.address;
                self.user = login.user;
                self.password = login.password;
                self.saves_password = true;
            }
            Ok(None) => self.saves_password = false,
            Err(error) => self.message = Some((false, format!("{error:#}."))),
        }
    }

    /// Saves the login that just worked, or deletes the saved one.
    fn keep_login(&self, user: String, password: String) -> Result<()> {
        if !self.saves_password {
            return login::delete(login::TARGET);
        }
        let login = Login {
            address: self.address.trim().to_owned(),
            user,
            password,
        };
        login::save(login::TARGET, &login)
    }

    fn set_state(&mut self, state: State) {
        self.state = Some(state);
        self.is_stale = false;
    }

    fn draw_sidebar(&mut self, ui: &mut Ui) {
        // Selectable text would not let the mouse move the window.
        ui.style_mut().interaction.selectable_labels = false;
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.add(Image::new(&self.logo).fit_to_exact_size(Vec2::splat(24.0)));
            let title = RichText::new("AS Router").font(theme::bold(18.0));
            ui.label(title.color(theme::TEXT));
        });
        ui.add_space(14.0);
        // The mark of the open page slides from one page to the next.
        let index = PAGES.iter().position(|(page, ..)| *page == self.page);
        let id = ui.scope_id().with("mark");
        let index = theme::glide(ui.ctx(), id, index.unwrap_or(0) as f32);
        let step = PAGE_BUTTON_HEIGHT + ui.spacing().item_spacing.y;
        let top = ui.cursor().min + vec2(0.0, index * step);
        let size = vec2(ui.available_width(), PAGE_BUTTON_HEIGHT);
        draw_mark(ui, Rect::from_min_size(top, size));
        for (page, icon, name) in PAGES {
            if draw_page_button(ui, icon, name, page == self.page) {
                self.open(ui, page);
            }
        }
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                let (text, color) = if self.state.is_some() {
                    ("Connected", theme::SUCCESS)
                } else {
                    ("Not connected", theme::DISABLED)
                };
                let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 4.0, color);
                ui.label(RichText::new(text).size(13.0).color(theme::MUTED));
            });
        });
    }

    /// Draws the title of a page, with Refresh when there is something to refresh.
    fn draw_header(&mut self, ui: &mut Ui, title: &str, description: &str) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                let title = RichText::new(title).font(theme::bold(26.0));
                ui.label(title.color(theme::TEXT));
                ui.label(RichText::new(description).color(theme::MUTED));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if self.waiting.is_some() {
                    ui.add(Spinner::new().size(20.0).color(theme::accent(ui)));
                } else if self.state.is_some() && ui.button("Refresh").clicked() {
                    self.send(Request::Refresh);
                }
            });
        });
        if let Some(step) = self.step {
            let text = match step {
                Step::TurnOff => "Turning the list off, so that no device is denied.".to_owned(),
                Step::Add(_, number, count) => format!("Adding {number} of {count}:"),
                Step::TurnOn => "Turning on Allow listed.".to_owned(),
            };
            ui.add_space(6.0);
            ui.label(
                RichText::new(text)
                    .font(theme::bold(14.0))
                    .color(theme::TEXT),
            );
            if let Step::Add(mac, ..) = step {
                self.draw_name(ui, mac);
            }
        }
        if matches!(
            self.waiting,
            Some(Request::Change { .. } | Request::Allow(_))
        ) {
            draw_note(
                ui,
                "Waiting for the router. It restarts its Wi-Fi after a change, \
                 which can take 40 seconds.",
            );
        }
        if let Some((is_success, text)) = &self.message {
            ui.add_space(8.0);
            let color = if *is_success {
                theme::SUCCESS
            } else {
                theme::ERROR
            };
            ui.colored_label(color, text);
            if let Some(mac) = self.message_device {
                self.draw_name(ui, mac);
            }
        }
    }

    /// Draws the name of a device on its own line, because a name can be Arabic.
    fn draw_name(&self, ui: &mut Ui, mac: Mac) {
        let name = self.name_of(mac);
        draw_line(ui, &name, theme::bold(14.0), theme::TEXT);
    }

    fn draw_devices(&mut self, ui: &mut Ui) {
        self.draw_header(ui, "Devices", "The devices that the router knows now.");
        let Some(state) = self.state.clone() else {
            return self.draw_not_connected(ui);
        };
        if state.devices.is_empty() {
            return draw_note(ui, "The router shows no devices.");
        }
        let is_free = self.is_free();
        let mut chosen = None;
        let mut renamed = None;
        for (title, is_wireless) in [("Wi-Fi", true), ("Cable, or not connected", false)] {
            let devices = state.devices.iter();
            let devices: Vec<_> = devices
                .filter(|device| device.is_wireless == is_wireless)
                .collect();
            if devices.is_empty() {
                continue;
            }
            draw_group(ui, title, |ui| {
                for (index, device) in devices.into_iter().enumerate() {
                    if index > 0 {
                        draw_separator(ui);
                    }
                    let details = device_details(device);
                    let own_name = self.names.get(device.mac);
                    draw_device_row(ui, device, own_name, &details, |ui| {
                        if draw_rename_button(ui, device.mac) {
                            renamed = Some(device.mac);
                        }
                        if state.list.contains(&device.mac) {
                            let text = RichText::new("In the list").color(theme::SUCCESS);
                            ui.label(text);
                            return;
                        }
                        ui.push_id(device.mac, |ui| {
                            if draw_button(ui, "Add", ButtonKind::Main, is_free) {
                                chosen = Some(device.mac);
                            }
                        });
                    });
                }
            });
        }
        if let Some(mac) = chosen {
            self.send_change(Change::Add(mac));
        }
        if let Some(mac) = renamed {
            self.ask_name(mac);
        }
    }

    fn draw_list(&mut self, ui: &mut Ui) {
        let description = "Which devices can use the Wi-Fi. A cable always works.";
        self.draw_header(ui, "Access list", description);
        let Some(state) = self.state.clone() else {
            return self.draw_not_connected(ui);
        };
        let is_free = self.is_free();
        let mut mode = state.mode;
        draw_group(ui, "Mode", |ui| {
            let description = match mode {
                Mode::Off => "Every device can connect",
                Mode::AllowListed => "Only the devices in the list can connect",
                Mode::DenyListed => "The devices in the list cannot connect",
            };
            draw_row(ui, mode_name(mode), description, |ui| {
                ui.add_enabled_ui(is_free, |ui| draw_modes(ui, &mut mode));
            });
        });
        if mode != state.mode {
            if mode == Mode::AllowListed {
                self.ask_allow(&[]);
            } else {
                self.send_change(Change::SetMode(mode));
            }
        }

        let mut added = None;
        draw_group(ui, "Add an address", |ui| {
            let description = "Such as AA:BB:CC:DD:EE:F0";
            draw_row(ui, "MAC address", description, |ui| {
                let is_ready = is_free && !self.new_mac.trim().is_empty();
                let is_clicked = draw_button(ui, "Add", ButtonKind::Main, is_ready);
                let is_entered = draw_field(ui, &mut self.new_mac, "");
                if is_clicked || (is_entered && is_ready) {
                    added = Some(self.new_mac.parse::<Mac>());
                }
            });
        });
        match added {
            Some(Ok(mac)) => self.send_change(Change::Add(mac)),
            Some(Err(error)) => self.message = Some((false, format!("{error}."))),
            None => {}
        }

        if state.list.is_empty() {
            return draw_note(ui, "The list is empty.");
        }
        let mut removed = None;
        let mut renamed = None;
        draw_group(ui, "In the list", |ui| {
            for (index, mac) in state.list.iter().enumerate() {
                if index > 0 {
                    draw_separator(ui);
                }
                let device = state.devices.iter().find(|device| device.mac == *mac);
                let unknown = Device {
                    name: "Not connected now".to_owned(),
                    ip: String::new(),
                    mac: *mac,
                    is_wireless: false,
                };
                let (device, own_name) = (device.unwrap_or(&unknown), self.names.get(*mac));
                draw_device_row(ui, device, own_name, &mac.to_string(), |ui| {
                    if draw_rename_button(ui, *mac) {
                        renamed = Some(*mac);
                    }
                    ui.push_id(mac, |ui| {
                        if draw_button(ui, "Delete", ButtonKind::Normal, is_free) {
                            removed = Some(*mac);
                        }
                    });
                });
            }
        });
        if let Some(mac) = removed {
            self.send_change(Change::Remove(mac));
        }
        if let Some(mac) = renamed {
            self.ask_name(mac);
        }
    }

    fn draw_connection(&mut self, ui: &mut Ui) {
        let description = if self.saves_password {
            "Windows keeps the password, encrypted for your Windows account."
        } else {
            "The password is not saved. The program forgets it when it closes."
        };
        self.draw_header(ui, "Connection", description);
        if self.state.is_some() {
            let mut leaves = false;
            draw_group(ui, "Router", |ui| {
                draw_row(ui, "D-Link DSL-224", &self.address, |ui| {
                    let is_free = self.waiting.is_none();
                    leaves = draw_button(ui, "Disconnect", ButtonKind::Normal, is_free);
                });
            });
            if leaves {
                self.worker.send(Request::Disconnect);
                self.state = None;
                self.message = None;
                self.fill_login();
            }
            return;
        }
        let is_free = self.waiting.is_none();
        let mut is_entered = false;
        let mut is_switched = false;
        draw_group(ui, "Router", |ui| {
            ui.add_enabled_ui(is_free, |ui| {
                draw_row(ui, "Address", "On your home network", |ui| {
                    is_entered |= draw_field(ui, &mut self.address, "192.168.1.1");
                });
                draw_separator(ui);
                draw_row(ui, "User name", "The one of the router page", |ui| {
                    is_entered |= draw_field(ui, &mut self.user, "admin");
                });
                draw_separator(ui);
                draw_row(ui, "Password", "Not the one of the Wi-Fi", |ui| {
                    is_entered |= draw_password(ui, &mut self.password);
                });
                draw_separator(ui);
                let description = "Only this Windows account can read it";
                draw_row(ui, "Save the password", description, |ui| {
                    is_switched = ui.checkbox(&mut self.saves_password, "Save").changed();
                });
            });
        });
        if is_switched
            && !self.saves_password
            && let Err(error) = login::delete(login::TARGET)
        {
            self.message = Some((false, format!("{error:#}.")));
        }
        ui.add_space(18.0);
        let is_ready = is_free && !self.password.is_empty();
        let is_clicked = ui
            .with_layout(Layout::right_to_left(Align::Min), |ui| {
                draw_button(ui, "Connect", ButtonKind::Main, is_ready)
            })
            .inner;
        if is_clicked || (is_entered && is_ready) {
            match parse_address(&self.address) {
                Ok(address) => self.send(Request::Connect {
                    address,
                    user: self.user.clone(),
                    password: self.password.clone(),
                }),
                Err(error) => self.message = Some((false, error.to_string())),
            }
        }
    }

    fn draw_about(&mut self, ui: &mut Ui) {
        let before = self.settings.clone();
        self.about.draw_page(ui, &self.logo, &mut self.settings);
        if self.settings != before
            && let Err(error) = self.settings.save()
        {
            self.message = Some((false, format!("{error:#}.")));
        }
        if let Some((false, text)) = &self.message {
            ui.colored_label(theme::ERROR, text);
        }
    }

    fn draw_not_connected(&mut self, ui: &mut Ui) {
        ui.add_space(20.0);
        if draw_button(ui, "Connect to the router", ButtonKind::Main, true) {
            self.open(ui, Page::Connection);
        }
    }

    fn draw_dialog(&mut self, ui: &Ui) {
        let Some(dialog) = &self.dialog else { return };
        let modal = Modal::new(Id::unique("dialog")).frame(dialog_frame(ui));
        // Some(true) is yes.
        let response = modal.show(ui.ctx(), |ui| {
            ui.set_width(380.0);
            let title = RichText::new(&dialog.title).font(theme::bold(18.0));
            ui.label(title.color(theme::TEXT));
            ui.add_space(6.0);
            ui.label(RichText::new(&dialog.text).color(theme::MUTED));
            ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
                for device in &dialog.lost {
                    draw_device_line(ui, device, self.names.get(device.mac));
                }
            });
            ui.add_space(16.0);
            let mut answer = None;
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                if dialog.request.is_none() {
                    if draw_button(ui, "OK", ButtonKind::Main, true) {
                        answer = Some(false);
                    }
                    return;
                }
                if draw_button(ui, "Continue", ButtonKind::Main, true) {
                    answer = Some(true);
                }
                if draw_button(ui, "Cancel", ButtonKind::Normal, true) {
                    answer = Some(false);
                }
            });
            answer
        });
        let answer = match response.inner {
            None if response.should_close() => Some(false),
            answer => answer,
        };
        if let Some(is_yes) = answer
            && let Some(dialog) = self.dialog.take()
            && let Some(request) = dialog.request
            && is_yes
        {
            self.send(request);
        }
    }
}

impl Window {
    fn ask_name(&mut self, mac: Mac) {
        let mut devices = self.state.iter().flat_map(|state| &state.devices);
        let router_name = devices.find(|device| device.mac == mac);
        self.rename = Some(Rename {
            mac,
            router_name: router_name.map_or(String::new(), |device| device.name.clone()),
            text: self.names.get(mac).unwrap_or_default().to_owned(),
        });
    }

    fn draw_allow(&mut self, ui: &Ui) {
        let Some(dialog) = &mut self.allow else {
            return;
        };
        let names = &self.names;
        let modal = Modal::new(Id::unique("allow")).frame(dialog_frame(ui));
        // Some(true) is yes.
        let response = modal.show(ui.ctx(), |ui| {
            ui.set_width(460.0);
            let title = RichText::new("Who can use the Wi-Fi?").font(theme::bold(18.0));
            ui.label(title.color(theme::TEXT));
            ui.add_space(6.0);
            if dialog.is_repeated {
                let text = "The devices or the list changed meanwhile. Look at them again.";
                ui.colored_label(theme::ERROR, text);
            }
            let text = "Only these devices can connect afterwards. A device that is not \
                        connected now must be added later.";
            ui.label(RichText::new(text).color(theme::MUTED));
            ui.add_space(8.0);
            ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for choice in &mut dialog.choices {
                    draw_choice(ui, choice, names, dialog.seen);
                }
            });
            ui.add_space(14.0);
            let mut answer = None;
            let is_ready = dialog.choices.iter().any(|choice| choice.is_chosen);
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                if draw_button(ui, "Turn on Allow listed", ButtonKind::Main, is_ready) {
                    answer = Some(true);
                }
                if draw_button(ui, "Cancel", ButtonKind::Normal, true) {
                    answer = Some(false);
                }
            });
            answer
        });
        let answer = match response.inner {
            None if response.should_close() => Some(false),
            answer => answer,
        };
        if let Some(is_yes) = answer
            && let Some(dialog) = self.allow.take()
            && is_yes
        {
            self.send(Request::Allow(dialog.plan()));
        }
    }

    fn draw_rename(&mut self, ui: &Ui) {
        let Some(rename) = &mut self.rename else {
            return;
        };
        let modal = Modal::new(Id::unique("rename")).frame(dialog_frame(ui));
        // Some(true) is Save.
        let response = modal.show(ui.ctx(), |ui| {
            ui.set_width(380.0);
            let title = RichText::new("Name of the device").font(theme::bold(18.0));
            ui.label(title.color(theme::TEXT));
            ui.add_space(6.0);
            let text =
                "Only this program shows it. Leave it empty to use the name from the router.";
            ui.label(RichText::new(text).color(theme::MUTED));
            ui.add_space(10.0);
            let field = draw_name_field(ui, &mut rename.text);
            let is_entered = field.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
            if !is_entered && ui.memory(|memory| memory.focused().is_none()) {
                field.request_focus();
            }
            let from_router = if rename.router_name.is_empty() {
                rename.mac.to_string()
            } else {
                rename.router_name.clone()
            };
            draw_line(ui, &from_router, FontId::proportional(12.0), theme::MUTED);
            ui.add_space(12.0);
            let mut answer = is_entered.then_some(true);
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                if draw_button(ui, "Save", ButtonKind::Main, true) {
                    answer = Some(true);
                }
                if draw_button(ui, "Cancel", ButtonKind::Normal, true) {
                    answer = Some(false);
                }
            });
            answer
        });
        let answer = match response.inner {
            None if response.should_close() => Some(false),
            answer => answer,
        };
        if let Some(is_saved) = answer
            && let Some(rename) = self.rename.take()
            && is_saved
            && let Err(error) = self.names.set(rename.mac, &rename.text)
        {
            self.message = Some((false, format!("{error:#}.")));
        }
    }
}

/// Draws the field for a name. egui cannot show Arabic in a field, so then this draws the text
/// itself, and the cursor stays at its end.
fn draw_name_field(ui: &mut Ui, text: &mut String) -> egui::Response {
    let id = Id::unique("name");
    let is_arabic = text.chars().any(|letter| letter >= '\u{590}');
    ui.scope(|ui| {
        let mut field = TextEdit::singleline(text)
            .id(id)
            .char_limit(MAX_LENGTH)
            .margin(vec2(10.0, 8.0))
            .desired_width(f32::INFINITY);
        if is_arabic {
            field = field.text_color(Color32::TRANSPARENT);
            ui.visuals_mut().text_cursor.stroke.color = Color32::TRANSPARENT;
            let end = CCursorRange::one(CCursor::new(usize::MAX));
            if let Some(mut state) = TextEditState::load(ui.ctx(), id) {
                state.cursor.set_char_range(Some(end));
                state.store(ui.ctx(), id);
            }
        }
        let response = ui.add(field);
        if is_arabic {
            let inside = response.rect.shrink2(vec2(10.0, 4.0));
            let painter = ui.painter().with_clip_rect(inside);
            let line = arabic::layout(&painter, text, 15.0, f32::INFINITY);
            let top = inside.center().y - line.height() / 2.0;
            line.draw(&painter, pos2(inside.right() - 2.0, top), theme::TEXT);
            let left = inside.right() - 4.0 - line.width(&painter);
            let cursor = Stroke::new(1.5, theme::TEXT);
            if response.has_focus() {
                painter.vline(left.max(inside.left() + 1.0), inside.y_range(), cursor);
            }
        }
        response
    })
    .inner
}

fn dialog_frame(ui: &Ui) -> Frame {
    Frame::new()
        .fill(ui.visuals().window_fill)
        .stroke(Stroke::new(1.0, theme::BORDER))
        .corner_radius(14)
        .inner_margin(22)
}

fn blocked(text: String) -> Dialog {
    Dialog {
        title: "Not changed".to_owned(),
        text,
        lost: Vec::new(),
        request: None,
    }
}

fn mode_name(mode: Mode) -> &'static str {
    let mut modes = MODES.iter();
    modes
        .find(|(other, _)| *other == mode)
        .map_or("", |(_, name)| name)
}

fn device_name(device: &Device) -> &str {
    if device.name.is_empty() {
        "Unknown device"
    } else {
        &device.name
    }
}

fn device_details(device: &Device) -> String {
    if device.ip.is_empty() {
        device.mac.to_string()
    } else {
        format!("{}  ·  {}", device.ip, device.mac)
    }
}

/// The question or the explanation for `verdict`. None if there is nothing to ask.
fn dialog(change: Change, seen: Mode, verdict: Verdict) -> Option<Dialog> {
    let lost = match verdict {
        Verdict::Allowed => return None,
        Verdict::Blocked(reason) => return Some(blocked(reason.to_owned())),
        Verdict::Confirm(lost) => lost,
    };
    let title = match change {
        Change::Add(mac) if seen == Mode::DenyListed => format!("Deny {mac}?"),
        Change::Add(mac) => format!("Add {mac}?"),
        Change::Remove(mac) => format!("Delete {mac}?"),
        Change::SetMode(mode) => format!("Change to {}?", mode_name(mode)),
    };
    let text = if lost.is_empty() {
        "No device that is connected now loses the Wi-Fi."
    } else {
        "These devices lose the Wi-Fi:"
    };
    Some(Dialog {
        title,
        text: text.to_owned(),
        request: Some(Request::Change {
            change,
            seen,
            approved: Some(lost.iter().map(|device| device.mac).collect()),
        }),
        lost,
    })
}

const PASSWORD_ID: &str = "password";

/// Clears the password, also in what Ctrl+Z would bring back.
fn forget_password(ctx: &egui::Context, password: &mut String) {
    password.clear();
    ctx.data_mut(|data| data.remove::<TextEditState>(Id::unique(PASSWORD_ID)));
}

/// Draws one line of text at `left_center`, up to `width`. Names can be Arabic.
fn draw_text(
    ui: &Ui,
    left_center: egui::Pos2,
    width: f32,
    text: &str,
    font: FontId,
    color: Color32,
) {
    let area = Rect::from_min_max(
        left_center - vec2(0.0, 20.0),
        left_center + vec2(width.max(0.0), 20.0),
    );
    let painter = ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
    // What Inter has, and "·" and "…".
    if text
        .chars()
        .all(|letter| letter < '\u{590}' || letter == '…')
    {
        painter.text(left_center, Align2::LEFT_CENTER, text, font, color);
        return;
    }
    let line = arabic::layout(&painter, text, font.size, f32::INFINITY);
    let right = left_center.x + line.width(&painter).min(width);
    let top = left_center.y - line.height() / 2.0;
    line.draw(&painter, pos2(right, top), color);
}

/// Draws a device with its check box. A click anywhere on the line changes it.
fn draw_choice(ui: &mut Ui, choice: &mut Choice, names: &Names, seen: Mode) {
    let size = vec2(ui.available_width(), 46.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let id = ui.scope_id().with(("choice", choice.device.mac));
    let is_free = choice.kind == ChoiceKind::New;
    let sense = if is_free {
        Sense::click()
    } else {
        Sense::hover()
    };
    let line = ui.interact(rect, id, sense);
    if line.clicked() {
        choice.is_chosen = !choice.is_chosen;
    }
    if is_free {
        line.on_hover_cursor(CursorIcon::PointingHand);
    }
    let mac = choice.device.mac;
    let (note, color) = match choice.kind {
        ChoiceKind::ThisComputer => ("This computer", theme::SUCCESS),
        ChoiceKind::Listed if seen == Mode::DenyListed => {
            ("Denied until now, will be allowed", theme::ERROR)
        }
        ChoiceKind::Listed => ("In the list", theme::SUCCESS),
        ChoiceKind::New if mac.is_random() => ("Its address can change", theme::MUTED),
        ChoiceKind::New => ("", theme::MUTED),
    };
    let small = FontId::proportional(12.0);
    let note = ui.painter().text(
        rect.right_center() - vec2(12.0, 0.0),
        Align2::RIGHT_CENTER,
        note,
        small.clone(),
        color,
    );
    let box_rect = Rect::from_center_size(rect.left_center() + vec2(12.0, 0.0), Vec2::splat(20.0));
    // A child that takes no space, because the line has its space already.
    let mut child = ui.new_child(UiBuilder::new().max_rect(box_rect));
    child.add_enabled_ui(is_free, |ui| {
        ui.checkbox(&mut choice.is_chosen, "");
    });
    let left = rect.left_center() + vec2(34.0, 0.0);
    let width = note.left() - left.x - 12.0;
    let router_name = device_name(&choice.device);
    let own_name = names.get(mac);
    let name = own_name.unwrap_or(router_name);
    let up = vec2(0.0, -9.0);
    draw_text(ui, left + up, width, name, theme::bold(14.0), theme::TEXT);
    let mac = mac.to_string();
    draw_text(ui, left - up, 130.0, &mac, small.clone(), theme::MUTED);
    if own_name.is_some_and(|name| name != router_name) {
        let left = left - up + vec2(134.0, 0.0);
        draw_text(ui, left, width - 134.0, router_name, small, theme::MUTED);
    }
}

/// Draws one line in a dialog.
fn draw_line(ui: &mut Ui, text: &str, font: FontId, color: Color32) {
    let size = vec2(ui.available_width(), 24.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    draw_text(ui, rect.left_center(), rect.width(), text, font, color);
}

/// Draws a device in a dialog.
fn draw_device_line(ui: &mut Ui, device: &Device, own_name: Option<&str>) {
    let size = vec2(ui.available_width(), 26.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let left = rect.left_center();
    let name = own_name.unwrap_or(device_name(device));
    let half = rect.width() / 2.0;
    draw_text(ui, left, half - 8.0, name, theme::bold(14.0), theme::TEXT);
    let font = FontId::proportional(13.0);
    let mac = device.mac.to_string();
    draw_text(ui, left + vec2(half, 0.0), half, &mac, font, theme::MUTED);
}

fn draw_note(ui: &mut Ui, text: &str) {
    ui.add_space(10.0);
    ui.add(Label::new(RichText::new(text).size(13.0).color(theme::MUTED)).wrap());
}

/// Draws a button and returns whether it was clicked.
fn draw_button(ui: &mut Ui, text: &str, kind: ButtonKind, is_enabled: bool) -> bool {
    if !is_enabled {
        ui.add_enabled(false, Button::new(text).min_size(vec2(82.0, 34.0)));
        return false;
    }
    let font = theme::bold(14.0);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), font.clone(), theme::TEXT);
    let size = vec2((galley.rect.width() + 32.0).max(82.0), 34.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, text));
    let color = theme::button(ui, rect, &response, kind);
    let center = rect.center();
    ui.painter()
        .text(center, Align2::CENTER_CENTER, text, font, color);
    if response.has_focus() {
        let ring = Stroke::new(1.5, theme::TEXT);
        ui.painter().rect_stroke(rect, 9, ring, StrokeKind::Inside);
    }
    response.clicked()
}

/// Draws a field for one line, and returns whether Enter was pressed in it.
fn draw_field(ui: &mut Ui, text: &mut String, hint: &'static str) -> bool {
    show_field(ui, TextEdit::singleline(text).hint_text(hint))
}

fn draw_password(ui: &mut Ui, password: &mut String) -> bool {
    let field = TextEdit::singleline(password).password(true);
    show_field(ui, field.id(Id::unique(PASSWORD_ID)))
}

fn show_field(ui: &mut Ui, field: TextEdit) -> bool {
    let field = field.char_limit(200).margin(vec2(10.0, 8.0));
    let response = ui.add(field.desired_width(220.0));
    response.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter))
}

/// Draws a titled card around the rows that `add_rows` draws.
fn draw_group(ui: &mut Ui, title: &str, add_rows: impl FnOnce(&mut Ui)) {
    ui.add_space(20.0);
    let title = RichText::new(title).font(theme::bold(13.5));
    ui.label(title.color(theme::MUTED));
    ui.add_space(4.0);
    Frame::new()
        .fill(theme::PANEL)
        .stroke(Stroke::new(1.0, theme::PANEL_BORDER))
        .corner_radius(14)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            add_rows(ui);
        });
}

/// Draws a name and its description on the left, and a control on the right.
fn draw_row(ui: &mut Ui, title: &str, description: &str, add_control: impl FnOnce(&mut Ui)) {
    let lines = [
        (-10.0, title, theme::bold(15.0), theme::TEXT),
        (11.0, description, FontId::proportional(13.0), theme::MUTED),
    ];
    draw_lines(ui, ROW_HEIGHT, &lines, add_control);
}

/// Draws a device. The name from the router is smaller when the user gave another one.
fn draw_device_row(
    ui: &mut Ui,
    device: &Device,
    own_name: Option<&str>,
    details: &str,
    add_control: impl FnOnce(&mut Ui),
) {
    let router_name = device_name(device);
    let Some(own_name) = own_name.filter(|name| *name != router_name) else {
        return draw_row(ui, router_name, details, add_control);
    };
    let lines = [
        (-20.0, own_name, theme::bold(15.0), theme::TEXT),
        (0.0, router_name, FontId::proportional(12.0), theme::MUTED),
        (20.0, details, FontId::proportional(13.0), theme::MUTED),
    ];
    draw_lines(ui, TALL_ROW_HEIGHT, &lines, add_control);
}

/// Draws a row. Each line has its distance from the middle, its text, its font and its color.
fn draw_lines(
    ui: &mut Ui,
    height: f32,
    lines: &[(f32, &str, FontId, Color32)],
    add_control: impl FnOnce(&mut Ui),
) {
    let size = vec2(ui.available_width(), height);
    let (row, _) = ui.allocate_exact_size(size, Sense::hover());
    let inside = row.shrink2(vec2(ROW_PADDING, 0.0));
    let middle = inside.left_center();
    let width = inside.width() - CONTROL_WIDTH;
    for (offset, text, font, color) in lines {
        let left_center = middle + vec2(0.0, *offset);
        draw_text(ui, left_center, width, text, font.clone(), *color);
    }
    let layout = Layout::right_to_left(Align::Center);
    ui.scope_builder(UiBuilder::new().max_rect(inside).layout(layout), |ui| {
        ui.spacing_mut().item_spacing.x = 12.0;
        add_control(ui);
    });
}

/// Draws the pencil of a device, and returns whether it was clicked.
fn draw_rename_button(ui: &mut Ui, mac: Mac) -> bool {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(34.0), Sense::hover());
    let id = ui.scope_id().with(("rename", mac));
    let response = ui.interact(rect, id, Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Rename"));
    let color = theme::button(ui, rect, &response, ButtonKind::Flat);
    let (center, font) = (rect.center(), theme::icon(17.0));
    ui.painter()
        .text(center, Align2::CENTER_CENTER, "\u{e3b4}", font, color);
    if response.has_focus() {
        let ring = Stroke::new(1.5, theme::TEXT);
        ui.painter().rect_stroke(rect, 9, ring, StrokeKind::Inside);
    }
    response.on_hover_text("Rename").clicked()
}

fn draw_separator(ui: &mut Ui) {
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    let color = theme::PANEL_BORDER.gamma_multiply(0.7);
    ui.painter().rect_filled(line, 0, color);
}

/// Marks what is chosen in a list, with the accent color.
fn draw_mark(ui: &Ui, rect: Rect) {
    let accent = theme::accent(ui);
    let border = Stroke::new(1.0, accent.gamma_multiply(0.55));
    let fill = accent.gamma_multiply(0.26);
    ui.painter().rect(rect, 9, fill, border, StrokeKind::Inside);
}

/// Draws the modes next to each other. The mark slides to the one that the router uses.
fn draw_modes(ui: &mut Ui, mode: &mut Mode) {
    const WIDTH: f32 = 92.0;
    let size = vec2(WIDTH * MODES.len() as f32 + 6.0, 34.0);
    let (area, _) = ui.allocate_exact_size(size, Sense::hover());
    let border = Stroke::new(1.0, theme::PANEL_BORDER);
    ui.painter()
        .rect(area, 10, theme::PANEL, border, StrokeKind::Inside);
    let part = |index: f32| {
        let left_top = area.min + vec2(3.0 + index * WIDTH, 3.0);
        Rect::from_min_size(left_top, vec2(WIDTH, 28.0))
    };
    let index = MODES.iter().position(|(other, _)| other == mode);
    let id = ui.scope_id().with("mode");
    let index = theme::glide(ui.ctx(), id, index.unwrap_or(0) as f32);
    draw_mark(ui, part(index));
    for (index, (option, name)) in MODES.into_iter().enumerate() {
        let rect = part(index as f32);
        let response = ui
            .interact(rect, ui.scope_id().with(name), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let is_chosen = option == *mode;
        response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, is_chosen, name));
        if response.has_focus() {
            let ring = Stroke::new(1.5, theme::TEXT);
            ui.painter().rect_stroke(rect, 9, ring, StrokeKind::Inside);
        }
        let color = if is_chosen || response.hovered() {
            theme::TEXT
        } else {
            theme::MUTED
        };
        let (center, font) = (rect.center(), FontId::proportional(13.0));
        ui.painter()
            .text(center, Align2::CENTER_CENTER, name, font, color);
        if response.clicked() {
            *mode = option;
        }
    }
}

fn is_maximized(ui: &Ui) -> bool {
    ui.input(|input| input.viewport().maximized == Some(true))
}

/// Moves the window with the strip `title`. Windows does the moving, so it also snaps.
fn move_window(ui: &Ui, title: Rect) {
    let strip = ui.interact(title, Id::unique("title"), Sense::CLICK | Sense::DRAG);
    if strip.double_clicked() {
        ui.send_viewport_cmd(ViewportCommand::Maximized(!is_maximized(ui)));
    } else if strip.drag_started_by(PointerButton::Primary) {
        ui.send_viewport_cmd(ViewportCommand::StartDrag);
    }
}

/// Draws the buttons at the top right. As in other programs, Tab does not reach them.
fn draw_window_buttons(ui: &Ui, window: Rect) {
    const SIZE: Vec2 = vec2(40.0, 32.0);
    let is_maximized = is_maximized(ui);
    let (resize_icon, resize_name) = if is_maximized {
        ("\u{e1ca}", "Restore")
    } else {
        ("\u{e45e}", "Maximize")
    };
    let mut right_top = window.right_top() + vec2(-8.0, 8.0);
    for (icon, name, kind, command) in [
        (
            "\u{e4f6}",
            "Close",
            ButtonKind::Close,
            ViewportCommand::Close,
        ),
        (
            resize_icon,
            resize_name,
            ButtonKind::Flat,
            ViewportCommand::Maximized(!is_maximized),
        ),
        (
            "\u{e32a}",
            "Minimize",
            ButtonKind::Flat,
            ViewportCommand::Minimized(true),
        ),
    ] {
        let rect = Rect::from_min_size(right_top - vec2(SIZE.x, 0.0), SIZE);
        right_top.x -= SIZE.x + 2.0;
        let button = ui.interact(rect, Id::unique("window button").with(icon), Sense::CLICK);
        button.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
        let color = theme::button(ui, rect, &button, kind);
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            icon,
            theme::icon(15.0),
            color,
        );
        if button.on_hover_text(name).clicked() {
            ui.send_viewport_cmd(command);
        }
    }
}

/// Lets the mouse resize the window at its edges and corners.
fn resize_window(ui: &Ui, window: Rect) {
    if is_maximized(ui) {
        return;
    }
    let inside = window.shrink(EDGE);
    let edge = |x: Rangef, y: Rangef| Rect::from_x_y_ranges(x, y);
    let left = Rangef::new(window.left(), inside.left());
    let right = Rangef::new(inside.right(), window.right());
    let top = Rangef::new(window.top(), inside.top());
    let bottom = Rangef::new(inside.bottom(), window.bottom());
    let (width, height) = (inside.x_range(), inside.y_range());
    for (rect, direction, cursor) in [
        (
            edge(width, top),
            ResizeDirection::North,
            CursorIcon::ResizeNorth,
        ),
        (
            edge(width, bottom),
            ResizeDirection::South,
            CursorIcon::ResizeSouth,
        ),
        (
            edge(left, height),
            ResizeDirection::West,
            CursorIcon::ResizeWest,
        ),
        (
            edge(right, height),
            ResizeDirection::East,
            CursorIcon::ResizeEast,
        ),
        (
            edge(left, top),
            ResizeDirection::NorthWest,
            CursorIcon::ResizeNorthWest,
        ),
        (
            edge(right, top),
            ResizeDirection::NorthEast,
            CursorIcon::ResizeNorthEast,
        ),
        (
            edge(left, bottom),
            ResizeDirection::SouthWest,
            CursorIcon::ResizeSouthWest,
        ),
        (
            edge(right, bottom),
            ResizeDirection::SouthEast,
            CursorIcon::ResizeSouthEast,
        ),
    ] {
        let id = Id::unique("edge").with(direction as u8);
        let edge = ui.interact(rect, id, Sense::DRAG).on_hover_cursor(cursor);
        if edge.drag_started_by(PointerButton::Primary) {
            ui.send_viewport_cmd(ViewportCommand::BeginResize(direction));
        }
    }
}

/// Draws one line of the sidebar and returns whether it was clicked.
fn draw_page_button(ui: &mut Ui, icon: &str, name: &str, chosen: bool) -> bool {
    let size = vec2(ui.available_width(), PAGE_BUTTON_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    let painter = ui.painter();
    let hover = response.hovered() && !chosen;
    let hover = ui.ctx().animate_bool(response.id.with("hover"), hover);
    painter.rect_filled(rect, 9, theme::PANEL.gamma_multiply(hover));
    if response.has_focus() {
        let ring = Stroke::new(1.5, theme::accent(ui));
        painter.rect_stroke(rect, 9, ring, StrokeKind::Inside);
    }
    let color = theme::MUTED.lerp_to_gamma(theme::TEXT, if chosen { 1.0 } else { hover });
    let icon_color = if chosen { theme::TEXT } else { color };
    let middle = rect.left_center();
    painter.text(
        middle + vec2(12.0, 0.0),
        Align2::LEFT_CENTER,
        icon,
        theme::icon(19.0),
        icon_color,
    );
    painter.text(
        middle + vec2(44.0, 0.0),
        Align2::LEFT_CENTER,
        name,
        theme::bold(14.5),
        color,
    );
    response.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_does_not_come_back() {
        let ctx = egui::Context::default();
        let mut password = String::new();
        let mut time = 0.0;
        let mut frame = |password: &mut String, events: Vec<egui::Event>, forgets: bool| {
            // Enough time for a new step of Ctrl+Z.
            time += 2.0;
            let input = egui::RawInput {
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                draw_password(ui, password);
                ui.memory_mut(|memory| memory.request_focus(Id::unique(PASSWORD_ID)));
                if forgets {
                    forget_password(ui.ctx(), password);
                }
            });
            output.textures_delta.clear();
        };
        let undo = || egui::Event::Key {
            key: Key::Z,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        frame(&mut password, vec![], false);
        frame(
            &mut password,
            vec![egui::Event::Text("secret".into())],
            false,
        );
        assert_eq!(password, "secret");
        frame(&mut password, vec![], false);
        frame(&mut password, vec![], true);
        frame(&mut password, vec![], false);
        frame(&mut password, vec![undo()], false);
        assert_eq!(password, "");
    }

    #[test]
    fn allow_dialog_chooses_every_wifi_device() {
        let mac = |last: u8| format!("0200000000{last:02X}").parse::<Mac>().unwrap();
        let device = |last, is_wireless| Device {
            name: String::new(),
            ip: String::new(),
            mac: mac(last),
            is_wireless,
        };
        let state = State {
            mode: Mode::Off,
            list: vec![mac(3)],
            devices: vec![
                device(1, true),
                device(2, true),
                device(3, true),
                device(4, false),
                device(5, true),
            ],
        };
        // This computer is 5, and the user left out 2 before.
        let dialog = AllowDialog::new(&state, &[mac(5)], &[mac(2)]);
        let plan = dialog.plan();
        assert_eq!(plan.add, [mac(5), mac(1)]);
        assert_eq!(plan.without, [mac(2)]);
        assert_eq!(plan.listed, [mac(3)]);
        assert_eq!(dialog.choices.len(), 4);
    }
}
