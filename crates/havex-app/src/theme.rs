//! Havex desktop typography & dark-mode tonal hierarchy (`Inter` + `JetBrains Mono`).
//!
//! Design rules (Operate mode, Windows 100% DPI safe):
//! - Integer logical pixel sizes only (`11 / 12 / 14`), never fractional half-pixels.
//! - 3 embedded static `.ttf` faces (`Inter-Regular`, `Inter-Medium`, `JetBrainsMono-Regular`)
//!   with `egui` default fallback glyphs preserved for technical symbols (`±`, `Δ`, `▸`, `▾`, `↑`, `↓`).
//! - 3-level dark-mode tonal hierarchy (`TEXT_PRIMARY`, `TEXT_SECONDARY`, `TEXT_MUTED`)
//!   paired with size and weight so roles read at a glance without relying on 0.5–1px steps.

use egui::{Color32, FontData, FontDefinitions, FontFamily, FontId, RichText, TextStyle};
use std::sync::Arc;

/// Named `egui` font family for `Inter-Medium` (toolbar, tabs, buttons, section headers).
pub const FONT_UI_MEDIUM: &str = "ui-medium";

/// Micro role: 2D cross-section axis ticks, compact annotations (hard floor `11px`).
pub const SIZE_MICRO: f32 = 11.0;

/// Data & dense UI role: CAD layer tree, HUD, status bar, numeric inputs, toolbar/tab labels.
pub const SIZE_DATA: f32 = 12.0;

/// Primary UI label/body/button size (consistent `12px` across dense CAD panels).
pub const SIZE_UI: f32 = 12.0;

/// Panel & section heading size (`Inter-Medium`).
pub const SIZE_HEADING: f32 = 14.0;

/// Primary text on dark surfaces (~90% luminance).
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(230, 234, 240);

/// Secondary labels and metadata (~65% luminance).
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(156, 166, 180);

/// Muted grid ticks, units, and inactive metadata (~45% luminance).
pub const TEXT_MUTED: Color32 = Color32::from_rgb(112, 122, 138);

/// Semantic status colors for dialogs and inline feedback.
pub const COLOR_ERROR: Color32 = Color32::from_rgb(245, 110, 110);
pub const COLOR_WARNING: Color32 = Color32::from_rgb(245, 185, 85);
pub const COLOR_SUCCESS: Color32 = Color32::from_rgb(120, 215, 155);
pub const COLOR_INFO: Color32 = Color32::from_rgb(120, 190, 255);

/// Dark-mode panel, card, table, and floating tooltip surface tokens.
pub const SURFACE_CONSOLE: Color32 = Color32::from_rgb(16, 19, 24);
pub const SURFACE_TABLE_HEADER: Color32 = Color32::from_rgb(26, 28, 33);
pub const SURFACE_CARD: Color32 = Color32::from_rgb(30, 33, 39);
pub const SURFACE_ROW_STRIPE: Color32 = Color32::from_rgb(35, 38, 44);
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(56, 60, 68);
pub const BORDER_SWATCH: Color32 = Color32::from_rgb(90, 96, 108);
/// High-contrast (>= 7:1 vs white) dark header & body for viewport hover element tooltips.
pub const TOOLTIP_HEADER_BG: Color32 = Color32::from_rgb(66, 72, 82);
pub const TOOLTIP_BODY_BG: Color32 = Color32::from_rgba_premultiplied(27, 31, 36, 244);
pub const TOOLTIP_BORDER: Color32 = Color32::from_rgb(86, 94, 108);

/// Primary action button (calm accent blue with high-contrast white text).
pub fn primary_button(label: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(label.into())
            .font(font_ui_medium(SIZE_UI))
            .color(Color32::WHITE),
    )
    .fill(Color32::from_rgb(37, 99, 235))
}

/// Cautionary action button (amber tint for Move to Trash / Unlock / Convert).
pub fn warning_button(label: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(label.into())
            .font(font_ui_medium(SIZE_UI))
            .color(Color32::from_rgb(255, 224, 150)),
    )
    .fill(Color32::from_rgb(110, 72, 18))
    .stroke(egui::Stroke::new(1.0, Color32::from_rgb(217, 145, 42)))
}

/// Irreversible destructive action button (crimson fill with white text).
pub fn danger_button(label: impl Into<String>) -> egui::Button<'static> {
    egui::Button::new(
        RichText::new(label.into())
            .font(font_ui_medium(SIZE_UI))
            .color(Color32::WHITE),
    )
    .fill(Color32::from_rgb(185, 45, 45))
}

/// Consume `Key::Escape` once so it closes only the active interaction or topmost modal.
pub fn consume_escape_key(ctx: &egui::Context) -> bool {
    ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
}

/// Build a centered, draggable `egui::Window` that always re-centers whenever newly opened.
///
/// Returns `(window, just_opened)`. Callers may override `.resizable(true)`, `.collapsible(true)`,
/// or `.default_width(...)`, and use `just_opened` to trigger one-shot initial focus or reset
/// transient UI filters without stealing focus on subsequent frames.
pub fn centered_dialog_window<'open>(
    ctx: &egui::Context,
    id: egui::Id,
    title: impl Into<egui::WidgetText>,
    open: &'open mut bool,
) -> (egui::Window<'open>, bool) {
    let curr_frame = ctx.cumulative_frame_nr();
    let frame_key = id.with("havex_modal_last_frame");
    let prev_frame = ctx.data_mut(|d| d.get_temp::<u64>(frame_key));
    let just_opened = !matches!(
        prev_frame,
        Some(prev) if prev == curr_frame || prev.saturating_add(1) == curr_frame
    );
    ctx.data_mut(|d| d.insert_temp(frame_key, curr_frame));

    let center = ctx.content_rect().center();
    let mut window = egui::Window::new(title)
        .id(id)
        .order(egui::Order::Foreground)
        .default_pos(center)
        .pivot(egui::Align2::CENTER_CENTER)
        .constrain(true)
        .open(open)
        .collapsible(false)
        .resizable(false);
    if just_opened {
        window = window.current_pos(center);
    }
    (window, just_opened)
}

const INTER_REGULAR_TTF: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
const INTER_MEDIUM_TTF: &[u8] = include_bytes!("../assets/fonts/Inter-Medium.ttf");
const JETBRAINS_MONO_REGULAR_TTF: &[u8] =
    include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf");

/// Return the `FontFamily` bound to `Inter-Medium`.
pub fn ui_medium_family() -> FontFamily {
    FontFamily::Name(FONT_UI_MEDIUM.into())
}

/// `Inter-Regular` at an integer pixel size.
pub fn font_ui(size: f32) -> FontId {
    FontId::proportional(size)
}

/// `Inter-Medium` at an integer pixel size.
pub fn font_ui_medium(size: f32) -> FontId {
    FontId::new(size, ui_medium_family())
}

/// `JetBrainsMono-Regular` at an integer pixel size.
pub fn font_mono(size: f32) -> FontId {
    FontId::monospace(size)
}

/// Helper for `Inter-Medium` styled `RichText` (panel headers, group headers, tab titles).
pub fn text_ui_medium(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(font_ui_medium(size))
}

/// Helper for `JetBrainsMono-Regular` styled `RichText` (CAD layer codes, numeric readouts).
pub fn text_mono(text: impl Into<String>, size: f32) -> RichText {
    RichText::new(text).font(font_mono(size))
}

/// Register `Inter` + `JetBrains Mono` static fonts and configure the Havex dark-mode type scale.
pub fn configure_typography(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    fonts.font_data.insert(
        "inter-regular".to_owned(),
        Arc::new(FontData::from_static(INTER_REGULAR_TTF)),
    );
    fonts.font_data.insert(
        "inter-medium".to_owned(),
        Arc::new(FontData::from_static(INTER_MEDIUM_TTF)),
    );
    fonts.font_data.insert(
        "jetbrains-mono-regular".to_owned(),
        Arc::new(FontData::from_static(JETBRAINS_MONO_REGULAR_TTF)),
    );

    // Keep egui's built-in fallback fonts after our primary faces so symbols remain crisp.
    let prop_fallbacks = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();

    if let Some(prop) = fonts.families.get_mut(&FontFamily::Proportional) {
        prop.insert(0, "inter-regular".to_owned());
    }
    if let Some(mono) = fonts.families.get_mut(&FontFamily::Monospace) {
        mono.insert(0, "jetbrains-mono-regular".to_owned());
    }

    let mut ui_medium_stack = Vec::with_capacity(2 + prop_fallbacks.len());
    ui_medium_stack.push("inter-medium".to_owned());
    ui_medium_stack.push("inter-regular".to_owned());
    ui_medium_stack.extend(prop_fallbacks);
    fonts.families.insert(ui_medium_family(), ui_medium_stack);

    ctx.set_fonts(fonts);

    ctx.all_styles_mut(|style| {
        style
            .text_styles
            .insert(TextStyle::Small, font_ui(SIZE_MICRO));
        style.text_styles.insert(TextStyle::Body, font_ui(SIZE_UI));
        style
            .text_styles
            .insert(TextStyle::Button, font_ui_medium(SIZE_UI));
        style
            .text_styles
            .insert(TextStyle::Heading, font_ui_medium(SIZE_HEADING));
        style
            .text_styles
            .insert(TextStyle::Monospace, font_mono(SIZE_DATA));
        // Avoid dark I-beam text cursor blending into dark panels on static labels.
        style.interaction.selectable_labels = false;
    });

    // 3-level dark-mode tonal hierarchy.
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        style.visuals.widgets.noninteractive.fg_stroke.color = TEXT_PRIMARY;
        style.visuals.widgets.inactive.fg_stroke.color = TEXT_PRIMARY;
        style.visuals.weak_text_color = Some(TEXT_SECONDARY);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configure_typography_registers_all_families_and_integer_scale() {
        let ctx = egui::Context::default();
        configure_typography(&ctx);

        let style = ctx.style_of(egui::Theme::Dark);
        assert_eq!(
            style.text_styles.get(&TextStyle::Small),
            Some(&font_ui(11.0))
        );
        assert_eq!(
            style.text_styles.get(&TextStyle::Body),
            Some(&font_ui(12.0))
        );
        assert_eq!(
            style.text_styles.get(&TextStyle::Button),
            Some(&font_ui_medium(12.0))
        );
        assert_eq!(
            style.text_styles.get(&TextStyle::Heading),
            Some(&font_ui_medium(14.0))
        );
        assert_eq!(
            style.text_styles.get(&TextStyle::Monospace),
            Some(&font_mono(12.0))
        );
        assert_eq!(style.visuals.weak_text_color, Some(TEXT_SECONDARY));
        assert!(!style.interaction.selectable_labels);
    }

    #[test]
    fn centered_dialog_recenters_on_reopen_and_stays_draggable_while_open() {
        let ctx = egui::Context::default();
        let id = egui::Id::unique("test_centered_dialog");
        let mut opened_flags = Vec::new();

        // Frame 1: first open -> just_opened = true
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let mut open = true;
            let (win, just_opened) = centered_dialog_window(ui.ctx(), id, "Test", &mut open);
            opened_flags.push(just_opened);
            win.show(ui.ctx(), |ui| {
                ui.label("body");
            });
        });
        out.textures_delta.clear();

        // Frame 2: consecutive open -> just_opened = false (user drag preserved)
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let mut open = true;
            let (win, just_opened) = centered_dialog_window(ui.ctx(), id, "Test", &mut open);
            opened_flags.push(just_opened);
            win.show(ui.ctx(), |ui| {
                ui.label("body");
            });
        });
        out.textures_delta.clear();

        // Frame 3: dialog hidden (e.g. closed or Pick in 3D active)
        let mut out = ctx.run_ui(egui::RawInput::default(), |_ui| {});
        out.textures_delta.clear();

        // Frame 4: reopened -> just_opened = true (re-centered)
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let mut open = true;
            let (win, just_opened) = centered_dialog_window(ui.ctx(), id, "Test", &mut open);
            opened_flags.push(just_opened);
            win.show(ui.ctx(), |ui| {
                ui.label("body");
            });
        });
        out.textures_delta.clear();

        assert_eq!(opened_flags, vec![true, false, true]);
    }

    #[test]
    fn consume_escape_key_prevents_same_frame_bleed_through() {
        let ctx = egui::Context::default();
        let mut input = egui::RawInput::default();
        input.events.push(egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });

        let mut first = false;
        let mut second = false;
        let mut out = ctx.run_ui(input, |ui| {
            first = consume_escape_key(ui.ctx());
            second = consume_escape_key(ui.ctx());
        });
        out.textures_delta.clear();

        assert!(first, "first consumer (e.g. Pick in 3D) must receive Esc");
        assert!(
            !second,
            "second consumer (e.g. TIN dialog in same frame) must not receive Esc"
        );
    }
}
