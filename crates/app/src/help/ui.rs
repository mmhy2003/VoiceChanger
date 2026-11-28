//! Drawing the help: hover tips, ? on card titles, the tab-bar button, F1 and the Help panel.

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement, KeyBinding,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, actions, div, px,
};

use super::{Id, Item, Topic};
use crate::app::VcApp;
use crate::widgets::{self, Block};

actions!(voicechanger, [ToggleHelp]);

/// Widest tip, in points.
const TIP_WIDTH: f32 = 300.0;

/// Binds F1 to [`ToggleHelp`]. The binding is exact, so F1 with a modifier does nothing.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("f1", ToggleHelp, None)]);
}

/// Whether F1 toggles Help: not while Settings records a hotkey.
pub fn f1_toggles(recording_hotkey: bool) -> bool {
    !recording_hotkey
}

/// `el` with `id`'s tip: the entry's short text, then its range in muted text.
pub fn tip(target: &str, el: impl IntoElement, id: Id) -> Block {
    with_tip(target, el, move |cx| {
        tip_body().child(super::item(id).short).children(
            super::range_text(id)
                .map(|range| div().text_color(cx.theme().muted_foreground).child(range)),
        )
    })
}

/// `el` with a one-line tip.
pub fn text_tip(target: &str, el: impl IntoElement, text: impl Into<SharedString>) -> Block {
    let text = text.into();
    with_tip(target, el, move |_| tip_body().child(text.clone()))
}

/// `el` in an enabled container (`<target>-tip-target`) that shows `body` on hover, so a
/// greyed-out control keeps its tip.
fn with_tip<B: IntoElement>(
    target: &str,
    el: impl IntoElement,
    body: impl Fn(&App) -> B + 'static,
) -> Block {
    let body = Rc::new(body);
    div()
        .id(format!("{target}-tip-target"))
        .test_support()
        .tooltip(move |window, cx| {
            let body = Rc::clone(&body);
            Tooltip::element(move |_, cx| body(cx)).build(window, cx)
        })
        .child(el)
}

/// The tip's frame (`tip`), at most [`TIP_WIDTH`] wide.
fn tip_body() -> Block {
    v_flex().id("tip").test_support().max_w(px(TIP_WIDTH))
}

/// "? Help" at the right end of the tab bar, selected while Help is open.
pub fn tab_bar_button(app: &VcApp, cx: &mut Context<VcApp>) -> impl IntoElement + use<> {
    let button = Button::new("help-button")
        .label("? Help")
        .ghost()
        .selected(app.help.open)
        .on_click(cx.listener(|app, _, _, cx| {
            app.help.toggle(app.tab);
            cx.notify();
        }));
    text_tip("help-button", button, "Open the guide (F1)")
}

/// The Help panel: the topic chips, then the topic's entries in a scroll area.
pub fn help_panel(app: &VcApp, cx: &mut Context<VcApp>) -> impl IntoElement + use<> {
    let current = app.help.topic;
    let chips: Vec<_> = Topic::ALL
        .iter()
        .enumerate()
        .map(|(i, &t)| {
            Button::new(format!("help-topic-{i}"))
                .label(t.title())
                .ghost()
                .small()
                .selected(current == t)
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.help.topic = t;
                    cx.notify();
                }))
        })
        .collect();
    let muted = cx.theme().muted_foreground;
    let items = super::items(current);
    let entries = v_flex()
        .id("help-entries")
        .test_support()
        .min_h_0()
        .overflow_y_scroll()
        .gap(px(6.))
        .children(items.iter().map(|item| entry(item, muted)));
    widgets::panel(
        "help-panel",
        "Help".into(),
        |app, _| app.help.open = false,
        cx,
    )
    .child(h_flex().flex_wrap().gap_1().children(chips))
    .child(entries)
}

/// One guide entry: name, range, short text, then the rest in muted text.
fn entry(item: &Item, muted: Hsla) -> impl IntoElement + use<> {
    v_flex()
        .child(div().font_weight(FontWeight::SEMIBOLD).child(item.name))
        .children(
            item.id
                .and_then(super::range_text)
                .map(|range| div().text_color(muted).child(range)),
        )
        .child(item.short)
        .children((!item.more.is_empty()).then(|| div().text_color(muted).child(item.more)))
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::button::Button;
    use gpui_kit::component::{Disableable as _, ThemeMode};
    use gpui_kit::{Entity, Render, TestAppContext, Window};

    use super::*;
    use crate::testutil::{click, first_run_app, hover, open, press, shown, test_app};
    use crate::theme;

    #[gpui_kit::test]
    fn panel_draws_every_topic(cx: &mut TestAppContext) {
        let (_tmp, w, app) = test_app(cx);
        assert!(!shown(cx, w, "help-panel"));
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            cx.update(|cx| theme::apply(mode, cx));
            for topic in Topic::ALL {
                app.update(cx, |app, _| app.help.open_on(topic));
                assert!(shown(cx, w, "help-panel"), "{topic:?} in {mode:?}");
                assert!(shown(cx, w, "help-entries"), "{topic:?}");
                for i in 0..Topic::ALL.len() {
                    assert!(
                        shown(cx, w, &format!("help-topic-{i}")),
                        "{topic:?}: chip {i}"
                    );
                }
            }
        }
        for (i, topic) in Topic::ALL.into_iter().enumerate() {
            click(cx, w, &format!("help-topic-{i}"));
            assert_eq!(app.read_with(cx, |app, _| app.help.topic), topic);
        }
    }

    /// A card with a "?" on Audio devices, drawn for the app.
    struct CardView {
        app: Entity<VcApp>,
    }

    impl Render for CardView {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            self.app.update(cx, |_, cx| {
                widgets::card("card-devices", "Audio devices", Some(Topic::Devices), cx)
            })
        }
    }

    #[gpui_kit::test]
    fn card_question_opens_topic(cx: &mut TestAppContext) {
        let (_tmp, _, app) = test_app(cx);
        let drawn_for = app.clone();
        let (w, _) = open(cx, move |_, _| CardView { app: drawn_for });
        assert!(!shown(cx, w, "tip"));
        hover(cx, w, "card-audio-devices-help-tip-target");
        assert!(shown(cx, w, "tip"), "the ? has a tip");
        click(cx, w, "card-audio-devices-help");
        let help = app.read_with(cx, |app, _| app.help);
        assert!(help.open);
        assert_eq!(help.topic, Topic::Devices);
    }

    #[test]
    fn f1_toggles_pure() {
        assert!(f1_toggles(false));
        assert!(!f1_toggles(true));
    }

    #[gpui_kit::test]
    fn f1_toggles_without_modifiers_only(cx: &mut TestAppContext) {
        let (_tmp, w, app) = test_app(cx);
        cx.update(bind_keys);
        let open = |cx: &mut TestAppContext| app.read_with(cx, |app, _| app.help.open);
        press(cx, w, "f1");
        assert!(open(cx), "F1 opens Help");
        press(cx, w, "ctrl-f1");
        assert!(open(cx), "Ctrl+F1 does nothing");
        press(cx, w, "f1");
        assert!(!open(cx), "F1 closes Help");
        app.update(cx, |app, _| app.recording_hotkey = true);
        press(cx, w, "f1");
        assert!(!open(cx), "F1 is inert while recording a hotkey");
    }

    /// An enabled and a disabled button, each with a tip.
    struct TipView;

    impl Render for TipView {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            v_flex()
                .child(tip(
                    "start",
                    Button::new("start").label("Start"),
                    Id::StartStop,
                ))
                .child(tip(
                    "pitch",
                    Button::new("pitch").label("Pitch").disabled(true),
                    Id::Pitch,
                ))
        }
    }

    #[gpui_kit::test]
    fn tip_on_enabled_and_disabled_controls(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (w, _) = open(cx, |_, _| TipView);
        assert!(!shown(cx, w, "tip"));
        for target in ["pitch-tip-target", "start-tip-target"] {
            hover(cx, w, target);
            assert!(shown(cx, w, "tip"), "{target} shows its tip");
        }
    }

    #[gpui_kit::test]
    fn help_close_button_closes(cx: &mut TestAppContext) {
        let (_tmp, w, app) = test_app(cx);
        app.update(cx, |app, _| app.help.open_on(Topic::Voice));
        assert!(shown(cx, w, "help-panel"));
        click(cx, w, "help-panel-close");
        assert!(!app.read_with(cx, |app, _| app.help.open));
        assert!(!shown(cx, w, "help-panel"));
    }

    #[gpui_kit::test]
    fn first_run_opens_help(cx: &mut TestAppContext) {
        let (_tmp, w, app) = first_run_app(cx);
        assert!(shown(cx, w, "help-panel"));
        assert_eq!(app.read_with(cx, |app, _| app.help.topic), Topic::Start);
    }
}
