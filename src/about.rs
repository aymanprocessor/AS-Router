//! The page about this program, and the way to its next version.

use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use anyhow::Result;
use eframe::egui::{
    self, Context, CursorIcon, FontId, Frame, Id, Image, Label, Margin, Rect, RichText, Role,
    Sense, Shadow, Spinner, Stroke, TextureHandle, Ui, Vec2, ViewportCommand, WidgetInfo, vec2,
};

use crate::settings::Settings;
use crate::theme::{self, ButtonKind};
use crate::update::{self, REPOSITORY, Update, Version};

const BUTTON_HEIGHT: f32 = 36.0;
/// With the space below it.
const BANNER_HEIGHT: f32 = 68.0;

/// What the threads tell the window.
enum Message {
    Checked(Result<Option<Update>>),
    /// How much is downloaded, from 0 to 1.
    Progress(f32),
    Installed(Result<()>),
}

#[derive(Default)]
enum State {
    #[default]
    Idle,
    /// `is_asked` when the user wants to see the result, even if it is an error.
    Checking {
        is_asked: bool,
    },
    UpToDate,
    Installing(f32),
    Failed(String),
}

#[derive(Default)]
pub struct About {
    state: State,
    update: Option<Update>,
    /// Whether this program can replace its own file. Otherwise the user downloads it.
    can_install: bool,
    /// The new version is in place. It starts when the router is not busy.
    is_installed: bool,
    /// Whether the router works on a change, which a restart would interrupt.
    pub is_busy: bool,
    /// Hides the banner until the window opens again.
    is_later: bool,
    messages: Option<Receiver<Message>>,
}

impl About {
    /// Looks for a new version in a thread.
    pub fn check(&mut self, ctx: &Context, is_asked: bool) {
        self.state = State::Checking { is_asked };
        self.run(ctx, |send| send(Message::Checked(update::check())));
    }

    fn install(&mut self, ctx: &Context, update: Update) {
        self.state = State::Installing(0.0);
        self.run(ctx, move |send| {
            let result = update::install(&update, |part| send(Message::Progress(part)));
            send(Message::Installed(result));
        });
    }

    fn run(&mut self, ctx: &Context, work: impl FnOnce(&dyn Fn(Message)) + Send + 'static) {
        let (sender, messages): (Sender<Message>, _) = mpsc::channel();
        self.messages = Some(messages);
        let ctx = ctx.clone();
        thread::spawn(move || {
            work(&|message| {
                // Fails when the window is closed. The message is not needed then.
                let _ = sender.send(message);
                ctx.request_repaint();
            });
        });
    }

    /// Takes what the threads found. After an update it starts the new version and closes the
    /// window, but not in the middle of a change of the router.
    pub fn update(&mut self, ctx: &Context) {
        let messages: Vec<_> = self.messages.iter().flat_map(Receiver::try_iter).collect();
        for message in messages {
            match message {
                Message::Checked(result) => self.checked(result),
                Message::Progress(part) => self.state = State::Installing(part),
                Message::Installed(Ok(())) => self.is_installed = true,
                Message::Installed(Err(error)) => self.state = State::Failed(format!("{error:#}")),
            }
        }
        if self.is_installed && !self.is_busy {
            self.is_installed = false;
            match update::start_again() {
                Ok(()) => ctx.send_viewport_cmd(ViewportCommand::Close),
                Err(error) => self.state = State::Failed(format!("{error:#}")),
            }
        }
    }

    fn checked(&mut self, result: Result<Option<Update>>) {
        let is_asked = matches!(self.state, State::Checking { is_asked: true });
        self.state = match result {
            Ok(None) if is_asked => State::UpToDate,
            Err(error) if is_asked => State::Failed(format!("{error:#}")),
            // What an older check found stays.
            Err(_) => return self.state = State::Idle,
            Ok(update) => {
                self.can_install = update.is_some() && update::can_install();
                self.update = update;
                State::Idle
            }
        };
    }

    /// Installs the update, or opens the page to download it.
    fn draw_update_button(&mut self, ui: &mut Ui, update: &Update) {
        let (icon, text) = if self.can_install {
            ("\u{e036}", "Restart & update")
        } else {
            ("\u{e20c}", "Get the update")
        };
        if draw_button(ui, icon, text, ButtonKind::Main) {
            if self.can_install {
                self.install(ui.ctx(), update.clone());
            } else {
                update::open_page(&update.page());
            }
        }
    }

    /// Draws the new version above a page, if there is one.
    pub fn draw_banner(&mut self, ui: &mut Ui, is_wanted: bool) {
        let update = self.update.clone().filter(|_| is_wanted && !self.is_later);
        let id = Id::unique("update banner");
        let shown = ui.ctx().animate_bool(id, update.is_some());
        let Some(update) = update else {
            return ui.add_space(shown * BANNER_HEIGHT);
        };
        let size = vec2(ui.available_width(), shown * BANNER_HEIGHT);
        let (space, _) = ui.allocate_exact_size(size, Sense::hover());
        let rect = Rect::from_min_size(space.min, vec2(size.x, BANNER_HEIGHT));
        let rect = rect.shrink2(vec2(32.0, 0.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            ui.multiply_opacity(shown);
            let accent = theme::accent(ui);
            Frame::new()
                .fill(accent.gamma_multiply(0.16))
                .stroke(Stroke::new(1.0, accent.gamma_multiply(0.45)))
                .corner_radius(12)
                .inner_margin(Margin::symmetric(14, 5))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let right = egui::Layout::right_to_left(egui::Align::Center);
                    ui.allocate_ui_with_layout(
                        vec2(ui.available_width(), BUTTON_HEIGHT),
                        right,
                        |ui| self.draw_banner_content(ui, &update),
                    );
                });
        });
    }

    /// From right to left.
    fn draw_banner_content(&mut self, ui: &mut Ui, update: &Update) {
        ui.spacing_mut().item_spacing.x = 6.0;
        let text = match &self.state {
            State::Installing(part) => installing(*part),
            State::Failed(error) => error.clone(),
            _ => format!("Version {} is ready", update.version),
        };
        if !matches!(self.state, State::Installing(_)) {
            if draw_button(ui, "\u{e4f6}", "", ButtonKind::Flat) {
                self.is_later = true;
            }
            self.draw_update_button(ui, update);
            if draw_button(ui, "", "What's new", ButtonKind::Flat) {
                update::open_page(&update.page());
            }
        }
        let left = egui::Layout::left_to_right(egui::Align::Center);
        ui.with_layout(left, |ui| {
            let icon = RichText::new("\u{e20c}").font(theme::icon(18.0));
            ui.label(icon.color(theme::accent(ui)));
            let text = RichText::new(text)
                .font(theme::bold(14.0))
                .color(theme::TEXT);
            ui.add(Label::new(text).truncate());
        });
    }

    pub fn draw_page(&mut self, ui: &mut Ui, logo: &TextureHandle, settings: &mut Settings) {
        ui.vertical_centered(|ui| {
            ui.add_space(18.0);
            draw_logo(ui, logo);
            ui.add_space(16.0);
            let name = RichText::new("AS Router").font(theme::bold(28.0));
            ui.label(name.color(theme::TEXT));
            let version = format!("Version {}", Version::current());
            ui.label(RichText::new(version).size(14.5).color(theme::MUTED));
            ui.add_space(10.0);
            self.draw_buttons(ui);
            ui.add_space(8.0);
            self.draw_state(ui);
            ui.add_space(16.0);

            ui.set_max_width(ui.available_width().min(460.0));
            let text = "Chooses which devices can use the Wi-Fi of a D-Link DSL-224 router.";
            ui.label(RichText::new(text).size(14.5).color(theme::MUTED));
            ui.add_space(20.0);
            let link = RichText::new("AS Router on GitHub").size(14.0);
            let link = Label::new(link.color(theme::TEXT).underline()).sense(Sense::click());
            let link = ui.add(link).on_hover_cursor(CursorIcon::PointingHand);
            if link.clicked() {
                update::open_page(REPOSITORY);
            }
            ui.add_space(6.0);
            let text = "Inter is used under the SIL Open Font License, and the Phosphor icons \
                        under the MIT License. This program does not belong to D-Link.";
            ui.label(RichText::new(text).size(12.5).color(theme::MUTED));
            ui.add_space(14.0);
            ui.checkbox(
                &mut settings.check_updates,
                "Check for updates at the start",
            )
            .on_hover_text("Asks GitHub. Nothing is installed by itself");
        });
    }

    fn draw_buttons(&mut self, ui: &mut Ui) {
        let id = ui.scope_id().with("buttons");
        // The width of the row is known only after it was drawn once.
        let width = ui.data(|data| data.get_temp::<f32>(id)).unwrap_or(0.0);
        let row = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add_space(((ui.available_width() - width) / 2.0).max(0.0));
            let row = ui.scope(|ui| {
                if matches!(self.state, State::Checking { .. } | State::Installing(_)) {
                    ui.add_sized(Vec2::splat(BUTTON_HEIGHT), Spinner::new().size(20.0));
                } else if let Some(update) = self.update.clone() {
                    self.draw_update_button(ui, &update);
                } else if draw_button(ui, "\u{e094}", "Check for updates", ButtonKind::Normal) {
                    self.check(ui.ctx(), true);
                }
                if draw_button(ui, "\u{e46a}", "What's new", ButtonKind::Flat) {
                    let releases = || format!("{REPOSITORY}/releases");
                    update::open_page(&self.update.as_ref().map_or_else(releases, Update::page));
                }
            });
            row.response.rect.width()
        });
        if row.inner != width {
            ui.data_mut(|data| data.insert_temp(id, row.inner));
            ui.ctx().request_discard("the buttons are centered now");
        }
    }

    fn draw_state(&self, ui: &mut Ui) {
        let (text, color) = match (&self.state, &self.update) {
            (State::Checking { .. }, _) => ("Checking…".to_owned(), theme::MUTED),
            (State::UpToDate, _) => ("This is the newest version".to_owned(), theme::MUTED),
            (State::Installing(part), _) => (installing(*part), theme::MUTED),
            (State::Failed(error), _) => (error.clone(), theme::ERROR),
            (State::Idle, Some(update)) => {
                (format!("Version {} is ready", update.version), theme::TEXT)
            }
            // Keeps the height, so that nothing moves when a check starts.
            (State::Idle, None) => (String::new(), theme::MUTED),
        };
        ui.label(RichText::new(text).size(14.0).color(color));
    }
}

fn installing(part: f32) -> String {
    if part < 1.0 {
        format!("Downloading… {:.0}%", part * 100.0)
    } else {
        "Installing… The program starts again by itself".to_owned()
    }
}

/// Draws the icon of the program, large and with a glow.
fn draw_logo(ui: &mut Ui, logo: &TextureHandle) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(96.0), Sense::hover());
    let glow = Shadow {
        offset: [0, 6],
        blur: 32,
        spread: 0,
        color: theme::accent(ui).gamma_multiply(0.4),
    };
    ui.painter().add(glow.as_shape(rect.shrink(6.0), 20));
    Image::new(logo).paint_at(ui, rect);
}

/// Draws a button with an icon, a text or both, and returns whether it was clicked.
fn draw_button(ui: &mut Ui, icon: &str, text: &str, kind: ButtonKind) -> bool {
    const PADDING: f32 = 13.0;
    const GAP: f32 = 7.0;
    let layout = |text: &str, font: FontId| {
        let color = egui::Color32::PLACEHOLDER;
        ui.painter().layout_no_wrap(text.to_owned(), font, color)
    };
    let (icon, label) = (
        layout(icon, theme::icon(17.0)),
        layout(text, theme::bold(14.0)),
    );
    let gap = if icon.size().x > 0.0 && label.size().x > 0.0 {
        GAP
    } else {
        0.0
    };
    let width = icon.size().x + gap + label.size().x;
    let size = vec2(width + 2.0 * PADDING, BUTTON_HEIGHT);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let name = if text.is_empty() { "Later" } else { text };
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));

    let color = theme::button(ui, rect, &response, kind);
    let painter = ui.painter();
    if response.has_focus() {
        let ring = Stroke::new(1.5, theme::TEXT);
        painter.rect_stroke(rect, 9, ring, egui::StrokeKind::Inside);
    }
    let left = rect.left_center() + vec2(PADDING, 0.0);
    let label_left = left + vec2(icon.size().x + gap, 0.0);
    for (left, galley) in [(left, icon), (label_left, label)] {
        painter.galley(left - vec2(0.0, galley.size().y / 2.0), galley, color);
    }
    response.on_hover_cursor(CursorIcon::PointingHand).clicked()
}
