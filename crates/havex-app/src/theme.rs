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
}
