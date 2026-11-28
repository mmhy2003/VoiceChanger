//! Voice tab: the Model list with the original voice, Start/Stop and Bypass, live voice controls,
//! level meters, status and the banner.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::searchable_list::SearchableListItem;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::slider::SliderEvent;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IconName, Sizable as _, h_flex, v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Styled as _, Subscription, TestSupportExt as _, Window, div,
};
use vc_audio::SessionInfo;
use vc_engine::stream::settings::GATE_DB_RANGE;
use vc_models::PITCH_RANGE;

use crate::app::{AUDIO_DEAD, GAIN_DB_RANGE, Tab, VcApp};
use crate::help::{self, Id, Topic};
use crate::source::{ORIGINAL_VOICE, VoiceSource};
use crate::theme::MONO;
use crate::widgets::{self, SliderEdit, SliderField};

/// Shown under the sliders while the original voice is selected.
const CONVERTED_ONLY: &str = "Pitch and noise gate apply to converted voices only.";

/// The text beside the Model list: the model's state, or that nothing is converted.
pub fn model_state(model_chosen: bool, slot_label: String) -> String {
    if model_chosen {
        slot_label
    } else {
        "Original voice · no conversion".to_string()
    }
}

/// What was clicked in the Model list.
#[derive(Clone, Debug, PartialEq)]
pub enum Pick {
    Original,
    Model(String),
}

/// One entry of the Model list.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    title: SharedString,
    pick: Pick,
}

impl SearchableListItem for Choice {
    type Value = Pick;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &Pick {
        &self.pick
    }
}

/// "Original voice (no model)" first, then the library entries whose file exists.
fn choices(app: &VcApp) -> Vec<Choice> {
    let original = Choice {
        title: ORIGINAL_VOICE.into(),
        pick: Pick::Original,
    };
    let models = app
        .library
        .entries()
        .iter()
        .filter(|e| app.library.file_exists(e))
        .map(|e| Choice {
            title: e.name.clone().into(),
            pick: Pick::Model(e.id.clone()),
        });
    std::iter::once(original).chain(models).collect()
}

/// The Voice tab's stateful controls and what they last showed.
pub struct VoiceWidgets {
    pub model: Entity<SelectState<Vec<Choice>>>,
    pub pitch: SliderField,
    pub input: SliderField,
    pub output: SliderField,
    pub gate: SliderField,
    shown_choices: Vec<Choice>,
    shown_pick: Pick,
}

impl VoiceWidgets {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        let pitch_range = *PITCH_RANGE.start() as f32..=*PITCH_RANGE.end() as f32;
        let gain = GAIN_DB_RANGE;
        Self {
            model: cx.new(|cx| SelectState::new(Vec::new(), None, window, cx)),
            pitch: SliderField::new(pitch_range, 1.0, 0.0, cx),
            input: SliderField::new(gain.clone(), 0.5, 0.0, cx),
            output: SliderField::new(gain, 0.5, 0.0, cx),
            gate: SliderField::new(GATE_DB_RANGE, 1.0, *GATE_DB_RANGE.start(), cx),
            shown_choices: Vec::new(),
            shown_pick: Pick::Original,
        }
    }

    /// Turns the controls' events into app changes.
    pub fn subscribe(&self, window: &mut Window, cx: &mut Context<VcApp>) -> Vec<Subscription> {
        let slider = |field: &SliderField,
                      window: &mut Window,
                      cx: &mut Context<VcApp>,
                      apply: fn(&mut VcApp, f32),
                      pick: fn(&mut VoiceWidgets) -> &mut SliderField| {
            cx.subscribe_in(
                &field.state,
                window,
                move |app, _, e: &SliderEvent, _, cx| {
                    let (SliderEdit::Changed(v) | SliderEdit::Released(v)) =
                        pick(&mut app.voice_widgets).edit(e);
                    apply(app, v);
                    cx.notify();
                },
            )
        };
        vec![
            slider(
                &self.pitch,
                window,
                cx,
                |app, v| {
                    app.state.voice.pitch = v.round() as i32;
                    app.pitch_changed();
                },
                |w| &mut w.pitch,
            ),
            slider(
                &self.input,
                window,
                cx,
                |app, v| app.state.voice.input_db = v,
                |w| &mut w.input,
            ),
            slider(
                &self.output,
                window,
                cx,
                |app, v| app.state.voice.output_db = v,
                |w| &mut w.output,
            ),
            slider(
                &self.gate,
                window,
                cx,
                |app, v| app.state.voice.gate_db = v,
                |w| &mut w.gate,
            ),
            cx.subscribe_in(
                &self.model,
                window,
                |app, _, e: &SelectEvent<Vec<Choice>>, _, cx| {
                    let SelectEvent::Confirm(Some(pick)) = e else {
                        return;
                    };
                    match pick {
                        Pick::Original => app.select_original(),
                        Pick::Model(id) => app.select_model(id),
                    }
                    cx.notify();
                },
            ),
        ]
    }

    /// Shows the app's Model list, choice and voice settings in the controls.
    pub fn sync(app: &mut VcApp, window: &mut Window, cx: &mut App) {
        let choices = choices(app);
        let pick = app
            .chosen_model()
            .map_or(Pick::Original, |e| Pick::Model(e.id.clone()));
        let voice = app.state.voice;
        let w = &mut app.voice_widgets;
        let new_items = w.shown_choices != choices;
        if new_items {
            w.shown_choices = choices.clone();
            w.model.update(cx, |s, cx| s.set_items(choices, window, cx));
        }
        if new_items || w.shown_pick != pick {
            w.shown_pick = pick.clone();
            w.model
                .update(cx, |s, cx| s.set_selected_value(&pick, window, cx));
        }
        w.pitch.sync(voice.pitch as f32, window, cx);
        w.input.sync(voice.input_db, window, cx);
        w.output.sync(voice.output_db, window, cx);
        w.gate.sync(voice.gate_db, window, cx);
    }
}

/// The Voice tab: the banner, the Voice card, then Controls and Levels side by side.
pub fn render(
    app: &VcApp,
    window: &mut Window,
    cx: &mut Context<VcApp>,
) -> impl IntoElement + use<> {
    v_flex()
        .gap_3()
        .children(banner(app, cx))
        .child(voice_card(app, cx))
        .child(widgets::columns(
            window,
            controls_card(app, cx),
            levels_card(app, cx),
        ))
}

/// Why audio stopped or could not start, in the danger colour, with Dismiss.
fn banner(app: &VcApp, cx: &mut Context<VcApp>) -> Option<impl IntoElement + use<>> {
    let text = app.banner.clone()?;
    let danger = cx.theme().danger;
    Some(
        h_flex()
            .id("voice-banner")
            .test_support()
            .gap_2()
            .p_2()
            .rounded(cx.theme().radius)
            .border_1()
            .border_color(danger)
            .child(div().flex_1().text_color(danger).child(text))
            .child(
                Button::new("voice-banner-dismiss")
                    .label("Dismiss")
                    .small()
                    .on_click(cx.listener(|app, _, _, cx| {
                        app.banner = None;
                        cx.notify();
                    })),
            ),
    )
}

/// The Model list with Start or Stop, the model's state, Bypass and why Start is disabled.
fn voice_card(app: &VcApp, cx: &mut Context<VcApp>) -> impl IntoElement + use<> {
    let muted = cx.theme().muted_foreground;
    let chosen = app.model_chosen();
    let running = app.is_running();
    let hint = if running { None } else { app.start_blocked() };
    let (id, start_stop) = if running {
        let stop = Button::new("voice-stop")
            .icon(IconName::Square)
            .label("Stop")
            .on_click(cx.listener(|app, _, _, cx| {
                app.stop();
                cx.notify();
            }));
        ("voice-stop", stop)
    } else {
        let start = Button::new("voice-start")
            .icon(IconName::Play)
            .label("Start")
            .primary()
            .disabled(hint.is_some())
            .on_click(cx.listener(|app, _, _, cx| {
                app.start();
                cx.notify();
            }));
        ("voice-start", start)
    };
    let select = div()
        .id("voice-model")
        .test_support()
        .child(Select::new(&app.voice_widgets.model).id("voice-model-select"));
    let picker = h_flex()
        .gap_2()
        .child(help::ui::tip("voice-model", select, Id::Model).flex_1())
        .child(help::ui::tip(id, start_stop, Id::StartStop));
    let line = |id: &'static str, text: String| {
        div()
            .id(id)
            .test_support()
            .text_sm()
            .text_color(muted)
            .child(text)
    };
    let no_models = app.library.entries().is_empty().then(|| {
        h_flex().gap_2().child("No models yet.").child(
            Button::new("voice-open-models")
                .label("Open Models")
                .small()
                .on_click(cx.listener(|app, _, _, cx| {
                    app.tab = Tab::Models;
                    cx.notify();
                })),
        )
    });
    let bypass = Checkbox::new("voice-bypass")
        .label("Bypass: send my original voice")
        .checked(app.bypass)
        .disabled(!chosen)
        .on_click(cx.listener(|app, checked: &bool, _, cx| {
            app.bypass = *checked;
            cx.notify();
        }));
    widgets::card("card-voice", "Voice", Some(Topic::Voice), cx)
        .child(picker)
        .child(line(
            "voice-model-state",
            model_state(chosen, app.model.label()),
        ))
        .children(
            app.pending
                .as_ref()
                .map(|p| line("voice-pending", format!("Switching to {}…", p.name))),
        )
        .children(no_models)
        .child(help::ui::tip("voice-bypass", bypass, Id::Bypass))
        .children(hint.map(|hint| line("voice-start-hint", hint.to_string())))
}

/// Pitch, the gains and the noise gate. Pitch and the gate only act on a converted voice.
fn controls_card(app: &VcApp, cx: &mut Context<VcApp>) -> impl IntoElement + use<> {
    let muted = cx.theme().muted_foreground;
    let chosen = app.model_chosen();
    let (w, voice) = (&app.voice_widgets, app.state.voice);
    let slider = |id: &'static str, label, f, text, enabled, tip| {
        help::ui::tip(
            id,
            widgets::labelled_slider(id, label, f, text, enabled),
            tip,
        )
    };
    widgets::card("card-controls", "Controls", None, cx)
        .child(slider(
            "voice-pitch",
            "Pitch",
            &w.pitch,
            format!("{} st", voice.pitch),
            chosen,
            Id::Pitch,
        ))
        .child(slider(
            "voice-input-gain",
            "Input gain",
            &w.input,
            format!("{:.1} dB", voice.input_db),
            true,
            Id::InputGain,
        ))
        .child(slider(
            "voice-output-gain",
            "Output gain",
            &w.output,
            format!("{:.1} dB", voice.output_db),
            true,
            Id::OutputGain,
        ))
        .child(slider(
            "voice-gate",
            "Noise gate",
            &w.gate,
            format!("{:.0} dB", voice.gate_db),
            chosen,
            Id::NoiseGate,
        ))
        .children((!chosen).then(|| {
            div()
                .id("voice-converted-only")
                .test_support()
                .text_sm()
                .text_color(muted)
                .child(CONVERTED_ONLY)
        }))
}

/// The input and output meters and the session's status line.
fn levels_card(app: &VcApp, cx: &mut Context<VcApp>) -> impl IntoElement + use<> {
    let muted = cx.theme().muted_foreground;
    let input = widgets::meter("meter-input", "Input", app.input_meter.shown, cx);
    let output = widgets::meter("meter-output", "Output", app.output_meter.shown, cx);
    let status = status_line(
        app.session_info,
        app.session_source == Some(VoiceSource::Original),
    );
    widgets::card("card-levels", "Levels", None, cx)
        .child(help::ui::tip("meter-input", input, Id::Meters))
        .child(help::ui::tip("meter-output", output, Id::Meters))
        .child(
            div()
                .id("voice-status")
                .test_support()
                .text_sm()
                .font_family(MONO)
                .text_color(muted)
                .child(status),
        )
}

/// Why Start is disabled, or `None` when it can be pressed: a dead audio thread first,
/// then the device `blocker`, then a chosen model that is not loaded.
pub fn start_hint(
    audio_alive: bool,
    blocker: Option<&'static str>,
    voice_ready: bool,
) -> Option<&'static str> {
    if !audio_alive {
        Some(AUDIO_DEAD)
    } else if blocker.is_some() {
        blocker
    } else if !voice_ready {
        Some("The model is not loaded")
    } else {
        None
    }
}

/// "Stopped", or the running session's voice and sample rates.
pub fn status_line(info: Option<SessionInfo>, original: bool) -> String {
    let Some(info) = info else {
        return "Stopped".to_string();
    };
    let monitor = info.monitor_rate.map_or_else(|| "off".to_string(), khz);
    let voice = if original { "original voice · " } else { "" };
    format!(
        "Running · {voice}input {} · cable {} · monitor {monitor}",
        khz(info.input_rate),
        khz(info.cable_rate)
    )
}

/// 48000 -> "48 kHz", 44100 -> "44.1 kHz".
pub(crate) fn khz(rate: u32) -> String {
    let text = format!("{:.1}", f64::from(rate) / 1000.0);
    format!("{} kHz", text.strip_suffix(".0").unwrap_or(&text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::ORIGINAL_VOICE;

    #[test]
    fn start_hint_order() {
        const BLOCKER: &str = "Pick a cable output";
        assert_eq!(start_hint(false, Some(BLOCKER), false), Some(AUDIO_DEAD));
        assert_eq!(start_hint(false, None, true), Some(AUDIO_DEAD));
        assert_eq!(start_hint(true, Some(BLOCKER), false), Some(BLOCKER));
        assert_eq!(start_hint(true, Some(BLOCKER), true), Some(BLOCKER));
        assert_eq!(
            start_hint(true, None, false),
            Some("The model is not loaded")
        );
        assert_eq!(start_hint(true, None, true), None);
    }

    #[test]
    fn start_hint_original_voice_needs_no_model() {
        use crate::source::{start_source, wanted_source};
        // (model_chosen, bypass), with a model that is not loaded.
        let ready = |chosen, bypass| start_source(wanted_source(chosen, bypass), false).is_some();
        assert_eq!(start_hint(true, None, ready(false, false)), None);
        assert_eq!(
            start_hint(true, None, ready(true, false)),
            Some("The model is not loaded")
        );
        // Bypass asks for the original voice, which needs no model.
        assert_eq!(start_hint(true, None, ready(true, true)), None);
    }

    #[test]
    fn model_state_original_and_model() {
        assert_eq!(ORIGINAL_VOICE, "Original voice (no model)");
        let slot = "Ana · 40 kHz · DirectML (GPU 0)".to_string();
        assert_eq!(
            model_state(false, slot.clone()),
            "Original voice · no conversion"
        );
        assert_eq!(model_state(true, slot.clone()), slot);
    }

    #[test]
    fn status_line_stopped() {
        assert_eq!(status_line(None, false), "Stopped");
    }

    #[test]
    fn status_line_running_monitor_off() {
        let info = SessionInfo {
            input_rate: 44100,
            cable_rate: 48000,
            monitor_rate: None,
        };
        assert_eq!(
            status_line(Some(info), false),
            "Running · input 44.1 kHz · cable 48 kHz · monitor off"
        );
    }

    #[test]
    fn status_line_running_monitor_on() {
        let info = SessionInfo {
            input_rate: 48000,
            cable_rate: 48000,
            monitor_rate: Some(96000),
        };
        assert_eq!(
            status_line(Some(info), false),
            "Running · input 48 kHz · cable 48 kHz · monitor 96 kHz"
        );
    }

    #[test]
    fn status_line_running_original() {
        let info = SessionInfo {
            input_rate: 48000,
            cable_rate: 48000,
            monitor_rate: None,
        };
        assert_eq!(
            status_line(Some(info), true),
            "Running · original voice · input 48 kHz · cable 48 kHz · monitor off"
        );
        assert_eq!(status_line(None, true), "Stopped");
    }

    mod view {
        use gpui_kit::component::ThemeMode;
        use gpui_kit::component::slider::SliderValue;
        use gpui_kit::test::TestWindowExt as _;
        use gpui_kit::{AnyWindowHandle, Bounds, Pixels, TestAppContext, px, size};

        use super::super::*;
        use vc_audio::DeviceList;

        use crate::app::{AppState, Tab};
        use crate::config::Config;
        use crate::switch::PendingSwitch;
        use crate::testutil::{click, hover, shown, test_app};
        use crate::theme;

        /// Whether the control `id` in the current frame is disabled.
        fn disabled(cx: &mut TestAppContext, w: AnyWindowHandle, id: &str) -> bool {
            cx.update_window(w, |_, window, cx| {
                window.render_frame(cx);
                window.find(id.to_owned()).disabled() == Some(true)
            })
            .expect("the test window is open")
        }

        /// Adds the model "Ana" to the library; returns its id.
        fn add_ana(cx: &mut TestAppContext, app: &Entity<VcApp>) -> String {
            app.update(cx, |app, cx| {
                cx.notify();
                app.library
                    .add_bytes("Ana", b"x", 40000, true)
                    .expect("add a model")
                    .id
            })
        }

        fn always(cx: &mut TestAppContext, w: AnyWindowHandle, mode: ThemeMode) {
            for id in [
                "voice-body",
                "card-voice",
                "card-voice-help",
                "voice-model",
                "voice-model-state",
                "voice-bypass",
                "card-controls",
                "voice-pitch",
                "voice-input-gain",
                "voice-output-gain",
                "voice-gate",
                "card-levels",
                "meter-input",
                "meter-output",
                "voice-status",
            ] {
                assert!(shown(cx, w, id), "{id} in {mode:?}");
            }
        }

        #[gpui_kit::test]
        fn voice_renders_states_in_both_themes(cx: &mut TestAppContext) {
            for mode in [ThemeMode::Dark, ThemeMode::Light] {
                let (_tmp, w, app) = test_app(cx);
                cx.update(|cx| theme::apply(mode, cx));

                // No models yet.
                always(cx, w, mode);
                assert!(shown(cx, w, "voice-open-models"), "{mode:?}");
                assert!(shown(cx, w, "voice-start"), "{mode:?}");
                assert!(!shown(cx, w, "voice-stop"), "{mode:?}");
                assert!(shown(cx, w, "voice-converted-only"), "{mode:?}");
                assert!(disabled(cx, w, "voice-bypass"), "{mode:?}");
                assert!(!shown(cx, w, "voice-banner"), "{mode:?}");
                assert!(!shown(cx, w, "voice-pending"), "{mode:?}");

                // A chosen model.
                let id = add_ana(cx, &app);
                app.update(cx, |app, cx| {
                    app.select_model(&id);
                    cx.notify();
                });
                always(cx, w, mode);
                assert!(!shown(cx, w, "voice-open-models"), "{mode:?}");
                assert!(!disabled(cx, w, "voice-bypass"), "{mode:?}");
                assert!(!shown(cx, w, "voice-converted-only"), "{mode:?}");

                // The original voice.
                app.update(cx, |app, cx| {
                    app.select_original();
                    cx.notify();
                });
                always(cx, w, mode);
                assert!(shown(cx, w, "voice-converted-only"), "{mode:?}");

                // A banner.
                app.update(cx, |app, cx| {
                    app.banner = Some("Audio stopped.".into());
                    cx.notify();
                });
                assert!(shown(cx, w, "voice-banner"), "{mode:?}");
                assert!(shown(cx, w, "voice-banner-dismiss"), "{mode:?}");

                // A pending switch.
                let (_tx, rx) = std::sync::mpsc::channel();
                app.update(cx, |app, cx| {
                    app.pending = Some(PendingSwitch {
                        id: id.clone(),
                        name: "Ana".into(),
                        rx,
                    });
                    cx.notify();
                });
                assert!(shown(cx, w, "voice-pending"), "{mode:?}");
                always(cx, w, mode);
            }
        }

        #[gpui_kit::test]
        fn start_blocked_shows_hint_and_tip(cx: &mut TestAppContext) {
            let (_tmp, w, app) = test_app(cx);
            // As on the CI runner: no audio devices, so Start is blocked.
            app.update(cx, |app, cx| {
                app.state = AppState::from_config(
                    DeviceList::from_names(vec![], vec![], None, None),
                    &Config::default(),
                );
                cx.notify();
            });
            assert!(app.read_with(cx, |app, _| app.start_blocked().is_some()));
            assert!(shown(cx, w, "voice-start-hint"));
            assert!(disabled(cx, w, "voice-start"));
            click(cx, w, "voice-start");
            assert!(!app.read_with(cx, |app, _| app.is_running()));
            assert!(!shown(cx, w, "tip"));
            hover(cx, w, "voice-start-tip-target");
            assert!(shown(cx, w, "tip"), "a disabled Start keeps its tip");
        }

        #[gpui_kit::test]
        fn open_models_switches_tab(cx: &mut TestAppContext) {
            let (_tmp, w, app) = test_app(cx);
            click(cx, w, "voice-open-models");
            assert_eq!(app.read_with(cx, |app, _| app.tab), Tab::Models);
            assert!(shown(cx, w, "models-body"));
        }

        #[gpui_kit::test]
        fn dismiss_clears_banner(cx: &mut TestAppContext) {
            let (_tmp, w, app) = test_app(cx);
            app.update(cx, |app, cx| {
                app.banner = Some("Audio stopped.".into());
                cx.notify();
            });
            click(cx, w, "voice-banner-dismiss");
            assert_eq!(app.read_with(cx, |app, _| app.banner.clone()), None);
            assert!(!shown(cx, w, "voice-banner"));
        }

        #[gpui_kit::test]
        fn picking_a_model_selects_it(cx: &mut TestAppContext) {
            let (_tmp, w, app) = test_app(cx);
            let id = add_ana(cx, &app);
            assert!(shown(cx, w, "voice-model"));
            let select = app.read_with(cx, |app, _| app.voice_widgets.model.clone());
            let pick = |cx: &mut TestAppContext, pick: Pick| {
                select.update(cx, |_, cx| cx.emit(SelectEvent::Confirm(Some(pick))));
                cx.run_until_parked();
            };
            pick(cx, Pick::Model(id.clone()));
            assert_eq!(
                app.read_with(cx, |app, _| app.prefs.last_model.clone()),
                Some(id.clone())
            );
            click(cx, w, "voice-bypass");
            assert!(app.read_with(cx, |app, _| app.bypass), "Bypass is on");

            pick(cx, Pick::Original);
            app.read_with(cx, |app, _| {
                assert_eq!(app.prefs.last_model, None);
                assert!(!app.bypass);
            });
            assert!(shown(cx, w, "voice-converted-only"));
        }

        #[gpui_kit::test]
        fn pitch_slider_saves_per_model(cx: &mut TestAppContext) {
            let (_tmp, w, app) = test_app(cx);
            let id = add_ana(cx, &app);
            app.update(cx, |app, _| app.select_model(&id));
            assert!(shown(cx, w, "voice-pitch"));
            let pitch = app.read_with(cx, |app, _| app.voice_widgets.pitch.state.clone());
            pitch.update(cx, |_, cx| {
                cx.emit(SliderEvent::Release(SliderValue::Single(3.0)));
            });
            cx.run_until_parked();
            app.read_with(cx, |app, _| {
                assert_eq!(app.state.voice.pitch, 3);
                assert_eq!(app.prefs.pitch_by_model.get(&id), Some(&3));
                assert!(!app.voice_widgets.pitch.dragging);
            });
        }

        #[gpui_kit::test]
        fn gains_and_gate_set_their_fields(cx: &mut TestAppContext) {
            let (_tmp, _w, app) = test_app(cx);
            let states = app.read_with(cx, |app, _| {
                let w = &app.voice_widgets;
                [
                    w.input.state.clone(),
                    w.output.state.clone(),
                    w.gate.state.clone(),
                ]
            });
            for (state, v) in states.iter().zip([2.5, -3.5, -60.0]) {
                state.update(cx, |_, cx| {
                    cx.emit(SliderEvent::Change(SliderValue::Single(v)));
                });
            }
            cx.run_until_parked();
            app.read_with(cx, |app, _| {
                let voice = app.state.voice;
                assert_eq!(
                    (voice.input_db, voice.output_db, voice.gate_db),
                    (2.5, -3.5, -60.0)
                );
                assert!(app.voice_widgets.gate.dragging, "still dragging");
            });
        }

        #[gpui_kit::test]
        fn controls_stack_when_narrow(cx: &mut TestAppContext) {
            let (_tmp, w, _app) = test_app(cx);
            cx.simulate_window_resize(w, size(px(600.), px(600.)));
            assert!(shown(cx, w, "card-controls"));
            assert!(shown(cx, w, "card-levels"));
            let bounds = |cx: &mut TestAppContext, id: &str| -> Bounds<Pixels> {
                cx.update_window(w, |_, window, cx| {
                    window.render_frame(cx);
                    window.find(id.to_owned()).bounds()
                })
                .expect("the test window is open")
            };
            let (controls, levels) = (bounds(cx, "card-controls"), bounds(cx, "card-levels"));
            assert!(
                levels.origin.y >= controls.origin.y + controls.size.height,
                "Levels below Controls: {controls:?} {levels:?}"
            );
        }
    }
}
