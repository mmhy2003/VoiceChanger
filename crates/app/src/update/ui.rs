//! The update banner, the "Update available" panel and the Settings → General rows.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::progress::Progress;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, h_flex, v_flex,
};
use gpui_kit::{
    Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div, px,
};

use super::state::Phase;
use super::version::Version;
use crate::app::VcApp;
use crate::help::{self, Id};
use crate::widgets::{self, Block};

/// Highest the release notes grow before they scroll, in points.
const NOTES_HEIGHT: f32 = 240.0;

/// One line above the tabs while an update is offered, with View… and ✖.
pub fn banner(app: &VcApp, cx: &mut Context<VcApp>) -> Option<impl IntoElement + use<>> {
    let text = app.updates.banner_text()?;
    Some(
        h_flex()
            .id("update-banner")
            .test_support()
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

/// The "Update available" panel: the release, its notes, the three choices and the download.
/// Its ✕ works like Later.
pub fn update_panel(app: &VcApp, cx: &mut Context<VcApp>) -> impl IntoElement + use<> {
    let theme = cx.theme();
    let (warning, danger, muted) = (theme.warning, theme.danger, theme.muted_foreground);
    let release = app.updates.update().map(|update| {
        let current = Version::current();
        let since = if update.date.is_empty() {
            format!("You have {current}.")
        } else {
            format!("You have {current}. Released {}.", update.date)
        };
        div()
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(update.title.clone()),
            )
            .child(div().text_color(muted).child(since))
            .child(
                div()
                    .id("update-notes")
                    .test_support()
                    .max_h(px(NOTES_HEIGHT))
                    .overflow_y_scroll()
                    .child(update.notes.clone()),
            )
    });
    let installing = matches!(app.updates.phase, Phase::Installing);
    let buttons = h_flex()
        .gap_2()
        .child(
            Button::new("update-now")
                .label("Update now")
                .primary()
                .disabled(installing)
                .on_click(cx.listener(|app, _, _, cx| {
                    let action = app.updates.update_now();
                    app.run_update_action(action, cx);
                    cx.notify();
                })),
        )
        .child(
            Button::new("update-later")
                .label("Later")
                .on_click(cx.listener(|app, _, _, cx| {
                    app.updates.later();
                    cx.notify();
                })),
        )
        .child(
            Button::new("update-skip")
                .label("Skip this version")
                .ghost()
                .on_click(cx.listener(|app, _, _, cx| {
                    if app.updates.skip(&mut app.prefs.updates) {
                        app.updater.cancel();
                    }
                    cx.notify();
                })),
        );
    let phase = match &app.updates.phase {
        Phase::Downloading { done, total, .. } => {
            Some(download(*done, *total, cx).into_any_element())
        }
        Phase::Installing => Some(
            div()
                .id("update-installing")
                .test_support()
                .child("Starting the installer…")
                .into_any_element(),
        ),
        _ => None,
    };
    widgets::panel(
        "update-panel",
        "Update available".into(),
        |app, _| app.updates.later(),
        cx,
    )
    .children(release)
    .children(
        app.is_running()
            .then(|| div().text_color(warning).child("Updating stops the voice.")),
    )
    .child(buttons)
    .children(phase)
    .children(app.updates.error.clone().map(|error| {
        div()
            .id("update-error")
            .test_support()
            .text_color(danger)
            .child(error)
    }))
}

/// The download's progress bar (`update-progress`) with its text, and Cancel.
fn download(done: u64, total: u64, cx: &mut Context<VcApp>) -> Block {
    let percent = if total == 0 {
        0.0
    } else {
        done as f32 / total as f32 * 100.0
    };
    h_flex()
        .id("update-progress")
        .test_support()
        .gap_2()
        .child(
            div()
                .flex_1()
                .child(Progress::new("update-progress-bar").value(percent))
                .child(div().text_sm().child(progress_text(done, total))),
        )
        .child(
            Button::new("update-cancel")
                .label("Cancel")
                .small()
                .on_click(cx.listener(|app, _, _, cx| {
                    if app.updates.cancel_download() {
                        app.updater.cancel();
                    }
                    cx.notify();
                })),
        )
}

/// Settings → General: automatic checks, background downloads and Check for updates.
pub fn settings_rows(app: &VcApp, cx: &mut Context<VcApp>) -> impl IntoElement + use<> {
    let prefs = &app.prefs.updates;
    let auto_check = Checkbox::new("settings-auto-check")
        .label("Check for updates automatically (every 6 hours)")
        .checked(prefs.auto_check)
        .on_click(cx.listener(|app, checked: &bool, _, cx| {
            app.prefs.updates.auto_check = *checked;
            cx.notify();
        }));
    let auto_download = Checkbox::new("settings-auto-download")
        .label("Download updates in the background")
        .checked(prefs.auto_download)
        .disabled(!prefs.auto_check)
        .on_click(cx.listener(|app, checked: &bool, _, cx| {
            app.prefs.updates.auto_download = *checked;
            cx.notify();
        }));
    let check = Button::new("settings-check-updates")
        .label("Check for updates")
        .disabled(!app.updates.can_check())
        .on_click(cx.listener(|app, _, _, cx| {
            app.check_for_updates(true);
            cx.notify();
        }));
    let status = if matches!(app.updates.phase, Phase::Checking { .. }) {
        Some("Checking…".to_owned())
    } else {
        app.updates.status.clone()
    };
    v_flex()
        .gap_2()
        .child(help::ui::tip(
            "settings-auto-check",
            auto_check,
            Id::Updates,
        ))
        .child(help::ui::tip(
            "settings-auto-download",
            auto_download,
            Id::Updates,
        ))
        .child(
            h_flex()
                .gap_2()
                .child(help::ui::tip("settings-check-updates", check, Id::Updates))
                .children(status.map(|status| {
                    div()
                        .id("settings-update-status")
                        .test_support()
                        .child(status)
                })),
        )
}

/// Download progress in megabytes, e.g. "12.3 MB of 45.6 MB".
pub fn progress_text(done: u64, total: u64) -> String {
    let mb = |bytes: u64| bytes as f64 / 1e6;
    format!("{:.1} MB of {:.1} MB", mb(done), mb(total))
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::ThemeMode;
    use gpui_kit::{AnyWindowHandle, Entity, TestAppContext};

    use super::*;
    use crate::testutil::{TempDir, click, shown, test_app};
    use crate::theme;
    use crate::update::release::{Asset, Update, installer_name};
    use crate::update::version::Version;

    #[test]
    fn progress_text_mb() {
        assert_eq!(progress_text(12_345_678, 45_600_000), "12.3 MB of 45.6 MB");
        assert_eq!(progress_text(0, 0), "0.0 MB of 0.0 MB");
    }

    fn upd() -> Update {
        let version = Version::parse("9.9.9").unwrap();
        Update {
            version,
            title: format!("VoiceChanger {version}"),
            notes: "notes".into(),
            date: "2026-11-14".into(),
            installer: Asset {
                name: installer_name(version),
                browser_download_url: "https://example.invalid/setup.exe".into(),
                size: 100,
            },
            checksums: Asset {
                name: "SHA256SUMS.txt".into(),
                browser_download_url: "https://example.invalid/sums".into(),
                size: 90,
            },
        }
    }

    fn downloading() -> Phase {
        Phase::Downloading {
            update: upd(),
            done: 40,
            total: 100,
            install: true,
        }
    }

    /// The app with `phase` set and the Update panel open or not.
    fn app_with(
        cx: &mut TestAppContext,
        phase: Phase,
        open: bool,
    ) -> (TempDir, AnyWindowHandle, Entity<VcApp>) {
        let (tmp, w, app) = test_app(cx);
        app.update(cx, |app, cx| {
            app.updates.phase = phase;
            app.updates.window_open = open;
            cx.notify();
        });
        (tmp, w, app)
    }

    #[gpui_kit::test]
    fn banner_view_opens_panel(cx: &mut TestAppContext) {
        let (_tmp, w, app) = app_with(cx, Phase::Available(upd()), false);
        assert!(shown(cx, w, "update-banner"));
        assert!(!shown(cx, w, "update-panel"));
        click(cx, w, "update-view");
        assert!(app.read_with(cx, |app, _| app.updates.window_open));
        assert!(shown(cx, w, "update-panel"));
    }

    #[gpui_kit::test]
    fn banner_hide_hides_banner(cx: &mut TestAppContext) {
        let (_tmp, w, app) = app_with(cx, Phase::Available(upd()), false);
        click(cx, w, "update-hide");
        assert!(app.read_with(cx, |app, _| app.updates.banner_hidden));
        assert!(!shown(cx, w, "update-banner"));
    }

    #[gpui_kit::test]
    fn panel_close_is_later(cx: &mut TestAppContext) {
        let state = |cx: &mut TestAppContext, button: &str| {
            let (_tmp, w, app) = app_with(cx, Phase::Available(upd()), true);
            app.update(cx, |app, _| app.updates.error = Some("old".into()));
            click(cx, w, button);
            assert!(!shown(cx, w, "update-panel"), "{button} closes the panel");
            app.read_with(cx, |app, _| format!("{:?}", app.updates))
        };
        let closed = state(cx, "update-panel-close");
        let later = state(cx, "update-later");
        assert_eq!(closed, later);
        assert!(closed.contains("window_open: false"), "{closed}");
    }

    /// A phase and error to draw, with the ids the panel then shows and does not show.
    struct Case {
        phase: Phase,
        error: Option<&'static str>,
        present: &'static [&'static str],
        absent: &'static [&'static str],
    }

    #[gpui_kit::test]
    fn panel_renders_each_phase_in_both_themes(cx: &mut TestAppContext) {
        let (_tmp, w, app) = test_app(cx);
        const OFFER: &[&str] = &["update-now", "update-later", "update-skip", "update-notes"];
        let case = |phase, error, present, absent| Case {
            phase,
            error,
            present,
            absent,
        };
        let cases = [
            case(
                Phase::Available(upd()),
                None,
                OFFER,
                &["update-progress", "update-cancel", "update-installing"],
            ),
            case(
                downloading(),
                None,
                &["update-progress", "update-cancel", "update-notes"],
                &["update-installing", "update-error"],
            ),
            case(
                Phase::Installing,
                None,
                &["update-installing", "update-now"],
                &["update-progress", "update-notes"],
            ),
            case(
                Phase::Available(upd()),
                Some("bad hash"),
                &["update-error", "update-now"],
                &["update-progress"],
            ),
        ];
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            cx.update(|cx| theme::apply(mode, cx));
            for Case {
                phase,
                error,
                present,
                absent,
            } in &cases
            {
                app.update(cx, |app, cx| {
                    app.updates.phase = phase.clone();
                    app.updates.error = error.map(String::from);
                    app.updates.window_open = true;
                    cx.notify();
                });
                assert!(shown(cx, w, "update-panel"), "{phase:?} in {mode:?}");
                for id in *present {
                    assert!(shown(cx, w, id), "{id} in {phase:?}, {mode:?}");
                }
                for id in *absent {
                    assert!(!shown(cx, w, id), "no {id} in {phase:?}, {mode:?}");
                }
            }
        }
    }

    #[gpui_kit::test]
    fn skip_cancels_download(cx: &mut TestAppContext) {
        let (_tmp, w, app) = app_with(cx, downloading(), true);
        click(cx, w, "update-skip");
        app.read_with(cx, |app, _| {
            assert!(app.updater.is_cancelled());
            assert_eq!(app.updates.phase, Phase::Idle);
            assert_eq!(app.prefs.updates.skipped_version.as_deref(), Some("9.9.9"));
        });
        assert!(!shown(cx, w, "update-panel"));
    }

    #[gpui_kit::test]
    fn cancel_stops_download(cx: &mut TestAppContext) {
        let (_tmp, w, app) = app_with(cx, downloading(), true);
        click(cx, w, "update-cancel");
        app.read_with(cx, |app, _| {
            assert!(app.updater.is_cancelled());
            assert_eq!(app.updates.phase, Phase::Available(upd()));
        });
        assert!(!shown(cx, w, "update-progress"));
    }

    #[gpui_kit::test]
    fn skip_without_download_does_not_cancel(cx: &mut TestAppContext) {
        let (_tmp, w, app) = app_with(cx, Phase::Available(upd()), true);
        click(cx, w, "update-skip");
        assert!(!app.read_with(cx, |app, _| app.updater.is_cancelled()));
    }
}
