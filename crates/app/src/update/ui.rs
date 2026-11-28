//! The update banner, the "Update available" panel and the Settings → General rows.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, IconName, Sizable as _, h_flex};
use gpui_kit::{Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _};

use crate::app::VcApp;

/// One line above the tabs while an update is offered, with View… and ✖.
pub fn banner(app: &VcApp, cx: &mut Context<VcApp>) -> Option<impl IntoElement + use<>> {
    let text = app.updates.banner_text()?;
    Some(
        h_flex()
            .id("update-banner")
            .gap_2()
            .px_3()
            .py_1()
            .bg(cx.theme().secondary)
            .border_b_1()
            .border_color(cx.theme().border)
            .child(text)
            .child(
                Button::new("update-view")
                    .label("View…")
                    .link()
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.updates.window_open = true;
                        cx.notify();
                    })),
            )
            .child(
                Button::new("update-hide")
                    .icon(IconName::Close)
                    .ghost()
                    .xsmall()
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.updates.banner_hidden = true;
                        cx.notify();
                    })),
            ),
    )
}

/// Download progress in megabytes, e.g. "12.3 MB of 45.6 MB".
#[cfg_attr(not(test), expect(dead_code, reason = "drawn again in step 8"))]
pub fn progress_text(done: u64, total: u64) -> String {
    let mb = |bytes: u64| bytes as f64 / 1e6;
    format!("{:.1} MB of {:.1} MB", mb(done), mb(total))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_text_mb() {
        assert_eq!(progress_text(12_345_678, 45_600_000), "12.3 MB of 45.6 MB");
        assert_eq!(progress_text(0, 0), "0.0 MB of 0.0 MB");
    }
}
