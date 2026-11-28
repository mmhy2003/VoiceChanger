//! Reusable widgets: cards, the floating panel, two columns, labelled sliders, number fields,
//! level meters and symbol icons.

use std::ops::RangeInclusive;

use gpui_kit::base::ObservedElement;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{InputState, NumberInput, NumberInputEvent, StepAction};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Div, ElementId, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window, div, prelude::FluentBuilder as _, px, relative,
};
use vc_audio::gain_to_db;

use crate::app::VcApp;
use crate::help::{self, Topic};
use crate::theme::{self, MONO};

/// A block with an id that tests can find.
pub type Block = ObservedElement<Stateful<Div>>;

/// Below this window width, two-column cards stack in one column.
pub const STACK_BELOW: f32 = 680.0;

pub fn stacks(width: f32) -> bool {
    width < STACK_BELOW
}

/// A raised card titled `title`; with a `help` topic, a "?" in its title opens Help on it.
#[cfg_attr(not(test), expect(dead_code, reason = "drawn from step 9"))]
pub fn card(
    id: &'static str,
    title: &'static str,
    help: Option<Topic>,
    cx: &mut Context<VcApp>,
) -> Block {
    let theme = cx.theme();
    let heading = h_flex()
        .gap_1()
        .child(
            div()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.muted_foreground)
                .child(title.to_uppercase()),
        )
        .children(help.map(|topic| {
            let id = help_id(topic);
            let button = Button::new(id.clone())
                .label("?")
                .ghost()
                .xsmall()
                .on_click(cx.listener(move |app, _, _, cx| {
                    app.help.open_on(topic);
                    cx.notify();
                }));
            help::ui::text_tip(&id, button, format!("Open Help on {}", topic.title()))
        }));
    v_flex()
        .id(id)
        .test_support()
        .gap_2()
        .p_3()
        .rounded(theme.radius_lg)
        .bg(theme.group_box)
        .border_1()
        .border_color(theme.border)
        .shadow(theme::elevation(cx))
        .child(heading)
}

/// The id of a card's "?": `card-<topic title in lower kebab>-help`.
fn help_id(topic: Topic) -> String {
    format!(
        "card-{}-help",
        topic.title().to_lowercase().replace(' ', "-")
    )
}

/// A non-modal panel floating at the top right, titled `title`, whose ✕ (`<id>-close`) runs
/// `on_close`. The rest of the window stays usable.
pub fn panel(
    id: &'static str,
    title: SharedString,
    on_close: impl Fn(&mut VcApp, &mut Context<VcApp>) + 'static,
    cx: &mut Context<VcApp>,
) -> Block {
    let theme = cx.theme();
    let title_bar = h_flex()
        .gap_2()
        .pb_2()
        .border_b_1()
        .border_color(theme.border)
        .child(
            div()
                .flex_1()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title),
        )
        .child(
            Button::new(format!("{id}-close"))
                .icon(IconName::Close)
                .ghost()
                .xsmall()
                .on_click(cx.listener(move |app, _, _, cx| {
                    on_close(app, cx);
                    cx.notify();
                })),
        );
    v_flex()
        .id(id)
        .test_support()
        .absolute()
        .top(px(56.))
        .right(px(12.))
        .w(px(340.))
        .max_h(relative(0.8))
        .overflow_y_scroll()
        .occlude()
        .gap_2()
        .p_3()
        .rounded(theme.radius_lg)
        .bg(theme.popover)
        .border_1()
        .border_color(theme.border)
        .shadow(theme::elevation(cx))
        .child(title_bar)
}

/// `l` and `r` side by side, or one above the other in a window narrower than [`STACK_BELOW`].
#[cfg_attr(not(test), expect(dead_code, reason = "drawn from step 9"))]
pub fn columns(window: &Window, l: impl IntoElement, r: impl IntoElement) -> Div {
    let (l, r) = (
        div().flex_1().min_w_0().child(l),
        div().flex_1().min_w_0().child(r),
    );
    if stacks(window.viewport_size().width.into()) {
        v_flex().gap_3().child(l).child(r)
    } else {
        h_flex().items_start().gap_3().child(l).child(r)
    }
}

/// A GPUI Kit slider and whether the user is dragging it.
#[cfg_attr(not(test), expect(dead_code, reason = "drawn from step 9"))]
pub struct SliderField {
    pub state: Entity<SliderState>,
    pub dragging: bool,
}

/// A slider edit: still dragging, or let go (also a click or a key step).
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(not(test), expect(dead_code, reason = "drawn from step 9"))]
pub enum SliderEdit {
    Changed(f32),
    Released(f32),
}

#[cfg_attr(not(test), expect(dead_code, reason = "drawn from step 9"))]
impl SliderField {
    pub fn new(range: RangeInclusive<f32>, step: f32, value: f32, cx: &mut App) -> Self {
        let state = cx.new(|_| {
            SliderState::new()
                .min(*range.start())
                .max(*range.end())
                .step(step)
                .default_value(value)
        });
        Self {
            state,
            dragging: false,
        }
    }

    /// Shows `value`, unless the user is dragging or it is already shown.
    pub fn sync(&self, value: f32, window: &mut Window, cx: &mut App) {
        if self.dragging || self.state.read(cx).value().end() == value {
            return;
        }
        self.state
            .update(cx, |state, cx| state.set_value(value, window, cx));
    }

    /// Maps a slider event to an edit and tracks the drag.
    pub fn edit(&mut self, event: &SliderEvent) -> SliderEdit {
        match event {
            SliderEvent::Change(v) => {
                self.dragging = true;
                SliderEdit::Changed(v.end())
            }
            SliderEvent::Release(v) => {
                self.dragging = false;
                SliderEdit::Released(v.end())
            }
        }
    }
}

/// `label`, the slider and `value_text` on one row; greyed out and inert when not `enabled`.
#[cfg_attr(not(test), expect(dead_code, reason = "drawn from step 9"))]
pub fn labelled_slider(
    id: &'static str,
    label: &'static str,
    f: &SliderField,
    value_text: String,
    enabled: bool,
) -> Block {
    h_flex()
        .id(id)
        .test_support()
        .gap_3()
        .when(!enabled, |row| row.opacity(0.5))
        .child(div().w(px(120.)).flex_none().child(label))
        .child(Slider::new(&f.state).disabled(!enabled).flex_1())
        .child(
            div()
                .w(px(72.))
                .flex_none()
                .font_family(MONO)
                .text_right()
                .child(value_text),
        )
}

/// The trimmed whole number in `text`, clamped to `range`.
#[cfg_attr(not(test), expect(dead_code, reason = "drawn from step 10"))]
pub fn parse_number(text: &str, range: &RangeInclusive<i32>) -> Option<i32> {
    let n = text.trim().parse::<i32>().ok()?;
    Some(n.clamp(*range.start(), *range.end()))
}

/// `value` moved by `delta`, clamped to `range`.
#[cfg_attr(not(test), expect(dead_code, reason = "drawn from step 10"))]
pub fn step_number(value: i32, delta: i32, range: &RangeInclusive<i32>) -> i32 {
    value
        .saturating_add(delta)
        .clamp(*range.start(), *range.end())
}

/// A small number input with − (`<id>-dec`) and + (`<id>-inc`). The buttons emit
/// [`NumberInputEvent::Step`] on `state`, as the Up and Down keys do; its owner applies
/// [`step_number`] and [`parse_number`].
#[cfg_attr(not(test), expect(dead_code, reason = "drawn from step 10"))]
pub fn number_field(
    id: impl Into<ElementId>,
    state: &Entity<InputState>,
    enabled: bool,
) -> impl IntoElement {
    let id = id.into();
    let step = |suffix: &str, icon: IconName, action: StepAction| {
        let state = state.clone();
        Button::new(format!("{id}-{suffix}"))
            .icon(icon)
            .ghost()
            .xsmall()
            .disabled(!enabled)
            .on_click(move |_, _, cx| {
                state.update(cx, |_, cx| cx.emit(NumberInputEvent::Step(action)));
            })
    };
    h_flex()
        .id(id.clone())
        .test_support()
        .gap_1()
        .child(step("dec", IconName::Minus, StepAction::Decrement))
        .child(
            NumberInput::new(state)
                .stepper(false)
                .disabled(!enabled)
                .xsmall()
                .w(px(56.)),
        )
        .child(step("inc", IconName::Plus, StepAction::Increment))
}

/// `text` with its leading symbol drawn as an icon.
#[cfg_attr(not(test), expect(dead_code, reason = "drawn from step 9"))]
pub fn icon_text(text: &str) -> Div {
    let (icon, rest) = split_symbol(text);
    h_flex()
        .gap_1()
        .children(icon.map(|i| Icon::new(i).small()))
        .child(rest.to_owned())
}

/// Symbols that start a label and are drawn as icons, because Geist has no glyph for them.
#[cfg_attr(not(test), expect(dead_code, reason = "drawn from step 9"))]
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
#[cfg_attr(not(test), expect(dead_code, reason = "drawn from step 9"))]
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
#[cfg_attr(not(test), expect(dead_code, reason = "drawn from step 9"))]
const FLOOR_DB: f32 = -60.0;

/// Release time constant of a meter, in seconds.
const RELEASE_S: f32 = 0.3;

/// Maps a linear peak to 0..=1 over -60..0 dBFS.
#[cfg_attr(not(test), expect(dead_code, reason = "drawn from step 9"))]
pub fn level_to_fraction(peak: f32) -> f32 {
    ((gain_to_db(peak) - FLOOR_DB) / -FLOOR_DB).clamp(0.0, 1.0)
}

/// A meter's level text: "-∞ dB" below the floor, else one decimal.
#[cfg_attr(not(test), expect(dead_code, reason = "drawn from step 9"))]
pub fn meter_text(shown: f32) -> String {
    let db = gain_to_db(shown);
    if db < FLOOR_DB {
        "-∞ dB".to_string()
    } else {
        format!("{db:.1} dB")
    }
}

/// `label`, a green bar at the level `shown` and its text in Geist Mono.
#[cfg_attr(not(test), expect(dead_code, reason = "drawn from step 9"))]
pub fn meter(id: &'static str, label: &'static str, shown: f32, cx: &App) -> Block {
    let theme = cx.theme();
    h_flex()
        .id(id)
        .test_support()
        .gap_3()
        .child(div().w(px(120.)).flex_none().child(label))
        .child(
            div()
                .flex_1()
                .h_2()
                .rounded_full()
                .bg(theme.secondary)
                .child(
                    div()
                        .h_full()
                        .w(relative(level_to_fraction(shown)))
                        .rounded_full()
                        .bg(theme.success),
                ),
        )
        .child(
            div()
                .w(px(72.))
                .flex_none()
                .font_family(MONO)
                .text_right()
                .child(meter_text(shown)),
        )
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

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::component::ThemeMode;
    use gpui_kit::component::slider::SliderValue;
    use gpui_kit::{Render, TestAppContext};
    use vc_audio::db_to_gain;

    use super::*;
    use crate::testutil::{click, open, shown, test_app};
    use crate::theme;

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

    #[test]
    fn meter_text_cases() {
        assert_eq!(meter_text(0.0), "-∞ dB");
        assert_eq!(meter_text(1.0), "0.0 dB");
        assert_eq!(meter_text(db_to_gain(-12.0)), "-12.0 dB");
    }

    #[test]
    fn stacks_below_680() {
        assert!(stacks(679.0));
        assert!(!stacks(680.0));
    }

    #[test]
    fn help_slug_is_lower_kebab() {
        assert_eq!(help_id(Topic::Devices), "card-audio-devices-help");
        assert_eq!(help_id(Topic::Voice), "card-voice-help");
    }

    #[test]
    fn parse_number_clamps() {
        let range = -24..=24;
        assert_eq!(parse_number("5", &range), Some(5));
        assert_eq!(parse_number("99", &range), Some(24));
        assert_eq!(parse_number("-99", &range), Some(-24));
        assert_eq!(parse_number(" 3 ", &range), Some(3));
        assert_eq!(parse_number("x", &range), None);
        assert_eq!(parse_number("", &range), None);
    }

    #[test]
    fn step_number_clamps() {
        let range = -24..=24;
        assert_eq!(step_number(24, 1, &range), 24);
        assert_eq!(step_number(-24, -1, &range), -24);
        assert_eq!(step_number(0, 1, &range), 1);
        assert_eq!(step_number(7, 1, &(0..=7)), 7);
    }

    #[gpui_kit::test]
    fn slider_edit_maps_events(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let mut f = cx.update(|cx| SliderField::new(-20.0..=20.0, 0.5, 0.0, cx));
        assert!(!f.dragging);
        let changed = f.edit(&SliderEvent::Change(SliderValue::Single(3.0)));
        assert_eq!(changed, SliderEdit::Changed(3.0));
        assert!(f.dragging);
        let released = f.edit(&SliderEvent::Release(SliderValue::Single(4.0)));
        assert_eq!(released, SliderEdit::Released(4.0));
        assert!(!f.dragging);
    }

    #[gpui_kit::test]
    fn slider_sync_skips_while_dragging(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let (w, _) = open(cx, |_, _| Blank);
        let mut f = cx.update(|cx| SliderField::new(-20.0..=20.0, 0.5, 0.0, cx));
        let value =
            |f: &SliderField, cx: &mut TestAppContext| cx.read(|cx| f.state.read(cx).value().end());
        let sync = |f: &SliderField, v: f32, cx: &mut TestAppContext| {
            cx.update_window(w, |_, window, cx| f.sync(v, window, cx))
                .expect("the test window is open");
        };
        sync(&f, 5.0, cx);
        assert_eq!(value(&f, cx), 5.0);
        f.edit(&SliderEvent::Change(SliderValue::Single(6.0)));
        sync(&f, -3.0, cx);
        assert_eq!(value(&f, cx), 5.0, "no sync while dragging");
        f.edit(&SliderEvent::Release(SliderValue::Single(6.0)));
        sync(&f, -3.0, cx);
        assert_eq!(value(&f, cx), -3.0);
    }

    struct Blank;

    impl Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    /// Every widget once, the cards and the panel drawn for the app entity.
    struct Gallery {
        app: Entity<VcApp>,
        on: SliderField,
        off: SliderField,
        pitch: Entity<InputState>,
        closed: Rc<Cell<bool>>,
        steps: Vec<StepAction>,
    }

    impl Render for Gallery {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let closed = Rc::clone(&self.closed);
            let (plain, helped, panel) = self.app.update(cx, |_, cx| {
                (
                    card("card-plain", "Plain", None, cx),
                    card("card-voice", "Voice", Some(Topic::Voice), cx),
                    panel(
                        "gallery-panel",
                        "Gallery".into(),
                        move |_, _| closed.set(true),
                        cx,
                    ),
                )
            });
            div()
                .relative()
                .size_full()
                .child(plain.child("Body"))
                .child(helped)
                .child(columns(
                    window,
                    div().id("col-left").test_support().child("Left"),
                    div().id("col-right").test_support().child("Right"),
                ))
                .child(labelled_slider(
                    "slider-on",
                    "Gain",
                    &self.on,
                    "0.0 dB".into(),
                    true,
                ))
                .child(labelled_slider(
                    "slider-off",
                    "Monitor",
                    &self.off,
                    "-12.0 dB".into(),
                    false,
                ))
                .child(number_field("pitch", &self.pitch, true))
                .child(meter("meter-in", "Input", 0.5, cx))
                .child(icon_text("⚠ Warning"))
                .child(panel.child("Panel body"))
        }
    }

    #[gpui_kit::test]
    fn widgets_render_in_both_themes(cx: &mut TestAppContext) {
        let (_tmp, _, app) = test_app(cx);
        let closed = Rc::new(Cell::new(false));
        let flag = Rc::clone(&closed);
        let drawn_for = app.clone();
        let (w, gallery) = open(cx, move |window, cx| {
            let pitch = cx.new(|cx| InputState::new(window, cx).default_value("0"));
            cx.subscribe(&pitch, |g: &mut Gallery, _, e: &NumberInputEvent, _| {
                let NumberInputEvent::Step(action) = e;
                g.steps.push(*action);
            })
            .detach();
            Gallery {
                app: drawn_for,
                on: SliderField::new(-20.0..=20.0, 0.5, 0.0, cx),
                off: SliderField::new(-40.0..=0.0, 0.5, -12.0, cx),
                pitch,
                closed: flag,
                steps: Vec::new(),
            }
        });
        let ids = [
            "card-plain",
            "card-voice",
            "card-voice-help",
            "col-left",
            "col-right",
            "slider-on",
            "slider-off",
            "pitch",
            "pitch-dec",
            "pitch-inc",
            "meter-in",
            "gallery-panel",
            "gallery-panel-close",
        ];
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            cx.update(|cx| theme::apply(mode, cx));
            for id in ids {
                assert!(shown(cx, w, id), "{id} shown in {mode:?}");
            }
            assert!(!shown(cx, w, "card-plain-help"), "no ? without a topic");
        }

        let help = |cx: &mut TestAppContext| app.read_with(cx, |a, _| (a.help.open, a.help.topic));
        assert!(!help(cx).0);
        click(cx, w, "card-voice-help");
        assert_eq!(help(cx), (true, Topic::Voice));

        assert!(!closed.get());
        click(cx, w, "gallery-panel-close");
        assert!(closed.get(), "the close button ran on_close");

        click(cx, w, "pitch-inc");
        click(cx, w, "pitch-dec");
        let steps = gallery.read_with(cx, |g, _| g.steps.clone());
        assert_eq!(steps, [StepAction::Increment, StepAction::Decrement]);

        // The row's centre is left of the slider's, so a click there moves an enabled one.
        click(cx, w, "slider-on");
        let on = gallery.read_with(cx, |g, cx| g.on.state.read(cx).value().end());
        assert!(on < 0.0, "the click moved the enabled slider to {on}");
        click(cx, w, "slider-off");
        let off = gallery.read_with(cx, |g, cx| g.off.state.read(cx).value().end());
        assert_eq!(off, -12.0, "a disabled slider takes no input");
    }
}
