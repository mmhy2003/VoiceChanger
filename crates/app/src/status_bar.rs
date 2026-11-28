//! Status bar: measured latency, inference time per block and the active provider, or that the
//! original voice is sent.

use std::time::Duration;

use gpui_kit::component::{ActiveTheme as _, h_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{App, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _, div};

use crate::help::Id;
use crate::help::ui::tip;
use crate::theme::MONO;

/// What the status bar shows, read once per frame while running.
#[derive(Clone, Debug, PartialEq)]
pub struct StatusSnapshot {
    /// End-to-end latency; zero until the first block.
    pub latency: Duration,
    /// The session sends the original voice: there is no inference, provider or late block to show.
    pub original: bool,
    /// Last inference time per block.
    pub inference: Duration,
    pub block: Duration,
    /// Smoothed inference time / block length.
    pub ratio: f32,
    pub provider: String,
    pub late_blocks: u64,
    pub underruns: u64,
}

/// Latency above this is shown as a warning.
pub const LATENCY_WARN: Duration = Duration::from_millis(300);
/// Inference above this share of a block is shown as a warning.
pub const RATIO_WARN: f32 = 0.6;

/// "Latency 480 ms", or "Latency –" before the first block.
pub fn latency_text(s: &StatusSnapshot) -> String {
    if s.latency.is_zero() {
        "Latency –".into()
    } else {
        format!("Latency {} ms", ms(s.latency))
    }
}

/// "Inference 140 ms / 250 ms (56%)".
pub fn inference_text(s: &StatusSnapshot) -> String {
    format!(
        "Inference {} ms / {} ms ({}%)",
        ms(s.inference),
        ms(s.block),
        (s.ratio * 100.0).round()
    )
}

/// All parts joined by " · ", as `render` lays them out.
#[cfg(test)]
pub fn status_text(s: &StatusSnapshot) -> String {
    parts(s)
        .into_iter()
        .map(|(text, _, _)| text)
        .collect::<Vec<_>>()
        .join(SEPARATOR)
}

pub fn latency_warn(s: &StatusSnapshot) -> bool {
    s.latency > LATENCY_WARN
}

pub fn ratio_warn(s: &StatusSnapshot) -> bool {
    s.ratio > RATIO_WARN
}

/// The parts in one row in Geist Mono, warnings in the theme's warning colour, each with its
/// tip (`status-<i>-tip-target`).
pub fn render(s: &StatusSnapshot, cx: &App) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let mut row = h_flex()
        .id("status-bar")
        .flex_wrap()
        .gap_x_2()
        .px_3()
        .py_1()
        .border_t_1()
        .border_color(theme.border)
        .font_family(MONO)
        .text_xs()
        .text_color(theme.muted_foreground);
    for (i, (text, warn, help)) in parts(s).into_iter().enumerate() {
        if i > 0 {
            row = row.child(SEPARATOR.trim());
        }
        let part = div()
            .child(text)
            .when(warn, |part| part.text_color(theme.warning));
        row = match help {
            Some(id) => row.child(tip(&format!("status-{i}"), part, id)),
            None => row.child(part),
        };
    }
    row
}

const SEPARATOR: &str = " · ";

/// Each part's text, whether it is a warning, and its help entry.
fn parts(s: &StatusSnapshot) -> Vec<(String, bool, Option<Id>)> {
    if s.original {
        return vec![
            (latency_text(s), latency_warn(s), Some(Id::Latency)),
            ("Original voice (no conversion)".to_string(), false, None),
            (
                format!("underruns {}", s.underruns),
                false,
                Some(Id::Underruns),
            ),
        ];
    }
    vec![
        (latency_text(s), latency_warn(s), Some(Id::Latency)),
        (inference_text(s), ratio_warn(s), Some(Id::Inference)),
        (s.provider.clone(), false, Some(Id::Provider)),
        (
            format!("late blocks {}", s.late_blocks),
            false,
            Some(Id::LateBlocks),
        ),
        (
            format!("underruns {}", s.underruns),
            false,
            Some(Id::Underruns),
        ),
    ]
}

/// Whole milliseconds, rounded.
fn ms(d: Duration) -> u128 {
    (d.as_micros() + 500) / 1000
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Context, Render, TestAppContext, Window};

    use super::*;
    use crate::testutil::{hover, open, shown};

    fn snapshot() -> StatusSnapshot {
        StatusSnapshot {
            latency: Duration::from_millis(480),
            original: false,
            inference: Duration::from_millis(140),
            block: Duration::from_millis(250),
            ratio: 0.56,
            provider: "DirectML (GPU 0)".into(),
            late_blocks: 0,
            underruns: 3,
        }
    }

    #[test]
    fn status_text_full() {
        assert_eq!(
            status_text(&snapshot()),
            "Latency 480 ms · Inference 140 ms / 250 ms (56%) · DirectML (GPU 0) \
             · late blocks 0 · underruns 3"
        );
    }

    #[test]
    fn status_text_original() {
        let s = StatusSnapshot {
            latency: Duration::from_millis(52),
            original: true,
            inference: Duration::ZERO,
            block: Duration::ZERO,
            ratio: 0.0,
            provider: String::new(),
            late_blocks: 0,
            underruns: 0,
        };
        assert_eq!(
            status_text(&s),
            "Latency 52 ms · Original voice (no conversion) · underruns 0"
        );
        assert!(!latency_warn(&s));
    }

    #[test]
    fn parts_carry_help_entries() {
        let helps =
            |s: &StatusSnapshot| parts(s).into_iter().map(|(_, _, h)| h).collect::<Vec<_>>();
        assert_eq!(
            helps(&snapshot()),
            [
                Some(Id::Latency),
                Some(Id::Inference),
                Some(Id::Provider),
                Some(Id::LateBlocks),
                Some(Id::Underruns)
            ]
        );
        let original = StatusSnapshot {
            latency: Duration::from_millis(52),
            original: true,
            inference: Duration::ZERO,
            block: Duration::ZERO,
            ratio: 0.0,
            provider: String::new(),
            late_blocks: 0,
            underruns: 0,
        };
        assert_eq!(
            helps(&original),
            [Some(Id::Latency), None, Some(Id::Underruns)]
        );
    }

    #[test]
    fn latency_placeholder_before_first_block() {
        let s = StatusSnapshot {
            latency: Duration::ZERO,
            ..snapshot()
        };
        assert_eq!(latency_text(&s), "Latency –");
        assert!(!latency_warn(&s));
    }

    #[test]
    fn ms_are_rounded() {
        let s = StatusSnapshot {
            latency: Duration::from_micros(479_600),
            inference: Duration::from_micros(139_400),
            ratio: 0.5649,
            ..snapshot()
        };
        assert_eq!(latency_text(&s), "Latency 480 ms");
        assert_eq!(inference_text(&s), "Inference 139 ms / 250 ms (56%)");
    }

    struct Bar(StatusSnapshot);

    impl Render for Bar {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            render(&self.0, cx)
        }
    }

    #[gpui_kit::test]
    fn parts_have_tips(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (w, _) = open(cx, |_, _| Bar(snapshot()));
        for i in 0..5 {
            let target = format!("status-{i}-tip-target");
            assert!(shown(cx, w, &target), "{target}");
            hover(cx, w, &target);
            assert!(shown(cx, w, "tip"), "{target} shows its tip");
        }
    }

    #[test]
    fn thresholds() {
        let at = |ms, ratio| StatusSnapshot {
            latency: Duration::from_millis(ms),
            ratio,
            ..snapshot()
        };
        assert!(!latency_warn(&at(300, 0.5)));
        assert!(latency_warn(&at(301, 0.5)));
        assert!(!ratio_warn(&at(200, 0.6)));
        assert!(ratio_warn(&at(200, 0.61)));
    }
}
