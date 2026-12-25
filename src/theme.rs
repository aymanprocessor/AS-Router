//! Taken from AS OCR Tools, without its settings and without the glass on a captured screen.
//! The look of every window: colors, fonts, glass, animation and what egui's own widgets use.

use std::ptr;
use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Id,
    Mesh, Painter, Rect, Response, Rgba, Shadow, Shape, Stroke, TextStyle, Ui, ViewportCommand,
    epaint::text::VariationCoords, pos2, style::WidgetVisuals, vec2,
};
use windows_sys::Win32::Foundation::{HWND, LPARAM};
use windows_sys::Win32::Graphics::Dwm::{
    DWMSBT_TRANSIENTWINDOW, DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Controls::MARGINS;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumThreadWindows, SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
};
use windows_sys::core::BOOL;

use crate::arabic;

pub const ACCENT: Color32 = Color32::from_rgb(100, 89, 245);

pub const BACKGROUND: Color32 = Color32::from_rgb(13, 14, 18);
/// Dialogs and open lists.
const SURFACE: Color32 = Color32::from_rgb(24, 25, 33);
pub const BORDER: Color32 = Color32::from_rgb(46, 47, 60);
/// A group of settings, and its border. They let the glass behind them through.
pub const PANEL: Color32 = Color32::from_rgba_premultiplied(9, 9, 9, 9);
pub const PANEL_BORDER: Color32 = Color32::from_rgba_premultiplied(24, 24, 24, 24);

pub const TEXT: Color32 = Color32::from_rgb(242, 242, 246);
pub const MUTED: Color32 = Color32::from_rgb(166, 166, 182);
pub const DISABLED: Color32 = Color32::from_rgb(104, 104, 120);
pub const ERROR: Color32 = Color32::from_rgb(248, 113, 113);
pub const SUCCESS: Color32 = Color32::from_rgb(74, 222, 128);
/// Text on a light accent color.
const DARK_TEXT: Color32 = Color32::from_rgb(16, 17, 22);

pub const CONTROL: Color32 = Color32::from_rgb(38, 39, 50);
const CONTROL_HOVERED: Color32 = Color32::from_rgb(54, 55, 70);
const CONTROL_PRESSED: Color32 = Color32::from_rgb(31, 32, 41);
/// The button that closes a window, under the mouse. Red, as in every Windows program.
const CLOSE_HOVERED: Color32 = Color32::from_rgb(196, 43, 28);
const CLOSE_PRESSED: Color32 = Color32::from_rgb(158, 36, 24);

/// The "regular" Phosphor icons, <https://phosphoricons.com>, MIT license.
const ICONS: &[u8] = include_bytes!("../assets/Phosphor.ttf");
/// Every weight of Inter in one file, <https://rsms.me/inter>, SIL Open Font License.
const INTER: &[u8] = include_bytes!("../assets/Inter.ttf");
const ICON_FAMILY: &str = "icons";
const BOLD_FAMILY: &str = "bold";

/// Gives a window its look. Without `arabic_font`, `arabic::layout()` cannot be used.
pub fn apply(ctx: &egui::Context, arabic_font: Option<Vec<u8>>) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.send_viewport_cmd(ViewportCommand::SetTheme(egui::SystemTheme::Dark));
    ctx.set_fonts(fonts(arabic_font));
    let animates = animations_are_on();
    ctx.all_styles_mut(|style| {
        set_style(style, ACCENT);
        if !animates {
            style.animation_time = 0.0;
        }
    });
}

pub fn icon(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(ICON_FAMILY.into()))
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD_FAMILY.into()))
}

pub fn accent(ui: &Ui) -> Color32 {
    ui.visuals().selection.bg_fill
}

/// The color of text on the accent color.
pub fn on_accent(ui: &Ui) -> Color32 {
    ui.visuals().selection.stroke.color
}

/// White, or almost black, whichever is easier to read on `color`.
pub fn text_on(color: Color32) -> Color32 {
    let color = Rgba::from(color);
    let luminance = 0.2126 * color.r() + 0.7152 * color.g() + 0.0722 * color.b();
    if luminance > 0.2 { DARK_TEXT } else { TEXT }
}

// Glass

/// Draws light of the accent color that falls on `rect` from the top left.
pub fn ambient_light(painter: &Painter, rect: Rect, accent: Color32) {
    let bottom = rect.bottom().min(rect.top() + 320.0);
    let mut light = Mesh::default();
    for (position, strength) in [
        (rect.left_top(), 0.2),
        (rect.right_top(), 0.05),
        (pos2(rect.right(), bottom), 0.0),
        (pos2(rect.left(), bottom), 0.0),
    ] {
        light.colored_vertex(position, accent.gamma_multiply(strength));
    }
    light.add_triangle(0, 1, 2);
    light.add_triangle(0, 2, 3);
    painter.add(Shape::mesh(light));
}

/// Puts the blurred desktop behind the windows of this thread. Returns whether Windows can do it;
/// Windows 10 cannot. When the user has turned transparency off, Windows draws a plain color.
///
/// Only what the window leaves transparent shows it.
pub fn use_glass_windows() -> bool {
    unsafe extern "system" fn change(window: HWND, result: LPARAM) -> BOOL {
        // From the bottom, up past the top. A margin at the top would bring back the buttons of
        // the title bar of Windows.
        let everywhere = MARGINS {
            cxLeftWidth: 0,
            cxRightWidth: 0,
            cyTopHeight: 0,
            cyBottomHeight: 30_000,
        };
        let set = |attribute: i32, value: u32| {
            // SAFETY: Windows gave the handle, and both attributes are 4 bytes long.
            unsafe {
                DwmSetWindowAttribute(window, attribute as u32, ptr::from_ref(&value).cast(), 4)
            }
        };
        let is_done = set(DWMWA_SYSTEMBACKDROP_TYPE, DWMSBT_TRANSIENTWINDOW as u32) >= 0
            // SAFETY: Windows gave the handle, and `everywhere` lives during the call.
            && unsafe { DwmExtendFrameIntoClientArea(window, &everywhere) } >= 0;
        // Without the title bar of Windows the corners would be square.
        set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND as u32);
        if is_done {
            // SAFETY: this is the address of `is_glass` below, which outlives the call.
            unsafe { *(result as *mut bool) = true };
        }
        1
    }
    let mut is_glass = false;
    // SAFETY: `change` runs only during the call, and gets the address of `is_glass`.
    unsafe {
        EnumThreadWindows(
            GetCurrentThreadId(),
            Some(change),
            ptr::from_mut(&mut is_glass) as LPARAM,
        );
    }
    is_glass
}

// Animation. All of it stops when "Animation effects" is off in Windows.

fn animations_are_on() -> bool {
    let mut is_on: BOOL = 1;
    // SAFETY: this question writes one BOOL. When it fails, `is_on` keeps its value.
    unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            ptr::from_mut(&mut is_on).cast(),
            0,
        );
    }
    is_on != 0
}

/// How long something takes to appear or to move, in seconds.
fn duration(ctx: &egui::Context) -> f32 {
    ctx.global_style().animation_time * 2.4
}

/// How far something that appeared at the time `since` has come, from 0 to 1. It slows down at
/// the end.
pub fn progress(ctx: &egui::Context, since: f64) -> f32 {
    let duration = duration(ctx);
    let elapsed = (ctx.input(|input| input.time) - since) as f32;
    if elapsed >= duration {
        return 1.0;
    }
    ctx.request_repaint();
    1.0 - (1.0 - elapsed / duration).powi(3)
}

/// Moves to `value` in a short time instead of at once. The first value is used as it is.
pub fn glide(ctx: &egui::Context, id: Id, value: f32) -> f32 {
    /// Where the last move started, where it goes and when it started.
    type Move = (f32, f32, f64);
    let last: Option<Move> = ctx.data(|data| data.get_temp(id));
    let (from, to, since) = last.unwrap_or((value, value, 0.0));
    let current = egui::lerp(from..=to, progress(ctx, since));
    if last.is_none() || to != value {
        let now = ctx.input(|input| input.time);
        ctx.data_mut(|data| data.insert_temp::<Move>(id, (current, value, now)));
        ctx.request_repaint();
        // Without animation the move is already over.
        if duration(ctx) == 0.0 {
            return value;
        }
    }
    current
}

// Widgets

#[derive(Clone, Copy, PartialEq)]
pub enum ButtonKind {
    /// Has the accent color.
    Main,
    Normal,
    /// Has a background only under the mouse.
    Flat,
    /// Like `Flat`, but red.
    Close,
}

/// Draws the background of a button, and returns the color of its text.
pub fn button(ui: &Ui, rect: Rect, response: &Response, kind: ButtonKind) -> Color32 {
    let accent = accent(ui);
    let (idle, hovered, pressed) = match kind {
        ButtonKind::Main => (
            accent,
            accent.lerp_to_gamma(Color32::WHITE, 0.16),
            accent.lerp_to_gamma(Color32::BLACK, 0.18),
        ),
        ButtonKind::Normal => (CONTROL, CONTROL_HOVERED, CONTROL_PRESSED),
        ButtonKind::Flat => (Color32::TRANSPARENT, CONTROL_HOVERED, CONTROL_PRESSED),
        ButtonKind::Close => (Color32::TRANSPARENT, CLOSE_HOVERED, CLOSE_PRESSED),
    };
    let hover = ui
        .ctx()
        .animate_bool(response.id.with("hover"), response.hovered());
    let fill = if response.is_pointer_button_down_on() {
        pressed
    } else {
        idle.lerp_to_gamma(hovered, hover)
    };
    if kind == ButtonKind::Main {
        let glow = Shadow {
            offset: [0, 2],
            blur: 12,
            spread: 0,
            color: accent.gamma_multiply(0.35 + 0.25 * hover),
        };
        ui.painter().add(glow.as_shape(rect, 9));
    }
    ui.painter().rect_filled(rect, 9, fill);
    if kind == ButtonKind::Main {
        on_accent(ui)
    } else {
        TEXT
    }
}

fn fonts(arabic_font: Option<Vec<u8>>) -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let default = fonts.families[&FontFamily::Proportional].clone();
    let inter = |weight: f32| {
        FontData::from_static(INTER).tweak(FontTweak {
            coords: VariationCoords::new([(b"wght", weight)]),
            ..FontTweak::default()
        })
    };
    for (family, name, font) in [
        (FontFamily::Proportional, "regular", inter(400.0)),
        (
            FontFamily::Name(BOLD_FAMILY.into()),
            BOLD_FAMILY,
            inter(600.0),
        ),
    ] {
        let mut names = default.clone();
        fonts.font_data.insert(name.to_owned(), Arc::new(font));
        names.insert(0, name.to_owned());
        fonts.families.insert(family, names);
    }
    fonts.font_data.insert(
        ICON_FAMILY.to_owned(),
        Arc::new(FontData::from_static(ICONS)),
    );
    fonts.families.insert(
        FontFamily::Name(ICON_FAMILY.into()),
        vec![ICON_FAMILY.to_owned()],
    );
    if let Some(font) = arabic_font {
        arabic::add_font(&mut fonts, font);
    }
    fonts
}

fn set_style(style: &mut egui::Style, accent: Color32) {
    for text in [TextStyle::Body, TextStyle::Button] {
        style.text_styles.insert(text, FontId::proportional(14.0));
    }
    style.spacing.button_padding = vec2(12.0, 7.0);

    let visuals = &mut style.visuals;
    visuals.panel_fill = BACKGROUND;
    visuals.window_fill = SURFACE;
    visuals.window_stroke = Stroke::new(1.0, BORDER);
    visuals.menu_corner_radius = CornerRadius::same(12);
    visuals.selection.bg_fill = accent;
    visuals.selection.stroke = Stroke::new(1.0, text_on(accent));
    visuals.hyperlink_color = accent;

    let widget = |fill, border| WidgetVisuals {
        bg_fill: fill,
        weak_bg_fill: fill,
        bg_stroke: Stroke::new(1.0, border),
        corner_radius: CornerRadius::same(9),
        fg_stroke: Stroke::new(1.0, TEXT),
        expansion: 0.0,
    };
    let widgets = &mut visuals.widgets;
    widgets.noninteractive = widget(SURFACE, BORDER);
    widgets.inactive = widget(CONTROL, BORDER);
    widgets.hovered = widget(CONTROL_HOVERED, DISABLED);
    // Also the look of the widget that the keyboard has reached.
    widgets.active = widget(CONTROL_PRESSED, accent);
    widgets.open = widget(CONTROL_HOVERED, accent);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glide_reaches_the_new_value() {
        let ctx = egui::Context::default();
        let at = |time: f64, value: f32| {
            let input = egui::RawInput {
                time: Some(time),
                ..Default::default()
            };
            let mut result = 0.0;
            let mut output = ctx.run_ui(input, |ui| {
                result = glide(ui.ctx(), Id::unique("test"), value)
            });
            // egui checks that the fonts it made are not forgotten by mistake.
            output.textures_delta.clear();
            result
        };
        assert_eq!(at(0.0, 5.0), 5.0);
        assert_eq!(at(1.0, 9.0), 5.0);
        let middle = at(1.1, 9.0);
        assert!(middle > 5.0 && middle < 9.0, "{middle}");
        assert_eq!(at(2.0, 9.0), 9.0);

        ctx.all_styles_mut(|style| style.animation_time = 0.0);
        assert_eq!(at(3.0, 2.0), 2.0);
    }

    #[test]
    fn text_is_readable_on_the_accent() {
        let luminance = |color: Color32| {
            let color = Rgba::from(color);
            0.2126 * color.r() + 0.7152 * color.g() + 0.0722 * color.b()
        };
        let (text, back) = (luminance(text_on(ACCENT)), luminance(ACCENT));
        assert!((text.max(back) + 0.05) / (text.min(back) + 0.05) >= 4.0);
    }
}
