//! Colours, fonts and small styled widgets (same palette as the Python version).

use egui::{Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Margin, RichText, Stroke, Vec2};
use std::sync::Arc;

const fn hex(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

pub const BG: Color32 = hex(0x141618);
pub const SIDE: Color32 = hex(0x0e1012);
pub const CARD: Color32 = hex(0x1b1e21);
pub const HOVER: Color32 = hex(0x23272b);
pub const PANEL: Color32 = hex(0x1c1f22);
pub const PANEL2: Color32 = hex(0x24282c);
pub const FIELD: Color32 = hex(0x101214);
pub const BORDER: Color32 = hex(0x34393f);
pub const FG: Color32 = hex(0xe6e1d3);
pub const MUTED: Color32 = hex(0x8d9298);
pub const ACCENT: Color32 = hex(0xc9a85c);
pub const ACCENT_HI: Color32 = hex(0xe0c077);
pub const ACCENT_FG: Color32 = hex(0x17140c);
pub const SEL: Color32 = hex(0x4a3f22);
pub const OK: Color32 = hex(0x86b86b);
pub const WARN: Color32 = hex(0xe0a94a);
pub const ERROR: Color32 = hex(0xe06a5a);
pub const DISABLED: Color32 = hex(0x6b7076);

pub fn bold_family() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn setup(ctx: &egui::Context, scale_percent: i64) {
    let mut fonts = FontDefinitions::default();
    let add = |fonts: &mut FontDefinitions, name: &str, bytes: &'static [u8]| {
        fonts.font_data.insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    };
    add(&mut fonts, "inter", include_bytes!("../../assets/fonts/Inter-Regular.otf"));
    add(&mut fonts, "inter-semibold", include_bytes!("../../assets/fonts/Inter-SemiBold.otf"));
    add(&mut fonts, "dejavu", include_bytes!("../../assets/fonts/DejaVuSans.ttf"));
    // proportional: Inter, then DejaVu for symbols (● ▶ ⚠ …), then egui's own fonts (emoji)
    let prop = fonts.families.entry(FontFamily::Proportional).or_default();
    prop.insert(0, "inter".into());
    prop.insert(1, "dejavu".into());
    let mut bold = vec!["inter-semibold".to_string(), "dejavu".to_string()];
    bold.extend(fonts.families[&FontFamily::Proportional].iter().skip(2).cloned());
    fonts.families.insert(bold_family(), bold);
    fonts.families.entry(FontFamily::Monospace).or_default().push("dejavu".into());
    ctx.set_fonts(fonts);

    let scale = (scale_percent.clamp(50, 300) as f32) / 100.0;
    if (scale - 1.0).abs() > 0.01 {
        ctx.set_zoom_factor(scale);
    }

    // always dark, whatever the OS theme is (egui would otherwise switch to its light style)
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, visuals());
    ctx.set_visuals_of(egui::Theme::Light, visuals());
    ctx.all_styles_mut(|s| {
        use egui::TextStyle::*;
        s.text_styles.insert(Body, FontId::proportional(14.0));
        s.text_styles.insert(Button, FontId::proportional(14.0));
        s.text_styles.insert(Small, FontId::proportional(12.0));
        s.text_styles.insert(Monospace, FontId::monospace(12.5));
        s.text_styles.insert(Heading, FontId::new(22.0, bold_family()));
        s.spacing.item_spacing = Vec2::new(8.0, 6.0);
        s.spacing.button_padding = Vec2::new(12.0, 5.0);
        s.spacing.interact_size = Vec2::new(40.0, 28.0);
        s.spacing.menu_margin = Margin::same(6);
        s.spacing.scroll.bar_width = 8.0;
        s.spacing.scroll.floating = false;
        s.interaction.tooltip_delay = 0.35;
        s.interaction.selectable_labels = false;
    });
}

fn visuals() -> egui::Visuals {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = PANEL;
    v.window_stroke = Stroke::new(1.0, BORDER);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    v.extreme_bg_color = FIELD;
    v.faint_bg_color = hex(0x181b1e);
    v.code_bg_color = FIELD;
    v.hyperlink_color = ACCENT;
    v.warn_fg_color = WARN;
    v.error_fg_color = ERROR;
    v.override_text_color = None;
    v.selection.bg_fill = SEL;
    v.selection.stroke = Stroke::new(1.0, ACCENT_HI);
    v.text_cursor.stroke = Stroke::new(2.0, ACCENT);
    let r = CornerRadius::same(6);
    let w = &mut v.widgets;
    w.noninteractive.bg_fill = PANEL;
    w.noninteractive.weak_bg_fill = PANEL;
    w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    w.noninteractive.fg_stroke = Stroke::new(1.0, FG);
    w.noninteractive.corner_radius = r;
    w.inactive.bg_fill = PANEL2;
    w.inactive.weak_bg_fill = PANEL2;
    w.inactive.bg_stroke = Stroke::new(1.0, BORDER);
    w.inactive.fg_stroke = Stroke::new(1.0, FG);
    w.inactive.corner_radius = r;
    w.hovered.bg_fill = hex(0x2d3237);
    w.hovered.weak_bg_fill = hex(0x2d3237);
    w.hovered.bg_stroke = Stroke::new(1.0, hex(0x4a5057));
    w.hovered.fg_stroke = Stroke::new(1.5, FG);
    w.hovered.corner_radius = r;
    w.hovered.expansion = 0.0;
    w.active.bg_fill = hex(0x353b41);
    w.active.weak_bg_fill = hex(0x353b41);
    w.active.bg_stroke = Stroke::new(1.0, ACCENT);
    w.active.fg_stroke = Stroke::new(1.5, FG);
    w.active.corner_radius = r;
    w.active.expansion = 0.0;
    w.open.bg_fill = hex(0x2d3237);
    w.open.weak_bg_fill = hex(0x2d3237);
    w.open.bg_stroke = Stroke::new(1.0, BORDER);
    w.open.fg_stroke = Stroke::new(1.0, FG);
    w.open.corner_radius = r;
    v
}

// ------------------------------------------------------------------ helpers

pub fn bold(text: impl Into<String>) -> RichText {
    RichText::new(text).family(bold_family())
}

pub fn muted(text: impl Into<String>) -> RichText {
    RichText::new(text).color(MUTED)
}

pub fn small(text: impl Into<String>) -> RichText {
    RichText::new(text).size(12.0).color(MUTED)
}

pub fn title(text: impl Into<String>) -> RichText {
    RichText::new(text).family(bold_family()).size(22.0).color(FG)
}

pub fn section(text: impl Into<String>) -> RichText {
    RichText::new(text).family(bold_family()).size(15.0).color(FG)
}

/// Gold "primary" button.
pub fn accent_button(ui: &mut egui::Ui, text: &str, enabled: bool) -> egui::Response {
    let b = egui::Button::new(RichText::new(text).family(bold_family()).color(if enabled { ACCENT_FG } else { DISABLED }))
        .fill(if enabled { ACCENT } else { PANEL2 })
        .stroke(Stroke::NONE);
    let r = ui.add_enabled(enabled, b);
    if r.hovered() && enabled {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    r
}

/// Flat text button, used for links like "Change folder".
pub fn link(ui: &mut egui::Ui, text: &str) -> egui::Response {
    let r = ui.add(egui::Label::new(RichText::new(text).color(ACCENT)).sense(egui::Sense::click()));
    if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    r
}

/// Rounded card frame.
pub fn card() -> egui::Frame {
    egui::Frame::new().fill(CARD).stroke(Stroke::new(1.0, hex(0x262a2e))).corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(14))
}

/// Toggle chip (filters).
pub fn chip(ui: &mut egui::Ui, selected: bool, text: &str) -> egui::Response {
    let (fill, fg, stroke) = if selected { (SEL, ACCENT_HI, Stroke::new(1.0, ACCENT)) } else { (PANEL, MUTED, Stroke::new(1.0, BORDER)) };
    let b = egui::Button::new(RichText::new(text).color(fg).size(13.0)).fill(fill).stroke(stroke).corner_radius(CornerRadius::same(14));
    ui.add(b)
}

pub fn level_color(l: ctmm::util::Level) -> Color32 {
    use ctmm::util::Level;
    match l {
        Level::Info => FG,
        Level::Ok => OK,
        Level::Warn => WARN,
        Level::Error => ERROR,
    }
}
