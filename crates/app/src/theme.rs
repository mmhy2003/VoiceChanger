//! The cyberpunk theme: dark and light palettes, the embedded Geist fonts, and their GPUI Kit
//! theme, which follows the Windows light/dark setting.

use std::borrow::Cow;
use std::rc::Rc;

use gpui_kit::component::{ActiveTheme as _, Theme, ThemeConfig, ThemeMode};
use gpui_kit::{App, BoxShadow, Hsla, SharedString, Window, WindowAppearance, point, px, rgb};

/// One mode's colours as `0xrrggbb`. The `*_text` inks are for text and filled buttons and meet
/// WCAG AA on `bg`, `surface` and `surface_2`; `accent` is for borders, the focus ring and glows.
#[cfg_attr(not(test), expect(dead_code, reason = "wired up in step 5"))]
pub struct Palette {
    pub bg: u32,
    pub surface: u32,
    pub surface_2: u32,
    pub line: u32,
    pub fg: u32,
    pub muted: u32,
    pub accent: u32,
    pub accent_text: u32,
    pub success_text: u32,
    pub warning_text: u32,
    pub danger_text: u32,
    #[cfg_attr(test, expect(dead_code, reason = "drawn by the tab views from step 9"))]
    pub violet: u32,
    pub on_accent: u32,
    pub glow: bool,
    pub shadow: bool,
}

/// Graphite surfaces, neon inks, glows and no shadows.
#[cfg_attr(not(test), expect(dead_code, reason = "wired up in step 5"))]
pub const DARK: Palette = Palette {
    bg: 0x17191f,
    surface: 0x1e2129,
    surface_2: 0x272b35,
    line: 0x353a47,
    fg: 0xe8eaf0,
    muted: 0x9aa2b4,
    accent: 0x22d3ee,
    accent_text: 0x22d3ee,
    success_text: 0x34d399,
    warning_text: 0xfbbf24,
    danger_text: 0xf472b6,
    violet: 0xa78bfa,
    on_accent: 0x17191f,
    glow: true,
    shadow: false,
};

/// Soft lavender surfaces, dark inks, soft shadows and no glows.
#[cfg_attr(not(test), expect(dead_code, reason = "wired up in step 5"))]
pub const LIGHT: Palette = Palette {
    bg: 0xf5f3fb,
    surface: 0xffffff,
    surface_2: 0xece8f6,
    line: 0xd9d3ea,
    fg: 0x1c1a27,
    muted: 0x5b5670,
    accent: 0x06b6d4,
    accent_text: 0x155e75,
    success_text: 0x166534,
    warning_text: 0x92400e,
    danger_text: 0x9d174d,
    violet: 0x7c3aed,
    on_accent: 0xffffff,
    glow: false,
    shadow: true,
};

/// Geist Regular, SemiBold and Bold, then Geist Mono Regular and SemiBold.
#[cfg_attr(not(test), expect(dead_code, reason = "wired up in step 5"))]
pub const FONTS: [&[u8]; 5] = [
    include_bytes!("../../../assets/fonts/Geist-Regular.ttf"),
    include_bytes!("../../../assets/fonts/Geist-SemiBold.ttf"),
    include_bytes!("../../../assets/fonts/Geist-Bold.ttf"),
    include_bytes!("../../../assets/fonts/GeistMono-Regular.ttf"),
    include_bytes!("../../../assets/fonts/GeistMono-SemiBold.ttf"),
];
#[cfg_attr(not(test), expect(dead_code, reason = "wired up in step 5"))]
pub const SANS: &str = "Geist";
#[cfg_attr(not(test), expect(dead_code, reason = "wired up in step 5"))]
pub const MONO: &str = "Geist Mono";

#[cfg_attr(not(test), expect(dead_code, reason = "wired up in step 5"))]
pub fn palette(mode: ThemeMode) -> &'static Palette {
    match mode {
        ThemeMode::Dark => &DARK,
        ThemeMode::Light => &LIGHT,
    }
}

/// The WCAG 2.1 contrast ratio of two colours, from 1 to 21.
#[cfg(test)]
pub fn contrast(a: u32, b: u32) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

#[cfg(test)]
fn luminance(c: u32) -> f32 {
    let channel = |shift: u32| {
        let v = ((c >> shift) & 0xff) as f32 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
}

/// Adds the embedded Geist fonts to GPUI's text system.
#[cfg_attr(not(test), expect(dead_code, reason = "wired up in step 5"))]
pub fn register_fonts(cx: &mut App) -> Result<(), String> {
    let fonts = FONTS.iter().map(|f| Cow::Borrowed(*f)).collect();
    cx.text_system().add_fonts(fonts).map_err(|e| e.to_string())
}

/// Switches GPUI Kit to `mode` with this theme's palette and fonts.
#[cfg_attr(not(test), expect(dead_code, reason = "wired up in step 5"))]
pub fn apply(mode: ThemeMode, cx: &mut App) {
    let config = Rc::new(config(mode));
    Theme::change(mode, None, cx);
    Theme::update(cx, |theme| theme.apply_config(&config));
}

/// The GPUI Kit theme for `mode`. Hover, active and button colours not set here are derived by
/// GPUI Kit from these.
#[cfg_attr(not(test), expect(dead_code, reason = "wired up in step 5"))]
fn config(mode: ThemeMode) -> ThemeConfig {
    let p = palette(mode);
    let hex = |c: u32| Some(SharedString::from(format!("#{c:06x}")));
    let mut config = ThemeConfig::default();
    config.name = SharedString::from(format!("VoiceChanger {}", mode.name()));
    config.mode = mode;
    config.font_family = Some(SANS.into());
    config.mono_font_family = Some(MONO.into());
    config.shadow = Some(p.shadow);
    let c = &mut config.colors;
    c.background = hex(p.bg);
    c.foreground = hex(p.fg);
    c.primary = hex(p.accent_text);
    c.primary_foreground = hex(p.on_accent);
    c.danger = hex(p.danger_text);
    c.success = hex(p.success_text);
    c.warning = hex(p.warning_text);
    c.ring = hex(p.accent);
    c.border = hex(p.line);
    c.input = hex(p.line);
    c.popover = hex(p.surface);
    c.popover_foreground = hex(p.fg);
    c.group_box = hex(p.surface);
    c.secondary = hex(p.surface_2);
    c.muted = hex(p.surface_2);
    c.accent = hex(p.surface_2);
    c.muted_foreground = hex(p.muted);
    // Translucent, so selected text keeps its own colour.
    c.selection = Some(SharedString::from(format!("#{:06x}55", p.accent)));
    config
}

#[cfg_attr(not(test), expect(dead_code, reason = "wired up in step 5"))]
pub fn mode_for(appearance: WindowAppearance) -> ThemeMode {
    match appearance {
        WindowAppearance::Dark | WindowAppearance::VibrantDark => ThemeMode::Dark,
        WindowAppearance::Light | WindowAppearance::VibrantLight => ThemeMode::Light,
    }
}

/// Applies the theme that matches `window`'s light/dark appearance.
#[expect(dead_code, reason = "wired up in step 5")]
pub fn follow_system(window: &mut Window, cx: &mut App) {
    apply(mode_for(window.appearance()), cx);
}

/// The raised look of cards and panels: a cyan glow in dark mode, a soft shadow in light mode.
#[cfg_attr(not(test), expect(dead_code, reason = "drawn in step 6"))]
pub fn elevation(cx: &App) -> Vec<BoxShadow> {
    let p = palette(cx.theme().mode);
    if p.glow {
        vec![BoxShadow {
            color: Hsla::from(rgb(p.accent)).opacity(0.35),
            offset: point(px(0.), px(0.)),
            blur_radius: px(12.),
            spread_radius: px(0.),
            inset: false,
        }]
    } else if p.shadow {
        vec![BoxShadow {
            color: Hsla::from(rgb(p.fg)).opacity(0.08),
            offset: point(px(0.), px(1.)),
            blur_radius: px(3.),
            spread_radius: px(0.),
            inset: false,
        }]
    } else {
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;

    #[test]
    fn palettes_meet_wcag_aa() {
        for (name, p) in [("DARK", &DARK), ("LIGHT", &LIGHT)] {
            let inks = [
                ("fg", p.fg),
                ("muted", p.muted),
                ("accent_text", p.accent_text),
                ("success_text", p.success_text),
                ("warning_text", p.warning_text),
                ("danger_text", p.danger_text),
            ];
            let grounds = [
                ("bg", p.bg),
                ("surface", p.surface),
                ("surface_2", p.surface_2),
            ];
            for (ink, i) in inks {
                for (ground, g) in grounds {
                    let c = contrast(i, g);
                    assert!(c >= 4.5, "{name}: {ink} on {ground} is {c:.2}");
                }
            }
            let c = contrast(p.on_accent, p.accent_text);
            assert!(c >= 4.5, "{name}: on_accent on accent_text is {c:.2}");
        }
    }

    #[test]
    fn contrast_known_values() {
        assert!((contrast(0xffffff, 0x000000) - 21.0).abs() < 0.01);
        assert!((contrast(0x000000, 0xffffff) - 21.0).abs() < 0.01);
        assert!((contrast(0x5b5670, 0x5b5670) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn mode_follows_windows() {
        assert_eq!(mode_for(WindowAppearance::Dark), ThemeMode::Dark);
        assert_eq!(mode_for(WindowAppearance::VibrantDark), ThemeMode::Dark);
        assert_eq!(mode_for(WindowAppearance::Light), ThemeMode::Light);
        assert_eq!(mode_for(WindowAppearance::VibrantLight), ThemeMode::Light);
        assert_eq!(palette(ThemeMode::Dark).bg, DARK.bg);
        assert_eq!(palette(ThemeMode::Light).bg, LIGHT.bg);
    }

    /// `#[gpui_kit::test]`'s text system knows no fonts, so this one uses the real
    /// (DirectWrite) text system, which only a windowed platform has, in a headless context.
    #[test]
    fn fonts_register_with_their_family_names() {
        let text_system = gpui_kit::platform::current_platform(false).text_system();
        let mut cx = gpui_kit::HeadlessAppContext::new(text_system);
        let names = cx.update(|cx| {
            register_fonts(cx).expect("register the bundled fonts");
            cx.text_system().all_font_names()
        });
        for family in [SANS, MONO] {
            assert!(
                names.iter().any(|n| n == family),
                "{family} not in {names:?}"
            );
        }
    }

    #[gpui_kit::test]
    fn apply_sets_palette(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for (mode, p) in [(ThemeMode::Light, &LIGHT), (ThemeMode::Dark, &DARK)] {
            cx.update(|cx| {
                apply(mode, cx);
                let theme = cx.theme();
                assert_eq!(theme.mode, mode);
                assert_eq!(theme.background, rgb(p.bg).into(), "{mode:?} background");
                assert_eq!(theme.primary, rgb(p.accent_text).into(), "{mode:?} primary");
                assert_eq!(theme.danger, rgb(p.danger_text).into(), "{mode:?} danger");
                assert_eq!(theme.font_family.as_ref(), SANS);
                assert_eq!(theme.mono_font_family.as_ref(), MONO);
                assert_eq!(theme.shadow, p.shadow);
            });
        }
    }

    #[gpui_kit::test]
    fn elevation_glows_in_dark_and_shadows_in_light(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let dark = cx.update(|cx| {
            apply(ThemeMode::Dark, cx);
            elevation(cx)
        });
        assert_eq!(dark.len(), 1);
        assert_eq!(dark[0].color, Hsla::from(rgb(DARK.accent)).opacity(0.35));
        assert_eq!(dark[0].offset, point(px(0.), px(0.)));
        assert_eq!(dark[0].blur_radius, px(12.));
        let light = cx.update(|cx| {
            apply(ThemeMode::Light, cx);
            elevation(cx)
        });
        assert_eq!(light.len(), 1);
        assert_eq!(light[0].color, Hsla::from(rgb(0x1c1a27)).opacity(0.08));
        assert_eq!(light[0].offset, point(px(0.), px(1.)));
        assert_eq!(light[0].blur_radius, px(3.));
    }
}
