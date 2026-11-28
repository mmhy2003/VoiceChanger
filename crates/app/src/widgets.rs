//! Reusable widgets: level meters and symbol icons.

use eframe::egui;
use gpui_kit::component::IconName;
use vc_audio::gain_to_db;

/// Symbols that start a label and are drawn as icons, because Geist has no glyph for them.
#[cfg_attr(not(test), expect(dead_code, reason = "drawn from step 6"))]
pub const SYMBOL_ICONS: [(char, IconName); 7] = [
    ('⏶', IconName::ChevronUp),
    ('⏷', IconName::ChevronDown),
    ('■', IconName::Square),
    ('▶', IconName::Play),
    ('✖', IconName::Close),
    ('⚠', IconName::TriangleAlert),
    ('★', IconName::Star),
];

/// Splits a leading symbol of [`SYMBOL_ICONS`] off `text`: its icon and the rest, without the
/// spaces after the symbol. Text without one gives `(None, text)`.
#[cfg_attr(not(test), expect(dead_code, reason = "drawn from step 6"))]
pub fn split_symbol(text: &str) -> (Option<IconName>, &str) {
    let mut chars = text.chars();
    let icon = chars
        .next()
        .and_then(|c| SYMBOL_ICONS.iter().find(|(s, _)| *s == c));
    match icon {
        Some((_, icon)) => (Some(icon.clone()), chars.as_str().trim_start()),
        None => (None, text),
    }
}

/// Lowest level shown on a meter, in dBFS.
const FLOOR_DB: f32 = -60.0;

/// Release time constant of a meter, in seconds.
const RELEASE_S: f32 = 0.3;

/// Maps a linear peak to 0..=1 over -60..0 dBFS.
pub fn level_to_fraction(peak: f32) -> f32 {
    ((gain_to_db(peak) - FLOOR_DB) / -FLOOR_DB).clamp(0.0, 1.0)
}

/// The level a meter shows: fast attack, ~300 ms release.
#[derive(Clone, Copy, Debug, Default)]
pub struct MeterState {
    /// Linear peak currently shown.
    pub shown: f32,
}

impl MeterState {
    /// `shown = max(new_peak, shown * exp(-dt / 0.3))`; returns the new `shown`.
    pub fn update(&mut self, new_peak: f32, dt: f32) -> f32 {
        self.shown = new_peak.max(self.shown * (-dt / RELEASE_S).exp());
        self.shown
    }

    /// Back to silence.
    pub fn reset(&mut self) {
        self.shown = 0.0;
    }
}

/// Draws `label` and a bar for the linear peak `shown`, with its level in dB, and returns the
/// row's response.
pub fn meter(ui: &mut egui::Ui, label: &str, shown: f32) -> egui::Response {
    let db = gain_to_db(shown);
    let text = if db < FLOOR_DB {
        "-∞ dB".to_string()
    } else {
        format!("{db:.1} dB")
    };
    ui.horizontal(|ui| {
        ui.label(label);
        ui.add(egui::ProgressBar::new(level_to_fraction(shown)).text(text));
    })
    .response
}

#[cfg(test)]
mod tests {
    use super::*;
    use vc_audio::db_to_gain;

    #[test]
    fn split_symbol_cases() {
        assert!(matches!(
            split_symbol("⚠ Inference…"),
            (Some(IconName::TriangleAlert), "Inference…")
        ));
        assert!(matches!(
            split_symbol("★ CABLE Input"),
            (Some(IconName::Star), "CABLE Input")
        ));
        assert!(matches!(split_symbol("Plain"), (None, "Plain")));
        assert!(matches!(split_symbol(""), (None, "")));
    }

    #[test]
    fn fraction_bounds() {
        assert_eq!(level_to_fraction(0.0), 0.0);
        assert_eq!(level_to_fraction(1.0), 1.0);
        assert!((level_to_fraction(db_to_gain(-30.0)) - 0.5).abs() < 1e-3);
    }

    #[test]
    fn meter_attack_is_instant() {
        let mut m = MeterState::default();
        assert_eq!(m.update(0.8, 0.016), 0.8);
        assert_eq!(m.shown, 0.8);
    }

    #[test]
    fn meter_decays() {
        let mut m = MeterState::default();
        m.update(0.8, 0.016);
        let shown = m.update(0.0, 0.3);
        assert!((shown - 0.8 * (-1f32).exp()).abs() < 1e-3);
        m.reset();
        assert_eq!(m.shown, 0.0);
    }
}
